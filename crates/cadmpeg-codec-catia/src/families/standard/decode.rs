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
mod counted_owner;
mod disjoint_splines;
mod edge_geometry;
mod object_streams;
mod point_table;
mod sphere_charts;
pub(crate) mod stored_boundaries;
mod stream_surfaces;
mod surface_membership;
use edge_geometry::{
    attach_standard_circles, attach_standard_lines, point_on_surface, standard_pcurve_geometry,
};
use object_streams::ObjectStreams;
use stored_boundaries::{BoundaryAssumptions, StoredBoundaries};

use crate::families::standard::fbb::EdgeTableForm;
use crate::families::standard::records::{AnalyticSurfaceKind, StandardSurfaceRecord};
use crate::families::standard::topology::StandardTopology;
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, EntityRewrite};
use cadmpeg_ir::eval::arc_chart::ArcChart;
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
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::assemble::cgm_source;
use crate::assemble::{
    annotate, build_geometry_report, circle_parameter_range_from_surface_branch,
    link_payload_carriers, neutral_model_is_admissible, ordered_range, preserve_raw_payload,
    rational_pcurve_arc, unwrap_angle, TypedCounts,
};
use crate::container::{self, ContainerScan};
use crate::coverage::{self};
use crate::face_family::FaceFamilies;
use crate::families::b5::transfer::{parameter_record_bounds, ResolvedOffsetSupport};
use crate::families::freeform::standard_carriers::FileCarrierTables;
use crate::families::freeform::weighted_edges::FileEdgeTables;
use crate::families::freeform::{
    append_consolidated_revolutions, append_freeform_surface_pools, ConsolidatedRevolutionBinding,
};
use crate::families::standard::fbb;
use crate::families::{FamilyEntityAdmission, FamilyOutput};
use crate::loss::CatiaLossCode;
use crate::math::unit_vector;
use crate::nurbs::nurbs_surface_parameter_domain;
use crate::solve::matching::{distinct_domain_matching, retain_distinct_matching_supports};
use crate::variant::Variant;
use crate::wire::records::ConsolidatedRecord;

/// Source tag of a standard carrier that takes a consolidated record's frame.
const CONSOLIDATED_ANALYTIC_SURFACE_TAG: &str = "consolidated_exact_analytic_surface";

const EPS_STANDARD_DECODE_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_STANDARD_DECODE_RELAXED_GEOMETRY: f64 = 1.0e-7;
const EPS_STANDARD_DECODE_GEOMETRY: f64 = 1.0e-9;

const EPS_PARAM_RESOLUTION_SPAN: f64 = EPS_STANDARD_DECODE_RELAXED_GEOMETRY;
const EPS_PARAM_TOLERANCE_SPAN: f64 = EPS_STANDARD_DECODE_GEOMETRY;

const SPHERE_SECTION_ENDPOINT_TOLERANCE: f64 = 2e-3;
const SPHERE_CENTER_COINCIDENCE_TOLERANCE: f64 = 2e-3;
const CYLINDER_PLANE_CONIC_TOLERANCE: f64 = 2e-3;
const CYLINDER_CYLINDER_CONIC_TOLERANCE: f64 = 2e-3;

const ANALYTIC_CURVE_ENDPOINT_TOLERANCE: f64 = 2e-3;
const SUPPORT_AGREEMENT_TOLERANCE: f64 = EPS_STANDARD_DECODE_COARSE_GEOMETRY;
const STANDARD_FACE_BOUNDS_TOLERANCE: f64 = 2e-3;
const PLANE_AXIS_PARALLEL_MIN_COSINE: f64 = 0.999;
const NURBS_SURFACE_MEMBERSHIP_TOLERANCE: f64 = 2e-3;

