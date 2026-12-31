// SPDX-License-Identifier: Apache-2.0
//! Standard nested-stream decode route: B-rep topology attach and geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod planar_domains;

use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::error::readable;
use cadmpeg_ir::topology::FaceLoops;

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
mod face_carriers;
mod object_streams;
mod point_table;
mod sphere_charts;
pub(crate) mod stored_boundaries;
mod stream_surfaces;
use edge_geometry::{
    attach_standard_circles, attach_standard_lines, point_on_surface, standard_pcurve_geometry,
};
use face_carriers::{
    bind_owned_carriers, boundary_witnesses, unknown_faces, write_carriers, CarrierOwner,
    StatedBounds, UnknownFace,
};
use object_streams::ObjectStreams;
use stored_boundaries::{BoundaryAssumptions, StoredBoundaries};

use crate::boundary_roles::{outer_boundary, OuterBoundary};
use crate::families::standard::fbb::EdgeTableForm;
use crate::families::standard::records::{
    axis_from_xy, AnalyticSurfaceKind, StandardSurfaceRecord,
};
use crate::families::standard::topology::StandardTopology;
use crate::nurbs::LaneRefusals;
use cadmpeg_core::decode::{BudgetExhausted, DecodeContext, WorkBudget};
use cadmpeg_core::matching::complete_within;
use cadmpeg_core::CodecError;
use cadmpeg_ir::arenas::home::EntityRewrite;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::eval::foot::rounding_at;
use cadmpeg_ir::eval::pole_box::PoleBox;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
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
use cadmpeg_ir::numeric::planar::{circle_intersections, circle_touch};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::scalar::{FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, Face, Loop, LoopBoundaryRole, PcurveUse, Point,
    Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::Exactness;
use cadmpeg_ir::{AnnotationBuilder, Annotations};
use std::borrow::Cow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::admission::FamilyEntityAdmission;
use crate::assemble::cgm_source;
use crate::assemble::{
    annotate, build_geometry_report, circle_parameter_range_from_surface_branch, give_up_faces,
    link_payload_carriers, ordered_range, preserve_raw_payload, rational_pcurve_arc, try_topology,
    unwrap_angle, TypedCounts,
};
use crate::container;
use crate::coverage::{self};
use crate::face_family::FaceFamilies;
use crate::families::b5::transfer::{parameter_record_bounds, ResolvedOffsetSupport};
use crate::families::freeform::standard_carriers::FileCarrierTables;
use crate::families::freeform::weighted_edges::FileEdgeTables;
use crate::families::freeform::{
    append_consolidated_revolutions, append_resolved_consolidated_surface_curves,
    append_shared_freeform_pools, ConsolidatedRevolutionBinding, SharedFreeformPool,
};
use crate::families::scan::FamilyScan;
use crate::families::standard::fbb;
use crate::families::FamilyOutput;
use crate::loss::CatiaLossCode;
use crate::math::{unit_vector, value_bits};
use crate::nurbs::nurbs_surface_parameter_domain;
use crate::places::Places;
use crate::surface_distance::on_nurbs_surface;
use crate::variant::Variant;
use crate::wire::records::ConsolidatedRecord;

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

const ANALYTIC_CURVE_ENDPOINT_TOLERANCE: f64 = crate::families::ENDPOINT_MATCH_TOLERANCE_MM;
const SUPPORT_AGREEMENT_TOLERANCE: f64 = EPS_STANDARD_DECODE_COARSE_GEOMETRY;
const STANDARD_FACE_BOUNDS_TOLERANCE: f64 = 2e-3;
const PLANE_AXIS_PARALLEL_MIN_COSINE: f64 = 0.999;
const PLANE_OFFSET_AGREEMENT_MM: f64 = 0.05;
const NURBS_SURFACE_MEMBERSHIP_TOLERANCE: f64 = 2e-3;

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

    /// The centers of the profile circles in the plane through `point`, and
    /// their radius.
    fn profile_circles(geometry: &SurfaceGeometry, point: Point3) -> Option<(Vec<Point3>, f64)> {
        let form = RevolvedForm::of(geometry.solved()?)?;
        let RevolvedProfile::Circular { offset, radius } = form.profile else {
            return None;
        };
        if offset == 0.0 {
            return Some((vec![form.origin], radius));
        }
        let from_origin = point.vector_from(form.origin);
        let axial = form.z.scale(from_origin.dot(form.z));
        let radial = Vector3::new(
            from_origin.x - axial.x,
            from_origin.y - axial.y,
            from_origin.z - axial.z,
        )
        .unit()
        .unwrap_or(form.x);
        let centers = [-offset, offset].map(|offset| form.origin.translated(radial, offset));
        Some((centers.to_vec(), radius))
    }

    fn meridian_arc(
        start: Point3,
        end: Point3,
        geometry: &SurfaceGeometry,
        expected_sweep: f64,
    ) -> Option<(CurveGeometry, [f64; 2])> {
        let axis = RevolvedForm::of(geometry.solved()?)?.z;
        let (centers, radius) = profile_circles(geometry, start)?;
        if !expected_sweep.is_finite()
            || expected_sweep <= 0.0
            || expected_sweep > std::f64::consts::PI
        {
            return None;
        }
        let mut centers = centers.into_iter().filter_map(|center| {
            let ends = [start, end].map(|end| end.vector_from(center));
            ends.iter()
                .all(|end| (end.norm() - radius).abs() < TOLERANCE)
                .then_some((center, ends[0], ends[1]))
        });
        let (circle_center, first, second) = centers.next()?;
        if centers.next().is_some() {
            return None;
        }
        let first_norm = first.norm();
        let second_norm = second.norm();
        let cosine = (first.dot(second) / (first_norm * second_norm)).clamp(-1.0, 1.0);
        let sweep = cosine.acos();
        if (sweep - expected_sweep).abs() > TOLERANCE / radius {
            return None;
        }
        let normal = first.cross(second);
        let normal_norm = normal.norm();
        if !normal_norm.is_finite()
            || normal_norm == 0.0
            || (normal.dot(axis) / normal_norm).abs() > EPS_STANDARD_DECODE_COARSE_GEOMETRY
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
                    radius,
                )
                .ok()?,
            )),
            [0.0, expected_sweep],
        ))
    }

    if revolutions.is_empty() || !has_unknown_surface(ir) {
        return Ok((0, 0));
    }
    let places = Places::new(ir);
    let mut votes = Vec::new();
    for UnknownFace { face, surface } in unknown_faces(ir, &places) {
        let face = &ir.geometry.faces[face];
        let Some(witnesses) = boundary_witnesses(ctx, ir, &places, face)? else {
            continue;
        };
        if witnesses.len() < 2 {
            continue;
        }
        let mut matches = revolutions.iter().enumerate().filter(|(_, revolution)| {
            witnesses.iter().all(|&point| {
                profile_circles(&revolution.geometry, point).is_some_and(|(centers, radius)| {
                    centers
                        .iter()
                        .any(|&center| (point.distance(center) - radius).abs() < TOLERANCE)
                })
            })
        });
        if let (Some((binding, _)), None) = (matches.next(), matches.next()) {
            votes.push((surface, binding));
        }
    }
    let surface_bindings = face_carriers::agreed(votes);
    let bound = surface_bindings.iter().filter_map(|(&surface, &binding)| {
        let geometry = revolutions[binding].geometry.solved()?;
        Some((surface, geometry.clone()))
    });
    write_carriers(ir, annotations, bound)?;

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
            let binding_of = |id| surface_bindings.get(places.surfaces.get(id)?).copied();
            let binding = binding_of(first)?;
            (binding_of(second) == Some(binding)).then_some(binding)
        })();
        let Some(binding) = binding else {
            continue;
        };
        let Some(owner) = ir.geometry.procedural_curve_owner(&procedure.id) else {
            continue;
        };
        cadmpeg_core::decode::insert_unique(&mut procedural_bindings, owner.clone(), binding);
    }
    let once_used_curves =
        cadmpeg_core::decode::unique_keys(ir.geometry.edges.iter().filter_map(|edge| edge.curve()))
            .into_iter()
            .cloned()
            .collect::<HashSet<CurveId>>();
    let ends: Vec<_> = (0..ir.geometry.edges.len())
        .map(|edge| places.edge_ends(ir, edge))
        .collect();
    let mut seam_count = 0_usize;
    for (place, edge) in ir.geometry.edges.iter_mut().enumerate() {
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let Some(&curve_index) = places.curves.get(curve_id) else {
            continue;
        };
        let unresolved = match &ir.geometry.curves[curve_index].geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }) => true,
            CurveGeometry::Procedural { cache, .. } => cache
                .as_ref()
                .is_none_or(|cache| matches!(cache, SolvedCurveGeometry::Unknown { .. })),
            CurveGeometry::Solved(_) => false,
        };
        if !unresolved || !once_used_curves.contains(curve_id) {
            continue;
        }
        let Some(Some(binding)) = procedural_bindings.get(curve_id) else {
            continue;
        };
        let Some([start, end]) = ends[place] else {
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
        seam_count = seam_count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("revolution seam count overflows usize"))?;
    }
    Ok((surface_bindings.len(), seam_count))
}

