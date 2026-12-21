// SPDX-License-Identifier: Apache-2.0
//! Standard nested-stream decode route: B-rep topology attach and geometry.

mod planar_domains;

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::u64_from_index;

type StandardProcedureOutputs = Result<
    (
        HashMap<u32, SurfaceGeometry>,
        HashMap<u32, StandardSurfaceProcedure>,
    ),
    CodecError,
>;
type NativeEndpointEvidenceOutput = Result<Option<Vec<Option<[usize; 2]>>>, &'static str>;

mod counted_owner;
mod edge_geometry;
mod surface_membership;
#[cfg(test)]
use edge_geometry::point_on_surface_if_supported;
use edge_geometry::{
    attach_standard_circles, attach_standard_lines, canonical_unoriented_axis,
    circle_endpoint_range_choices, circular_range_choices_have_simple_selection, point_on_surface,
    standard_circle_axis_from_carrier, standard_pcurve_geometry,
};

use crate::families::standard::fbb::EdgeTableForm;
use crate::families::standard::records::{AnalyticSurfaceKind, StandardSurfaceRecord};
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, EntityRewrite};
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::{
    DirectedParameterRange, ProceduralCurveDefinition, SupportPcurve,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, UnknownId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Edge, Face, Loop, LoopBoundaryRole, Point, Region,
    Sense, Shell, Vertex,
};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::units::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::Exactness;
use cadmpeg_ir::{AnnotationBuilder, Annotations};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::assemble::cgm_source;
use crate::assemble::{
    annotate, build_geometry_report, circle_parameter_range_from_surface_branch,
    link_payload_carriers, neutral_model_is_admissible, ordered_range, preserve_raw_payload,
    rational_pcurve_arc, unwrap_angle, TypedCounts,
};
use crate::container::{self, ContainerScan};
use crate::coverage::{self};
use crate::families::b5::transfer::{parameter_record_bounds, ResolvedOffsetSupport};
use crate::families::freeform::{
    append_consolidated_revolutions, append_freeform_surface_pools, ConsolidatedRevolutionBinding,
};
use crate::families::standard::{fbb, topology};
use crate::families::{FamilyEntityAdmission, FamilyOutput};
use crate::loss::CatiaLossCode;
use crate::math::unit_vector;
use crate::nurbs::reverse_nurbs_curve;
use crate::solve::matching::{
    distinct_domain_matching_with_budget, retain_distinct_matching_supports,
};
use crate::solve::{mesh_gauge::MeshEdgeGeometry, mesh_quotient, missing_edge};
use crate::variant::Variant;
use crate::wire::records::ConsolidatedRecord;

const EPS_STANDARD_DECODE_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_STANDARD_DECODE_RELAXED_GEOMETRY: f64 = 1.0e-7;
const EPS_STANDARD_DECODE_GEOMETRY: f64 = 1.0e-9;

const EPS_PARAM_RESOLUTION_SPAN: f64 = EPS_STANDARD_DECODE_RELAXED_GEOMETRY;
const EPS_PARAM_TOLERANCE_SPAN: f64 = EPS_STANDARD_DECODE_GEOMETRY;
const EPS_SAME_CONE_GENERATOR: f64 = 2e-3;
const EPS_ANTIPODAL_CIRCLE: f64 = 2e-3;
const SPHERE_SECTION_ENDPOINT_TOLERANCE: f64 = 2e-3;
const SPHERE_CENTER_COINCIDENCE_TOLERANCE: f64 = 2e-3;
const CYLINDER_PLANE_CONIC_TOLERANCE: f64 = 2e-3;
const CYLINDER_CYLINDER_CONIC_TOLERANCE: f64 = 2e-3;
const LINE_SEGMENT_GEOMETRY_TOLERANCE: f64 = 2e-3;
const ANALYTIC_CURVE_ENDPOINT_TOLERANCE: f64 = 2e-3;
const SUPPORT_AGREEMENT_TOLERANCE: f64 = EPS_STANDARD_DECODE_COARSE_GEOMETRY;
const STANDARD_FACE_BOUNDS_TOLERANCE: f64 = 2e-3;
const RELAXED_STANDARD_SURFACE_POINT_TOLERANCE: f64 = 1.5e-2;
const PLANE_AXIS_PARALLEL_MIN_COSINE: f64 = 0.999;
const NURBS_SURFACE_MEMBERSHIP_TOLERANCE: f64 = 2e-3;
const NURBS_SHARED_BOUNDARY_TOLERANCE: f64 = EPS_STANDARD_DECODE_GEOMETRY;
const NURBS_SURFACE_SEEDS_PER_SPAN: usize = 3;
const NURBS_SURFACE_MAX_SEEDS: usize = 256;
const NURBS_SURFACE_REFINEMENT_ITERATIONS: usize = 24;
const NURBS_SURFACE_BACKTRACK_STEPS: usize = 8;
const NURBS_LINE_FACE_SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];

fn bind_consolidated_revolution_faces_and_seams(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    revolutions: &[ConsolidatedRevolutionBinding],
) -> Result<(usize, usize), cadmpeg_core::CodecError> {
    const TOLERANCE: f64 = 2e-3;

    fn point_on_torus(point: Point3, geometry: &SurfaceGeometry, tolerance: f64) -> bool {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) = geometry else {
            return false;
        };
        let center = torus_surface.center().get();
        let axis = torus_surface.frame().axis().as_raw();
        let major_radius = torus_surface.major_radius().get();
        let minor_radius = torus_surface.minor_radius().get();
        let offset = point.vector_from(center);
        let axial = offset.dot(*axis);
        let radial = Vector3::new(
            offset.x - axial * axis.x,
            offset.y - axial * axis.y,
            offset.z - axial * axis.z,
        );
        let radial = radial.norm();
        [
            (radial - major_radius).hypot(axial),
            (radial + major_radius).hypot(axial),
        ]
        .into_iter()
        .any(|distance| (distance - minor_radius).abs() < tolerance)
    }

    fn meridian_arc(
        start: Point3,
        end: Point3,
        geometry: &SurfaceGeometry,
        expected_sweep: f64,
    ) -> Option<(CurveGeometry, [f64; 2])> {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) = geometry else {
            return None;
        };
        let center = torus_surface.center().get();
        let axis = torus_surface.frame().axis().as_raw();
        let major_radius = torus_surface.major_radius().get();
        let minor_radius = torus_surface.minor_radius().get();
        if !expected_sweep.is_finite()
            || expected_sweep <= 0.0
            || expected_sweep > std::f64::consts::PI
        {
            return None;
        }
        let start_offset = start.vector_from(center);
        let start_axial = start_offset.dot(*axis);
        let start_radial = Vector3::new(
            start_offset.x - start_axial * axis.x,
            start_offset.y - start_axial * axis.y,
            start_offset.z - start_axial * axis.z,
        );
        let radial_norm = start_radial.norm();
        if !radial_norm.is_finite() || radial_norm == 0.0 {
            return None;
        }
        let radial_direction = Vector3::new(
            start_radial.x / radial_norm,
            start_radial.y / radial_norm,
            start_radial.z / radial_norm,
        );
        let mut centers = [-1.0, 1.0].into_iter().filter_map(|sign| {
            let circle_center = Point3::new(
                center.x + sign * major_radius * radial_direction.x,
                center.y + sign * major_radius * radial_direction.y,
                center.z + sign * major_radius * radial_direction.z,
            );
            let first = start.vector_from(circle_center);
            let second = end.vector_from(circle_center);
            (((first.norm() - minor_radius).abs() < TOLERANCE)
                && ((second.norm() - minor_radius).abs() < TOLERANCE))
                .then_some((circle_center, first, second))
        });
        let (circle_center, first, second) = centers.next()?;
        if centers.next().is_some() {
            return None;
        }
        let first_norm = first.norm();
        let second_norm = second.norm();
        let cosine = (first.dot(second) / (first_norm * second_norm)).clamp(-1.0, 1.0);
        let sweep = cosine.acos();
        if (sweep - expected_sweep).abs() > TOLERANCE / minor_radius {
            return None;
        }
        let normal = first.cross(second);
        let normal_norm = normal.norm();
        if !normal_norm.is_finite()
            || normal_norm == 0.0
            || (normal.dot(*axis) / normal_norm).abs() > EPS_STANDARD_DECODE_COARSE_GEOMETRY
        {
            return None;
        }
        Some((
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                    circle_center,
                    Vector3::new(
                        normal.x / normal_norm,
                        normal.y / normal_norm,
                        normal.z / normal_norm,
                    ),
                    Vector3::new(
                        first.x / first_norm,
                        first.y / first_norm,
                        first.z / first_norm,
                    ),
                    minor_radius,
                )
                .ok()?,
            )),
            [0.0, expected_sweep],
        ))
    }

    let mut point_positions = HashMap::new();
    for point in &ir.geometry.points {
        let id = point.id.clone();
        point_positions.insert(id, point.position().get());
    }
    let mut vertex_positions = HashMap::new();
    for vertex in &ir.geometry.vertices {
        if let Some(&position) = point_positions.get(&vertex.point) {
            let id = vertex.id.clone();
            vertex_positions.insert(id, position);
        }
    }
    let mut edge_indices = HashMap::new();
    for (index, edge) in ir.geometry.edges.iter().enumerate() {
        let id = edge.id.clone();
        edge_indices.insert(id, index);
    }
    let mut coedge_indices = HashMap::new();
    for (index, coedge) in ir.geometry.coedges.iter().enumerate() {
        let id = coedge.id.clone();
        coedge_indices.insert(id, index);
    }
    let mut loop_indices = HashMap::new();
    for (index, loop_) in ir.geometry.loops.iter().enumerate() {
        let id = loop_.id.clone();
        loop_indices.insert(id, index);
    }
    let mut unknown_surfaces = HashSet::new();
    for surface in &ir.geometry.surfaces {
        if matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ) {
            let id = surface.id.clone();
            unknown_surfaces.insert(id);
        }
    }
    let mut curve_indices = HashMap::new();
    for (index, curve) in ir.geometry.curves.iter().enumerate() {
        let id = curve.id.clone();
        curve_indices.insert(id, index);
    }
    let mut surface_bindings = HashMap::<SurfaceId, Option<usize>>::new();
    for face in &ir.geometry.faces {
        if !unknown_surfaces.contains(&face.surface) {
            continue;
        }
        let face_edges = face
            .loops
            .stated()
            .filter_map(|id| loop_indices.get(id))
            .flat_map(|index| ir.geometry.loops[*index].coedges())
            .filter_map(|id| coedge_indices.get(id))
            .filter_map(|index| edge_indices.get(&ir.geometry.coedges[*index].edge));
        let mut witnesses = Vec::new();
        for index in face_edges {
            let edge = &ir.geometry.edges[*index];
            for id in edge.vertices() {
                if let Some(&point) = vertex_positions.get(id) {
                    witnesses.push(point);
                }
            }
            let Some(curve) = edge
                .curve()
                .and_then(|id| curve_indices.get(id))
                .map(|index| &ir.geometry.curves[*index].geometry)
            else {
                continue;
            };
            let Some([start, end]) = edge.param_range().map(cadmpeg_ir::units::FiniteVector::get)
            else {
                continue;
            };
            let parameter = start.midpoint(end);
            if let Some(point) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, curve, parameter),
                )?)?
            {
                witnesses.push(point.get());
            }
        }
        if witnesses.len() < 2 {
            continue;
        }
        let mut matches = revolutions
            .iter()
            .enumerate()
            .filter(|(_, revolution)| {
                witnesses
                    .iter()
                    .all(|point| point_on_torus(*point, &revolution.geometry, TOLERANCE))
            })
            .map(|(index, _)| index);
        let Some(binding) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        if let Some(stored) = surface_bindings.get_mut(&face.surface) {
            if *stored != Some(binding) {
                *stored = None;
            }
        } else {
            let id = face.surface.clone();
            surface_bindings.insert(id, Some(binding));
        }
    }
    surface_bindings.retain(|_, binding| binding.is_some());
    for (surface_id, binding) in &surface_bindings {
        if let Some(surface) = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|surface| &surface.id == surface_id)
        {
            let Some(binding) = *binding else { continue };
            surface.geometry = revolutions[binding].geometry.clone();
            annotations.derived(&surface.id, "geometry")?;
        }
    }

    let mut procedural_bindings = HashMap::<CurveId, Option<usize>>::new();
    for procedure in &ir.geometry.procedural_curves {
        let binding = (|| {
            let ProceduralCurveDefinition::Intersection { context, .. } = procedure.definition()
            else {
                return None;
            };
            let [Some(first), Some(second)] =
                std::array::from_fn(|side| context.sides()[side].surface.as_ref())
            else {
                return None;
            };
            let binding = (*surface_bindings.get(first)?)?;
            (surface_bindings.get(second) == Some(&Some(binding))).then_some(binding)
        })();
        let Some(binding) = binding else {
            continue;
        };
        let Some(owner) = ir.geometry.procedural_curve_owner(&procedure.id) else {
            continue;
        };
        if let Some(stored) = procedural_bindings.get_mut(owner) {
            *stored = None;
        } else {
            let id = owner.clone();
            procedural_bindings.insert(id, Some(binding));
        }
    }
    let mut curve_edge_counts = HashMap::<CurveId, usize>::new();
    for curve in ir.geometry.edges.iter().filter_map(|edge| edge.curve()) {
        if let Some(count) = curve_edge_counts.get_mut(curve) {
            *count += 1;
        } else {
            let id = curve.clone();
            curve_edge_counts.insert(id, 1);
        }
    }
    let mut seam_count = 0usize;
    for edge in &mut ir.geometry.edges {
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let Some(&curve_index) = curve_indices.get(curve_id) else {
            continue;
        };
        let unresolved = match &ir.geometry.curves[curve_index].geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }) => true,
            CurveGeometry::Procedural { cache, .. } => cache
                .as_ref()
                .is_none_or(|cache| matches!(cache, SolvedCurveGeometry::Unknown { .. })),
            CurveGeometry::Solved(_) => false,
        };
        if !unresolved || curve_edge_counts.get(curve_id) != Some(&1) {
            continue;
        }
        let Some(Some(binding)) = procedural_bindings.get(curve_id) else {
            continue;
        };
        let Some(start) = edge
            .start()
            .and_then(|vertex| vertex_positions.get(vertex))
            .copied()
        else {
            continue;
        };
        let Some(end) = edge
            .end()
            .and_then(|vertex| vertex_positions.get(vertex))
            .copied()
        else {
            continue;
        };
        let Some((geometry, parameter_range)) = meridian_arc(
            start,
            end,
            &revolutions[*binding].geometry,
            revolutions[*binding].profile_sweep,
        ) else {
            continue;
        };
        match &mut ir.geometry.curves[curve_index].geometry {
            CurveGeometry::Procedural { cache, .. } => {
                let CurveGeometry::Solved(solved) = geometry else {
                    continue;
                };
                *cache = Some(solved);
            }
            carrier @ CurveGeometry::Solved(_) => *carrier = geometry,
        }
        let curve = edge.curve().cloned();
        edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(curve, Some(parameter_range))
            .map_err(cadmpeg_core::CodecError::malformed)?;
        annotations.derived(&ir.geometry.curves[curve_index].id, "geometry")?;
        annotations.derived(&edge.id, "carrier.param_range")?;
        seam_count += 1;
    }
    Ok((surface_bindings.len(), seam_count))
}

#[cfg(test)]
mod consolidated_revolution_binding_tests {
    use super::bind_consolidated_revolution_faces_and_seams;
    use crate::families::freeform::ConsolidatedRevolutionBinding;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralCurveId, ShellId, SurfaceId,
        VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Sense, Vertex};
    use cadmpeg_ir::AnnotationBuilder;

    #[test]
    fn torus_binding_uses_a_finite_midpoint_across_a_wide_curve_range() {
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;

        let mut ir = CadIr::empty();
        let surface_id =
            SurfaceId::mint("catia:test:surface#wide-torus").expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
        let torus = |minor_radius| {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    if minor_radius == 2.0 { 5.0 } else { 6.0 },
                    minor_radius,
                )
                .expect("finite torus"),
            ))
        };
        let expected = torus(2.0);
        let curve_id =
            CurveId::mint("catia:test:curve#wide-torus-witness").expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    2,
                    vec![
                        -f64::MAX,
                        -f64::MAX,
                        -f64::MAX,
                        f64::MAX,
                        f64::MAX,
                        f64::MAX,
                    ],
                    vec![
                        Point3::new(7.0, 0.0, 0.0),
                        Point3::new(3.0, 0.0, 4.0),
                        Point3::new(7.0, 0.0, 0.0),
                    ],
                    None,
                    false,
                )
                .expect("finite wide curve"),
            )),
            source_object: None,
        });
        let vertices = [0, 1].map(|ordinal| {
            let point_id = PointId::mint(format!("catia:test:point#wide-torus-{ordinal}"))
                .expect("identity grammar");
            let vertex_id = VertexId::mint(format!("catia:test:vertex#wide-torus-{ordinal}"))
                .expect("identity grammar");
            ir.geometry.points.push(Point::new(
                point_id.clone(),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(7.0, 0.0, 0.0))
                    .expect("finite endpoint"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: vertex_id.clone(),
                point: point_id,
                tolerance: None,
            });
            vertex_id
        });
        let edge_id = EdgeId::mint("catia:test:edge#wide-torus-witness").expect("identity grammar");
        ir.geometry.edges.push(Edge {
            id: edge_id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id),
                Some([-f64::MAX, f64::MAX]),
            )
            .expect("finite edge range"),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertices[0].clone(),
                vertices[1].clone(),
            )),
            tolerance: None,
        });
        let face_id = FaceId::mint("catia:test:face#wide-torus").expect("identity grammar");
        let loop_id = LoopId::mint("catia:test:loop#wide-torus").expect("identity grammar");
        let coedge_id = CoedgeId::mint("catia:test:coedge#wide-torus").expect("identity grammar");
        ir.geometry.faces.push(Face {
            id: face_id.clone(),
            shell: ShellId::mint("catia:test:shell#wide-torus").expect("identity grammar"),
            surface: surface_id,
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
            name: None,
            color: None,
            tolerance: None,
        });
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                    .expect("one-edge loop"),
            ),
        });
        ir.geometry.coedges.push(Coedge {
            id: coedge_id.clone(),
            owner_loop: loop_id,
            edge: edge_id,
            radial_next: coedge_id,
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });

        let result = crate::test_support::with_service_context(|ctx| {
            bind_consolidated_revolution_faces_and_seams(
                ctx,
                &mut ir,
                &mut AnnotationBuilder::new(),
                &[
                    ConsolidatedRevolutionBinding {
                        geometry: expected.clone(),
                        profile_sweep: 0.5,
                    },
                    ConsolidatedRevolutionBinding {
                        geometry: torus(1.0),
                        profile_sweep: 0.5,
                    },
                ],
            )
        })
        .expect("finite torus witnesses");
        assert_eq!(result, (1, 0));
        assert_eq!(ir.geometry.surfaces[0].geometry, expected);
    }

    #[test]
    fn one_revolution_torus_closes_face_aliases_and_meridian_seam() {
        let mut ir = CadIr::empty();
        let surface_ids = [
            SurfaceId::mint("catia:test:surface#face-surface%230".to_string())
                .expect("identity grammar"),
            SurfaceId::mint("catia:test:surface#face-surface%231".to_string())
                .expect("identity grammar"),
        ];
        for id in &surface_ids {
            ir.geometry.surfaces.push(Surface {
                id: id.clone(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            });
        }
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
                3.0,
            )
            .expect("valid TorusSurface fixture"),
        ));
        let profile_end = std::f64::consts::PI - 0.5;
        let positions = [
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(2.0 + 3.0 * profile_end.cos(), 0.0, 3.0 * profile_end.sin()),
        ];
        for (index, position) in positions.into_iter().enumerate() {
            let point = PointId::mint(format!("catia:test:point#point%23{index}"))
                .expect("identity grammar");
            ir.geometry.points.push(Point::new(
                point.clone(),
                cadmpeg_ir::units::FinitePoint3::new(position)
                    .expect("a finite position is a point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: VertexId::mint(format!("catia:test:vertex#vertex%23{index}"))
                    .expect("identity grammar"),
                point,
                tolerance: None,
            });
        }
        let curve_id =
            CurveId::mint("catia:test:curve#seam-curve".to_string()).expect("identity grammar");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: EdgeId::mint("catia:test:edge#seam-edge".to_string()).expect("identity grammar"),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                Some(curve_id.clone()),
                Some([0.0, 1.0]),
            )
            .expect("valid edge carrier"),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("catia:test:vertex#vertex%230".to_string())
                    .expect("identity grammar"),
                VertexId::mint("catia:test:vertex#vertex%231".to_string())
                    .expect("identity grammar"),
            )),
            tolerance: None,
        });
        for (side, surface) in surface_ids.iter().enumerate() {
            let face =
                FaceId::mint(format!("catia:test:face#face%23{side}")).expect("identity grammar");
            let loop_id =
                LoopId::mint(format!("catia:test:loop#loop%23{side}")).expect("identity grammar");
            let coedge = CoedgeId::mint(format!("catia:test:coedge#coedge%23{side}"))
                .expect("identity grammar");
            ir.geometry.faces.push(Face {
                id: face.clone(),
                shell: ShellId::mint("catia:test:shell#shell".to_string())
                    .expect("identity grammar"),
                surface: surface.clone(),
                sense: Sense::Forward,
                loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
                name: None,
                color: None,
                tolerance: None,
            });
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face,
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(vec![coedge.clone()], Vec::new())
                        .expect("valid loop ring"),
                ),
            });
            ir.geometry.coedges.push(Coedge {
                id: coedge.clone(),
                owner_loop: loop_id,
                edge: EdgeId::mint("catia:test:edge#seam-edge".to_string())
                    .expect("identity grammar"),
                radial_next: CoedgeId::mint(format!("catia:test:coedge#coedge%23{}", 1 - side))
                    .expect("identity grammar"),
                sense: if side == 0 {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                pcurves: Vec::new(),
                use_curve: None,
            });
        }
        ir.geometry
            .add_procedural_curve(
                &curve_id,
                ProceduralCurve::new(
                    ProceduralCurveId::mint(
                        "catia:test:proceduralcurve#seam-construction".to_string(),
                    )
                    .expect("identity grammar"),
                    ProceduralCurveDefinition::Intersection {
                        context: IntcurveSupportContext::without_discontinuities(
                            std::array::from_fn(|side| IntcurveSupportSide {
                                surface: Some(surface_ids[side].clone()),
                                pcurve: None,
                            }),
                            [0.0, 1.0],
                        )
                        .expect("valid IntcurveSupportContext fixture"),
                        asm: None,
                        cache: None,
                    },
                ),
            )
            .expect("attach construction to its fixture carrier");

        assert_eq!(
            crate::test_support::with_service_context(|ctx| {
                bind_consolidated_revolution_faces_and_seams(
                    ctx,
                    &mut ir,
                    &mut AnnotationBuilder::new(),
                    &[ConsolidatedRevolutionBinding {
                        geometry: geometry.clone(),
                        profile_sweep: 0.5,
                    }],
                )
            })
            .expect("valid exactness fields"),
            (2, 1)
        );
        assert!(ir
            .geometry
            .surfaces
            .iter()
            .all(|surface| surface.geometry == geometry));
        assert!(
            matches!(ir.geometry.curves[0].geometry.solved_cache(), Some(SolvedCurveGeometry::Circle(circle_curve)) if { circle_curve.radius().get() == 3.0 })
        );
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get),
            Some([0.0, 0.5])
        );
    }

    #[test]
    fn no_revolution_bindings_bind_no_faces_or_seams() {
        let mut ir = CadIr::empty();
        ir.geometry.points.push(Point::new(
            PointId::mint("catia:test:point#revolution-limit").expect("identity grammar"),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite point"),
            None,
        ));
        assert_eq!(
            crate::test_support::with_service_context(|ctx| {
                bind_consolidated_revolution_faces_and_seams(
                    ctx,
                    &mut ir,
                    &mut AnnotationBuilder::new(),
                    &[],
                )
            })
            .expect("bind consolidated revolution faces and seams"),
            (0, 0)
        );
    }
}

fn refine_consolidated_analytic_surfaces(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
    surfaces: &mut [Option<SurfaceGeometry>],
) -> HashMap<usize, usize> {
    /// Key each candidate; a key two candidates share maps to `None`.
    fn unique_by_key<K: Eq + std::hash::Hash, T>(
        candidates: impl Iterator<Item = T>,
        key: impl Fn(&T) -> Option<K>,
    ) -> HashMap<K, Option<T>> {
        let mut unique = HashMap::new();
        for candidate in candidates {
            if let Some(key) = key(&candidate) {
                unique
                    .entry(key)
                    .and_modify(|slot: &mut Option<T>| *slot = None)
                    .or_insert(Some(candidate));
            }
        }
        unique
    }
    fn exactly_one<'a, K: Eq + std::hash::Hash, T>(
        unique: &'a HashMap<K, Option<T>>,
        key: &K,
    ) -> Option<&'a T> {
        unique.get(key)?.as_ref()
    }

    let bits = |vector: Vector3| [vector.x.to_bits(), vector.y.to_bits(), vector.z.to_bits()];
    let point_bits = |point: Point3| [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()];
    let quantized = |value: f64| f32_from_f64(value).map(|value| f64::from(value).to_bits());
    let quantized_point = |stored: [f64; 3]| {
        Some([
            quantized(stored[0])?,
            quantized(stored[1])?,
            quantized(stored[2])?,
        ])
    };
    let quantized_axis = |stored: [f64; 3]| {
        let x = f32_from_f64(stored[0])?;
        let y = f32_from_f64(stored[1])?;
        let z = (1.0 - f64::from(x * x + y * y))
            .max(0.0)
            .sqrt()
            .copysign(stored[2]);
        unit_vector(Vector3::new(f64::from(x), f64::from(y), z))
            .map(|reconstructed| bits(*reconstructed.as_raw()))
    };
    let cylinders = unique_by_key(
        crate::families::b2::records::b2_cylinders_from_records(bytes, records),
        |cylinder| {
            Some((
                quantized_point(cylinder.origin.get().into())?,
                quantized_axis(cylinder.frame.axis().get())?,
                quantized(cylinder.radius.get())?,
            ))
        },
    );
    let cones = unique_by_key(
        crate::families::b2::records::b2_cones_from_records(bytes, records),
        |cone| {
            Some((
                quantized_point(cone.apex.get().into())?,
                quantized_axis(cone.frame.axis().get())?,
                quantized(cone.half_angle.get())?,
            ))
        },
    );
    let spheres = unique_by_key(
        crate::families::b2::records::b2_spheres_from_records(bytes, records),
        |sphere| {
            Some((
                quantized_point(sphere.center.get().into())?,
                quantized(sphere.radius.get())?,
            ))
        },
    );
    let tori = unique_by_key(
        crate::families::b2::records::b2_tori_from_records(bytes, records),
        |torus| {
            Some((
                quantized_point(torus.center.get().into())?,
                quantized_axis(torus.frame.axis().get())?,
                quantized(torus.major_radius.get())?,
                quantized(torus.minor_radius.get())?,
            ))
        },
    );
    let mut refined = HashMap::new();
    for (index, surface) in surfaces.iter_mut().enumerate() {
        let replacement = match surface.as_ref() {
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface))) => {
                let key = (
                    point_bits(cylinder_surface.origin().get()),
                    bits(*cylinder_surface.frame().axis().as_raw()),
                    cylinder_surface.radius().get().to_bits(),
                );
                exactly_one(&cylinders, &key)
                    .map(|cylinder| (cylinder.surface_geometry(), cylinder.pos))
            }
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)))
                if {
                    let radius = cone_surface.radius().get();
                    let ratio = cone_surface.ratio().get();
                    radius == 0.0 && ratio == 1.0
                } =>
            {
                let key = (
                    point_bits(cone_surface.origin().get()),
                    bits(*cone_surface.frame().axis().as_raw()),
                    cone_surface.half_angle().get().to_bits(),
                );
                exactly_one(&cones, &key).map(|cone| {
                    (
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                            cadmpeg_ir::geometry::analytic::ConeSurface::new(
                                cone.apex,
                                cone.frame.into(),
                                cadmpeg_ir::scalar::NonNegativeLength::ZERO,
                                cadmpeg_ir::scalar::PositiveReal::ONE,
                                cone.half_angle,
                            ),
                        )),
                        cone.pos,
                    )
                })
            }
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface))) => {
                let key = (
                    point_bits(sphere_surface.center().get()),
                    sphere_surface.radius().get().to_bits(),
                );
                exactly_one(&spheres, &key).map(|sphere| {
                    (
                        crate::families::b2::records::b2_sphere_geometry(sphere),
                        sphere.pos,
                    )
                })
            }
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface))) => {
                let key = (
                    point_bits(torus_surface.center().get()),
                    bits(*torus_surface.frame().axis().as_raw()),
                    torus_surface.major_radius().get().to_bits(),
                    torus_surface.minor_radius().get().to_bits(),
                );
                exactly_one(&tori, &key).map(|torus| {
                    (
                        crate::families::b2::records::b2_torus_geometry(torus),
                        torus.pos,
                    )
                })
            }
            _ => None,
        };
        if let Some((geometry, source_pos)) = replacement {
            *surface = Some(geometry);
            refined.insert(index, source_pos);
        }
    }
    refined
}

#[cfg(test)]
mod consolidated_analytic_refinement_tests {
    use super::refine_consolidated_analytic_surfaces;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn unique_quantized_torus_refines_every_matching_face_to_binary64() {
        let mut bytes = crate::test_support::test_b2::b2_torus_stream();
        let exact_x = 1.000_000_01_f64;
        bytes[5..13].copy_from_slice(&exact_x.to_le_bytes());
        let coarse = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(
                    f64::from(
                        cadmpeg_core::convert::f32_from_f64(exact_x)
                            .expect("fixture value fits f32"),
                    ),
                    2.0,
                    3.0,
                ),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                7.0,
                2.0,
            )
            .expect("valid TorusSurface fixture"),
        ));
        let mut surfaces = vec![Some(coarse.clone()), Some(coarse)];
        let refined = refine_consolidated_analytic_surfaces(
            &bytes,
            &crate::wire::records::consolidated_records(&bytes),
            &mut surfaces,
        );
        assert_eq!(refined, [(0, 0), (1, 0)].into());
        for surface in surfaces {
            assert!(
                matches!(surface, Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)))
                if {
                    let center = torus_surface.center().get();
                    center.x == exact_x
                })
            );
        }
    }

    fn refinement_refuses_out_of_range_center(center: f64, coarse_center: f64) {
        let mut bytes = crate::test_support::test_b2::b2_sphere_stream();
        bytes[5..13].copy_from_slice(&center.to_le_bytes());
        let coarse = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(coarse_center, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .expect("finite sphere fixture"),
        ));
        let records = crate::wire::records::consolidated_records(&bytes);
        let mut surfaces = [Some(coarse.clone())];
        assert!(refine_consolidated_analytic_surfaces(&bytes, &records, &mut surfaces).is_empty());
        assert_eq!(surfaces, [Some(coarse)]);
    }

    #[test]
    fn analytic_refinement_refuses_positive_binary32_range_overflow() {
        let limit = f64::from(f32::MAX);
        refinement_refuses_out_of_range_center(limit.next_up(), limit);
    }

    #[test]
    fn analytic_refinement_refuses_negative_binary32_range_overflow() {
        let limit = -f64::from(f32::MAX);
        refinement_refuses_out_of_range_center(limit.next_down(), limit);
    }

    #[test]
    fn sphere_refinement_requires_one_matching_consolidated_carrier() {
        let mut bytes = crate::test_support::test_b2::b2_sphere_stream();
        let exact_x = 1.000_000_01_f64;
        bytes[5..13].copy_from_slice(&exact_x.to_le_bytes());
        let coarse = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(
                    f64::from(
                        cadmpeg_core::convert::f32_from_f64(exact_x)
                            .expect("fixture value fits f32"),
                    ),
                    2.0,
                    3.0,
                ),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .expect("valid SphereSurface fixture"),
        ));
        let mut unique = vec![Some(coarse.clone())];
        assert_eq!(
            refine_consolidated_analytic_surfaces(
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                &mut unique,
            ),
            [(0, 0)].into()
        );
        assert!(
            matches!(unique[0], Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)))
            if {
                let center = sphere_surface.center().get();
                center.x == exact_x
            })
        );

        bytes.extend_from_slice(&bytes.clone());
        let mut ambiguous = vec![Some(coarse)];
        assert!(refine_consolidated_analytic_surfaces(
            &bytes,
            &crate::wire::records::consolidated_records(&bytes),
            &mut ambiguous,
        )
        .is_empty());
    }

    #[test]
    fn cylinder_and_cone_refinement_use_their_complete_exact_frames() {
        let mut bytes = crate::test_support::test_b2::b2_cylinder_stream();
        bytes.extend_from_slice(&crate::test_support::test_b2::b2_cone_stream());
        let mut surfaces = vec![
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(1.0, 2.0, 3.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    2.0,
                )
                .expect("valid CylinderSurface fixture"),
            ))),
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    Point3::new(1.0, 2.0, 3.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    0.0,
                    1.0,
                    f64::from(0.25_f32),
                )
                .expect("valid ConeSurface fixture"),
            ))),
        ];
        assert_eq!(
            refine_consolidated_analytic_surfaces(
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                &mut surfaces,
            )
            .len(),
            2
        );
        assert!(
            matches!(surfaces[0], Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)))
            if {
                let ref_direction = cylinder_surface.frame().reference().as_raw();
                *ref_direction == Vector3::new(0.0, 1.0, 0.0)
            })
        );
        assert!(
            matches!(surfaces[1], Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface))) if { cone_surface.half_angle().get() == 0.25 })
        );
    }

    #[test]
    fn cylinder_stream_without_surfaces_refines_nothing() {
        let bytes = crate::test_support::test_b2::b2_cylinder_stream();
        let records = crate::wire::records::consolidated_records(&bytes);
        let mut surfaces = [];
        let refined = refine_consolidated_analytic_surfaces(&bytes, &records, &mut surfaces);
        assert!(refined.is_empty());
    }
}

/// Attach the standard route's unbound vertices to one wire body.
fn attach_free_vertices(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    if ir.geometry.vertices.is_empty() {
        return Ok(());
    }
    let body_id = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "body"),
        cadmpeg_ir::identity_key!("unbound-points"),
    );
    let region_id = RegionId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "region"),
        cadmpeg_ir::identity_key!("unbound-points"),
    );
    let shell_id = ShellId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "shell"),
        cadmpeg_ir::identity_key!("unbound-points"),
    );
    admission.charge()?;
    let mut free_vertices = Vec::new();
    for vertex in &ir.geometry.vertices {
        let id = vertex.id.clone();
        free_vertices.push(id);
    }
    if free_vertices.is_empty() {
        return Err(cadmpeg_core::CodecError::malformed(
            cadmpeg_ir::members::BodySelectionError::Empty,
        ));
    }
    let shell = Shell::with_members(
        shell_id.clone(),
        region_id.clone(),
        Vec::new(),
        free_vertices,
    );
    for key in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
    ] {
        annotate(
            annotations,
            &key,
            "MainDataStream+SurfacicReps",
            None,
            "unbound_point_owner",
            Exactness::Inferred,
        )?;
    }
    admission.charge()?;
    let body_id_copy = body_id.clone();
    ir.geometry.bodies.push(Body {
        id: body_id_copy,
        kind: BodyKind::Wire,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    admission.charge()?;
    let region_shells = vec![shell_id];
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id, region_shells));
    ir.geometry.shells.push(shell);
    Ok(())
}

/// Materialize one exact object-stream support surface once.
fn standard_extrusion_support_id(
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    surfaces: &mut Vec<Surface>,
    procedural_supports: &mut HashMap<u32, SurfaceId>,
    surface_object_id: u32,
    geometry: SurfaceGeometry,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<SurfaceId, cadmpeg_core::CodecError> {
    let source_object = cgm_source("surface", surface_object_id)?;
    if let Some(id) = procedural_supports.get(&surface_object_id) {
        return Ok(id.clone());
    }
    let id = SurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "procedural-support"),
        surface_object_id,
    );
    annotate(
        annotations,
        &id,
        "object_stream_b5_03",
        None,
        format_args!("surface:{surface_object_id:08x}"),
        Exactness::ByteExact,
    )?;
    admission.charge()?;
    surfaces.push(Surface {
        id: id.clone(),
        geometry,
        source_object: Some(source_object),
    });
    let map_id = id.clone();
    procedural_supports.insert(surface_object_id, map_id);
    Ok(id)
}

/// Emit one resolved object-stream extrusion construction in the standard family.
fn emit_standard_extrusion_definition(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    (surfaces, procedural_supports): (&mut Vec<Surface>, &mut HashMap<u32, SurfaceId>),
    extrusion_definitions: &mut HashMap<u32, ExtrusionSurfaceConstruction>,
    extrusion: crate::families::b5::transfer::ResolvedExtrusionSurface,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<ProceduralSurfaceDefinition, cadmpeg_core::CodecError> {
    if let Some(definition) = extrusion_definitions.get(&extrusion.surface_object_id) {
        return Ok(copy_standard_extrusion_definition(definition));
    }
    let surface_object_id = extrusion.surface_object_id;
    let directrix_id = CurveId::compose(
        &cadmpeg_ir::identity_namespace!("catia", "standard", "extrusion-directrix"),
        extrusion.directrix_object_id,
    );
    let parameter_range = extrusion.directrix_parameter_range;
    let direction = extrusion.direction;
    match extrusion.directrix {
        crate::families::b5::transfer::ResolvedExtrusionDirectrix::SurfaceCurve {
            curve, ..
        } => {
            annotate(
                annotations,
                &directrix_id,
                "object_stream_surface_curve",
                None,
                "support_pcurve_lift",
                Exactness::Derived,
            )?;
            admission.charge()?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: directrix_id.clone(),
                geometry: curve,
                source_object: Some(cgm_source("curve", extrusion.directrix_object_id)?),
            });
        }
        crate::families::b5::transfer::ResolvedExtrusionDirectrix::Offset {
            source_object_id,
            support,
            source_curve,
            source_parameter_range,
            distance,
            direction,
        } => {
            let source_id = CurveId::compose(
                &cadmpeg_ir::identity_namespace!("catia", "standard", "extrusion-directrix-source"),
                source_object_id,
            );
            annotate(
                annotations,
                &source_id,
                "object_stream_surface_curve",
                None,
                "support_pcurve_lift",
                Exactness::Derived,
            )?;
            admission.charge()?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: source_id.clone(),
                geometry: source_curve,
                source_object: Some(cgm_source("curve", source_object_id)?),
            });
            annotate(
                annotations,
                &directrix_id,
                "object_stream_b5_03_14",
                None,
                "fixed_direction_offset_curve",
                Exactness::Unknown,
            )?;
            admission.charge()?;
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: directrix_id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                source_object: Some(cgm_source("curve", extrusion.directrix_object_id)?),
            });
            let procedure_id = ProceduralCurveId::compose(
                &cadmpeg_ir::identity_namespace!(
                    "catia",
                    "standard",
                    "extrusion-directrix-procedure"
                ),
                extrusion.directrix_object_id,
            );
            annotate(
                annotations,
                &procedure_id,
                "object_stream_b5_03_14",
                None,
                "fixed_direction_offset_curve",
                Exactness::ByteExact,
            )?;
            let support = standard_extrusion_support_id(
                annotations,
                surfaces,
                procedural_supports,
                support.surface_object_id,
                support.surface,
                admission,
            )?;
            admission.charge()?;

            let owner = directrix_id.clone();
            let _attached = ir.geometry.add_procedural_curve(&owner, ProceduralCurve::new(
                    procedure_id,
                    ProceduralCurveDefinition::Offset(
                        cadmpeg_ir::geometry::curve_payloads::OffsetCurveConstruction::along_direction(
                            source_id,
                            distance,
                            direction,
                            Some(support),
                            source_parameter_range,
                        ),
                    ),
                ));
        }
    }
    let definition = ExtrusionSurfaceConstruction::legacy(
        directrix_id,
        Some(parameter_range.into()),
        direction.into(),
        None,
        None,
    );
    let returned = copy_standard_extrusion_definition(&definition);
    extrusion_definitions.insert(surface_object_id, definition);
    Ok(returned)
}

fn copy_standard_extrusion_definition(
    definition: &ExtrusionSurfaceConstruction,
) -> ProceduralSurfaceDefinition {
    let directrix = definition.directrix().clone();
    ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
        directrix,
        definition.parameter_interval(),
        *definition.direction(),
        definition.native_position(),
        None,
    ))
}

fn standard_freeform_e5_carrier_ids(data: &[u8]) -> HashMap<u32, u32> {
    let mut face_surfaces = HashMap::<u32, Option<u32>>::new();
    for (face, surface) in crate::families::e5::graph::face_surface_references(data) {
        if let Some(stored) = face_surfaces.get_mut(&face) {
            if *stored != Some(surface) {
                *stored = None;
            }
        } else {
            face_surfaces.insert(face, Some(surface));
        }
    }

    let mut wrappers = HashMap::<u32, Option<u32>>::new();
    for wrapper in crate::families::e5::records::e5_surface_wrappers(data) {
        let surface = wrapper.underlying_surface();
        if let Some(stored) = wrappers.get_mut(&wrapper.record_id) {
            if *stored != Some(surface) {
                *stored = None;
            }
        } else {
            wrappers.insert(wrapper.record_id, Some(surface));
        }
    }
    let mut carriers = HashMap::new();
    for (face, wrapper) in face_surfaces {
        let Some(surface) = wrapper.and_then(|wrapper| wrappers.get(&wrapper).copied().flatten())
        else {
            continue;
        };
        carriers.insert(face, surface);
    }
    carriers
}

/// Join a standard freeform face to a directly decoded E5 analytic carrier
/// through the serialized face and class-`0xf1` wrapper identities.
///
/// This path is exact: a geometric candidate is accepted only when the
/// standard tag names one E5 face, that face names one valid `0xf1` wrapper,
/// and the wrapper's first reference names one supported E5 surface carrier.
fn associate_standard_freeform_e5_surfaces(
    records: &[StandardSurfaceRecord],
    data: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<HashMap<u32, SurfaceGeometry>, CodecError> {
    let carrier_ids = standard_freeform_e5_carrier_ids(data);

    let mut surfaces = HashMap::<u32, Option<SurfaceGeometry>>::new();
    for surface in crate::families::e5::records::e5_surfaces(data, 0, refusal)? {
        if let Some(stored) = surfaces.get_mut(&surface.record_id) {
            if stored
                .as_ref()
                .is_some_and(|geometry| geometry != &surface.geometry)
            {
                *stored = None;
            }
        } else {
            surfaces.insert(surface.record_id, Some(surface.geometry));
        }
    }
    let mut associated = HashMap::new();
    for record in records {
        let StandardSurfaceRecord::Freeform { tag, .. } = record else {
            continue;
        };
        let Some(geometry) = carrier_ids
            .get(tag)
            .and_then(|carrier| surfaces.get(carrier))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        let copied = (geometry).clone();
        associated.insert(*tag, copied);
    }
    Ok(associated)
}

fn copy_standard_procedure(
    procedure: &StandardSurfaceProcedure,
) -> Result<StandardSurfaceProcedure, CodecError> {
    Ok(match procedure {
        StandardSurfaceProcedure::RollingBall {
            carrier_object_id,
            definition,
            source,
        } => StandardSurfaceProcedure::RollingBall {
            carrier_object_id: *carrier_object_id,
            definition: Box::new(
                crate::families::b5::transfer::surfaces::copy_rolling_ball_definition(definition)?,
            ),
            source: *source,
        },
        StandardSurfaceProcedure::Offset {
            carrier_object_id,
            support_object_id,
            support,
            distance,
            parameter_bounds,
        } => {
            let support = match support {
                ResolvedOffsetSupport::Geometry(geometry) => {
                    let geometry = match geometry {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs.clone()))
                        }
                        SurfaceGeometry::Solved(
                            SolvedSurfaceGeometry::Plane(_)
                            | SolvedSurfaceGeometry::Cylinder(_)
                            | SolvedSurfaceGeometry::Cone(_)
                            | SolvedSurfaceGeometry::Sphere(_)
                            | SolvedSurfaceGeometry::Torus(_),
                        ) => geometry.clone(),
                        _ => {
                            return Err(CodecError::malformed(
                                "standard offset support has unexpected geometry",
                            ))
                        }
                    };
                    ResolvedOffsetSupport::Geometry(geometry)
                }
                ResolvedOffsetSupport::Extrusion(extrusion) => {
                    ResolvedOffsetSupport::Extrusion(Box::new(
                        crate::families::b5::transfer::copy_resolved_extrusion_surface(extrusion)?,
                    ))
                }
            };
            StandardSurfaceProcedure::Offset {
                carrier_object_id: *carrier_object_id,
                support_object_id: *support_object_id,
                support,
                distance: *distance,
                parameter_bounds: *parameter_bounds,
            }
        }
        StandardSurfaceProcedure::Extrusion(extrusion) => StandardSurfaceProcedure::Extrusion(
            Box::new(crate::families::b5::transfer::copy_resolved_extrusion_surface(extrusion)?),
        ),
        StandardSurfaceProcedure::Revolution(revolution) => StandardSurfaceProcedure::Revolution(
            Box::new(crate::families::b5::transfer::ResolvedRevolutionSurface {
                directrix: revolution.directrix.clone(),
                axis_origin: revolution.axis_origin,
                axis_direction: revolution.axis_direction,
                angular_interval: revolution.angular_interval,
                angular_parameter_interval: revolution.angular_parameter_interval,
                parameter_interval: revolution.parameter_interval,
            }),
        ),
    })
}

/// Join standard freeform faces to exact E5 class-`0xd8` rolling-ball jets.
/// The face and wrapper identities are the same strict join used by analytic
/// E5 carriers; only the underlying carrier decoder differs. The carrier's
/// signed sense must agree with the owning face orientation before admission.
fn associate_standard_freeform_e5_rolling_ball_jets(
    records: &[StandardSurfaceRecord],
    data: &[u8],
    decoded_jets: &[crate::families::e5::records::E5RollingBallJet],
) -> HashMap<u32, StandardSurfaceProcedure> {
    let carrier_ids = standard_freeform_e5_carrier_ids(data);
    let mut jets = HashMap::<u32, Option<&crate::families::e5::records::E5RollingBallJet>>::new();
    for jet in decoded_jets {
        if let Some(stored) = jets.get_mut(&jet.record_id) {
            if stored.is_some_and(|existing| existing != jet) {
                *stored = None;
            }
        } else {
            jets.insert(jet.record_id, Some(jet));
        }
    }
    let mut associated = HashMap::new();
    for record in records {
        let StandardSurfaceRecord::Freeform { tag, forward, .. } = record else {
            continue;
        };
        let Some(jet) = carrier_ids
            .get(tag)
            .and_then(|carrier| jets.get(carrier))
            .copied()
            .flatten()
        else {
            continue;
        };
        if *forward != (jet.sense == crate::families::e5::graph::Sign::Negative) {
            continue;
        }
        let Some(definition) = jet.definition() else {
            continue;
        };
        associated.insert(
            *tag,
            StandardSurfaceProcedure::RollingBall {
                carrier_object_id: jet.record_id,
                definition: Box::new(definition),
                source: StandardRollingBallSource::E5D8,
            },
        );
    }
    associated
}

#[derive(Debug, Clone)]
struct StandardPopulationSelection {
    /// The face row run the population takes, at its offsets in the main
    /// data stream.
    face_run: fbb::FbbFaceRun,
    spine: Vec<u8>,
    records: Vec<StandardSurfaceRecord>,
    supports: Vec<crate::families::standard::records::StandardCurveSupport>,
    edge_table_form: EdgeTableForm,
    vertex_roster: Option<Vec<u32>>,
    body_metadata: Option<crate::container::body_metadata::CatiaBodyMetadata>,
}

fn standard_population_selections(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<
    Option<(
        StandardPopulationSelection,
        Vec<StandardPopulationSelection>,
    )>,
    CodecError,
> {
    let Some(brep) = scan.brep.as_ref() else {
        return Ok(None);
    };
    let standard_spine = scan.main_data_stream().unwrap_or(brep);
    let layouts = fbb::fbb_population_layouts(standard_spine);
    let populations = crate::families::standard::records::standard_surface_populations(ctx, brep)?;
    let Some(pairs) =
        crate::families::standard::records::pair_standard_populations(&layouts, &populations)
    else {
        return Ok(None);
    };
    let mut vertex_counts = Vec::with_capacity(1 + pairs.rest.len());
    vertex_counts.push(pairs.first.0.vertex_count);
    let mut fbb_starts = Vec::with_capacity(1 + pairs.rest.len());
    fbb_starts.push(pairs.first.0.face_run.face_start());
    for (layout, _) in &pairs.rest {
        vertex_counts.push(layout.vertex_count);
        fbb_starts.push(layout.face_run.face_start());
    }
    let mut paired_rosters =
        crate::families::standard::records::pair_standard_vertex_rosters(brep, &vertex_counts)
            .into_iter();
    let mut resolved_metadata =
        crate::container::body_metadata::resolve_standard_populations(ctx, scan, &fbb_starts)?
            .into_iter();
    let select = |(layout, population): (
        fbb::FbbPopulationLayout,
        crate::families::standard::records::StandardSurfacePopulation,
    ),
                  vertex_roster: Option<Vec<u32>>,
                  body_metadata: Option<crate::container::body_metadata::CatiaBodyMetadata>|
     -> Result<Option<StandardPopulationSelection>, CodecError> {
        let Some(spine) = fbb::population_spine(standard_spine, &layout) else {
            return Ok(None);
        };
        Ok(Some(StandardPopulationSelection {
            face_run: layout.face_run,
            spine: spine.to_vec(),
            records: population.records,
            supports: population.supports,
            edge_table_form: layout.edge_table_form,
            vertex_roster,
            body_metadata,
        }))
    };
    let Some(first) = select(
        pairs.first,
        paired_rosters.next().flatten(),
        resolved_metadata.next().flatten(),
    )?
    else {
        return Ok(None);
    };
    let mut rest = Vec::new();
    for pair in pairs.rest {
        let Some(selection) = select(
            pair,
            paired_rosters.next().flatten(),
            resolved_metadata.next().flatten(),
        )?
        else {
            return Ok(None);
        };
        rest.push(selection);
    }
    Ok(Some((first, rest)))
}

struct StandardSharedConsolidated<'a> {
    sources: &'a [Vec<crate::wire::records::SourceExtent>],
    consolidated_records: &'a [ConsolidatedRecord],
    journal: crate::families::consolidated::allocation::AllocationJournal<'a>,
    a5_carriers: RefCell<Option<Vec<crate::families::a5a8::records::FreeformSurface>>>,
    owners: RefCell<Option<crate::families::consolidated::owner_closure::OwnerClosureIndex>>,
}

impl<'a> StandardSharedConsolidated<'a> {
    fn new(
        data: &'a [u8],
        sources: &'a [Vec<crate::wire::records::SourceExtent>],
        consolidated_records: &'a [ConsolidatedRecord],
    ) -> Self {
        let journal = crate::families::consolidated::allocation::AllocationJournal::with_sources(
            data,
            sources,
            consolidated_records,
        );
        Self {
            sources,
            consolidated_records,
            journal,
            a5_carriers: RefCell::new(None),
            owners: RefCell::new(None),
        }
    }

    fn ensure_a5_carriers(
        &self,
        data: &[u8],
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<(), cadmpeg_core::CodecError> {
        if self.a5_carriers.borrow().is_none() {
            let carriers = crate::families::a5a8::records::a5_surfaces_from_records(
                data,
                self.consolidated_records,
                refusal,
            )?;
            *self.a5_carriers.borrow_mut() = Some(carriers);
        }
        Ok(())
    }

    fn ensure_owners(&self, data: &[u8]) {
        if self.owners.borrow().is_none() {
            let owners = crate::families::consolidated::owner_closure::OwnerClosureIndex::new(
                data,
                self.consolidated_records,
                &self.journal,
            );
            *self.owners.borrow_mut() = Some(owners);
        }
    }
}

pub(in crate::families) fn try_decode_standard(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    if scan.brep.is_none() {
        return Ok(None);
    }
    // A planar point-run solid is this route. The first post-FBB row byte
    // rejects an ordinary edge table before any surface or trim work.
    if let (Some(brep), Some(main)) = (scan.brep.as_deref(), scan.main_data_stream()) {
        if let Some(surfaces) = brep.strip_prefix(main) {
            if let Some(output) = super::point_run::try_decode(main, surfaces)? {
                return Ok(Some(output));
            }
        }
    }
    let surface_alias_tags = if matches!(scan.variant, Variant::StandardNested) {
        crate::object_graph::surface_alias_tag_map(&scan.data, &scan.finjpl_segments)
    } else {
        HashMap::new()
    };
    let e5_jets = crate::families::e5::records::e5_rolling_ball_jets(&scan.data);
    let sources = container::consolidated_record_sources(scan);
    let consolidated_records =
        crate::wire::records::consolidated_records_in_sources(&scan.data, &sources)?;
    let shared = StandardSharedConsolidated::new(&scan.data, &sources, &consolidated_records);
    let selections = standard_population_selections(ctx, scan)?;
    let output = match &selections {
        None => try_decode_standard_population(
            ctx,
            scan,
            None,
            refusal,
            &e5_jets,
            &surface_alias_tags,
            &shared,
        )?,
        Some((first, rest)) if rest.is_empty() => try_decode_standard_population(
            ctx,
            scan,
            Some(first),
            refusal,
            &e5_jets,
            &surface_alias_tags,
            &shared,
        )?,
        Some((first, rest)) => try_decode_standard_populations(
            ctx,
            scan,
            (first, rest),
            refusal,
            &e5_jets,
            &surface_alias_tags,
            &shared,
        )?,
    };
    let Some(mut output) = output else {
        return Ok(None);
    };
    let Some(main) = scan.main_data_stream() else {
        return Ok(Some(output));
    };
    let taken: Vec<fbb::FbbFaceRun> = match &selections {
        None => fbb::selected_standard_run(ctx, main)?.into_iter().collect(),
        Some((first, rest)) => std::iter::once(first)
            .chain(rest)
            .map(|selection| selection.face_run)
            .collect(),
    };
    output
        .given_up
        .extend(fbb::give_up_untaken_face_rows(ctx, main, &taken)?);
    Ok(Some(output))
}

fn is_standard_population_owned_id(id: &str) -> bool {
    id.starts_with("catia:standard:") || id.starts_with("catia:consolidated:weighted-")
}

type SharedProvenanceKey = (String, String, Option<u64>, Option<String>);

fn shared_provenance_key(
    id: &str,
    stream: &str,
    offset: Option<u64>,
    tag: Option<&str>,
) -> SharedProvenanceKey {
    let prefix = id.split_once('#').map_or(id, |(head, _)| head);
    (
        prefix.to_owned(),
        stream.to_owned(),
        offset,
        tag.map(str::to_owned),
    )
}

fn rescope_any_population_id(text: &str, scope: &str) -> String {
    let mut parts = text.splitn(3, ':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), Some(b), Some(rest)) => format!("{a}:{b}:{scope}/{rest}"),
        _ => text.to_owned(),
    }
}

fn collect_shared_provenance_index(
    annotations: &Annotations,
) -> HashMap<SharedProvenanceKey, String> {
    let mut index = HashMap::new();
    for (id, prov) in &annotations.provenance {
        let id = id.as_str();
        if !is_standard_population_owned_id(id) {
            index
                .entry(shared_provenance_key(
                    id,
                    prov.stream(),
                    prov.offset,
                    prov.tag.as_deref(),
                ))
                .or_insert_with(|| id.to_owned());
        }
    }
    index
}

fn prepare_population_shared_remap(
    population: &CadIr,
    annotations: &Annotations,
    scope: &str,
    shared_index: &mut HashMap<SharedProvenanceKey, String>,
) -> (HashMap<String, String>, HashSet<String>) {
    let mut remap = HashMap::new();
    let mut extra_retained = HashSet::new();
    for (id, prov) in &annotations.provenance {
        let id = id.as_str();
        if is_standard_population_owned_id(id) {
            continue;
        }
        let key = shared_provenance_key(id, prov.stream(), prov.offset, prov.tag.as_deref());
        if let Some(canonical) = shared_index.get(&key) {
            if canonical != id {
                remap.insert(id.to_owned(), canonical.clone());
            }
        }
    }
    for surface in &population.geometry.surfaces {
        let id = surface.id.as_str();
        if is_standard_population_owned_id(id) || remap.contains_key(id) {
            continue;
        }
        let already_in_merged = annotations.provenance.get(id).is_some_and(|prov| {
            shared_index.contains_key(&shared_provenance_key(
                id,
                prov.stream(),
                prov.offset,
                prov.tag.as_deref(),
            ))
        });
        if already_in_merged {
            continue;
        }
        let rescoped = rescope_any_population_id(id, scope);
        extra_retained.insert(id.to_owned());
        remap.insert(id.to_owned(), rescoped.clone());
        if let Some(prov) = annotations.provenance.get(id) {
            shared_index.insert(
                shared_provenance_key(id, prov.stream(), prov.offset, prov.tag.as_deref()),
                rescoped,
            );
        }
    }
    (remap, extra_retained)
}

fn retain_standard_population_model(ir: &mut CadIr, extra_retained: &HashSet<String>) {
    macro_rules! retain_standard {
        ($home:ident: $($field:ident),+ $(,)?) => {
            $(ir.$home.$field.retain(|entity| {
                let id = entity.identity();
                is_standard_population_owned_id(id) || extra_retained.contains(id)
            });)+
        };
    }
    retain_standard!(
        geometry:
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves,
    );
    retain_standard!(
        model:
        assets,
        product_definitions,
        occurrences,
        drawings,
        tessellations,
        appearances,
        appearance_bindings,
        attributes,
        pmi,
        presentation_layers,
    );
}

/// Move the charges of a population's give-ups, and the notes naming records
/// dropped with them, into the merged report under the population's scope.
fn merge_population_give_ups(
    merged: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    scope: &str,
) -> Result<(), CodecError> {
    for mut loss in losses {
        if cadmpeg_ir::unknown::part::gives_up(&loss.code)
            || cadmpeg_ir::unknown::part::needs(&loss).is_some()
        {
            cadmpeg_ir::unknown::part::rescope_give_up(&mut loss, |id| {
                Ok(rescope_standard_id(id, scope))
            })?;
            merged.push(loss);
        }
    }
    Ok(())
}

fn rescope_standard_id(text: &str, scope: &str) -> String {
    if let Some(rest) = text.strip_prefix("catia:standard:") {
        format!("catia:standard:{scope}/{rest}")
    } else if let Some(rest) = text.strip_prefix("catia:consolidated:weighted-") {
        format!("catia:consolidated:{scope}/weighted-{rest}")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
struct StandardPopulationScope<'a, 'b> {
    scope: &'a str,
    ctx: &'a DecodeContext<'b>,
}

#[cfg(test)]
impl EntityRewrite for StandardPopulationScope<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error> {
        cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, |id: &str| {
            Ok(rescope_standard_id(id, self.scope))
        })
    }
}

struct StandardPopulationMergeScope<'a, 'b> {
    scope: &'a str,
    remap: &'a HashMap<String, String>,
    ctx: &'a DecodeContext<'b>,
}

impl EntityRewrite for StandardPopulationMergeScope<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error> {
        cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, |id: &str| {
            Ok(self
                .remap
                .get(id)
                .cloned()
                .unwrap_or_else(|| rescope_standard_id(id, self.scope)))
        })
    }
}

fn merge_standard_population_annotations(
    target: &mut Annotations,
    mut source: Annotations,
    scope: &str,
    remap: &HashMap<String, String>,
    extra_retained: &HashSet<String>,
) -> Result<Result<(), cadmpeg_ir::annotations::AnnotationIdentityCollision>, CodecError> {
    // Only standard-owned entities and population-unique support surfaces
    // survive retain_standard_population_model. The first population retains
    // the shared payload and deduplicated carriers.
    let mut keep = |id: &str| is_standard_population_owned_id(id) || extra_retained.contains(id);
    source.retain_provenance(&mut keep);
    let mut annotations = AnnotationBuilder::resume(source);
    annotations.retain_exactness(keep);
    source = annotations.build();
    if let Err(collision) = source.map_ids(|id| {
        Ok(remap
            .get(id)
            .cloned()
            .unwrap_or_else(|| rescope_standard_id(id, scope)))
    })? {
        return Ok(Err(collision));
    }
    Ok(target.append(source))
}

fn try_decode_standard_populations(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    (first, rest): (&StandardPopulationSelection, &[StandardPopulationSelection]),
    refusal: &mut crate::nurbs::LaneRefusals,
    e5_jets: &[crate::families::e5::records::E5RollingBallJet],
    surface_alias_tags: &HashMap<u32, Option<u32>>,
    shared: &StandardSharedConsolidated<'_>,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    let Some(mut merged) = try_decode_standard_population(
        ctx,
        scan,
        Some(first),
        refusal,
        e5_jets,
        surface_alias_tags,
        shared,
    )?
    else {
        return Ok(None);
    };
    let mut outputs = Vec::new();

    for selection in rest {
        let Some(output) = try_decode_standard_population(
            ctx,
            scan,
            Some(selection),
            refusal,
            e5_jets,
            surface_alias_tags,
            shared,
        )?
        else {
            return Ok(None);
        };
        outputs.push(output);
    }
    let attached_topology_count = std::iter::once(&merged)
        .chain(outputs.iter())
        .map(|output| {
            output
                .report
                .coverage
                .get("attached_standard_topology_count")
                .copied()
                .unwrap_or_default()
        })
        .sum::<usize>();
    let population_coverage = [
        coverage::ATTEMPTED_STANDARD_TOPOLOGY_COUNT,
        coverage::STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT,
        coverage::STANDARD_TOPOLOGY_NATIVE_ENDPOINT_PAIR_COUNT,
        coverage::STANDARD_TOPOLOGY_EMPTY_ENDPOINT_DOMAIN_COUNT,
        coverage::STANDARD_TOPOLOGY_SINGLETON_ENDPOINT_DOMAIN_COUNT,
        coverage::STANDARD_TOPOLOGY_MULTIPLE_ENDPOINT_DOMAIN_COUNT,
        coverage::STANDARD_TOPOLOGY_ENDPOINT_DOMAIN_CHOICE_COUNT,
    ]
    .map(|key| {
        (
            key,
            std::iter::once(&merged)
                .chain(outputs.iter())
                .map(|output| {
                    output
                        .report
                        .coverage
                        .get(key.as_str())
                        .copied()
                        .unwrap_or_default()
                })
                .sum::<usize>(),
        )
    });
    let population_count = 1 + rest.len();
    let admitted_face_rows = std::iter::once(first)
        .chain(rest.iter())
        .map(|selection| selection.records.len())
        .sum::<usize>();
    let all_fbb_rows_admitted =
        population_count == scan.census.fbb_runs && admitted_face_rows == scan.census.fbb_face_rows;
    let all_topologies_attached = attached_topology_count == population_count;

    let mut shared_provenance_index = collect_shared_provenance_index(&merged.annotations);
    for (index, output) in outputs.into_iter().enumerate() {
        merged.admitted_model_entities += output.admitted_model_entities;
        let scope = format!("population-{}", index + 1);
        let mut population = output.ir;
        let (remap, extra_retained) = prepare_population_shared_remap(
            &population,
            &output.annotations,
            &scope,
            &mut shared_provenance_index,
        );
        retain_standard_population_model(&mut population, &extra_retained);
        let mut rewriter = StandardPopulationMergeScope {
            scope: &scope,
            remap: &remap,
            ctx,
        };
        match merged
            .ir
            .geometry
            .extend_rewritten(population.geometry, &mut rewriter)
            .and_then(|()| {
                merged
                    .ir
                    .model
                    .extend_rewritten(population.model, &mut rewriter)
            })
            .map_err(CodecError::from)
        {
            Ok(()) => {}
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => return Ok(None),
        }
        if let Err(error) = merge_standard_population_annotations(
            &mut merged.annotations,
            output.annotations,
            &scope,
            &remap,
            &extra_retained,
        )? {
            refusal.push_annotation_collision(&error);
            return Ok(None);
        }
        if output.report.transfer.geometry_transferred() {
            merged.report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            );
        }
        merge_population_give_ups(&mut merged.report.losses, output.report.losses, &scope)?;
        merged.given_up.extend(output.given_up);
    }

    for (key, value) in population_coverage {
        merged.report.coverage.record(key, value);
    }
    merged
        .report
        .coverage
        .record(coverage::STANDARD_FBB_RUN_COUNT, scan.census.fbb_runs);
    merged.report.coverage.record(
        coverage::STANDARD_FBB_CANDIDATE_FACE_ROW_COUNT,
        scan.census.fbb_face_rows,
    );
    merged.report.coverage.record(
        coverage::STANDARD_FBB_ADMITTED_FACE_ROW_COUNT,
        admitted_face_rows,
    );
    merged.report.coverage.record(
        coverage::STANDARD_FBB_WITHHELD_FACE_ROW_COUNT,
        scan.census.fbb_face_rows - scan.census.fbb_face_rows.min(admitted_face_rows),
    );
    merged.report.coverage.record(
        coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT,
        attached_topology_count,
    );

    merged.report.losses.retain(|loss| {
        !matches!(
            loss.code.local_code(),
            "topology.fbb-rows-withheld"
                | "geometry.carrier-summary"
                | "geometry.unresolved-carriers"
        )
    });
    if !all_fbb_rows_admitted {
        merged
            .report
            .losses
            .push(CatiaLossCode::TopologyFbbRowsWithheld.note(format!(
                "{} candidate FBB face row(s) in {} marker group(s) were not admitted to the \
                 standard topology population; only {} row(s) have source-closed population \
                 bindings.",
                scan.census.fbb_face_rows - scan.census.fbb_face_rows.min(admitted_face_rows),
                scan.census.fbb_runs,
                admitted_face_rows,
            )));
    }
    if !all_topologies_attached {
        merged
            .report
            .losses
            .push(CatiaLossCode::TopologyBoundaryGraphNotEmitted.note(format!(
                "The B-rep boundary graph was emitted for {attached_topology_count} of \
             {population_count} source-closed standard populations."
            )));
    }
    let mut typed = TypedCounts::default();
    for surface in &merged.ir.geometry.surfaces {
        typed.record(&surface.geometry);
    }
    merged
        .report
        .losses
        .push(CatiaLossCode::GeometryCarrierSummary.note(format!(
        "{} vertex point(s) were decoded verbatim from `05 08 01` records (3×f32 LE, millimetres, \
         identity world placement) and {} analytic surface carrier(s) were decoded from \
         `SurfacicReps` `00 33` records: {} plane, {} cylinder, {} cone, {} sphere, {} torus.",
        merged.ir.geometry.vertices.len(),
        typed.total(),
        typed.plane,
        typed.cylinder,
        typed.cone,
        typed.sphere,
        typed.torus,
    )));
    crate::assemble::insert_unresolved_carrier_loss(&merged.ir, &mut merged.report.losses);
    Ok(Some(merged))
}

fn try_decode_standard_population(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    selection: Option<&StandardPopulationSelection>,
    refusal: &mut crate::nurbs::LaneRefusals,
    e5_jets: &[crate::families::e5::records::E5RollingBallJet],
    surface_alias_tags: &HashMap<u32, Option<u32>>,
    shared: &StandardSharedConsolidated<'_>,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    (|| -> Option<Result<FamilyOutput, cadmpeg_core::CodecError>> {
    macro_rules! admitted {
        ($value:expr) => {
            match $value {
                Ok(value) => value,
                Err(error) => return Some(Err(error)),
            }
        };
    }
    let mut admission = FamilyEntityAdmission::new(ctx);
    let work_budget = cadmpeg_core::decode::WorkBudget::new(mesh_quotient::MAX_MESH_CONSTRAINT_OPERATIONS);
    let brep = scan.brep.as_ref()?;
    let default_spine = scan.main_data_stream().unwrap_or(brep);
    let standard_spine = selection.map_or(default_spine, |selection| selection.spine.as_slice());
    let edge_table_form = selection.map_or_else(
        || match scan.variant {
            Variant::FbbOnly => EdgeTableForm::FbbOnly,
            _ => EdgeTableForm::Standard,
        },
        |selection| selection.edge_table_form,
    );
    if !work_budget.charge() {
        return None;
    }
    let sources = shared.sources;
    let consolidated_records = shared.consolidated_records;
    let shared_journal = &shared.journal;
    let vertex_points = match edge_table_form {
        EdgeTableForm::FbbOnly => fbb::fbb_only_vertex_points(standard_spine),
        EdgeTableForm::Standard => match fbb::standard_vertex_points(ctx, standard_spine) {
            Ok(points) => points,
            Err(error) => return Some(Err(error)),
        },
    };
    let points = vertex_points.unwrap_or_default();
    let vertex_roster = match selection {
        Some(selection) => selection.vertex_roster.clone(),
        None => crate::families::standard::records::standard_vertex_roster(brep, points.len())
            .or_else(|| {
                crate::families::standard::records::standard_vertex_roster(&scan.data, points.len())
            }),
    };
    let face_count = if let Some(selection) = selection {
        selection.records.len()
    } else {
        match fbb::standard_face_count(ctx, standard_spine) {
            Ok(count) => count.unwrap_or_default(),
            Err(error) => return Some(Err(error)),
        }
    };
    let records = if let Some(selection) = selection {
        selection.records.clone()
    } else {
        let parsed = crate::families::standard::records::standard_surface_records(brep, face_count);
        if let Some(records) = parsed {
            records
        } else {
            let prefixes = crate::families::standard::records::surface_prefixes(brep);
            let mut records = Vec::new();
            for prefix in prefixes {
                records.push(crate::families::standard::records::StandardSurfaceRecord::Analytic(prefix));
            }
            records
        }
    };
    let analytic_record_count = records
        .iter()
        .filter(|record| {
            matches!(
                record,
                crate::families::standard::records::StandardSurfaceRecord::Analytic(_)
            )
        })
        .count();
    let mut freeform_tags = HashSet::new();
    for record in &records {
        if let crate::families::standard::records::StandardSurfaceRecord::Freeform { tag, .. } = record {
            freeform_tags.insert(*tag);
        }
    }
    let standard_edge_count = if let Some(selection) = selection {
        (!selection.supports.is_empty()).then_some(selection.supports.len())
    } else {
        let count = if edge_table_form == EdgeTableForm::FbbOnly {
            fbb::fbb_only_edge_count(standard_spine)
        } else {
            match fbb::standard_edge_count(ctx, standard_spine) {
                Ok(count) => count,
                Err(error) => return Some(Err(error)),
            }
        };
        count.filter(|count| *count > 0)
    };
    let curve_supports = if let Some(selection) = selection {
        selection.supports.clone()
    } else {
        match crate::families::standard::records::standard_curve_supports(ctx, brep, face_count, standard_edge_count) {
            Ok(supports) => supports,
            Err(error) => return Some(Err(error)),
        }
    };
    let mut edge_tags = HashSet::new();
    for support in &curve_supports {
        edge_tags.insert(support.tag);
    }
    let selected_face_tags = records.iter().map(|record| match record {
        StandardSurfaceRecord::Analytic(prefix) => prefix.target,
        StandardSurfaceRecord::Freeform { tag, .. } => *tag,
    }).collect::<BTreeSet<_>>();
    let selected_face_tags = (selected_face_tags.len() == records.len()).then_some(&selected_face_tags);
    let mut object_evidence = match standard_object_evidence(
        ctx,
        scan,
        &freeform_tags,
        &edge_tags,
        selected_face_tags,
        consolidated_records,
        refusal,
    ) {
        Ok(evidence) => evidence,
        Err(error) => return Some(Err(error)),
    };
    let standard_limit_curve_count = object_evidence.limit_curves.len();
    let revolution_record_count = crate::families::b2::records::b2_revolutions_from_records(
        &scan.data,
        consolidated_records,
    )
    .count();
    let face_frame_vectors = match fbb::standard_face_frame_vectors(ctx, standard_spine, records.len()) {
        Ok(vectors) => vectors,
        Err(error) => return Some(Err(error)),
    };
    let mut curved_surfaces = Vec::new();
    for record in &records {
        let surface = match record {
            crate::families::standard::records::StandardSurfaceRecord::Analytic(prefix)
                if prefix.kind != AnalyticSurfaceKind::Plane =>
            {
                crate::families::standard::records::decode_curved(brep, prefix)
            }
            crate::families::standard::records::StandardSurfaceRecord::Analytic(_)
            | crate::families::standard::records::StandardSurfaceRecord::Freeform { .. } => None,
        };
        curved_surfaces.push(surface);
    }
    let refined_analytic_surfaces = refine_consolidated_analytic_surfaces(&scan.data, consolidated_records, &mut curved_surfaces);
    let mut plane_normals = standard_plane_normals_from_face_frames(&records, &face_frame_vectors);
    let mut inferred_plane_normals = HashSet::new();
    let journal_planes = crate::families::freeform::standard_carriers::recover_missing_plane_normals(
        &scan.data,
        sources,
        consolidated_records,
        shared_journal,
        brep,
        &records,
        (&mut plane_normals, &mut inferred_plane_normals),
    );
    let plane_rows = crate::families::standard::records::plane_params(brep, &records, &plane_normals);
    let mut planes = HashMap::new();
    for plane in plane_rows {
        planes.insert(plane.target, plane);
    }
    let mut face_bounds = Vec::new();
    for record in &records {
        let bounds = crate::families::standard::records::standard_face_bounds(brep, record);
        face_bounds.push(bounds);
    }
    let mut freeform_geometries = std::mem::take(&mut object_evidence.surface_geometries);
    let e5_freeform_geometries = match associate_standard_freeform_e5_surfaces(&records, &scan.data, refusal) {
        Ok(geometries) => geometries,
        Err(error) => return Some(Err(error)),
    };
    let mut e5_freeform_tags = HashSet::new();
    for (tag, geometry) in e5_freeform_geometries {
        freeform_geometries.insert(tag, geometry);
        e5_freeform_tags.insert(tag);
    }
    let mut freeform_procedural_surfaces = std::mem::take(&mut object_evidence.procedural_surfaces);
    let e5_freeform_procedural_surfaces = associate_standard_freeform_e5_rolling_ball_jets(&records, &scan.data, e5_jets);
    for (tag, procedure) in e5_freeform_procedural_surfaces {
        match freeform_procedural_surfaces.get(&tag) {
            Some(existing) if existing != &procedure => {
                freeform_procedural_surfaces.remove(&tag);
            }
            Some(_) => {}
            None => {
                freeform_procedural_surfaces.insert(tag, procedure);
            }
        }
    }
    let unresolved_freeform_record_count = records
        .iter()
        .filter(|record| {
            matches!(
                record,
                crate::families::standard::records::StandardSurfaceRecord::Freeform { tag, .. }
                    if !freeform_geometries.contains_key(tag)
                        && !freeform_procedural_surfaces.contains_key(tag)
            )
        })
        .count();
    if points.is_empty() && records.is_empty() {
        return None;
    }
    let mut ir = CadIr::empty();
    let mut annotations = AnnotationBuilder::new();
    let mut unknowns = Vec::new();
    let payload_index = match preserve_raw_payload(
        ctx,
        &mut unknowns,
        &mut annotations,
        scan,
        admitted!(UnknownId::mint(("catia:payload:unknown#brep-stream").to_owned()).map_err(cadmpeg_core::CodecError::malformed)),
    ) {
        Ok(index) => index,
        Err(error) => return Some(Err(error)),
    };
    let mut surfaces = Vec::new();
    let mut surface_annotations = Vec::new();
    let mut face_bindings = Vec::new();
    let mut procedural_surface_plans = Vec::new();
    let mut decoded_plane_targets = HashSet::new();
    let mut plane_faces = 0usize;
    let mut typed = TypedCounts::default();
    for (i, record) in records.iter().enumerate() {
        let prefix = match record {
            crate::families::standard::records::StandardSurfaceRecord::Analytic(prefix) => prefix,
            crate::families::standard::records::StandardSurfaceRecord::Freeform {
                pos,
                tag,
                forward,
                ..
            } => {
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "standard", "surf"),
                    i, SurfaceId::mint));
                let geometry = freeform_geometries.get(tag).cloned()
                    .unwrap_or(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    }));
                face_bindings.push((id.clone(), *forward, *pos));
                surface_annotations.push((
                    id.clone(),
                    "MainDataStream+SurfacicReps",
                    *pos,
                    ("surfacic_reps_freeform_alias").to_owned(),
                    if freeform_procedural_surfaces.contains_key(tag)
                        || e5_freeform_tags.contains(tag)
                    {
                        Exactness::ByteExact
                    } else if matches!(
                        geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                    ) {
                        Exactness::Unknown
                    } else {
                        Exactness::ByteExact
                    },
                ));
                admitted!(admission.charge());
                surfaces.push(Surface {
                    id: id.clone(),
                    geometry,
                    source_object: Some(admitted!(cgm_source( "carrier", *tag))),
                });
                if let Some(procedure) = admitted!(freeform_procedural_surfaces.get(tag)
                    .map(copy_standard_procedure).transpose()) {
                    procedural_surface_plans.push((i, id, *tag, procedure));
                }
                continue;
            }
        };
        // A bridged plane parameter record contains the same `00 33 32`
        // marker as its SurfacicReps carrier.  One carrier exists per tag.
        if prefix.kind == AnalyticSurfaceKind::Plane
            && !decoded_plane_targets.insert(prefix.target)
        {
            continue;
        }
        let decoded = if prefix.kind == AnalyticSurfaceKind::Plane {
            let approx_plane = planes
                .get(&prefix.target)
                .and_then(crate::families::standard::records::decode_plane);
            select_journal_or_trim_plane(approx_plane, journal_planes.get(&prefix.target))
        } else {
            curved_surfaces[i].clone()
        };
        match decoded {
            Some(geom) => {
                typed.record(&geom);
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "standard", "surf"),
                    i, SurfaceId::mint));
                if let Some(forward) = crate::families::standard::records::face_sense(brep, prefix)
                {
                    let forward = if prefix.kind == AnalyticSurfaceKind::Plane {
                        object_evidence.shell_planes.get(&prefix.target).and_then(|selected| {
                            let plane = planes.get(&prefix.target)?;
                            let neutral_normal = unit_vector(Vector3::from(plane.normal.get()))?;
                            selected.forward_on(neutral_normal, forward)
                        }).unwrap_or(true)
                    } else {
                        forward
                    };
                    face_bindings.push((id.clone(), forward, prefix.pos));
                }
                let (annotation_stream, annotation_offset, annotation_tag) =
                    if let Some(source_pos) = refined_analytic_surfaces.get(&i) {
                        ("consolidated_b2_03", *source_pos,
                            ("consolidated_exact_analytic_surface").to_owned())
                    } else {
                        ("MainDataStream+SurfacicReps", prefix.pos,
                            format!("surfacic_reps_{:02x}", prefix.kind.marker()))
                    };
                let exactness = if prefix.kind == AnalyticSurfaceKind::Plane
                    && inferred_plane_normals.contains(&prefix.target)
                {
                    refusal.push_plane_normal_inferred(prefix.target, prefix.pos);
                    Exactness::Derived
                } else {
                    Exactness::ByteExact
                };
                surface_annotations.push((
                    id.clone(),
                    annotation_stream,
                    annotation_offset,
                    annotation_tag,
                    exactness,
                ));
                admitted!(admission.charge());
                surfaces.push(Surface {
                    id,
                    geometry: geom,
                    source_object: Some(admitted!(cgm_source("carrier", prefix.target))),
                });
            }
            None => {
                if prefix.kind == AnalyticSurfaceKind::Plane {
                    plane_faces += 1;
                }
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "standard", "surf"),
                    i, SurfaceId::mint));
                if let Some(forward) = crate::families::standard::records::face_sense(brep, prefix)
                {
                    face_bindings.push((id.clone(), forward, prefix.pos));
                }
                surface_annotations.push((
                    id.clone(),
                    "MainDataStream+SurfacicReps",
                    prefix.pos,
                    format!("surfacic_reps_{:02x}", prefix.kind.marker()),
                    Exactness::Unknown,
                ));
                admitted!(admission.charge());
                surfaces.push(Surface {
                    id,
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: Some(admitted!(UnknownId::mint(("catia:payload:unknown#brep-stream").to_owned()).map_err(cadmpeg_core::CodecError::malformed))),
                    }),
                    source_object: Some(admitted!(cgm_source("carrier", prefix.target))),
                });
            }
        }
    }

    let mut procedural_supports = HashMap::<u32, SurfaceId>::new();
    let mut extrusion_definitions = HashMap::new();
    for (index, surface, tag, procedure) in procedural_surface_plans {
        let procedural_id = admitted!(crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "standard", "procedural-surf"),
            index, ProceduralSurfaceId::mint));
        let record_bounds = match &procedure {
            StandardSurfaceProcedure::Extrusion(extrusion) => {
                Some(parameter_record_bounds(extrusion.parameter_bounds))
            }
            StandardSurfaceProcedure::Offset {
                parameter_bounds, ..
            } => Some(parameter_record_bounds(*parameter_bounds)),
            StandardSurfaceProcedure::RollingBall { .. }
            | StandardSurfaceProcedure::Revolution(_) => None,
        };
        let (source, carrier, definition, exactness) = match procedure {
            StandardSurfaceProcedure::RollingBall {
                carrier_object_id,
                definition,
                source: procedure_source,
            } => (
                match procedure_source {
                    StandardRollingBallSource::ObjectStreamA8 => "object_stream_a8_03_32",
                    StandardRollingBallSource::E5D8 => "e5_0d_03_d8",
                },
                carrier_object_id,
                *definition,
                Exactness::ByteExact,
            ),
            StandardSurfaceProcedure::Offset {
                carrier_object_id,
                support_object_id,
                support,
                distance,
                parameter_bounds: _,
            } => {
                let support_id = match support {
                    crate::families::b5::transfer::ResolvedOffsetSupport::Geometry(support) => {
                        let source_object = admitted!(cgm_source("surface", support_object_id));
                        if let Some(id) = procedural_supports.get(&support_object_id) {
                            id.clone()
                        } else {
                            let id = admitted!(crate::resource::compose_u32_id(
                                &cadmpeg_ir::identity_namespace!(
                                    "catia",
                                    "standard",
                                    "procedural-support"
                                ),
                                support_object_id, SurfaceId::mint));
                            admitted!(annotate(&mut annotations, &id, "object_stream_b5_03", None, format_args!("surface:{support_object_id:08x}"), Exactness::ByteExact));
                            admitted!(admission.charge());
                            surfaces.push(Surface {
                                id: id.clone(),
                                geometry: support,
                                source_object: Some(source_object),
                            });
                            procedural_supports.insert(support_object_id, id.clone());
                            id
                        }
                    }
                    crate::families::b5::transfer::ResolvedOffsetSupport::Extrusion(extrusion) => {
                        let record_bounds = parameter_record_bounds(extrusion.parameter_bounds);
                        let support_id = admitted!(crate::resource::compose_u32_id(
                            &cadmpeg_ir::identity_namespace!(
                                "catia",
                                "standard",
                                "procedural-support"
                            ),
                            support_object_id, SurfaceId::mint));
                        admitted!(annotate(&mut annotations, &support_id, "object_stream_b5_03_2c", None, format_args!("surface:{support_object_id:08x}"), Exactness::ByteExact));
                        admitted!(admission.charge());
                        surfaces.push(Surface {
                            id: support_id.clone(),
                            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                                record: None,
                            }),
                            source_object: Some(admitted!(cgm_source("surface", support_object_id))),
                        });
                        let definition = match emit_standard_extrusion_definition(&mut ir, &mut annotations, (&mut surfaces, &mut procedural_supports), &mut extrusion_definitions, *extrusion, &mut admission) {
                            Ok(definition) => definition,
                            Err(error) => return Some(Err(error)),
                        };
                        let construction = admitted!(crate::resource::compose_u32_id(
                            &cadmpeg_ir::identity_namespace!(
                                "catia",
                                "standard",
                                "procedural-support-definition"
                            ),
                            support_object_id, ProceduralSurfaceId::mint));
                        let attached = if let Some(surface) =
                            surfaces.iter_mut().find(|surface| surface.id == support_id)
                        {
                            let cache = std::mem::replace(
                                &mut surface.geometry,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                                    record: None,
                                }),
                            );
                            match cache {
                                SurfaceGeometry::Solved(cache) => {
                                    surface.geometry = SurfaceGeometry::Procedural {
                                        construction: construction.clone(),
                                        cache: Some(cache),
                                    };
                                    true
                                }
                                cache @ SurfaceGeometry::Procedural { .. } => {
                                    surface.geometry = cache;
                                    false
                                }
                            }
                        } else {
                            false
                        };
                        if attached {
                            admitted!(admission.charge());
                            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                                construction,
                                definition,
                                Some(record_bounds),
                            ));
                        }
                        procedural_supports.insert(support_object_id, support_id.clone());
                        support_id
                    }
                };
                (
                    "object_stream_b5_03_30",
                    carrier_object_id,
                    ProceduralSurfaceDefinition::Offset(
                        cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                            support_id,
                            distance,
                        ),
                    ),
                    Exactness::Derived,
                )
            }
            StandardSurfaceProcedure::Extrusion(extrusion) => {
                let carrier = extrusion.surface_object_id;
                let definition = match emit_standard_extrusion_definition(&mut ir, &mut annotations, (&mut surfaces, &mut procedural_supports), &mut extrusion_definitions, *extrusion, &mut admission) {
                    Ok(definition) => definition,
                    Err(error) => return Some(Err(error)),
                };
                (
                    "object_stream_b5_03_2c",
                    carrier,
                    definition,
                    Exactness::ByteExact,
                )
            }
            StandardSurfaceProcedure::Revolution(revolution) => {
                let directrix_id = admitted!(crate::resource::compose_u32_id(
                    &cadmpeg_ir::identity_namespace!("catia", "standard", "revolution-profile"),
                    tag, CurveId::mint));
                admitted!(annotate(&mut annotations, &directrix_id, "object_stream_b5_03_2d", None, "profile_curve", Exactness::Derived));
                admitted!(annotations.derived(&directrix_id, "geometry").map_err(cadmpeg_core::CodecError::from));
                admitted!(admission.charge());
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: directrix_id.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        revolution.directrix,
                    )),
                    source_object: None,
                });
                (
                    "object_stream_b5_03_2d",
                    tag,
                    ProceduralSurfaceDefinition::Revolution(cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(directrix_id, (revolution.axis_origin, revolution.axis_direction), revolution.angular_interval, Some(revolution.angular_parameter_interval), Some(revolution.parameter_interval), false, None).ok()?),
                    Exactness::Derived,
                )
            }
        };
        let cacheless = matches!(&definition, ProceduralSurfaceDefinition::RollingBallJet(_));
        let attached = if let Some(surface_record) = surfaces.iter_mut()
            .find(|candidate| candidate.id == surface) {
            if cacheless {
                surface_record.geometry = SurfaceGeometry::Procedural {
                    construction: procedural_id.clone(),
                    cache: None,
                };
                true
            } else if matches!(surface_record.geometry, SurfaceGeometry::Solved(_)) {
                let construction = procedural_id.clone();
                let cache = std::mem::replace(
                    &mut surface_record.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                );
                if let SurfaceGeometry::Solved(cache) = cache {
                    surface_record.geometry = SurfaceGeometry::Procedural {
                        construction,
                        cache: Some(cache),
                    };
                    true
                } else {
                    surface_record.geometry = cache;
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        admitted!(annotate(&mut annotations, &procedural_id, source, None, format_args!("face_object_id:{tag:08x}:result_carrier:{carrier:08x}"), exactness));
        if attached {
            admitted!(admission.charge());
            ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                procedural_id,
                definition,
                record_bounds,
            ));
        }
    }
    ir.geometry.surfaces = surfaces;
    let resolved_consolidated_revolutions =
        crate::families::b2::records::b2_resolved_revolutions_from_records(
            &scan.data,
            consolidated_records,
        );
    let resolved_revolution_count = resolved_consolidated_revolutions.len();
    // The bindings this call returns are read below, through
    // `bind_consolidated_revolution_faces_and_seams`.
    let consolidated_revolutions = match append_consolidated_revolutions(
        &mut ir,
        &mut annotations,
        &resolved_consolidated_revolutions,
        &mut admission,
    ) {
        Ok(bindings) => bindings,
        Err(error) => return Some(Err(error)),
    };

    for (i, p) in points.iter().enumerate() {
        let point_id = admitted!(crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "standard", "pt"),
            i, PointId::mint));
        admitted!(annotate(&mut annotations, &point_id, "MainDataStream+SurfacicReps", None, "vertex_05_08_01", Exactness::ByteExact));
        admitted!(admission.charge());
        let source_object = match vertex_roster.as_ref() {
            Some(roster) => Some(admitted!(cgm_source( "vertex", roster[i]))),
            None => None,
        };
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            *p,
            source_object,
        ));
        let vertex_id = admitted!(crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "standard", "v"),
            i, VertexId::mint));
        admitted!(annotate(&mut annotations, &vertex_id, "MainDataStream+SurfacicReps", None, "vertex_05_08_01", Exactness::ByteExact));
        admitted!(annotations.derived(&vertex_id, "point").map_err(cadmpeg_core::CodecError::from));
        admitted!(admission.charge());
        ir.geometry.vertices.push(Vertex {
            id: vertex_id,
            point: point_id,
            tolerance: None,
        });
    }
    for (id, stream, offset, tag, exactness) in surface_annotations {
        admitted!(annotate(&mut annotations, &id, stream, u64_from_index(offset), tag, exactness));
    }
    let mut topology_ir = std::mem::replace(&mut ir, CadIr::empty());
    let mut topology_annotations = annotations.copy_transaction();
    let faces_built = admitted!(attach_standard_faces(
        ctx,
        &mut topology_ir,
        &mut topology_annotations,
        &face_bindings,
        standard_spine,
        &mut admission,
    ));
    let mut given_up = Vec::new();
    if !faces_built {
        let run = match selection {
            Some(selection) => Some(selection.face_run),
            None => admitted!(fbb::selected_standard_run(ctx, default_spine)),
        };
        if let Some(run) = run {
            given_up = admitted!(fbb::give_up_face_rows(
                ctx,
                default_spine,
                run.rows(),
                "the decode builds no face for the face rows of the run the population takes",
            ));
        }
    }
    let mut bound_standard_limit_curve_count = 0;
    let mut topology_diagnostics = StandardTopologyDiagnostics::default();
    #[cfg(not(test))]
    let topology_budget = cadmpeg_core::decode::WorkBudget::new(mesh_quotient::MAX_MESH_TOPOLOGY_OPERATIONS);
    #[cfg(test)]
    let topology_budget = cadmpeg_core::decode::WorkBudget::new(crate::test_support::standard_topology_limit());
    let consolidated_edge_vertices =
        crate::families::consolidated::allocation::consolidated_edge_vertex_references_with_journal(
            &scan.data,
            sources,
            consolidated_records,
            shared_journal,
        );
    let topology_result = attach_standard_topology(ctx, crate::families::standard::decode::AttachStandardTopologyInputs { ir: &mut topology_ir, annotations: &mut topology_annotations, bindings: &face_bindings, records: &records, face_bounds: &face_bounds, spine: standard_spine, edge_table_form, brep, support_override: selection.map(|selection| selection.supports.as_slice()), source: &scan.data, e5_record_range: scan.e5_record_range.clone(), vertex_roster: vertex_roster.as_deref(), consolidated_edge_vertices: &consolidated_edge_vertices, native_edge_faces: &object_evidence.edge_owner_faces, native_edge_supports: &object_evidence.edge_supports, limit_curves: &object_evidence.limit_curves, work_budget: &topology_budget, diagnostics: &mut topology_diagnostics, bound_limit_curve_count: &mut bound_standard_limit_curve_count, refusal, admission: &mut admission })
    .and_then(|()| {
        neutral_model_is_admissible(ctx, &mut topology_ir, &unknowns).map_err(StandardTopologyError::Codec)?
            .then_some(())
            .ok_or(StandardTopologyError::Semantic(
                StandardTopologyFailure::InadmissibleNeutralModel,
            ))
    });
    let topology_failure = match topology_result {
        Ok(()) => None,
        Err(StandardTopologyError::Semantic(failure)) => Some(failure),
        Err(StandardTopologyError::Codec(error)) => return Some(Err(error)),
    };
    let topology_attached = topology_failure.is_none();
    let given_up_faces: Vec<cadmpeg_ir::ids::FaceId> = match topology_failure {
        Some(_) => topology_ir
            .geometry
            .faces
            .iter()
            .map(|face| face.id.clone())
            .collect(),
        None => Vec::new(),
    };
    if topology_attached {
        ir = topology_ir;
        annotations = topology_annotations.into_retained();
    } else {
        // The candidate adds only topology and native edge-support carriers.
        // Restore the source carriers for the analytic fallback by discarding
        // those candidate-owned rows before moving the model back.
        topology_ir.geometry.bodies.clear();
        topology_ir.geometry.regions.clear();
        topology_ir.geometry.shells.clear();
        topology_ir.geometry.faces.clear();
        topology_ir.geometry.loops.clear();
        topology_ir.geometry.coedges.clear();
        topology_ir.geometry.edges.clear();
        topology_ir.geometry.pcurves.clear();
        topology_ir.geometry.surfaces.retain(|surface| {
            !surface.id.as_str().starts_with("catia:standard:edge-support-surface#")
        });
        topology_ir.geometry.procedural_surfaces.retain(|surface| {
            !surface.id.as_str().starts_with("catia:standard:edge-support-definition#")
        });
        ir = topology_ir;
        let fallback_result = (|| -> Result<(), cadmpeg_core::CodecError> {
            attach_standard_circles(
                &mut ir, &mut annotations, &face_bindings, &curve_supports, &mut admission,
            )?;
            attach_standard_lines(
                &mut ir, &mut annotations, &face_bindings, &curve_supports, &mut admission,
            )?;
            attach_free_vertices(&mut ir, &mut annotations, &mut admission)
        })();
        match fallback_result {
            Ok(()) => {}
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
            Err(_) => return None,
        }
    }
    let fallback_body_metadata = if selection.is_none() && scan.main_data_stream().is_some() {
        let run = match edge_table_form {
            EdgeTableForm::FbbOnly => fbb::largest_fbb_run(default_spine),
            EdgeTableForm::Standard => match fbb::selected_standard_run(ctx, default_spine) {
                Ok(run) => run,
                Err(error) => return Some(Err(error)),
            },
        };
        match run {
            Some(run) => match crate::container::body_metadata::resolve_standard_populations(
                ctx,
                scan,
                &[run.face_start()],
            ) {
                Ok(mut items) => items.pop().flatten(),
                Err(error) => return Some(Err(error)),
            },
            None => None,
        }
    } else {
        None
    };
    if let Some(meta) = selection
        .and_then(|selection| selection.body_metadata.as_ref())
        .or(fallback_body_metadata.as_ref())
    {
        if let Some(body) = ir
            .geometry
            .bodies
            .iter_mut()
            .find(|body| body.id.as_str() == "catia:standard:body#0")
        {
            if let Some(name) = meta.name.as_deref() {
                body.name = Some(name.to_owned());
                admitted!(annotations
                    .derived(&body.id, "name")
                    .map_err(cadmpeg_core::CodecError::from));
            }
            if let Some(visible) = meta.visible {
                body.visible = Some(visible);
                admitted!(annotations
                    .derived(&body.id, "visible")
                    .map_err(cadmpeg_core::CodecError::from));
            }
        }
    }
    let (bound_revolution_face_surface_count, resolved_revolution_seam_curve_count) =
        match bind_consolidated_revolution_faces_and_seams(
            ctx,
            &mut ir,
            &mut annotations,
            &consolidated_revolutions,
        ) {
            Ok(bound) => bound,
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
            Err(_) => return None,
        };
    let mut consolidated_curve_bindings = match append_freeform_surface_pools(
        &mut ir,
        &mut annotations,
        (&scan.data, sources, &scan.edge_blocks),
        consolidated_records,
        surface_alias_tags,
        refusal,
        &mut admission,
    ) {
        Ok(bindings) => bindings,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
        Err(_) => return None,
    };
    let owner_binding_budget =
        cadmpeg_core::decode::WorkBudget::new(mesh_quotient::MAX_MESH_CONSTRAINT_OPERATIONS);
    if let Err(error) = shared.ensure_a5_carriers(&scan.data, refusal) {
        return match error {
            error @ cadmpeg_core::CodecError::ResourceLimit(_) => Some(Err(error)),
            _ => None,
        };
    }
    let a5_carriers_ref = shared.a5_carriers.borrow();
    let a5_carriers = a5_carriers_ref.as_deref().unwrap_or(&[]);
    consolidated_curve_bindings.standard_face_surfaces += match bind_standard_a5_owner_surfaces(
        ctx,
        &mut ir,
        &mut annotations,
        StandardConsolidatedSource {
            data: &scan.data,
            records: consolidated_records,
        },
        &face_bounds,
        &owner_binding_budget,
        a5_carriers,
    ) {
        Ok(bound) => bound,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
        Err(_) => return None,
    };
    consolidated_curve_bindings.standard_face_surfaces +=
        match crate::families::freeform::standard_carriers::bind_journal_standard_surfaces(
            ctx,
            &mut ir,
            &mut annotations,
            crate::families::freeform::standard_carriers::JournalCarrierSource {
                data: &scan.data,
                sources,
                records: consolidated_records,
                journal: shared_journal,
                a5_carriers,
            },
            refusal,
        ) {
            Ok(bound) => bound,
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
            Err(_) => return None,
        };
    consolidated_curve_bindings.standard_face_surfaces +=
        match counted_owner::bind_counted_owner_surfaces(
            ctx,
            &mut ir,
            &mut annotations,
            StandardConsolidatedSource {
                data: &scan.data,
                records: consolidated_records,
            },
            &face_bounds,
            &owner_binding_budget,
            a5_carriers,
        ) {
            Ok(bound) => bound,
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
            Err(_) => return None,
        };
    shared.ensure_owners(&scan.data);
    let shared_owners_ref = shared.owners.borrow();
    let shared_owners = shared_owners_ref.as_ref()?;
    let weighted = match crate::families::freeform::weighted_edges::attach_with_journal(
        &mut ir,
        &mut annotations,
        &crate::families::freeform::weighted_edges::WeightedEdgesSource {
            data: &scan.data,
            sources,
            records: consolidated_records,
            journal: shared_journal,
            owners: shared_owners,
        },
        a5_carriers,
        refusal,
        &mut admission,
    ) {
        Ok(weighted) => weighted,
        Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
        Err(_) => return None,
    };
    if let Err(error) = planar_domains::repair(ctx, &mut ir, refusal) {
        return Some(Err(error));
    }
    if let Err(error) = edge_geometry::cylindrical_arcs::repair_ir_revolution_winding(
        ctx,
        &mut ir,
        &mut annotations,
        refusal,
    ) {
        return Some(Err(error));
    }
    consolidated_curve_bindings.standard_edges += weighted.edges;
    consolidated_curve_bindings.standard_face_pcurves += weighted.pcurves;
    let source_jet_pcurves =
        match crate::families::freeform::owner_pcurves::attach_in_sources_with_journal(
            &mut ir,
            &mut annotations,
            &crate::families::freeform::owner_pcurves::OwnerPcurvesSource {
                data: &scan.data,
                records: consolidated_records,
                journal: shared_journal,
                owners: shared_owners,
            },
            refusal,
            &mut admission,
        ) {
            Ok(source_jet_pcurves) => source_jet_pcurves,
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
            Err(_) => return None,
        };
    consolidated_curve_bindings.standard_face_pcurves += source_jet_pcurves.pcurves;
    if topology_attached && source_jet_pcurves.pcurves > 0 {
        let mut sphere_surfaces = HashSet::<&SurfaceId>::new();
        for surface in &ir.geometry.surfaces {
            if matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
            ) {
                sphere_surfaces.insert(&surface.id);
            }
        }
        if !sphere_surfaces.is_empty() {
            let mut sphere_faces = HashSet::<&FaceId>::new();
            for face in &ir.geometry.faces {
                if sphere_surfaces.contains(&face.surface) {
                    sphere_faces.insert(&face.id);
                }
            }
            let mut sphere_loops = HashSet::<&LoopId>::new();
            for loop_ in &ir.geometry.loops {
                if sphere_faces.contains(&loop_.face) {
                    sphere_loops.insert(&loop_.id);
                }
            }
            let mut edge_sphere_coedge_pcurves = HashMap::<&EdgeId, (usize, bool)>::new();
            for coedge in &ir.geometry.coedges {
                if sphere_loops.contains(&coedge.owner_loop) {
                    let entry = edge_sphere_coedge_pcurves
                        .entry(&coedge.edge)
                        .or_insert((0, true));
                    entry.0 += 1;
                    entry.1 &= !coedge.pcurves.is_empty();
                }
            }
            for (edge_id, &(count, all_have)) in &edge_sphere_coedge_pcurves {
                if count > 0 && all_have {
                    if let Some(provenance) =
                        annotations.annotations().provenance.get(edge_id.as_str())
                    {
                        if let Some(offset) =
                            provenance.offset.and_then(|offset| usize::try_from(offset).ok())
                        {
                            refusal.remove_pcurve_circle_plane_mismatch(offset);
                        }
                    }
                }
            }
        }
    }
    if topology_attached {
        if let Err(error) =
            crate::families::standard::shell_gauge::orient_closed_shell_gauges(ctx, &mut ir)
        {
            return Some(Err(error));
        }
    }
    if let Err(error) = link_payload_carriers(&ir, &mut unknowns[payload_index], &mut annotations) {
        return Some(Err(error));
    }
    let annotations = annotations.build();

    let (Some(face_local_freeform), Some(unbound_revolution), Some(withheld_face_rows)) = (
        unresolved_freeform_record_count
            .checked_sub(bound_revolution_face_surface_count)
            .and_then(|count| count.checked_sub(consolidated_curve_bindings.standard_face_surfaces)),
        revolution_record_count.checked_sub(resolved_revolution_count),
        scan.census.fbb_face_rows.checked_sub(face_count),
    ) else {
        return Some(Err(cadmpeg_core::CodecError::malformed(
            "CATIA geometry report counts are inconsistent",
        )));
    };

    let mut report = build_geometry_report(
&ir,
scan,
&typed,
(plane_faces, analytic_record_count),
&crate::assemble::GeometryReportCounts {
            face_local_freeform,
            unbound_revolution,
            admitted_standard_face_rows: face_count,
        },
topology_failure.map(StandardTopologyFailure::message));
    if let Some(failure) = topology_failure {
        let code = CatiaLossCode::TopologyBoundaryGraphNotEmitted.kind();
        report.losses.extend(given_up_faces.into_iter().map(|face| {
            cadmpeg_ir::unknown::part::GivenUpRecord::new(
                face,
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                format_args!("{code}: {}", failure.message()),
            )
            .loss()
        }));
    }
    if consolidated_curve_bindings.rechart_numeric_failures != 0 {
        report.losses.push((CatiaLossCode::GeometryPcurveRechartNonFinite).note(format!(
            "{} pcurve rechart attempts produced non-finite coordinates; native records remain retained",
            consolidated_curve_bindings.rechart_numeric_failures,
        )));
    }
    if source_jet_pcurves.unresolved_source_uses != 0 {
        report.losses.push(CatiaLossCode::GeometryPcurveSourceUseUntransferred.note(format!(
            "{} source-owned spherical pcurve use(s) lacked a complete A20/A25 boundary binding",
            source_jet_pcurves.unresolved_source_uses,
        )));
    }
    if source_jet_pcurves.unresolved_existing_uses != 0 {
        report.losses.push(CatiaLossCode::GeometryPcurveSourceUseUntransferred.note(format!(
            "{} source-owned spherical pcurve use(s) retained their existing coedge bindings",
            source_jet_pcurves.unresolved_existing_uses,
        )));
    }
    if source_jet_pcurves.unresolved_identity_collisions != 0 {
        report.losses.push(CatiaLossCode::SourceAnnotationCollision.note(format!(
            "{} source-owned spherical pcurve identity collision(s) were withheld",
            source_jet_pcurves.unresolved_identity_collisions,
        )));
    }
    report.coverage.record(crate::coverage::ATTEMPTED_STANDARD_TOPOLOGY_COUNT, usize::from(true));
    report.coverage.record(crate::coverage::STANDARD_FBB_RUN_COUNT, scan.census.fbb_runs);
    report.coverage.record(crate::coverage::STANDARD_FBB_CANDIDATE_FACE_ROW_COUNT, scan.census.fbb_face_rows);
    report.coverage.record(crate::coverage::STANDARD_FBB_ADMITTED_FACE_ROW_COUNT, face_count);
    report.coverage.record(crate::coverage::STANDARD_FBB_WITHHELD_FACE_ROW_COUNT, withheld_face_rows);
    report.coverage.record(crate::coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT, usize::from(topology_attached));
    for failure in StandardTopologyFailure::ALL {
        report.coverage.record(failure.coverage_key(), usize::from(topology_failure == Some(failure)));
    }
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT, topology_diagnostics.curve_supports);
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_NATIVE_ENDPOINT_PAIR_COUNT, topology_diagnostics.native_endpoint_pairs);
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_EMPTY_ENDPOINT_DOMAIN_COUNT, topology_diagnostics.empty_endpoint_domains);
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_SINGLETON_ENDPOINT_DOMAIN_COUNT, topology_diagnostics.singleton_endpoint_domains);
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_MULTIPLE_ENDPOINT_DOMAIN_COUNT, topology_diagnostics.multiple_endpoint_domains);
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_ENDPOINT_DOMAIN_CHOICE_COUNT, topology_diagnostics.endpoint_domain_choices);
    for (key, rejection) in [
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INPUT_STRUCTURE_COUNT,
            mesh_quotient::MeshCandidateRejection::InputStructure,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INPUT_CARDINALITY_COUNT,
            mesh_quotient::MeshCandidateRejection::InputCardinality,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_FACE_BOUNDARY_CARDINALITY_COUNT,
            mesh_quotient::MeshCandidateRejection::FaceBoundaryCardinality,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_PORT_CARDINALITY_COUNT,
            mesh_quotient::MeshCandidateRejection::PortCardinality,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_QUOTIENT_PREPARATION_COUNT,
            mesh_quotient::MeshCandidateRejection::QuotientPreparation,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_EDGE_CLASS_CONSTRAINT_COUNT,
            mesh_quotient::MeshCandidateRejection::EdgeClassConstraint,
        ),
    ] {
        report.coverage.record(key, usize::from(
                topology_diagnostics.mesh_failure
                    == Some(mesh_quotient::MeshCandidateFailure::Rejected(rejection)),
            ));
    }
    let endpoint_incidence_rejection = match topology_diagnostics.mesh_failure {
        Some(mesh_quotient::MeshCandidateFailure::Rejected(
            mesh_quotient::MeshCandidateRejection::EndpointIncidence(rejection),
        )) => Some(rejection),
        _ => None,
    };
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_ENDPOINT_INCIDENCE_COUNT, usize::from(endpoint_incidence_rejection.is_some()));
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_ENDPOINT_INCIDENCE_NO_ASSIGNMENT_COUNT, usize::from(matches!(
            endpoint_incidence_rejection,
            Some(mesh_quotient::MeshEndpointIncidenceRejection::NoAssignment(
                _
            ))
        )));
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_ENDPOINT_INCIDENCE_BOUNDARY_RECONSTRUCTION_COUNT, usize::from(
            endpoint_incidence_rejection
                == Some(mesh_quotient::MeshEndpointIncidenceRejection::BoundaryReconstruction),
        ));
    let incidence_rejection = endpoint_incidence_rejection.and_then(|rejection| match rejection {
        mesh_quotient::MeshEndpointIncidenceRejection::NoAssignment(rejection) => Some(rejection),
        mesh_quotient::MeshEndpointIncidenceRejection::BoundaryReconstruction => None,
    });
    for (key, rejection) in [
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INCIDENCE_INPUT_SHAPE_COUNT,
            crate::solve::incidence::IncidenceRejection::InputShape,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INCIDENCE_CHOICE_PRUNING_COUNT,
            crate::solve::incidence::IncidenceRejection::ChoicePruning,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INCIDENCE_FIXED_ASSIGNMENT_COUNT,
            crate::solve::incidence::IncidenceRejection::FixedAssignment,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INCIDENCE_COMPONENT_DOMAIN_COUNT,
            crate::solve::incidence::IncidenceRejection::ComponentDomain,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_REJECTION_INCIDENCE_COMPONENT_COMPOSITION_COUNT,
            crate::solve::incidence::IncidenceRejection::ComponentComposition,
        ),
    ] {
        report
            .coverage
            .record(key, usize::from(incidence_rejection == Some(rejection)));
    }
    for (key, ambiguity) in [
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_AMBIGUITY_COORDINATE_ROOT_CLOSURE_COUNT,
            mesh_quotient::MeshCandidateAmbiguity::CoordinateRootClosure,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_AMBIGUITY_ENDPOINT_RESOLUTION_COUNT,
            mesh_quotient::MeshCandidateAmbiguity::EndpointResolution,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_AMBIGUITY_DISTINCT_TOPOLOGY_SOLUTIONS_COUNT,
            mesh_quotient::MeshCandidateAmbiguity::DistinctTopologySolutions,
        ),
    ] {
        report.coverage.record(key, usize::from(
                topology_diagnostics.mesh_failure
                    == Some(mesh_quotient::MeshCandidateFailure::Ambiguous(ambiguity)),
            ));
    }
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_MESH_EXHAUSTION_QUOTIENT_PREPARATION_COUNT, 0);
    for (key, exhaustion) in [
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_EXHAUSTION_INCIDENCE_ENUMERATION_COUNT,
            mesh_quotient::MeshCandidateExhaustion::IncidenceEnumeration,
        ),
        (
            crate::coverage::STANDARD_TOPOLOGY_MESH_EXHAUSTION_ENDPOINT_RESOLUTION_COUNT,
            mesh_quotient::MeshCandidateExhaustion::EndpointResolution,
        ),
    ] {
        report.coverage.record(key, usize::from(
                topology_diagnostics.mesh_failure
                    == Some(mesh_quotient::MeshCandidateFailure::Exhausted(exhaustion)),
            ));
    }
    report.coverage.record(crate::coverage::REFINED_CONSOLIDATED_ANALYTIC_SURFACE_COUNT, refined_analytic_surfaces.len());
    report.coverage.record(crate::coverage::DECODED_STANDARD_LIMIT_CURVE_COUNT, standard_limit_curve_count);
    report.coverage.record(crate::coverage::BOUND_STANDARD_LIMIT_CURVE_COUNT, bound_standard_limit_curve_count);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_REVOLUTION_FACE_SURFACE_COUNT, bound_revolution_face_surface_count);
    report.coverage.record(crate::coverage::RESOLVED_CONSOLIDATED_REVOLUTION_SEAM_CURVE_COUNT, resolved_revolution_seam_curve_count);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_STANDARD_EDGE_COUNT, consolidated_curve_bindings.standard_edges);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_PARTNER_SUPPORT_COUNT, consolidated_curve_bindings.partner_supports);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_PARTNER_FACE_PCURVE_PAIR_COUNT, consolidated_curve_bindings.partner_face_pcurve_pairs);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_STANDARD_FACE_SURFACE_COUNT, consolidated_curve_bindings.standard_face_surfaces);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_STANDARD_FACE_PCURVE_COUNT, consolidated_curve_bindings.standard_face_pcurves);
    Some(Ok(FamilyOutput {
        ir,
        report,
        annotations,
        unknowns,
        given_up,
        admitted_model_entities: admission.admitted(),
    }))
    })()
    .transpose()
}

#[derive(Default)]
pub(in crate::families::standard) struct StandardObjectEvidence {
    pub(super) surface_geometries: HashMap<u32, SurfaceGeometry>,
    pub(super) procedural_surfaces: HashMap<u32, StandardSurfaceProcedure>,
    pub(super) edge_owner_faces: HashMap<u32, HashSet<u32>>,
    edge_supports: HashMap<u32, StandardEdgeSupport>,
    shell_planes: BTreeMap<u32, crate::families::b5::graph::shell_orientation::SelectedShellPlane>,
    limit_curves: Vec<NurbsCurve>,
}

#[derive(Default)]
struct StandardTopologyDiagnostics {
    curve_supports: usize,
    native_endpoint_pairs: usize,
    empty_endpoint_domains: usize,
    singleton_endpoint_domains: usize,
    multiple_endpoint_domains: usize,
    endpoint_domain_choices: usize,
    mesh_failure: Option<mesh_quotient::MeshCandidateFailure>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StandardTopologyFailure {
    NoCurveSupports,
    EdgeFaceAssignment,
    MissingFaceSurface,
    ConflictingNativeEndpoints,
    NativeEndpointPropagation,
    EmptyEndpointDomain,
    NoTopologySolution,
    AmbiguousTopologySolution,
    TopologySearchExhausted,
    InvalidTopologySolution,
    InadmissibleNeutralModel,
}

enum StandardTopologyError {
    Semantic(StandardTopologyFailure),
    Codec(cadmpeg_core::CodecError),
}

impl From<StandardTopologyFailure> for StandardTopologyError {
    fn from(failure: StandardTopologyFailure) -> Self {
        Self::Semantic(failure)
    }
}

impl From<cadmpeg_core::decode::ResourceLimit> for StandardTopologyError {
    fn from(limit: cadmpeg_core::decode::ResourceLimit) -> Self {
        Self::Codec(limit.into())
    }
}

impl StandardTopologyFailure {
    const ALL: [Self; 11] = [
        Self::NoCurveSupports,
        Self::EdgeFaceAssignment,
        Self::MissingFaceSurface,
        Self::ConflictingNativeEndpoints,
        Self::NativeEndpointPropagation,
        Self::EmptyEndpointDomain,
        Self::NoTopologySolution,
        Self::AmbiguousTopologySolution,
        Self::TopologySearchExhausted,
        Self::InvalidTopologySolution,
        Self::InadmissibleNeutralModel,
    ];

    /// Classify a candidate that no topology solver completed.
    ///
    /// An exhausted local search slice leaves the candidate without topology.
    fn unsolved(
        search_exhausted: bool,
        mesh_failure: Option<mesh_quotient::MeshCandidateFailure>,
    ) -> Self {
        match mesh_failure {
            _ if search_exhausted => Self::TopologySearchExhausted,
            Some(mesh_quotient::MeshCandidateFailure::Exhausted(_)) => {
                Self::TopologySearchExhausted
            }
            Some(mesh_quotient::MeshCandidateFailure::Ambiguous(_)) => {
                Self::AmbiguousTopologySolution
            }
            Some(mesh_quotient::MeshCandidateFailure::Rejected(_)) | None => {
                Self::NoTopologySolution
            }
        }
    }

    const fn coverage_key(self) -> cadmpeg_ir::report::decode::CoverageKey {
        match self {
            Self::NoCurveSupports => coverage::STANDARD_TOPOLOGY_FAILURE_NO_CURVE_SUPPORTS_COUNT,
            Self::EdgeFaceAssignment => {
                coverage::STANDARD_TOPOLOGY_FAILURE_EDGE_FACE_ASSIGNMENT_COUNT
            }
            Self::MissingFaceSurface => {
                coverage::STANDARD_TOPOLOGY_FAILURE_MISSING_FACE_SURFACE_COUNT
            }
            Self::ConflictingNativeEndpoints => {
                coverage::STANDARD_TOPOLOGY_FAILURE_CONFLICTING_NATIVE_ENDPOINTS_COUNT
            }
            Self::NativeEndpointPropagation => {
                coverage::STANDARD_TOPOLOGY_FAILURE_NATIVE_ENDPOINT_PROPAGATION_COUNT
            }
            Self::EmptyEndpointDomain => {
                coverage::STANDARD_TOPOLOGY_FAILURE_EMPTY_ENDPOINT_DOMAIN_COUNT
            }
            Self::NoTopologySolution => coverage::STANDARD_TOPOLOGY_FAILURE_NO_SOLUTION_COUNT,
            Self::AmbiguousTopologySolution => {
                coverage::STANDARD_TOPOLOGY_FAILURE_AMBIGUOUS_SOLUTION_COUNT
            }
            Self::TopologySearchExhausted => {
                coverage::STANDARD_TOPOLOGY_FAILURE_SEARCH_EXHAUSTED_COUNT
            }
            Self::InvalidTopologySolution => {
                coverage::STANDARD_TOPOLOGY_FAILURE_INVALID_SOLUTION_COUNT
            }
            Self::InadmissibleNeutralModel => {
                coverage::STANDARD_TOPOLOGY_FAILURE_INADMISSIBLE_MODEL_COUNT
            }
        }
    }

    const fn message(self) -> &'static str {
        match self {
            Self::NoCurveSupports => "the curve support table is absent or empty",
            Self::EdgeFaceAssignment => "serialized edge owners do not resolve to face pairs",
            Self::MissingFaceSurface => "an edge owner has no decoded face surface",
            Self::ConflictingNativeEndpoints => {
                "native edge endpoint sources assign conflicting vertices"
            }
            Self::NativeEndpointPropagation => {
                "native edge endpoint identities cannot be propagated consistently"
            }
            Self::EmptyEndpointDomain => {
                "surface constraints eliminate every endpoint pair for an edge"
            }
            Self::NoTopologySolution => {
                "trim, port, and endpoint constraints have no complete topology solution"
            }
            Self::AmbiguousTopologySolution => {
                "trim, port, and endpoint constraints admit distinct complete topology solutions"
            }
            Self::TopologySearchExhausted => {
                "the bounded topology search exhausted its operation or solution budget"
            }
            Self::InvalidTopologySolution => {
                "the solved topology violates model cardinality or incidence invariants"
            }
            Self::InadmissibleNeutralModel => {
                "the emitted neutral model does not satisfy codec admissibility invariants"
            }
        }
    }
}

fn retry_rejected_mesh_solution(
    preferred: mesh_quotient::MeshCandidateSolve,
    fallback: impl FnOnce() -> mesh_quotient::MeshCandidateSolve,
) -> mesh_quotient::MeshCandidateSolve {
    match preferred {
        mesh_quotient::MeshSolve::Failed(
            mesh_quotient::MeshCandidateFailure::Rejected(_)
            | mesh_quotient::MeshCandidateFailure::Exhausted(
                mesh_quotient::MeshCandidateExhaustion::PreferredSolutionSearch,
            ),
        ) => fallback(),
        outcome => outcome,
    }
}

#[derive(Clone, PartialEq)]
/// Exact two-sided construction evidence keyed by a standard edge identity.
struct StandardEdgeSupport {
    /// Persistent support-surface identities in wrapper order.
    surface_object_ids: [u32; 2],
    /// Exact neutral support carriers.
    carriers: [crate::families::b5::transfer::ResolvedPcurveSurface; 2],
    /// Exact support pcurves in wrapper order.
    pcurves: [PcurveGeometry; 2],
    /// Shared native parameter interval.
    parameter_range: [f64; 2],
}

#[derive(Clone, PartialEq)]
pub(super) enum StandardSurfaceProcedure {
    RollingBall {
        carrier_object_id: u32,
        definition: Box<ProceduralSurfaceDefinition>,
        source: StandardRollingBallSource,
    },
    Offset {
        carrier_object_id: u32,
        support_object_id: u32,
        support: ResolvedOffsetSupport,
        distance: FiniteReal,
        parameter_bounds: [cadmpeg_ir::topology::IncreasingParameterInterval; 2],
    },
    Extrusion(Box<crate::families::b5::transfer::ResolvedExtrusionSurface>),
    Revolution(Box<crate::families::b5::transfer::ResolvedRevolutionSurface>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StandardRollingBallSource {
    ObjectStreamA8,
    E5D8,
}

enum StandardSurfaceEvidence {
    Geometry(SurfaceGeometry),
    Procedure(StandardSurfaceProcedure),
    Both(SurfaceGeometry, StandardSurfaceProcedure),
}

#[derive(Clone, Copy)]
enum StandardSupportLocation {
    Offset(usize),
    Extrusion(usize),
}

enum StandardSupportRef<'a> {
    Offset(&'a ResolvedOffsetSupport),
    Geometry(&'a SurfaceGeometry),
}

impl StandardSupportRef<'_> {
    fn equivalent(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Offset(left), Self::Offset(right)) => *left == *right,
            (Self::Geometry(left), Self::Geometry(right)) => *left == *right,
            (Self::Offset(ResolvedOffsetSupport::Geometry(left)), Self::Geometry(right))
            | (Self::Geometry(right), Self::Offset(ResolvedOffsetSupport::Geometry(left))) => {
                left == *right
            }
            _ => false,
        }
    }
}

#[derive(Default)]
struct StandardEvidenceStore {
    evidence: Vec<Option<StandardSurfaceEvidence>>,
    surfaces: HashMap<u32, Vec<usize>>,
    supports: HashMap<u32, Option<StandardSupportLocation>>,
}

impl StandardEvidenceStore {
    fn support_at(&self, location: StandardSupportLocation) -> Option<StandardSupportRef<'_>> {
        let index = match location {
            StandardSupportLocation::Offset(index) | StandardSupportLocation::Extrusion(index) => {
                index
            }
        };
        let procedure = self.evidence.get(index)?.as_ref()?.procedure_ref()?;
        match (location, procedure) {
            (
                StandardSupportLocation::Offset(_),
                StandardSurfaceProcedure::Offset { support, .. },
            ) => Some(StandardSupportRef::Offset(support)),
            (
                StandardSupportLocation::Extrusion(_),
                StandardSurfaceProcedure::Extrusion(extrusion),
            ) => Some(StandardSupportRef::Geometry(&extrusion.support().surface)),
            _ => None,
        }
    }

    fn merge_support(&mut self, object_id: u32, incoming: StandardSupportLocation) {
        match self.supports.get(&object_id).copied() {
            Some(None) => {}
            Some(Some(stored)) => {
                let same = self
                    .support_at(stored)
                    .zip(self.support_at(incoming))
                    .is_some_and(|(left, right)| left.equivalent(&right));
                if !same {
                    self.supports.insert(object_id, None);
                }
            }
            None => {
                self.supports.insert(object_id, Some(incoming));
            }
        }
    }

    fn add(&mut self, tag: u32, evidence: StandardSurfaceEvidence) {
        let index = self.evidence.len();
        self.evidence.push(Some(evidence));
        let support_location = match self.evidence[index]
            .as_ref()
            .and_then(StandardSurfaceEvidence::procedure_ref)
        {
            Some(StandardSurfaceProcedure::Offset {
                support_object_id, ..
            }) => Some((*support_object_id, StandardSupportLocation::Offset(index))),
            Some(StandardSurfaceProcedure::Extrusion(extrusion)) => Some((
                extrusion.support().surface_object_id,
                StandardSupportLocation::Extrusion(index),
            )),
            _ => None,
        };
        if let Some((object_id, location)) = support_location {
            self.merge_support(object_id, location);
        }

        self.surfaces.entry(tag).or_default().push(index);
    }

    fn procedure_is_supported(&self, procedure: &StandardSurfaceProcedure) -> bool {
        match procedure {
            StandardSurfaceProcedure::Offset {
                support_object_id,
                support,
                ..
            } => self
                .supports
                .get(support_object_id)
                .copied()
                .flatten()
                .and_then(|location| self.support_at(location))
                .is_some_and(|candidate| {
                    candidate.equivalent(&StandardSupportRef::Offset(support))
                }),
            StandardSurfaceProcedure::Extrusion(extrusion) => {
                let support = extrusion.support();
                self.supports
                    .get(&support.surface_object_id)
                    .copied()
                    .flatten()
                    .and_then(|location| self.support_at(location))
                    .is_some_and(|candidate| {
                        candidate.equivalent(&StandardSupportRef::Geometry(&support.surface))
                    })
            }
            StandardSurfaceProcedure::RollingBall { .. }
            | StandardSurfaceProcedure::Revolution(_) => true,
        }
    }

    fn into_outputs(
        mut self,
        ctx: &DecodeContext<'_>,
        conflicting_population_ids: &HashSet<u32>,
    ) -> StandardProcedureOutputs {
        self.supports
            .retain(|object_id, _| !conflicting_population_ids.contains(object_id));
        let mut valid_procedure = ctx.alloc_filled(
            self.evidence.len(),
            false,
            "catia_standard_procedure_validity",
        )?;
        for (index, evidence) in self.evidence.iter().enumerate() {
            if let Some(procedure) = evidence
                .as_ref()
                .and_then(StandardSurfaceEvidence::procedure_ref)
            {
                valid_procedure[index] = self.procedure_is_supported(procedure);
            }
        }
        let mut surface_geometries = HashMap::new();
        let mut procedural_surfaces = HashMap::new();
        for (tag, indexes) in self.surfaces {
            if conflicting_population_ids.contains(&tag) {
                continue;
            }
            let mut geometry = None;
            let mut procedure = None;
            let mut procedure_valid = false;
            let mut conflict = false;
            for index in indexes {
                let Some(incoming) = self.evidence.get_mut(index).and_then(Option::take) else {
                    continue;
                };
                let (incoming_geometry, incoming_procedure) = incoming.into_parts();
                let had_procedure = procedure.is_some();
                let has_incoming_procedure = incoming_procedure.is_some();
                let EvidencePart::Merged(merged_geometry) =
                    merge_standard_evidence_part(geometry.take(), incoming_geometry)
                else {
                    conflict = true;
                    break;
                };
                geometry = merged_geometry;
                let EvidencePart::Merged(merged_procedure) =
                    merge_standard_evidence_part(procedure.take(), incoming_procedure)
                else {
                    conflict = true;
                    break;
                };
                procedure = merged_procedure;
                if !had_procedure && has_incoming_procedure {
                    procedure_valid = valid_procedure[index];
                }
            }
            if conflict {
                continue;
            }
            if let Some(geometry) = geometry {
                surface_geometries.insert(tag, geometry);
            }
            if let Some(procedure) = procedure.filter(|_| procedure_valid) {
                procedural_surfaces.insert(tag, procedure);
            }
        }
        Ok((surface_geometries, procedural_surfaces))
    }
}

impl StandardSurfaceEvidence {
    fn into_parts(self) -> (Option<SurfaceGeometry>, Option<StandardSurfaceProcedure>) {
        match self {
            Self::Geometry(geometry) => (Some(geometry), None),
            Self::Procedure(procedure) => (None, Some(procedure)),
            Self::Both(geometry, procedure) => (Some(geometry), Some(procedure)),
        }
    }

    fn from_parts(
        geometry: Option<SurfaceGeometry>,
        procedure: Option<StandardSurfaceProcedure>,
    ) -> Option<Self> {
        match (geometry, procedure) {
            (Some(geometry), None) => Some(Self::Geometry(geometry)),
            (None, Some(procedure)) => Some(Self::Procedure(procedure)),
            (Some(geometry), Some(procedure)) => Some(Self::Both(geometry, procedure)),
            (None, None) => None,
        }
    }

    #[cfg(test)]
    fn geometry_ref(&self) -> Option<&SurfaceGeometry> {
        match self {
            Self::Geometry(geometry) | Self::Both(geometry, _) => Some(geometry),
            Self::Procedure(_) => None,
        }
    }

    fn procedure_ref(&self) -> Option<&StandardSurfaceProcedure> {
        match self {
            Self::Procedure(procedure) | Self::Both(_, procedure) => Some(procedure),
            Self::Geometry(_) => None,
        }
    }
}

fn standard_object_evidence(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    tags: &HashSet<u32>,
    edge_tags: &HashSet<u32>,
    selected_faces: Option<&BTreeSet<u32>>,
    consolidated_records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<StandardObjectEvidence, cadmpeg_core::CodecError> {
    let mut evidence = standard_object_evidence_with_selected_faces(
        ctx,
        &container::logical_record_streams(ctx, scan)?,
        tags,
        edge_tags,
        selected_faces,
        refusal,
    )?;
    merge_standard_limit_curves_from_records(
        &mut evidence.limit_curves,
        &scan.data,
        consolidated_records,
        refusal,
    );
    Ok(evidence)
}

fn merge_standard_limit_curves_from_records(
    curves: &mut Vec<NurbsCurve>,
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) {
    for jet in crate::families::a5a8::records::a5_freeform_curves_from_records(data, records) {
        for second_limit in [false, true] {
            let Some(geometry) = crate::families::a5a8::records::rolling_ball_limit_curve(
                &jet,
                second_limit,
                refusal,
            ) else {
                continue;
            };
            if !curves.contains(&geometry) {
                curves.push(geometry);
            }
        }
    }
}

pub(super) fn standard_object_evidence_with_selected_faces(
    ctx: &DecodeContext<'_>,
    streams: &[impl AsRef<[u8]>],
    tags: &HashSet<u32>,
    edge_tags: &HashSet<u32>,
    selected_faces: Option<&BTreeSet<u32>>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<StandardObjectEvidence, cadmpeg_core::CodecError> {
    let ordered_tags = tags.iter().copied().collect::<BTreeSet<_>>();
    let mut shell_plane_candidates = Vec::new();
    let mut evidence_store = StandardEvidenceStore::default();
    let mut edge_face_candidates = HashMap::<u32, Option<HashSet<u32>>>::new();
    let mut edge_support_candidates = HashMap::<u32, Option<StandardEdgeSupport>>::new();
    let mut limit_curves = Vec::<NurbsCurve>::new();
    let mut populations = Vec::new();
    for stream in streams {
        let stream = stream.as_ref();
        let records = crate::wire::records::consolidated_records_in_sources(
            stream,
            std::iter::once(std::iter::once(crate::wire::records::SourceExtent::whole(
                stream,
            ))),
        )?;
        merge_standard_limit_curves_from_records(&mut limit_curves, stream, &records, refusal);
        for population in crate::families::b5::graph::object_stream_populations(stream, refusal) {
            populations.push(population);
        }
    }
    let mut population_objects = HashMap::<u32, Option<&[u8]>>::new();
    let mut seen_population_ids = HashSet::new();
    let mut repeated_population_ids = HashSet::new();
    for population in &populations {
        let mut objects = HashMap::<u32, Option<&[u8]>>::new();

        for frame in crate::families::b5::graph::object_stream_frames(population) {
            let bytes = &population[frame.start..frame.end];

            objects
                .entry(frame.object_id)
                .and_modify(|stored| {
                    if stored.as_ref().is_some_and(|stored| *stored != bytes) {
                        *stored = None;
                    }
                })
                .or_insert(Some(bytes));
        }
        for (object_id, bytes) in objects {
            if !seen_population_ids.insert(object_id) {
                repeated_population_ids.insert(object_id);
            }

            population_objects
                .entry(object_id)
                .and_modify(|stored| {
                    if stored
                        .as_ref()
                        .zip(bytes.as_ref())
                        .is_none_or(|(stored, incoming)| stored != incoming)
                    {
                        *stored = None;
                    }
                })
                .or_insert(bytes);
        }
    }
    let mut conflicting_population_ids = HashSet::new();
    for (object_id, bytes) in population_objects {
        if bytes.is_none() {
            conflicting_population_ids.insert(object_id);
        }
    }
    for stream in populations {
        let frames = crate::families::b5::graph::collect_object_stream_frames(&stream);
        if let Some(selected_faces) = selected_faces {
            if let Some(planes) = crate::families::b5::graph::shell_orientation::from_frames(
                ctx,
                &stream,
                &frames,
                selected_faces,
            )? {
                shell_plane_candidates.push(planes);
            }
        }
        let face_surfaces =
            crate::families::b5::graph::face_surface_references_from_frames(&stream, &frames);
        let mut surface_bindings = Vec::new();
        for binding in ordered_tags.iter().map(|&tag| (tag, tag)).chain(
            face_surfaces
                .iter()
                .filter(|(face_id, _)| tags.contains(face_id))
                .copied(),
        ) {
            surface_bindings.push(binding);
        }
        let mut requested_surfaces = HashSet::new();
        for &(_, surface_id) in &surface_bindings {
            requested_surfaces.insert(surface_id);
        }
        let targeted_surfaces = crate::families::b5::graph::targeted_surfaces_from_frames(
            &stream,
            &requested_surfaces,
            &frames,
            refusal,
        )?;
        let targeted_graph = crate::families::b5::graph::targeted_geometry_graph_from_frames(
            ctx, &stream, &frames, refusal,
        )?;
        for &(object_id, surface_id) in &surface_bindings {
            let Some(surface) = targeted_surfaces.get(&surface_id) else {
                continue;
            };
            let graph_evidence = match targeted_graph.as_ref() {
                Some(graph) => standard_surface_evidence(ctx, graph, surface_id, refusal)?,
                None => None,
            };
            let evidence = if graph_evidence.is_some() {
                graph_evidence
            } else {
                let graph_carrier = match targeted_graph.as_ref() {
                    Some(graph) => {
                        crate::families::b5::transfer::resolved_surface_carrier_in_graph(
                            ctx, graph, surface_id, refusal,
                        )?
                    }
                    None => None,
                };
                (match graph_carrier {
                    Some(carrier) => Some(carrier),
                    None => crate::families::b5::transfer::resolved_surface_carrier(surface)?,
                })
                .map(|carrier| match carrier {
                    crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(geometry) => {
                        StandardSurfaceEvidence::Geometry(geometry)
                    }
                    crate::families::b5::transfer::ResolvedPcurveSurface::RollingBall {
                        carrier_object_id,
                        definition,
                    } => {
                        StandardSurfaceEvidence::Procedure(StandardSurfaceProcedure::RollingBall {
                            carrier_object_id,
                            definition: Box::new(*definition),
                            source: StandardRollingBallSource::ObjectStreamA8,
                        })
                    }
                })
            };
            let Some(evidence) = evidence else {
                continue;
            };
            evidence_store.add(object_id, evidence);
        }
        if let Some(graph) = targeted_graph.as_ref() {
            for &(object_id, surface_id) in &surface_bindings {
                if evidence_store.surfaces.contains_key(&object_id) {
                    continue;
                }
                let Some(evidence) = standard_surface_evidence(ctx, graph, surface_id, refusal)?
                else {
                    continue;
                };
                evidence_store.add(object_id, evidence);
            }
        }
        let edge_pcurves = crate::families::b5::graph::edge_support_pcurve_references_from_frames(
            &stream, edge_tags, &frames,
        );
        let mut requested_pcurves = HashSet::new();
        for &pcurve_id in edge_pcurves.values().flatten() {
            requested_pcurves.insert(pcurve_id);
        }
        let mut pcurves = HashMap::<u32, Option<crate::families::a5a8::records::A8Pcurve>>::new();
        for pcurve in crate::families::a5a8::records::object_stream_pcurves(&stream)
            .into_iter()
            .filter(|pcurve| requested_pcurves.contains(&pcurve.object_id))
        {
            pcurves
                .entry(pcurve.object_id)
                .and_modify(|stored| {
                    if stored.as_ref().is_some_and(|stored| {
                        stored.support_id != pcurve.support_id
                            || stored.sites != pcurve.sites
                            || stored.range != pcurve.range
                    }) {
                        *stored = None;
                    }
                })
                .or_insert(Some(pcurve));
        }
        let mut surface_ids = HashSet::new();
        for pcurve in pcurves.values().filter_map(Option::as_ref) {
            surface_ids.insert(pcurve.support_id);
        }
        let targeted_surfaces = crate::families::b5::graph::targeted_surfaces_from_frames(
            &stream,
            &surface_ids,
            &frames,
            refusal,
        )?;
        for (edge, references) in edge_pcurves {
            let sides = references.map(|reference| -> Result<_, cadmpeg_core::CodecError> {
                let Some(pcurve) = pcurves.get(&reference).and_then(Option::as_ref) else {
                    return Ok(None);
                };
                let Some(surface) = targeted_surfaces.get(&pcurve.support_id) else {
                    return Ok(None);
                };
                crate::families::b5::transfer::resolved_object_stream_pcurve(
                    ctx,
                    pcurve,
                    surface,
                    targeted_graph.as_ref(),
                    refusal,
                )
            });
            let [left, right] = sides;
            let [Some(first), Some(second)] = [left?, right?] else {
                continue;
            };
            if first.parameter_range != second.parameter_range {
                continue;
            }
            let evidence = StandardEdgeSupport {
                surface_object_ids: [first.surface_object_id, second.surface_object_id],
                carriers: [first.carrier, second.carrier],
                pcurves: [first.geometry, second.geometry],
                parameter_range: first.parameter_range,
            };

            edge_support_candidates
                .entry(edge)
                .and_modify(|stored| {
                    if stored.as_ref().is_some_and(|stored| stored != &evidence) {
                        *stored = None;
                    }
                })
                .or_insert(Some(evidence));
        }
        let stream_edge_faces =
            crate::families::b5::graph::edge_face_references_from_frames(&stream, &frames);
        for (edge, owners) in stream_edge_faces {
            edge_face_candidates
                .entry(edge)
                .and_modify(|stored| {
                    if stored.as_ref().is_some_and(|stored| *stored != owners) {
                        *stored = None;
                    }
                })
                .or_insert(Some(owners));
        }
        let Some(graph) =
            crate::families::b5::graph::parse_from_frames(ctx, &stream, &frames, refusal)?
        else {
            continue;
        };
        for &surface_id in &ordered_tags {
            let Some(evidence) = standard_surface_evidence(ctx, &graph, surface_id, refusal)?
            else {
                continue;
            };
            evidence_store.add(surface_id, evidence);
        }
        for &(face_id, surface_id) in face_surfaces
            .iter()
            .filter(|(face_id, _)| tags.contains(face_id))
        {
            let evidence = standard_surface_evidence(ctx, &graph, surface_id, refusal)?;
            let Some(evidence) = evidence else { continue };
            evidence_store.add(face_id, evidence);
        }
    }
    let (surface_geometries, procedural_surfaces) =
        evidence_store.into_outputs(ctx, &conflicting_population_ids)?;
    edge_face_candidates.retain(|edge, owners| {
        !repeated_population_ids.contains(edge)
            && owners
                .as_ref()
                .is_none_or(|owners| owners.is_disjoint(&repeated_population_ids))
    });
    edge_support_candidates.retain(|edge, support| {
        !repeated_population_ids.contains(edge)
            && support.as_ref().is_none_or(|support| {
                support
                    .surface_object_ids
                    .iter()
                    .all(|surface| !repeated_population_ids.contains(surface))
            })
    });
    let mut edge_owner_faces = HashMap::new();
    for (edge, owners) in edge_face_candidates {
        if let Some(owners) = owners {
            edge_owner_faces.insert(edge, owners);
        }
    }
    let mut edge_supports = HashMap::new();
    for (edge, support) in edge_support_candidates {
        if let Some(support) = support {
            edge_supports.insert(edge, support);
        }
    }
    let shell_planes = if shell_plane_candidates.len() == 1 {
        shell_plane_candidates.pop().unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    Ok(StandardObjectEvidence {
        surface_geometries,
        procedural_surfaces,
        edge_owner_faces,
        edge_supports,
        shell_planes,
        limit_curves,
    })
}

fn standard_surface_evidence(
    ctx: &DecodeContext<'_>,
    graph: &crate::families::b5::graph::B5Graph,
    surface_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<StandardSurfaceEvidence>, cadmpeg_core::CodecError> {
    let geometry =
        crate::families::b5::transfer::resolved_surface_geometry(ctx, graph, surface_id, refusal)?;
    let procedure = if let Some(offset) =
        crate::families::b5::transfer::resolved_offset_surface(ctx, graph, surface_id, refusal)?
    {
        Some(StandardSurfaceProcedure::Offset {
            carrier_object_id: offset.carrier_object_id,
            support_object_id: offset.support_object_id,
            support: offset.support,
            distance: offset.distance,
            parameter_bounds: offset.parameter_bounds,
        })
    } else if let Some(extrusion) =
        crate::families::b5::transfer::resolved_extrusion_surface(ctx, graph, surface_id, refusal)?
    {
        Some(StandardSurfaceProcedure::Extrusion(Box::new(extrusion)))
    } else if let Some((carrier_object_id, definition)) =
        crate::families::b5::transfer::resolved_surface_procedural_definition(
            ctx, graph, surface_id, refusal,
        )?
    {
        Some(StandardSurfaceProcedure::RollingBall {
            carrier_object_id,
            definition: Box::new(definition),
            source: StandardRollingBallSource::ObjectStreamA8,
        })
    } else {
        crate::families::b5::transfer::resolved_revolution_surface(ctx, graph, surface_id, refusal)?
            .map(Box::new)
            .map(StandardSurfaceProcedure::Revolution)
    };
    Ok(StandardSurfaceEvidence::from_parts(geometry, procedure))
}

enum EvidencePart<T> {
    Conflict,
    Merged(Option<T>),
}

fn merge_standard_evidence_part<T: PartialEq>(
    stored: Option<T>,
    incoming: Option<T>,
) -> EvidencePart<T> {
    match (stored, incoming) {
        (Some(stored), Some(incoming)) if stored != incoming => EvidencePart::Conflict,
        (Some(stored), _) => EvidencePart::Merged(Some(stored)),
        (None, incoming) => EvidencePart::Merged(incoming),
    }
}

/// Attach standard analytic carriers to faces only when every FBB face has a
/// decoded carrier and its stored sense byte, and answer whether it did.
fn attach_standard_faces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    bindings: &[(SurfaceId, bool, usize)],
    brep: &[u8],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let face_count = fbb::standard_face_count(ctx, brep)?.unwrap_or_default();
    if face_count == 0 || face_count != bindings.len() {
        return Ok(false);
    }
    let body_id = BodyId::mint("catia:standard:body#0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let region_id = RegionId::mint("catia:standard:region#0-0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let shell_id = ShellId::mint("catia:standard:shell#0-0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    for (face_index, (surface, forward, offset)) in bindings.iter().enumerate() {
        let face_id = FaceId::mint(format!("catia:standard:face#{face_index:01}"))
            .map_err(CodecError::malformed)?;
        annotate(
            annotations,
            &face_id,
            "MainDataStream+SurfacicReps",
            u64_from_index(*offset),
            "surfacic_reps_face_sense",
            Exactness::ByteExact,
        )?;
        for field in ["shell", "surface", "sense"] {
            annotations.derived(&face_id, field)?;
        }
        admission.charge()?;
        let loops = crate::assemble::unspecified_loops_on(ir, surface, Vec::new());
        ir.geometry.faces.push(Face {
            id: face_id,
            shell: shell_id.clone(),
            surface: surface.clone(),
            sense: if *forward {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            loops,
            name: None,
            color: None,
            tolerance: None,
        });
    }
    annotate(
        annotations,
        &body_id,
        "MainDataStream+SurfacicReps",
        None,
        "standard_body",
        Exactness::Inferred,
    )?;
    annotations.derived(&body_id, "kind")?;
    admission.charge()?;
    ir.geometry.bodies.push(Body {
        id: body_id.clone(),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    annotate(
        annotations,
        &region_id,
        "MainDataStream+SurfacicReps",
        None,
        "derived_region",
        Exactness::Inferred,
    )?;
    annotations.derived(&region_id, "body")?;
    annotations.derived(&region_id, "shells")?;
    let region_shells = vec![shell_id.clone()];
    admission.charge()?;
    ir.geometry
        .regions
        .push(Region::new(region_id.clone(), body_id, region_shells));
    annotate(
        annotations,
        &shell_id,
        "MainDataStream+SurfacicReps",
        None,
        "derived_shell",
        Exactness::Inferred,
    )?;
    annotations.derived(&shell_id, "region")?;
    admission.charge()?;
    ir.geometry.shells.push(Shell::new(shell_id, region_id));
    Ok(true)
}

fn partition_standard_face_components(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    components: &[Vec<usize>],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    if components.is_empty()
        || components.iter().any(Vec::is_empty)
        || components.iter().flatten().count() != ir.geometry.faces.len()
    {
        return Ok(false);
    }
    let body_id = BodyId::mint("catia:standard:body#0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    if !ir.geometry.bodies.iter().any(|body| body.id == body_id) {
        return Ok(false);
    }
    let mut region_ids = Vec::new();
    for component in 0..components.len() {
        let id = RegionId::mint(format!("catia:standard:region#0-{component:01}"))
            .map_err(CodecError::malformed)?;
        region_ids.push(id);
    }

    for (component, faces) in components.iter().enumerate() {
        let region_id = region_ids[component].clone();
        let shell_id = ShellId::mint(format!("catia:standard:shell#0-{component:01}"))
            .map_err(CodecError::malformed)?;
        let region_shells = vec![shell_id.clone()];
        for &face in faces {
            let Some(face) = ir.geometry.faces.get_mut(face) else {
                return Ok(false);
            };
            face.shell = shell_id.clone();
            annotations.derived(&face.id, "shell")?;
        }
        if component == 0 {
            let Some(region) = ir
                .geometry
                .regions
                .iter_mut()
                .find(|region| region.id == region_id)
            else {
                return Ok(false);
            };
            region.set_shells(region_shells);
            if !ir.geometry.shells.iter().any(|shell| shell.id == shell_id) {
                return Ok(false);
            }
            continue;
        }
        for (key, tag) in [
            (
                cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
                "derived_region",
            ),
            (
                cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
                "derived_shell",
            ),
        ] {
            annotate(
                annotations,
                &key,
                "MainDataStream+SurfacicReps",
                None,
                tag,
                Exactness::Inferred,
            )?;
        }
        for field in ["body", "shells"] {
            annotations.derived(&region_id, field)?;
        }
        admission.charge()?;
        ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id.clone(),
            region_shells,
        ));
        annotations.derived(&shell_id, "region")?;
        admission.charge()?;
        ir.geometry.shells.push(Shell::new(shell_id, region_id));
    }
    Ok(true)
}

pub(super) fn apply_standard_native_edge_faces(
    edge_faces: &mut [[usize; 2]],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    records: &[StandardSurfaceRecord],
    native_edge_faces: &HashMap<u32, HashSet<u32>>,
) {
    if edge_faces.len() != supports.len() {
        return;
    }
    let mut face_by_carrier = HashMap::<u32, Option<usize>>::new();
    for (face, record) in records.iter().enumerate() {
        let carrier = match record {
            StandardSurfaceRecord::Analytic(prefix) => prefix.target,
            StandardSurfaceRecord::Freeform { tag, .. } => *tag,
        };
        if let Some(stored) = face_by_carrier.get_mut(&carrier) {
            *stored = None;
        } else {
            face_by_carrier.insert(carrier, Some(face));
        }
    }
    for (faces, support) in edge_faces.iter_mut().zip(supports) {
        if faces[0] != faces[1] {
            continue;
        }
        let Some(owner_ids) = native_edge_faces.get(&support.tag) else {
            continue;
        };
        let mut candidates = HashSet::new();
        for face in owner_ids
            .iter()
            .filter_map(|owner| face_by_carrier.get(owner).copied().flatten())
            .filter(|face| *face != faces[0])
        {
            candidates.insert(face);
        }
        if let Some(&face) = candidates.iter().next().filter(|_| candidates.len() == 1) {
            faces[1] = face;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct StandardLimitCurveBinding {
    curve: usize,
    points: [usize; 2],
    parameter_range: [f64; 2],
}

type BezierSpan = [Point3; 6];

fn bezier_levels(control: BezierSpan) -> [[Point3; 6]; 6] {
    let mut levels = [control; 6];
    for degree in 0..5 {
        for index in 0..(5 - degree) {
            levels[degree + 1][index] = Point3::new(
                levels[degree][index]
                    .x
                    .midpoint(levels[degree][index + 1].x),
                levels[degree][index]
                    .y
                    .midpoint(levels[degree][index + 1].y),
                levels[degree][index]
                    .z
                    .midpoint(levels[degree][index + 1].z),
            );
        }
    }
    levels
}

fn split_bezier_half(control: BezierSpan) -> (BezierSpan, BezierSpan) {
    let levels = bezier_levels(control);
    let left = std::array::from_fn(|index| levels[index][0]);
    let right = std::array::from_fn(|index| levels[5 - index][index]);
    (left, right)
}

/// A local search that stopped at its work bound before it settled an answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SearchBounded;

/// Bounds the best-first subdivision of one span. A span whose control polygon
/// stays within tolerance of the point is never pruned, so its search would
/// otherwise expand a full binary tree.
// resource-cap: MAX_BEZIER_SEARCH_NODES = 4
const MAX_BEZIER_SEARCH_NODES: usize = 1 << 16;

/// The `(low, high)` range of each coordinate.
type ControlBox = [(f64, f64); 3];

/// The box of `control`.
fn control_box(control: &[Point3]) -> ControlBox {
    let bounds = |coordinate: fn(Point3) -> f64| {
        control
            .iter()
            .copied()
            .map(coordinate)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
                (low.min(value), high.max(value))
            })
    };
    [bounds(|p| p.x), bounds(|p| p.y), bounds(|p| p.z)]
}

/// The distance from `point` to the box `[(x0, x1), (y0, y1), (z0, z1)]`.
fn box_distance([(x0, x1), (y0, y1), (z0, z1)]: ControlBox, point: Point3) -> f64 {
    let axis_distance = |value: f64, low: f64, high: f64| {
        if value < low {
            low - value
        } else if value > high {
            value - high
        } else {
            0.0
        }
    };
    axis_distance(point.x, x0, x1)
        .hypot(axis_distance(point.y, y0, y1))
        .hypot(axis_distance(point.z, z0, z1))
}

/// Collect the parameters of one quintic span within `tolerance` of `point`.
///
/// Returns [`SearchBounded`] when the subdivision search reaches
/// [`MAX_BEZIER_SEARCH_NODES`]; the span then states no complete parameter set.
fn collect_bezier_point_parameters(
    control: BezierSpan,
    range: [f64; 2],
    point: Point3,
    tolerance: f64,
    parameter_resolution: f64,
    parameters: &mut Vec<(f64, f64)>,
) -> Result<(), SearchBounded> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    struct Node {
        control: BezierSpan,
        range: [f64; 2],
        depth: usize,
    }

    let lower_bound = |control: &[Point3]| box_distance(control_box(control), point);
    let midpoint = |control: &BezierSpan| bezier_levels(*control)[5][0];

    let root_lower_bound = lower_bound(&control);
    if root_lower_bound > tolerance {
        return Ok(());
    }
    let root_midpoint = midpoint(&control);
    let mut best = (range[0].midpoint(range[1]), root_midpoint.distance(point));
    let first = control[0];
    let last = control[5];
    for (parameter, position) in [(range[0], first), (range[1], last)] {
        let distance = position.distance(point);
        if distance < best.1 {
            best = (parameter, distance);
        }
    }

    let mut nodes = Vec::new();
    nodes.push(Node {
        control,
        range,
        depth: 0,
    });
    let mut queue = BinaryHeap::new();

    queue.push((Reverse(root_lower_bound.to_bits()), 0usize));
    let mut visited = 0usize;
    while let Some((Reverse(lower_bits), node_index)) = queue.pop() {
        visited += 1;
        if visited > MAX_BEZIER_SEARCH_NODES {
            return Err(SearchBounded);
        }
        let lower = f64::from_bits(lower_bits);
        if lower > tolerance || lower > best.1 {
            continue;
        }
        let node = &nodes[node_index];
        if node.depth >= 48 || node.range[1] - node.range[0] <= parameter_resolution {
            let position = midpoint(&node.control);
            let candidate = (
                node.range[0].midpoint(node.range[1]),
                position.distance(point),
            );
            if candidate.1 < best.1 {
                best = candidate;
            }
            if candidate.1 <= tolerance {
                parameters.push(candidate);
            }
            continue;
        }
        let (left, right) = split_bezier_half(node.control);
        let middle = node.range[0].midpoint(node.range[1]);
        let depth = node.depth + 1;
        for (control, range) in [
            (left, [node.range[0], middle]),
            (right, [middle, node.range[1]]),
        ] {
            let lower = lower_bound(&control);
            if lower > tolerance || lower > best.1 {
                continue;
            }
            let position = midpoint(&control);
            let candidate = (range[0].midpoint(range[1]), position.distance(point));
            if candidate.1 < best.1 {
                best = candidate;
            }
            let index = nodes.len();
            nodes.push(Node {
                control,
                range,
                depth,
            });

            queue.push((Reverse(lower.to_bits()), index));
        }
    }
    if best.1 <= tolerance {
        parameters.push(best);
    }
    Ok(())
}

/// The one parameter at which a quintic limit curve passes within `tolerance`
/// of `point`, or `None` when it passes nowhere or at separated parameters.
#[cfg(test)]
fn standard_limit_curve_point_parameter(
    curve: &NurbsCurve,
    point: Point3,
    tolerance: f64,
) -> Result<Option<f64>, SearchBounded> {
    LimitCurvePointSearch::new(curve, tolerance).map_or(Ok(None), |search| search.parameter(point))
}

/// Relative margin on the whole-curve box test. A span box lies inside the
/// curve box, so the curve box rejects a point only when every span box would;
/// the margin keeps rounding in the two distances from rejecting a point that
/// a span box accepts.
const LIMIT_CURVE_BOX_REJECT_MARGIN: f64 = 1.0e-9;

/// One quintic limit curve prepared for point searches at one tolerance.
struct LimitCurvePointSearch {
    /// Each span's controls, parameter range and control box.
    spans: Vec<(BezierSpan, [f64; 2], ControlBox)>,
    /// The box of all controls.
    bounds: ControlBox,
    tolerance: f64,
    parameter_tolerance: f64,
    parameter_resolution: f64,
}

impl LimitCurvePointSearch {
    fn new(curve: &NurbsCurve, tolerance: f64) -> Option<Self> {
        let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = curve.pole_rows()
        else {
            return None;
        };
        let span_count = points.len() / 6;
        if span_count == 0
            || span_count * 6 != points.len()
            || curve.knots().len() != (span_count + 1) * 6
            || curve.degree() != 5
        {
            return None;
        }
        let domain = cadmpeg_ir::eval::nurbs_curve_parameter_domain(curve)?;
        let [parameter_start, parameter_end] = domain.endpoints();
        let parameter_span = parameter_end - parameter_start;
        let control_polygon_length = points
            .chunks_exact(6)
            .map(|control| {
                control
                    .windows(2)
                    .map(|pair| pair[0].distance(pair[1].get()))
                    .sum::<f64>()
            })
            .sum::<f64>();
        let (parameter_tolerance, parameter_resolution) = if parameter_span.is_finite() {
            let parameter_tolerance = (4.0 * tolerance * parameter_span
                / control_polygon_length.max(tolerance))
            .max(EPS_PARAM_TOLERANCE_SPAN * parameter_span);
            (
                parameter_tolerance,
                0.05 * parameter_tolerance.min(EPS_PARAM_RESOLUTION_SPAN * parameter_span),
            )
        } else {
            let half_span = parameter_end * 0.5 - parameter_start * 0.5;
            let tolerance_fraction = (4.0 * tolerance / control_polygon_length.max(tolerance))
                .max(EPS_PARAM_TOLERANCE_SPAN);
            (
                2.0 * (half_span * tolerance_fraction),
                2.0 * (half_span * (0.05 * tolerance_fraction.min(EPS_PARAM_RESOLUTION_SPAN))),
            )
        };
        let mut bounds = [(f64::INFINITY, f64::NEG_INFINITY); 3];
        let mut spans = Vec::with_capacity(span_count);
        for (span, control_points) in points.chunks_exact(6).enumerate() {
            let control: BezierSpan = std::array::from_fn(|index| control_points[index].get());
            let span_bounds = control_box(&control);
            for (all, one) in bounds.iter_mut().zip(span_bounds) {
                *all = (all.0.min(one.0), all.1.max(one.1));
            }
            spans.push((
                control,
                [curve.knots()[span * 6], curve.knots()[(span + 1) * 6]],
                span_bounds,
            ));
        }
        Some(Self {
            spans,
            bounds,
            tolerance,
            parameter_tolerance,
            parameter_resolution,
        })
    }

    fn parameter(&self, point: Point3) -> Result<Option<f64>, SearchBounded> {
        if box_distance(self.bounds, point) > self.tolerance * (1.0 + LIMIT_CURVE_BOX_REJECT_MARGIN)
        {
            return Ok(None);
        }
        let mut parameters = Vec::new();
        for &(control, range, span_bounds) in &self.spans {
            if box_distance(span_bounds, point) > self.tolerance {
                continue;
            }
            collect_bezier_point_parameters(
                control,
                range,
                point,
                self.tolerance,
                self.parameter_resolution,
                &mut parameters,
            )?;
        }
        parameters.sort_by(|left, right| left.1.total_cmp(&right.1));
        let Some(&(parameter, _)) = parameters.first() else {
            return Ok(None);
        };
        let ambiguous = parameters
            .iter()
            .skip(1)
            .any(|&(other, _)| (other - parameter).abs() > self.parameter_tolerance);
        Ok((!ambiguous).then_some(parameter))
    }
}

fn standard_limit_curve_bindings(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    supports: &[crate::families::standard::records::StandardCurveSupport],
    curves: &[NurbsCurve],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<Vec<StandardLimitCurveBinding>>, CodecError> {
    const VERTEX_MATCH_TOLERANCE: f64 = 2e-3;

    let mut curve_points = Vec::new();

    for (curve_index, curve) in curves.iter().enumerate() {
        let mut row = Vec::new();
        let Some(search) = LimitCurvePointSearch::new(curve, VERTEX_MATCH_TOLERANCE) else {
            curve_points.push(row);
            continue;
        };
        for (point, value) in ir.geometry.points.iter().enumerate() {
            match search.parameter(value.position().get()) {
                Ok(Some(parameter)) => row.push((point, parameter)),
                Ok(None) => {}
                Err(SearchBounded) => {
                    refusal.push_standard_search_bounded(format_args!(
                        "The standard limit-curve point search reached its bound of \
                         {MAX_BEZIER_SEARCH_NODES} subdivision nodes per span on limit curve \
                         {curve_index} near model point {point}; the curve binds no edge."
                    ));
                    row.clear();
                    break;
                }
            }
        }
        curve_points.push(row);
    }
    let mut edge_curves = ctx.alloc_filled(
        supports.len(),
        Vec::<StandardLimitCurveBinding>::new(),
        "catia_limit_curve_edge_rows",
    )?;
    let edge_faces = supports
        .iter()
        .map(|support| {
            if !matches!(
                support.geometry,
                crate::families::standard::records::StandardCurveGeometry::Bspline
            ) {
                return None;
            }
            let [first, second] = support.faces.map(|face| {
                face_surface(ir, bindings, surface_indices, face).map(|surface| (face, surface))
            });
            Some([first?, second?])
        })
        .collect::<Vec<_>>();
    let curve_point_set = curve_points
        .iter()
        .flatten()
        .map(|&(point, _)| point)
        .collect::<BTreeSet<_>>();
    let mut point_curves = HashMap::<usize, Vec<(usize, usize)>>::new();
    for (curve, points) in curve_points.iter().enumerate() {
        for (index, &(point, _)) in points.iter().enumerate() {
            point_curves.entry(point).or_default().push((curve, index));
        }
    }
    // `None`: a face whose surface is unknown holds every point.
    let mut face_points = HashMap::<usize, Option<Vec<usize>>>::new();
    for &(face, surface) in edge_faces.iter().flatten().flatten() {
        if face_points.contains_key(&face) {
            continue;
        }
        let held = if matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ) {
            None
        } else {
            let mut held = Vec::new();
            for &point in &curve_point_set {
                if point_on_surface(
                    ctx,
                    ir.geometry.points[point].position().get(),
                    &surface.geometry,
                )? {
                    held.push(point);
                }
            }
            Some(held)
        };
        face_points.insert(face, held);
    }
    let mut midpoints = HashMap::new();
    for (edge, faces) in edge_faces.iter().enumerate() {
        let Some(faces) = faces else {
            continue;
        };
        let on_both = match (&face_points[&faces[0].0], &face_points[&faces[1].0]) {
            (None, None) => continue,
            (Some(points), None) | (None, Some(points)) => points.clone(),
            (Some(first), Some(second)) => first
                .iter()
                .copied()
                .filter(|point| second.binary_search(point).is_ok())
                .collect(),
        };
        let mut uses = on_both
            .iter()
            .filter_map(|point| point_curves.get(point))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        uses.sort_unstable();
        let pairs = uses
            .chunk_by(|left, right| left.0 == right.0)
            .filter_map(|uses| match *uses {
                [(curve, first), (_, second)] => Some((
                    curve,
                    [curve_points[curve][first], curve_points[curve][second]],
                )),
                _ => None,
            });
        for (curve, [(start, start_parameter), (end, end_parameter)]) in pairs {
            let midpoint = match midpoints.entry((curve, start, end)) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => *entry.insert(
                    limit_curve_midpoint(ctx, &curves[curve], start_parameter, end_parameter)?,
                ),
            };
            let Some(midpoint) = midpoint else {
                continue;
            };
            let mut checked_surface = false;
            let mut agrees = true;
            for &(_, surface) in faces {
                if matches!(
                    surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                ) {
                    continue;
                }
                checked_surface = true;
                if !point_on_surface(ctx, midpoint, &surface.geometry)? {
                    agrees = false;
                    break;
                }
            }
            if checked_surface && agrees {
                edge_curves[edge].push(StandardLimitCurveBinding {
                    curve,
                    points: [start, end],
                    parameter_range: [start_parameter, end_parameter],
                });
            }
        }
    }
    Ok(edge_curves)
}

/// The point of `curve` midway between two parameters, or `None` when the
/// curve has no finite value there.
fn limit_curve_midpoint(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    start: f64,
    end: f64,
) -> Result<Option<cadmpeg_ir::math::Point3>, CodecError> {
    let Some(parameter) = FiniteReal::new(start.midpoint(end))
        .and_then(|parameter| cadmpeg_ir::eval::map_nurbs_curve_parameter(curve, parameter))
    else {
        return Ok(None);
    };
    match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        ctx,
        curve,
        parameter.get(),
    ))? {
        Ok(point) => Ok(Some(point.get())),
        Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(
            cadmpeg_ir::eval::EvaluationFailure::NoValue
            | cadmpeg_ir::eval::EvaluationFailure::NonFinite(_)
            | cadmpeg_ir::eval::EvaluationFailure::WorkExhausted,
        ) => Ok(None),
    }
}

fn resolve_standard_limit_curve_binding(
    bindings: &[StandardLimitCurveBinding],
    points: [usize; 2],
) -> Option<StandardLimitCurveBinding> {
    let mut matches = bindings
        .iter()
        .filter(|binding| missing_edge::same_unordered_pair(binding.points, points))
        .copied();
    let mut binding = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    if binding.points != points {
        binding.points.reverse();
        binding.parameter_range.reverse();
    }
    Some(binding)
}

/// Bounds the endpoint choices the exhaustive native-port binding accepts.
// resource-cap: MAX_NATIVE_PORT_CHOICES = 4
const MAX_NATIVE_PORT_CHOICES: usize = 65_536;
/// Bounds the edge-by-choice work the exhaustive native-port binding accepts.
// resource-cap: MAX_NATIVE_PORT_WORK = 4
const MAX_NATIVE_PORT_WORK: usize = 20_000_000;

/// Bind every edge to one endpoint pair through its native port identities.
///
/// Exhaustive binding is a fallback after exact identity propagation. A choice
/// set past [`MAX_NATIVE_PORT_CHOICES`] or [`MAX_NATIVE_PORT_WORK`] stays
/// unresolved with a note in `refusal`, and the trim-mesh and incidence paths
/// continue without native pairs.
fn native_port_endpoint_pairs(
    ctx: &DecodeContext<'_>,
    options: &[Vec<[usize; 2]>],
    ports: &[[u32; 2]],
    ordered_endpoint_pairs: &[Option<[usize; 2]>],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<Vec<[usize; 2]>>, CodecError> {
    let seeds = options
        .iter()
        .map(|choices| {
            <[[usize; 2]; 1]>::try_from(choices.as_slice())
                .ok()
                .map(|[pair]| pair)
        })
        .collect::<Vec<_>>();
    let Some(propagated) = missing_edge::propagate_edge_port_points_with_ordered_seeds(
        ctx,
        ports,
        &seeds,
        ordered_endpoint_pairs,
    )?
    else {
        return Ok(None);
    };
    if let Some(complete) = propagated.iter().copied().collect::<Option<Vec<_>>>() {
        return Ok(Some(complete));
    }
    let choice_count = options.iter().map(Vec::len).sum::<usize>();
    if choice_count <= MAX_NATIVE_PORT_CHOICES
        && options
            .len()
            .checked_mul(choice_count)
            .is_some_and(|work| work <= MAX_NATIVE_PORT_WORK)
    {
        return missing_edge::bind_edge_port_candidates(ctx, ports, options);
    }
    refusal.push_standard_search_bounded(format_args!(
        "The standard native-port binding reached its bound of {MAX_NATIVE_PORT_CHOICES} \
         endpoint choices or {MAX_NATIVE_PORT_WORK} edge-by-choice operations: {} edges state \
         {choice_count} choices; the edges keep no native endpoint pair, and the trim-mesh and \
         incidence searches run without one.",
        options.len()
    ));
    Ok(None)
}

struct AttachStandardTopologyInputs<
    'input0,
    'input1,
    'input2,
    'input3,
    'input4,
    'input5,
    'input6,
    'input7,
    'input8,
    'input9,
    'input10,
    'input11,
    'input13,
    'input14,
    'input15,
    'input16,
    'input17,
    'input18,
    'input19,
    AnnotationAccount,
> {
    ir: &'input0 mut CadIr,
    annotations: &'input1 mut AnnotationBuilder<AnnotationAccount>,
    bindings: &'input2 [(SurfaceId, bool, usize)],
    records: &'input3 [StandardSurfaceRecord],
    face_bounds: &'input4 [Option<crate::families::standard::records::StandardFaceBounds>],
    spine: &'input5 [u8],
    edge_table_form: EdgeTableForm,
    brep: &'input6 [u8],
    support_override: Option<&'input7 [crate::families::standard::records::StandardCurveSupport]>,
    source: &'input8 [u8],
    e5_record_range: Option<std::ops::Range<usize>>,
    vertex_roster: Option<&'input7 [u32]>,
    consolidated_edge_vertices: &'input9 std::collections::BTreeMap<u32, [u32; 2]>,
    native_edge_faces: &'input9 HashMap<u32, HashSet<u32>>,
    native_edge_supports: &'input10 HashMap<u32, StandardEdgeSupport>,
    limit_curves: &'input11 [NurbsCurve],
    work_budget: &'input13 WorkBudget,
    diagnostics: &'input14 mut StandardTopologyDiagnostics,
    bound_limit_curve_count: &'input15 mut usize,
    refusal: &'input16 mut crate::nurbs::LaneRefusals,
    admission: &'input19 mut FamilyEntityAdmission<'input17, 'input18>,
}

fn select_journal_or_trim_plane(
    approx_plane: Option<SurfaceGeometry>,
    journal_plane: Option<&cadmpeg_ir::geometry::analytic::PlaneSurface>,
) -> Option<SurfaceGeometry> {
    let Some(jp) = journal_plane else {
        return approx_plane;
    };
    let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(ref approx))) = approx_plane
    else {
        return Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(*jp)));
    };
    let jp_axis = *jp.frame().axis().as_raw();
    let approx_axis = *approx.frame().axis().as_raw();
    let axis_dot = jp_axis.dot(approx_axis);
    if axis_dot.abs() < PLANE_AXIS_PARALLEL_MIN_COSINE {
        return approx_plane;
    }
    let aligned = if axis_dot < 0.0 {
        let u = *jp.frame().reference().as_raw();
        let v = jp_axis.cross(u);
        let neg_v = cadmpeg_ir::units::UnitVector3::new(Vector3::new(-v.x, -v.y, -v.z));
        neg_v
            .and_then(|nv| {
                cadmpeg_ir::units::OrthonormalFrame3::completing(*jp.frame().reference(), nv)
            })
            .map_or(*jp, |frame| {
                cadmpeg_ir::geometry::analytic::PlaneSurface::new(jp.origin(), frame)
            })
    } else {
        *jp
    };
    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        aligned,
    )))
}

fn admit_relaxed_surface_edge_endpoints<'a>(
    ctx: &DecodeContext<'_>,
    points: &[Point],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    face_bounds: Option<&[Option<crate::families::standard::records::StandardFaceBounds>]>,
    face_geometry: impl Fn(usize) -> Option<&'a SurfaceGeometry>,
    (point_faces, endpoint_candidates, relaxed_surface_edges): (
        &mut [Vec<usize>],
        &mut [Vec<usize>],
        &mut [bool],
    ),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<(), StandardTopologyError> {
    let Some(bounds_table) = face_bounds else {
        return Ok(());
    };
    let mut newly_admitted_memberships = Vec::<(usize, usize)>::new();
    for (edge, support) in supports.iter().enumerate() {
        if endpoint_candidates[edge].len() >= 2 {
            continue;
        }
        let Some(b0) = bounds_table[support.faces[0]] else {
            continue;
        };
        let Some(b1) = bounds_table[support.faces[1]] else {
            continue;
        };
        let Some(surface0) = face_geometry(support.faces[0]) else {
            continue;
        };
        let Some(surface1) = face_geometry(support.faces[1]) else {
            continue;
        };
        let relaxed = match &support.geometry {
            crate::families::standard::records::StandardCurveGeometry::Circle {
                center,
                radius,
            } => standard_circle_endpoint_candidates_within_tolerance(
                ctx,
                points,
                center.get(),
                radius.get(),
                Some([(surface0, Some(b0)), (surface1, Some(b1))]),
                RELAXED_STANDARD_SURFACE_POINT_TOLERANCE,
            )
            .map_err(StandardTopologyError::Codec)?,
            crate::families::standard::records::StandardCurveGeometry::Line
            | crate::families::standard::records::StandardCurveGeometry::Bspline => {
                let mut pts = Vec::new();
                for (pi, point) in points.iter().enumerate() {
                    let pos = point.position().get();
                    if point_on_standard_face_within_tolerance(
                        ctx,
                        pos,
                        surface0,
                        Some(b0),
                        RELAXED_STANDARD_SURFACE_POINT_TOLERANCE,
                    )
                    .map_err(CodecError::from)
                    .map_err(StandardTopologyError::Codec)?
                        && point_on_standard_face_within_tolerance(
                            ctx,
                            pos,
                            surface1,
                            Some(b1),
                            RELAXED_STANDARD_SURFACE_POINT_TOLERANCE,
                        )
                        .map_err(CodecError::from)
                        .map_err(StandardTopologyError::Codec)?
                    {
                        pts.push(pi);
                    }
                }
                pts
            }
        };
        if relaxed.len() >= 2 {
            for &pi in &relaxed {
                for &face in &support.faces {
                    if let Some(faces) = point_faces.get_mut(pi) {
                        if let Err(pos) = faces.binary_search(&face) {
                            faces.insert(pos, face);
                            newly_admitted_memberships.push((face, pi));
                        }
                    }
                }
            }
            endpoint_candidates[edge] = relaxed;
            relaxed_surface_edges[edge] = true;
        }
    }
    for (face, pi) in newly_admitted_memberships {
        let Some(pos) = points.get(pi).map(|point| point.position().get()) else {
            continue;
        };
        for (edge, support) in supports.iter().enumerate() {
            if !support.faces.contains(&face) || endpoint_candidates[edge].contains(&pi) {
                continue;
            }
            let other_face = if support.faces[0] == face {
                support.faces[1]
            } else {
                support.faces[0]
            };
            let on_other = point_faces
                .get(pi)
                .is_some_and(|faces| faces.binary_search(&other_face).is_ok());
            if !on_other {
                continue;
            }
            let on_curve = match &support.geometry {
                crate::families::standard::records::StandardCurveGeometry::Circle {
                    center,
                    radius,
                } => {
                    (pos.distance_squared(center.get()).sqrt() - radius.get()).abs()
                        <= RELAXED_STANDARD_SURFACE_POINT_TOLERANCE
                }
                crate::families::standard::records::StandardCurveGeometry::Line
                | crate::families::standard::records::StandardCurveGeometry::Bspline => true,
            };
            if on_curve {
                endpoint_candidates[edge].push(pi);
                endpoint_candidates[edge].sort_unstable();
                relaxed_surface_edges[edge] = true;
            }
        }
    }
    let relaxed_edge_count = relaxed_surface_edges.iter().filter(|&&r| r).count();
    if relaxed_edge_count > 0 {
        refusal.push_surface_membership_tolerance_relaxed(
            relaxed_edge_count,
            RELAXED_STANDARD_SURFACE_POINT_TOLERANCE,
        );
    }
    Ok(())
}

fn filter_options_on_incident_faces_preserving_native<E>(
    options: &mut [Vec<[usize; 2]>],
    endpoint_candidates: &mut [Vec<usize>],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    directed_native_edge_tags: &HashSet<u32>,
    native_endpoint_evidence: Option<&[Option<[usize; 2]>]>,
    mut endpoint_pair_on_incident_faces: impl FnMut(usize, [usize; 2]) -> Result<bool, E>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<(), StandardTopologyError>
where
    CodecError: From<E>,
{
    let mut native_on_face_unverified = 0usize;
    for (edge, pairs) in options.iter_mut().enumerate() {
        let mut filter_err = None;
        pairs.retain(|pair| {
            if filter_err.is_some() {
                return true;
            }
            match endpoint_pair_on_incident_faces(edge, *pair) {
                Ok(on_faces) => on_faces,
                Err(limit) => {
                    filter_err = Some(limit);
                    false
                }
            }
        });
        if let Some(limit) = filter_err {
            return Err(StandardTopologyError::Codec(CodecError::from(limit)));
        }
        if pairs.is_empty() {
            if let Some(mut native_pair) =
                native_endpoint_evidence.and_then(|evidence| evidence.get(edge).copied().flatten())
            {
                if !directed_native_edge_tags.contains(&supports[edge].tag) {
                    native_pair.sort_unstable();
                }
                pairs.push(native_pair);
                native_on_face_unverified += 1;
            }
        }
        pairs.sort_unstable_by(Ord::cmp);
        pairs.dedup();
    }
    if native_on_face_unverified > 0 {
        refusal.push_native_endpoint_pair_on_face_unverified(native_on_face_unverified);
    }
    for (candidates, options) in endpoint_candidates.iter_mut().zip(&mut *options) {
        for point in options.iter().flatten() {
            if !candidates.contains(point) {
                candidates.push(*point);
            }
        }
    }
    Ok(())
}

fn attach_standard_topology(
    ctx: &DecodeContext<'_>,
    inputs: AttachStandardTopologyInputs<
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
) -> Result<(), StandardTopologyError> {
    let reborrowed = AttachStandardTopologyInputs {
        ir: &mut *inputs.ir,
        annotations: &mut *inputs.annotations,
        bindings: inputs.bindings,
        records: inputs.records,
        face_bounds: inputs.face_bounds,
        spine: inputs.spine,
        edge_table_form: inputs.edge_table_form,
        brep: inputs.brep,
        support_override: inputs.support_override,
        source: inputs.source,
        e5_record_range: inputs.e5_record_range.clone(),
        vertex_roster: inputs.vertex_roster,
        consolidated_edge_vertices: inputs.consolidated_edge_vertices,
        native_edge_faces: inputs.native_edge_faces,
        native_edge_supports: inputs.native_edge_supports,
        limit_curves: inputs.limit_curves,
        work_budget: inputs.work_budget,
        diagnostics: &mut *inputs.diagnostics,
        bound_limit_curve_count: &mut *inputs.bound_limit_curve_count,
        refusal: &mut *inputs.refusal,
        admission: &mut *inputs.admission,
    };
    let (result, narrowed_by_successors) = attach_standard_topology_inner(ctx, reborrowed, true);
    match result {
        Err(StandardTopologyError::Semantic(failure))
            if narrowed_by_successors
                && !inputs.work_budget.exhausted()
                && !matches!(
                    failure,
                    StandardTopologyFailure::InadmissibleNeutralModel
                        | StandardTopologyFailure::InvalidTopologySolution
                ) =>
        {
            *inputs.diagnostics = StandardTopologyDiagnostics::default();
            *inputs.bound_limit_curve_count = 0;
            attach_standard_topology_inner(ctx, inputs, false).0
        }
        other => other,
    }
}

fn attach_standard_topology_inner(
    ctx: &DecodeContext<'_>,
    inputs: AttachStandardTopologyInputs<
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
    corroborate_successors: bool,
) -> (Result<(), StandardTopologyError>, bool) {
    let mut narrowed_by_successors = false;
    let result = (|| -> Result<(), StandardTopologyError> {
        let AttachStandardTopologyInputs {
            ir,
            annotations,
            bindings,
            records,
            face_bounds,
            spine,
            edge_table_form,
            brep,
            support_override,
            source,
            e5_record_range,
            vertex_roster,
            consolidated_edge_vertices,
            native_edge_faces,
            native_edge_supports,
            limit_curves,
            work_budget,
            diagnostics,
            bound_limit_curve_count,
            refusal,
            admission,
        } = inputs;
        let mesh_cache = missing_edge::StandardMeshCache::new();

        let face_count = ir.geometry.faces.len();
        let edge_count = if edge_table_form == EdgeTableForm::FbbOnly {
            crate::families::standard::fbb::fbb_only_edge_count(spine)
        } else {
            crate::families::standard::fbb::standard_edge_count(ctx, spine)
                .map_err(StandardTopologyError::Codec)?
        };
        let Some(edge_count) = edge_count.filter(|count| *count > 0) else {
            return Err(StandardTopologyFailure::NoCurveSupports.into());
        };
        let mut supports = support_override
            .map_or_else(
                || {
                    crate::families::standard::records::standard_curve_supports(
                        ctx,
                        brep,
                        face_count,
                        Some(edge_count),
                    )
                },
                |supports| Ok(supports.to_vec()),
            )
            .map_err(StandardTopologyError::Codec)?;
        if supports.is_empty() {
            return Err(StandardTopologyFailure::NoCurveSupports.into());
        }
        diagnostics.curve_supports = supports.len();
        let serialized_edge_faces = supports
            .iter()
            .map(|support| support.faces)
            .collect::<Vec<_>>();
        let Some(mut edge_faces) = missing_edge::resolve_standard_edge_faces(
            ctx,
            spine,
            &serialized_edge_faces,
            &mesh_cache,
        )
        .map_err(StandardTopologyError::Codec)?
        else {
            return Err(StandardTopologyFailure::EdgeFaceAssignment.into());
        };
        let mut deferred_port_edges = ctx
            .alloc_filled(supports.len(), false, "catia_deferred_port_edges")
            .map_err(StandardTopologyError::Codec)?;
        let mut open_face_domains = None;
        let mut endpoint_face_assignments = None;
        apply_standard_native_edge_faces(&mut edge_faces, &supports, records, native_edge_faces);
        for (support, faces) in supports.iter_mut().zip(&edge_faces) {
            support.faces = *faces;
        }
        let mut surface_indices = HashMap::new();
        for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
            let id = surface.id.clone();
            surface_indices.insert(id, index);
        }
        let face_bounds = (face_bounds.len() == face_count).then_some(face_bounds);
        let mut point_faces = standard_face_point_membership_within_tolerance(
            ctx,
            ir,
            bindings,
            &surface_indices,
            face_bounds,
            edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE,
        )
        .map_err(StandardTopologyError::Codec)?;
        let mut face_points = ctx
            .alloc_filled(bindings.len(), Vec::new(), "catia_face_point_membership")
            .map_err(StandardTopologyError::Codec)?;
        for (point, faces) in point_faces.iter().enumerate() {
            for &face in faces {
                face_points[face].push(point);
            }
        }
        let limit_curve_bindings = standard_limit_curve_bindings(
            ctx,
            ir,
            bindings,
            &surface_indices,
            &supports,
            limit_curves,
            refusal,
        )
        .map_err(StandardTopologyError::Codec)?;
        let mut ordered_endpoint_pairs = ctx
            .alloc_filled(supports.len(), None, "catia_ordered_endpoint_pairs")
            .map_err(StandardTopologyError::Codec)?;
        let mut point_coordinates = Vec::new();
        for point in &ir.geometry.points {
            point_coordinates.push([
                f32_from_f64(point.position().get().x)
                    .ok_or(StandardTopologyFailure::ConflictingNativeEndpoints)?,
                f32_from_f64(point.position().get().y)
                    .ok_or(StandardTopologyFailure::ConflictingNativeEndpoints)?,
                f32_from_f64(point.position().get().z)
                    .ok_or(StandardTopologyFailure::ConflictingNativeEndpoints)?,
            ]);
        }
        let edge_rows =
            missing_edge::standard_edge_rows(ctx, spine).map_err(StandardTopologyError::Codec)?;
        let endpoint_lane = edge_rows.as_ref().and_then(|rows| {
            missing_edge::visualization_endpoint_lane(source, rows, &point_coordinates)
        });
        let (visualization_endpoint_pairs, counted_endpoint_pairs) = match endpoint_lane {
            Some(missing_edge::VisualizationEndpointLane::Wide(pairs)) => (Some(pairs), None),
            Some(missing_edge::VisualizationEndpointLane::Counted(pairs)) => (None, Some(pairs)),
            None => (None, None),
        };
        let has_visualization_endpoint_pairs = visualization_endpoint_pairs.is_some();
        if let Some(pairs) = &visualization_endpoint_pairs {
            if pairs.len() != ordered_endpoint_pairs.len() {
                return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
            }
        }
        let mut endpoint_candidates = Vec::new();
        let mut incidence_candidates = HashMap::<[usize; 2], Vec<usize>>::new();
        for support in &supports {
            let Some(surface0) = face_surface(ir, bindings, &surface_indices, support.faces[0])
            else {
                return Err(StandardTopologyFailure::MissingFaceSurface.into());
            };
            let Some(surface1) = face_surface(ir, bindings, &surface_indices, support.faces[1])
            else {
                return Err(StandardTopologyFailure::MissingFaceSurface.into());
            };
            let candidates = match &support.geometry {
                crate::families::standard::records::StandardCurveGeometry::Circle {
                    center,
                    radius,
                } => standard_circle_endpoint_candidates_within_tolerance(
                    ctx,
                    &ir.geometry.points,
                    center.get(),
                    radius.get(),
                    Some([
                        (
                            &surface0.geometry,
                            face_bounds
                                .as_ref()
                                .and_then(|bounds| bounds[support.faces[0]]),
                        ),
                        (
                            &surface1.geometry,
                            face_bounds
                                .as_ref()
                                .and_then(|bounds| bounds[support.faces[1]]),
                        ),
                    ]),
                    edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE,
                )
                .map_err(StandardTopologyError::Codec)?,
                crate::families::standard::records::StandardCurveGeometry::Line
                | crate::families::standard::records::StandardCurveGeometry::Bspline => {
                    let mut faces = support.faces;
                    faces.sort_unstable_by(Ord::cmp);
                    incidence_candidates.entry(faces).or_insert_with(|| {
                        face_points[faces[0]]
                            .iter()
                            .copied()
                            .filter(|point| {
                                point_faces
                                    .get(*point)
                                    .is_some_and(|f| f.binary_search(&faces[1]).is_ok())
                            })
                            .collect()
                    });
                    incidence_candidates[&faces].clone()
                }
            };
            endpoint_candidates.push(candidates);
        }
        let mut relaxed_surface_edges = ctx
            .alloc_filled(supports.len(), false, "catia_relaxed_surface_edges")
            .map_err(StandardTopologyError::Codec)?;
        admit_relaxed_surface_edge_endpoints(
            ctx,
            &ir.geometry.points,
            &supports,
            face_bounds,
            |face| face_surface(ir, bindings, &surface_indices, face).map(|s| &s.geometry),
            (
                &mut point_faces,
                &mut endpoint_candidates,
                &mut relaxed_surface_edges,
            ),
            refusal,
        )?;
        let point_on_face = |face: usize, point: usize| {
            point_faces
                .get(point)
                .is_some_and(|faces| faces.binary_search(&face).is_ok())
        };
        let edge_classes = standard_curve_edge_classes(&supports);
        let edge_geometry = standard_curve_geometry_gauge_keys(&supports);
        let topology_graph = crate::families::b5::graph::parse(ctx, source, refusal)
            .map_err(StandardTopologyError::Codec)?;
        let native_edges = match topology_graph.as_ref() {
            Some(graph) => graph.referenced_edge_vertex_references(),
            None => None,
        };
        let mut native_edges = match native_edges {
            Some(edges) => edges,
            None => crate::families::b5::graph::edge_vertex_references(source),
        };
        let e5_topology = match e5_record_range {
            Some(range) => crate::families::e5::graph::parse_topology(&source[range]),
            None => None,
        };
        if let Some(e5_topology) = e5_topology {
            let e5_edges = e5_topology
                .edges
                .into_iter()
                .map(|(record_id, edge)| (record_id, [edge.start_vertex, edge.end_vertex]));
            if !merge_standard_edge_vertex_references(&mut native_edges, e5_edges) {
                return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
            }
        }
        let directed_native_edge_tags: HashSet<u32> = native_edges.keys().copied().collect();
        if !has_visualization_endpoint_pairs {
            for (&edge, &vertices) in consolidated_edge_vertices {
                native_edges.entry(edge).or_insert(vertices);
            }
        }
        let graph_endpoint_pairs = standard_native_graph_endpoint_pairs(
            topology_graph.as_ref(),
            &supports,
            &native_edges,
            &ir.geometry.points,
        );
        let mut native_port_options = Vec::new();
        native_port_options.extend(
            supports
                .iter()
                .map(|support| native_edges.get(&support.tag).copied()),
        );
        let mut native_ports = Vec::new();
        let mut all_ports = true;
        let mut all_directed_ports = true;
        for (edge, pair) in native_port_options.iter().copied().enumerate() {
            let Some(pair) = pair else {
                all_ports = false;
                all_directed_ports = false;
                break;
            };
            if !directed_native_edge_tags.contains(&supports[edge].tag) {
                all_directed_ports = false;
            }
            native_ports.push(pair);
        }
        let native_ports = all_ports.then_some(native_ports);
        let allocation_endpoint_points =
            vertex_roster.map(|roster| standard_successor_endpoint_points(&supports, roster));
        let roster_endpoint_pairs = vertex_roster.and_then(|roster| {
            standard_serialized_endpoint_pairs(&supports, &native_edges, roster)
        });
        let mut native_support_ids = HashSet::new();
        for id in native_edge_supports.keys().copied() {
            native_support_ids.insert(id);
        }
        let native_support_edge_ids =
            standard_native_support_edge_ids(&supports, &native_support_ids);
        let mut native_supports_by_row = Vec::new();
        native_supports_by_row.extend(
            native_support_edge_ids
                .iter()
                .map(|edge| edge.and_then(|edge| native_edge_supports.get(&edge))),
        );
        let Ok(native_endpoint_evidence) = merge_native_endpoint_evidence(
            graph_endpoint_pairs.as_deref(),
            roster_endpoint_pairs.as_deref(),
        ) else {
            return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
        };
        diagnostics.native_endpoint_pairs = native_endpoint_evidence
            .as_ref()
            .map_or(0, |pairs| pairs.iter().flatten().count());
        if let Some(pairs) = &native_endpoint_evidence {
            for (edge, pair) in pairs
                .iter()
                .enumerate()
                .filter_map(|(edge, pair)| pair.as_ref().copied().map(|pair| (edge, pair)))
            {
                let merged = if directed_native_edge_tags.contains(&supports[edge].tag) {
                    merge_ordered_endpoint_pair(&mut ordered_endpoint_pairs, edge, pair)
                } else {
                    ordered_endpoint_pairs.get(edge).is_some_and(|slot| {
                        slot.is_none_or(|previous| {
                            missing_edge::same_unordered_pair(previous, pair)
                        })
                    })
                };
                if !merged {
                    return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
                }
            }
        }
        if let Some(pairs) = visualization_endpoint_pairs {
            for (edge, pair) in pairs.into_iter().enumerate() {
                if !merge_derived_endpoint_pair(&mut ordered_endpoint_pairs, edge, pair) {
                    return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
                }
            }
        }
        if let Some(pairs) = counted_endpoint_pairs {
            // A count() table can reproduce every stored vertex at the terminal
            // handles and still disagree with the assignment already recovered
            // from the edge graph. Keep that assignment.
            if pairs.len() == ordered_endpoint_pairs.len() {
                let saved = ordered_endpoint_pairs.clone();
                let consistent = pairs.into_iter().enumerate().all(|(edge, pair)| {
                    merge_derived_endpoint_pair(&mut ordered_endpoint_pairs, edge, pair)
                });
                if !consistent {
                    ordered_endpoint_pairs.clone_from(&saved);
                }
            }
        }
        for (edge, bindings) in limit_curve_bindings.iter().enumerate() {
            let Ok([binding]) = <[StandardLimitCurveBinding; 1]>::try_from(bindings.as_slice())
            else {
                continue;
            };
            if !merge_derived_endpoint_pair(&mut ordered_endpoint_pairs, edge, binding.points) {
                return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
            }
        }
        if let Some(pairs) = &native_endpoint_evidence {
            include_native_endpoint_pairs(&mut endpoint_candidates, pairs);
        }
        let mut endpoint_options = resolve_standard_endpoint_pairs_within_tolerance(
            ctx,
            ir,
            bindings,
            &surface_indices,
            &supports,
            (&endpoint_candidates, &relaxed_surface_edges),
            refusal,
        )
        .map_err(StandardTopologyError::Codec)?;
        if let Some(options) = &mut endpoint_options {
            for (edge, bindings) in limit_curve_bindings.iter().enumerate() {
                if bindings.is_empty() {
                    continue;
                }
                let mut limit_pairs = Vec::new();
                for binding in bindings {
                    let mut points = binding.points;
                    points.sort_unstable_by(Ord::cmp);
                    limit_pairs.push(points);
                }
                limit_pairs.sort_unstable_by(Ord::cmp);
                limit_pairs.dedup();
                if options[edge].is_empty() {
                    options[edge] = limit_pairs;
                }
            }
        }
        for edge in 0..supports.len() {
            let native_pair = match native_supports_by_row.get(edge).and_then(Option::as_ref) {
                Some(native) => standard_native_support_endpoint_pair(
                    ctx,
                    native,
                    &ir.geometry.points,
                    &endpoint_candidates[edge],
                    native_endpoint_evidence
                        .as_ref()
                        .and_then(|pairs| pairs[edge]),
                )?,
                None => None,
            };
            let Some(pair) = native_pair else { continue };
            if !merge_derived_endpoint_pair(&mut ordered_endpoint_pairs, edge, pair) {
                return Err(StandardTopologyFailure::ConflictingNativeEndpoints.into());
            }
            if let Some(options) = &mut endpoint_options {
                if options[edge]
                    .iter()
                    .any(|candidate| missing_edge::same_unordered_pair(*candidate, pair))
                {
                    options[edge] = vec![pair];
                }
            }
        }
        if let (Some(options), Some(pairs)) = (&mut endpoint_options, &native_endpoint_evidence) {
            for (edge, (options, pair)) in options.iter_mut().zip(pairs).enumerate() {
                if let Some(pair) = pair {
                    if directed_native_edge_tags.contains(&supports[edge].tag) {
                        *options = vec![*pair];
                    } else if !matches!(
                        options.as_slice(),
                        [existing] if missing_edge::same_unordered_pair(*existing, *pair)
                    ) {
                        let mut sorted = *pair;
                        sorted.sort_unstable_by(Ord::cmp);
                        *options = vec![sorted];
                    }
                }
            }
        }
        if corroborate_successors {
            if let (Some(options), Some(points)) =
                (&mut endpoint_options, &allocation_endpoint_points)
            {
                let before = options.clone();
                corroborate_successor_endpoint_points(options, points);
                narrowed_by_successors = *options != before;
            }
        }
        let any_unordered_native_port =
            native_port_options.iter().enumerate().any(|(edge, pair)| {
                pair.is_some() && !directed_native_edge_tags.contains(&supports[edge].tag)
            });
        let graph_propagated_endpoint_pairs = match native_endpoint_evidence.as_ref() {
            Some(pairs) => {
                let port_ordered_seeds = if any_unordered_native_port {
                    pairs
                } else {
                    &ordered_endpoint_pairs
                };
                let Some(propagated) =
                    missing_edge::propagate_partial_edge_port_points_with_ordered_seeds(
                        ctx,
                        &native_port_options,
                        pairs,
                        port_ordered_seeds,
                    )
                    .map_err(StandardTopologyError::Codec)?
                else {
                    return Err(StandardTopologyFailure::NativeEndpointPropagation.into());
                };
                Some(propagated)
            }
            None => None,
        };
        if let (Some(options), Some(pairs)) =
            (&mut endpoint_options, &graph_propagated_endpoint_pairs)
        {
            for (edge, (options, pair)) in options.iter_mut().zip(pairs).enumerate() {
                if let Some(pair) = pair {
                    if directed_native_edge_tags.contains(&supports[edge].tag) {
                        *options = vec![*pair];
                    } else if !matches!(
                        options.as_slice(),
                        [existing] if missing_edge::same_unordered_pair(*existing, *pair)
                    ) {
                        let mut sorted = *pair;
                        sorted.sort_unstable_by(Ord::cmp);
                        *options = vec![sorted];
                    }
                }
            }
        }
        if let Some(pairs) = &graph_propagated_endpoint_pairs {
            include_native_endpoint_pairs(&mut endpoint_candidates, pairs);
        }
        if let Some(options) = &mut endpoint_options {
            let handle_face_candidates =
                missing_edge::standard_repeated_edge_face_handle_candidates(
                    ctx,
                    spine,
                    &serialized_edge_faces,
                    refusal,
                )
                .map_err(StandardTopologyError::Codec)?;
            let mut allowed_faces = Vec::new();
            for (edge, support) in supports.iter().enumerate() {
                let mut faces = Vec::new();
                if support.faces[0] == support.faces[1] {
                    let mut candidates = options[edge]
                        .iter()
                        .filter_map(|pair| point_faces.get(pair[0]))
                        .flatten()
                        .copied()
                        .filter(|face| *face < face_count && *face != support.faces[0])
                        .collect::<Vec<_>>();
                    candidates.sort_unstable();
                    candidates.dedup();
                    for face in candidates {
                        let Some(surface) = face_surface(ir, bindings, &surface_indices, face)
                        else {
                            continue;
                        };
                        let bounds = face_bounds.as_ref().and_then(|bounds| bounds[face]);
                        for pair in &options[edge] {
                            if pair.iter().all(|point| point_on_face(face, *point))
                                && standard_nurbs_line_pair_on_face(
                                    ctx,
                                    &surface.geometry,
                                    support,
                                    pair,
                                    &ir.geometry.points,
                                    bounds,
                                )
                                .map_err(CodecError::from)
                                .map_err(StandardTopologyError::Codec)?
                            {
                                faces.push(face);
                                break;
                            }
                        }
                    }
                }
                allowed_faces.push(faces);
            }
            let mut face_geometries = Vec::new();
            let mut all_face_geometries = true;
            for face in 0..face_count {
                let Some(surface) = face_surface(ir, bindings, &surface_indices, face) else {
                    all_face_geometries = false;
                    break;
                };
                face_geometries.push(&surface.geometry);
            }
            let face_geometries = all_face_geometries.then_some(face_geometries);
            let mut edge_geometries = Vec::new();
            edge_geometries.extend(supports.iter().map(|support| &support.geometry));
            if let Some(handle_face_candidates) = handle_face_candidates {
                missing_edge::refine_repeated_edge_face_candidates(
                    &edge_faces,
                    &mut allowed_faces,
                    &handle_face_candidates,
                )
                .ok_or(StandardTopologyFailure::EdgeFaceAssignment)?;
            }
            refine_repeated_face_domains_by_geometry_and_bounds(
                &edge_faces,
                &mut allowed_faces,
                face_bounds,
                face_geometries.as_deref(),
                &edge_geometries,
            );
            let has_alternates = allowed_faces.iter().any(|faces| !faces.is_empty());
            let endpoint_pairs = if has_alternates {
                let mut pairs = Vec::new();
                let mut complete = true;
                for choices in options.iter() {
                    let Ok([pair]) = <[[usize; 2]; 1]>::try_from(choices.as_slice()) else {
                        complete = false;
                        break;
                    };
                    pairs.push(pair);
                }
                complete.then_some(pairs)
            } else {
                None
            };
            let endpoint_closures = match endpoint_pairs {
                Some(pairs) => missing_edge::repeated_face_endpoint_closures(
                    ctx,
                    &edge_faces,
                    &allowed_faces,
                    &pairs,
                    face_count,
                )
                .map_err(StandardTopologyError::Codec)?,
                None => None,
            };
            let endpoint_completed = match endpoint_closures.as_deref() {
                Some([closure]) => Some(closure.clone()),
                _ => None,
            };
            if endpoint_closures
                .as_ref()
                .is_some_and(|closures| closures.len() > 1)
            {
                endpoint_face_assignments = endpoint_closures;
            }
            // A non-empty domain remains open when endpoint degree closure does
            // not select one complete incidence assignment. Face-local endpoint
            // evidence cannot choose among multiple globally closed assignments.
            let completed = if endpoint_completed.is_some() || has_alternates {
                endpoint_completed
            } else {
                missing_edge::resolve_standard_duplicate_edge_faces(
                    ctx,
                    spine,
                    &edge_faces,
                    &allowed_faces,
                    &mesh_cache,
                )
                .map_err(StandardTopologyError::Codec)?
            };
            if let Some(completed) = completed {
                edge_faces = completed;
                for (edge, (support, faces)) in supports.iter_mut().zip(&edge_faces).enumerate() {
                    if support.faces == *faces {
                        continue;
                    }
                    support.faces = *faces;
                    let Some(surface) = face_surface(ir, bindings, &surface_indices, faces[1])
                    else {
                        return Err(StandardTopologyFailure::MissingFaceSurface.into());
                    };
                    let mut pair_index = 0;
                    while pair_index < options[edge].len() {
                        let mut all_points = true;
                        for point in options[edge][pair_index] {
                            let Some(point) = ir.geometry.points.get(point) else {
                                all_points = false;
                                break;
                            };
                            if !point_on_standard_face_within_tolerance(
                                ctx,
                                point.position().get(),
                                &surface.geometry,
                                face_bounds.as_ref().and_then(|bounds| bounds[faces[1]]),
                                if relaxed_surface_edges[edge] {
                                    RELAXED_STANDARD_SURFACE_POINT_TOLERANCE
                                } else {
                                    edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE
                                },
                            )
                            .map_err(CodecError::from)
                            .map_err(StandardTopologyError::Codec)?
                            {
                                all_points = false;
                                break;
                            }
                        }
                        if all_points {
                            pair_index += 1;
                        } else {
                            options[edge].remove(pair_index);
                        }
                    }
                    if options[edge].is_empty() {
                        return Err(StandardTopologyFailure::EmptyEndpointDomain.into());
                    }
                }
            } else {
                for (edge, faces) in edge_faces.iter().enumerate() {
                    deferred_port_edges[edge] = faces[0] == faces[1]
                        && allowed_faces
                            .get(edge)
                            .is_some_and(|faces| !faces.is_empty());
                }
                if allowed_faces.iter().any(|faces| !faces.is_empty()) {
                    open_face_domains = Some(allowed_faces);
                }
            }
        }
        let has_open_face_domains = open_face_domains
            .as_ref()
            .is_some_and(|domains| domains.iter().any(|domain| !domain.is_empty()));
        let endpoint_pair_on_incident_faces =
            |edge: usize, pair: [usize; 2]| -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
                let tolerance = if relaxed_surface_edges[edge] {
                    RELAXED_STANDARD_SURFACE_POINT_TOLERANCE
                } else {
                    edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE
                };
                for point in pair {
                    let Some(position) = ir
                        .geometry
                        .points
                        .get(point)
                        .map(|point| point.position().get())
                    else {
                        return Ok(false);
                    };
                    for face in supports[edge].faces {
                        let Some(surface) = face_surface(ir, bindings, &surface_indices, face)
                        else {
                            return Ok(false);
                        };
                        let bounds = face_bounds.as_ref().and_then(|bounds| bounds[face]);
                        if !point_on_standard_face_within_tolerance(
                            ctx,
                            position,
                            &surface.geometry,
                            bounds,
                            tolerance,
                        )? || !standard_nurbs_line_pair_on_face(
                            ctx,
                            &surface.geometry,
                            &supports[edge],
                            &pair,
                            &ir.geometry.points,
                            bounds,
                        )? {
                            return Ok(false);
                        }
                    }
                }
                Ok(true)
            };
        if let Some(options) = &mut endpoint_options {
            for (edge, pairs) in options.iter_mut().enumerate() {
                let support = &supports[edge];
                if matches!(
                    support.geometry,
                    crate::families::standard::records::StandardCurveGeometry::Bspline
                ) {
                    continue;
                }
                let unfiltered = pairs.clone();
                let mut limit_error = None;
                pairs.retain(|pair| {
                    if limit_error.is_some() {
                        return true;
                    }
                    let Some(start) = ir
                        .geometry
                        .points
                        .get(pair[0])
                        .map(|point| point.position().get())
                    else {
                        return false;
                    };
                    let Some(end) = ir
                        .geometry
                        .points
                        .get(pair[1])
                        .map(|point| point.position().get())
                    else {
                        return false;
                    };
                    for &face in &support.faces {
                        let Some(surface) = face_surface(ir, bindings, &surface_indices, face)
                        else {
                            return false;
                        };
                        match standard_endpoint_pair_supports_topology_within_tolerance(
                            ctx,
                            &surface.geometry,
                            support,
                            (start, end),
                            crate::families::standard::records::standard_face_witness(
                                brep,
                                bindings[face].2,
                            ),
                            if relaxed_surface_edges[edge] {
                                RELAXED_STANDARD_SURFACE_POINT_TOLERANCE
                            } else {
                                edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE
                            },
                            refusal,
                        ) {
                            Ok(true) => {}
                            Ok(false) => return false,
                            Err(error) => {
                                limit_error = Some(error);
                                return true;
                            }
                        }
                    }
                    true
                });
                if let Some(error) = limit_error {
                    return Err(StandardTopologyError::Codec(error));
                }
                if pairs.is_empty() {
                    *pairs = unfiltered;
                }
            }
        }
        if let Some(options) = &mut endpoint_options {
            loop {
                let seeds = options
                    .iter()
                    .map(|pairs| {
                        <[[usize; 2]; 1]>::try_from(pairs.as_slice())
                            .ok()
                            .map(|[pair]| pair)
                    })
                    .collect::<Vec<_>>();
                let mut changed = false;
                if let Some(placement_domains) =
                    missing_edge::standard_mesh_placement_endpoint_pairs_with_cache(
                        ctx,
                        spine,
                        &edge_faces,
                        &seeds,
                        &mesh_cache,
                    )
                    .map_err(StandardTopologyError::Codec)?
                {
                    for (edge, mut domain) in placement_domains.into_iter().enumerate() {
                        if deferred_port_edges[edge] {
                            continue;
                        }
                        let mut refusal = None;
                        domain.retain(|pair| {
                            if refusal.is_some() {
                                return true;
                            }
                            match endpoint_pair_on_incident_faces(edge, *pair) {
                                Ok(on_faces) => on_faces,
                                Err(limit) => {
                                    refusal = Some(limit);
                                    false
                                }
                            }
                        });
                        if let Some(limit) = refusal {
                            return Err(StandardTopologyError::Codec(CodecError::from(limit)));
                        }
                        if domain.is_empty() {
                            continue;
                        }
                        let previous = options[edge].clone();
                        if options[edge].is_empty() {
                            options[edge] = domain;
                        } else {
                            options[edge].retain(|pair| {
                                domain.iter().any(|candidate| {
                                    missing_edge::same_unordered_pair(*pair, *candidate)
                                })
                            });
                        }
                        changed |= options[edge] != previous;
                    }
                }
                let boundary_domains = if options.iter().all(|domain| !domain.is_empty()) {
                    missing_edge::standard_mesh_prune_endpoint_candidates_with_cache(
                        ctx,
                        spine,
                        &edge_faces,
                        options,
                        &mesh_cache,
                    )
                    .map_err(StandardTopologyError::Codec)?
                } else {
                    None
                };
                if let Some(boundary_domains) = boundary_domains {
                    for (edge, mut domain) in boundary_domains.into_iter().enumerate() {
                        if deferred_port_edges[edge] {
                            continue;
                        }
                        let mut refusal = None;
                        domain.retain(|pair| {
                            if refusal.is_some() {
                                return true;
                            }
                            match endpoint_pair_on_incident_faces(edge, *pair) {
                                Ok(on_faces) => on_faces,
                                Err(limit) => {
                                    refusal = Some(limit);
                                    false
                                }
                            }
                        });
                        if let Some(limit) = refusal {
                            return Err(StandardTopologyError::Codec(CodecError::from(limit)));
                        }
                        let previous = options[edge].clone();
                        if options[edge].is_empty() {
                            options[edge] = domain;
                        } else {
                            options[edge].retain(|pair| {
                                domain.iter().any(|candidate| {
                                    missing_edge::same_unordered_pair(*pair, *candidate)
                                })
                            });
                        }
                        changed |= options[edge] != previous;
                    }
                }
                if !changed {
                    break;
                }
            }
            filter_options_on_incident_faces_preserving_native(
                options,
                &mut endpoint_candidates,
                &supports,
                &directed_native_edge_tags,
                native_endpoint_evidence.as_deref(),
                &endpoint_pair_on_incident_faces,
                refusal,
            )?;
        }
        let graph_propagated_pairs = graph_propagated_endpoint_pairs
            .as_ref()
            .and_then(|pairs| pairs.iter().copied().collect::<Option<Vec<_>>>());
        let native_endpoint_pairs = if let Some(pairs) = graph_propagated_pairs {
            Some(pairs)
        } else if let Some((options, ports)) = endpoint_options.as_ref().zip(native_ports.as_ref())
        {
            let empty_ordered_seeds;
            let port_ordered_seeds = if all_directed_ports {
                &ordered_endpoint_pairs
            } else if let Some(pairs) = native_endpoint_evidence.as_ref() {
                pairs
            } else {
                empty_ordered_seeds = ctx
                    .alloc_filled(supports.len(), None, "catia_unordered_native_port_seeds")
                    .map_err(StandardTopologyError::Codec)?;
                &empty_ordered_seeds
            };
            native_port_endpoint_pairs(ctx, options, ports, port_ordered_seeds, refusal)
                .map_err(StandardTopologyError::Codec)?
        } else {
            None
        };
        let native_endpoint_pairs = native_endpoint_pairs.map(|mut pairs| {
            if !all_directed_ports {
                for (pair, ordered) in pairs.iter_mut().zip(&ordered_endpoint_pairs) {
                    if let Some(ordered) = ordered {
                        if missing_edge::same_unordered_pair(*pair, *ordered) {
                            *pair = *ordered;
                        }
                    }
                }
            }
            pairs
        });
        let propagated_endpoint_pairs = if let Some((options, ports)) =
            endpoint_options.as_ref().zip(
                missing_edge::edge_port_identities(ctx, spine)
                    .map_err(StandardTopologyError::Codec)?,
            ) {
            let pairs = options
                .iter()
                .map(|pairs| {
                    <[[usize; 2]; 1]>::try_from(pairs.as_slice())
                        .ok()
                        .map(|pair| pair[0])
                })
                .collect::<Vec<_>>();
            missing_edge::propagate_edge_port_points_with_ordered_seeds_and_deferred(
                ctx,
                &ports,
                &pairs,
                &ordered_endpoint_pairs,
                &deferred_port_edges,
            )
            .map_err(StandardTopologyError::Codec)?
            .map(|propagated| {
                propagated
                    .into_iter()
                    .zip(options)
                    .map(|(pair, candidates)| {
                        pair.filter(|pair| {
                            candidates.iter().any(|candidate| {
                                *candidate == *pair || *candidate == [pair[1], pair[0]]
                            })
                        })
                    })
                    .collect::<Vec<_>>()
            })
        } else {
            None
        };
        let mesh_propagated_endpoint_pairs = if let Some((options, ports)) =
            endpoint_options.as_ref().zip(
                mesh_cache
                    .edge_ports(ctx, spine, &edge_faces)
                    .map_err(StandardTopologyError::Codec)?,
            ) {
            let pairs = options
                .iter()
                .map(|pairs| {
                    <[[usize; 2]; 1]>::try_from(pairs.as_slice())
                        .ok()
                        .map(|pair| pair[0])
                })
                .collect::<Vec<_>>();
            missing_edge::propagate_edge_port_points_with_ordered_seeds_and_deferred(
                ctx,
                &ports,
                &pairs,
                &ordered_endpoint_pairs,
                &deferred_port_edges,
            )
            .map_err(StandardTopologyError::Codec)?
        } else {
            None
        };
        let propagated_endpoint_pairs = combine_propagated_endpoint_pairs(
            propagated_endpoint_pairs,
            mesh_propagated_endpoint_pairs,
        );
        let mut constrained_endpoint_options = if let Some(options) = endpoint_options.as_ref() {
            let mut copied = Vec::new();
            for (edge, pairs) in options.iter().enumerate() {
                let row = if let Some(pair) = propagated_endpoint_pairs
                    .as_ref()
                    .and_then(|propagated| propagated.get(edge).copied().flatten())
                {
                    vec![pair]
                } else {
                    pairs.clone()
                };
                copied.push(row);
            }
            Some(copied)
        } else {
            None
        };
        if let (Some(options), Some(ports)) = (
            constrained_endpoint_options.as_mut(),
            mesh_cache
                .edge_ports(ctx, spine, &edge_faces)
                .map_err(StandardTopologyError::Codec)?,
        ) {
            let pruned = if deferred_port_edges.iter().any(|deferred| *deferred) {
                fbb::prune_edge_candidates_by_port_domains_with_deferred(
                    ctx,
                    &ports,
                    options,
                    &deferred_port_edges,
                )
            } else {
                fbb::prune_edge_candidates_by_port_domains(ctx, &ports, options)
            }
            .map_err(StandardTopologyError::Codec)?;
            if let Some(pruned) = pruned {
                *options = pruned;
            }
            let unique_pairs = if deferred_port_edges.iter().any(|deferred| *deferred) {
                missing_edge::unique_mesh_edge_port_candidate_pairs_with_deferred(
                    ctx,
                    &ports,
                    options,
                    &deferred_port_edges,
                )
                .map_err(StandardTopologyError::Codec)?
            } else {
                missing_edge::unique_mesh_edge_port_candidate_pairs(ctx, &ports, options)
                    .map_err(StandardTopologyError::Codec)?
                    .map(|pairs| pairs.into_iter().map(Some).collect::<Vec<_>>())
            };
            if let Some(pairs) = unique_pairs {
                for (domain, pair) in options
                    .iter_mut()
                    .zip(pairs)
                    .filter_map(|(domain, pair)| pair.map(|pair| (domain, pair)))
                {
                    domain.retain(|candidate| missing_edge::same_unordered_pair(*candidate, pair));
                }
            }
        }
        if let Some(options) = &mut constrained_endpoint_options {
            // A same-incidence row relation is not an endpoint identity. Keep its
            // complete candidate domain for exact identity and mesh constraints.
            diagnostics.empty_endpoint_domains =
                options.iter().filter(|domain| domain.is_empty()).count();
            diagnostics.singleton_endpoint_domains =
                options.iter().filter(|domain| domain.len() == 1).count();
            diagnostics.multiple_endpoint_domains =
                options.iter().filter(|domain| domain.len() > 1).count();
            diagnostics.endpoint_domain_choices = options.iter().map(Vec::len).sum();
        }
        let resolved_endpoint_pairs = propagated_endpoint_pairs
            .and_then(|pairs| pairs.into_iter().collect::<Option<Vec<_>>>());
        if let Some(pairs) = &resolved_endpoint_pairs {
            let pairs = pairs.iter().copied().map(Some).collect::<Vec<_>>();
            include_native_endpoint_pairs(&mut endpoint_candidates, &pairs);
        }
        let fbb_mesh_ports = if edge_table_form == EdgeTableForm::FbbOnly {
            mesh_cache
                .edge_ports(ctx, spine, &edge_faces)
                .map_err(StandardTopologyError::Codec)?
        } else {
            None
        };
        let mesh_topology = if edge_table_form == EdgeTableForm::FbbOnly {
            let native = if let Some(ports) = fbb_mesh_ports.as_deref() {
                topology::parse_fbb_with_native_vertices(ctx, spine, ports)
                    .map_err(StandardTopologyError::Codec)?
            } else {
                None
            };
            if native.is_some() {
                native
            } else {
                topology::parse_fbb(ctx, spine).map_err(StandardTopologyError::Codec)?
            }
        } else {
            let standard = fbb::parse_standard(ctx, spine).map_err(StandardTopologyError::Codec)?;
            if standard.is_some() {
                standard
            } else if let Some(ports) = all_directed_ports
                .then_some(native_ports.as_deref())
                .flatten()
            {
                topology::parse_fbb_with_native_vertices(ctx, spine, ports)
                    .map_err(StandardTopologyError::Codec)?
            } else {
                None
            }
        };
        let mesh_bound = (|| -> Result<Option<_>, cadmpeg_core::CodecError> {
            let Some(topology) = (!has_open_face_domains).then_some(mesh_topology).flatten() else {
                return Ok(None);
            };
            let candidate_pairs = match resolved_endpoint_pairs.as_ref() {
                Some(pairs) => Some(pairs.clone()),
                None => endpoint_candidates
                    .iter()
                    .map(|candidates| <[usize; 2]>::try_from(candidates.as_slice()).ok())
                    .collect::<Option<Vec<_>>>(),
            };
            let endpoint_pairs = if let Some(pairs) = candidate_pairs {
                Some(pairs)
            } else {
                let Some(vertices) = topology.edge_vertices(ctx)? else {
                    return Ok(None);
                };
                let ports = vertices
                    .into_iter()
                    .map(|[left, right]| {
                        Some([u32::try_from(left).ok()?, u32::try_from(right).ok()?])
                    })
                    .collect::<Option<Vec<_>>>();
                let Some(ports) = ports else {
                    return Ok(None);
                };
                let Some(options) = constrained_endpoint_options.as_ref() else {
                    return Ok(None);
                };
                missing_edge::bind_edge_port_candidates(ctx, &ports, options)?
            };
            let Some(endpoint_pairs) = endpoint_pairs else {
                return Ok(None);
            };
            let Some(point_assignment) = topology.bind_vertex_points(ctx, &endpoint_pairs)? else {
                return Ok(None);
            };
            Ok(Some((topology, point_assignment)))
        })();
        let mesh_bound = match mesh_bound {
            Ok(bound) => bound,
            Err(error) => return Err(StandardTopologyError::Codec(error)),
        };
        let circle_anchors = supports
            .iter()
            .zip(&endpoint_candidates)
            .map(|(support, candidates)| match &support.geometry {
                crate::families::standard::records::StandardCurveGeometry::Circle { .. } => {
                    <[usize; 2]>::try_from(candidates.as_slice()).ok()
                }
                crate::families::standard::records::StandardCurveGeometry::Line
                | crate::families::standard::records::StandardCurveGeometry::Bspline => None,
            })
            .collect::<Vec<_>>();
        let native_fbb_topology = if (all_directed_ports || has_visualization_endpoint_pairs)
            && edge_table_form == EdgeTableForm::FbbOnly
            && !has_open_face_domains
        {
            if let Some(pairs) = native_endpoint_pairs.as_ref() {
                fbb::parse_fbb_endpoints_with_edge_classes(
                    ctx,
                    work_budget,
                    spine,
                    &edge_faces,
                    pairs,
                    Some(&edge_classes),
                )
                .map_err(StandardTopologyError::Codec)?
            } else {
                None
            }
        } else {
            None
        };
        let mut selected_face_assignment = None;
        let (mut topology, point_assignment) = if let Some(bound) = mesh_bound {
        bound
    } else if let Some(topology) = native_fbb_topology {
        let point_assignment = (0..ir.geometry.points.len()).collect::<Vec<_>>();
        (topology, point_assignment)
    } else if let Some(topology) = (|| -> Result<Option<_>, cadmpeg_core::CodecError> {
        if has_open_face_domains || !(all_directed_ports || has_visualization_endpoint_pairs) {
            return Ok(None);
        }
        if let Some(pairs) = native_endpoint_pairs.as_ref() {
            fbb::parse_standard_endpoints_with_edge_classes(
                ctx,
                work_budget,
                spine,
                &edge_faces,
                pairs,
                Some(&edge_classes),
            )
        } else {
            Ok(None)
        }
    })()
    .map_err(StandardTopologyError::Codec)?
    {
        let point_assignment = (0..ir.geometry.points.len()).collect::<Vec<_>>();
        (topology, point_assignment)
    } else if let Some(bound) = (|| -> Result<Option<_>, cadmpeg_core::CodecError> {
        let Some(options) = constrained_endpoint_options.as_ref() else {
            return Ok(None);
        };
        let edge_identity_evidence = supports
            .iter()
            .enumerate()
            .map(|(edge, _)| {
                standard_edge_identity_is_admitted(
                    ordered_endpoint_pairs[edge],
                    native_endpoint_evidence
                        .as_ref()
                        .and_then(|pairs| pairs.get(edge).copied().flatten()),
                    native_supports_by_row[edge].is_some(),
                    !limit_curve_bindings[edge].is_empty(),
                )
            })
            .collect::<Vec<_>>();
        let edge_direction_evidence = match native_endpoint_evidence.as_ref() {
            Some(pairs) => pairs
                .iter()
                .enumerate()
                .map(|(edge, pair)| {
                    pair.is_some() && directed_native_edge_tags.contains(&supports[edge].tag)
                })
                .collect::<Vec<_>>(),
            None => ctx.alloc_filled(
                supports.len(),
                false,
                "catia_standard_missing_direction_evidence",
            )?,
        };
        let mut point_positions = Vec::new();
        for point in &ir.geometry.points {
            point_positions.push(point.position().get());
        }
        let mut solver_deferred_edges = deferred_port_edges.clone();
        if let Some(ports) = missing_edge::edge_port_identities(ctx, spine)? {
            if !missing_edge::expand_deferred_edge_port_components(
                &ports,
                &mut solver_deferred_edges,
            ) {
                return Ok(None);
            }
        }
        let circle_selection_bounded = Cell::new(false);
        let solve_mesh_candidate =
            |selected_edge_faces: &[[usize; 2]],
             selected_supports: &[crate::families::standard::records::StandardCurveSupport],
             selected_edge_classes: &[usize],
             solve_budget: &WorkBudget|
             -> Result<mesh_quotient::MeshCandidateSolve, cadmpeg_core::CodecError> {
                // FBB-only rows are complete boundary runs. Their global
                // handle quotient is the incidence source.
                let mut solver_options = standard_endpoint_options_for_selected_faces(
                    ctx,
                    ir,
                    bindings,
                    &surface_indices,
                    selected_supports,
                    &point_positions,
                    (options, &edge_identity_evidence),
                )?;
                for (edge, deferred) in solver_deferred_edges.iter().copied().enumerate() {
                    if deferred && !edge_identity_evidence[edge] {
                        solver_options[edge].clear();
                    }
                }
                let endpoint_pairs_on_selected_faces = |pairs: &[Option<[usize; 2]>]| {
                    if pairs.len() != selected_supports.len() {
                        return false;
                    }
                    pairs.iter().enumerate().all(|(edge, pair)| {
                        let Some(pair) = pair else {
                            return true;
                        };
                        pair.iter().all(|point| {
                            selected_supports[edge]
                                .faces
                                .iter()
                                .all(|face| point_on_face(*face, *point))
                        })
                    })
                };
                let line_constraint = StandardLinePairConstraint::new(
                    &ir.geometry.points,
                    selected_supports,
                    &solver_options,
                );
                let circle_constraint =
                    StandardCirclePairConstraint::new(selected_supports, &solver_options);
                let face_domain_edges = match open_face_domains.as_ref() {
                    Some(domains) => domains
                        .iter()
                        .map(|domain| !domain.is_empty())
                        .collect::<Vec<_>>(),
                    None => ctx.alloc_filled(
                        solver_options.len(),
                        false,
                        "catia_standard_missing_face_domain_edges",
                    )?,
                };
                let selected_circle_constraint_edges = selected_supports
                    .iter()
                    .enumerate()
                    .map(|(edge, support)| {
                        matches!(
                            support.geometry,
                            crate::families::standard::records::StandardCurveGeometry::Circle { .. }
                        ) && solver_options[edge].len() > 1
                    })
                    .collect::<Vec<_>>();
                let partial_constraint_edges = selected_circle_constraint_edges
                    .iter()
                    .zip(line_constraint.flexible_edge_mask())
                    .zip(&face_domain_edges)
                    .map(|((circle, line), face)| *circle || line || *face)
                    .collect::<Vec<_>>();
                let preferred_budget =
                    solve_budget.child_slice(mesh_quotient::MAX_MESH_CONSTRAINT_OPERATIONS);
                let preferred = mesh_quotient::standard_candidate::parse_standard_mesh_candidate_outcome(
                    ctx,
                    crate::solve::mesh_quotient::standard_candidate::ParseStandardMeshCandidateOutcomeInputs {
                        bytes: spine,
                        edge_faces: selected_edge_faces,
                        edge_candidates: &solver_options,
                        edge_classes: selected_edge_classes,
                        edge_geometry: &edge_geometry,
                        edge_identity_evidence: &edge_identity_evidence,
                        edge_direction_evidence: &edge_direction_evidence,
                        global_handle_ports: has_open_face_domains,
                        partial_constraint_edges: &partial_constraint_edges,
                        preferred_assignment_edges: &partial_constraint_edges,
                        priority_edges: Some(&partial_constraint_edges),
                        assignment_dependencies: None,
                        mesh_cache: Some(&mesh_cache),
                        budget: &preferred_budget,
                        partial_solution_valid: |pairs| {
                            endpoint_pairs_on_selected_faces(pairs)
                                && line_constraint
                                    .edge_pairs(pairs)
                                    .is_some_and(|pairs| line_constraint.is_valid(&pairs))
                        },
                        complete_solution_valid: |pairs| {
                            endpoint_pairs_on_selected_faces(pairs)
                                && line_constraint
                                    .edge_pairs(pairs)
                                    .is_some_and(|pairs| line_constraint.is_simple(&pairs))
                                && circle_constraint.solution_is_simple(
                                    ir,
                                    bindings,
                                    &surface_indices,
                                    selected_supports,
                                    &solver_options,
                                    pairs,
                                )
                        },
                    },
                )?;
                if circle_constraint.selection_bounded() {
                    circle_selection_bounded.set(true);
                }
                if solve_budget.consume_child(&preferred_budget).is_err() {
                    return Ok(mesh_quotient::MeshSolve::Failed(
                        mesh_quotient::MeshCandidateFailure::Exhausted(
                            mesh_quotient::MeshCandidateExhaustion::FaceDomainEnumeration,
                        ),
                    ));
                }
                let has_circle_preference = selected_circle_constraint_edges
                    .iter()
                    .any(|constrained| *constrained);
                if has_circle_preference {
                    // Circular interval choice is a preference because both
                    // complementary arcs can be valid. The fallback relaxes
                    // only that choice; straight-carrier interval overlap is
                    // an invalid endpoint relation in both searches.
                    let fallback_budget =
                        solve_budget.child_slice(mesh_quotient::MAX_MESH_CONSTRAINT_OPERATIONS);
                    let fallback = mesh_quotient::standard_candidate::parse_standard_mesh_candidate_outcome(
                        ctx,
                        crate::solve::mesh_quotient::standard_candidate::ParseStandardMeshCandidateOutcomeInputs {
                            bytes: spine,
                            edge_faces: selected_edge_faces,
                            edge_candidates: &solver_options,
                            edge_classes: selected_edge_classes,
                            edge_geometry: &edge_geometry,
                            edge_identity_evidence: &edge_identity_evidence,
                            edge_direction_evidence: &edge_direction_evidence,
                            global_handle_ports: has_open_face_domains,
                            partial_constraint_edges: &partial_constraint_edges,
                            preferred_assignment_edges: &partial_constraint_edges,
                            priority_edges: Some(&partial_constraint_edges),
                            assignment_dependencies: None,
                            mesh_cache: Some(&mesh_cache),
                            budget: &fallback_budget,
                            partial_solution_valid: |pairs| {
                                endpoint_pairs_on_selected_faces(pairs)
                                    && line_constraint
                                        .edge_pairs(pairs)
                                        .is_some_and(|pairs| line_constraint.is_simple(&pairs))
                            },
                            complete_solution_valid: |pairs| {
                                endpoint_pairs_on_selected_faces(pairs)
                                    && line_constraint
                                        .edge_pairs(pairs)
                                        .is_some_and(|pairs| line_constraint.is_simple(&pairs))
                            },
                        },
                    )?;
                    if solve_budget.consume_child(&fallback_budget).is_err() {
                        return Ok(mesh_quotient::MeshSolve::Failed(
                            mesh_quotient::MeshCandidateFailure::Exhausted(
                                mesh_quotient::MeshCandidateExhaustion::FaceDomainEnumeration,
                            ),
                        ));
                    }
                    Ok(retry_rejected_mesh_solution(preferred, || fallback))
                } else {
                    Ok(preferred)
                }
            };
        let outcome = if has_open_face_domains {
            let domains = open_face_domains.as_deref().unwrap_or_default();
            let face_assignments = endpoint_face_assignments.as_deref().map_or(
                mesh_quotient::MeshFaceAssignmentCandidates::Domains {
                    edge_faces: &edge_faces,
                    allowed_faces: domains,
                    face_count,
                },
                |assignments| mesh_quotient::MeshFaceAssignmentCandidates::Concrete {
                    assignments,
                    face_count,
                },
            );
            match mesh_quotient::standard_candidate::parse_standard_mesh_candidate_outcome_with_face_assignments(
                face_assignments,
                work_budget,
                |selected_edge_faces, branch_budget| {
                    let mut selected_supports = Vec::new();

                    selected_supports.extend(supports.iter().zip(selected_edge_faces).map(
                        |(support, faces)| {
                            let mut selected = *support;
                            selected.faces = *faces;
                            selected
                        },
                    ));
                    let selected_edge_classes = standard_curve_edge_classes(&selected_supports);
                    solve_mesh_candidate(
                        selected_edge_faces,
                        &selected_supports,
                        &selected_edge_classes,
                        branch_budget,
                    )
                },
            )? {
                mesh_quotient::MeshSolve::Solved((faces, topology, assignment)) => {
                    selected_face_assignment = Some(faces);
                    mesh_quotient::MeshSolve::Solved((topology, assignment))
                }
                mesh_quotient::MeshSolve::Failed(failure) => {
                    mesh_quotient::MeshSolve::Failed(failure)
                }
            }
        } else {
            solve_mesh_candidate(&edge_faces, &supports, &edge_classes, work_budget)?
        };
        if circle_selection_bounded.get() {
            push_circular_selection_bounded(refusal);
        }
        Ok(match outcome {
            mesh_quotient::MeshSolve::Solved(candidate) => Some(candidate),
            mesh_quotient::MeshSolve::Failed(failure) => {
                diagnostics.mesh_failure = Some(failure);
                None
            }
        })
    })()
    .map_err(StandardTopologyError::Codec)?
    {
        bound
    } else if let Some(topology) = (|| -> Result<Option<_>, cadmpeg_core::CodecError> {
        if has_open_face_domains {
            return Ok(None);
        }
        if let Some(options) = constrained_endpoint_options.as_ref() {
            if let Some(ports) = mesh_cache.edge_ports(ctx, spine, &edge_faces)? {
                let candidate = fbb::parse_standard_port_endpoint_candidates(
                    ctx,
                    spine,
                    &edge_faces,
                    options,
                    &ports,
                    work_budget,
                )?;
                if candidate.is_some() {
                    return Ok(candidate);
                }
            }
        }
        if !(all_directed_ports || has_visualization_endpoint_pairs) {
            if let Some(pairs) = native_endpoint_pairs.as_ref() {
                let candidate = if edge_table_form == EdgeTableForm::FbbOnly {
                    fbb::parse_fbb_endpoints_with_edge_classes(
                        ctx,
                        work_budget,
                        spine,
                        &edge_faces,
                        pairs,
                        Some(&edge_classes),
                    )?
                } else {
                    fbb::parse_standard_endpoints_with_edge_classes(
                        ctx,
                        work_budget,
                        spine,
                        &edge_faces,
                        pairs,
                        Some(&edge_classes),
                    )?
                };
                if candidate.is_some() {
                    return Ok(candidate);
                }
            }
        }
        let Some(options) = constrained_endpoint_options.as_ref() else {
            return Ok(None);
        };
        fbb::parse_standard_endpoint_candidates(ctx, spine, &edge_faces, options, work_budget)
    })()
    .map_err(StandardTopologyError::Codec)?
    {
        let point_assignment = (0..ir.geometry.points.len()).collect::<Vec<_>>();
        (topology, point_assignment)
    } else if let Some(topology) = (if has_open_face_domains {
        Ok(None)
    } else {
        fbb::parse_standard_motif(ctx, work_budget, spine, &edge_faces, &circle_anchors)
    })
    .map_err(StandardTopologyError::Codec)?
    {
        let point_assignment = (0..ir.geometry.points.len()).collect::<Vec<_>>();
        (topology, point_assignment)
    } else {
        // A local search limit leaves this candidate without topology.
        return Err(StandardTopologyFailure::unsolved(
            work_budget.exhausted(),
            diagnostics.mesh_failure,
        )
        .into());
    };
        if let Some(faces) = selected_face_assignment {
            edge_faces = faces;
            for (support, faces) in supports.iter_mut().zip(&edge_faces) {
                support.faces = *faces;
            }
        }
        let Some(edge_vertices) = validate_standard_topology(
            ctx,
            ir,
            annotations,
            &mut topology,
            &point_assignment,
            StandardTopologyValidation {
                supports: &supports,
                endpoint_candidates: &endpoint_candidates,
            },
            admission,
        )
        .map_err(StandardTopologyError::Codec)?
        else {
            return Err(StandardTopologyFailure::InvalidTopologySolution.into());
        };
        let Some(topology) =
            crate::families::standard::topology::admitted::StandardTopology::new(topology)
        else {
            return Err(StandardTopologyFailure::InvalidTopologySolution.into());
        };
        let mut resolved_limit_curve_bindings = Vec::new();
        for (edge, logical_vertices) in edge_vertices.iter().enumerate() {
            let points = [
                point_assignment[logical_vertices[0]],
                point_assignment[logical_vertices[1]],
            ];
            resolved_limit_curve_bindings.push(resolve_standard_limit_curve_binding(
                &limit_curve_bindings[edge],
                points,
            ));
        }
        *bound_limit_curve_count = resolved_limit_curve_bindings
            .iter()
            .filter(|binding| binding.is_some())
            .count();
        emit_standard_topology(
            ctx,
            crate::families::standard::decode::EmitStandardTopologyInputs {
                ir,
                annotations,
                bindings,
                brep,
                face_bounds: face_bounds.unwrap_or(&[]),
                surface_indices: &surface_indices,
                supports: &supports,
                edge_vertices: &edge_vertices,
                point_assignment: &point_assignment,
                topology: &topology,
                native_edge_supports: &native_supports_by_row,
                limit_curve_bindings: &resolved_limit_curve_bindings,
                limit_curves,
                refusal,
                admission,
            },
        )
        .map_err(|error| match error {
            cadmpeg_core::CodecError::ResourceLimit(_) => StandardTopologyError::Codec(error),
            _ => StandardTopologyError::Semantic(StandardTopologyFailure::InadmissibleNeutralModel),
        })?;
        Ok(())
    })();
    (result, narrowed_by_successors)
}

#[derive(Clone, Copy)]
struct StandardTopologyValidation<'a> {
    supports: &'a [crate::families::standard::records::StandardCurveSupport],
    endpoint_candidates: &'a [Vec<usize>],
}

/// Validates the solved topology against the decoded model, applies body kinds
/// and face partitioning, and returns the per-edge logical vertex pairs.
fn validate_standard_topology(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    topology: &mut crate::families::standard::topology::StandardTopologyDraft,
    point_assignment: &[usize],
    validation: StandardTopologyValidation<'_>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<Option<Vec<[usize; 2]>>, cadmpeg_core::CodecError> {
    let StandardTopologyValidation {
        supports,
        endpoint_candidates,
    } = validation;
    let face_count = ir.geometry.faces.len();
    if topology.face_count() != face_count
        || topology.edge_rows().len() != supports.len()
        || topology.vertex_points().len() != ir.geometry.points.len()
        || !topology
            .vertex_points()
            .iter()
            .zip(&ir.geometry.points)
            .all(|(stored, point)| {
                stored[0] == point.position().get().x
                    && stored[1] == point.position().get().y
                    && stored[2] == point.position().get().z
            })
    {
        return Ok(None);
    }
    let face_groups = [topology.face_count()];
    if topology
        .orient_solid_body_cycles(ctx, &face_groups)?
        .is_none()
    {
        return Ok(None);
    }
    let Some(body_kinds) = topology.body_kinds(&face_groups)? else {
        return Ok(None);
    };
    let Some(edge_vertices) = topology.edge_vertices(ctx)? else {
        return Ok(None);
    };
    if edge_vertices.iter().enumerate().any(|(edge, vertices)| {
        let start = point_assignment[vertices[0]];
        let end = point_assignment[vertices[1]];
        !endpoint_candidates[edge].is_empty()
            && (!endpoint_candidates[edge].contains(&start)
                || !endpoint_candidates[edge].contains(&end))
    }) {
        return Ok(None);
    }
    let mut body_arena_indices = Vec::new();
    for body_index in 0..body_kinds.len() {
        let id = standard_id("body", format_args!("{body_index}"), BodyId::mint)?;
        let Some(arena_index) = ir.geometry.bodies.iter().position(|body| body.id == id) else {
            return Ok(None);
        };
        body_arena_indices.push(arena_index);
    }
    for (&arena_index, &kind) in body_arena_indices.iter().zip(&body_kinds) {
        ir.geometry.bodies[arena_index].kind = kind;
    }
    if !partition_standard_face_components(
        ir,
        annotations,
        &topology.face_components()?,
        admission,
    )? {
        return Ok(None);
    }
    Ok(Some(edge_vertices))
}

/// Mint a `catia:standard:{kind}#{key}` identity.
fn standard_id<T>(
    kind: &'static str,
    key: std::fmt::Arguments<'_>,
    mint: impl FnOnce(String) -> Result<T, cadmpeg_ir::ids::IdentityError>,
) -> Result<T, CodecError> {
    let id = format!("catia:standard:{kind}#{key}");
    mint(id).map_err(CodecError::malformed)
}

/// The face's loop ids and their classification, built once from the boundary
/// rows the solved topology states for this face.
fn standard_face_loops(
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    topology: &crate::families::standard::topology::admitted::StandardTopology,
    face_index: usize,
    point_assignment: &[usize],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<cadmpeg_ir::topology::FaceLoops, CodecError> {
    let Some(face_topology) = topology.faces().get(face_index) else {
        return Ok(match bindings.get(face_index) {
            Some((surface, _, _)) => crate::assemble::unspecified_loops_on(ir, surface, Vec::new()),
            None => cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        });
    };
    let mut ids = Vec::new();

    for loop_index in 0..face_topology.boundaries().len() {
        ids.push(standard_id(
            "loop",
            format_args!("{face_index}:{loop_index}"),
            LoopId::mint,
        )?);
    }
    let unspecified = || -> Result<_, CodecError> {
        let mut copy = Vec::new();
        for id in &ids {
            let id = id.clone();
            copy.push(id);
        }
        Ok(match bindings.get(face_index) {
            Some((surface, _, _)) => crate::assemble::unspecified_loops_on(ir, surface, copy),
            None => cadmpeg_ir::topology::FaceLoops::unspecified(copy),
        })
    };
    if let [single] = ids.as_slice() {
        return Ok(cadmpeg_ir::topology::FaceLoops::classified(
            single.clone(),
            Vec::new(),
        ));
    }
    let Some(surface_id) = bindings.get(face_index).map(|binding| &binding.0) else {
        return unspecified();
    };
    let Some(&surface_index) = surface_indices.get(surface_id) else {
        return unspecified();
    };
    let Some(surface) = ir.geometry.surfaces.get(surface_index) else {
        return unspecified();
    };
    let mut rows = Vec::new();
    for (boundary, id) in face_topology.boundaries().iter().zip(&ids) {
        let mut points = Vec::new();
        for coedge in boundary.coedges() {
            let Some(point) = point_assignment
                .get(coedge.start_vertex)
                .and_then(|index| ir.geometry.points.get(*index))
            else {
                return unspecified();
            };
            points.push(point.position().get());
        }
        let id = id.clone();
        rows.push((id, points));
    }
    crate::boundary_roles::classify_surface_boundaries(&surface.geometry, &rows, refusal)
}

/// Align an axis-free standard sphere's arbitrary polar frame to its boundary
/// small-circle axis when all incident circular edges become latitudes or
/// meridians in that chart.
///
/// Rotating a sphere's right-handed orthonormal frame preserves both its 3D
/// locus and its outward radial normal while turning off-Z spherical-cap rims
/// into exact isoparametric pcurves.
fn align_standard_sphere_polar_axes(
    ir: &mut CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    curve_indices: &HashMap<CurveId, usize>,
    topology: &crate::families::standard::topology::admitted::StandardTopology,
) -> Vec<SurfaceId> {
    let mut recharted = Vec::new();
    let mut sphere_faces: HashMap<usize, Vec<usize>> = HashMap::new();
    for (face_index, (surface_id, _, _)) in bindings.iter().enumerate() {
        let Some(&surface_index) = surface_indices.get(surface_id) else {
            continue;
        };
        if matches!(
            ir.geometry.surfaces.get(surface_index).map(|s| &s.geometry),
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)))
        ) {
            sphere_faces
                .entry(surface_index)
                .or_default()
                .push(face_index);
        }
    }
    for (surface_index, faces) in sphere_faces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) =
            &ir.geometry.surfaces[surface_index].geometry
        else {
            continue;
        };
        let sphere_center = sphere.center().get();
        let current_axis = *sphere.frame().axis().as_raw();
        let mut circles = Vec::new();
        let mut has_procedural = false;
        for &face_index in &faces {
            let Some(face_topology) = topology.faces().get(face_index) else {
                continue;
            };
            for boundary in face_topology.boundaries() {
                for edge_use in boundary.coedges() {
                    let Some(curve_id) = ir
                        .geometry
                        .edges
                        .get(edge_use.edge_row)
                        .and_then(|edge| edge.curve())
                    else {
                        continue;
                    };
                    let Some(curve) = curve_indices
                        .get(curve_id)
                        .and_then(|&index| ir.geometry.curves.get(index))
                    else {
                        continue;
                    };
                    match &curve.geometry {
                        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) => {
                            circles.push(*circle);
                        }
                        CurveGeometry::Procedural { .. } => {
                            has_procedural = true;
                        }
                        CurveGeometry::Solved(_) => {}
                    }
                }
            }
        }
        if has_procedural || circles.is_empty() {
            continue;
        }
        let Some(candidate_axis) = circles.iter().find_map(|circle| {
            (circle.center().get().distance(sphere_center) > SPHERE_CENTER_COINCIDENCE_TOLERANCE)
                .then_some(*circle.frame().axis())
        }) else {
            continue;
        };
        let target = *candidate_axis.as_raw();
        if current_axis.dot(target).abs() >= 1.0 - 1.0e-4 {
            continue;
        }
        let all_isoparametric = circles.iter().all(|circle| {
            let dot = circle.frame().axis().as_raw().dot(target).abs();
            if circle.center().get().distance(sphere_center) > SPHERE_CENTER_COINCIDENCE_TOLERANCE {
                dot >= 1.0 - 1.0e-4
            } else {
                dot >= 1.0 - 1.0e-4 || dot <= 1.0e-4
            }
        });
        if !all_isoparametric {
            continue;
        }
        let Some(ref_dir) =
            UnitVector3::new(cadmpeg_ir::geometry::derive_reference_direction(target))
        else {
            continue;
        };
        let Some(frame) = OrthonormalFrame3::from_units(candidate_axis, ref_dir) else {
            continue;
        };
        let sphere_center = sphere.center();
        let sphere_radius = sphere.radius();
        let surface = &mut ir.geometry.surfaces[surface_index];
        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::new(sphere_center, frame, sphere_radius),
        ));
        recharted.push(surface.id.clone());
    }
    recharted
}

/// Emits the edge, loop, coedge, and pcurve IR layers for the solved topology.
struct EmitStandardTopologyInputs<
    'input0,
    'input1,
    'input2,
    'input3,
    'input4,
    'input5,
    'input6,
    'input7,
    'input8,
    'input9,
    'input10,
    'input11,
    'input12,
    'input13,
    'input14,
    'input15,
    'input16,
    AnnotationAccount,
> {
    ir: &'input0 mut CadIr,
    annotations: &'input1 mut AnnotationBuilder<AnnotationAccount>,
    bindings: &'input2 [(SurfaceId, bool, usize)],
    brep: &'input3 [u8],
    face_bounds: &'input3 [Option<crate::families::standard::records::StandardFaceBounds>],
    surface_indices: &'input4 HashMap<SurfaceId, usize>,
    supports: &'input5 [crate::families::standard::records::StandardCurveSupport],
    edge_vertices: &'input6 [[usize; 2]],
    point_assignment: &'input7 [usize],
    topology: &'input8 crate::families::standard::topology::admitted::StandardTopology,
    native_edge_supports: &'input9 [Option<&'input10 StandardEdgeSupport>],
    limit_curve_bindings: &'input11 [Option<StandardLimitCurveBinding>],
    limit_curves: &'input12 [NurbsCurve],
    refusal: &'input13 mut crate::nurbs::LaneRefusals,
    admission: &'input16 mut FamilyEntityAdmission<'input14, 'input15>,
}

/// Refine `f32`-quantized standard vertices that sit at the exact `f64`
/// intersection (or tangency) of two coplanar circular edges on a shared plane.
/// Eliminates micro-nanometer arc crossings caused by `f32` vertex roundoff.
fn refine_planar_circle_intersection_vertices(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    supports: &[crate::families::standard::records::StandardCurveSupport],
    (edge_vertices, point_assignment): (&[[usize; 2]], &[usize]),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<(), cadmpeg_core::CodecError> {
    // resource-cap: MAX_F32_SNAP_MM = N
    const MAX_F32_SNAP_MM: f64 = 2.0e-4;
    // resource-cap: MAX_TANGENCY_CUSP_SNAP_MM = N
    const MAX_TANGENCY_CUSP_SNAP_MM: f64 = 2.5e-2;
    const SHALLOW_TANGENCY_OVERLAP_MM: f64 = 1.0e-4;
    const PLANE_COPLANAR_TOL_MM: f64 = 1.0e-4;
    const TANGENCY_SLOP_MM: f64 = 5.0e-4;
    // resource-cap: MAX_CIRCLE_RESIDUAL_MM = N
    const MAX_CIRCLE_RESIDUAL_MM: f64 = 1.0e-5;
    // resource-cap: MAX_OTHER_DEGRADATION_MM = N
    const MAX_OTHER_DEGRADATION_MM: f64 = 5.0e-5;
    const MIN_CIRCLE_CENTER_SEPARATION_MM: f64 = 1.0e-6;
    const MIN_VERTEX_SNAP_MM: f64 = 1.0e-12;
    const EXACT_CIRCLE_INTERSECTION_MM: f64 = 1.0e-10;

    struct IncidentCircle {
        center: Point3,
        radius: f64,
        faces: [usize; 2],
        other_end: Option<Point3>,
    }

    let mut point_edges: Vec<Vec<usize>> = vec![Vec::new(); ir.geometry.points.len()];
    let mut moved_count = 0usize;
    let mut max_displacement_mm = 0.0_f64;
    for (edge_index, logical) in edge_vertices.iter().enumerate() {
        for &lv in logical {
            if let Some(&pt_idx) = point_assignment.get(lv) {
                if let Some(slot) = point_edges.get_mut(pt_idx) {
                    if !slot.contains(&edge_index) {
                        slot.push(edge_index);
                    }
                }
            }
        }
    }

    for (pt_idx, incident) in point_edges.iter().enumerate() {
        if incident.len() < 2 {
            continue;
        }
        let p_old = ir.geometry.points[pt_idx].position().get();
        let mut circles: Vec<IncidentCircle> = Vec::new();
        for &edge_idx in incident {
            let support = &supports[edge_idx];
            if let crate::families::standard::records::StandardCurveGeometry::Circle {
                center,
                radius,
            } = support.geometry
            {
                let other_end = edge_vertices[edge_idx]
                    .into_iter()
                    .filter_map(|lv| point_assignment.get(lv).copied())
                    .find(|&p| p != pt_idx)
                    .map(|p| ir.geometry.points[p].position().get());
                circles.push(IncidentCircle {
                    center: center.get(),
                    radius: radius.get(),
                    faces: support.faces,
                    other_end,
                });
            }
        }
        if circles.len() < 2 {
            continue;
        }

        let mut best_snap: Option<(f64, Point3)> = None;
        'pair_loop: for i in 0..circles.len() {
            for j in (i + 1)..circles.len() {
                let IncidentCircle {
                    center: c1,
                    radius: r1,
                    faces: f1,
                    other_end: other1,
                } = circles[i];
                let IncidentCircle {
                    center: c2,
                    radius: r2,
                    faces: f2,
                    other_end: other2,
                } = circles[j];
                if c1.distance(c2) <= 1.0e-4 {
                    continue;
                }
                // Find a shared planar face containing both circle centers.
                let shared_plane = f1
                    .into_iter()
                    .find(|face| f2.contains(face))
                    .and_then(|face| face_surface(ir, bindings, surface_indices, face))
                    .and_then(|surface| match &surface.geometry {
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
                        _ => None,
                    });
                let Some(plane) = shared_plane else {
                    continue;
                };
                let origin = plane.origin().get();
                let normal = *plane.frame().axis().as_raw();
                let u_axis = *plane.frame().reference().as_raw();
                let v_axis = normal.cross(u_axis);
                if c1.vector_from(origin).dot(normal).abs() > PLANE_COPLANAR_TOL_MM
                    || c2.vector_from(origin).dot(normal).abs() > PLANE_COPLANAR_TOL_MM
                {
                    continue;
                }
                let to_2d = |p: Point3| -> [f64; 2] {
                    let diff = p.vector_from(origin);
                    [diff.dot(u_axis), diff.dot(v_axis)]
                };
                let c1_2d = to_2d(c1);
                let c2_2d = to_2d(c2);
                let q_old = to_2d(p_old);
                let dx = c2_2d[0] - c1_2d[0];
                let dy = c2_2d[1] - c1_2d[1];
                let dist = dx.hypot(dy);
                if !dist.is_finite() || dist <= MIN_CIRCLE_CENTER_SEPARATION_MM {
                    continue;
                }
                let ex = [dx / dist, dy / dist];
                let ey = [-ex[1], ex[0]];
                let proj = (r1 * r1 - r2 * r2 + dist * dist) / (2.0 * dist);
                let h_sq = r1 * r1 - proj * proj;
                let shallow_ext_overlap =
                    r1 + r2 > dist && (r1 + r2 - dist) <= SHALLOW_TANGENCY_OVERLAP_MM;
                let shallow_int_overlap = dist > (r1 - r2).abs()
                    && (dist - (r1 - r2).abs()) <= SHALLOW_TANGENCY_OVERLAP_MM;
                let is_shallow_tangency =
                    h_sq > 0.0 && (shallow_ext_overlap || shallow_int_overlap);
                let candidates_2d: Vec<[f64; 2]> = if h_sq >= 0.0 {
                    let h = h_sq.sqrt();
                    vec![
                        [
                            c1_2d[0] + proj * ex[0] + h * ey[0],
                            c1_2d[1] + proj * ex[1] + h * ey[1],
                        ],
                        [
                            c1_2d[0] + proj * ex[0] - h * ey[0],
                            c1_2d[1] + proj * ex[1] - h * ey[1],
                        ],
                    ]
                } else if (dist - (r1 + r2)).abs() <= TANGENCY_SLOP_MM
                    || (dist - (r1 - r2).abs()).abs() <= TANGENCY_SLOP_MM
                {
                    vec![[c1_2d[0] + proj * ex[0], c1_2d[1] + proj * ex[1]]]
                } else {
                    continue;
                };
                let (cand_2d, max_snap) = if is_shallow_tangency && candidates_2d.len() == 2 {
                    // For a shallow tangent circle overlap lens, pick the exact
                    // intersection point that lies on the approach side of BOTH
                    // arcs (shortening both arcs so they meet cleanly without
                    // crossing inside the micro-lens).
                    let mut cusp_pick = None;
                    if let (Some(o1), Some(o2)) = (other1, other2) {
                        let q1 = to_2d(o1);
                        let q2 = to_2d(o2);
                        let d1 = [q1[0] - q_old[0], q1[1] - q_old[1]];
                        let d2 = [q2[0] - q_old[0], q2[1] - q_old[1]];
                        let matches: Vec<[f64; 2]> = candidates_2d
                            .iter()
                            .copied()
                            .filter(|c| {
                                let step = [c[0] - q_old[0], c[1] - q_old[1]];
                                step[0] * d1[0] + step[1] * d1[1] > 0.0
                                    && step[0] * d2[0] + step[1] * d2[1] > 0.0
                            })
                            .collect();
                        if matches.len() == 1 {
                            cusp_pick = Some((matches[0], MAX_TANGENCY_CUSP_SNAP_MM));
                        }
                    }
                    if let Some(pick) = cusp_pick {
                        pick
                    } else if let Some(nearest) = candidates_2d.into_iter().min_by(|u, v| {
                        let du = (u[0] - q_old[0]).hypot(u[1] - q_old[1]);
                        let dv = (v[0] - q_old[0]).hypot(v[1] - q_old[1]);
                        du.total_cmp(&dv)
                    }) {
                        (nearest, MAX_F32_SNAP_MM)
                    } else {
                        continue;
                    }
                } else if let Some(nearest) = candidates_2d.into_iter().min_by(|u, v| {
                    let du = (u[0] - q_old[0]).hypot(u[1] - q_old[1]);
                    let dv = (v[0] - q_old[0]).hypot(v[1] - q_old[1]);
                    du.total_cmp(&dv)
                }) {
                    (nearest, MAX_F32_SNAP_MM)
                } else {
                    continue;
                };
                let p_new = Point3::new(
                    origin.x + cand_2d[0] * u_axis.x + cand_2d[1] * v_axis.x,
                    origin.y + cand_2d[0] * u_axis.y + cand_2d[1] * v_axis.y,
                    origin.z + cand_2d[0] * u_axis.z + cand_2d[1] * v_axis.z,
                );
                let snap_dist = p_new.distance(p_old);
                if !snap_dist.is_finite() || snap_dist <= MIN_VERTEX_SNAP_MM || snap_dist > max_snap
                {
                    continue;
                }
                let res_new = (p_new.distance(c1) - r1)
                    .abs()
                    .max((p_new.distance(c2) - r2).abs());
                let res_old = (p_old.distance(c1) - r1)
                    .abs()
                    .max((p_old.distance(c2) - r2).abs());
                if res_new > MAX_CIRCLE_RESIDUAL_MM || (!is_shallow_tangency && res_new >= res_old)
                {
                    continue;
                }
                // Guard: do not collapse any incident edge or degrade distance to
                // any other incident analytic circle, plane, or revolution surface.
                let mut ok = true;
                for &edge_idx in incident {
                    if let Some(other_pt) = edge_vertices[edge_idx]
                        .into_iter()
                        .filter_map(|lv| point_assignment.get(lv).copied())
                        .find(|&p| p != pt_idx)
                        .map(|p| ir.geometry.points[p].position().get())
                    {
                        let old_len = p_old.distance(other_pt);
                        let new_len = p_new.distance(other_pt);
                        if old_len > MIN_VERTEX_SNAP_MM
                            && (snap_dist >= 0.25 * old_len || new_len <= 0.5 * old_len)
                        {
                            ok = false;
                            break;
                        }
                    }
                    let support = &supports[edge_idx];
                    if let crate::families::standard::records::StandardCurveGeometry::Circle {
                        center,
                        radius,
                    } = support.geometry
                    {
                        let old_err = (p_old.distance(center.get()) - radius.get()).abs();
                        let new_err = (p_new.distance(center.get()) - radius.get()).abs();
                        if new_err > old_err + MAX_OTHER_DEGRADATION_MM {
                            ok = false;
                            break;
                        }
                    }
                    for face in support.faces {
                        if let Some(surface) = face_surface(ir, bindings, surface_indices, face) {
                            match &surface.geometry {
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(pl)) => {
                                    let plane_normal = *pl.frame().axis().as_raw();
                                    let plane_origin = pl.origin().get();
                                    let old_err =
                                        p_old.vector_from(plane_origin).dot(plane_normal).abs();
                                    let new_err =
                                        p_new.vector_from(plane_origin).dot(plane_normal).abs();
                                    if new_err > old_err + MAX_OTHER_DEGRADATION_MM {
                                        ok = false;
                                        break;
                                    }
                                }
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl))
                                    if snap_dist > MAX_F32_SNAP_MM =>
                                {
                                    let cyl_axis = *cyl.frame().axis().as_raw();
                                    let cyl_origin = cyl.origin().get();
                                    let cyl_radius = cyl.radius().get();
                                    let radial_err = |pt: Point3| {
                                        let offset = pt.vector_from(cyl_origin);
                                        let rad = offset - cyl_axis.scale(offset.dot(cyl_axis));
                                        (rad.norm() - cyl_radius).abs()
                                    };
                                    if radial_err(p_new)
                                        > radial_err(p_old) + MAX_OTHER_DEGRADATION_MM
                                    {
                                        ok = false;
                                        break;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if !ok {
                        break;
                    }
                }
                if ok {
                    if best_snap.is_none_or(|(best_res, _)| res_new < best_res) {
                        best_snap = Some((res_new, p_new));
                    }
                    if res_new <= EXACT_CIRCLE_INTERSECTION_MM {
                        break 'pair_loop;
                    }
                }
            }
        }

        if let Some((_, p_new)) = best_snap {
            if let Some(finite) = FinitePoint3::new(p_new) {
                let displacement = p_new.distance(p_old);
                let point_id = ir.geometry.points[pt_idx].id.clone();
                let source_object = ir.geometry.points[pt_idx].source_object.clone();
                ir.geometry.points[pt_idx] = Point::new(point_id.clone(), finite, source_object);
                annotations.derived(&point_id, "position")?;
                moved_count += 1;
                max_displacement_mm = max_displacement_mm.max(displacement);
            }
        }
    }
    if moved_count > 0 {
        refusal.push_planar_circle_vertex_refined(moved_count, max_displacement_mm);
    }
    Ok(())
}

fn emit_standard_topology(
    ctx: &DecodeContext<'_>,
    inputs: EmitStandardTopologyInputs<
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        '_,
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
) -> Result<(), cadmpeg_core::CodecError> {
    let EmitStandardTopologyInputs {
        ir,
        annotations,
        bindings,
        brep,
        face_bounds,
        surface_indices,
        supports,
        edge_vertices,
        point_assignment,
        topology,
        native_edge_supports,
        limit_curve_bindings,
        limit_curves,
        refusal,
        admission,
    } = inputs;
    if topology.vertex_points().len() != ir.geometry.points.len()
        || topology.edge_rows().len() != edge_vertices.len()
        || topology.logical_vertex_count() != point_assignment.len()
    {
        return Err(CodecError::malformed(
            "admitted topology does not match its emission tables",
        ));
    }

    refine_planar_circle_intersection_vertices(
        ir,
        annotations,
        bindings,
        surface_indices,
        supports,
        (edge_vertices, point_assignment),
        refusal,
    )?;

    let mut edge_reversed = Vec::new();
    let mut deferred_conics = Vec::<(usize, edge_geometry::DeferredConicFallback)>::new();

    for (edge_index, (support, logical_vertices)) in supports.iter().zip(edge_vertices).enumerate()
    {
        let start_point = point_assignment[logical_vertices[0]];
        let end_point = point_assignment[logical_vertices[1]];
        let native_support = match native_edge_supports
            .get(edge_index)
            .and_then(Option::as_ref)
        {
            Some(native)
                if standard_native_support_endpoint_pair(
                    ctx,
                    native,
                    &ir.geometry.points,
                    &[start_point, end_point],
                    Some([start_point, end_point]),
                )?
                .is_some() =>
            {
                Some(*native)
            }
            _ => None,
        };
        let mut deferred_slot = None;
        let (curve, param_range) = edge_geometry::build_standard_edge_curve_with_deferred(
            ctx,
            crate::families::standard::decode::edge_geometry::BuildStandardEdgeCurveInputs {
                ir,
                annotations,
                bindings,
                surface_indices,
                brep,
                face_bounds,
                support,
                points: [start_point, end_point],
                native_support,
                limit_curve: limit_curve_bindings[edge_index]
                    .map(|binding| (&limit_curves[binding.curve], binding.parameter_range)),
                refusal,
                admission,
            },
            Some(&mut deferred_slot),
        )?;
        if let Some(fallback) = deferred_slot {
            deferred_conics.push((edge_index, fallback));
        }
        let reversed = param_range.is_some_and(|range| range[0] > range[1]);
        edge_reversed.push(reversed);
        let param_range = param_range.map(ordered_range);
        let [start_point, end_point] = if reversed {
            [end_point, start_point]
        } else {
            [start_point, end_point]
        };
        let id = standard_id("edge", format_args!("{edge_index}"), EdgeId::mint)?;
        annotate(
            annotations,
            &id,
            "MainDataStream+SurfacicReps",
            u64_from_index(support.pos),
            "standard_spine_edge_row",
            Exactness::ByteExact,
        )?;
        if curve.is_some() {
            annotations.derived(&id, "carrier.curve")?;
        }
        annotations.derived(&id, "ends.start")?;
        annotations.derived(&id, "ends.end")?;
        if param_range.is_some() {
            annotations.derived(&id, "carrier.param_range")?;
        }
        admission.charge()?;
        ir.geometry.edges.push(Edge {
            id,
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(curve, param_range)
                .map_err(cadmpeg_core::CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                standard_id("v", format_args!("{start_point}"), VertexId::mint)?,
                standard_id("v", format_args!("{end_point}"), VertexId::mint)?,
            )),
            tolerance: None,
        });
    }

    let mut curve_indices = HashMap::new();
    for (index, curve) in ir.geometry.curves.iter().enumerate() {
        let id = curve.id.clone();
        curve_indices.insert(id, index);
    }
    let edge_endpoints = |row: usize| {
        edge_vertices[row].map(|vertex| {
            ir.geometry.points[point_assignment[vertex]]
                .position()
                .get()
        })
    };
    let vertex_position = |vertex: usize| {
        ir.geometry.points[point_assignment[vertex]]
            .position()
            .get()
    };
    let cylindrical_arc_ranges = edge_geometry::cylindrical_arcs::ranges(
        ctx,
        &edge_geometry::cylindrical_arcs::CylindricalArcInputs {
            ir,
            bindings,
            surface_indices,
            curve_indices: &curve_indices,
            supports,
            face_bounds,
            topology,
        },
        edge_endpoints,
        vertex_position,
    )?;
    for (&row, &arc) in &cylindrical_arc_ranges {
        let Some(arc) = arc else {
            continue;
        };
        let [start, end] = arc.range;
        if let Some(gap) = arc.bounds_excess {
            refusal.push_circle_branch_bounds_inferred(supports[row].pos, gap);
        }
        if arc.antipodal_inferred {
            refusal.push_antipodal_semicircle_inferred(supports[row].pos);
        }
        let edge = &mut ir.geometry.edges[row];
        let had_range = edge.param_range().is_some();
        edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(
            edge.curve().cloned(),
            Some(ordered_range([start, end])),
        )
        .map_err(CodecError::malformed)?;
        if !had_range {
            annotations.derived(&edge.id, "carrier.param_range")?;
        }
        let want_reversed = start > end;
        if want_reversed != edge_reversed[row] {
            if let Some(ends) = &mut edge.ends {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
            edge_reversed[row] = want_reversed;
        }
    }
    for (row, fallback) in deferred_conics {
        if ir.geometry.edges[row].param_range().is_some() {
            continue;
        }
        refusal.push_conic_branch_bounds_inferred(fallback.source_pos, fallback.gap);
        if let Some(&curve_idx) = curve_indices.get(&fallback.curve_id) {
            ir.geometry.curves[curve_idx].geometry =
                CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(fallback.ellipse));
        }
        let edge = &mut ir.geometry.edges[row];
        let [start, end] = fallback.range;
        edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(
            edge.curve().cloned(),
            Some(ordered_range([start, end])),
        )
        .map_err(CodecError::malformed)?;
        annotations.derived(&edge.id, "carrier.param_range")?;
        if start > end {
            if let Some(ends) = &mut edge.ends {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
            edge_reversed[row] = true;
        }
    }
    for surface_id in
        align_standard_sphere_polar_axes(ir, bindings, surface_indices, &curve_indices, topology)
    {
        annotations.derived(&surface_id, "geometry")?;
    }
    let mut edge_coedges = ctx.alloc_filled(
        ir.geometry.edges.len(),
        Vec::new(),
        "catia_standard_edge_coedge_rows",
    )?;
    for (face_index, face_topology) in topology.faces().iter().enumerate() {
        let face_loops = standard_face_loops(
            ir,
            bindings,
            surface_indices,
            topology,
            face_index,
            point_assignment,
            refusal,
        )?;
        for (loop_index, boundary) in face_topology.boundaries().iter().enumerate() {
            let loop_id = standard_id(
                "loop",
                format_args!("{face_index}:{loop_index}"),
                LoopId::mint,
            )?;
            let mut vertices = Vec::new();
            for edge_use in boundary.coedges() {
                let point = point_assignment[edge_use.end_vertex];
                let vertex = standard_id("v", format_args!("{point}"), VertexId::mint)?;
                vertices.push(vertex);
            }
            let vertices: cadmpeg_ir::members::NonEmptyMembers<VertexId> =
                vertices.try_into().map_err(CodecError::malformed)?;
            let mut coedges = Vec::new();
            let mut vertex_uses = Vec::new();
            for (ordinal, vertex) in vertices.into_iter().enumerate() {
                let coedge = standard_id(
                    "coedge",
                    format_args!("{face_index}:{loop_index}:{ordinal}"),
                    CoedgeId::mint,
                )?;
                let after = coedge.clone();
                vertex_uses.push(AnchoredVertexUse {
                    vertex,
                    after,
                    pcurves: Vec::new(),
                });
                coedges.push(coedge);
            }
            let ring = cadmpeg_ir::topology::LoopRing::new(coedges, vertex_uses)
                .map_err(CodecError::malformed)?;
            let coedge_ids = ring.coedges();
            for (coedge_index, edge_use) in boundary.coedges().iter().enumerate() {
                let support = &supports[edge_use.edge_row];
                let logical_vertices = edge_vertices[edge_use.edge_row];
                let start = ir.geometry.points[point_assignment[logical_vertices[0]]]
                    .position()
                    .get();
                let end = ir.geometry.points[point_assignment[logical_vertices[1]]]
                    .position()
                    .get();
                let edge_curve = ir.geometry.edges[edge_use.edge_row]
                    .curve()
                    .and_then(|id| curve_indices.get(id))
                    .map(|index| &ir.geometry.curves[*index].geometry);
                let bounds_witness = match (
                    edge_curve,
                    ir.geometry.edges[edge_use.edge_row].param_range(),
                ) {
                    (
                        Some(curve @ CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))),
                        Some(range),
                    ) if matches!(
                        support.geometry,
                        crate::families::standard::records::StandardCurveGeometry::Circle { .. }
                    ) && (matches!(
                        ir.geometry.surfaces[surface_indices[&bindings[face_index].0]].geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                    ) || cylindrical_arc_ranges
                        .get(&edge_use.edge_row)
                        .is_some_and(Option::is_some)
                        || edge_geometry::arc_bounds::bounded_circle_branch(
                            circle.center().get(),
                            circle.radius().get(),
                            *circle.frame().axis(),
                            [start, end],
                            &edge_geometry::arc_bounds::support_bounds(face_bounds, support),
                        )
                        .is_some_and(|(axis, _, bounded_range)| {
                            axis == *circle.frame().axis() && bounded_range == range.get()
                        })) =>
                    {
                        let [lower, upper] = range.get();
                        cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::decode::outer_refusal(
                                cadmpeg_ir::eval::decode::curve_point(
                                    ctx,
                                    curve,
                                    lower.midpoint(upper),
                                ),
                            )?,
                        )?
                    }
                    _ => None,
                };
                let pcurve_id = standard_pcurve_geometry(ctx,
&ir.geometry.surfaces[surface_indices[&bindings[face_index].0]].geometry,
support,
(start, end),
bounds_witness.or_else(|| crate::families::standard::records::standard_face_witness(
                        brep,
                        bindings[face_index].2,
                    )),
edge_curve,
refusal)?
                .map(|(geometry, range)| -> Result<_, cadmpeg_core::CodecError> {
                    let id = standard_id(
                        "pcurve",
                        format_args!("{face_index}:{loop_index}:{coedge_index}"),
                        PcurveId::mint,
                    )?;
                    annotate(
                        annotations,
                        &id,
                        "MainDataStream+SurfacicReps",
                        u64_from_index(support.pos),
                        "derived_surface_parameter_curve",
                        Exactness::Derived,
                    )?;
                    annotations.derived(&id, "geometry")?;
                    admission.charge()?;
                    ir.geometry.pcurves.push(Pcurve {
                        id: id.clone(),
                        geometry,
                        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                            None,
                            Some(
                                cadmpeg_ir::units::FiniteVector::new(range)
                                    .ok_or(cadmpeg_ir::geometry::pcurve::PcurveMetadata::NON_FINITE_PARAMETER_RANGE)
                                    .map_err(cadmpeg_core::CodecError::malformed)?,
                            ),
                            None,
                        ),
                    });
                    Ok((id, range))
                })
                .transpose()?;
                let arena_index = ir.geometry.coedges.len();
                edge_coedges[edge_use.edge_row].push(arena_index);
                let id = coedge_ids[coedge_index].clone();
                annotate(
                    annotations,
                    &id,
                    "MainDataStream+SurfacicReps",
                    None,
                    "trim_mesh_boundary_run",
                    Exactness::ByteExact,
                )?;
                for field in ["owner_loop", "edge", "radial_next", "sense"] {
                    annotations.derived(&id, field)?;
                }
                if pcurve_id.is_some() {
                    annotations.derived(&id, "pcurves")?;
                }
                let pcurve_use = pcurve_id
                    .map(|(pcurve, range)| {
                        edge_use
                            .reversed
                            .then_some([range[1], range[0]])
                            .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new)
                            .transpose()
                            .map(|parameter_range| cadmpeg_ir::topology::PcurveUse {
                                pcurve,
                                isoparametric: None,
                                parameter_range,
                            })
                    })
                    .transpose()
                    .map_err(cadmpeg_core::CodecError::malformed)?;
                let pcurves: Vec<_> = pcurve_use.into_iter().collect();
                admission.charge()?;
                ir.geometry.coedges.push(Coedge {
                    id,
                    owner_loop: loop_id.clone(),
                    edge: standard_id("edge", format_args!("{}", edge_use.edge_row), EdgeId::mint)?,
                    radial_next: coedge_ids[coedge_index].clone(),
                    sense: if edge_use.reversed ^ edge_reversed[edge_use.edge_row] {
                        Sense::Reversed
                    } else {
                        Sense::Forward
                    },
                    pcurves,
                    use_curve: None,
                });
            }
            annotate(
                annotations,
                &loop_id,
                "MainDataStream+SurfacicReps",
                None,
                "trim_mesh_boundary_cycle",
                Exactness::ByteExact,
            )?;
            annotations.derived(&loop_id, "face")?;
            annotations.derived(&loop_id, "boundary.coedges")?;
            if !ring.vertex_uses().is_empty() {
                annotations.derived(&loop_id, "boundary.vertex_uses")?;
            }
            if face_loops.role(&loop_id) != LoopBoundaryRole::Unspecified {
                annotations.derived(&ir.geometry.faces[face_index].id, "loops")?;
            }
            admission.charge()?;
            ir.geometry.loops.push(Loop {
                id: loop_id,
                face: standard_id("face", format_args!("{face_index}"), FaceId::mint)?,
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
            });
        }
        ir.geometry.faces[face_index].loops = face_loops;
    }
    for uses in edge_coedges {
        for (position, current) in uses.iter().enumerate() {
            let next = uses[(position + 1) % uses.len()];
            let next_id = ir.geometry.coedges[next].id.clone();
            ir.geometry.coedges[*current].radial_next = next_id;
        }
    }
    Ok(())
}

fn lifted_standard_support_parameters<const N: usize>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    parameters: [f64; N],
) -> Result<[Option<Point3>; N], cadmpeg_core::decode::ResourceLimit> {
    let mut points = [None; N];
    for (index, parameter) in parameters.into_iter().enumerate() {
        let Some(uv) = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            pcurve,
            parameter,
        ))?
        else {
            continue;
        };
        points[index] = match cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            surface,
            uv.u,
            uv.v,
        ) {
            Ok(point) => Some(point.get()),
            Err(failure) => failure.non_finite()?,
        };
    }
    Ok(points)
}

fn standard_native_support_endpoint_pair(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    support: &StandardEdgeSupport,
    points: &[Point],
    candidates: &[usize],
    required_pair: Option<[usize; 2]>,
) -> Result<Option<[usize; 2]>, cadmpeg_core::decode::ResourceLimit> {
    const VERTEX_MATCH_TOLERANCE: f64 = 2e-3;

    if points.is_empty() {
        return Ok(None);
    }

    let mut lifted = [[None; 2]; 2];
    for (index, (carrier, pcurve)) in support.carriers.iter().zip(&support.pcurves).enumerate() {
        let crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(surface) = carrier
        else {
            return Ok(None);
        };
        lifted[index] =
            lifted_standard_support_parameters(ctx, surface, pcurve, support.parameter_range)?;
    }
    let [[Some(first_start), Some(first_end)], [Some(second_start), Some(second_end)]] = lifted
    else {
        return Ok(None);
    };
    let first = [first_start, first_end];
    let second = [second_start, second_end];
    let direct = first
        .iter()
        .zip(&second)
        .map(|(left, right)| left.distance_squared(*right).sqrt())
        .fold(0.0, f64::max);
    let reversed = first
        .iter()
        .zip(second.iter().rev())
        .map(|(left, right)| left.distance_squared(*right).sqrt())
        .fold(0.0, f64::max);
    if direct.min(reversed) > SUPPORT_AGREEMENT_TOLERANCE {
        return Ok(None);
    }
    let point_for = |expected: Point3| -> Option<usize> {
        let mut selected = None;
        for &candidate in candidates {
            if points.get(candidate).is_some_and(|point| {
                point.position().get().distance_squared(expected).sqrt() <= VERTEX_MATCH_TOLERANCE
            }) {
                if selected.is_some() {
                    return None;
                }
                selected = Some(candidate);
            }
        }
        selected
    };
    let pair = [point_for(first[0]), point_for(first[1])];
    Ok(match pair {
        [Some(start), Some(end)] if start != end => {
            let pair = [start, end];
            required_pair
                .is_none_or(|required| missing_edge::same_unordered_pair(pair, required))
                .then_some(pair)
        }
        _ => None,
    })
}

/// Bounds the endpoint-pair relations one edge row enumerates.
// resource-cap: MAX_PAIR_RELATIONS_PER_EDGE = 4
const MAX_PAIR_RELATIONS_PER_EDGE: usize = 65_536;
/// Least number of unrefined endpoint-pair relations all edge rows of one
/// candidate may enumerate together.
// resource-cap: MAX_FALLBACK_PAIR_RELATIONS = 4
const MAX_FALLBACK_PAIR_RELATIONS: usize = 65_536;
/// Unrefined endpoint-pair relations allowed per candidate endpoint once that
/// exceeds [`MAX_FALLBACK_PAIR_RELATIONS`].
// resource-cap: MAX_FALLBACK_PAIR_RELATIONS_PER_POINT = 4
const MAX_FALLBACK_PAIR_RELATIONS_PER_POINT: usize = 64;

/// Unrefined endpoint-pair relations all edge rows of one candidate may
/// enumerate together.
fn fallback_pair_relation_allowance(candidates: &[Vec<usize>]) -> usize {
    let points = candidates.iter().map(Vec::len).sum::<usize>();
    points
        .checked_mul(MAX_FALLBACK_PAIR_RELATIONS_PER_POINT)
        .unwrap_or(points)
        .max(MAX_FALLBACK_PAIR_RELATIONS)
}

#[cfg(test)]
fn resolve_standard_endpoint_pairs(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    supports: &[crate::families::standard::records::StandardCurveSupport],
    candidates: &[Vec<usize>],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<Vec<Vec<[usize; 2]>>>, CodecError> {
    resolve_standard_endpoint_pairs_within_tolerance(
        ctx,
        ir,
        bindings,
        surface_indices,
        supports,
        (candidates, &[]),
        refusal,
    )
}

fn resolve_standard_endpoint_pairs_within_tolerance(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    supports: &[crate::families::standard::records::StandardCurveSupport],
    (candidates, relaxed_surface_edges): (&[Vec<usize>], &[bool]),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<Vec<Vec<[usize; 2]>>>, CodecError> {
    let mut resolved = Vec::new();

    for points in candidates {
        let row = if let Ok(pair) = <[usize; 2]>::try_from(points.as_slice()) {
            vec![pair]
        } else {
            Vec::new()
        };
        resolved.push(row);
    }
    for (edge, support) in supports.iter().enumerate() {
        let crate::families::standard::records::StandardCurveGeometry::Circle { center, radius } =
            support.geometry
        else {
            continue;
        };
        let center = center.get();
        let radius = radius.get();
        let count = candidates[edge].len();
        if count < 2 {
            continue;
        }
        let include_full_circle_seams = count == 2
            && if let [start, end] = candidates[edge].as_slice() {
                if let (Some(start), Some(end)) = (
                    ir.geometry
                        .points
                        .get(*start)
                        .map(|point| point.position().get()),
                    ir.geometry
                        .points
                        .get(*end)
                        .map(|point| point.position().get()),
                ) {
                    let midpoint = Point3::new(
                        start.x.midpoint(end.x),
                        start.y.midpoint(end.y),
                        start.z.midpoint(end.z),
                    );
                    midpoint.distance(center) <= EPS_ANTIPODAL_CIRCLE
                        && (start.distance(end) - 2.0 * radius).abs() <= EPS_ANTIPODAL_CIRCLE
                } else {
                    false
                }
            } else {
                false
            };
        let relation_count = count
            .checked_mul(count - 1)
            .and_then(|value| value.checked_div(2))
            .and_then(|value| value.checked_add(if include_full_circle_seams { count } else { 0 }));
        if relation_count.is_some_and(|relations| relations <= MAX_PAIR_RELATIONS_PER_EDGE) {
            let mut pairs = Vec::new();

            for (left, &start) in candidates[edge].iter().enumerate() {
                let first_end = left + usize::from(!include_full_circle_seams);
                for &end in &candidates[edge][first_end..] {
                    pairs.push([start, end]);
                }
            }
            resolved[edge] = pairs;
        }
    }
    let mut line_groups = HashMap::<[usize; 2], Vec<usize>>::new();
    for (edge, support) in supports.iter().enumerate() {
        if !resolved[edge].is_empty() {
            continue;
        }
        let mut faces = support.faces;
        faces.sort_unstable_by(Ord::cmp);
        let line_like = match support.geometry {
            crate::families::standard::records::StandardCurveGeometry::Line => true,
            crate::families::standard::records::StandardCurveGeometry::Bspline => {
                let surfaces = faces.map(|face| {
                    face_surface(ir, bindings, surface_indices, face)
                        .map(|surface| &surface.geometry)
                });
                matches!(surfaces, [Some(left), Some(right)] if intersection_line_direction(left, right).is_some())
            }
            crate::families::standard::records::StandardCurveGeometry::Circle { .. } => false,
        };
        if line_like {
            line_groups.entry(faces).or_default().push(edge);
        }
    }
    for (faces, edges) in line_groups {
        let Some(surface0) = face_surface(ir, bindings, surface_indices, faces[0]) else {
            return Ok(None);
        };
        let Some(surface1) = face_surface(ir, bindings, surface_indices, faces[1]) else {
            return Ok(None);
        };
        let direction = intersection_line_direction(&surface0.geometry, &surface1.geometry);
        let same_cone_surface = matches!(
            (&surface0.geometry, &surface1.geometry),
            (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
            )
        ) && surface0.geometry == surface1.geometry;
        let Some(points) = edges.first().and_then(|edge| candidates.get(*edge)) else {
            return Ok(None);
        };
        let relation_count = points
            .len()
            .checked_sub(1)
            .and_then(|other| points.len().checked_mul(other))
            .and_then(|value| value.checked_div(2));
        if relation_count.is_none_or(|count| count > MAX_PAIR_RELATIONS_PER_EDGE) {
            continue;
        }
        let midpoint_tolerance = if edges
            .iter()
            .any(|&edge| relaxed_surface_edges.get(edge).copied().unwrap_or(false))
        {
            RELAXED_STANDARD_SURFACE_POINT_TOLERANCE
        } else {
            edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE
        };
        let mut pairs = Vec::new();
        for (left, &start) in points.iter().enumerate() {
            for &end_index in &points[left + 1..] {
                let Some(start_point) = ir
                    .geometry
                    .points
                    .get(start)
                    .map(|point| point.position().get())
                else {
                    return Ok(None);
                };
                let Some(end_point) = ir
                    .geometry
                    .points
                    .get(end_index)
                    .map(|point| point.position().get())
                else {
                    return Ok(None);
                };
                let segment = Vector3::new(
                    end_point.x - start_point.x,
                    end_point.y - start_point.y,
                    end_point.z - start_point.z,
                );
                let segment_norm = segment.x.hypot(segment.y).hypot(segment.z);
                let midpoint = Point3::new(
                    start_point.x.midpoint(end_point.x),
                    start_point.y.midpoint(end_point.y),
                    start_point.z.midpoint(end_point.z),
                );
                let follows_direction = direction.is_none_or(|direction| {
                    let direction_norm = direction.x.hypot(direction.y).hypot(direction.z);
                    direction_norm != 0.0
                        && segment
                            .cross(direction)
                            .dot(segment.cross(direction))
                            .sqrt()
                            <= 1e-2 * segment_norm * direction_norm
                });
                let follows_same_cone_generator = !same_cone_surface
                    || same_cone_generator_pair(
                        &surface0.geometry,
                        &surface1.geometry,
                        start_point,
                        end_point,
                    );
                if segment_norm != 0.0
                    && follows_direction
                    && follows_same_cone_generator
                    && edge_geometry::point_on_surface_within_tolerance(
                        ctx,
                        midpoint,
                        &surface0.geometry,
                        midpoint_tolerance,
                    )?
                    .unwrap_or(false)
                    && edge_geometry::point_on_surface_within_tolerance(
                        ctx,
                        midpoint,
                        &surface1.geometry,
                        midpoint_tolerance,
                    )?
                    .unwrap_or(false)
                {
                    pairs.push([points[left], end_index]);
                }
            }
        }
        pairs.sort_unstable_by(Ord::cmp);
        pairs.dedup();
        if pairs.len() < edges.len() {
            continue;
        }
        // A multi-row relation is not ordered by the support-table ordinal.
        // Keep every valid pair on every physical row until the trim quotient
        // binds the row; lexicographic row assignment can break a serialized
        // boundary even when the resulting analytic edge set is equivalent.
        if pairs.len() == edges.len() && edges.len() == 1 {
            resolved[edges[0]] = vec![pairs[0]];
        } else {
            for edge in edges {
                resolved[edge].clone_from(&pairs);
            }
        }
    }
    let fallback_relation_allowance = fallback_pair_relation_allowance(candidates);
    let mut fallback_relation_budget = fallback_relation_allowance;
    let mut bounded_edges = Vec::new();
    for (edge, pairs) in resolved.iter_mut().enumerate() {
        let points = &candidates[edge];
        if !pairs.is_empty() || points.len() < 2 {
            continue;
        }
        let relation_count = points
            .len()
            .checked_sub(1)
            .and_then(|other| points.len().checked_mul(other))
            .and_then(|value| value.checked_div(2));
        let Some(relation_count) = relation_count.filter(|count| {
            *count <= MAX_PAIR_RELATIONS_PER_EDGE && *count <= fallback_relation_budget
        }) else {
            bounded_edges.push(edge);
            continue;
        };
        fallback_relation_budget -= relation_count;
        let mut fallback = Vec::new();

        for (left, &start) in points.iter().enumerate() {
            fallback.extend(points[left + 1..].iter().map(|&end| [start, end]));
        }
        *pairs = fallback;
    }
    if !bounded_edges.is_empty() {
        refusal.push_standard_search_bounded(format_args!(
            "The standard endpoint-pair enumeration reached its bound of \
             {MAX_PAIR_RELATIONS_PER_EDGE} relations per edge row or \
             {fallback_relation_allowance} unrefined relations in total; edge rows \
             {bounded_edges:?} keep no enumerated endpoint pair."
        ));
    }
    Ok(Some(resolved))
}

fn standard_curve_edge_classes(
    supports: &[crate::families::standard::records::StandardCurveSupport],
) -> Vec<usize> {
    let mut classes = Vec::new();

    for (edge, support) in supports.iter().enumerate() {
        let mut support_faces = support.faces;
        support_faces.sort_unstable_by(Ord::cmp);
        let mut found = None;
        for (index, candidate) in supports[..edge].iter().enumerate() {
            let mut candidate_faces = candidate.faces;
            candidate_faces.sort_unstable_by(Ord::cmp);
            if candidate_faces == support_faces
                && match (&candidate.geometry, &support.geometry) {
                    (
                        crate::families::standard::records::StandardCurveGeometry::Circle {
                            center: left_center,
                            radius: left_radius,
                        },
                        crate::families::standard::records::StandardCurveGeometry::Circle {
                            center: right_center,
                            radius: right_radius,
                        },
                    ) => {
                        left_center.x.to_bits() == right_center.x.to_bits()
                            && left_center.y.to_bits() == right_center.y.to_bits()
                            && left_center.z.to_bits() == right_center.z.to_bits()
                            && left_radius.get().to_bits() == right_radius.get().to_bits()
                    }
                    (
                        crate::families::standard::records::StandardCurveGeometry::Line,
                        crate::families::standard::records::StandardCurveGeometry::Line,
                    ) => true,
                    _ => false,
                }
            {
                found = Some(index);
                break;
            }
        }
        let class = found.map_or(edge, |candidate| classes[candidate]);
        classes.push(class);
    }
    classes
}

fn standard_curve_geometry_gauge_keys(
    supports: &[crate::families::standard::records::StandardCurveSupport],
) -> Vec<MeshEdgeGeometry> {
    let mut keys = Vec::new();

    keys.extend(supports.iter().map(|support| match &support.geometry {
        crate::families::standard::records::StandardCurveGeometry::Line => MeshEdgeGeometry::Line,
        crate::families::standard::records::StandardCurveGeometry::Circle { center, radius } => {
            MeshEdgeGeometry::Circle {
                center: [center.x.to_bits(), center.y.to_bits(), center.z.to_bits()],
                radius: radius.get().to_bits(),
            }
        }
        crate::families::standard::records::StandardCurveGeometry::Bspline => {
            MeshEdgeGeometry::Bspline
        }
    }));
    keys
}

#[cfg(test)]
fn standard_circle_endpoint_candidates(
    ctx: &DecodeContext<'_>,
    points: &[Point],
    center: Point3,
    radius: f64,
    faces: Option<
        [(
            &SurfaceGeometry,
            Option<crate::families::standard::records::StandardFaceBounds>,
        ); 2],
    >,
) -> Result<Vec<usize>, CodecError> {
    standard_circle_endpoint_candidates_within_tolerance(
        ctx,
        points,
        center,
        radius,
        faces,
        edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE,
    )
}

fn standard_circle_endpoint_candidates_within_tolerance(
    ctx: &DecodeContext<'_>,
    points: &[Point],
    center: Point3,
    radius: f64,
    faces: Option<
        [(
            &SurfaceGeometry,
            Option<crate::families::standard::records::StandardFaceBounds>,
        ); 2],
    >,
    tolerance: f64,
) -> Result<Vec<usize>, CodecError> {
    let mut candidates = Vec::new();
    for (index, point) in points.iter().enumerate() {
        let on_circle =
            (point.position().get().distance_squared(center).sqrt() - radius).abs() <= tolerance;
        let mut incident = true;
        if let Some(faces) = faces {
            for (surface, bounds) in faces {
                if !point_on_standard_face_within_tolerance(
                    ctx,
                    point.position().get(),
                    surface,
                    bounds,
                    tolerance,
                )? {
                    incident = false;
                    break;
                }
            }
        }
        if on_circle && incident {
            candidates.push(index);
        }
    }
    Ok(candidates)
}

/// Resolve standard-row endpoints from equal standard and native edge identities.
fn standard_native_graph_endpoint_pairs(
    graph: Option<&crate::families::b5::graph::B5Graph>,
    supports: &[crate::families::standard::records::StandardCurveSupport],
    native_edges: &BTreeMap<u32, [u32; 2]>,
    points: &[Point],
) -> Option<Vec<Option<[usize; 2]>>> {
    let graph = graph?;
    let identity_points = unique_native_identity_points(
        graph.vertices.logical_vertices(),
        graph.vertices.raw_points().len(),
        &graph.vertex_residuals,
        points,
    );
    let mut pairs = Vec::new();

    pairs.extend(supports.iter().map(|support| {
        let [start_identity, end_identity] = native_edges.get(&support.tag)?;
        Some([
            *identity_points.get(start_identity)?,
            *identity_points.get(end_identity)?,
        ])
    }));
    Some(pairs)
}

/// Bind standard rows to ordered coordinate rows through the file-global
/// object journal: `0x60.tag` selects the `b5 03 5e` object id, whose ordered
/// vertex identities select positions in the standard vertex roster.
fn standard_serialized_endpoint_pairs(
    supports: &[crate::families::standard::records::StandardCurveSupport],
    native_edges: &BTreeMap<u32, [u32; 2]>,
    vertex_roster: &[u32],
) -> Option<Vec<Option<[usize; 2]>>> {
    let mut point_by_identity = HashMap::new();
    for (point, identity) in vertex_roster.iter().copied().enumerate() {
        if point_by_identity.insert(identity, point).is_some() {
            return None;
        }
    }
    let mut pairs = Vec::new();

    pairs.extend(supports.iter().map(|support| {
        let [start, end] = native_edges.get(&support.tag)?;
        Some([*point_by_identity.get(start)?, *point_by_identity.get(end)?])
    }));
    Some(pairs)
}

fn merge_standard_edge_vertex_references(
    target: &mut BTreeMap<u32, [u32; 2]>,
    source: impl IntoIterator<Item = (u32, [u32; 2])>,
) -> bool {
    for (edge, vertices) in source {
        match target.entry(edge) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(vertices);
            }
            std::collections::btree_map::Entry::Occupied(entry) if *entry.get() == vertices => {}
            std::collections::btree_map::Entry::Occupied(_) => return false,
        }
    }
    true
}

/// Resolve native two-sided edge carriers by equal standard and native identities.
pub(super) fn standard_native_support_edge_ids(
    supports: &[crate::families::standard::records::StandardCurveSupport],
    native_support_ids: &HashSet<u32>,
) -> Vec<Option<u32>> {
    let mut exact_row_counts = HashMap::<u32, usize>::new();
    for support in supports {
        if native_support_ids.contains(&support.tag) {
            *exact_row_counts.entry(support.tag).or_default() += 1;
        }
    }

    let mut ids = Vec::new();

    ids.extend(supports.iter().map(|support| {
        (native_support_ids.contains(&support.tag)
            && exact_row_counts.get(&support.tag) == Some(&1))
        .then_some(support.tag)
    }));
    ids
}

/// Return whether a standard edge has an admitted identity binding.
///
/// Native port pairs remain useful for endpoint propagation and candidate
/// pruning, but an allocation-only port pair does not bind its row to decoded
/// coordinates and therefore must not freeze an evidence-preserving gauge.
fn standard_edge_identity_is_admitted(
    ordered_endpoint_pair: Option<[usize; 2]>,
    native_endpoint_pair: Option<[usize; 2]>,
    has_native_support: bool,
    has_limit_curve_binding: bool,
) -> bool {
    ordered_endpoint_pair.is_some()
        || native_endpoint_pair.is_some()
        || has_native_support
        || has_limit_curve_binding
}

fn include_native_endpoint_pairs(candidates: &mut [Vec<usize>], pairs: &[Option<[usize; 2]>]) {
    for (candidates, pair) in candidates.iter_mut().zip(pairs) {
        if let Some(pair) = pair {
            for point in pair {
                if !candidates.contains(point) {
                    candidates.push(*point);
                }
            }
        }
    }
}

fn combine_propagated_endpoint_pairs(
    raw: Option<Vec<Option<[usize; 2]>>>,
    mesh: Option<Vec<Option<[usize; 2]>>>,
) -> Option<Vec<Option<[usize; 2]>>> {
    let pairs = match (raw, mesh) {
        (Some(raw), Some(mesh)) if raw.len() != mesh.len() => return None,
        (_, Some(mesh)) if mesh.iter().all(Option::is_some) => mesh,
        (Some(raw), _) if raw.iter().all(Option::is_some) => raw,
        (Some(raw), Some(mesh)) => {
            let mut merged = Vec::new();

            merged.extend(
                raw.into_iter()
                    .zip(mesh)
                    .map(|(raw, mesh)| match (raw, mesh) {
                        (Some(raw), Some(mesh)) if raw == mesh || raw == [mesh[1], mesh[0]] => {
                            Some(raw)
                        }
                        (Some(_), Some(_)) => None,
                        (Some(pair), None) | (None, Some(pair)) => Some(pair),
                        (None, None) => None,
                    }),
            );
            merged
        }
        (Some(pairs), None) | (None, Some(pairs)) => pairs,
        (None, None) => return None,
    };
    (!pairs.is_empty()).then_some(pairs)
}

fn merge_native_endpoint_evidence(
    graph: Option<&[Option<[usize; 2]>]>,
    roster: Option<&[Option<[usize; 2]>]>,
) -> NativeEndpointEvidenceOutput {
    match (graph, roster) {
        (Some(graph), Some(roster)) => {
            if graph.len() != roster.len() {
                return Err("native endpoint evidence length mismatch");
            }
            // The roster is the standard BREP's serialized identity-to-point
            // relation. Graph coordinates are reconstructed from independent
            // object records and only supply identities absent from the roster.
            if roster.iter().all(Option::is_some) {
                return Ok(Some(roster.to_vec()));
            }
            let mut merged = Vec::new();

            for (graph, roster) in graph.iter().zip(roster) {
                let pair = match (graph, roster) {
                    (Some(graph), Some(roster)) if graph != roster => {
                        return Err("conflicting native endpoint evidence");
                    }
                    (Some(pair), _) | (_, Some(pair)) => Some(*pair),
                    (None, None) => None,
                };
                merged.push(pair);
            }
            Ok(Some(merged))
        }
        (Some(pairs), None) | (None, Some(pairs)) => Ok(Some(pairs.to_vec())),
        (None, None) => Ok(None),
    }
}

fn merge_ordered_endpoint_pair(
    ordered_pairs: &mut [Option<[usize; 2]>],
    edge: usize,
    pair: [usize; 2],
) -> bool {
    let Some(slot) = ordered_pairs.get_mut(edge) else {
        return false;
    };
    match slot {
        Some(previous) => *previous == pair,
        None => {
            *slot = Some(pair);
            true
        }
    }
}

/// Merge endpoint coordinates derived from support geometry without replacing
/// the direction selected by a native identity source. Support pcurves
/// corroborate the endpoint identity, but their wrapper order is not a second
/// directed edge-identity source.
fn merge_derived_endpoint_pair(
    ordered_pairs: &mut [Option<[usize; 2]>],
    edge: usize,
    pair: [usize; 2],
) -> bool {
    let Some(slot) = ordered_pairs.get_mut(edge) else {
        return false;
    };
    match slot {
        Some(previous) => missing_edge::same_unordered_pair(*previous, pair),
        None => {
            *slot = Some(pair);
            true
        }
    }
}

/// Return checked successor identities as endpoint-domain corroboration.
///
/// The creation-order pattern is not a row identity. It may narrow an
/// existing geometric domain independently for either successor identity, but
/// it never supplies native endpoint evidence by itself.
fn standard_successor_endpoint_points(
    supports: &[crate::families::standard::records::StandardCurveSupport],
    vertex_roster: &[u32],
) -> Vec<[Option<usize>; 2]> {
    let mut point_by_identity = HashMap::new();
    for (point, identity) in vertex_roster.iter().copied().enumerate() {
        point_by_identity.insert(identity, point);
    }
    let mut successors = Vec::new();

    successors.extend(supports.iter().map(|support| {
        [
            support
                .tag
                .checked_add(1)
                .and_then(|identity| point_by_identity.get(&identity).copied()),
            support
                .tag
                .checked_add(2)
                .and_then(|identity| point_by_identity.get(&identity).copied()),
        ]
    }));
    successors
}

fn corroborate_successor_endpoint_points(
    options: &mut [Vec<[usize; 2]>],
    points: &[[Option<usize>; 2]],
) {
    for (options, points) in options.iter_mut().zip(points) {
        for point in points.iter().flatten() {
            if options.iter().any(|pair| pair.contains(point)) {
                options.retain(|pair| pair.contains(point));
            }
        }
    }
}

fn unique_native_identity_points(
    vertices: &[crate::families::b5::graph::B5LogicalVertex],
    raw_point_count: usize,
    tolerances: &BTreeMap<usize, cadmpeg_ir::scalar::PositiveReal>,
    points: &[Point],
) -> HashMap<u32, usize> {
    const MATCH_TOLERANCE: f64 = 2e-3;

    let mut matches = HashMap::new();
    for (rank, vertex) in vertices.iter().enumerate() {
        let row = raw_point_count + rank;
        let tolerance = tolerances
            .get(&row)
            .map_or(MATCH_TOLERANCE, |tolerance| tolerance.get())
            .max(MATCH_TOLERANCE);
        let mut matched = None;
        let mut ambiguous = false;
        for (index, point) in points.iter().enumerate() {
            if point
                .position()
                .get()
                .distance_squared(vertex.point.get())
                .sqrt()
                <= tolerance
            {
                if matched.is_some() {
                    ambiguous = true;
                    break;
                }
                matched = Some(index);
            }
        }
        if !ambiguous {
            if let Some(point) = matched {
                matches.insert(vertex.object_id, point);
            }
        }
    }
    matches
}

fn intersection_line_direction(left: &SurfaceGeometry, right: &SurfaceGeometry) -> Option<Vector3> {
    const ANGULAR_TOLERANCE: f64 = EPS_STANDARD_DECODE_GEOMETRY;

    match (left, right) {
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
        ) => {
            let left = plane_surface.frame().axis().as_raw();
            let right = plane_surface_2.frame().axis().as_raw();
            let direction = (*left).cross(*right);
            let norm = direction.x.hypot(direction.y).hypot(direction.z);
            (norm.is_finite() && norm != 0.0).then_some(direction)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
        ) => {
            let normal = plane_surface.frame().axis().as_raw();
            let axis = cylinder_surface.frame().axis().as_raw();
            ((*normal).dot(*axis).abs() <= ANGULAR_TOLERANCE).then_some(*axis)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface_2)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface_2)),
        ) => {
            let axis = cylinder_surface_2.frame().axis().as_raw();
            let normal = plane_surface_2.frame().axis().as_raw();
            ((*normal).dot(*axis).abs() <= ANGULAR_TOLERANCE).then_some(*axis)
        }
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface_2)),
        ) => {
            let left_axis = cylinder_surface.frame().axis().as_raw();
            let right_axis = cylinder_surface_2.frame().axis().as_raw();
            ((*left_axis).cross(*right_axis).norm() <= ANGULAR_TOLERANCE).then_some(*left_axis)
        }
        _ => None,
    }
}

/// A line on one right circular or elliptical cone is a generator through its
/// apex. Same-carrier line rows have no surface-intersection direction, so
/// their endpoint relation needs this independent straight-branch predicate.
fn same_cone_generator_pair(
    left: &SurfaceGeometry,
    right: &SurfaceGeometry,
    start: Point3,
    end: Point3,
) -> bool {
    if left != right {
        return false;
    }
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) = left else {
        return false;
    };
    let origin = cone_surface.origin().get();
    let axis = cone_surface.frame().axis().as_raw();
    let radius = cone_surface.radius().get();
    let half_angle = cone_surface.half_angle().get();
    let tangent = half_angle.tan();
    if !tangent.is_finite() || tangent == 0.0 {
        return false;
    }
    let apex_offset = -radius / tangent;
    if !apex_offset.is_finite() {
        return false;
    }
    let apex = Point3::new(
        origin.x + apex_offset * axis.x,
        origin.y + apex_offset * axis.y,
        origin.z + apex_offset * axis.z,
    );
    if !apex.is_finite() {
        return false;
    }
    let segment = end.vector_from(start);
    let segment_length = segment.norm();
    if !segment_length.is_finite() || segment_length == 0.0 {
        return false;
    }
    if start.distance(apex) <= EPS_SAME_CONE_GENERATOR
        || end.distance(apex) <= EPS_SAME_CONE_GENERATOR
    {
        return true;
    }
    let line_distance = start.vector_from(apex).cross(segment).norm() / segment_length;
    line_distance.is_finite() && line_distance <= EPS_SAME_CONE_GENERATOR
}

/// Collect plane normals only from trim-packet frame vectors, which carry the
/// stored normal's signed sense. A target with conflicting frame vectors stays
/// unresolved.
fn standard_plane_normals_from_face_frames(
    records: &[StandardSurfaceRecord],
    face_frame_vectors: &[Option<FiniteVector<3>>],
) -> HashMap<u32, FiniteVector<3>> {
    let mut candidates = HashMap::<u32, Option<FiniteVector<3>>>::new();
    for (face, record) in records.iter().enumerate() {
        let StandardSurfaceRecord::Analytic(prefix) = record else {
            continue;
        };
        if prefix.kind != AnalyticSurfaceKind::Plane {
            continue;
        }
        let Some(normal) = face_frame_vectors.get(face).copied().flatten() else {
            continue;
        };
        if let Some(stored) = candidates.get_mut(&prefix.target) {
            if stored.is_some_and(|stored| stored != normal) {
                *stored = None;
            }
        } else {
            candidates.insert(prefix.target, Some(normal));
        }
    }
    let mut normals = HashMap::new();
    for (target, normal) in candidates {
        if let Some(normal) = normal {
            normals.insert(target, normal);
        }
    }
    normals
}

fn face_surface<'a>(
    ir: &'a CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    face: usize,
) -> Option<&'a Surface> {
    let id = &bindings.get(face)?.0;
    ir.geometry.surfaces.get(*surface_indices.get(id)?)
}

/// Cache the exact face-membership predicate used by endpoint search: the
/// faces that hold each point, in ascending face order.
///
/// Face geometry and standard face bounds are immutable while a topology
/// candidate is searched. The cache changes only lookup cost.
#[cfg(test)]
fn standard_face_point_membership(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    face_bounds: Option<&[Option<crate::families::standard::records::StandardFaceBounds>]>,
) -> Result<Vec<Vec<usize>>, cadmpeg_core::CodecError> {
    standard_face_point_membership_within_tolerance(
        ctx,
        ir,
        bindings,
        surface_indices,
        face_bounds,
        edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE,
    )
}

fn standard_face_point_membership_within_tolerance(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    face_bounds: Option<&[Option<crate::families::standard::records::StandardFaceBounds>]>,
    surface_tolerance: f64,
) -> Result<Vec<Vec<usize>>, cadmpeg_core::CodecError> {
    let mut point_faces = ctx.alloc_filled(
        ir.geometry.points.len(),
        Vec::new(),
        "catia_point_face_membership",
    )?;
    for face in 0..bindings.len() {
        let Some(surface) = face_surface(ir, bindings, surface_indices, face) else {
            continue;
        };
        let bounds = face_bounds
            .and_then(|bounds| bounds.get(face).copied())
            .flatten();
        for (faces, candidate) in point_faces.iter_mut().zip(&ir.geometry.points) {
            if point_on_standard_face_within_tolerance(
                ctx,
                candidate.position().get(),
                &surface.geometry,
                bounds,
                surface_tolerance,
            )? {
                faces.push(face);
            }
        }
    }
    Ok(point_faces)
}

fn point_on_standard_face(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    point: Point3,
    surface: &SurfaceGeometry,
    bounds: Option<crate::families::standard::records::StandardFaceBounds>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    point_on_standard_face_within_tolerance(
        ctx,
        point,
        surface,
        bounds,
        edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE,
    )
}

fn point_on_standard_face_within_tolerance(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    point: Point3,
    surface: &SurfaceGeometry,
    bounds: Option<crate::families::standard::records::StandardFaceBounds>,
    tolerance: f64,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if bounds.is_some_and(|bounds| !point_inside_standard_face_bounds(point, bounds)) {
        return Ok(false);
    }
    if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) = surface {
        return Ok(!point_outside_nurbs_control_bounds(point, nurbs));
    }
    Ok(
        edge_geometry::point_on_surface_within_tolerance(ctx, point, surface, tolerance)?
            != Some(false),
    )
}

fn point_inside_standard_face_bounds(
    point: Point3,
    bounds: crate::families::standard::records::StandardFaceBounds,
) -> bool {
    let coordinates = [point.x, point.y, point.z];
    let inside_aabb = coordinates.iter().enumerate().all(|(axis, coordinate)| {
        (*coordinate - bounds.aabb_center[axis].get()).abs()
            <= bounds.aabb_half_extents[axis].get() + STANDARD_FACE_BOUNDS_TOLERANCE
    });
    let distance_squared = coordinates
        .iter()
        .enumerate()
        .map(|(axis, coordinate)| (*coordinate - bounds.sphere_center[axis].get()).powi(2))
        .sum::<f64>();
    inside_aabb
        && distance_squared.sqrt() <= bounds.sphere_radius.get() + STANDARD_FACE_BOUNDS_TOLERANCE
}

/// Narrow a repeated-face domain only when one alternate has a strictly larger
/// circular-carrier or positive-dimensional AABB relation with the serialized
/// face.
///
/// A real shared surface boundary must have a positive overlap along at least
/// one world axis. The overlap dimension is deliberately used as a partial
/// order after the distinct-carrier rank for circular supports: ties remain
/// domains, so this helper cannot choose between symmetric or insufficiently
/// bounded incidences.
fn refine_repeated_face_domains_by_geometry_and_bounds(
    edge_faces: &[[usize; 2]],
    allowed_faces: &mut [Vec<usize>],
    face_bounds: Option<&[Option<crate::families::standard::records::StandardFaceBounds>]>,
    face_geometries: Option<&[&SurfaceGeometry]>,
    edge_geometries: &[&crate::families::standard::records::StandardCurveGeometry],
) {
    let Some(face_bounds) = face_bounds else {
        return;
    };
    for (edge, alternatives) in allowed_faces.iter_mut().enumerate() {
        if alternatives.is_empty() {
            continue;
        }
        let Some([serialized_face, repeated_face]) = edge_faces.get(edge).copied() else {
            continue;
        };
        if serialized_face != repeated_face {
            continue;
        }
        let Some(serialized_bounds) = face_bounds.get(serialized_face).copied().flatten() else {
            continue;
        };
        if alternatives
            .iter()
            .any(|face| face_bounds.get(*face).copied().flatten().is_none())
        {
            continue;
        }
        let circular_support = matches!(
            edge_geometries.get(edge),
            Some(crate::families::standard::records::StandardCurveGeometry::Circle { .. })
        );
        if circular_support
            && face_geometries.is_none_or(|geometries| {
                std::iter::once(serialized_face)
                    .chain(alternatives.iter().copied())
                    .any(|face| {
                        matches!(
                            geometries.get(face),
                            Some(SurfaceGeometry::Solved(
                                SolvedSurfaceGeometry::Unknown { .. }
                            ))
                        )
                    })
            })
        {
            continue;
        }
        let score = |face: usize| {
            let distinct_circle_carrier = circular_support
                && face_geometries.is_some_and(|geometries| {
                    geometries
                        .get(serialized_face)
                        .zip(geometries.get(face))
                        .is_some_and(|(left, right)| left != right)
                });
            let overlap_dimension =
                face_bounds
                    .get(face)
                    .copied()
                    .flatten()
                    .map_or(0, |candidate| {
                        (0..3)
                            .filter(|axis| {
                                let left = serialized_bounds.aabb_center[*axis].get()
                                    - serialized_bounds.aabb_half_extents[*axis].get();
                                let right = serialized_bounds.aabb_center[*axis].get()
                                    + serialized_bounds.aabb_half_extents[*axis].get();
                                let candidate_left = candidate.aabb_center[*axis].get()
                                    - candidate.aabb_half_extents[*axis].get();
                                let candidate_right = candidate.aabb_center[*axis].get()
                                    + candidate.aabb_half_extents[*axis].get();
                                right.min(candidate_right) - left.max(candidate_left)
                                    > STANDARD_FACE_BOUNDS_TOLERANCE
                            })
                            .count()
                    });
            (usize::from(distinct_circle_carrier), overlap_dimension)
        };
        let mut best = (0, 0);
        let mut best_count = 0usize;
        for face in alternatives.iter().copied() {
            let candidate = score(face);
            if candidate > best {
                best = candidate;
                best_count = 1;
            } else if candidate == best {
                best_count += 1;
            }
        }
        if best == (0, 0) || best_count != 1 {
            continue;
        }
        alternatives.retain(|face| score(*face) == best);
    }
}

fn standard_nurbs_line_pair_on_face(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    support: &crate::families::standard::records::StandardCurveSupport,
    pair: &[usize; 2],
    points: &[Point],
    bounds: Option<crate::families::standard::records::StandardFaceBounds>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if !matches!(
        surface,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ) || !matches!(
        support.geometry,
        crate::families::standard::records::StandardCurveGeometry::Line
    ) {
        return Ok(true);
    }
    let Some(start) = points.get(pair[0]).map(|point| point.position().get()) else {
        return Ok(false);
    };
    let Some(end) = points.get(pair[1]).map(|point| point.position().get()) else {
        return Ok(false);
    };
    for fraction in NURBS_LINE_FACE_SAMPLES {
        let point = Point3::new(
            start.x + fraction * (end.x - start.x),
            start.y + fraction * (end.y - start.y),
            start.z + fraction * (end.z - start.z),
        );
        if !point_on_standard_face(ctx, point, surface, bounds)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn nurbs_surface_control_bounds(surface: &NurbsSurface) -> Option<[[f64; 2]; 3]> {
    if let NurbsPoleGrid::Rational { rows } = surface.pole_grid() {
        for pole in rows.iter().flatten() {
            if pole.weight.get() <= 0.0 {
                return None;
            }
        }
    }
    let mut bounds = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for u in 0..surface.u_count() {
        for v in 0..surface.v_count() {
            let point = surface.pole(u, v)?;
            let point = point.get();
            for (axis, coordinate) in [point.x, point.y, point.z].into_iter().enumerate() {
                bounds[axis][0] = bounds[axis][0].min(coordinate);
                bounds[axis][1] = bounds[axis][1].max(coordinate);
            }
        }
    }
    Some(bounds)
}

fn nurbs_surface_parameter_domain(surface: &NurbsSurface) -> Option<[[f64; 2]; 2]> {
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    let u_count = surface.u_count();
    let v_count = surface.v_count();
    let domains = [
        [
            *surface.u_knots().get(u_degree)?,
            *surface.u_knots().get(u_count)?,
        ],
        [
            *surface.v_knots().get(v_degree)?,
            *surface.v_knots().get(v_count)?,
        ],
    ];
    domains
        .into_iter()
        .all(|[lower, upper]| lower < upper)
        .then_some(domains)
}

fn nurbs_shared_boundary_scalar_matches(left: f64, right: f64) -> bool {
    (left - right).abs() <= NURBS_SHARED_BOUNDARY_TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

fn nurbs_shared_boundary_curves_match(left: &NurbsCurve, right: &NurbsCurve) -> bool {
    let same_payload = |left: &NurbsCurve, right: &NurbsCurve| {
        left.degree() == right.degree()
            && left.periodic() == right.periodic()
            && left.knots().len() == right.knots().len()
            && left
                .knots()
                .iter()
                .zip(right.knots())
                .all(|(left, right)| nurbs_shared_boundary_scalar_matches(*left, *right))
            && left.pole_count() == right.pole_count()
            && (0..left.pole_count()).all(|index| {
                let Some((left_point, right_point)) = left
                    .pole_rows()
                    .point_at(index)
                    .zip(right.pole_rows().point_at(index))
                else {
                    return false;
                };
                let left_point = left_point.get();
                let right_point = right_point.get();
                [left_point.x, left_point.y, left_point.z]
                    .into_iter()
                    .zip([right_point.x, right_point.y, right_point.z])
                    .all(|(left, right)| nurbs_shared_boundary_scalar_matches(left, right))
                    && match (
                        left.pole_rows().weight_at(index),
                        right.pole_rows().weight_at(index),
                    ) {
                        (None, None) => true,
                        (Some(left), Some(right)) => {
                            nurbs_shared_boundary_scalar_matches(left, right)
                        }
                        _ => false,
                    }
            })
    };
    if same_payload(left, right) {
        return true;
    }
    let Some(range) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(right)
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        return false;
    };
    reverse_nurbs_curve(right, range)
        .ok()
        .is_some_and(|reversed| same_payload(left, &reversed))
}

fn nurbs_surface_boundary_curves(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
) -> Result<Option<[NurbsCurve; 4]>, cadmpeg_core::decode::ResourceLimit> {
    let Some([[u_lower, u_upper], [v_lower, v_upper]]) = nurbs_surface_parameter_domain(surface)
    else {
        return Ok(None);
    };
    let curve =
        |axis, parameter| cadmpeg_ir::eval::nurbs_surface_isocurve(ctx, surface, axis, parameter);
    let Some(u_lower) = curve(
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
        u_lower,
    )?
    else {
        return Ok(None);
    };
    let Some(u_upper) = curve(
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
        u_upper,
    )?
    else {
        return Ok(None);
    };
    let Some(v_lower) = curve(
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V,
        v_lower,
    )?
    else {
        return Ok(None);
    };
    let Some(v_upper) = curve(
        cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::V,
        v_upper,
    )?
    else {
        return Ok(None);
    };
    Ok(Some([u_lower, u_upper, v_lower, v_upper]))
}

fn nurbs_boundary_contains_point(
    ctx: &DecodeContext<'_>,
    curve: &NurbsCurve,
    point: Point3,
) -> Result<bool, cadmpeg_core::CodecError> {
    let Some([lower, upper]) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(curve)
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
    else {
        return Ok(false);
    };
    for seed in [lower, lower.midpoint(upper), upper] {
        if cadmpeg_ir::eval::nurbs_curve_parameter_near_point(
            ctx,
            curve,
            point,
            NURBS_SURFACE_MEMBERSHIP_TOLERANCE,
            seed,
        )?
        .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Return endpoint pairs that lie on an exact shared NURBS carrier boundary.
///
/// A shared boundary is a positive relation between two tensor-product
/// carriers. It is not inferred from carrier AABBs or from a sampled surface
/// intersection. `None` means that the relation is unavailable; `Some` may be
/// empty when the relation is present but no supplied pair lies on it.
fn standard_shared_nurbs_boundary_pair_options(
    ctx: &DecodeContext<'_>,
    left: &SurfaceGeometry,
    right: &SurfaceGeometry,
    points: &[Point3],
    options: &[[usize; 2]],
) -> Result<Option<Vec<[usize; 2]>>, CodecError> {
    let (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(left)),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(right)),
    ) = (left, right)
    else {
        return Ok(None);
    };
    let Some(left_boundaries) = nurbs_surface_boundary_curves(ctx, left)? else {
        return Ok(None);
    };
    let Some(right_boundaries) = nurbs_surface_boundary_curves(ctx, right)? else {
        return Ok(None);
    };
    let mut shared = [false; 4];
    for (index, left) in left_boundaries.iter().enumerate() {
        for right in &right_boundaries {
            if nurbs_shared_boundary_curves_match(left, right) {
                shared[index] = true;
                break;
            }
        }
    }
    if !shared.contains(&true) {
        return Ok(None);
    }
    let mut matched = Vec::new();
    for &pair in options {
        let mut pair_matches = false;
        for (boundary, is_shared) in left_boundaries.iter().zip(shared) {
            if !is_shared {
                continue;
            }
            let mut both = true;
            for point in pair {
                let Some(point) = points.get(point) else {
                    both = false;
                    break;
                };
                if !nurbs_boundary_contains_point(ctx, boundary, *point)? {
                    both = false;
                    break;
                }
            }
            if both {
                pair_matches = true;
                break;
            }
        }
        if pair_matches {
            matched.push(pair);
        }
    }
    Ok(Some(matched))
}

fn standard_shared_boundary_group_domains(
    supports: &[crate::families::standard::records::StandardCurveSupport],
    original: &[Vec<[usize; 2]>],
    filtered: &mut [Vec<[usize; 2]>],
    edge_identity_evidence: &[bool],
    boundary_witnesses: &[bool],
) {
    if supports.len() != original.len()
        || supports.len() != filtered.len()
        || supports.len() != edge_identity_evidence.len()
        || supports.len() != boundary_witnesses.len()
    {
        return;
    }
    // A shared carrier boundary is positive endpoint evidence, not a row
    // identity. Repeated rows can include trimmed boundaries in the carrier
    // interior. If any row lacks a non-empty witness relation, or if the
    // retained witness pairs cannot cover the complete repeated-row group,
    // preserve every original domain and defer the row assignment to the
    // admitted port and trim relations.
    let mut groups = HashMap::<[usize; 2], Vec<usize>>::new();
    for (edge, support) in supports.iter().enumerate() {
        if edge_identity_evidence[edge]
            || !matches!(
                support.geometry,
                crate::families::standard::records::StandardCurveGeometry::Bspline
            )
            || support.faces[0] == support.faces[1]
            || original[edge].is_empty()
        {
            continue;
        }
        let mut faces = support.faces;
        faces.sort_unstable_by(Ord::cmp);
        if let Some(edges) = groups.get_mut(&faces) {
            edges.push(edge);
        } else {
            let edges = vec![edge];
            groups.insert(faces, edges);
        }
    }
    for edges in groups.into_values() {
        if edges.len() < 2 {
            continue;
        }
        if edges.iter().any(|edge| !boundary_witnesses[*edge]) {
            for edge in edges {
                filtered[edge].clone_from(&original[edge]);
            }
            continue;
        }
        let mut filtered_pairs = HashSet::new();
        for mut pair in edges
            .iter()
            .flat_map(|edge| filtered[*edge].iter().copied())
        {
            pair.sort_unstable_by(Ord::cmp);
            filtered_pairs.insert(pair);
        }
        if filtered_pairs.len() >= edges.len() {
            continue;
        }
        for edge in edges {
            filtered[edge].clone_from(&original[edge]);
        }
    }
}

fn standard_endpoint_options_for_selected_faces(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bindings: &[(SurfaceId, bool, usize)],
    surface_indices: &HashMap<SurfaceId, usize>,
    supports: &[crate::families::standard::records::StandardCurveSupport],
    points: &[Point3],
    (options, edge_identity_evidence): (&[Vec<[usize; 2]>], &[bool]),
) -> Result<Vec<Vec<[usize; 2]>>, CodecError> {
    let mut filtered_options = Vec::new();
    let mut boundary_witnesses = Vec::new();
    for (edge, support) in supports.iter().enumerate() {
        let Some(pairs) = options.get(edge) else {
            filtered_options.push(Vec::new());
            boundary_witnesses.push(false);
            continue;
        };
        let (filtered, witnessed) = if edge_identity_evidence.get(edge).copied().unwrap_or(false)
            || !matches!(
                support.geometry,
                crate::families::standard::records::StandardCurveGeometry::Bspline
            )
            || support.faces[0] == support.faces[1]
        {
            (pairs.clone(), false)
        } else if let Some((left, right)) =
            face_surface(ir, bindings, surface_indices, support.faces[0]).zip(face_surface(
                ir,
                bindings,
                surface_indices,
                support.faces[1],
            ))
        {
            match standard_shared_nurbs_boundary_pair_options(
                ctx,
                &left.geometry,
                &right.geometry,
                points,
                pairs,
            )? {
                Some(filtered) if !filtered.is_empty() => (filtered, true),
                _ => (pairs.clone(), false),
            }
        } else {
            (pairs.clone(), false)
        };
        filtered_options.push(filtered);
        boundary_witnesses.push(witnessed);
    }
    standard_shared_boundary_group_domains(
        supports,
        options,
        &mut filtered_options,
        edge_identity_evidence,
        &boundary_witnesses,
    );
    Ok(filtered_options)
}

fn point_outside_nurbs_control_bounds(point: Point3, surface: &NurbsSurface) -> bool {
    nurbs_surface_control_bounds(surface).is_some_and(|bounds| {
        [point.x, point.y, point.z]
            .into_iter()
            .enumerate()
            .any(|(axis, coordinate)| {
                coordinate < bounds[axis][0] - NURBS_SURFACE_MEMBERSHIP_TOLERANCE
                    || coordinate > bounds[axis][1] + NURBS_SURFACE_MEMBERSHIP_TOLERANCE
            })
    })
}

fn point_on_nurbs_surface(
    ctx: &DecodeContext<'_>,
    point: Point3,
    surface: &NurbsSurface,
) -> Result<Option<bool>, cadmpeg_core::decode::ResourceLimit> {
    // Positive weights bound the surface by its control net. A failed witness
    // inside that bound is unknown, so conservative topology admission needs
    // only the negative bound test; strict membership still searches below.
    if point_outside_nurbs_control_bounds(point, surface) {
        return Ok(Some(false));
    }
    // A witness search confirms a miss only by exhausting every seed; a
    // subdivided control-net bound proves most misses directly.
    if surface_membership::nurbs_surface_excludes_point(surface, point) {
        return Ok(Some(false));
    }
    let Some(distance) = surface_membership::nurbs_surface_witness_distance(ctx, surface, point)?
    else {
        return Ok(None);
    };
    Ok((distance <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE).then_some(true))
}

fn invariant_face_carrier_bindings(
    ctx: &DecodeContext<'_>,
    face_edges: &[Vec<(usize, Vec<usize>)>],
    owner_count: usize,
    budget: Option<&WorkBudget>,
) -> Result<Option<Vec<Option<usize>>>, cadmpeg_core::CodecError> {
    let mut normalized = Vec::new();
    for edges in face_edges {
        let mut by_owner = BTreeMap::<usize, HashSet<usize>>::new();
        for (owner, carriers) in edges {
            if *owner >= owner_count || carriers.is_empty() {
                continue;
            }
            if !by_owner.contains_key(owner) {
                by_owner.insert(*owner, HashSet::new());
            }
            let Some(domain) = by_owner.get_mut(owner) else {
                continue;
            };
            for carrier in carriers.iter().copied() {
                domain.insert(carrier);
            }
        }
        normalized.push(by_owner);
    }
    let mut domains = Vec::new();
    for edges in &normalized {
        let domain = edges.keys().copied().collect::<Vec<_>>();
        domains.push(domain);
    }
    let matching = distinct_domain_matching_with_budget(
        ctx,
        domains.iter().map(Vec::as_slice),
        owner_count,
        budget,
        None,
    )?;
    let Some(matching) = matching else {
        return Ok(None);
    };
    let Some(_) =
        retain_distinct_matching_supports(ctx, &mut domains, owner_count, &matching, budget)?
    else {
        return Ok(None);
    };
    let mut bindings = Vec::new();
    for (owners, labels) in domains.iter().zip(&normalized) {
        let mut carriers = HashSet::new();
        for carrier in owners
            .iter()
            .filter_map(|owner| labels.get(owner))
            .flatten()
            .copied()
        {
            carriers.insert(carrier);
        }
        if carriers.len() == 1 {
            bindings.push(carriers.into_iter().next());
        } else {
            bindings.push(None);
        }
    }
    Ok(Some(bindings))
}

fn owner_matches_a5_carrier(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    tail: &crate::native::owner_numeric_tail::CatiaOwnerNumericTail,
    surface: &NurbsSurface,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(domain) = nurbs_surface_parameter_domain(surface) else {
        return Ok(false);
    };
    if (0..2).any(|axis| {
        tail.lower()[axis] < domain[axis][0] - NURBS_SURFACE_MEMBERSHIP_TOLERANCE
            || tail.upper()[axis] > domain[axis][1] + NURBS_SURFACE_MEMBERSHIP_TOLERANCE
    }) {
        return Ok(false);
    }
    for u in [tail.lower()[0], tail.upper()[0]] {
        for v in [tail.lower()[1], tail.upper()[1]] {
            let Some(point) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::nurbs_surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
                    surface,
                    u,
                    v,
                ),
            )?
            else {
                return Ok(false);
            };
            if ![point.x, point.y, point.z]
                .into_iter()
                .enumerate()
                .all(|(axis, value)| {
                    value >= f64::from(tail.bounds()[axis][0]) - NURBS_SURFACE_MEMBERSHIP_TOLERANCE
                        && value
                            <= f64::from(tail.bounds()[axis][1])
                                + NURBS_SURFACE_MEMBERSHIP_TOLERANCE
                })
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn owner_contains_face_bounds(
    reference_encoding: crate::families::b2::records::B2OwnerReferenceEncoding,
    tail: &crate::native::owner_numeric_tail::CatiaOwnerNumericTail,
    bounds: crate::families::standard::records::StandardFaceBounds,
) -> bool {
    if reference_encoding != crate::families::b2::records::B2OwnerReferenceEncoding::AllCompact {
        return false;
    }
    (0..3).all(|axis| {
        let lower = bounds.aabb_center[axis].get() - bounds.aabb_half_extents[axis].get();
        let upper = bounds.aabb_center[axis].get() + bounds.aabb_half_extents[axis].get();
        lower >= f64::from(tail.bounds()[axis][0]) - NURBS_SURFACE_MEMBERSHIP_TOLERANCE
            && upper <= f64::from(tail.bounds()[axis][1]) + NURBS_SURFACE_MEMBERSHIP_TOLERANCE
    })
}

fn standard_face_boundary_witnesses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Vec<Vec<Point3>>, CodecError> {
    let mut point_positions = HashMap::new();
    for point in &ir.geometry.points {
        point_positions.insert(point.id.as_str(), point.position().get());
    }
    let mut vertex_positions = HashMap::new();
    for vertex in &ir.geometry.vertices {
        if let Some(&position) = point_positions.get(vertex.point.as_str()) {
            vertex_positions.insert(vertex.id.as_str(), position);
        }
    }
    let mut edges = HashMap::new();
    for edge in &ir.geometry.edges {
        edges.insert(edge.id.as_str(), edge);
    }
    let mut coedges = HashMap::new();
    for coedge in &ir.geometry.coedges {
        coedges.insert(coedge.id.as_str(), coedge);
    }
    let mut loops = HashMap::new();
    for loop_ in &ir.geometry.loops {
        loops.insert(loop_.id.as_str(), loop_);
    }
    let mut curves = HashMap::new();
    for curve in &ir.geometry.curves {
        curves.insert(curve.id.as_str(), curve);
    }
    let mut face_witnesses = Vec::new();
    for face in &ir.geometry.faces {
        let mut witnesses = Vec::new();
        for edge in face
            .loops
            .stated()
            .filter_map(|id| loops.get(id.as_str()))
            .flat_map(|loop_| loop_.coedges())
            .filter_map(|id| coedges.get(id.as_str()))
            .filter_map(|coedge| edges.get(coedge.edge.as_str()))
        {
            for id in edge.vertices() {
                if let Some(&position) = vertex_positions.get(id.as_str()) {
                    witnesses.push(position);
                }
            }
            let Some((curve, [start, end])) = edge
                .curve()
                .and_then(|id| curves.get(id.as_str()))
                .zip(edge.param_range().map(cadmpeg_ir::units::FiniteVector::get))
            else {
                continue;
            };
            if let Some(point) = cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::curve_point(
                    ctx,
                    &curve.geometry,
                    start.midpoint(end),
                ))?,
            )? {
                witnesses.push(point.get());
            }
        }
        let mut distinct = Vec::new();
        for point in witnesses {
            if distinct
                .iter()
                .all(|stored: &Point3| stored.distance(point) > NURBS_SURFACE_MEMBERSHIP_TOLERANCE)
            {
                distinct.push(point);
            }
        }
        face_witnesses.push(distinct);
    }
    Ok(face_witnesses)
}

#[derive(Clone, Copy)]
struct StandardConsolidatedSource<'a> {
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
}

fn bind_standard_a5_owner_surfaces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    source: StandardConsolidatedSource<'_>,
    face_bounds: &[Option<crate::families::standard::records::StandardFaceBounds>],
    budget: &WorkBudget,
    carriers: &[crate::families::a5a8::records::FreeformSurface],
) -> Result<usize, cadmpeg_core::CodecError> {
    let StandardConsolidatedSource { data, records } = source;
    if carriers.is_empty() || ir.geometry.faces.is_empty() {
        return Ok(0);
    }
    let mut surface_indices = HashMap::new();
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        surface_indices.insert(surface.id.as_str(), index);
    }
    let unknown_faces = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .filter_map(|(face, value)| {
            let ordinal = value
                .id
                .as_str()
                .strip_prefix("catia:standard:face#")?
                .parse::<usize>()
                .ok()?;
            let surface = *surface_indices.get(value.surface.as_str())?;
            matches!(
                ir.geometry.surfaces[surface].geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
            .then_some((face, ordinal, surface))
        })
        .collect::<Vec<_>>();
    if unknown_faces.is_empty() {
        return Ok(0);
    }
    let owners = crate::families::b2::records::b2_owner_packets_from_records(data, records)
        .collect::<Vec<_>>();
    if owners.is_empty() {
        return Ok(0);
    }
    let mut owner_carriers = Vec::new();
    for owner in &owners {
        let mut matched = Vec::new();
        for (carrier, value) in carriers.iter().enumerate() {
            if owner_matches_a5_carrier(ctx, &owner.numeric_tail, &value.geometry)? {
                matched.push(carrier);
            }
        }
        owner_carriers.push(matched);
    }
    let witnesses = standard_face_boundary_witnesses(ctx, ir)?;
    let mut face_edges = Vec::new();

    for &(face, ordinal, _) in &unknown_faces {
        let Some(Some(bounds)) = face_bounds.get(ordinal) else {
            face_edges.push(Vec::new());
            continue;
        };
        let containing_owners = owners
            .iter()
            .enumerate()
            .filter_map(|(owner, value)| {
                (!owner_carriers[owner].is_empty()
                    && owner_contains_face_bounds(
                        value.reference_encoding,
                        &value.numeric_tail,
                        *bounds,
                    ))
                .then_some(owner)
            })
            .collect::<Vec<_>>();
        let mut possible_carriers = HashSet::new();
        for carrier in containing_owners
            .iter()
            .flat_map(|owner| owner_carriers[*owner].iter().copied())
        {
            possible_carriers.insert(carrier);
        }
        let mut face_carriers = HashSet::new();
        for carrier in possible_carriers {
            let surface = &carriers[carrier].geometry;
            let mut witnessed = false;
            if let Some(points) = witnesses.get(face) {
                if points.len() >= 3 {
                    witnessed = true;
                    for point in points {
                        if point_on_nurbs_surface(ctx, *point, surface)? != Some(true) {
                            witnessed = false;
                            break;
                        }
                    }
                }
            }
            if witnessed {
                face_carriers.insert(carrier);
            }
        }
        let mut edges = Vec::new();
        for owner in containing_owners {
            let labels = owner_carriers[owner]
                .iter()
                .filter(|carrier| face_carriers.contains(carrier))
                .copied()
                .collect::<Vec<_>>();
            if !labels.is_empty() {
                edges.push((owner, labels));
            }
        }
        face_edges.push(edges);
    }
    let Some(bindings) =
        invariant_face_carrier_bindings(ctx, &face_edges, owners.len(), Some(budget))?
    else {
        return Ok(0);
    };
    let mut bound = 0;
    for ((_, _, surface), carrier) in unknown_faces.into_iter().zip(bindings) {
        let Some(carrier) = carrier else {
            continue;
        };
        ir.geometry.surfaces[surface].geometry = SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Nurbs(carriers[carrier].geometry.clone()),
        );
        annotations.derived(&ir.geometry.surfaces[surface].id, "geometry")?;
        bound += 1;
    }
    Ok(bound)
}

/// Keep a topological endpoint pair when p-curve derivation cannot prove it.
///
/// The endpoint domain is an input to exact trim-cycle and port-identity
/// solving. P-curve construction is a later, optional emission step. A
/// spherical face can carry a non-isoparametric circular section; the generic
/// UV-midpoint p-curve test cannot derive that section from its endpoints, but
/// the serialized circle carrier and face membership still make the pair
/// admissible for topology solving.
#[cfg(test)]
fn standard_endpoint_pair_supports_topology(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    support: &crate::families::standard::records::StandardCurveSupport,
    start: Point3,
    end: Point3,
    witness: Option<FinitePoint3>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<bool, cadmpeg_core::CodecError> {
    standard_endpoint_pair_supports_topology_within_tolerance(
        ctx,
        surface,
        support,
        (start, end),
        witness,
        edge_geometry::STANDARD_SURFACE_POINT_TOLERANCE,
        refusal,
    )
}

fn standard_endpoint_pair_supports_topology_within_tolerance(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    support: &crate::families::standard::records::StandardCurveSupport,
    (start, end): (Point3, Point3),
    witness: Option<FinitePoint3>,
    surface_tolerance: f64,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<bool, cadmpeg_core::CodecError> {
    let endpoint_is_supported = |point| -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
        Ok(match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                !point_outside_nurbs_control_bounds(point, nurbs)
            }
            _ => edge_geometry::point_on_surface_within_tolerance(
                ctx,
                point,
                surface,
                surface_tolerance,
            )?
            .unwrap_or(false),
        })
    };
    if !endpoint_is_supported(start)? || !endpoint_is_supported(end)? {
        return Ok(false);
    }
    if standard_pcurve_geometry(ctx, surface, support, (start, end), witness, None, refusal)?
        .is_some()
    {
        return Ok(true);
    }
    if matches!(
        surface,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
    ) {
        // A bounded model-space NURBS search may remain unknown inside the
        // control-net bound.  Topology retains that pair; a UV p-curve is
        // optional and is derived only from an admitted parameterization.
        return Ok(true);
    }
    Ok(matches!((surface, &support.geometry), (
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)),
        crate::families::standard::records::StandardCurveGeometry::Circle { center, radius },
    ) if {
        (start.distance(center.get()) - radius.get()).abs() <= SPHERE_SECTION_ENDPOINT_TOLERANCE
            && (end.distance(center.get()) - radius.get()).abs() <= SPHERE_SECTION_ENDPOINT_TOLERANCE
    }))
}

type CircleFaceKey = (u64, u64, u64, u64, usize);

#[derive(Clone, Copy)]
struct CircleRangeChoices {
    ranges: [[f64; 2]; 2],
    len: usize,
}

impl AsRef<[[f64; 2]]> for CircleRangeChoices {
    fn as_ref(&self) -> &[[f64; 2]] {
        &self.ranges[..self.len]
    }
}

/// Record that a trim-mesh search rejected solutions whose circular-range
/// selection check reached its bound.
fn push_circular_selection_bounded(refusal: &mut crate::nurbs::LaneRefusals) {
    refusal.push_standard_search_bounded(format_args!(
        "The standard circular-range selection check reached its bound of {} states; the \
         trim-mesh solutions it could not check were rejected under the circular-arc preference.",
        edge_geometry::MAX_SELECTION_STATES
    ));
}

struct StandardCirclePairConstraint {
    ranges_by_face: RefCell<HashMap<CircleFaceKey, Vec<CircleRangeChoices>>>,
    /// Whether a solution was rejected because its selection check reached
    /// its bound rather than ruling the selection out.
    selection_bounded: Cell<bool>,
}

impl StandardCirclePairConstraint {
    fn new(
        supports: &[crate::families::standard::records::StandardCurveSupport],
        endpoint_options: &[Vec<[usize; 2]>],
    ) -> Self {
        let mut ranges_by_face = HashMap::<CircleFaceKey, Vec<CircleRangeChoices>>::new();
        for (support, options) in supports.iter().zip(endpoint_options) {
            if options.len() <= 1 {
                continue;
            }
            let crate::families::standard::records::StandardCurveGeometry::Circle {
                center,
                radius,
            } = &support.geometry
            else {
                continue;
            };
            let center = center.get();
            let radius = radius.get();
            for &face in &support.faces {
                let key = (
                    center.x.to_bits(),
                    center.y.to_bits(),
                    center.z.to_bits(),
                    radius.to_bits(),
                    face,
                );
                ranges_by_face.entry(key).or_default();
            }
        }
        Self {
            ranges_by_face: RefCell::new(ranges_by_face),
            selection_bounded: Cell::new(false),
        }
    }

    /// Whether any rejected solution only reached the selection bound.
    fn selection_bounded(&self) -> bool {
        self.selection_bounded.get()
    }

    fn solution_is_simple(
        &self,
        ir: &CadIr,
        bindings: &[(SurfaceId, bool, usize)],
        surface_indices: &HashMap<SurfaceId, usize>,
        supports: &[crate::families::standard::records::StandardCurveSupport],
        endpoint_options: &[Vec<[usize; 2]>],
        pairs: &[Option<[usize; 2]>],
    ) -> bool {
        let mut range_choices = self.ranges_by_face.borrow_mut();
        for choices in range_choices.values_mut() {
            choices.clear();
        }
        for ((support, options), pair) in supports.iter().zip(endpoint_options).zip(pairs) {
            let Some(pair) = pair else {
                continue;
            };
            if options.len() <= 1 {
                continue;
            }
            let crate::families::standard::records::StandardCurveGeometry::Circle {
                center,
                radius,
            } = &support.geometry
            else {
                continue;
            };
            let center = center.get();
            let radius = radius.get();
            let Some(start) = ir
                .geometry
                .points
                .get(pair[0])
                .map(|point| point.position().get())
            else {
                return false;
            };
            let Some(end) = ir
                .geometry
                .points
                .get(pair[1])
                .map(|point| point.position().get())
            else {
                return false;
            };
            let axes = support
                .faces
                .iter()
                .filter_map(|face| face_surface(ir, bindings, surface_indices, *face))
                .filter_map(|surface| {
                    standard_circle_axis_from_carrier(center, radius, &surface.geometry)
                });
            let mut axes = axes;
            let Some(axis) = axes
                .next()
                .and_then(|axis| canonical_unoriented_axis(*axis.as_raw()))
            else {
                continue;
            };
            if axes.any(|other| {
                canonical_unoriented_axis(*other.as_raw())
                    .is_none_or(|other| axis.as_raw().dot(*other.as_raw()).abs() < 0.9999)
            }) {
                return false;
            }
            let Some(choices) = circle_endpoint_range_choices(center, radius, axis, start, end)
            else {
                continue;
            };
            for &face in &support.faces {
                let key = (
                    center.x.to_bits(),
                    center.y.to_bits(),
                    center.z.to_bits(),
                    radius.to_bits(),
                    face,
                );
                let Some(ranges) = range_choices.get_mut(&key) else {
                    return false;
                };
                ranges.push(choices);
            }
        }
        for choices in range_choices.values() {
            match circular_range_choices_have_simple_selection(choices) {
                Ok(true) => {}
                Ok(false) => return false,
                Err(SearchBounded) => {
                    self.selection_bounded.set(true);
                    return false;
                }
            }
        }
        true
    }
}

/// Require line endpoint assignments to partition each shared straight
/// carrier into disjoint edge intervals. Exact coincident intervals remain
/// admissible because seam and duplicate-edge representations can share one
/// carrier; a partial collinear overlap is the non-simple alternative.
#[derive(Clone, Copy)]
struct StandardLineSegment {
    start: Point3,
    end: Point3,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgeLineRole {
    NotLine,
    Fixed,
    Flexible,
}

struct StandardLinePairConstraint {
    points: Vec<Point3>,
    edge_roles: Vec<EdgeLineRole>,
    edges_by_face: HashMap<usize, Vec<usize>>,
}

impl StandardLinePairConstraint {
    fn new(
        points: &[Point],
        supports: &[crate::families::standard::records::StandardCurveSupport],
        endpoint_options: &[Vec<[usize; 2]>],
    ) -> Self {
        let points = points
            .iter()
            .map(|point| point.position().get())
            .collect::<Vec<_>>();
        let edge_roles = supports
            .iter()
            .enumerate()
            .map(|(edge, support)| {
                if !matches!(
                    support.geometry,
                    crate::families::standard::records::StandardCurveGeometry::Line
                ) {
                    EdgeLineRole::NotLine
                } else if endpoint_options
                    .get(edge)
                    .is_some_and(|options| options.len() > 1)
                {
                    EdgeLineRole::Flexible
                } else {
                    EdgeLineRole::Fixed
                }
            })
            .collect::<Vec<_>>();
        let mut edges_by_face = HashMap::<usize, Vec<usize>>::new();

        for (edge, support) in supports.iter().enumerate() {
            if edge_roles[edge] != EdgeLineRole::Flexible {
                continue;
            }
            for &face in &support.faces {
                let edges = edges_by_face.entry(face).or_default();
                if !edges.contains(&edge) {
                    edges.push(edge);
                }
            }
        }

        Self {
            points,
            edge_roles,
            edges_by_face,
        }
    }

    fn flexible_edge_mask(&self) -> impl Iterator<Item = bool> + '_ {
        self.edge_roles
            .iter()
            .map(|role| *role == EdgeLineRole::Flexible)
    }

    fn edge_pairs<'a>(&self, pairs: &'a [Option<[usize; 2]>]) -> Option<StandardLineEdgePairs<'a>> {
        StandardLineEdgePairs::new(pairs, self.edge_roles.len())
    }

    fn is_valid(&self, pairs: &StandardLineEdgePairs<'_>) -> bool {
        self.edge_roles
            .iter()
            .zip(pairs.pairs())
            .all(|(role, pair)| {
                if *role == EdgeLineRole::NotLine {
                    return true;
                }
                let Some(pair) = pair else {
                    return true;
                };
                let Some(segment) = standard_line_segment(&self.points, *pair) else {
                    return false;
                };
                standard_line_segment_is_materializable(segment)
            })
    }

    fn is_simple(&self, pairs: &StandardLineEdgePairs<'_>) -> bool {
        if !self.is_valid(pairs) {
            return false;
        }
        for edges in self.edges_by_face.values() {
            for (left_position, &left_edge) in edges.iter().enumerate() {
                let Some(left_pair) = pairs.pairs()[left_edge] else {
                    continue;
                };
                let Some(left) = standard_line_segment(&self.points, left_pair) else {
                    continue;
                };
                for &right_edge in &edges[left_position + 1..] {
                    let Some(right_pair) = pairs.pairs()[right_edge] else {
                        continue;
                    };
                    let Some(right) = standard_line_segment(&self.points, right_pair) else {
                        continue;
                    };
                    if !standard_line_segments_are_simple(left, right) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Owns the length agreement between a candidate solution and the edge roles
/// it is validated against; the field is unreachable outside this module.
mod line_edge_pairs {
    /// Endpoint pairs whose length matches the constraint's edge roles.
    pub(super) struct StandardLineEdgePairs<'a> {
        pairs: &'a [Option<[usize; 2]>],
    }

    impl<'a> StandardLineEdgePairs<'a> {
        /// Admits a candidate solution that has one entry per edge role.
        pub(super) fn new(pairs: &'a [Option<[usize; 2]>], edge_count: usize) -> Option<Self> {
            (pairs.len() == edge_count).then_some(Self { pairs })
        }

        /// Returns the candidate entries, one per edge role.
        pub(super) fn pairs(&self) -> &'a [Option<[usize; 2]>] {
            self.pairs
        }
    }
}

use line_edge_pairs::StandardLineEdgePairs;

fn standard_line_segment(points: &[Point3], pair: [usize; 2]) -> Option<StandardLineSegment> {
    Some(StandardLineSegment {
        start: *points.get(pair[0])?,
        end: *points.get(pair[1])?,
    })
}

fn standard_line_segment_is_materializable(segment: StandardLineSegment) -> bool {
    let delta = segment.end.vector_from(segment.start);
    let length = delta.x.hypot(delta.y).hypot(delta.z);
    length.is_finite() && length != 0.0
}

fn standard_line_segments_are_simple(
    left: StandardLineSegment,
    right: StandardLineSegment,
) -> bool {
    let left_axis = left.end.vector_from(left.start);
    let left_length = left_axis.norm();
    let right_axis = right.end.vector_from(right.start);
    let right_length = right_axis.norm();
    if left_length <= LINE_SEGMENT_GEOMETRY_TOLERANCE
        || right_length <= LINE_SEGMENT_GEOMETRY_TOLERANCE
    {
        return true;
    }
    let left_unit = left_axis.scale(1.0 / left_length);
    let parallel_error = left_unit.cross(right_axis.scale(1.0 / right_length)).norm();
    let line_error = left_unit
        .cross(right.start.vector_from(left.start))
        .norm()
        .max(left_unit.cross(right.end.vector_from(left.start)).norm());
    if parallel_error > LINE_SEGMENT_GEOMETRY_TOLERANCE
        || line_error > LINE_SEGMENT_GEOMETRY_TOLERANCE
    {
        return true;
    }
    let left_interval = [0.0, left_length];
    let right_interval = [
        left_unit.dot(right.start.vector_from(left.start)),
        left_unit.dot(right.end.vector_from(left.start)),
    ];
    let right_interval = [
        right_interval[0].min(right_interval[1]),
        right_interval[0].max(right_interval[1]),
    ];
    let overlap = left_interval[1].min(right_interval[1]) - left_interval[0].max(right_interval[0]);
    if overlap <= LINE_SEGMENT_GEOMETRY_TOLERANCE {
        return true;
    }
    (left_interval[0] - right_interval[0]).abs() <= LINE_SEGMENT_GEOMETRY_TOLERANCE
        && (left_interval[1] - right_interval[1]).abs() <= LINE_SEGMENT_GEOMETRY_TOLERANCE
}

#[cfg(test)]
fn standard_line_pair_solution_is_simple(
    points: &[Point],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    endpoint_options: &[Vec<[usize; 2]>],
    pairs: &[Option<[usize; 2]>],
) -> bool {
    let point_positions = points
        .iter()
        .map(|point| point.position().get())
        .collect::<Vec<_>>();
    let segments = supports
        .iter()
        .zip(endpoint_options)
        .zip(pairs)
        .filter_map(|((support, options), pair)| {
            if !matches!(
                support.geometry,
                crate::families::standard::records::StandardCurveGeometry::Line
            ) {
                return None;
            }
            if options.len() <= 1 {
                return None;
            }
            let pair = pair.as_ref()?;
            Some((
                support.faces,
                standard_line_segment(&point_positions, *pair)?,
            ))
        })
        .collect::<Vec<_>>();
    if supports.iter().zip(pairs).any(|(support, pair)| {
        matches!(
            support.geometry,
            crate::families::standard::records::StandardCurveGeometry::Line
        ) && pair.is_some_and(|pair| {
            standard_line_segment(&point_positions, pair)
                .is_none_or(|segment| !standard_line_segment_is_materializable(segment))
        })
    }) {
        return false;
    }
    if segments
        .iter()
        .any(|(_, segment)| !standard_line_segment_is_materializable(*segment))
    {
        return false;
    }
    let mut segments_by_face = HashMap::<usize, Vec<StandardLineSegment>>::new();
    for (faces, segment) in segments {
        for face in faces {
            segments_by_face.entry(face).or_default().push(segment);
        }
    }
    segments_by_face.into_values().all(|segments| {
        segments.iter().enumerate().all(|(left_index, left)| {
            segments[left_index + 1..]
                .iter()
                .all(|right| standard_line_segments_are_simple(*left, *right))
        })
    })
}

#[cfg(test)]
fn standard_line_pair_solution_is_simple_cached(
    points: &[Point],
    supports: &[crate::families::standard::records::StandardCurveSupport],
    endpoint_options: &[Vec<[usize; 2]>],
    pairs: &[Option<[usize; 2]>],
) -> bool {
    let constraint = StandardLinePairConstraint::new(points, supports, endpoint_options);
    constraint
        .edge_pairs(pairs)
        .is_some_and(|pairs| constraint.is_simple(&pairs))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod circle_axis_tests {
    use super::edge_geometry::{circle_axis_from_carrier, standard_circle_axis_from_carrier};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::UnitVector3;

    fn unit(value: Vector3) -> UnitVector3 {
        UnitVector3::new(value).expect("unit fixture")
    }

    fn x() -> Vector3 {
        Vector3::new(1.0, 0.0, 0.0)
    }

    fn y() -> Vector3 {
        Vector3::new(0.0, 1.0, 0.0)
    }

    fn z() -> Vector3 {
        Vector3::new(0.0, 0.0, 1.0)
    }

    fn origin() -> Point3 {
        Point3::new(0.0, 0.0, 0.0)
    }

    #[test]
    fn circle_axes_follow_exact_carrier_sections() {
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), z(), x())
                .expect("valid PlaneSurface fixture"),
        ));
        assert_eq!(
            circle_axis_from_carrier(origin(), 2.0, &plane),
            Some(unit(z()))
        );

        let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(origin(), z(), x(), 2.0)
                .expect("valid CylinderSurface fixture"),
        ));
        assert_eq!(
            circle_axis_from_carrier(origin(), 2.0, &cylinder),
            Some(unit(z()))
        );
        assert_eq!(circle_axis_from_carrier(origin(), 3.0, &cylinder), None);

        let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(origin(), z(), x(), 5.0)
                .expect("valid SphereSurface fixture"),
        ));
        assert_eq!(
            circle_axis_from_carrier(Point3::new(0.0, 0.0, 3.0), 4.0, &sphere),
            Some(unit(z()))
        );
        assert_eq!(circle_axis_from_carrier(origin(), 5.0, &sphere), None);

        let tiny = 1e-200;
        let unit_sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(origin(), z(), x(), 1.0)
                .expect("valid SphereSurface fixture"),
        ));
        assert_eq!(
            circle_axis_from_carrier(Point3::new(tiny, 0.0, 0.0), 1.0, &unit_sphere),
            Some(unit(x()))
        );

        let torus = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(origin(), z(), x(), 10.0, 2.0)
                .expect("valid TorusSurface fixture"),
        ));
        assert_eq!(
            circle_axis_from_carrier(Point3::new(10.0, 0.0, 0.0), 2.0, &torus),
            Some(unit(y()))
        );
        assert_eq!(
            circle_axis_from_carrier(Point3::new(0.0, 0.0, 2.0), 10.0, &torus),
            Some(unit(z()))
        );
    }

    #[test]
    fn centered_sphere_does_not_override_a_cylinder_axis() {
        let center = Point3::new(1e-10, 0.0, -1e-10);
        let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(origin(), z(), x(), 3.175)
                .expect("valid SphereSurface fixture"),
        ));
        let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(center.x, 0.0, center.z),
                y(),
                x(),
                3.175,
            )
            .expect("valid CylinderSurface fixture"),
        ));

        assert_eq!(
            standard_circle_axis_from_carrier(center, 3.175, &sphere),
            None
        );
        assert_eq!(
            standard_circle_axis_from_carrier(center, 3.175, &cylinder),
            Some(unit(y()))
        );
    }

    #[test]
    fn unoriented_circle_axes_use_one_parameter_frame() {
        const AXIS_COMPONENT_TOLERANCE: f64 = 1e-12;

        assert_eq!(super::canonical_unoriented_axis(z()), Some(unit(z())));
        assert_eq!(
            super::canonical_unoriented_axis(Vector3::new(0.0, 0.0, -1.0)),
            Some(unit(z()))
        );
        let axis =
            super::canonical_unoriented_axis(Vector3::new(-2.0, 1.0, 0.0)).expect("finite axis");
        let axis = axis.as_raw();
        let length = 5.0_f64.sqrt();
        assert!((axis.x - 2.0 / length).abs() < AXIS_COMPONENT_TOLERANCE);
        assert!((axis.y + 1.0 / length).abs() < AXIS_COMPONENT_TOLERANCE);
    }
    #[test]
    fn anisotropic_surface_chart_retains_its_point_witness() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        let u = NurbsSurfaceAxis::new(1, vec![0., 0., 1e-10, 1e-10], false);
        let v = NurbsSurfaceAxis::new(1, vec![0., 0., 1., 1.], false);
        let surface = NurbsSurface::from_lanes(
            u,
            v,
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0., 0., 0.), Point3::new(0., 1., 0.)],
                    vec![Point3::new(1., 0., 0.), Point3::new(1., 1., 0.)],
                ],
                None,
            ),
            false,
        )
        .expect("anisotropic nurbs surface");
        let residual = super::surface_membership::nurbs_surface_witness_distance(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &surface,
            Point3::new(0.3, 0.4, 0.),
        )
        .expect("witness evaluation accepts the fixture")
        .expect("witness distance for a point on the surface");
        assert!(residual <= super::NURBS_SURFACE_MEMBERSHIP_TOLERANCE);
    }

    #[test]
    fn relaxed_surface_point_tolerance_respects_serialized_face_bounds() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), z(), x())
                .expect("valid PlaneSurface fixture"),
        ));
        let bounds = crate::families::standard::records::StandardFaceBounds {
            aabb_center: [
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
            ],
            aabb_half_extents: [
                cadmpeg_ir::scalar::NonNegativeLength::new(10.0).expect("non-negative"),
                cadmpeg_ir::scalar::NonNegativeLength::new(10.0).expect("non-negative"),
                cadmpeg_ir::scalar::NonNegativeLength::new(1.0).expect("non-negative"),
            ],
            sphere_center: [
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
            ],
            sphere_radius: cadmpeg_ir::scalar::NonNegativeLength::new(15.0).expect("non-negative"),
        };
        let slightly_off_plane = Point3::new(2.0, 3.0, 0.009);
        assert!(
            !super::point_on_standard_face(&ctx, slightly_off_plane, &plane, Some(bounds))
                .expect("strict plane check")
        );
        assert!(super::point_on_standard_face_within_tolerance(
            &ctx,
            slightly_off_plane,
            &plane,
            Some(bounds),
            super::RELAXED_STANDARD_SURFACE_POINT_TOLERANCE,
        )
        .expect("relaxed plane check inside bounds"));
        let outside_bounds = Point3::new(25.0, 3.0, 0.009);
        assert!(!super::point_on_standard_face_within_tolerance(
            &ctx,
            outside_bounds,
            &plane,
            Some(bounds),
            super::RELAXED_STANDARD_SURFACE_POINT_TOLERANCE,
        )
        .expect("relaxed plane check rejects points outside bounds"));
    }

    #[test]
    fn population_scope_retains_and_rescopes_weighted_pcurve_ids() {
        assert!(super::is_standard_population_owned_id(
            "catia:standard:coedge#1:0:0"
        ));
        assert!(super::is_standard_population_owned_id(
            "catia:consolidated:weighted-pcurve#372"
        ));
        assert!(!super::is_standard_population_owned_id(
            "catia:payload:unknown#brep-stream"
        ));
        assert_eq!(
            super::rescope_standard_id("catia:standard:coedge#1:0:0", "population-1"),
            "catia:standard:population-1/coedge#1:0:0"
        );
        assert_eq!(
            super::rescope_standard_id("catia:consolidated:weighted-pcurve#372", "population-1"),
            "catia:consolidated:population-1/weighted-pcurve#372"
        );
    }

    #[test]
    fn select_journal_or_trim_plane_mirrors_opposing_parallel_and_skips_skew_alias() {
        let trim = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), z(), x())
                .expect("valid trim plane"),
        ));
        let opposing_jp = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            origin(),
            Vector3::new(0.0, 0.0, -1.0),
            x(),
        )
        .expect("valid opposing journal plane");
        let chosen = super::select_journal_or_trim_plane(Some(trim.clone()), Some(&opposing_jp));
        let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(chosen_plane))) = chosen
        else {
            panic!("expected plane");
        };
        assert_eq!(*chosen_plane.frame().axis().as_raw(), z());

        let skew_jp = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), x(), y())
            .expect("valid orthogonal journal plane");
        let kept = super::select_journal_or_trim_plane(Some(trim.clone()), Some(&skew_jp));
        assert_eq!(kept, Some(trim));

        let fallback = super::select_journal_or_trim_plane(None, Some(&opposing_jp));
        assert_eq!(
            fallback,
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                opposing_jp
            )))
        );
    }

    #[test]
    fn admit_relaxed_surface_edge_endpoints_charges_widened_tolerance_note() {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let p_xy = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), z(), x())
                .expect("xy plane"),
        ));
        let p_xz = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), y(), x())
                .expect("xz plane"),
        ));
        let bounds = crate::families::standard::records::StandardFaceBounds {
            aabb_center: [
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
            ],
            aabb_half_extents: [
                cadmpeg_ir::scalar::NonNegativeLength::new(10.0).expect("non-negative"),
                cadmpeg_ir::scalar::NonNegativeLength::new(10.0).expect("non-negative"),
                cadmpeg_ir::scalar::NonNegativeLength::new(10.0).expect("non-negative"),
            ],
            sphere_center: [
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
                cadmpeg_ir::scalar::FiniteReal::new(0.0).expect("finite"),
            ],
            sphere_radius: cadmpeg_ir::scalar::NonNegativeLength::new(20.0).expect("non-negative"),
        };
        let points = vec![
            super::Point::new(
                super::PointId::mint("catia:test:pt#0").expect("id"),
                super::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("p0"),
                None,
            ),
            super::Point::new(
                super::PointId::mint("catia:test:pt#1").expect("id"),
                super::FinitePoint3::new(Point3::new(5.0, 0.0, 0.009)).expect("p1"),
                None,
            ),
        ];
        let supports = vec![crate::families::standard::records::StandardCurveSupport {
            pos: 0,
            tag: 1,
            faces: [0, 1],
            geometry: crate::families::standard::records::StandardCurveGeometry::Line,
        }];
        let face_bounds = [Some(bounds), Some(bounds)];
        let surfaces = [&p_xy, &p_xz];
        let mut point_faces = vec![vec![0, 1], vec![1]];
        let mut endpoint_candidates = vec![vec![0]];
        let mut relaxed = vec![false];
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(super::admit_relaxed_surface_edge_endpoints(
            &ctx,
            &points,
            &supports,
            Some(&face_bounds),
            |face| surfaces.get(face).copied(),
            (&mut point_faces, &mut endpoint_candidates, &mut relaxed,),
            &mut refusal,
        )
        .is_ok());
        assert!(relaxed[0]);
        assert_eq!(endpoint_candidates[0], vec![0, 1]);
        let notes = refusal.take_notes();
        assert!(notes.iter().any(|n| n.code
            == crate::loss::CatiaLossCode::TopologySurfaceMembershipToleranceRelaxed
                .note("")
                .code
            && n.message.contains("0.015")
            && n.message.contains("1 standard edge")));
    }

    #[test]
    fn filter_options_on_incident_faces_restores_only_native_pair_with_loss() {
        let supports = vec![crate::families::standard::records::StandardCurveSupport {
            pos: 0,
            tag: 10,
            faces: [0, 1],
            geometry: crate::families::standard::records::StandardCurveGeometry::Line,
        }];
        let directed = super::HashSet::new();
        let native_evidence = vec![Some([3, 1])];
        let mut options = vec![vec![[0, 2], [1, 3]]];
        let mut endpoint_candidates = vec![Vec::new()];
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(super::filter_options_on_incident_faces_preserving_native(
            &mut options,
            &mut endpoint_candidates,
            &supports,
            &directed,
            Some(&native_evidence),
            |_edge, _pair| Ok::<bool, super::CodecError>(false),
            &mut refusal,
        )
        .is_ok());
        // Restores only the single native pair ([1, 3]), never the other unfiltered candidate [0, 2].
        assert_eq!(options[0], vec![[1, 3]]);
        assert!(refusal.take_notes().iter().any(|n| n.code
            == crate::loss::CatiaLossCode::TopologyNativeEndpointPairOnFaceUnverified
                .note("")
                .code));
    }

    #[test]
    fn refine_planar_circle_intersection_vertices_marks_derived_and_charges_loss() {
        use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey, FieldName};
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::Surface;
        use cadmpeg_ir::ids::SurfaceId;
        use cadmpeg_ir::Exactness;

        let mut ir = CadIr::empty();
        let plane_id = SurfaceId::mint("catia:test:plane#0").expect("sid");
        ir.geometry.surfaces.push(Surface {
            id: plane_id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin(), z(), x())
                    .expect("plane"),
            )),
            source_object: None,
        });
        let pt_shared = super::Point::new(
            super::PointId::mint("catia:test:pt#0").expect("p0"),
            super::FinitePoint3::new(Point3::new(9.999_99, 0.002, 0.0)).expect("fp0"),
            None,
        );
        let pt_end1 = super::Point::new(
            super::PointId::mint("catia:test:pt#1").expect("p1"),
            super::FinitePoint3::new(Point3::new(0.0, 10.0, 0.0)).expect("fp1"),
            None,
        );
        let pt_end2 = super::Point::new(
            super::PointId::mint("catia:test:pt#2").expect("p2"),
            super::FinitePoint3::new(Point3::new(19.999_98, 10.0, 0.0)).expect("fp2"),
            None,
        );
        let shared_id = pt_shared.id.clone();
        ir.geometry.points.extend([pt_shared, pt_end1, pt_end2]);

        let mut surface_indices = super::HashMap::new();
        surface_indices.insert(plane_id.clone(), 0usize);
        let bindings = vec![(plane_id, true, 0usize)];
        let supports = vec![
            crate::families::standard::records::StandardCurveSupport {
                pos: 0,
                tag: 1,
                faces: [0, 0],
                geometry: crate::families::standard::records::StandardCurveGeometry::Circle {
                    center: super::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("c1"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(10.0).expect("r1"),
                },
            },
            crate::families::standard::records::StandardCurveSupport {
                pos: 1,
                tag: 2,
                faces: [0, 0],
                geometry: crate::families::standard::records::StandardCurveGeometry::Circle {
                    center: super::FinitePoint3::new(Point3::new(19.999_98, 0.0, 0.0)).expect("c2"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(10.0).expect("r2"),
                },
            },
        ];
        let edge_vertices = [[0, 1], [0, 2]];
        let point_assignment = [0, 1, 2];
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        super::refine_planar_circle_intersection_vertices(
            &mut ir,
            &mut annotations,
            &bindings,
            &surface_indices,
            &supports,
            (&edge_vertices, &point_assignment),
            &mut refusal,
        )
        .expect("refinement succeeds");
        assert!(ir.geometry.points[0].position().get().y > 0.01);
        let key = AnnotationKey::from(&shared_id);
        assert_eq!(
            annotations
                .annotations()
                .exactness()
                .get(&key)
                .and_then(|note| note
                    .fields()
                    .get(&FieldName::from_static("position"))
                    .copied()),
            Some(Exactness::Derived)
        );
        let notes = refusal.take_notes();
        assert!(notes.iter().any(|n| n.code
            == crate::loss::CatiaLossCode::GeometryPlanarCircleVertexRefined
                .note("")
                .code
            && n.message.contains("1 planar circle-circle")));
    }

    #[test]
    fn population_scope_remaps_shifted_shared_surfaces_and_retains_unique_supports() {
        let mut merged_ann = cadmpeg_ir::AnnotationBuilder::new();
        let merged_shared = cadmpeg_ir::ids::SurfaceId::mint("catia:freeform:surf#10").expect("id");
        crate::assemble::annotate(
            &mut merged_ann,
            &merged_shared,
            "object_stream_a8_03_or_consolidated_a5_03",
            4096,
            "carrier",
            cadmpeg_ir::Exactness::ByteExact,
        )
        .expect("annotate merged");
        let mut shared_index = super::collect_shared_provenance_index(&merged_ann.build());

        let mut pop_ir = cadmpeg_ir::document::CadIr::empty();
        let shifted_shared =
            cadmpeg_ir::ids::SurfaceId::mint("catia:freeform:surf#32").expect("id");
        let unique_plane =
            cadmpeg_ir::ids::SurfaceId::mint("catia:consolidated:plane#140").expect("id");
        for id in [&shifted_shared, &unique_plane] {
            pop_ir
                .geometry
                .surfaces
                .push(cadmpeg_ir::geometry::Surface {
                    id: id.clone(),
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    }),
                    source_object: None,
                });
        }
        let mut pop_ann = cadmpeg_ir::AnnotationBuilder::new();
        crate::assemble::annotate(
            &mut pop_ann,
            &shifted_shared,
            "object_stream_a8_03_or_consolidated_a5_03",
            4096,
            "carrier",
            cadmpeg_ir::Exactness::ByteExact,
        )
        .expect("annotate shifted");
        crate::assemble::annotate(
            &mut pop_ann,
            &unique_plane,
            "consolidated_b2_03_27",
            8192,
            "plane",
            cadmpeg_ir::Exactness::ByteExact,
        )
        .expect("annotate unique");
        let pop_ann = pop_ann.build();

        let (remap, extra_retained) = super::prepare_population_shared_remap(
            &pop_ir,
            &pop_ann,
            "population-1",
            &mut shared_index,
        );
        assert_eq!(
            remap.get("catia:freeform:surf#32").map(String::as_str),
            Some("catia:freeform:surf#10")
        );
        assert_eq!(
            remap
                .get("catia:consolidated:plane#140")
                .map(String::as_str),
            Some("catia:consolidated:population-1/plane#140")
        );
        assert!(!extra_retained.contains("catia:freeform:surf#32"));
        assert!(extra_retained.contains("catia:consolidated:plane#140"));

        super::retain_standard_population_model(&mut pop_ir, &extra_retained);
        assert_eq!(pop_ir.geometry.surfaces.len(), 1);
        assert_eq!(
            pop_ir.geometry.surfaces[0].id.as_str(),
            "catia:consolidated:plane#140"
        );
    }
}

#[cfg(test)]
mod numerical_range_tests;

use cadmpeg_ir::schema::EntitySchema;