const NURBS_SURFACE_SEEDS_PER_SPAN: usize = 3;
const NURBS_SURFACE_MAX_SEEDS: usize = 256;
const NURBS_SURFACE_REFINEMENT_ITERATIONS: usize = 24;
const NURBS_SURFACE_BACKTRACK_STEPS: usize = 8;
/// Losses that the report of several populations states once for the file.
const STANDARD_FILE_LOSSES: [CatiaLossCode; 4] = [
    CatiaLossCode::GeometryCarrierSummary,
    CatiaLossCode::GeometryRevolutionProfileUnbound,
    CatiaLossCode::GeometryUnresolvedCarriers,
    CatiaLossCode::TopologyFbbRowsWithheld,
];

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

    /// Give a B2 carrier stream a center x that needs binary64, and return
    /// it with that value and its binary32 rounding.
    fn with_binary64_center_x(mut bytes: Vec<u8>) -> (Vec<u8>, f64, f64) {
        let exact_x = 1.000_000_01_f64;
        bytes[5..13].copy_from_slice(&exact_x.to_le_bytes());
        let coarse_x = f64::from(
            cadmpeg_core::convert::f32_from_f64(exact_x).expect("fixture value fits f32"),
        );
        (bytes, exact_x, coarse_x)
    }

    #[test]
    fn unique_quantized_torus_refines_every_matching_face_to_binary64() {
        let (bytes, exact_x, coarse_x) =
            with_binary64_center_x(crate::test_support::test_b2::b2_torus_stream());
        let coarse = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                Point3::new(coarse_x, 2.0, 3.0),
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
        let (mut bytes, exact_x, coarse_x) =
            with_binary64_center_x(crate::test_support::test_b2::b2_sphere_stream());
        let coarse = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(coarse_x, 2.0, 3.0),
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

/// Emit one resolved object-stream extrusion construction in the standard
/// family. Several surfaces can name one directrix, which `stated_directrices`
/// holds after its first surface.
fn emit_standard_extrusion_definition(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    (surfaces, procedural_supports): (&mut Vec<Surface>, &mut HashMap<u32, SurfaceId>),
    (extrusion_definitions, stated_directrices): (
        &mut HashMap<u32, ExtrusionSurfaceConstruction>,
        &mut HashSet<CurveId>,
    ),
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
        _ if !stated_directrices.insert(directrix_id.clone()) => {}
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
            if stated_directrices.insert(source_id.clone()) {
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
            }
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
    let record_classes = crate::families::e5::graph::unique_record_classes(data);
    let mut carriers = HashMap::new();
    for (face, surface) in face_surfaces {
        let Some(surface) = surface else {
            continue;
        };
        if let Some(Some(0xc9..=0xcc | 0xe7)) = record_classes.get(&surface) {
            carriers.insert(face, surface);
            continue;
        }
        let Some(carrier) = wrappers.get(&surface).copied().flatten() else {
            continue;
        };
        carriers.insert(face, carrier);
    }
    carriers
}

/// Join a standard freeform face to a directly decoded E5 carrier through the
/// serialized face identity.
///
/// This path is exact: a geometric candidate is accepted only when the
/// standard tag names one E5 face, that face names one analytic or class-`0xe7`
/// surface or one valid `0xf1` wrapper, and the named carrier decodes. Each tag
/// also states whether its carrier uses an assumed form. `data` holds the E5
/// records in logical order, and `file_offset` maps its positions to the file.
fn associate_standard_freeform_e5_surfaces(
    records: &[StandardSurfaceRecord],
    data: &[u8],
    file_offset: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<HashMap<u32, (SurfaceGeometry, bool)>, CodecError> {
    let carrier_ids = standard_freeform_e5_carrier_ids(data);

    let mut surfaces = HashMap::<u32, Option<(SurfaceGeometry, bool)>>::new();
    for surface in crate::families::e5::records::e5_surfaces(data, file_offset, refusal)? {
        if let Some(stored) = surfaces.get_mut(&surface.record_id) {
            if stored
                .as_ref()
                .is_some_and(|(geometry, _)| geometry != &surface.geometry)
            {
                *stored = None;
            }
        } else {
            surfaces.insert(
                surface.record_id,
                Some((surface.geometry, surface.assumed_form)),
            );
        }
    }
    let mut associated = HashMap::new();
    for record in records {
        let StandardSurfaceRecord::Freeform { tag, .. } = record else {
            continue;
        };
        let Some(carrier) = carrier_ids
            .get(tag)
            .and_then(|carrier| surfaces.get(carrier))
            .and_then(Option::as_ref)
        else {
            continue;
        };
        associated.insert(*tag, carrier.clone());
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

/// Add the rolling-ball `jets` that faces join to the `procedures` of these
/// faces. Two unequal non-assumed records of one face leave it without a
/// procedure; a non-assumed jet replaces an assumed jet and clears its tag from
/// `assumed_tags`.
fn add_e5_rolling_ball_procedures(
    procedures: &mut HashMap<u32, StandardSurfaceProcedure>,
    assumed_tags: &mut HashSet<u32>,
    joined: HashMap<u32, StandardSurfaceProcedure>,
    jets: &[crate::families::e5::records::E5RollingBallJet],
) {
    let assumed_jets: HashSet<u32> = jets
        .iter()
        .filter(|jet| jet.assumed_limits)
        .map(|jet| jet.record_id)
        .collect();
    let is_assumed = |procedure: &StandardSurfaceProcedure| {
        matches!(
            procedure,
            StandardSurfaceProcedure::RollingBall { carrier_object_id, .. }
                if assumed_jets.contains(carrier_object_id)
        )
    };
    for (tag, procedure) in joined {
        let assumed = is_assumed(&procedure);
        match procedures.get(&tag) {
            Some(existing) if existing != &procedure => {
                let existing_assumed = assumed_tags.contains(&tag);
                if existing_assumed && !assumed {
                    procedures.insert(tag, procedure);
                    assumed_tags.remove(&tag);
                } else if !existing_assumed && !assumed {
                    procedures.remove(&tag);
                    assumed_tags.remove(&tag);
                }
            }
            Some(_) => {}
            None => {
                procedures.insert(tag, procedure);
                if assumed {
                    assumed_tags.insert(tag);
                }
            }
        }
    }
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
    /// The surface population was the first of several that fit.
    roster_assumed: bool,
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
    let Some(pairs) = crate::families::standard::records::pair_standard_populations(
        &layouts,
        &populations.populations,
    ) else {
        return Ok(None);
    };
    let mut vertex_counts = Vec::with_capacity(1 + pairs.rest.len());
    vertex_counts.push(pairs.first.layout.vertex_count);
    for pair in &pairs.rest {
        vertex_counts.push(pair.layout.vertex_count);
    }
    let mut paired_rosters =
        crate::families::standard::records::pair_standard_vertex_rosters(brep, &vertex_counts)
            .into_iter();
    let select = |pair: crate::families::standard::records::StandardPopulationPair,
                  vertex_roster: Option<Vec<u32>>| {
        let spine = fbb::population_spine(standard_spine, &pair.layout)?;
        Some(StandardPopulationSelection {
            face_run: pair.layout.face_run,
            spine: spine.to_vec(),
            records: populations.records(&pair.population),
            supports: populations.supports(&pair.population),
            edge_table_form: pair.layout.edge_table_form,
            vertex_roster,
            roster_assumed: pair.assumed,
        })
    };
    let Some(first) = select(pairs.first, paired_rosters.next().flatten()) else {
        return Ok(None);
    };
    let mut rest = Vec::new();
    for pair in pairs.rest {
        let Some(selection) = select(pair, paired_rosters.next().flatten()) else {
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
    face_carriers: crate::families::freeform::standard_carriers::Unique5fCarriers<'a>,
    a5_carriers: RefCell<Option<Vec<crate::families::a5a8::records::FreeformSurface>>>,
    owners: RefCell<Option<crate::families::consolidated::owner_closure::OwnerClosureIndex>>,
    logical_streams: &'a OnceCell<Vec<Cow<'a, [u8]>>>,
    object_streams: OnceCell<ObjectStreams<'a>>,
    carrier_tables: FileCarrierTables,
    edge_tables: FileEdgeTables,
}

impl<'a> StandardSharedConsolidated<'a> {
    fn new(
        data: &'a [u8],
        sources: &'a [Vec<crate::wire::records::SourceExtent>],
        consolidated_records: &'a [ConsolidatedRecord],
        logical_streams: &'a OnceCell<Vec<Cow<'a, [u8]>>>,
    ) -> Self {
        let journal = crate::families::consolidated::allocation::AllocationJournal::with_sources(
            data,
            sources,
            consolidated_records,
        );
        let face_carriers = crate::families::freeform::standard_carriers::unique_5f_carriers(
            data,
            sources,
            consolidated_records,
            &journal,
        );
        Self {
            sources,
            consolidated_records,
            journal,
            face_carriers,
            a5_carriers: RefCell::new(None),
            owners: RefCell::new(None),
            logical_streams,
            object_streams: OnceCell::new(),
            carrier_tables: FileCarrierTables::default(),
            edge_tables: FileEdgeTables::default(),
        }
    }

    /// The object runs of the logical streams of `scan`.
    fn object_streams(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &'a ContainerScan,
    ) -> Result<&ObjectStreams<'a>, CodecError> {
        if let Some(streams) = self.object_streams.get() {
            return Ok(streams);
        }
        let logical = container::logical_record_streams(ctx, scan)?;
        let logical = self.logical_streams.get_or_init(|| logical);
        let streams = ObjectStreams::read(
            logical.iter().map(AsRef::as_ref).collect(),
            &scan.data,
            self.consolidated_records,
        )?;
        Ok(self.object_streams.get_or_init(|| streams))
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

/// The stored surfaces that the freeform tags of `records` name.
fn freeform_tag_surfaces(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    records: &[StandardSurfaceRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<HashMap<u32, SurfaceGeometry>, CodecError> {
    let tags = records
        .iter()
        .filter_map(|record| match record {
            StandardSurfaceRecord::Freeform { tag, .. } => Some(*tag),
            StandardSurfaceRecord::Analytic(_) => None,
        })
        .collect::<HashSet<_>>();
    let sources = container::consolidated_record_sources(scan);
    let consolidated = crate::wire::records::consolidated_records_in_sources(&scan.data, &sources)?;
    let logical = container::logical_record_streams(ctx, scan)?;
    let streams = ObjectStreams::read(
        logical.iter().map(AsRef::as_ref).collect(),
        &scan.data,
        &consolidated,
    )?;
    let mut surfaces =
        standard_object_evidence(ctx, &streams, &tags, &HashSet::new(), None, refusal)?
            .surface_geometries;
    let (e5_stream, file_offset) = scan.e5_stream();
    let carriers =
        associate_standard_freeform_e5_surfaces(records, e5_stream, &file_offset, refusal)?;
    let assumed = carriers.values().filter(|(_, assumed)| *assumed).count();
    if assumed > 0 {
        refusal.push_e5_nurbs_form_assumed(assumed);
    }
    surfaces.extend(
        carriers
            .into_iter()
            .map(|(tag, (geometry, _))| (tag, geometry)),
    );
    Ok(surfaces)
}

pub(in crate::families) fn try_decode_standard(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    if scan.brep.is_none() {
        return Ok(None);
    }
    // A point-run solid is this route. The first post-FBB row byte
    // rejects an ordinary edge table before any surface or trim work.
    if let (Some(brep), Some(main)) = (scan.brep.as_deref(), scan.main_data_stream()) {
        if let Some(model) = scan.point_run.model(brep, main)? {
            let mut model = model.clone();
            let records = model.freeform_records();
            if !records.is_empty() {
                let named = freeform_tag_surfaces(ctx, scan, &records, refusal)?;
                model.bind_freeform(ctx, &named)?;
            }
            return model.into_output().map(Some);
        }
    }
    let surface_alias_tags = if matches!(scan.variant, Variant::StandardNested) {
        crate::object_graph::surface_alias_tag_map(&scan.data, &scan.finjpl_segments)
    } else {
        HashMap::new()
    };
    let e5_jets = crate::families::e5::records::e5_rolling_ball_jets(scan.e5_stream().0);
    let sources = container::consolidated_record_sources(scan);
    let consolidated_records =
        crate::wire::records::consolidated_records_in_sources(&scan.data, &sources)?;
    let logical_streams = OnceCell::new();
    let shared = StandardSharedConsolidated::new(
        &scan.data,
        &sources,
        &consolidated_records,
        &logical_streams,
    );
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
    let assumed_rosters = selections.iter().map(|(first, rest)| {
        let populations = std::iter::once(first).chain(rest);
        populations
            .filter(|selection| selection.roster_assumed)
            .count()
    });
    let assumed_rosters = assumed_rosters.sum::<usize>();
    if assumed_rosters > 0 {
        output
            .report
            .losses
            .push(CatiaLossCode::TopologySurfaceRosterSequentialAssumed.note(format!(
                "{assumed_rosters} face row run(s) fit more than one surface roster in source order; the decoder takes the first."
            )));
    }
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
    output.face_families.population_starts =
        taken.iter().map(fbb::FbbFaceRun::face_start).collect();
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

/// Move the losses of a population into the merged report under the
/// population's scope, except the losses of the file.
fn merge_population_losses(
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
        } else if STANDARD_FILE_LOSSES
            .iter()
            .any(|code| loss.code == code.kind())
        {
            continue;
        } else {
            loss.message = format!("{scope}: {}", loss.message);
        }
        merged.push(loss);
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

fn try_decode_standard_populations<'a>(
    ctx: &DecodeContext<'_>,
    scan: &'a ContainerScan,
    (first, rest): (&StandardPopulationSelection, &[StandardPopulationSelection]),
    refusal: &mut crate::nurbs::LaneRefusals,
    e5_jets: &[crate::families::e5::records::E5RollingBallJet],
    surface_alias_tags: &HashMap<u32, Option<u32>>,
    shared: &StandardSharedConsolidated<'a>,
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
    for (index, mut output) in outputs.into_iter().enumerate() {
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
        let population_index = u32::try_from(index + 1)
            .map_err(|_| CodecError::malformed("standard population index does not fit in u32"))?;
        output
            .face_families
            .rescope_standard_population(population_index, |id| {
                FaceId::mint(rescope_standard_id(id.as_str(), &scope))
                    .map_err(CodecError::malformed)
            })?;
        merged.face_families.extend(output.face_families);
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
        merge_population_losses(&mut merged.report.losses, output.report.losses, &scope)?;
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

fn try_decode_standard_population<'a>(
    ctx: &DecodeContext<'_>,
    scan: &'a ContainerScan,
    selection: Option<&StandardPopulationSelection>,
    refusal: &mut crate::nurbs::LaneRefusals,
    e5_jets: &[crate::families::e5::records::E5RollingBallJet],
    surface_alias_tags: &HashMap<u32, Option<u32>>,
    shared: &StandardSharedConsolidated<'a>,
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
    let mut face_families = FaceFamilies::default();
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
    let surfaces = scan
        .main_data_stream()
        .and_then(|main| brep.strip_prefix(main))
        .unwrap_or(brep);
    let mut roster_from_sequential = false;
    let mut roster_from_signature = false;
    let records = if let Some(selection) = selection {
        selection.records.clone()
    } else {
        let (records, assumption) =
            crate::families::standard::records::standard_roster_with_fallback(
                brep, surfaces, face_count,
            );
        roster_from_sequential = matches!(
            assumption,
            crate::families::standard::records::StandardRosterAssumption::Sequential
        );
        roster_from_signature = matches!(
            assumption,
            crate::families::standard::records::StandardRosterAssumption::Signature
        );
        records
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
        match crate::families::standard::records::standard_curve_supports(
            ctx,
            brep,
            surfaces,
            face_count,
            standard_edge_count,
        ) {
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
    let object_streams = admitted!(shared.object_streams(ctx, scan));
    let mut object_evidence = admitted!(standard_object_evidence(
        ctx,
        object_streams,
        &freeform_tags,
        &edge_tags,
        selected_face_tags,
        refusal,
    ));
    let standard_limit_curve_count = object_streams.limit_curves.len();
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
        &shared.face_carriers,
        (brep, &records),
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
    let (e5_stream, file_offset) = scan.e5_stream();
    let e5_freeform_geometries = match associate_standard_freeform_e5_surfaces(&records, e5_stream, &file_offset, refusal) {
        Ok(geometries) => geometries,
        Err(error) => return Some(Err(error)),
    };
    let mut e5_freeform_tags = HashSet::new();
    let mut assumed_e5_tags = HashSet::new();
    for (tag, (geometry, assumed_form)) in e5_freeform_geometries {
        freeform_geometries.insert(tag, geometry);
        e5_freeform_tags.insert(tag);
        if assumed_form {
            assumed_e5_tags.insert(tag);
        }
    }
    let mut freeform_procedural_surfaces = std::mem::take(&mut object_evidence.procedural_surfaces);
    let mut assumed_ball_tags = HashSet::new();
    add_e5_rolling_ball_procedures(
        &mut freeform_procedural_surfaces,
        &mut assumed_ball_tags,
        associate_standard_freeform_e5_rolling_ball_jets(&records, e5_stream, e5_jets),
        e5_jets,
    );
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
    let faces_of = |tags: &HashSet<u32>| {
        records
            .iter()
            .filter(|record| {
                matches!(record, StandardSurfaceRecord::Freeform { tag, .. } if tags.contains(tag))
            })
            .count()
    };
    let assumed_e5_faces = faces_of(&assumed_e5_tags);
    if assumed_e5_faces > 0 {
        refusal.push_e5_nurbs_form_assumed(assumed_e5_faces);
    }
    let assumed_ball_faces = faces_of(&assumed_ball_tags);
    if assumed_ball_faces > 0 {
        refusal.push_e5_rolling_ball_form_assumed(assumed_ball_faces);
    }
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
                            CONSOLIDATED_ANALYTIC_SURFACE_TAG.to_owned())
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
    let mut stated_directrices = HashSet::new();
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
                        let definition = match emit_standard_extrusion_definition(&mut ir, &mut annotations, (&mut surfaces, &mut procedural_supports), (&mut extrusion_definitions, &mut stated_directrices), *extrusion, &mut admission) {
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
                let definition = match emit_standard_extrusion_definition(&mut ir, &mut annotations, (&mut surfaces, &mut procedural_supports), (&mut extrusion_definitions, &mut stated_directrices), *extrusion, &mut admission) {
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
        &mut face_families,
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
    // A curve support counts only beside the edge row that it states.
    let edge_supports = match standard_edge_count {
        Some(_) => curve_supports.as_slice(),
        None => &[],
    };
    let mut attached = AttachedTopology::default();
    let topology_result = attach_standard_topology(ctx, StandardTopologyInputs {
        ir: &mut topology_ir,
        annotations: &mut topology_annotations,
        bindings: &face_bindings,
        face_bounds: &face_bounds,
        spine: standard_spine,
        brep,
        supports: edge_supports,
        native_edge_supports: &object_evidence.edge_supports,
        limit_curves: &object_streams.limit_curves,
        tables: scan.visualization_tables(),
        refusal,
        admission: &mut admission,
    })
    .and_then(|topology| {
        attached = topology;
        edge_geometry::state_edge_curve_misses(ctx, &mut topology_ir, &mut topology_annotations, refusal).map_err(StandardTopologyError::Codec)?;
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
        face_families.clear();
        // The candidate adds only topology, edge curves with their
        // constructions, and native edge-support carriers.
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
        topology_ir.geometry.curves.retain(|curve| {
            !curve.id.as_str().starts_with("catia:standard:curve#")
        });
        topology_ir.geometry.procedural_curves.retain(|curve| {
            !curve.id.as_str().starts_with("catia:standard:intersection#")
        });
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
            edge_geometry::attach_free_vertices(&mut ir, &mut annotations, &mut admission)
        })();
        match fallback_result {
            Ok(()) => {}
            Err(error @ cadmpeg_core::CodecError::ResourceLimit(_)) => return Some(Err(error)),
            Err(_) => return None,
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
        cadmpeg_core::decode::WorkBudget::new(MAX_BINDING_OPERATIONS);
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
                face_carriers: &shared.face_carriers,
                a5_carriers,
                tables: &shared.carrier_tables,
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
    let withheld_spline_surfaces =
        disjoint_splines::withhold_disjoint_spline_surfaces(&mut ir, &face_bounds);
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
            face_carriers: &shared.face_carriers,
            owners: shared_owners,
            carrier_tables: &shared.carrier_tables,
            edge_tables: &shared.edge_tables,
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
        &attached.sampled_edges,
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
                edge_tables: &shared.edge_tables,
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
            edge_geometry::state_edge_curve_misses(ctx, &mut ir, &mut annotations, refusal)
        {
            return Some(Err(error));
        }
    }
    if topology_attached {
        let unresolved = edge_geometry::unresolved_conic_branches(&ir);
        if unresolved > 0 {
            refusal.push_conic_branch_unresolved(unresolved);
        }
    }
    if let Err(error) = link_payload_carriers(&ir, &mut unknowns[payload_index], &mut annotations) {
        return Some(Err(error));
    }
    let annotations = annotations.build();

    let (Some(face_local_freeform), Some(unbound_revolution), Some(withheld_face_rows)) = (
        unresolved_freeform_record_count
            .checked_sub(bound_revolution_face_surface_count)
            .and_then(|count| count.checked_sub(consolidated_curve_bindings.standard_face_surfaces))
            .and_then(|count| count.checked_add(withheld_spline_surfaces)),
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
    if crate::families::standard::records::roster_uses_ffff_freeform(brep, &records) {
        report.losses.push(CatiaLossCode::GeometryFreeformCoreMidBytesAssumed.note(
            "A face-local freeform roster core stores `ff ff` after the tag; the decoder admits the core under the `00 00` bounds and sense layout.",
        ));
    }
    if crate::families::standard::records::supports_use_ffff_spline(brep, &curve_supports) {
        report.losses.push(CatiaLossCode::TopologyCurveSupportSplineFormAssumed.note(
            "A `0x60` spline support row stores discriminator `ff ff`; the decoder reads the row as the `00 00` spline form.",
        ));
    }
    if roster_from_sequential {
        report.losses.push(CatiaLossCode::TopologySurfaceRosterSequentialAssumed.note(
            "The unique contiguous surface chain of the face count is absent; the decoder takes the first sequential `SurfacicReps` SURFACE walk as the roster.",
        ));
    }
    if roster_from_signature {
        report.losses.push(CatiaLossCode::TopologySurfaceRosterSignatureAssumed.note(
            "The unique contiguous surface chain and the sequential SURFACE walk are absent; the decoder takes the analytic prefixes in raw `00 33` signature order as the roster.",
        ));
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
    report.coverage.record(crate::coverage::STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT, edge_supports.len());
    report.coverage.record(crate::coverage::REFINED_CONSOLIDATED_ANALYTIC_SURFACE_COUNT, refined_analytic_surfaces.len());
    report.coverage.record(crate::coverage::DECODED_STANDARD_LIMIT_CURVE_COUNT, standard_limit_curve_count);
    report.coverage.record(crate::coverage::BOUND_STANDARD_LIMIT_CURVE_COUNT, attached.bound_limit_curves);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_REVOLUTION_FACE_SURFACE_COUNT, bound_revolution_face_surface_count);
    report.coverage.record(crate::coverage::RESOLVED_CONSOLIDATED_REVOLUTION_SEAM_CURVE_COUNT, resolved_revolution_seam_curve_count);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_STANDARD_EDGE_COUNT, consolidated_curve_bindings.standard_edges);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_PARTNER_SUPPORT_COUNT, consolidated_curve_bindings.partner_supports);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_PARTNER_FACE_PCURVE_PAIR_COUNT, consolidated_curve_bindings.partner_face_pcurve_pairs);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_STANDARD_FACE_SURFACE_COUNT, consolidated_curve_bindings.standard_face_surfaces);
    report.coverage.record(crate::coverage::BOUND_CONSOLIDATED_STANDARD_FACE_PCURVE_COUNT, consolidated_curve_bindings.standard_face_pcurves);
    record_copied_faces(&ir, &object_evidence.copied, &mut face_families);
    Some(Ok(FamilyOutput {
        ir,
        report,
        annotations,
        unknowns,
        given_up,
        admitted_model_entities: admission.admitted(),
        face_families,
    }))
    })()
    .transpose()
}

#[derive(Default)]
pub(in crate::families::standard) struct StandardObjectEvidence {
    pub(super) surface_geometries: HashMap<u32, SurfaceGeometry>,
    pub(super) procedural_surfaces: HashMap<u32, StandardSurfaceProcedure>,
    edge_supports: HashMap<u32, StandardEdgeSupport>,
    shell_planes: BTreeMap<u32, crate::families::b5::graph::shell_orientation::SelectedShellPlane>,
    /// Tags whose surface is a class-`3d` copy.
    copied: HashSet<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StandardTopologyFailure {
    NoCurveSupports,
    MissingFaceSurface,
    NoTopologySolution,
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
    const ALL: [Self; 5] = [
        Self::NoCurveSupports,
        Self::MissingFaceSurface,
        Self::NoTopologySolution,
        Self::InvalidTopologySolution,
        Self::InadmissibleNeutralModel,
    ];

    const fn coverage_key(self) -> cadmpeg_ir::report::decode::CoverageKey {
        match self {
            Self::NoCurveSupports => coverage::STANDARD_TOPOLOGY_FAILURE_NO_CURVE_SUPPORTS_COUNT,
            Self::MissingFaceSurface => {
                coverage::STANDARD_TOPOLOGY_FAILURE_MISSING_FACE_SURFACE_COUNT
            }
            Self::NoTopologySolution => coverage::STANDARD_TOPOLOGY_FAILURE_NO_SOLUTION_COUNT,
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
            Self::MissingFaceSurface => "an edge owner has no decoded face surface",
            Self::NoTopologySolution => {
                "no visualization-point table selects a stored vertex at the ends of every edge row"
            }
            Self::InvalidTopologySolution => {
                "the stored boundaries do not match the decoded faces and vertices"
            }
            Self::InadmissibleNeutralModel => {
                "the emitted neutral model does not satisfy codec admissibility invariants"
            }
        }
    }
}

/// Bounds the owner bindings of one face run.
// resource-cap: MAX_BINDING_OPERATIONS = 4
const MAX_BINDING_OPERATIONS: usize = 1_000_000;

#[derive(Clone, PartialEq)]
/// Exact two-sided construction evidence keyed by a standard edge identity.
struct StandardEdgeSupport {
    /// Persistent support-surface identities in wrapper order.
    surface_object_ids: [u32; 2],
    /// Exact neutral support carriers.
    carriers: [crate::families::b5::transfer::ResolvedPcurveSurface; 2],
    /// The map from the parameters of each support construction to those of its
    /// carrier.
    charts: [ArcChart; 2],
    /// Exact support pcurves in wrapper order, on the support constructions.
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

    fn procedure_ref(&self) -> Option<&StandardSurfaceProcedure> {
        match self {
            Self::Procedure(procedure) | Self::Both(_, procedure) => Some(procedure),
            Self::Geometry(_) => None,
        }
    }
}

#[cfg(test)]
pub(super) fn standard_object_evidence_with_selected_faces(
    ctx: &DecodeContext<'_>,
    streams: &[impl AsRef<[u8]>],
    tags: &HashSet<u32>,
    edge_tags: &HashSet<u32>,
    selected_faces: Option<&BTreeSet<u32>>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<StandardObjectEvidence, CodecError> {
    let streams = ObjectStreams::read(streams.iter().map(AsRef::as_ref).collect(), &[], &[])?;
    standard_object_evidence(ctx, &streams, tags, edge_tags, selected_faces, refusal)
}

fn standard_object_evidence(
    ctx: &DecodeContext<'_>,
    streams: &ObjectStreams<'_>,
    tags: &HashSet<u32>,
    edge_tags: &HashSet<u32>,
    selected_faces: Option<&BTreeSet<u32>>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<StandardObjectEvidence, CodecError> {
    refusal.repeat(&streams.stream_refusals);
    let ordered_tags = tags.iter().copied().collect::<BTreeSet<_>>();
    let mut shell_plane_candidates = Vec::new();
    let mut evidence_store = StandardEvidenceStore::default();
    let mut copied = HashSet::new();
    let mut edge_support_candidates = HashMap::<u32, Option<StandardEdgeSupport>>::new();
    for run in &streams.runs {
        let stream = run.bytes.as_ref();
        let frames = run.frames.as_slice();
        if let Some(selected_faces) = selected_faces {
            if let Some(planes) = crate::families::b5::graph::shell_orientation::from_frames(
                ctx,
                stream,
                frames,
                selected_faces,
            )? {
                shell_plane_candidates.push(planes);
            }
        }
        let mut surface_bindings = Vec::new();
        for binding in ordered_tags.iter().map(|&tag| (tag, tag)).chain(
            run.face_surfaces
                .iter()
                .filter(|(face_id, _)| tags.contains(face_id))
                .copied(),
        ) {
            surface_bindings.push(binding);
        }
        let targeted_graph = stream_surfaces::add_bound_surfaces(
            ctx,
            (&mut evidence_store, &mut copied),
            stream,
            frames,
            &surface_bindings,
            refusal,
        )?;
        let edge_pcurves = crate::families::b5::graph::edge_support_pcurve_references_from_frames(
            stream, edge_tags, frames,
        );
        let mut requested_pcurves = HashSet::new();
        for &pcurve_id in edge_pcurves.values().flatten() {
            requested_pcurves.insert(pcurve_id);
        }
        let mut pcurves = HashMap::<u32, Option<crate::families::a5a8::records::A8Pcurve>>::new();
        let stored_pcurves = if requested_pcurves.is_empty() {
            Vec::new()
        } else {
            crate::families::a5a8::records::object_stream_pcurves(stream)
        };
        for pcurve in stored_pcurves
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
            stream,
            &surface_ids,
            frames,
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
                charts: [first.chart, second.chart],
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
        let Some(graph) = crate::families::b5::graph::topology_carriers_from_frames(
            ctx, stream, frames, refusal,
        )?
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
        for &(face_id, surface_id) in run
            .face_surfaces
            .iter()
            .filter(|(face_id, _)| tags.contains(face_id))
        {
            let evidence = standard_surface_evidence(ctx, &graph, surface_id, refusal)?;
            let Some(evidence) = evidence else { continue };
            evidence_store.add(face_id, evidence);
        }
    }
    for stream in &streams.streams {
        stream_surfaces::add_cross_run_surfaces(
            ctx,
            (&mut evidence_store, &mut copied),
            stream,
            &ordered_tags,
            refusal,
        )?;
    }
    let (surface_geometries, procedural_surfaces) =
        evidence_store.into_outputs(ctx, &streams.conflicting_ids)?;
    edge_support_candidates.retain(|edge, support| {
        !streams.repeated_ids.contains(edge)
            && support.as_ref().is_none_or(|support| {
                support
                    .surface_object_ids
                    .iter()
                    .all(|surface| !streams.repeated_ids.contains(surface))
            })
    });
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
    refusal.repeat(&streams.record_refusals);
    Ok(StandardObjectEvidence {
        surface_geometries,
        procedural_surfaces,
        edge_supports,
        shell_planes,
        copied,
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

/// Record each face whose known carrier is the copied surface of one of `tags`.
fn record_copied_faces(ir: &CadIr, tags: &HashSet<u32>, families: &mut FaceFamilies) {
    if tags.is_empty() {
        return;
    }
    let carriers = tags
        .iter()
        .map(|tag| format!("cgm-carrier:{tag:06x}"))
        .collect::<HashSet<_>>();
    let copied = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            surface
                .source_object
                .as_ref()
                .is_some_and(|source| carriers.contains(source.object_id.as_str()))
                && !matches!(
                    surface.geometry,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                )
        })
        .map(|surface| &surface.id)
        .collect::<HashSet<_>>();
    for face in &ir.geometry.faces {
        if copied.contains(&face.surface) {
            families.record_copied(face.id.clone());
        }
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
    families: &mut FaceFamilies,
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
    let mut surface_indices = HashMap::new();
    for (index, stored) in ir.geometry.surfaces.iter().enumerate() {
        surface_indices.insert(stored.id.clone(), index);
    }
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
        let geometry = surface_indices
            .get(surface)
            .map(|&index| &ir.geometry.surfaces[index].geometry);
        let loops = cadmpeg_ir::topology::FaceLoops::unspecified_on(Vec::new(), geometry).0;
        families.record_standard(face_id.clone(), face_index)?;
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

fn same_unordered_pair(left: [usize; 2], right: [usize; 2]) -> bool {
    left == right || left == [right[1], right[0]]
}

fn resolve_standard_limit_curve_binding(
    bindings: &[StandardLimitCurveBinding],
    points: [usize; 2],
) -> Option<StandardLimitCurveBinding> {
    let mut matches = bindings
        .iter()
        .filter(|binding| same_unordered_pair(binding.points, points))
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

/// The decoded faces and points of one face run and the stored evidence that
/// bounds the faces.
struct StandardTopologyInputs<'a, 'entities, 'budget, Storage> {
    ir: &'a mut CadIr,
    annotations: &'a mut AnnotationBuilder<Storage>,
    bindings: &'a [(SurfaceId, bool, usize)],
    face_bounds: &'a [Option<crate::families::standard::records::StandardFaceBounds>],
    spine: &'a [u8],
    brep: &'a [u8],
    supports: &'a [crate::families::standard::records::StandardCurveSupport],
    native_edge_supports: &'a HashMap<u32, StandardEdgeSupport>,
    limit_curves: &'a [NurbsCurve],
    tables: &'a crate::visualization_table::VisualizationTables,
    refusal: &'a mut crate::nurbs::LaneRefusals,
    admission: &'a mut FamilyEntityAdmission<'entities, 'budget>,
}

/// What the attached boundaries report beside the model.
#[derive(Default)]
struct AttachedTopology {
    bound_limit_curves: usize,
    /// Edges whose interval the stored display samples select.
    sampled_edges: BTreeSet<EdgeId>,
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

/// Bounds the faces of the model with the stored boundaries of the face run in
/// `spine`.
fn attach_standard_topology(
    ctx: &DecodeContext<'_>,
    inputs: StandardTopologyInputs<'_, '_, '_, impl cadmpeg_ir::annotations::AnnotationStorage>,
) -> Result<AttachedTopology, StandardTopologyError> {
    let StandardTopologyInputs {
        ir,
        annotations,
        bindings,
        face_bounds,
        spine,
        brep,
        supports,
        native_edge_supports,
        limit_curves,
        tables,
        refusal,
        admission,
    } = inputs;
    if supports.is_empty() {
        return Err(StandardTopologyFailure::NoCurveSupports.into());
    }
    let face_bounds = if face_bounds.len() == ir.geometry.faces.len() {
        face_bounds
    } else {
        &[]
    };
    let owners = supports
        .iter()
        .map(|support| support.faces)
        .collect::<Vec<_>>();
    let Some(StoredBoundaries {
        topology,
        owners,
        body_kind,
        edge_samples,
        assumptions,
    }) = StoredBoundaries::read(ctx, tables, spine, &owners)
        .map_err(StandardTopologyError::Codec)?
    else {
        return Err(StandardTopologyFailure::NoTopologySolution.into());
    };
    let surface_indices = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .map(|(index, surface)| (surface.id.clone(), index))
        .collect::<HashMap<_, _>>();
    if owners
        .iter()
        .flatten()
        .any(|face| face_surface(ir, bindings, &surface_indices, *face).is_none())
    {
        return Err(StandardTopologyFailure::MissingFaceSurface.into());
    }
    let mut supports = supports.to_vec();
    for (support, faces) in supports.iter_mut().zip(owners) {
        support.faces = faces;
    }
    if !topology_covers_model(ir, &topology)
        || !attach_standard_body(
            ir,
            annotations,
            body_kind,
            &topology
                .face_components()
                .map_err(StandardTopologyError::Codec)?,
            admission,
        )
        .map_err(StandardTopologyError::Codec)?
    {
        return Err(StandardTopologyFailure::InvalidTopologySolution.into());
    }
    charge_boundary_assumptions(&assumptions, refusal);
    let limit_curve_bindings = standard_limit_curve_bindings(
        ctx,
        ir,
        bindings,
        &surface_indices,
        &supports,
        limit_curves,
        refusal,
    )
    .map_err(StandardTopologyError::Codec)?
    .iter()
    .zip(topology.edge_vertices())
    .map(|(bindings, points)| resolve_standard_limit_curve_binding(bindings, *points))
    .collect::<Vec<_>>();
    let native_ids = native_edge_supports.keys().copied().collect();
    let native_edge_supports = standard_native_support_edge_ids(&supports, &native_ids)
        .into_iter()
        .map(|edge| edge.and_then(|edge| native_edge_supports.get(&edge)))
        .collect::<Vec<_>>();
    let sampled_edges = emit_standard_topology(
        ctx,
        EmitStandardTopologyInputs {
            ir,
            annotations,
            bindings,
            brep,
            face_bounds,
            surface_indices: &surface_indices,
            supports: &supports,
            topology: &topology,
            edge_samples: &edge_samples,
            native_edge_supports: &native_edge_supports,
            limit_curve_bindings: &limit_curve_bindings,
            limit_curves,
            refusal,
            admission,
        },
    )
    .map_err(|error| match error {
        cadmpeg_core::CodecError::ResourceLimit(_) => StandardTopologyError::Codec(error),
        _ => StandardTopologyError::Semantic(StandardTopologyFailure::InadmissibleNeutralModel),
    })?;
    Ok(AttachedTopology {
        bound_limit_curves: limit_curve_bindings.iter().flatten().count(),
        sampled_edges,
    })
}

fn charge_boundary_assumptions(
    assumptions: &BoundaryAssumptions,
    refusal: &mut crate::nurbs::LaneRefusals,
) {
    if assumptions.open_faces > 0 {
        refusal.push_stored_boundary_open(assumptions.open_faces);
    }
    if assumptions.inferred_runs > 0 {
        refusal.push_boundary_run_row_inferred(assumptions.inferred_runs);
    }
    if assumptions.inferred_owners > 0 {
        refusal.push_repeated_owner_slot_inferred(assumptions.inferred_owners);
    }
    if assumptions.coincident_vertices > 0 {
        refusal.push_coincident_vertex_fan_inferred(assumptions.coincident_vertices);
    }
    if assumptions.relaxed_positions > 0 {
        refusal.push_table_vertex_tolerance_relaxed(
            assumptions.relaxed_positions,
            point_table::RELAXED_POSITION_TOLERANCE,
        );
    }
    if assumptions.empty_trims > 0 {
        refusal.push_empty_trim_packet_assumed(assumptions.empty_trims);
    }
    if assumptions.undirected_boundaries > 0 {
        refusal.push_boundary_direction_assumed(assumptions.undirected_boundaries);
    }
}

/// Whether `topology` holds the faces and the vertex points of the model.
fn topology_covers_model(ir: &CadIr, topology: &StandardTopology) -> bool {
    topology.faces().len() == ir.geometry.faces.len()
        && topology.vertex_points().iter().copied().eq(ir
            .geometry
            .points
            .iter()
            .map(Point::position))
}

/// Applies the kind of the body and gives each connected set of faces its
/// shell.
fn attach_standard_body(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    kind: BodyKind,
    face_components: &[Vec<usize>],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, CodecError> {
    let id = standard_id("body", format_args!("0"), BodyId::mint)?;
    let Some(body) = ir.geometry.bodies.iter_mut().find(|body| body.id == id) else {
        return Ok(false);
    };
    body.kind = kind;
    partition_standard_face_components(ir, annotations, face_components, admission)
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

/// The face's loop ids and their classification from its admitted boundaries.
fn standard_face_loops(
    ir: &CadIr,
    surface: &SurfaceGeometry,
    topology: &StandardTopology,
    face_index: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<cadmpeg_ir::topology::FaceLoops, CodecError> {
    let mut rows = Vec::new();
    for (loop_index, boundary) in topology.faces()[face_index].boundaries().iter().enumerate() {
        let id = standard_id(
            "loop",
            format_args!("{face_index}:{loop_index}"),
            LoopId::mint,
        )?;
        let points = boundary
            .coedges()
            .iter()
            .map(|coedge| ir.geometry.points[coedge.start_vertex].position().get())
            .collect::<Vec<_>>();
        rows.push((id, points));
    }
    crate::boundary_roles::classify_surface_boundaries(surface, &rows, refusal)
}

/// The admitted boundaries of one face run and the carriers of their edge rows.
struct EmitStandardTopologyInputs<'a, 'entities, 'budget, Storage> {
    ir: &'a mut CadIr,
    annotations: &'a mut AnnotationBuilder<Storage>,
    bindings: &'a [(SurfaceId, bool, usize)],
    brep: &'a [u8],
    face_bounds: &'a [Option<crate::families::standard::records::StandardFaceBounds>],
    surface_indices: &'a HashMap<SurfaceId, usize>,
    supports: &'a [crate::families::standard::records::StandardCurveSupport],
    topology: &'a StandardTopology,
    /// Interior display samples of each edge row.
    edge_samples: &'a [Option<Vec<Point3>>],
    native_edge_supports: &'a [Option<&'a StandardEdgeSupport>],
    limit_curve_bindings: &'a [Option<StandardLimitCurveBinding>],
    limit_curves: &'a [NurbsCurve],
    refusal: &'a mut crate::nurbs::LaneRefusals,
    admission: &'a mut FamilyEntityAdmission<'entities, 'budget>,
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
    edge_vertices: &[[usize; 2]],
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
    for (edge_index, points) in edge_vertices.iter().enumerate() {
        for &point in points {
            if let Some(slot) = point_edges.get_mut(point) {
                if !slot.contains(&edge_index) {
                    slot.push(edge_index);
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

/// Emit the edges, loops, coedges, and pcurves of the admitted topology.
///
/// Returns the edges whose interval the stored display samples select.
fn emit_standard_topology(
    ctx: &DecodeContext<'_>,
    inputs: EmitStandardTopologyInputs<'_, '_, '_, impl cadmpeg_ir::annotations::AnnotationStorage>,
) -> Result<BTreeSet<EdgeId>, cadmpeg_core::CodecError> {
    let EmitStandardTopologyInputs {
        ir,
        annotations,
        bindings,
        brep,
        face_bounds,
        surface_indices,
        supports,
        topology,
        edge_samples,
        native_edge_supports,
        limit_curve_bindings,
        limit_curves,
        refusal,
        admission,
    } = inputs;
    let edge_vertices = topology.edge_vertices();
    if edge_vertices.len() != supports.len() {
        return Err(CodecError::malformed(
            "admitted topology does not match its curve supports",
        ));
    }

    refine_planar_circle_intersection_vertices(
        ir,
        annotations,
        bindings,
        surface_indices,
        supports,
        edge_vertices,
        refusal,
    )?;

    let mut edge_reversed = Vec::new();
    let mut sampled = Vec::with_capacity(supports.len());
    let mut procedures = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry);
    let mut deferred_conics = Vec::<(usize, edge_geometry::DeferredConicFallback)>::new();

    for (edge_index, (support, &[start_point, end_point])) in
        supports.iter().zip(edge_vertices).enumerate()
    {
        let native_support = match native_edge_supports
            .get(edge_index)
            .and_then(Option::as_ref)
        {
            Some(native)
                if standard_native_support_endpoint_pair(
                    ctx,
                    native,
                    &ir.geometry.points,
                    [start_point, end_point],
                )?
                .is_some() =>
            {
                Some(*native)
            }
            _ => None,
        };
        let mut deferred_slot = None;
        let edge_geometry::StandardEdgeCurve {
            curve,
            param_range,
            sampled: from_samples,
        } = edge_geometry::build_standard_edge_curve_with_deferred(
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
            &mut procedures,
            edge_samples.get(edge_index).and_then(Option::as_deref),
            Some(&mut deferred_slot),
        )?;
        sampled.push(from_samples);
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
    let vertex_position = |vertex: usize| ir.geometry.points[vertex].position().get();
    let edge_endpoints = |row: usize| edge_vertices[row].map(vertex_position);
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
            sampled: &sampled,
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
    let recharted = {
        let provenance = &annotations.annotations().provenance;
        sphere_charts::align_axis_free_spheres(
            ir,
            bindings,
            surface_indices,
            &curve_indices,
            topology,
            |surface| {
                provenance
                    .get(surface.as_str())
                    .and_then(|source| source.tag.as_deref())
                    == Some(CONSOLIDATED_ANALYTIC_SURFACE_TAG)
            },
        )
    };
    for surface_id in recharted {
        annotations.derived(&surface_id, "geometry")?;
    }
    let mut edge_coedges = ctx.alloc_filled(
        ir.geometry.edges.len(),
        Vec::new(),
        "catia_standard_edge_coedge_rows",
    )?;
    for (face_index, face_topology) in topology.faces().iter().enumerate() {
        let surface = &ir.geometry.surfaces[surface_indices[&bindings[face_index].0]].geometry;
        let face_loops = standard_face_loops(ir, surface, topology, face_index, refusal)?;
        for (loop_index, boundary) in face_topology.boundaries().iter().enumerate() {
            let loop_id = standard_id(
                "loop",
                format_args!("{face_index}:{loop_index}"),
                LoopId::mint,
            )?;
            let mut vertices = Vec::new();
            for edge_use in boundary.coedges() {
                let vertex =
                    standard_id("v", format_args!("{}", edge_use.end_vertex), VertexId::mint)?;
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
                let [start, end] = edge_vertices[edge_use.edge_row]
                    .map(|point| ir.geometry.points[point].position().get());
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
                        || sampled[edge_use.edge_row]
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
                let surface = &ir.geometry.surfaces[surface_indices[&bindings[face_index].0]];
                let sphere_image = match (
                    edge_curve,
                    ir.geometry.edges[edge_use.edge_row].param_range(),
                ) {
                    (
                        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle))),
                        Some(range),
                    ) => {
                        let [lower, upper] = range.get();
                        sphere_charts::edge_circle_image(
                            ctx,
                            &surface.geometry,
                            circle,
                            if edge_reversed[edge_use.edge_row] {
                                [upper, lower]
                            } else {
                                [lower, upper]
                            },
                            [start, end],
                            refusal,
                        )?
                    }
                    _ => None,
                };
                let image = if let Some(image) = sphere_image {
                    Some((
                        image.geometry,
                        sphere_charts::CircleImage::RANGE,
                        image.fit_tolerance,
                    ))
                } else {
                    standard_pcurve_geometry(
                        ctx,
                        &surface.geometry,
                        support,
                        (start, end),
                        bounds_witness.or_else(|| {
                            crate::families::standard::records::standard_face_witness(
                                brep,
                                bindings[face_index].2,
                            )
                        }),
                        edge_curve,
                        refusal,
                    )?
                    .map(|(geometry, range)| (geometry, range, None))
                };
                let pcurve_id = image
                .map(|(geometry, range, fit_tolerance)| -> Result<_, cadmpeg_core::CodecError> {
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
                            fit_tolerance,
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
    let mut used_vertices = vec![false; ir.geometry.points.len()];
    for (row, uses) in edge_coedges.iter().enumerate() {
        for vertex in edge_vertices[row] {
            used_vertices[vertex] = true;
        }
        if uses.is_empty() {
            let edge = ir.geometry.edges[row].id.clone();
            if let Some(shell) = shell_of_face(ir, supports[row].faces[0]) {
                shell.add_wire_edge(edge);
            }
        }
    }
    let unused_vertices = ir
        .geometry
        .vertices
        .iter()
        .zip(used_vertices)
        .filter(|(_, used)| !used)
        .map(|(vertex, _)| vertex.id.clone())
        .collect::<Vec<_>>();
    if let Some(shell) = shell_of_face(ir, 0) {
        for vertex in unused_vertices {
            shell.add_free_vertex(vertex);
        }
    }
    for uses in edge_coedges {
        for (position, current) in uses.iter().enumerate() {
            let next = uses[(position + 1) % uses.len()];
            let next_id = ir.geometry.coedges[next].id.clone();
            ir.geometry.coedges[*current].radial_next = next_id;
        }
    }
    Ok(ir
        .geometry
        .edges
        .iter()
        .zip(&sampled)
        .filter(|(_, sampled)| **sampled)
        .map(|(edge, _)| edge.id.clone())
        .collect())
}

fn shell_of_face(ir: &mut CadIr, face: usize) -> Option<&mut Shell> {
    let shell = &ir.geometry.faces.get(face)?.shell;
    ir.geometry.shells.iter_mut().find(|item| item.id == *shell)
}

/// The points of `pcurve` at `parameters` on `surface`. `chart` maps the
/// parameters that `pcurve` is drawn in to those of `surface`.
fn lifted_standard_support_parameters<const N: usize>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    chart: &ArcChart,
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
        let uv = chart.point(uv.get());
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

impl StandardEdgeSupport {
    /// The points of the support pcurve `side` at `parameters`, or `None` when
    /// its carrier is procedural.
    fn lifted<const N: usize>(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        side: usize,
        parameters: [f64; N],
    ) -> Result<Option<[Option<Point3>; N]>, cadmpeg_core::decode::ResourceLimit> {
        let crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(surface) =
            &self.carriers[side]
        else {
            return Ok(None);
        };
        lifted_standard_support_parameters(
            ctx,
            surface,
            &self.charts[side],
            &self.pcurves[side],
            parameters,
        )
        .map(Some)
    }
}

/// The points of `ends` in the order in which the native support passes them,
/// or `None` when its two lifts do not run between them.
fn standard_native_support_endpoint_pair(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    support: &StandardEdgeSupport,
    points: &[Point],
    ends: [usize; 2],
) -> Result<Option<[usize; 2]>, cadmpeg_core::decode::ResourceLimit> {
    const VERTEX_MATCH_TOLERANCE: f64 = 2e-3;

    if points.is_empty() {
        return Ok(None);
    }

    let mut lifted = [[None; 2]; 2];
    for (side, lifted) in lifted.iter_mut().enumerate() {
        let Some(points) = support.lifted(ctx, side, support.parameter_range)? else {
            return Ok(None);
        };
        *lifted = points;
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
        for candidate in ends {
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
        [Some(start), Some(end)] if start != end => Some([start, end]),
        _ => None,
    })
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
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    // Positive weights bound the surface by its control net.
    if point_outside_nurbs_control_bounds(point, surface) {
        return Ok(false);
    }
    // A bound cannot exclude a point on the surface, and splits to its limit
    // to find that out.
    if surface_membership::nearest_pole_witnesses_point(ctx, surface, point)? {
        return Ok(true);
    }
    // A witness search confirms a miss only by exhausting every seed; a
    // subdivided control-net bound proves most misses directly.
    if surface_membership::nurbs_surface_excludes_point(surface, point) {
        return Ok(false);
    }
    let distance = surface_membership::nurbs_surface_witness_distance(ctx, surface, point)?;
    Ok(distance.is_some_and(|distance| distance <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE))
}

fn invariant_face_carrier_bindings(
    ctx: &DecodeContext<'_>,
    face_edges: &[Vec<(usize, Vec<usize>)>],
    owner_count: usize,
    budget: &WorkBudget,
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
    let matching =
        distinct_domain_matching(ctx, domains.iter().map(Vec::as_slice), owner_count, budget)?;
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
                        if !point_on_nurbs_surface(ctx, *point, surface)? {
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
    let Some(bindings) = invariant_face_carrier_bindings(ctx, &face_edges, owners.len(), budget)?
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
    fn refine_planar_circle_intersection_vertices_marks_derived_and_charges_loss() {
        use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey};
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
        let mut annotations = AnnotationBuilder::new();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        super::refine_planar_circle_intersection_vertices(
            &mut ir,
            &mut annotations,
            &bindings,
            &surface_indices,
            &supports,
            &edge_vertices,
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
                    .get(&cadmpeg_ir::field_name!("position"))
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