#[cfg(test)]
mod consolidated_revolution_binding_tests {
    use super::bind_consolidated_revolution_faces_and_seams;
    use crate::families::freeform::ConsolidatedRevolutionBinding;
    use crate::test_support::test_geometry::{sphere_surface, torus_surface};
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
        ir.geometry.surfaces.push(Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        let torus = |minor_radius| {
            torus_surface(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                if minor_radius == 2.0 { 5.0 } else { 6.0 },
                minor_radius,
            )
        };
        let expected = torus(2.0);
        let curve_id =
            CurveId::mint("catia:test:curve#wide-torus-witness").expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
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
        ));
        let vertices = [0, 1].map(|ordinal| {
            let point_id = PointId::mint(format!("catia:test:point#wide-torus-{ordinal}"))
                .expect("identity grammar");
            let vertex_id = VertexId::mint(format!("catia:test:vertex#wide-torus-{ordinal}"))
                .expect("identity grammar");
            ir.geometry.points.push(Point::new(
                point_id.clone(),
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(7.0, 0.0, 0.0))
                    .expect("finite endpoint"),
                None,
            ));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex_id.clone(), point_id));
            vertex_id
        });
        let edge_id = EdgeId::mint("catia:test:edge#wide-torus-witness").expect("identity grammar");
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertices[0].clone(),
                vertices[1].clone(),
            )),
            ..Edge::new(
                edge_id.clone(),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([-f64::MAX, f64::MAX]))
                    .expect("finite edge range"),
            )
        });
        let face_id = FaceId::mint("catia:test:face#wide-torus").expect("identity grammar");
        let loop_id = LoopId::mint("catia:test:loop#wide-torus").expect("identity grammar");
        let coedge_id = CoedgeId::mint("catia:test:coedge#wide-torus").expect("identity grammar");
        ir.geometry.faces.push(Face::new(
            face_id.clone(),
            ShellId::mint("catia:test:shell#wide-torus").expect("identity grammar"),
            surface_id,
            Sense::Forward,
            cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
        ));
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                    .expect("one-edge loop"),
            ),
        });
        ir.geometry.coedges.push(Coedge::new(
            coedge_id.clone(),
            loop_id,
            edge_id,
            coedge_id,
            Sense::Forward,
        ));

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
    fn one_revolution_closes_face_aliases_and_meridian_seam() {
        for major_radius in [2.0, 0.0] {
            let mut ir = CadIr::empty();
            let surface_ids = [
                SurfaceId::mint("catia:test:surface#face-surface%230".to_string())
                    .expect("identity grammar"),
                SurfaceId::mint("catia:test:surface#face-surface%231".to_string())
                    .expect("identity grammar"),
            ];
            for id in &surface_ids {
                ir.geometry.surfaces.push(Surface::new(
                    id.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                ));
            }
            let origin = Point3::new(0.0, 0.0, 0.0);
            let axis = Vector3::new(0.0, 0.0, 1.0);
            let reference = Vector3::new(1.0, 0.0, 0.0);
            let geometry = if major_radius == 0.0 {
                sphere_surface(origin, axis, reference, 3.0)
            } else {
                torus_surface(origin, axis, reference, major_radius, 3.0)
            };
            let profile_end = std::f64::consts::PI - 0.5;
            let positions = [
                Point3::new(major_radius - 3.0, 0.0, 0.0),
                Point3::new(
                    major_radius + 3.0 * profile_end.cos(),
                    0.0,
                    3.0 * profile_end.sin(),
                ),
            ];
            for (index, position) in positions.into_iter().enumerate() {
                let point = PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar");
                ir.geometry.points.push(Point::new(
                    point.clone(),
                    cadmpeg_ir::scalar::FinitePoint3::new(position)
                        .expect("a finite position is a point"),
                    None,
                ));
                ir.geometry.vertices.push(Vertex::new(
                    VertexId::mint(format!("catia:test:vertex#vertex%23{index}"))
                        .expect("identity grammar"),
                    point,
                ));
            }
            let curve_id =
                CurveId::mint("catia:test:curve#seam-curve".to_string()).expect("identity grammar");
            ir.geometry.curves.push(Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            ));
            ir.geometry.edges.push(Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    VertexId::mint("catia:test:vertex#vertex%230".to_string())
                        .expect("identity grammar"),
                    VertexId::mint("catia:test:vertex#vertex%231".to_string())
                        .expect("identity grammar"),
                )),
                ..Edge::new(
                    EdgeId::mint("catia:test:edge#seam-edge".to_string())
                        .expect("identity grammar"),
                    cadmpeg_ir::topology::EdgeCarrier::new(
                        Some(curve_id.clone()),
                        Some([0.0, 1.0]),
                    )
                    .expect("valid edge carrier"),
                )
            });
            for (side, surface) in surface_ids.iter().enumerate() {
                let face = FaceId::mint(format!("catia:test:face#face%23{side}"))
                    .expect("identity grammar");
                let loop_id = LoopId::mint(format!("catia:test:loop#loop%23{side}"))
                    .expect("identity grammar");
                let coedge = CoedgeId::mint(format!("catia:test:coedge#coedge%23{side}"))
                    .expect("identity grammar");
                ir.geometry.faces.push(Face::new(
                    face.clone(),
                    ShellId::mint("catia:test:shell#shell".to_string()).expect("identity grammar"),
                    surface.clone(),
                    Sense::Forward,
                    cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
                ));
                ir.geometry.loops.push(Loop {
                    id: loop_id.clone(),
                    face,
                    boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                        cadmpeg_ir::topology::LoopRing::new(vec![coedge.clone()], Vec::new())
                            .expect("valid loop ring"),
                    ),
                });
                ir.geometry.coedges.push(Coedge::new(
                    coedge.clone(),
                    loop_id,
                    EdgeId::mint("catia:test:edge#seam-edge".to_string())
                        .expect("identity grammar"),
                    CoedgeId::mint(format!("catia:test:coedge#coedge%23{}", 1 - side))
                        .expect("identity grammar"),
                    if side == 0 {
                        Sense::Forward
                    } else {
                        Sense::Reversed
                    },
                ));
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
                                    ..IntcurveSupportSide::new()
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
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
                Some([0.0, 0.5])
            );
        }
    }
}

/// The scalars that state an analytic surface. A cone has its apex as position.
#[derive(Debug, Clone, Copy)]
struct AnalyticScalars {
    form: std::mem::Discriminant<SolvedSurfaceGeometry>,
    position: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    sizes: [f64; 2],
    /// Whether a standard surface states the axis. A sphere does not.
    keeps_axis: bool,
}

type AnalyticKey = (
    std::mem::Discriminant<SolvedSurfaceGeometry>,
    [[u64; 3]; 2],
    [u64; 2],
);

impl AnalyticScalars {
    fn of(surface: &SurfaceGeometry) -> Option<Self> {
        let SurfaceGeometry::Solved(solved) = surface else {
            return None;
        };
        let (position, frame, sizes) = match solved {
            SolvedSurfaceGeometry::Cylinder(cylinder) => (
                cylinder.origin().get(),
                cylinder.frame(),
                [cylinder.radius().get(), 0.0],
            ),
            SolvedSurfaceGeometry::Cone(cone)
                if cone.radius().get() == 0.0 && cone.ratio().get() == 1.0 =>
            {
                let half_angle = cone.half_angle().get();
                (cone.origin().get(), cone.frame(), [half_angle, 0.0])
            }
            SolvedSurfaceGeometry::Sphere(sphere) => (
                sphere.center().get(),
                sphere.frame(),
                [sphere.radius().get(), 0.0],
            ),
            SolvedSurfaceGeometry::Torus(torus) => (
                torus.center().get(),
                torus.frame(),
                [torus.major_radius().get(), torus.minor_radius().get()],
            ),
            _ => return None,
        };
        Some(Self {
            form: std::mem::discriminant(solved),
            position: position.into(),
            axis: (*frame.axis().as_raw()).into(),
            reference: (*frame.reference().as_raw()).into(),
            sizes,
            keeps_axis: !matches!(solved, SolvedSurfaceGeometry::Sphere(_)),
        })
    }

    /// The scalars as a standard surface record states them, in binary32.
    fn narrowed(self) -> Option<Self> {
        let narrow = |value| f32_from_f64(value).map(f64::from);
        let [x, y, z] = self.position;
        let [first, second] = self.sizes;
        let axis = axis_from_xy(
            f32_from_f64(self.axis[0])?,
            f32_from_f64(self.axis[1])?,
            self.axis[2],
        )?;
        Some(Self {
            position: [narrow(x)?, narrow(y)?, narrow(z)?],
            axis: (*axis.as_raw()).into(),
            sizes: [narrow(first)?, narrow(second)?],
            ..self
        })
    }

    /// What a standard surface has in common with its record.
    fn key(&self) -> AnalyticKey {
        let axis = if self.keeps_axis { self.axis } else { [0.0; 3] };
        (
            self.form,
            [self.position, axis].map(value_bits),
            self.sizes.map(f64::to_bits),
        )
    }

    /// Whether `other` states the same surface up to the rounding of binary64.
    fn agrees(&self, other: &Self) -> bool {
        const ROUNDING: f64 = 1.0e-12;
        let scalars = |of: &Self| {
            let (position, axis, reference) = (of.position, of.axis, of.reference);
            position
                .into_iter()
                .chain(axis)
                .chain(reference)
                .chain(of.sizes)
        };
        let near = |(left, right): (f64, f64)| {
            (left - right).abs() <= ROUNDING * left.abs().max(right.abs()).max(1.0)
        };
        self.form == other.form && scalars(self).zip(scalars(other)).all(near)
    }
}

/// Give each standard analytic surface the geometry of its exact record. The
/// map holds the place of the record for each surface that changed. Records
/// that state one surface count as one; a surface with two different records
/// stays as it is.
fn refine_consolidated_analytic_surfaces(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
    surfaces: &mut [Option<SurfaceGeometry>],
    mut refusal: Option<&mut crate::nurbs::LaneRefusals>,
) -> HashMap<usize, usize> {
    use crate::families::b2::records as b2;

    let cylinders = b2::b2_cylinders_with_refusals(bytes, records, refusal.as_deref_mut())
        .into_iter()
        .map(|cylinder| (cylinder.surface_geometry(), cylinder.pos));
    let cones = b2::b2_cones_with_refusals(bytes, records, refusal.as_deref_mut())
        .into_iter()
        .filter_map(|cone| {
            let surface = SolvedSurfaceGeometry::Cone(cone.surface_from_apex()?);
            Some((SurfaceGeometry::Solved(surface), cone.pos))
        });
    let spheres = b2::b2_spheres_with_refusals(bytes, records, refusal.as_deref_mut())
        .into_iter()
        .map(|sphere| (b2::b2_sphere_geometry(&sphere), sphere.pos));
    let tori = b2::b2_tori_with_refusals(bytes, records, refusal)
        .into_iter()
        .map(|torus| (b2::b2_torus_geometry(&torus), torus.pos));
    let mut exact =
        HashMap::<AnalyticKey, Option<(AnalyticScalars, SurfaceGeometry, usize)>>::new();
    for (surface, pos) in cylinders.chain(cones).chain(spheres).chain(tori) {
        let Some(stated) = AnalyticScalars::of(&surface) else {
            continue;
        };
        let Some(narrowed) = stated.narrowed() else {
            continue;
        };
        let known = exact
            .entry(narrowed.key())
            .or_insert_with(|| Some((stated, surface, pos)));
        if known
            .as_ref()
            .is_some_and(|(known, ..)| !known.agrees(&stated))
        {
            *known = None;
        }
    }
    let mut refined = HashMap::new();
    for (index, slot) in surfaces.iter_mut().enumerate() {
        let Some(surface) = slot else { continue };
        let Some(coarse) = AnalyticScalars::of(surface) else {
            continue;
        };
        if let Some(Some((_, geometry, pos))) = exact.get(&coarse.key()) {
            *surface = geometry.clone();
            refined.insert(index, *pos);
        }
    }
    refined
}

#[cfg(test)]
mod consolidated_analytic_refinement_tests {
    use super::refine_consolidated_analytic_surfaces;
    use crate::test_support::test_geometry::{cone_surface, cylinder_surface, sphere_surface};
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

    fn refinement_refuses_out_of_range_center(center: f64, coarse_center: f64) {
        let mut bytes = crate::test_support::test_b2::b2_sphere_stream();
        bytes[5..13].copy_from_slice(&center.to_le_bytes());
        let coarse = sphere_surface(
            Point3::new(coarse_center, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        );
        let records = crate::wire::records::consolidated_records(&bytes);
        let mut surfaces = [Some(coarse.clone())];
        assert!(
            refine_consolidated_analytic_surfaces(&bytes, &records, &mut surfaces, None).is_empty()
        );
        assert_eq!(surfaces, [Some(coarse)]);
    }

    #[test]
    fn analytic_refinement_refuses_positive_binary32_range_overflow() {
        let limit = f64::from(f32::MAX);
        refinement_refuses_out_of_range_center(limit.next_up(), limit);
    }

    #[test]
    fn sphere_refinement_requires_one_matching_consolidated_carrier() {
        let (mut bytes, exact_x, coarse_x) =
            with_binary64_center_x(crate::test_support::test_b2::b2_sphere_stream());
        let coarse = sphere_surface(
            Point3::new(coarse_x, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            5.0,
        );
        let mut unique = vec![Some(coarse.clone())];
        assert_eq!(
            refine_consolidated_analytic_surfaces(
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                &mut unique,
                None,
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

        // A second record of the same surface changes nothing.
        let one = bytes.clone();
        bytes.extend_from_slice(&one);
        let mut repeated = vec![Some(coarse.clone())];
        assert_eq!(
            refine_consolidated_analytic_surfaces(
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                &mut repeated,
                None,
            ),
            [(0, 0)].into()
        );
        assert_eq!(repeated, unique);

        // Another center with the same binary32 value is another surface.
        let mut other = one;
        other[5..13].copy_from_slice(&(exact_x + 1.0e-9).to_le_bytes());
        bytes.extend_from_slice(&other);
        let mut ambiguous = vec![Some(coarse.clone())];
        assert!(refine_consolidated_analytic_surfaces(
            &bytes,
            &crate::wire::records::consolidated_records(&bytes),
            &mut ambiguous,
            None,
        )
        .is_empty());
        assert_eq!(ambiguous, [Some(coarse)]);
    }

    #[test]
    fn a_cylinder_is_refined_whatever_the_direction_of_its_axis() {
        let turn = std::f64::consts::TAU * 2.0;
        let (sine, cosine) = 0.35_f64.sin_cos();
        let along_z = Vector3::new(0.0, 0.0, 1.0);
        let along_x = Vector3::new(1.0, 0.0, 0.0);
        // The zero mask of the record, the scalars that it does not omit, and a
        // direction across the axis for the standard surface.
        for (mask, frame, across) in [
            (0x19, [1.0, 0.0, 1.0], along_z),
            (0x19, [-1.0, 0.0, 1.0], along_z),
            (0x23, [1.0, cosine, sine], along_z),
            (0x0e, [-1.0, 0.0, 1.0], along_x),
            (0x0e, [-1.0, sine, cosine], along_x),
            (0x0e, [1.0, -sine, cosine], along_x),
        ] {
            let mut scalars = frame.to_vec();
            scalars.extend([2.0, 0.0, turn, -4.0, 5.0]);
            let bytes = crate::test_support::test_b2::b2_cylinder_record(
                [1.0, 2.0, 3.0],
                mask,
                &scalars,
                &[0x07],
            );
            let records = crate::wire::records::consolidated_records(&bytes);
            let exact = crate::families::b2::records::b2_cylinders_from_records(&bytes, &records)
                .next()
                .unwrap_or_else(|| panic!("no cylinder record for {mask:#04x} with {frame:?}"))
                .carrier
                .surface;
            let axis = *exact.frame().axis().as_raw();
            let narrow =
                |value| cadmpeg_core::convert::f32_from_f64(value).expect("fixture value fits f32");
            // The standard record states the axis by two binary32 components and
            // a sign.
            let coarse = super::axis_from_xy(narrow(axis.x), narrow(axis.y), axis.z)
                .expect("the standard axis");
            let mut surfaces = [Some(cylinder_surface(
                Point3::new(1.0, 2.0, 3.0),
                // A stored zero is a positive zero.
                Vector3::from(<[f64; 3]>::from(*coarse.as_raw()).map(|value| value + 0.0)),
                across,
                2.0,
            ))];
            assert_eq!(
                refine_consolidated_analytic_surfaces(&bytes, &records, &mut surfaces, None),
                [(0, 0)].into(),
                "zero mask {mask:#04x} with {frame:?}"
            );
            assert_eq!(
                surfaces,
                [Some(SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Cylinder(exact)
                ))]
            );
        }
    }

    #[test]
    fn two_cylinder_records_that_differ_by_rounding_are_one_cylinder() {
        let height = 204.742_192_348_499_3_f64;
        let turn = std::f64::consts::TAU * 2.0;
        let record = |height: f64, mask: u8, frame: &[f64]| {
            let mut scalars = frame.to_vec();
            scalars.extend([2.0, 0.0, turn, -4.0, 5.0]);
            crate::test_support::test_b2::b2_cylinder_record(
                [1.0, height, 3.0],
                mask,
                &scalars,
                &[0x07],
            )
        };
        let coarse_height =
            f64::from(cadmpeg_core::convert::f32_from_f64(height).expect("fixture value fits f32"));
        let coarse = Some(cylinder_surface(
            Point3::new(1.0, coarse_height, 3.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            2.0,
        ));
        let refined = |second: Vec<u8>| {
            let mut bytes = record(height, 0x19, &[1.0, 0.0, 1.0]);
            bytes.extend(second);
            let records = crate::wire::records::consolidated_records(&bytes);
            assert_eq!(
                crate::families::b2::records::b2_cylinders_from_records(&bytes, &records).count(),
                2
            );
            refine_consolidated_analytic_surfaces(&bytes, &records, &mut [coarse.clone()], None)
        };
        assert_eq!(
            refined(record(height.next_down(), 0x19, &[1.0, 0.0, 1.0])),
            [(0, 0)].into()
        );
        // The same cylinder with another reference direction has another chart.
        assert!(refined(record(height, 0x09, &[0.6, 0.8, -0.8, 0.6])).is_empty());
    }

    #[test]
    fn cylinder_and_cone_refinement_use_their_complete_exact_frames() {
        let mut bytes = crate::test_support::test_b2::b2_cylinder_stream();
        bytes.extend_from_slice(&crate::test_support::test_b2::b2_cone_stream());
        let half_angle = std::f64::consts::FRAC_PI_2 - 0.25;
        let apex_height = 3.0 - 4.0 * 0.25_f64.tan();
        let coarse = |value: f64| {
            f64::from(cadmpeg_core::convert::f32_from_f64(value).expect("fixture value fits f32"))
        };
        let mut surfaces = vec![
            Some(cylinder_surface(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                2.0,
            )),
            Some(cone_surface(
                Point3::new(1.0, 2.0, coarse(apex_height)),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                0.0,
                1.0,
                coarse(half_angle),
            )),
        ];
        assert_eq!(
            refine_consolidated_analytic_surfaces(
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                &mut surfaces,
                None,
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
            matches!(surfaces[1], Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)))
            if {
                cone_surface.half_angle().get() == half_angle
                    && cone_surface.origin().get() == Point3::new(1.0, 2.0, apex_height)
            })
        );
    }
}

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
        source_object: Some(source_object),
        ..Surface::new(id.clone(), geometry)
    });
    let map_id = id.clone();
    procedural_supports.insert(surface_object_id, map_id);
    Ok(id)
}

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
        return Ok(ProceduralSurfaceDefinition::Extrusion(definition.clone()));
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
                source_object: Some(cgm_source("curve", extrusion.directrix_object_id)?),
                ..Curve::new(directrix_id.clone(), curve)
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
                    source_object: Some(cgm_source("curve", source_object_id)?),
                    ..Curve::new(source_id.clone(), source_curve)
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
                source_object: Some(cgm_source("curve", extrusion.directrix_object_id)?),
                ..Curve::new(
                    directrix_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                )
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
        Some(parameter_range),
        direction.into(),
        None,
        None,
    );
    extrusion_definitions.insert(surface_object_id, definition.clone());
    Ok(ProceduralSurfaceDefinition::Extrusion(definition))
}

fn insert_agreeing<K: Eq + std::hash::Hash, V>(
    table: &mut HashMap<K, Option<V>>,
    key: K,
    value: V,
    agrees: impl FnOnce(&V, &V) -> bool,
) {
    match table.get_mut(&key) {
        Some(stored) => {
            if stored
                .as_ref()
                .is_some_and(|existing| !agrees(existing, &value))
            {
                *stored = None;
            }
        }
        None => {
            table.insert(key, Some(value));
        }
    }
}

fn standard_freeform_e5_carrier_ids(data: &[u8]) -> HashMap<u32, u32> {
    let mut face_surfaces = HashMap::<u32, Option<u32>>::new();
    for (face, surface) in crate::families::e5::graph::face_surface_references(data) {
        insert_agreeing(&mut face_surfaces, face, surface, PartialEq::eq);
    }

    let mut wrappers = HashMap::<u32, Option<u32>>::new();
    for wrapper in crate::families::e5::records::e5_surface_wrappers(data) {
        let surface = wrapper.underlying_surface();
        insert_agreeing(&mut wrappers, wrapper.record_id, surface, PartialEq::eq);
    }
    let record_classes = crate::families::e5::graph::unique_record_classes(data);
    let mut carriers = HashMap::new();
    for (face, surface) in face_surfaces {
        let Some(surface) = surface else {
            continue;
        };
        if let Some(Some(0xc9..=0xcc | 0xd2 | 0xd3 | 0xe7)) = record_classes.get(&surface) {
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
    ctx: &DecodeContext<'_>,
    records: &[StandardSurfaceRecord],
    data: &[u8],
    file_offset: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<HashMap<u32, (SurfaceGeometry, bool)>, CodecError> {
    let carrier_ids = standard_freeform_e5_carrier_ids(data);

    let mut surfaces = HashMap::<u32, Option<(SurfaceGeometry, bool)>>::new();
    for surface in crate::families::e5::records::e5_surfaces(ctx, data, file_offset, refusal)? {
        insert_agreeing(
            &mut surfaces,
            surface.record_id,
            (surface.geometry, surface.assumed_form),
            |existing, incoming| existing.0 == incoming.0,
        );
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

/// Join standard freeform faces to exact E5 class-`0xd2`/`0xd3` swept surfaces.
fn associate_standard_freeform_e5_swept_surfaces(
    ctx: &DecodeContext<'_>,
    records: &[StandardSurfaceRecord],
    data: &[u8],
    resolved_geometries: &HashMap<u32, SurfaceGeometry>,
    resolved_procedures: &HashMap<u32, StandardSurfaceProcedure>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<HashMap<u32, StandardSurfaceProcedure>, CodecError> {
    let unresolved_tags: HashSet<u32> = records
        .iter()
        .filter_map(|record| match record {
            StandardSurfaceRecord::Freeform { tag, .. }
                if !resolved_geometries.contains_key(tag)
                    && !resolved_procedures.contains_key(tag) =>
            {
                Some(*tag)
            }
            _ => None,
        })
        .collect();
    if unresolved_tags.is_empty() {
        return Ok(HashMap::new());
    }
    let carrier_ids = standard_freeform_e5_carrier_ids(data);
    if !unresolved_tags
        .iter()
        .any(|tag| carrier_ids.contains_key(tag))
    {
        return Ok(HashMap::new());
    }
    let swept = crate::families::e5::sweeps::e5_swept_surfaces(ctx, data, refusal)?;
    let by_id = cadmpeg_core::decode::unique_index(swept.into_iter().filter_map(|surface| {
        let procedure = surface.procedure?;
        procedure
            .offset_base
            .is_none()
            .then_some((surface.record_id, procedure))
    }));
    let mut associated = HashMap::new();
    for tag in unresolved_tags {
        let Some(&carrier_id) = carrier_ids.get(&tag) else {
            continue;
        };
        let Some(Some(procedure)) = by_id.get(&carrier_id) else {
            continue;
        };
        associated.insert(
            tag,
            StandardSurfaceProcedure::E5Swept {
                carrier_object_id: carrier_id,
                definition: Box::new(procedure.definition.clone()),
                directrix: procedure.directrix.clone(),
            },
        );
    }
    Ok(associated)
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
        insert_agreeing(&mut jets, jet.record_id, jet, PartialEq::eq);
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

fn merge_e5_freeform_geometries(
    geometries: &mut HashMap<u32, SurfaceGeometry>,
    e5_tags: &mut HashSet<u32>,
    assumed_tags: &mut HashSet<u32>,
    incoming: HashMap<u32, (SurfaceGeometry, bool)>,
) {
    for (tag, (geometry, assumed_form)) in incoming {
        match geometries.get(&tag) {
            Some(existing) if existing != &geometry => {
                if !assumed_form {
                    geometries.remove(&tag);
                    e5_tags.remove(&tag);
                    assumed_tags.remove(&tag);
                }
            }
            Some(_) => {}
            None => {
                geometries.insert(tag, geometry);
                e5_tags.insert(tag);
                if assumed_form {
                    assumed_tags.insert(tag);
                }
            }
        }
    }
}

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
    face_run: fbb::FbbFaceRun,
    spine: Vec<u8>,
    records: Vec<StandardSurfaceRecord>,
    supports: Vec<crate::families::standard::records::StandardCurveSupport>,
    edge_table_form: EdgeTableForm,
    vertex_roster: Option<Vec<u32>>,
    roster_assumed: bool,
}

fn standard_population_selections(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan<'_>,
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
    let capacity = pairs
        .rest
        .len()
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("standard population count overflows usize"))?;
    let mut vertex_counts = Vec::with_capacity(capacity);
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
    shared_freeform_pool: RefCell<Option<SharedFreeformPool>>,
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
            shared_freeform_pool: RefCell::new(None),
            owners: RefCell::new(None),
            logical_streams,
            object_streams: OnceCell::new(),
            carrier_tables: FileCarrierTables::default(),
            edge_tables: FileEdgeTables::default(),
        }
    }

    fn object_streams(
        &self,
        ctx: &DecodeContext<'_>,
        scan: &'a FamilyScan,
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
        ctx: &DecodeContext<'_>,
        data: &[u8],
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<(), cadmpeg_core::CodecError> {
        if self.a5_carriers.borrow().is_none() {
            let carriers = crate::families::a5a8::records::a5_surfaces_from_records(
                ctx,
                data,
                self.consolidated_records,
                crate::families::a5a8::records::A5SurfaceScope::Standard,
                refusal,
            )?;
            *self.a5_carriers.borrow_mut() = Some(carriers);
        }
        Ok(())
    }

    fn ensure_owners(&self, data: &[u8]) {
        if self.owners.borrow().is_none() {
            let owners =
                crate::families::consolidated::owner_closure::OwnerClosureIndex::with_sources(
                    data,
                    self.sources,
                    self.consolidated_records,
                    &self.journal,
                );
            *self.owners.borrow_mut() = Some(owners);
        }
    }
}

fn freeform_tag_surfaces(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan,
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
        associate_standard_freeform_e5_surfaces(ctx, records, e5_stream, &file_offset, refusal)?;
    let (mut e5_tags, mut assumed_tags) = (HashSet::new(), HashSet::new());
    merge_freeform_e5_surfaces(
        &mut surfaces,
        &mut e5_tags,
        &mut assumed_tags,
        carriers,
        refusal,
    );
    Ok(surfaces)
}

fn merge_freeform_e5_surfaces(
    surfaces: &mut HashMap<u32, SurfaceGeometry>,
    e5_tags: &mut HashSet<u32>,
    assumed_tags: &mut HashSet<u32>,
    carriers: HashMap<u32, (SurfaceGeometry, bool)>,
    refusal: &mut crate::nurbs::LaneRefusals,
) {
    merge_e5_freeform_geometries(surfaces, e5_tags, assumed_tags, carriers);
    if !assumed_tags.is_empty() {
        push_e5_nurbs_assumed(refusal, assumed_tags.len());
    }
}

fn push_e5_nurbs_assumed(refusal: &mut crate::nurbs::LaneRefusals, faces: usize) {
    refusal.push_counted(
        crate::loss::CatiaLossCode::GeometryE5NurbsFormAssumed,
        u64_from_index(faces),
        format!(
            "{faces} standard freeform face(s) use an E5 NURBS surface in an extended or short form; its stored knots and poles are used."
        ),
    );
}

pub(crate) fn try_decode_standard(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    if scan.brep.is_none() {
        return Ok(None);
    }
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
        let framed = scan.inventory_extents(ctx)?;
        crate::object_graph::surface_alias_tag_map(&scan.data, &scan.finjpl_segments, &framed)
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

fn merge_standard_population_outputs(
    ctx: &DecodeContext<'_>,
    merged: &mut FamilyOutput,
    outputs: Vec<FamilyOutput>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<usize, CodecError> {
    let mut attached_topology_count = merged
        .report
        .coverage
        .get("attached_standard_topology_count")
        .copied()
        .unwrap_or_default();
    let coverage_keys = [
        coverage::ATTEMPTED_STANDARD_TOPOLOGY_COUNT,
        coverage::STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT,
    ];
    let mut population_coverage = coverage_keys.map(|key| {
        (
            key,
            merged
                .report
                .coverage
                .get(key.as_str())
                .copied()
                .unwrap_or_default(),
        )
    });
    let mut shared_provenance_index = collect_shared_provenance_index(&merged.annotations);
    for (index, mut output) in outputs.into_iter().enumerate() {
        let ordinal = index
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("standard population index overflows usize"))?;
        let scope = format!("population-{ordinal}");
        let mut population = output.ir;
        let mut next_shared_index = shared_provenance_index.clone();
        let (remap, extra_retained) = prepare_population_shared_remap(
            &population,
            &output.annotations,
            &scope,
            &mut next_shared_index,
        );
        retain_standard_population_model(&mut population, &extra_retained);
        let population_index = u32::try_from(ordinal)
            .map_err(|_| CodecError::malformed("standard population index does not fit in u32"))?;
        output
            .face_families
            .rescope_standard_population(population_index, |id| rescope_standard_id(id, &scope))?;
        let mut rewriter = StandardPopulationMergeScope {
            scope: &scope,
            remap: &remap,
            ctx,
        };
        let mut staged_geometry = cadmpeg_ir::brep::Topology::default();
        let mut staged_model = cadmpeg_ir::document::Model::default();
        let rewritten = staged_geometry
            .extend_rewritten(population.geometry, &mut rewriter)
            .and_then(|()| staged_model.extend_rewritten(population.model, &mut rewriter))
            .map_err(CodecError::from);
        if readable(rewritten)?.is_none() {
            refusal.extend([CatiaLossCode::TopologyFbbRowsWithheld.note(
                "A standard population failed to merge and was withheld while other decoded populations were retained.",
            )]);
            continue;
        }
        if let Err(error) = merge_standard_population_annotations(
            &mut merged.annotations,
            output.annotations,
            &scope,
            &remap,
            &extra_retained,
        )? {
            refusal.push_annotation_collision(&error);
            refusal.extend([CatiaLossCode::TopologyFbbRowsWithheld.note(
                "A standard population hit an annotation collision during merge and was withheld while other decoded populations were retained.",
            )]);
            continue;
        }
        merged.ir.geometry.append(staged_geometry);
        merged.ir.model.append(staged_model);
        merged.admitted_model_entities = merged
            .admitted_model_entities
            .checked_add(output.admitted_model_entities)
            .ok_or_else(|| CodecError::malformed("admitted model entity count overflows usize"))?;
        merged.face_families.extend(output.face_families);
        attached_topology_count = attached_topology_count
            .checked_add(
                output
                    .report
                    .coverage
                    .get("attached_standard_topology_count")
                    .copied()
                    .unwrap_or_default(),
            )
            .ok_or_else(|| CodecError::malformed("attached topology count overflows usize"))?;
        for (key, total) in &mut population_coverage {
            *total = total
                .checked_add(
                    output
                        .report
                        .coverage
                        .get(key.as_str())
                        .copied()
                        .unwrap_or_default(),
                )
                .ok_or_else(|| {
                    CodecError::malformed("standard population coverage count overflows usize")
                })?;
        }
        if output.report.transfer.geometry_transferred() {
            merged.report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            );
        }
        merge_population_losses(&mut merged.report.losses, output.report.losses, &scope)?;
        for mut part in output.given_up {
            part.rename_released(ctx, |id| {
                remap
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| rescope_standard_id(id, &scope))
            })?;
            merged.given_up.push(part);
        }
        shared_provenance_index = next_shared_index;
    }
    for (key, value) in population_coverage {
        merged.report.coverage.record(key, value);
    }
    Ok(attached_topology_count)
}

pub(super) fn apply_edge_range(
    edge: &mut Edge,
    ordered: [f64; 2],
    need_swap: bool,
) -> Result<bool, CodecError> {
    let had_range = edge.param_range().is_some();
    edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), Some(ordered))
        .map_err(CodecError::malformed)?;
    if need_swap {
        if let Some(ends) = &mut edge.ends {
            std::mem::swap(&mut ends.start, &mut ends.end);
        }
    }
    Ok(had_range)
}

fn apply_and_annotate_edge_range(
    edge: &mut Edge,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    range: [f64; 2],
    need_swap: bool,
) -> Result<(), CodecError> {
    let had_range = apply_edge_range(edge, ordered_range(range), need_swap)?;
    if !had_range {
        annotations.derived(&edge.id, "carrier.param_range")?;
    }
    Ok(())
}

fn try_decode_standard_populations<'a>(
    ctx: &DecodeContext<'_>,
    scan: &'a FamilyScan,
    (first, rest): (&StandardPopulationSelection, &[StandardPopulationSelection]),
    refusal: &mut crate::nurbs::LaneRefusals,
    e5_jets: &[crate::families::e5::records::E5RollingBallJet],
    surface_alias_tags: &HashMap<u32, Option<u32>>,
    shared: &StandardSharedConsolidated<'a>,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    let mut decoded = Vec::new();
    for selection in std::iter::once(first).chain(rest.iter()) {
        if let Some(output) = try_decode_standard_population(
            ctx,
            scan,
            Some(selection),
            refusal,
            e5_jets,
            surface_alias_tags,
            shared,
        )? {
            decoded.push(output);
        } else {
            refusal.extend([CatiaLossCode::TopologyFbbRowsWithheld.note(
                "A damaged standard population was withheld while other decoded populations were retained.",
            )]);
        }
    }
    let mut outputs_iter = decoded.into_iter();
    let Some(mut merged) = outputs_iter.next() else {
        return Ok(None);
    };
    let outputs: Vec<_> = outputs_iter.collect();
    let population_count = 1_usize
        .checked_add(rest.len())
        .ok_or_else(|| CodecError::malformed("standard population count overflows usize"))?;
    let admitted_face_rows = std::iter::once(first)
        .chain(rest.iter())
        .try_fold(0_usize, |total, selection| {
            total.checked_add(selection.records.len())
        })
        .ok_or_else(|| CodecError::malformed("admitted face row count overflows usize"))?;
    let all_fbb_rows_admitted =
        population_count == scan.census.fbb_runs && admitted_face_rows == scan.census.fbb_face_rows;
    let withheld_face_rows = scan
        .census
        .fbb_face_rows
        .checked_sub(admitted_face_rows)
        .ok_or_else(|| CodecError::malformed("CATIA geometry report counts are inconsistent"))?;
    let attached_topology_count =
        merge_standard_population_outputs(ctx, &mut merged, outputs, refusal)?;
    let all_topologies_attached = attached_topology_count == population_count;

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
        withheld_face_rows,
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
                "{withheld_face_rows} candidate FBB face row(s) in {} marker group(s) were not admitted to the \
                 standard topology population; only {admitted_face_rows} row(s) have source-closed population \
                 bindings.",
                scan.census.fbb_runs,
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
    Ok(Some(merged))
}

fn try_decode_standard_population<'a>(
    ctx: &DecodeContext<'_>,
    scan: &'a FamilyScan,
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
    macro_rules! try_pass {
        ($value:expr) => {
            match crate::families::pass_or_limit($value, refusal, stringify!($value))? {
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
    let revolution_record_count = crate::families::b2::records::b2_revolutions_with_refusals(
        &scan.data,
        consolidated_records,
        Some(refusal),
    )
    .len();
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
    let refined_analytic_surfaces = refine_consolidated_analytic_surfaces(
        &scan.data,
        consolidated_records,
        &mut curved_surfaces,
        Some(refusal),
    );
    let mut plane_normals = standard_plane_normals_from_face_frames(&records, &face_frame_vectors);
    let mut inferred_plane_normals = HashSet::new();
    let journal_planes = crate::families::freeform::standard_carriers::recover_missing_plane_normals(
        &scan.data,
        sources,
        shared_journal,
        &shared.face_carriers,
        (brep, &records),
        (&mut plane_normals, &mut inferred_plane_normals),
        refusal,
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
    let e5_freeform_geometries = match associate_standard_freeform_e5_surfaces(ctx, &records, e5_stream, &file_offset, refusal) {
        Ok(geometries) => geometries,
        Err(error) => return Some(Err(error)),
    };
    let mut e5_freeform_tags = HashSet::new();
    let mut assumed_e5_tags = HashSet::new();
    merge_e5_freeform_geometries(
        &mut freeform_geometries,
        &mut e5_freeform_tags,
        &mut assumed_e5_tags,
        e5_freeform_geometries,
    );
    let mut freeform_procedural_surfaces = std::mem::take(&mut object_evidence.procedural_surfaces);
    let mut assumed_ball_tags = HashSet::new();
    add_e5_rolling_ball_procedures(
        &mut freeform_procedural_surfaces,
        &mut assumed_ball_tags,
        associate_standard_freeform_e5_rolling_ball_jets(&records, e5_stream, e5_jets),
        e5_jets,
    );
    let e5_swept_procedures = match associate_standard_freeform_e5_swept_surfaces(
        ctx,
        &records,
        e5_stream,
        &freeform_geometries,
        &freeform_procedural_surfaces,
        refusal,
    ) {
        Ok(procedures) => procedures,
        Err(error) => return Some(Err(error)),
    };
    freeform_procedural_surfaces.extend(e5_swept_procedures);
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
        scan.variant,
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
        push_e5_nurbs_assumed(refusal, assumed_e5_faces);
    }
    let assumed_ball_faces = faces_of(&assumed_ball_tags);
    if assumed_ball_faces > 0 {
        refusal.push_counted(
            crate::loss::CatiaLossCode::GeometryE5FormAssumed,
            u64_from_index(assumed_ball_faces),
            format!(
                "{assumed_ball_faces} standard freeform face(s) use an E5 rolling-ball record with maximal limits wider than its section or knots wider than its spine range; its stored stations are used."
            ),
        );
    }
    let mut surface_annotations = Vec::new();
    let mut face_bindings = Vec::new();
    let mut procedural_surface_plans = Vec::new();
    let mut decoded_plane_targets = HashSet::new();
    let mut plane_faces = 0_usize;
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
                surfaces.push(Surface { source_object: Some(admitted!(cgm_source( "carrier", *tag))), ..Surface::new(id.clone(), geometry) });
                if let Some(procedure) = freeform_procedural_surfaces.get(tag).cloned() {
                    procedural_surface_plans.push((i, id, *tag, procedure));
                }
                continue;
            }
        };
        if prefix.kind == AnalyticSurfaceKind::Plane
            && !decoded_plane_targets.insert(prefix.target)
        {
            continue;
        }
        let (decoded, plane_disagreed) = if prefix.kind == AnalyticSurfaceKind::Plane {
            let approx_plane = planes
                .get(&prefix.target)
                .and_then(crate::families::standard::records::decode_plane);
            let journal_plane = journal_planes.get(&prefix.target);
            let (selected, disagreement) =
                select_journal_or_trim_plane(approx_plane, journal_plane);
            if let Some((abs_axis_dot, offset)) = disagreement {
                refusal.extend([CatiaLossCode::GeometryUnresolvedCarriers.note(format!(
                    "Journal plane for face carrier {:x} disagreed with the trim plane (|axis dot|={abs_axis_dot:.6}, offset={offset:.6} mm); kept the trim plane.",
                    prefix.target,
                ))]);
            }
            (selected, disagreement.is_some())
        } else {
            (curved_surfaces[i].clone(), false)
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
                    && (plane_disagreed || inferred_plane_normals.contains(&prefix.target))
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
                surfaces.push(Surface { source_object: Some(admitted!(cgm_source("carrier", prefix.target))), ..Surface::new(id, geom) });
            }
            None => {
                if prefix.kind == AnalyticSurfaceKind::Plane {
                    plane_faces = admitted!(plane_faces
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("plane face count overflows usize")));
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
                surfaces.push(Surface { source_object: Some(admitted!(cgm_source("carrier", prefix.target))), ..Surface::new(id, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: Some(admitted!(UnknownId::mint(("catia:payload:unknown#brep-stream").to_owned()).map_err(cadmpeg_core::CodecError::malformed))),
                    })) });
            }
        }
    }

    let mut procedural_supports = HashMap::<u32, SurfaceId>::new();
    let mut extrusion_definitions = HashMap::new();
    let mut stated_directrices = HashSet::new();
    let mut emitted_e5_directrices = HashSet::new();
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
            | StandardSurfaceProcedure::Revolution(_)
            | StandardSurfaceProcedure::E5Swept { .. } => None,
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
                        admitted!(standard_extrusion_support_id(
                            &mut annotations,
                            &mut surfaces,
                            &mut procedural_supports,
                            support_object_id,
                            support,
                            &mut admission,
                        ))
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
                        surfaces.push(Surface { source_object: Some(admitted!(cgm_source("surface", support_object_id))), ..Surface::new(support_id.clone(), SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                                record: None,
                            })) });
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
                        let procedural =
                            ProceduralSurface::new(construction, definition, Some(record_bounds));
                        if surfaces.iter_mut()
                            .find(|surface| surface.id == support_id)
                            .is_some_and(|surface| surface.attach(&procedural).is_ok())
                        {
                            admitted!(admission.charge());
                            ir.geometry.procedural_surfaces.push(procedural);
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
                ir.geometry.curves.push(Curve::new(directrix_id.clone(), CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        revolution.directrix,
                    ))));
                (
                    "object_stream_b5_03_2d",
                    tag,
                    ProceduralSurfaceDefinition::Revolution(cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(directrix_id, (revolution.axis_origin, revolution.axis_direction), revolution.angular_interval, Some(revolution.angular_parameter_interval), Some(revolution.parameter_interval), false, None).ok()?),
                    Exactness::Derived,
                )
            }
            StandardSurfaceProcedure::E5Swept {
                carrier_object_id,
                definition,
                directrix,
            } => {
                if let Some((directrix_id, directrix_geometry)) = directrix {
                    if emitted_e5_directrices.insert(directrix_id.clone()) {
                        admitted!(annotate(
                            &mut annotations,
                            &directrix_id,
                            "e5_0d_03",
                            None,
                            "e5_swept_profile",
                            Exactness::ByteExact
                        ));
                        admitted!(admission.charge());
                        ir.geometry.curves.push(Curve::new(directrix_id, directrix_geometry));
                    }
                }
                ("e5_0d_03_swept", carrier_object_id, *definition, Exactness::ByteExact)
            }
        };
        let procedural = ProceduralSurface::new(procedural_id, definition, record_bounds);
        let attached = surfaces
            .iter_mut()
            .find(|candidate| candidate.id == surface)
            .is_some_and(|carrier| {
                if matches!(procedural.definition(), ProceduralSurfaceDefinition::RollingBallJet(_)) {
                    carrier.geometry =
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
                }
                carrier.attach(&procedural).is_ok()
            });
        admitted!(annotate(&mut annotations, &procedural.id, source, None, format_args!("face_object_id:{tag:08x}:result_carrier:{carrier:08x}"), exactness));
        if attached {
            admitted!(admission.charge());
            ir.geometry.procedural_surfaces.push(procedural);
        }
    }
    ir.geometry.surfaces = surfaces;
    let resolved_consolidated_revolutions =
        crate::families::b2::records::b2_resolved_revolutions_from_records(
            &scan.data,
            consolidated_records,
        );
    let resolved_revolution_count = resolved_consolidated_revolutions.len();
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
        ir.geometry.vertices.push(Vertex::new(vertex_id, point_id));
    }
    for (id, stream, offset, tag, exactness) in surface_annotations {
        admitted!(annotate(&mut annotations, &id, stream, u64_from_index(offset), tag, exactness));
    }
    let edge_supports = match standard_edge_count {
        Some(_) => curve_supports.as_slice(),
        None => &[],
    };
    let mut given_up = Vec::new();
    let mut given_up_faces: Vec<cadmpeg_ir::ids::FaceId> = Vec::new();
    let mut trial_failure = StandardTopologyFailure::InadmissibleNeutralModel;
    let attached = admitted!(try_topology(
        &mut admission,
        &mut ir,
        &mut annotations,
        &unknowns,
        |admission, trial, trial_annotations| {
            let faces_built = attach_standard_faces(
                ctx,
                trial,
                trial_annotations,
                &face_bindings,
                standard_spine,
                admission,
                &mut face_families,
            )?;
            if !faces_built {
                let run = match selection {
                    Some(selection) => Some(selection.face_run),
                    None => fbb::selected_standard_run(ctx, default_spine)?,
                };
                if let Some(run) = run {
                    given_up = fbb::give_up_face_rows(
                        ctx,
                        default_spine,
                        run.rows(),
                        "the decode builds no face for the face rows of the run the population takes",
                    )?;
                }
            }
            let topology = attach_standard_topology(ctx, StandardTopologyInputs {
                ir: &mut *trial,
                annotations: &mut *trial_annotations,
                bindings: &face_bindings,
                face_bounds: &face_bounds,
                spine: standard_spine,
                brep,
                supports: edge_supports,
                native_edge_supports: &object_evidence.edge_supports,
                limit_curves: &object_streams.limit_curves,
                tables: scan.visualization_tables(),
                refusal,
                admission,
            });
            given_up_faces = trial
                .geometry
                .faces
                .iter()
                .map(|face| face.id.clone())
                .collect();
            match topology {
                Ok(topology) => {
                    edge_geometry::state_edge_curve_misses(ctx, trial, trial_annotations, refusal)?;
                    Ok(Some(topology))
                }
                Err(StandardTopologyError::Semantic(failure)) => {
                    trial_failure = failure;
                    Ok(None)
                }
                Err(StandardTopologyError::Codec(error)) => Err(error),
            }
        },
    ));
    let topology_failure = attached.is_none().then_some(trial_failure);
    let topology_attached = topology_failure.is_none();
    let attached = attached.unwrap_or_default();
    if !topology_attached {
        face_families.clear();
        let fallback_result = (|| -> Result<(), cadmpeg_core::CodecError> {
            attach_standard_circles(
                &mut ir, &mut annotations, &face_bindings, &curve_supports, &mut admission,
            )?;
            attach_standard_lines(
                &mut ir, &mut annotations, &face_bindings, &curve_supports, &mut admission,
            )?;
            edge_geometry::attach_free_vertices(&mut ir, &mut annotations, &mut admission)
        })();
        try_pass!(fallback_result);
    }
    let (bound_revolution_face_surface_count, resolved_revolution_seam_curve_count) =
        try_pass!(bind_consolidated_revolution_faces_and_seams(
            ctx,
            &mut ir,
            &mut annotations,
            &consolidated_revolutions,
        ));
    try_pass!(shared.ensure_a5_carriers(ctx, &scan.data, refusal));
    let a5_carriers_ref = shared.a5_carriers.borrow();
    let a5_carriers = a5_carriers_ref.as_deref().unwrap_or(&[]);
    let built_pool = if shared.shared_freeform_pool.borrow().is_none() {
        Some(try_pass!(append_shared_freeform_pools(
            &mut ir,
            &mut annotations,
            crate::families::freeform::FreeformSurfacePoolSource {
                data: &scan.data,
                sources,
                predecoded_a5: Some(a5_carriers),
            },
            consolidated_records,
            refusal,
            &mut admission,
        )))
    } else {
        None
    };
    let shared_pool_ref = shared.shared_freeform_pool.borrow();
    let active_pool = built_pool.as_ref().or(shared_pool_ref.as_ref())?;
    let mut consolidated_curve_bindings = try_pass!(append_resolved_consolidated_surface_curves(
        &mut ir,
        &mut annotations,
        &scan.data,
        consolidated_records,
        active_pool.as_pool(surface_alias_tags, &scan.edge_blocks),
        refusal,
        &mut admission,
    ));
    drop(shared_pool_ref);
    let stated_bounds = StatedBounds {
        families: &face_families,
        of_rows: &face_bounds,
    };
    let owner_binding_budget =
        cadmpeg_core::decode::WorkBudget::new(MAX_BINDING_OPERATIONS);
    let add_count = |total: &mut usize, delta: usize| -> Result<(), CodecError> {
        *total = total.checked_add(delta).ok_or_else(|| {
            CodecError::malformed("standard curve binding count overflows usize")
        })?;
        Ok(())
    };
    let a5_bound = try_pass!(bind_standard_a5_owner_surfaces(
        ctx,
        &mut ir,
        &mut annotations,
        StandardConsolidatedSource {
            data: &scan.data,
            records: consolidated_records,
        },
        &stated_bounds,
        &owner_binding_budget,
        a5_carriers,
    ));
    admitted!(add_count(
        &mut consolidated_curve_bindings.standard_face_surfaces,
        a5_bound,
    ));
    let journal_bound =
        try_pass!(crate::families::freeform::standard_carriers::bind_journal_standard_surfaces(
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
        ));
    admitted!(add_count(
        &mut consolidated_curve_bindings.standard_face_surfaces,
        journal_bound,
    ));
    let counted_bound = try_pass!(counted_owner::bind_counted_owner_surfaces(
        ctx,
        &mut ir,
        &mut annotations,
        StandardConsolidatedSource {
            data: &scan.data,
            records: consolidated_records,
        },
        &stated_bounds,
        &owner_binding_budget,
        (a5_carriers, refusal),
    ));
    admitted!(add_count(
        &mut consolidated_curve_bindings.standard_face_surfaces,
        counted_bound,
    ));
    let owner_binding_exhausted = owner_binding_budget.exhausted();
    let withheld_spline_surfaces =
        disjoint_splines::withhold_disjoint_spline_surfaces(&mut ir, &stated_bounds);
    shared.ensure_owners(&scan.data);
    let shared_owners_ref = shared.owners.borrow();
    let shared_owners = shared_owners_ref.as_ref()?;
    let weighted = try_pass!(crate::families::freeform::weighted_edges::attach_with_journal(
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
    ));
    let places = Places::new(&ir);
    if let Err(error) = planar_domains::repair(ctx, &mut ir, &places, refusal) {
        return Some(Err(error));
    }
    if let Err(error) = edge_geometry::cylindrical_arcs::repair_ir_revolution_winding(
        ctx,
        &mut ir,
        &places,
        &stated_bounds,
        &attached.sampled_edges,
        &mut annotations,
        refusal,
    ) {
        return Some(Err(error));
    }
    admitted!(add_count(
        &mut consolidated_curve_bindings.standard_edges,
        weighted.edges,
    ));
    admitted!(add_count(
        &mut consolidated_curve_bindings.standard_face_pcurves,
        weighted.pcurves,
    ));
    let source_jet_pcurves =
        try_pass!(crate::families::freeform::owner_pcurves::attach_in_sources_with_journal(
            &mut ir,
            &mut annotations,
            &crate::families::freeform::owner_pcurves::OwnerPcurvesSource {
                data: &scan.data,
                sources,
                records: consolidated_records,
                journal: shared_journal,
                owners: shared_owners,
                edge_tables: &shared.edge_tables,
            },
            refusal,
            &mut admission,
        ));
    crate::families::spline_record::report_unreferenced_refusals(
        &scan.data,
        sources,
        consolidated_records,
        crate::wire::records::ConsolidatedFamily::B,
        refusal,
    );
    admitted!(add_count(
        &mut consolidated_curve_bindings.standard_face_pcurves,
        source_jet_pcurves.pcurves,
    ));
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
                        .or_insert((0_usize, true));
                    entry.0 = admitted!(entry
                        .0
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("sphere coedge count overflows usize")));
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
        report.losses.extend(give_up_faces(
            given_up_faces,
            CatiaLossCode::TopologyBoundaryGraphNotEmitted,
            failure.message(),
        ));
    }
    note_owner_binding_budget_exhausted(&mut report, owner_binding_exhausted);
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
            "{} source-owned analytic pcurve use(s) lacked a complete A20/A25 boundary binding",
            source_jet_pcurves.unresolved_source_uses,
        )));
    }
    if source_jet_pcurves.unresolved_existing_uses != 0 {
        report.losses.push(CatiaLossCode::GeometryPcurveSourceUseUntransferred.note(format!(
            "{} source-owned analytic pcurve use(s) retained their existing coedge bindings",
            source_jet_pcurves.unresolved_existing_uses,
        )));
    }
    if source_jet_pcurves.unresolved_identity_collisions != 0 {
        report.losses.push(CatiaLossCode::SourceAnnotationCollision.note(format!(
            "{} source-owned analytic pcurve identity collision(s) were withheld",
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
    if let Some(pool) = built_pool {
        *shared.shared_freeform_pool.borrow_mut() = Some(pool);
    }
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

// resource-cap: MAX_BINDING_OPERATIONS = 4
const MAX_BINDING_OPERATIONS: usize = 1_000_000;

#[derive(Clone, PartialEq)]
struct StandardEdgeSupport {
    surface_object_ids: [u32; 2],
    carriers: [crate::families::b5::transfer::ResolvedPcurveSurface; 2],
    charts: [ArcChart; 2],
    pcurves: [PcurveGeometry; 2],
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
        parameter_bounds: [cadmpeg_ir::scalar::IncreasingParameterInterval; 2],
    },
    Extrusion(Box<crate::families::b5::transfer::ResolvedExtrusionSurface>),
    Revolution(Box<crate::families::b5::transfer::ResolvedRevolutionSurface>),
    E5Swept {
        carrier_object_id: u32,
        definition: Box<ProceduralSurfaceDefinition>,
        directrix: Option<(CurveId, CurveGeometry)>,
    },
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
            | StandardSurfaceProcedure::Revolution(_)
            | StandardSurfaceProcedure::E5Swept { .. } => true,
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
            crate::families::a5a8::records::object_stream_pcurves(stream, frames.iter().copied())
        };
        for pcurve in stored_pcurves
            .into_iter()
            .filter(|pcurve| requested_pcurves.contains(&pcurve.object_id))
        {
            insert_agreeing(
                &mut pcurves,
                pcurve.object_id,
                pcurve,
                |existing, incoming| {
                    existing.support_id == incoming.support_id
                        && existing.sites == incoming.sites
                        && existing.range == incoming.range
                },
            );
        }
        for (edge, references) in edge_pcurves {
            let sides = references.map(|reference| -> Result<_, cadmpeg_core::CodecError> {
                let (Some(pcurve), Some(graph)) = (
                    pcurves.get(&reference).and_then(Option::as_ref),
                    targeted_graph.as_ref(),
                ) else {
                    return Ok(None);
                };
                crate::families::b5::transfer::resolved_object_stream_pcurve(
                    ctx, pcurve, graph, refusal,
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

            insert_agreeing(&mut edge_support_candidates, edge, evidence, PartialEq::eq);
        }
        let scope = crate::families::b5::graph::B5GraphScope::TopologyCarriers;
        let Some(graph) =
            crate::families::b5::graph::parse_from_frames(ctx, stream, frames, scope, refusal)?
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
    let surface_indices = edge_geometry::surface_index_map(ir);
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
        ir.geometry.faces.push(Face::new(
            face_id,
            shell_id.clone(),
            surface.clone(),
            if *forward {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            loops,
        ));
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
    families.record_standard_body(body_id.clone(), 0);
    ir.geometry
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Sheet));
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
    for (degree, next_degree, count) in [
        (0_usize, 1_usize, 5_usize),
        (1, 2, 4),
        (2, 3, 3),
        (3, 4, 2),
        (4, 5, 1),
    ] {
        for (index, next_index) in (0_usize..count).zip(1_usize..6) {
            levels[next_degree][index] = Point3::new(
                levels[degree][index]
                    .x
                    .midpoint(levels[degree][next_index].x),
                levels[degree][index]
                    .y
                    .midpoint(levels[degree][next_index].y),
                levels[degree][index]
                    .z
                    .midpoint(levels[degree][next_index].z),
            );
        }
    }
    levels
}

fn split_bezier_half(control: BezierSpan) -> (BezierSpan, BezierSpan) {
    let levels = bezier_levels(control);
    let left = std::array::from_fn(|index| levels[index][0]);
    let right_levels = [5_usize, 4, 3, 2, 1, 0];
    let right = std::array::from_fn(|index| levels[right_levels[index]][index]);
    (left, right)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SearchBounded;

// resource-cap: MAX_BEZIER_SEARCH_NODES = 4
const MAX_BEZIER_SEARCH_NODES: usize = 1 << 16;

type ControlBox = [(f64, f64); 3];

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

fn collect_bezier_point_parameters(
    control: BezierSpan,
    range: [f64; 2],
    point: Point3,
    tolerance: f64,
    parameter_tolerance: f64,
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
    let mut visited = 0_usize;
    let within = |best_t: f64, t: f64| (t * 0.5 - best_t * 0.5).abs() <= parameter_tolerance * 0.5;
    let inside_best = |best: (f64, f64), span: [f64; 2]| {
        best.1 <= tolerance && within(best.0, span[0]) && within(best.0, span[1])
    };
    while let Some((Reverse(lower_bits), node_index)) = queue.pop() {
        visited = visited.checked_add(1).ok_or(SearchBounded)?;
        if visited > MAX_BEZIER_SEARCH_NODES {
            return Err(SearchBounded);
        }
        let lower = f64::from_bits(lower_bits);
        let node = &nodes[node_index];
        if lower > tolerance || (inside_best(best, node.range) && lower > best.1) {
            continue;
        }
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
        let depth = node.depth.checked_add(1).ok_or(SearchBounded)?;
        for (control, range) in [
            (left, [node.range[0], middle]),
            (right, [middle, node.range[1]]),
        ] {
            let lower = lower_bound(&control);
            if lower > tolerance || (inside_best(best, range) && lower > best.1) {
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

struct LimitCurvePointSearch {
    spans: Vec<(BezierSpan, [f64; 2], ControlBox)>,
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
        let chunks = points.chunks_exact(6);
        let span_count = chunks.len();
        let expected_knots = span_count.checked_add(1)?.checked_mul(6)?;
        if span_count == 0
            || !chunks.remainder().is_empty()
            || curve.knots().len() != expected_knots
            || curve.degree() != 5
        {
            return None;
        }
        let domain = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(curve)?;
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
        for (span, control_points) in chunks.enumerate() {
            let control: BezierSpan = std::array::from_fn(|index| control_points[index].get());
            let span_bounds = control_box(&control);
            for (all, one) in bounds.iter_mut().zip(span_bounds) {
                *all = (all.0.min(one.0), all.1.max(one.1));
            }
            let knot_start = span.checked_mul(6)?;
            let knot_end = span.checked_add(1)?.checked_mul(6)?;
            spans.push((
                control,
                [curve.knots()[knot_start], curve.knots()[knot_end]],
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
                self.parameter_tolerance,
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
    let mut curve_points = Vec::new();

    for (curve_index, curve) in curves.iter().enumerate() {
        let mut row = Vec::new();
        let Some(search) =
            LimitCurvePointSearch::new(curve, crate::families::ENDPOINT_MATCH_TOLERANCE_MM)
        else {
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

#[derive(Default)]
struct AttachedTopology {
    bound_limit_curves: usize,
    sampled_edges: BTreeSet<EdgeId>,
}

fn select_journal_or_trim_plane(
    approx_plane: Option<SurfaceGeometry>,
    journal_plane: Option<&cadmpeg_ir::geometry::analytic::PlaneSurface>,
) -> (Option<SurfaceGeometry>, Option<(f64, f64)>) {
    let Some(jp) = journal_plane else {
        return (approx_plane, None);
    };
    let Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(ref approx))) = approx_plane
    else {
        return (
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(*jp))),
            None,
        );
    };
    let jp_axis = *jp.frame().axis().as_raw();
    let approx_axis = *approx.frame().axis().as_raw();
    let axis_dot = jp_axis.dot(approx_axis);
    let offset = jp
        .origin()
        .get()
        .vector_from(approx.origin().get())
        .dot(approx_axis)
        .abs();
    if axis_dot.abs() < PLANE_AXIS_PARALLEL_MIN_COSINE || offset > PLANE_OFFSET_AGREEMENT_MM {
        return (approx_plane, Some((axis_dot.abs(), offset)));
    }
    let aligned = if axis_dot < 0.0 {
        let u = *jp.frame().reference().as_raw();
        let v = jp_axis.cross(u);
        let neg_v = cadmpeg_ir::scalar::UnitVector3::new(Vector3::new(-v.x, -v.y, -v.z));
        neg_v
            .and_then(|nv| {
                cadmpeg_ir::scalar::OrthonormalFrame3::completing(*jp.frame().reference(), nv)
            })
            .map_or(*jp, |frame| {
                cadmpeg_ir::geometry::analytic::PlaneSurface::new(jp.origin(), frame)
            })
    } else {
        *jp
    };
    (
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            aligned,
        ))),
        None,
    )
}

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
    let surface_indices = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .map(|(index, surface)| (surface.id.clone(), index))
        .collect::<HashMap<_, _>>();
    let whole = bindings
        .iter()
        .map(|(id, _, _)| {
            surface_indices
                .get(id)
                .and_then(|&index| ir.geometry.surfaces.get(index))
                .and_then(|surface| surface.geometry.solved())
                .is_some_and(SolvedSurfaceGeometry::sphere_or_torus)
        })
        .collect::<Vec<_>>();
    if supports.is_empty() && !whole.iter().any(|&w| w) {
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
    }) = StoredBoundaries::read(ctx, tables, spine, &owners, &whole)
        .map_err(StandardTopologyError::Codec)?
    else {
        return Err(StandardTopologyFailure::NoTopologySolution.into());
    };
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
            &topology.face_components(),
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
    let sampled_edges = crate::families::pass_or_limit(
        emit_standard_topology(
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
        ),
        refusal,
        "standard topology emission",
    )
    .transpose()
    .map_err(StandardTopologyError::Codec)?
    .ok_or(StandardTopologyError::Semantic(
        StandardTopologyFailure::InadmissibleNeutralModel,
    ))?;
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

fn topology_covers_model(ir: &CadIr, topology: &StandardTopology) -> bool {
    topology.faces().len() == ir.geometry.faces.len()
        && topology.vertex_points().iter().copied().eq(ir
            .geometry
            .points
            .iter()
            .map(Point::position))
}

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

fn standard_id<T>(
    kind: &'static str,
    key: std::fmt::Arguments<'_>,
    mint: impl FnOnce(String) -> Result<T, cadmpeg_ir::ids::IdentityError>,
) -> Result<T, CodecError> {
    crate::ids::scoped_id("standard", kind, key, mint)
}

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
    Ok(crate::families::standard::decode::classify_surface_boundaries(surface, &rows, refusal))
}

struct EmitStandardTopologyInputs<'a, 'entities, 'budget, Storage> {
    ir: &'a mut CadIr,
    annotations: &'a mut AnnotationBuilder<Storage>,
    bindings: &'a [(SurfaceId, bool, usize)],
    brep: &'a [u8],
    face_bounds: &'a [Option<crate::families::standard::records::StandardFaceBounds>],
    surface_indices: &'a HashMap<SurfaceId, usize>,
    supports: &'a [crate::families::standard::records::StandardCurveSupport],
    topology: &'a StandardTopology,
    edge_samples: &'a [Option<Vec<Point3>>],
    native_edge_supports: &'a [Option<&'a StandardEdgeSupport>],
    limit_curve_bindings: &'a [Option<StandardLimitCurveBinding>],
    limit_curves: &'a [NurbsCurve],
    refusal: &'a mut crate::nurbs::LaneRefusals,
    admission: &'a mut FamilyEntityAdmission<'entities, 'budget>,
}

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
        'pair_loop: for (i, left_circle) in circles.iter().enumerate() {
            let Some(next_i) = i.checked_add(1) else {
                continue;
            };
            for right_circle in &circles[next_i..] {
                let &IncidentCircle {
                    center: c1,
                    radius: r1,
                    faces: f1,
                    other_end: other1,
                } = left_circle;
                let &IncidentCircle {
                    center: c2,
                    radius: r2,
                    faces: f2,
                    other_end: other2,
                } = right_circle;
                if c1.distance(c2) <= 1.0e-4 {
                    continue;
                }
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
                let dist = (c2_2d[0] - c1_2d[0]).hypot(c2_2d[1] - c1_2d[1]);
                if !dist.is_finite() || dist <= MIN_CIRCLE_CENTER_SEPARATION_MM {
                    continue;
                }
                let [first, second] = [c1_2d, c2_2d].map(|[u, v]| Point2::new(u, v));
                let crossings = circle_intersections(first, r1, second, r2).unwrap_or_default();
                let touch = crossings
                    .iter()
                    .all(Option::is_none)
                    .then(|| circle_touch(first, r1, second, r2, TANGENCY_SLOP_MM))
                    .flatten();
                let candidates_2d = crossings
                    .into_iter()
                    .chain([touch])
                    .flatten()
                    .map(|point| {
                        let Point2 { u, v } = point.get();
                        [u, v]
                    })
                    .collect::<Vec<_>>();
                let is_shallow_tangency = crossings.iter().all(Option::is_some)
                    && ((r1 + r2 - dist) <= SHALLOW_TANGENCY_OVERLAP_MM
                        || (dist - (r1 - r2).abs()) <= SHALLOW_TANGENCY_OVERLAP_MM);
                let (cand_2d, max_snap) = if is_shallow_tangency {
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
                            let surface = match &surface.geometry {
                                SurfaceGeometry::Solved(
                                    plane @ SolvedSurfaceGeometry::Plane(_),
                                ) => plane,
                                SurfaceGeometry::Solved(
                                    cylinder @ SolvedSurfaceGeometry::Cylinder(_),
                                ) if snap_dist > MAX_F32_SNAP_MM => cylinder,
                                _ => continue,
                            };
                            if surface
                                .signed_distance(p_new)
                                .zip(surface.signed_distance(p_old))
                                .is_some_and(|(new, old)| {
                                    new.abs() > old.abs() + MAX_OTHER_DEGRADATION_MM
                                })
                            {
                                ok = false;
                                break;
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
                moved_count = moved_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("refined vertex count overflows usize"))?;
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
    let mut procedures = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);
    let mut native_surfaces = edge_geometry::NativeSurfaceIndex::new(&ir.geometry.surfaces);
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
            &mut native_surfaces,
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
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                standard_id("v", format_args!("{start_point}"), VertexId::mint)?,
                standard_id("v", format_args!("{end_point}"), VertexId::mint)?,
            )),
            ..Edge::new(
                id,
                cadmpeg_ir::topology::EdgeCarrier::new(curve, param_range)
                    .map_err(cadmpeg_core::CodecError::malformed)?,
            )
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
            let edge = &mut ir.geometry.edges[row];
            if edge.param_range().is_some() {
                edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(edge.curve().cloned(), None)
                    .map_err(CodecError::malformed)?;
            }
            continue;
        };
        if let Some(gap) = arc.bounds_excess {
            refusal.push_circle_branch_bounds_inferred(supports[row].pos, gap);
        }
        if arc.antipodal_inferred {
            refusal.push_antipodal_semicircle_inferred(supports[row].pos);
        }
        let want_reversed = arc.range[0] > arc.range[1];
        apply_and_annotate_edge_range(
            &mut ir.geometry.edges[row],
            annotations,
            arc.range,
            want_reversed != edge_reversed[row],
        )?;
        edge_reversed[row] = want_reversed;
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
        let decreasing = fallback.range[0] > fallback.range[1];
        apply_and_annotate_edge_range(
            &mut ir.geometry.edges[row],
            annotations,
            fallback.range,
            decreasing,
        )?;
        if decreasing {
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
    let first_coedge = ir.geometry.coedges.len();
    let mut used_edges = ctx.alloc_filled(
        ir.geometry.edges.len(),
        false,
        "catia_standard_used_edge_rows",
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
            let coedges = (0..boundary.coedges().len())
                .map(|ordinal| {
                    standard_id(
                        "coedge",
                        format_args!("{face_index}:{loop_index}:{ordinal}"),
                        CoedgeId::mint,
                    )
                })
                .collect::<Result<_, _>>()?;
            let ring = cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new())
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
                                cadmpeg_ir::scalar::FiniteVector::new(range)
                                    .ok_or(cadmpeg_ir::geometry::pcurve::PcurveMetadata::NON_FINITE_PARAMETER_RANGE)
                                    .map_err(cadmpeg_core::CodecError::malformed)?,
                            ),
                            fit_tolerance,
                        ),
                    });
                    Ok((id, range))
                })
                .transpose()?;
                used_edges[edge_use.edge_row] = true;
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
                    .map(|(pcurve, range)| PcurveUse::over(pcurve, range, edge_use.reversed))
                    .transpose()
                    .map_err(cadmpeg_core::CodecError::malformed)?;
                let pcurves: Vec<_> = pcurve_use.into_iter().collect();
                admission.charge()?;
                ir.geometry.coedges.push(Coedge {
                    pcurves,
                    ..Coedge::new(
                        id,
                        loop_id.clone(),
                        standard_id("edge", format_args!("{}", edge_use.edge_row), EdgeId::mint)?,
                        coedge_ids[coedge_index].clone(),
                        if edge_use.reversed ^ edge_reversed[edge_use.edge_row] {
                            Sense::Reversed
                        } else {
                            Sense::Forward
                        },
                    )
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
    for (row, used) in used_edges.iter().enumerate() {
        for vertex in edge_vertices[row] {
            used_vertices[vertex] = true;
        }
        if !used {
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
    radial_rings::link(&mut ir.geometry.coedges[first_coedge..]);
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

fn standard_native_support_endpoint_pair(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    support: &StandardEdgeSupport,
    points: &[Point],
    ends: [usize; 2],
) -> Result<Option<[usize; 2]>, cadmpeg_core::decode::ResourceLimit> {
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
                point.position().get().distance_squared(expected).sqrt()
                    <= crate::families::ENDPOINT_MATCH_TOLERANCE_MM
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

pub(super) fn standard_native_support_edge_ids(
    supports: &[crate::families::standard::records::StandardCurveSupport],
    native_support_ids: &HashSet<u32>,
) -> Vec<Option<u32>> {
    let exact_rows = cadmpeg_core::decode::unique_keys(
        supports
            .iter()
            .map(|support| support.tag)
            .filter(|tag| native_support_ids.contains(tag)),
    );

    let mut ids = Vec::new();

    ids.extend(
        supports
            .iter()
            .map(|support| exact_rows.contains(&support.tag).then_some(support.tag)),
    );
    ids
}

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
        insert_agreeing(&mut candidates, prefix.target, normal, PartialEq::eq);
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

/// Whether `point` lies on `surface` within the membership tolerance, or within
/// the rounding of coordinates that no longer resolve it.
fn point_on_nurbs_surface(
    ctx: &DecodeContext<'_>,
    point: Point3,
    surface: &NurbsSurface,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    point_on_nurbs_surface_in_box(ctx, point, surface, PoleBox::of_surface(surface))
}

fn point_on_nurbs_surface_in_box(
    ctx: &DecodeContext<'_>,
    point: Point3,
    surface: &NurbsSurface,
    bounds: Option<PoleBox>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let reach = NURBS_SURFACE_MEMBERSHIP_TOLERANCE.max(rounding_at(point, 1.0));
    if bounds.is_some_and(|bounds| bounds.excludes(point, reach)) {
        return Ok(false);
    }
    let mut parameters = surface.nearest_pole_parameters(point);
    on_nurbs_surface(ctx, surface, point, reach, &mut parameters)
}

fn note_owner_binding_budget_exhausted(
    report: &mut cadmpeg_ir::codec::DecodeBody,
    exhausted: bool,
) {
    if exhausted {
        report.losses.push(CatiaLossCode::TopologyFaceBoundaryUnstated.note(format!(
            "Owner-to-face surface binding reached MAX_BINDING_OPERATIONS ({MAX_BINDING_OPERATIONS}); remaining unknown faces stay unbound."
        )));
    }
}

fn invariant_face_carrier_bindings(
    face_edges: &[Vec<(usize, Vec<usize>)>],
    owner_count: usize,
    budget: &WorkBudget,
) -> Option<Vec<Option<usize>>> {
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
    let choices = |face: usize| normalized[face].keys().copied();
    let matching = complete_within(normalized.len(), choices, || {
        budget.charge().then_some(()).ok_or(BudgetExhausted)
    });
    let Ok(Some(matching)) = matching else {
        return None;
    };
    let possible = matching.possible(choices);
    let mut bindings = Vec::new();
    for (owners, labels) in possible.iter().zip(&normalized) {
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
    Some(bindings)
}

fn owner_matches_a5_carrier(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    tail: &crate::families::owner_numeric_tail::CatiaOwnerNumericTail,
    surface: &NurbsSurface,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(domain) = nurbs_surface_parameter_domain(surface) else {
        return Ok(false);
    };
    let axis_slack = |axis: usize| {
        let scale = domain[axis][0].abs().max(domain[axis][1].abs()).max(1.0);
        counted_owner::CHART_PARAMETER_TOLERANCE * scale
    };
    if (0..2).any(|axis| {
        let slack = axis_slack(axis);
        tail.lower()[axis] < domain[axis][0] - slack || tail.upper()[axis] > domain[axis][1] + slack
    }) {
        return Ok(false);
    }
    let clamp = |axis: usize, value: f64| value.clamp(domain[axis][0], domain[axis][1]);
    for u in [clamp(0, tail.lower()[0]), clamp(0, tail.upper()[0])] {
        for v in [clamp(1, tail.lower()[1]), clamp(1, tail.upper()[1])] {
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
    face_bounds: &StatedBounds<'_>,
    budget: &WorkBudget,
    carriers: &[crate::families::a5a8::records::FreeformSurface],
) -> Result<usize, cadmpeg_core::CodecError> {
    let StandardConsolidatedSource { data, records } = source;
    if carriers.is_empty() || !has_unknown_surface(ir) {
        return Ok(0);
    }
    let mut owners = Vec::new();
    for owner in crate::families::b2::records::b2_owner_packets_from_records(data, records) {
        let Some(bounds) = owner_face_box(owner.reference_encoding, &owner.numeric_tail) else {
            continue;
        };
        let mut admitted = Vec::new();
        for (carrier, value) in carriers.iter().enumerate() {
            if owner_matches_a5_carrier(ctx, &owner.numeric_tail, &value.geometry)? {
                admitted.push(carrier);
            }
        }
        owners.push(CarrierOwner {
            bounds,
            carriers: admitted,
        });
    }
    bind_owned_carriers(ctx, ir, annotations, face_bounds, &owners, carriers, budget)
}

fn owner_face_box(
    encoding: crate::families::b2::records::B2OwnerReferenceEncoding,
    tail: &crate::families::owner_numeric_tail::CatiaOwnerNumericTail,
) -> Option<[[f32; 2]; 3]> {
    (encoding == crate::families::b2::records::B2OwnerReferenceEncoding::AllCompact)
        .then(|| tail.bounds())
}

fn has_unknown_surface(ir: &CadIr) -> bool {
    ir.geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        )
    })
}

pub(crate) fn classify_surface_boundaries(
    surface: &SurfaceGeometry,
    rows: &[(LoopId, Vec<Point3>)],
    refusal: &mut LaneRefusals,
) -> FaceLoops {
    let boundaries = rows.iter().map(|(_, points)| points).collect::<Vec<_>>();
    let outer = outer_boundary(surface, &boundaries);
    let mut ids = rows.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    match outer {
        OuterBoundary::At(outer) => {
            let outer = ids.remove(outer);
            return FaceLoops::classified(outer, ids);
        }
        OuterBoundary::Bounded(points) => {
            if let Some(first) = ids.first() {
                refusal.push_planar_boundary_bounded(first.as_str(), points);
            }
        }
        OuterBoundary::Unstated => {}
    }
    FaceLoops::unspecified(ids)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod circle_axis_tests {
    use super::edge_geometry::{circle_axis_from_carrier, standard_circle_axis_from_carrier};
    use crate::test_support::test_geometry::{
        self, cylinder_surface, sphere_surface, torus_surface,
    };
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::UnitVector3;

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
        let plane = test_geometry::plane(origin(), z(), x());
        assert_eq!(
            circle_axis_from_carrier(origin(), 2.0, &plane),
            Some(unit(z()))
        );

        let cylinder = cylinder_surface(origin(), z(), x(), 2.0);
        assert_eq!(
            circle_axis_from_carrier(origin(), 2.0, &cylinder),
            Some(unit(z()))
        );
        assert_eq!(circle_axis_from_carrier(origin(), 3.0, &cylinder), None);

        let sphere = sphere_surface(origin(), z(), x(), 5.0);
        assert_eq!(
            circle_axis_from_carrier(Point3::new(0.0, 0.0, 3.0), 4.0, &sphere),
            Some(unit(z()))
        );
        assert_eq!(circle_axis_from_carrier(origin(), 5.0, &sphere), None);

        let tiny = 1e-200;
        let unit_sphere = sphere_surface(origin(), z(), x(), 1.0);
        assert_eq!(
            circle_axis_from_carrier(Point3::new(tiny, 0.0, 0.0), 1.0, &unit_sphere),
            Some(unit(x()))
        );

        let torus = torus_surface(origin(), z(), x(), 10.0, 2.0);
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
    fn owner_binding_budget_exhaustion_is_distinguished_and_reported() {
        let budget = cadmpeg_core::decode::WorkBudget::new(0);
        let face_edges = vec![vec![(0_usize, vec![0_usize])]];
        assert_eq!(
            super::invariant_face_carrier_bindings(&face_edges, 1, &budget),
            None
        );
        assert!(budget.exhausted());

        let mut report = cadmpeg_ir::codec::DecodeBody::new(
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
        );
        super::note_owner_binding_budget_exhausted(&mut report, budget.exhausted());
        assert!(report
            .losses
            .iter()
            .any(|note| note.message.contains("MAX_BINDING_OPERATIONS")));
    }

    #[test]
    fn centered_sphere_does_not_override_a_cylinder_axis() {
        let center = Point3::new(1e-10, 0.0, -1e-10);
        let sphere = sphere_surface(origin(), z(), x(), 3.175);
        let cylinder = cylinder_surface(Point3::new(center.x, 0.0, center.z), y(), x(), 3.175);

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
    fn refine_planar_circle_intersection_vertices_marks_derived_and_charges_loss() {
        use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey};
        use cadmpeg_ir::document::CadIr;
        use cadmpeg_ir::geometry::Surface;
        use cadmpeg_ir::ids::SurfaceId;
        use cadmpeg_ir::Exactness;

        let mut ir = CadIr::empty();
        let plane_id = SurfaceId::mint("catia:test:plane#0").expect("sid");
        ir.geometry.surfaces.push(Surface::new(
            plane_id.clone(),
            test_geometry::plane(origin(), z(), x()),
        ));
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
                .push(cadmpeg_ir::geometry::Surface::new(
                    id.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                ));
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
#[cfg(test)]
mod surface_point_tests;

use cadmpeg_ir::schema::EntitySchema;
