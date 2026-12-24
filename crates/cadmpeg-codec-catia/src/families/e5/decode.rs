// SPDX-License-Identifier: Apache-2.0
//! E5-stream decode route: surface carriers and topology transfer.

use cadmpeg_core::decode::{u64_from_index, WorkBudget};

use super::conics::{great_circle, plane_conic, E5Arc};

type E5PcurveLiftOutput =
    Result<Option<(PcurveGeometry, [f64; 2], [Point3; 2])>, cadmpeg_core::CodecError>;
type E5CurvePlans<'a> = (
    &'a BTreeMap<u32, IntcurveSupportContext>,
    &'a BTreeMap<u32, (SurfaceId, PcurveGeometry, [f64; 2])>,
);

use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::{
    DirectedParameterRange, ProceduralCurveDefinition, SupportPcurve,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Edge, Face, Loop, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::assemble::{
    annotate, circle_parameter_range_from_surface_branch, insert_unresolved_carrier_loss,
    link_payload_carriers, neutral_model_is_admissible, ordered_range, preserve_raw_payload,
    quintic_jet_pcurve,
};
use crate::container::ContainerScan;
use crate::families::e5::graph::{E5Face, E5LoopMember, E5Topology};
use crate::families::e5::records::E5Surface;
use crate::families::{FamilyEntityAdmission, FamilyOutput};
use crate::loss::CatiaLossCode;
use crate::solve::union_find::UnionFind;

const EPS_E5_DECODE_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_E5_DECODE_POSITION: f64 = 1.0e-8;
const EPS_E5_DECODE_GEOMETRY: f64 = 1.0e-9;
const EPS_E5_DECODE_EXACT_GEOMETRY: f64 = 1.0e-12;

const E5_ENDPOINT_MATCH_TOLERANCE: f64 = 2e-3;
const E5_ISOPARAMETRIC_DIRECTION_TOLERANCE: f64 = EPS_E5_DECODE_POSITION;
const E5_PARAMETER_RELATIVE_TOLERANCE: f64 = EPS_E5_DECODE_GEOMETRY;
const E5_CARRIER_AXIS_COSINE_TOLERANCE: f64 = EPS_E5_DECODE_GEOMETRY;

/// The loop members that the results of a stream of any size can read again
/// after they refuse a face.
const MEMBER_REREADS_FLOOR: usize = 1 << 23;
/// The further loop members for each byte of the stream.
// resource-cap: MAX_MEMBER_REREADS_PER_INPUT_BYTE = 4
const MAX_MEMBER_REREADS_PER_INPUT_BYTE: usize = 4;

#[derive(Clone, Copy)]
enum E5IsoparametricDirection {
    ConstantU,
    ConstantV,
}

fn e5_isoparametric_direction(direction: Point2) -> Option<E5IsoparametricDirection> {
    let scale = direction.u.abs().max(direction.v.abs());
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }
    let normalized = Point2::new(direction.u / scale, direction.v / scale);
    match (
        normalized.u.abs() <= E5_ISOPARAMETRIC_DIRECTION_TOLERANCE,
        normalized.v.abs() <= E5_ISOPARAMETRIC_DIRECTION_TOLERANCE,
    ) {
        (true, false) => Some(E5IsoparametricDirection::ConstantU),
        (false, true) => Some(E5IsoparametricDirection::ConstantV),
        (true, true) | (false, false) => None,
    }
}

/// Decode direct E5 circle carriers.  Their edge and face references are a
/// separate record layer, so curves remain unattached until that layer is
/// decoded rather than being assigned speculatively.
pub(in crate::families) fn try_decode_e5(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, cadmpeg_core::CodecError> {
    let Some(records) = scan.e5_records.as_ref() else {
        return Ok(None);
    };
    let stream = records.bytes(&scan.data);
    let circles = crate::families::e5::records::e5_circles(stream);
    let mut surfaces = crate::families::e5::records::e5_surfaces(
        stream,
        &|at| records.file_offset(at).unwrap_or(at),
        refusal,
    )?;
    for jet in crate::families::e5::records::e5_rolling_ball_jets(stream) {
        let construction = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "procedural-surf"),
            surfaces.len(),
            ProceduralSurfaceId::mint,
        )?;
        surfaces.extend(jet.surface(construction));
    }
    super::sweeps::append_e5_swept_surfaces(ctx, stream, &mut surfaces, refusal)?;
    surfaces.extend(super::ruled::e5_ruled_surfaces(stream, refusal));
    super::sweeps::append_e5_offset_surfaces(stream, &mut surfaces)?;
    let mut carriers = E5Carriers::new(stream, surfaces);
    let super::select::E5Selection {
        topology,
        points: selected_points,
        stage_tie,
        unread_results,
        unstored_body,
        mut unread_faces,
    } = super::select::select(ctx, stream, &scan.data, &carriers, refusal)?;
    let mut seat = match topology {
        Some(topology) => {
            carriers.name_planes(&topology);
            Some(E5Seat::new(
                ctx,
                topology,
                selected_points,
                &scan.data,
                &carriers,
                refusal,
            )?)
        }
        None => None,
    };
    let boundary = {
        let surface_for_ref = e5_surface_ids(&carriers.surfaces)?;
        loop {
            let Some(current) = seat.as_ref().filter(|seat| seat.holds_a_carrier()) else {
                break None;
            };
            // A result that refuses too many faces has no boundary.
            if carriers.rereads.exhausted() {
                break None;
            }
            let refused = match plan_e5_boundary(
                ctx,
                &current.topology,
                &surface_for_ref,
                &current.point_for_ref(),
                refusal,
            )? {
                Ok(plan) => break Some(plan),
                Err(refused) => refused,
            };
            if let Some(seat) = seat.as_mut() {
                seat.refuse(ctx, refused, &carriers, refusal)?;
                carriers.charge_reread(&seat.topology);
            }
        }
    };
    let seat = seat.as_ref();
    let topology = seat.map(|seat| &seat.topology);
    unread_faces.extend(seat.into_iter().flat_map(|seat| &seat.removed));
    carriers.surfaces.extend(
        topology
            .into_iter()
            .flat_map(|topology| &topology.faces)
            .filter(|face| !face.has_carrier())
            .map(|face| E5Surface::unread(face.surface)),
    );
    let surfaces = carriers.surfaces.as_slice();
    let surface_for_ref = e5_surface_ids(surfaces)?;
    (|| -> Option<Result<FamilyOutput, cadmpeg_core::CodecError>> {
        macro_rules! admitted {
            ($value:expr) => {
                match $value {
                    Ok(value) => value,
                    Err(error) => return Some(Err(error)),
                }
            };
        }
        let points = if let Some(seat) = seat {
            seat.points.clone()
        } else {
            let edges = crate::families::e5::records::e5_edges(stream);
            let vertices: HashSet<u32> = edges
                .iter()
                .flat_map(|edge| [edge.start_vertex, edge.end_vertex])
                .collect();
            let roster = governing_e5_vertices(&scan.data, vertices.len());
            if roster.len() == vertices.len() {
                roster
            } else {
                Vec::new()
            }
        };
        let points_derived = seat.is_some_and(|seat| seat.derived);
        let unread_results = topology
            .filter(|_| !unstored_body)
            .map_or(0, |_| unread_results.count(&points));
        if circles.is_empty()
            && surfaces.is_empty()
            && points.is_empty()
            && !stage_tie
        {
            return None;
        }
        let mut ir = CadIr::empty();
        let mut admission = FamilyEntityAdmission::new(ctx);
        let mut annotations = AnnotationBuilder::new();
        let mut unknowns = Vec::new();
        let payload_index = match preserve_raw_payload(
            ctx,
            &mut unknowns,
            &mut annotations,
            scan,
            admitted!(cadmpeg_ir::ids::UnknownId::mint("catia:payload:unknown#e5".to_owned()).map_err(cadmpeg_core::CodecError::malformed)),
        ) {
            Ok(index) => index,
            Err(error) => return Some(Err(error)),
        };
        for (index, point) in points.iter().enumerate() {
            let point_id = admitted!(crate::resource::compose_index_id(&cadmpeg_ir::identity_namespace!("catia", "e5", "pt"), index, PointId::mint));
            if points_derived {
                annotations.exactness(&point_id, Exactness::Derived);
            }
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            ir.geometry
                .points
                .push(Point::new(point_id.clone(), *point, None));
            let vertex_id = admitted!(crate::resource::compose_index_id(&cadmpeg_ir::identity_namespace!("catia", "e5", "v"), index, VertexId::mint));
            admitted!(annotations.derived(&vertex_id, "point").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            let tolerance = topology
                .and_then(|topology| topology.vertex_refs.get(index))
                .and_then(|vertex| boundary.as_ref()?.vertex_tolerances.get(vertex))
                .and_then(|&tolerance| PositiveLength::new(tolerance));
            if tolerance.is_some() {
                admitted!(annotations.derived(&vertex_id, "tolerance").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
            }
            ir.geometry.vertices.push(Vertex {
                id: vertex_id,
                point: point_id,
                tolerance,
            });
        }
        for (index, circle) in circles.iter().enumerate() {
            let id = admitted!(crate::resource::compose_index_id(&cadmpeg_ir::identity_namespace!("catia", "e5", "curve"), index, CurveId::mint));
            admitted!(annotate(&mut annotations, &id, "e5_0d_03", u64_from_index(circle.pos), "circle_carrier", Exactness::ByteExact));
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            ir.geometry.curves.push(Curve {
parameter_range: None,
                id,
                geometry: circle.geometry.clone(),
                source_object: None,
            });
        }
        for (index, surface) in surfaces.iter().enumerate() {
            let id = admitted!(crate::resource::compose_index_id(&cadmpeg_ir::identity_namespace!("catia", "e5", "surf"), index, SurfaceId::mint));
            if surface.is_unread() {
                admitted!(annotate(&mut annotations, &id, "e5_0d_03", None, "unread_carrier", Exactness::Inferred));
            } else if let (SurfaceGeometry::Procedural { construction, .. }, Some(procedure)) =
                (&surface.geometry, &surface.procedure)
            {
                if let Some((Some(base_id), base_surface)) = &procedure.offset_base {
                    if let (
                        SurfaceGeometry::Procedural {
                            construction: base_construction,
                            ..
                        },
                        Some(base_procedure),
                    ) = (&base_surface.geometry, &base_surface.procedure)
                    {
                        admitted!(annotate(&mut annotations, base_id, "e5_0d_03", u64_from_index(base_surface.pos), "extrusion_carrier", Exactness::ByteExact));
                        admitted!(annotations.derived(base_id, "geometry").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
                        admitted!(annotate(&mut annotations, base_construction, "e5_0d_03", u64_from_index(base_surface.pos), "extrusion_definition", Exactness::ByteExact));
                        admitted!(annotations.derived(base_construction, "definition").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
                        if let Some((directrix, geometry)) = &base_procedure.directrix {
                            admitted!(annotate(&mut annotations, directrix, "e5_0d_03", u64_from_index(base_surface.pos), "sweep_profile", Exactness::Derived));
                            admitted!(annotations.derived(directrix, "geometry").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
                            if let Err(error) = admission.charge() {
                                return Some(Err(error));
                            }
                            ir.geometry.curves.push(Curve {
                                parameter_range: None,
                                id: directrix.clone(),
                                geometry: geometry.clone(),
                                source_object: None,
                            });
                        }
                        if let Err(error) = admission.charge() {
                            return Some(Err(error));
                        }
                        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                            base_construction.clone(),
                            base_procedure.definition.clone(),
                            None,
                        ));
                        if let Err(error) = admission.charge() {
                            return Some(Err(error));
                        }
                        ir.geometry.surfaces.push(Surface {
                            id: base_id.clone(),
                            geometry: base_surface.geometry.clone(),
                            source_object: None,
                        });
                    }
                }
                let (carrier, definition) = match procedure.definition {
                    ProceduralSurfaceDefinition::LinearSweep(_) => ("extrusion_carrier", "extrusion_definition"),
                    ProceduralSurfaceDefinition::AxisRevolution(_) => ("revolution_carrier", "revolution_definition"),
                    ProceduralSurfaceDefinition::Offset(_) => ("offset_carrier", "offset_definition"),
                    _ => ("rolling_ball_jet_carrier", "rolling_ball_jet_definition"),
                };
                admitted!(annotate(&mut annotations, &id, "e5_0d_03", u64_from_index(surface.pos), carrier, Exactness::ByteExact));
                admitted!(annotations.derived(&id, "geometry").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
                admitted!(annotate(&mut annotations, construction, "e5_0d_03", u64_from_index(surface.pos), definition, Exactness::ByteExact));
                admitted!(annotations.derived(construction, "definition").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
                if let Some((directrix, geometry)) = &procedure.directrix {
                    admitted!(annotate(&mut annotations, directrix, "e5_0d_03", u64_from_index(surface.pos), "sweep_profile", Exactness::Derived));
                    admitted!(annotations.derived(directrix, "geometry").map(|_| ()).map_err(cadmpeg_core::CodecError::from));
                    if let Err(error) = admission.charge() {
                        return Some(Err(error));
                    }
                    ir.geometry.curves.push(Curve {
                        parameter_range: None,
                        id: directrix.clone(),
                        geometry: geometry.clone(),
                        source_object: None,
                    });
                }
                if let Err(error) = admission.charge() {
                    return Some(Err(error));
                }
                ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
                    construction.clone(),
                    procedure.definition.clone(),
                    None,
                ));
            } else {
                admitted!(annotate(&mut annotations, &id, "e5_0d_03", u64_from_index(surface.pos), "analytic_surface", Exactness::ByteExact));
            }
            if let Err(error) = admission.charge() {
                return Some(Err(error));
            }
            ir.geometry.surfaces.push(Surface {
                id,
                geometry: surface.geometry.clone(),
                source_object: None,
            });
        }
        let mut topology_ir = std::mem::replace(&mut ir, CadIr::empty());
        let mut topology_annotations = annotations.copy_transaction();
        let original_curves = if topology.is_some() {
            topology_ir.geometry.curves.clone()
        } else {
            Vec::new()
        };
        let mut unused_surfaces = Vec::new();
        let cofacet_curves = boundary.as_ref().map_or(0, |plan| plan.cofacet_curves);
        let widened_vertices = boundary.as_ref().map_or(0, |plan| plan.vertex_tolerances.len());
        let widest_vertex = boundary
            .iter()
            .flat_map(|plan| plan.vertex_tolerances.values().copied())
            .fold(0.0, f64::max);
        let topology_transferred = if let (Some(topology), Some(boundary)) = (topology, boundary) {
            for circle in topology_ir.geometry.curves.drain(..circles.len()) {
                topology_annotations.remove_entity(circle.id.as_str());
            }
            let transferred = admitted!(transfer_e5_topology(
                ctx,
                (&mut topology_ir, &mut topology_annotations),
                topology,
                boundary,
                &surface_for_ref,
                &mut admission,
                &mut unused_surfaces,
            ));
            if transferred {
                match neutral_model_is_admissible(ctx, &mut topology_ir, &unknowns) {
                    Ok(admissible) => admissible,
                    Err(limit) => return Some(Err(limit)),
                }
            } else {
                false
            }
        } else {
            false
        };
        if topology_transferred {
            drop_unowned_e5_constructions(
                &mut topology_ir,
                &mut topology_annotations,
                &unused_surfaces,
            );
            ir = topology_ir;
            annotations = topology_annotations.into_retained();
        } else {
            if topology.is_some() {
                topology_ir.geometry.bodies.clear();
                topology_ir.geometry.regions.clear();
                topology_ir.geometry.shells.clear();
                topology_ir.geometry.faces.clear();
                topology_ir.geometry.loops.clear();
                topology_ir.geometry.coedges.clear();
                topology_ir.geometry.edges.clear();
                topology_ir.geometry.pcurves.clear();
                topology_ir.geometry.procedural_curves.clear();
                topology_ir.geometry.curves = original_curves;
                topology_ir.geometry.surfaces.append(&mut unused_surfaces);
                // A surface without a reading belongs only to a transferred face.
                topology_ir.geometry.surfaces.retain(|surface| {
                    let read = !matches!(
                        surface.geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                    );
                    if !read {
                        annotations.remove_entity(surface.id.as_str());
                    }
                    read
                });
                topology_ir.geometry.surfaces.sort_unstable_by_key(|left| e5_source_ordinal(left.id.as_str()));
                // A parsed result graph that does not transfer is not a wire of its vertices.
                for point in &topology_ir.geometry.points {
                    annotations.remove_entity(point.id.as_str());
                }
                for vertex in &topology_ir.geometry.vertices {
                    annotations.remove_entity(vertex.id.as_str());
                }
                topology_ir.geometry.points.clear();
                topology_ir.geometry.vertices.clear();
            }
            ir = topology_ir;
            if !ir.geometry.vertices.is_empty() {
                if let Err(error) = attach_e5_free_vertices(&mut ir, &mut annotations, &mut admission) {
                    return Some(Err(error));
                }
            }
        }
        let mut losses = Vec::new();
        if stage_tie {
            losses.push(CatiaLossCode::TopologyE5StageTie.note(
                "The stored result coordinates do not select one of the E5 face rosters; the longest roster, or the last of several, is the result.".to_string(),
            ));
        }
        if topology_transferred {
            let named_classes = topology
                .map(|topology| {
                    crate::families::e5::graph::named_surface_classes(stream, topology)
                })
                .unwrap_or_default();
            if named_classes.contains(&0xf4) {
                losses.push(CatiaLossCode::GeometryE5ReferencedCarrier.note(
                    "a class-0xf4 face uses the surface named by its carrier reference"
                        .to_string(),
                ));
            }
            if named_classes.contains(&0xd4) {
                losses.push(CatiaLossCode::GeometryE5ReferencedNurbs.note(
                    "a class-0xd4 face uses the class-0xe7 surface named by its reference"
                        .to_string(),
                ));
            }
            let forms = crate::families::e5::graph::uncertain_e5_forms(stream);
            if forms.short_circle {
                losses.push(CatiaLossCode::GeometryE5ShortCircleRemainder.note(
                    "An E5 circle pcurve uses the 56-byte numeric remainder.".to_string(),
                ));
            }
            if forms.omitted_loop_surface {
                losses.push(CatiaLossCode::TopologyE5LoopSurfaceOmitted.note(
                    "An E5 loop omits its surface reference and takes the face surface.".to_string(),
                ));
            }
            if unread_results != 0 {
                let mut note = CatiaLossCode::TopologyE5ResultUnread.note(format!(
                    "{unread_results} stored result populations have no E5 face roster on their vertices"
                ));
                if let Ok(count) = u64::try_from(unread_results) {
                    note = note.with_count(count);
                }
                losses.push(note);
            }
            if unstored_body {
                losses.push(CatiaLossCode::TopologyE5UnstoredBody.note(
                    "The longest face roster transfers, and shorter rosters lie on every stored vertex table."
                        .to_string(),
                ));
            }
            if topology.is_some_and(|topology| {
                crate::families::e5::graph::topology_uses_wide_sample_count(stream, topology)
            }) {
                losses.push(CatiaLossCode::GeometryE5WideSampleCount.note(
                    "A transferred E5 result reaches a mode-5 support whose sample count is u32le."
                        .to_string(),
                ));
            }
            if cofacet_curves > 0 {
                losses.push(
                    CatiaLossCode::GeometryE5CofacetCurveAssumed
                        .note(format!(
                            "{cofacet_curves} E5 edges take the curve and the parameter of their co-facet occurrence, because the reference facet has none."
                        ))
                        .with_count(cofacet_curves),
                );
            }
            if widened_vertices != 0 {
                losses.push(
                    CatiaLossCode::GeometryE5VertexToleranceAssumed
                        .note(format!(
                            "{widened_vertices} vertices of a transferred E5 result take their tolerance from the map accuracy of the curve supports of their edges; the largest tolerance is {widest_vertex:.4} mm."
                        ))
                        .with_count(u64_from_index(widened_vertices)),
                );
            }
            let detached = topology.map_or(0, |topology| {
                topology
                    .faces
                    .iter()
                    .filter(|face| !face.has_carrier())
                    .count()
            });
            if detached != 0 {
                losses.push(
                    CatiaLossCode::GeometryE5FaceCarrierUnread
                        .note(format!(
                            "{detached} faces of a transferred E5 result keep their boundary without a surface, because the surface record or the position of their p-curves on it has no reading."
                        ))
                        .with_count(u64_from_index(detached)),
                );
            }
            if !unread_faces.is_empty() {
                losses.push(
                    CatiaLossCode::TopologyE5FaceUnread
                        .note(format!(
                            "{} faces of an E5 result have no complete boundary, or take a shared edge in the same sense as the neighbouring face; the other faces transfer without them.",
                            unread_faces.len()
                        ))
                        .with_count(u64_from_index(unread_faces.len())),
                );
                losses.extend(given_up_faces(
                    unread_faces.iter().copied(),
                    CatiaLossCode::TopologyE5FaceUnread,
                    "the boundary of the face has no complete reading that agrees with its neighbours",
                ));
            }
            let unread_programs = topology
                .map_or(0, crate::families::e5::graph::unread_support_programs);
            if unread_programs != 0 {
                losses.push(CatiaLossCode::GeometryE5SupportProgramUnread.note(format!(
                    "{unread_programs} curve supports of a transferred E5 result keep their facet references without a parameter correspondence."
                )));
            }
            let rare_forms = topology.map_or(0, |topology| {
                crate::families::e5::graph::assumed_forms(stream, topology)
            });
            if rare_forms != 0 {
                let mut note = CatiaLossCode::GeometryE5FormAssumed.note(format!(
                    "{rare_forms} surfaces and p-curves of a transferred E5 result use a record form whose reading is assumed; every edge end on them agrees with the shared edge."
                ));
                if let Ok(count) = u64::try_from(rare_forms) {
                    note = note.with_count(count);
                }
                losses.push(note);
            }
            let assumed_forms = topology.map_or(0, |topology| {
                crate::families::e5::graph::assumed_nurbs_forms(surfaces, topology)
            });
            if assumed_forms != 0 {
                losses.push(CatiaLossCode::GeometryE5NurbsFormAssumed.note(format!(
                    "{assumed_forms} NURBS records of a transferred E5 result use an extended, short, or rational form; their stored knots, poles, and weights are used."
                )));
            }
            let unread_tails = topology.map_or(0, |topology| {
                crate::families::e5::graph::unread_record_tails(stream, topology)
            });
            if unread_tails != 0 {
                losses.push(CatiaLossCode::TopologyE5RecordTailUnread.note(format!(
                    "{unread_tails} edge and face records of a transferred E5 result store tail content that is not read."
                )));
            }
            if topology
                .is_some_and(crate::families::e5::graph::topology_uses_jet_subrange)
            {
                losses.push(CatiaLossCode::GeometryE5JetNativeRange.note(
                    "A transferred E5 result reaches a class-0xa0 jet whose native range is not the full knot domain."
                        .to_string(),
                ));
            }
        } else if ir.geometry.surfaces.is_empty()
            && crate::container::stores_no_boundary_representation(scan)
        {
            losses.extend(crate::assemble::absent_boundary_note(scan));
        } else {
            let (face_records, cause) = match topology {
                Some(topology) => (
                    topology
                        .faces
                        .iter()
                        .map(|face| face.record_id)
                        .chain(unread_faces.iter().copied())
                        .collect::<std::collections::BTreeSet<_>>(),
                    if carriers.rereads.exhausted() {
                        "the result refuses too many faces for a search of its boundary"
                    } else {
                        "the reference graph of the face did not close"
                    },
                ),
                None => (
                    crate::families::e5::graph::face_record_ids(stream),
                    "the reference graph of the E5 records did not parse",
                ),
            };
            // Each face give-up states the unclosed graph; the note states it
            // only where no face record is given up.
            if face_records.is_empty() {
                losses.push((CatiaLossCode::TopologyE5GraphUnclosed).note("E5 carriers were decoded, but the reference graph could not be transferred with a closed surface/pcurve/vertex binding.".to_string()));
            } else {
                let mut note = CatiaLossCode::GeometryBrepNotTransferred.note(format!(
                    "The E5 result body is withheld: {cause}."
                ));
                if let Ok(count) = u64::try_from(face_records.len()) {
                    note = note.with_count(count);
                }
                losses.push(note);
            }
            losses.extend(given_up_faces(
                face_records,
                CatiaLossCode::TopologyE5GraphUnclosed,
                cause,
            ));
        }
        insert_unresolved_carrier_loss(&ir, &mut losses);
        if let Err(error) = link_payload_carriers(&ir, &mut unknowns[payload_index], &mut annotations) {
            return Some(Err(error));
        }
        let annotations = annotations.build();
        Some(Ok(FamilyOutput {
            ir,
            report: {
let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(cadmpeg_core::decode::DecodeDepth::Design, true));
body.losses = losses;
body
},
            annotations,
            unknowns,
            given_up: Vec::new(),
            admitted_model_entities: admission.admitted(),
            face_families: crate::face_family::FaceFamilies::default(),
        }))
    })()
    .transpose()
}

/// One give-up for each face record.
fn given_up_faces(
    records: impl IntoIterator<Item = u32>,
    code: CatiaLossCode,
    cause: &'static str,
) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> {
    let code = code.kind();
    records.into_iter().map(move |record_id| {
        cadmpeg_ir::unknown::part::GivenUpRecord::new(
            cadmpeg_ir::ids::Identity::compose(
                &cadmpeg_ir::identity_namespace!("catia", "e5", "face"),
                record_id,
            ),
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            format_args!("{code}: {cause}"),
        )
        .loss()
    })
}

fn e5_source_ordinal(id: &str) -> (bool, usize) {
    match id
        .rsplit_once('#')
        .and_then(|(_, ordinal)| ordinal.parse().ok())
    {
        Some(ordinal) => (false, ordinal),
        None => (true, 0),
    }
}

/// Coordinate roster for `vertex_count` distinct edge endpoints.
///
/// The governing run is the single contiguous unframed run of that length.
/// Another run of a different length does not compete. Two runs of that
/// length leave the binding unresolved. When no single run matches, runs
/// whose rows concatenate to that length stay the split roster.
pub(super) fn governing_e5_vertices(data: &[u8], vertex_count: usize) -> Vec<FinitePoint3> {
    if vertex_count == 0 {
        return Vec::new();
    }
    let concatenated = crate::families::e5::records::e5_vertices(data, vertex_count);
    if concatenated.len() == vertex_count {
        return concatenated;
    }
    let mut matched = None;
    for run in e5_coordinate_runs(data) {
        if run.len() != vertex_count {
            continue;
        }
        if matched.is_some() {
            return Vec::new();
        }
        matched = Some(run);
    }
    matched.unwrap_or_default()
}

fn e5_coordinate_runs(data: &[u8]) -> Vec<Vec<FinitePoint3>> {
    let mut runs = Vec::new();
    let mut region_start = 0usize;
    for span in crate::container::all_e5_record_spans(data) {
        push_e5_coordinate_runs(&data[region_start..span.start], &mut runs);
        region_start = span.end;
    }
    push_e5_coordinate_runs(&data[region_start..], &mut runs);
    runs
}

fn push_e5_coordinate_runs(bytes: &[u8], runs: &mut Vec<Vec<FinitePoint3>>) {
    let mut current = Vec::new();
    let mut previous_end = None;
    let ranges = crate::wire::records::scan_vertex_record_ranges(bytes);
    let points = crate::wire::records::scan_vertex_records(bytes);
    for (range, point) in ranges.zip(points) {
        if previous_end.is_some_and(|end| end != range.start) && !current.is_empty() {
            runs.push(std::mem::take(&mut current));
        }
        current.push(point);
        previous_end = Some(range.end);
    }
    if !current.is_empty() {
        runs.push(current);
    }
}

struct LiftedEnd {
    /// The face whose p-curve states the points.
    face: u32,
    start: u32,
    end: u32,
    points: [Point3; 2],
    /// Whether stored bounds state both points, from start to end.
    stated: bool,
}

/// The surface carriers of one stream by record identity.
pub(super) struct E5Carriers {
    /// The loop members that results read again after they refuse a face.
    rereads: WorkBudget,
    surfaces: Vec<E5Surface>,
    by_id: HashMap<u32, usize>,
    planes: BTreeMap<u32, E5Surface>,
}

impl E5Carriers {
    /// `surfaces` are the carriers of `stream` that are not planes.
    fn new(stream: &[u8], surfaces: Vec<E5Surface>) -> Self {
        Self {
            rereads: WorkBudget::new(
                stream
                    .len()
                    .checked_mul(MAX_MEMBER_REREADS_PER_INPUT_BYTE)
                    .and_then(|members| members.checked_add(MEMBER_REREADS_FLOOR))
                    .unwrap_or(MEMBER_REREADS_FLOOR),
            ),
            by_id: surfaces
                .iter()
                .enumerate()
                .map(|(index, surface)| (surface.record_id, index))
                .collect(),
            surfaces,
            planes: crate::families::e5::records::e5_planes(stream)
                .iter()
                .filter_map(|plane| Some((plane.record_id, plane.surface()?)))
                .collect(),
        }
    }

    fn get(&self, record_id: u32) -> Option<&E5Surface> {
        self.by_id
            .get(&record_id)
            .map(|&index| &self.surfaces[index])
            .or_else(|| self.planes.get(&record_id))
    }

    /// Charge one more reading of the loops of `topology`.
    fn charge_reread(&self, topology: &E5Topology) {
        let members = topology
            .faces
            .iter()
            .flat_map(|face| &face.loops)
            .map(|loop_| loop_.members.len() + 1)
            .sum();
        self.rereads.charge_by(members);
    }

    /// Add the planes that the faces of `topology` name after the other
    /// carriers, in stream order.
    fn name_planes(&mut self, topology: &E5Topology) {
        let named = topology
            .faces
            .iter()
            .filter_map(|face| {
                let plane = self.planes.remove(&face.surface)?;
                Some((plane.pos, plane))
            })
            .collect::<BTreeMap<_, _>>();
        for plane in named.into_values() {
            self.by_id.insert(plane.record_id, self.surfaces.len());
            self.surfaces.push(plane);
        }
    }
}

/// The identity and the carrier of each surface by record identity.
fn e5_surface_ids(
    surfaces: &[E5Surface],
) -> Result<HashMap<u32, (SurfaceId, &E5Surface)>, cadmpeg_core::CodecError> {
    let mut surface_for_ref = HashMap::new();
    for (index, surface) in surfaces.iter().enumerate() {
        surface_for_ref.insert(
            surface.record_id,
            (
                crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "e5", "surf"),
                    index,
                    SurfaceId::mint,
                )?,
                surface,
            ),
        );
    }
    Ok(surface_for_ref)
}

/// One result with a position for each vertex.
struct E5Seat {
    topology: E5Topology,
    /// Positions in `vertex_refs` order. Empty when no vertex has a position.
    points: Vec<FinitePoint3>,
    /// Whether the occurrence p-curves state the positions.
    derived: bool,
    /// Faces left out because an end of their boundary has no position.
    removed: Vec<u32>,
    /// The result before a face disagreed with the stored positions.
    stored: Option<E5Topology>,
}

impl E5Seat {
    /// The vertices take the positions `selected`, then the governing roster
    /// of `file`, then the ends of the occurrence p-curves.
    fn new(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        topology: E5Topology,
        selected: Option<Vec<FinitePoint3>>,
        file: &[u8],
        carriers: &E5Carriers,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let points =
            selected.unwrap_or_else(|| governing_e5_vertices(file, topology.vertex_refs.len()));
        if points.is_empty() || points.len() != topology.vertex_refs.len() {
            return Self::derive(ctx, topology, carriers, refusal);
        }
        let mut seat = Self {
            stored: Some(topology.clone()),
            topology,
            points,
            derived: false,
            removed: Vec::new(),
        };
        detach_unread_carriers(&mut seat.topology, carriers);
        Ok(seat)
    }

    fn derive(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        mut topology: E5Topology,
        carriers: &E5Carriers,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let (derived, removed) = place_e5_vertices(ctx, &mut topology, carriers, refusal)?;
        // A position that is not finite states no point.
        let points = derived
            .into_iter()
            .map(FinitePoint3::new)
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        Ok(Self {
            topology,
            points,
            derived: true,
            removed,
            stored: None,
        })
    }

    fn holds_a_carrier(&self) -> bool {
        !self.points.is_empty() && self.topology.faces.iter().any(E5Face::has_carrier)
    }

    fn point_for_ref(&self) -> HashMap<u32, Point3> {
        self.topology
            .vertex_refs
            .iter()
            .copied()
            .zip(self.points.iter().map(|point| point.get()))
            .collect()
    }

    /// Take the faces of `refused` without their carriers. When they disagree
    /// with stored positions and every face agrees with the ends of the
    /// p-curves, the vertices take these ends instead.
    fn refuse(
        &mut self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        mut refused: E5RefusedFaces,
        carriers: &E5Carriers,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let detached = |topology: &E5Topology| {
            topology
                .faces
                .iter()
                .filter(|face| !face.has_carrier())
                .count()
        };
        if let Some(topology) = self.stored.take() {
            let mut stated = crate::nurbs::LaneRefusals::new();
            let derived = Self::derive(ctx, topology, carriers, &mut stated)?;
            if derived.holds_a_carrier()
                && derived.removed.is_empty()
                && detached(&derived.topology) <= detached(&self.topology)
            {
                refusal.extend(stated.take_notes());
                *self = derived;
                return Ok(());
            }
        }
        refusal.extend(refused.refusal.take_notes());
        self.topology.detach_carriers(&refused.faces);
        Ok(())
    }
}

fn detach_unread_carriers(topology: &mut E5Topology, carriers: &E5Carriers) {
    let unread = topology
        .faces
        .iter()
        .filter(|face| carriers.get(face.surface).is_none())
        .map(|face| face.record_id)
        .collect();
    topology.detach_carriers(&unread);
}

/// Place the vertices of `topology` at the ends of its occurrence p-curves, in
/// `vertex_refs` order.
///
/// A face whose p-curves have no position on its carrier stays without the
/// carrier. A face with a vertex that no other face places leaves the
/// topology; the second value names these faces. No position remains when no
/// face keeps its carrier. `refusal` takes the refused lanes of the faces that lose their
/// carrier.
pub(super) fn place_e5_vertices(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &mut E5Topology,
    carriers: &E5Carriers,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<(Vec<Point3>, Vec<u32>), cadmpeg_core::CodecError> {
    detach_unread_carriers(topology, carriers);
    let mut removed = Vec::new();
    while topology.faces.iter().any(E5Face::has_carrier) && !carriers.rereads.exhausted() {
        match derive_e5_vertices(ctx, topology, carriers, refusal)? {
            Ok(points) => return Ok((points, removed)),
            Err(E5Unplaced::Faces(faces)) => topology.detach_carriers(&faces),
            Err(E5Unplaced::Vertices(vertices)) => {
                let faces: HashSet<u32> = topology
                    .faces
                    .iter()
                    .filter(|face| !topology.face_vertices(face).is_disjoint(&vertices))
                    .map(|face| face.record_id)
                    .collect();
                if faces.is_empty() {
                    break;
                }
                topology.remove_faces(&faces);
                removed.extend(faces);
            }
        }
        carriers.charge_reread(topology);
    }
    removed.sort_unstable();
    Ok((Vec::new(), removed))
}

/// What keeps the p-curves of a result from placing its vertices.
#[derive(Debug, PartialEq, Eq)]
enum E5Unplaced {
    /// A p-curve of each face has no position, or disagrees with another face.
    Faces(HashSet<u32>),
    /// No p-curve reaches these vertices.
    Vertices(HashSet<u32>),
}

/// The largest distance between two positions of a vertex.
///
/// The facets of an edge lie within the map accuracy of its support, so two
/// faces of a vertex lie within twice the greatest accuracy of its edges. Only
/// an accuracy that the support repeats as its fit tolerance widens the distance.
struct E5VertexTolerances(HashMap<u32, f64>);

impl E5VertexTolerances {
    fn of(topology: &E5Topology) -> Self {
        let mut tolerances = HashMap::new();
        for edge in topology.edges.values() {
            let Some(accuracy) = topology
                .curve_supports
                .get(&edge.support)
                .and_then(crate::families::e5::support::E5EdgeSupport::confirmed_accuracy)
            else {
                continue;
            };
            for vertex in [edge.start_vertex, edge.end_vertex] {
                let tolerance = tolerances
                    .entry(vertex)
                    .or_insert(E5_ENDPOINT_MATCH_TOLERANCE);
                *tolerance = (2.0 * accuracy.get()).max(*tolerance);
            }
        }
        Self(tolerances)
    }

    fn at(&self, vertex: u32) -> f64 {
        self.0
            .get(&vertex)
            .copied()
            .unwrap_or(E5_ENDPOINT_MATCH_TOLERANCE)
    }

    fn edge(&self, edge: &super::graph::E5Edge) -> f64 {
        self.at(edge.start_vertex).max(self.at(edge.end_vertex))
    }
}

/// The records of one loop member on a carrier.
fn e5_member_records<'a>(
    topology: &'a E5Topology,
    carriers: &'a E5Carriers,
    member: &E5LoopMember,
) -> Option<(
    &'a super::graph::E5Edge,
    &'a super::graph::E5Pcurve,
    &'a E5Surface,
)> {
    let pcurve = topology.pcurves.get(&member.pcurve)?;
    Some((
        topology.edges.get(&member.edge_use)?,
        pcurve,
        carriers.get(pcurve.surface_record_id())?,
    ))
}

/// The vertex positions that one face states.
#[derive(Default)]
struct E5FaceEnds {
    /// Positions of the edge ends that a bound names.
    placed: HashMap<u32, Point3>,
    /// Occurrences with an edge end that no bound names.
    pending: Vec<LiftedEnd>,
}

/// The positions that `face` states, or `None` when a p-curve has no position
/// or disagrees with `assigned`.
fn e5_face_ends(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &E5Topology,
    carriers: &E5Carriers,
    face: &E5Face,
    (assigned, tolerances): (&HashMap<u32, Point3>, &E5VertexTolerances),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<E5FaceEnds>, cadmpeg_core::CodecError> {
    let mut ends = E5FaceEnds::default();
    for member in face.loops.iter().flat_map(|loop_| &loop_.members) {
        let Some((edge, pcurve, surface)) = e5_member_records(topology, carriers, member) else {
            return Ok(None);
        };
        let named = [true, false].map(|start| {
            topology.edge_representation_parameter(member.edge_use, member.pcurve, start)
        });
        for (vertex, parameter) in [edge.start_vertex, edge.end_vertex].into_iter().zip(named) {
            let Some(parameter) = parameter else {
                continue;
            };
            let Some(point) = e5_lift_pcurve_at(ctx, pcurve, surface, parameter.get())? else {
                return Ok(None);
            };
            if let Some(stored) = assigned.get(&vertex) {
                if stored.distance(point) > tolerances.at(vertex) {
                    return Ok(None);
                }
            } else if !admit_derived_endpoint(&mut ends.placed, tolerances, vertex, point) {
                return Ok(None);
            }
        }
        if let [Some(_), Some(_)] = named {
            continue;
        }
        let image = |named: Option<FiniteReal>, start| {
            named.or_else(|| {
                topology.edge_corresponding_parameter(member.edge_use, member.pcurve, start)
            })
        };
        let mut corresponding = [None; 2];
        if let (Some(start), Some(end)) = (image(named[0], true), image(named[1], false)) {
            for (point, parameter) in corresponding.iter_mut().zip([start, end]) {
                *point = e5_lift_pcurve_at(ctx, pcurve, surface, parameter.get())?;
            }
        }
        let (points, stated) = if let [Some(start), Some(end)] = corresponding {
            ([start, end], true)
        } else {
            let Some((_, _, endpoints)) =
                e5_pcurve_on_surface(ctx, pcurve, surface, None, &[], refusal)?
            else {
                return Ok(None);
            };
            (endpoints, false)
        };
        ends.pending.push(LiftedEnd {
            face: face.record_id,
            start: edge.start_vertex,
            end: edge.end_vertex,
            points,
            stated,
        });
    }
    Ok(Some(ends))
}

/// Whether each occurrence of `face` meets the positions `assigned`.
fn e5_face_meets_vertices(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &E5Topology,
    carriers: &E5Carriers,
    face: &E5Face,
    (assigned, tolerances): (&HashMap<u32, Point3>, &E5VertexTolerances),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<bool, cadmpeg_core::CodecError> {
    for member in face.loops.iter().flat_map(|loop_| &loop_.members) {
        let Some((edge, pcurve, surface)) = e5_member_records(topology, carriers, member) else {
            return Ok(false);
        };
        let (Some(start), Some(end)) = (
            assigned.get(&edge.start_vertex).copied(),
            assigned.get(&edge.end_vertex).copied(),
        ) else {
            return Ok(false);
        };
        let site = E5OccurrenceSite {
            edge_ref: member.edge_use,
            pcurve_ref: member.pcurve,
            ends: [start, end],
            tolerance: tolerances.edge(edge),
        };
        let Some(range) = e5_occurrence_range(ctx, topology, site, pcurve, surface, refusal)?
        else {
            return Ok(false);
        };
        let Some((_, _, endpoints)) =
            e5_pcurve_on_surface(ctx, pcurve, surface, Some(range), &[], refusal)?
        else {
            return Ok(false);
        };
        let forward = endpoints[0].distance(start).max(endpoints[1].distance(end));
        let reverse = endpoints[0].distance(end).max(endpoints[1].distance(start));
        if forward.min(reverse) > site.tolerance {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The vertices of `topology` at the ends of its occurrence p-curves, or every
/// face that one pass refuses.
///
/// `refusal` takes the refused lanes of the refused faces. The boundary plan
/// states those of the other faces.
fn derive_e5_vertices(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &E5Topology,
    carriers: &E5Carriers,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Result<Vec<Point3>, E5Unplaced>, cadmpeg_core::CodecError> {
    let tolerances = E5VertexTolerances::of(topology);
    let mut assigned = HashMap::<u32, Point3>::new();
    let mut pending = Vec::new();
    let mut refused = HashSet::new();
    let mut face_ends = Vec::new();
    for face in topology.faces.iter().filter(|face| face.has_carrier()) {
        let known = (&assigned, &tolerances);
        let mut stated = crate::nurbs::LaneRefusals::new();
        if let Some(ends) = e5_face_ends(ctx, topology, carriers, face, known, &mut stated)? {
            face_ends.push((face.record_id, ends));
        } else {
            refusal.extend(stated.take_notes());
            refused.insert(face.record_id);
        }
    }
    if !refused.is_empty() {
        return Ok(Err(E5Unplaced::Faces(refused)));
    }
    let mut candidates = HashMap::<u32, Vec<(u32, Point3)>>::new();
    for &(face_id, ref ends) in &face_ends {
        for (&vertex, &point) in &ends.placed {
            candidates.entry(vertex).or_default().push((face_id, point));
        }
    }
    for (vertex, entries) in candidates {
        let tolerance = tolerances.at(vertex);
        if entries
            .iter()
            .all(|(_, point)| point.distance(entries[0].1) <= tolerance)
        {
            assigned.insert(vertex, entries[0].1);
            continue;
        }
        let counts = entries
            .iter()
            .map(|(face_id, point)| {
                let count = entries
                    .iter()
                    .filter(|(_, other)| other.distance(*point) <= tolerance)
                    .count();
                (count, *face_id, *point)
            })
            .collect::<Vec<_>>();
        let max_count = counts.iter().map(|&(count, _, _)| count).max().unwrap_or(0);
        let chosen = counts
            .iter()
            .filter(|&&(count, _, _)| count == max_count)
            .min_by_key(|&&(_, face_id, _)| face_id)
            .map(|&(_, _, point)| point);
        let unique_cluster = chosen.is_some_and(|winner| {
            counts
                .iter()
                .filter(|&&(count, _, _)| count == max_count)
                .all(|&(_, _, point)| point.distance(winner) <= tolerance)
        });
        if let Some(winner) = chosen.filter(|_| unique_cluster) {
            assigned.insert(vertex, winner);
            for (face_id, point) in entries {
                if point.distance(winner) > tolerance {
                    refused.insert(face_id);
                }
            }
        } else {
            for (face_id, _) in entries {
                refused.insert(face_id);
            }
        }
    }
    if !refused.is_empty() {
        return Ok(Err(E5Unplaced::Faces(refused)));
    }
    for (_, ends) in face_ends {
        pending.extend(ends.pending);
    }
    let mut progressed = true;
    while progressed {
        progressed = false;
        let mut rest = Vec::new();
        for end in pending {
            let start_assigned = assigned.get(&end.start).copied();
            let end_assigned = assigned.get(&end.end).copied();
            if start_assigned.is_none() && end_assigned.is_none() {
                rest.push(end);
                continue;
            }
            if start_assigned.is_some() && end_assigned.is_some() {
                progressed = true;
                continue;
            }
            let (forward, reverse) = {
                let fits = |reversed: bool| {
                    let points = oriented_lift_endpoints(end.points, reversed);
                    let start_fits = match start_assigned {
                        Some(point) => point.distance(points[0]) <= tolerances.at(end.start),
                        None => true,
                    };
                    let end_fits = match end_assigned {
                        Some(point) => point.distance(points[1]) <= tolerances.at(end.end),
                        None => true,
                    };
                    start_fits && end_fits
                };
                (fits(false), fits(true))
            };
            let reversed = match (forward, reverse) {
                (true, false | true) => false,
                (false, true) => true,
                (false, false) => {
                    rest.push(end);
                    continue;
                }
            };
            let points = oriented_lift_endpoints(end.points, reversed);
            if fits_derived_endpoints(
                &assigned,
                &tolerances,
                (end.start, points[0]),
                (end.end, points[1]),
            ) {
                assigned.entry(end.start).or_insert(points[0]);
                assigned.entry(end.end).or_insert(points[1]);
            } else {
                refused.insert(end.face);
            }
            progressed = true;
        }
        pending = rest;
        if !progressed {
            // Stated points fix a component that no named bound reaches.
            let free = pending.iter().position(|end| {
                end.stated && !assigned.contains_key(&end.start) && !assigned.contains_key(&end.end)
            });
            if let Some(free) = free {
                let end = pending.swap_remove(free);
                if fits_derived_endpoints(
                    &assigned,
                    &tolerances,
                    (end.start, end.points[0]),
                    (end.end, end.points[1]),
                ) {
                    assigned.insert(end.start, end.points[0]);
                    assigned.entry(end.end).or_insert(end.points[1]);
                } else {
                    refused.insert(end.face);
                }
                progressed = true;
            }
        }
    }
    if !refused.is_empty() {
        return Ok(Err(E5Unplaced::Faces(refused)));
    }
    let unplaced: HashSet<u32> = topology
        .vertex_refs
        .iter()
        .copied()
        .filter(|vertex| !assigned.contains_key(vertex))
        .collect();
    if !unplaced.is_empty() {
        return Ok(Err(E5Unplaced::Vertices(unplaced)));
    }
    // A refused face can have placed the vertices of its neighbours, so the
    // next pass decides them.
    let mut unsettled = HashSet::new();
    for face in topology.faces.iter().filter(|face| face.has_carrier()) {
        let vertices = topology.face_vertices(face);
        if !vertices.is_disjoint(&unsettled) {
            continue;
        }
        let known = (&assigned, &tolerances);
        let mut stated = crate::nurbs::LaneRefusals::new();
        if !e5_face_meets_vertices(ctx, topology, carriers, face, known, &mut stated)? {
            refusal.extend(stated.take_notes());
            refused.insert(face.record_id);
            unsettled.extend(vertices);
        }
    }
    if !refused.is_empty() {
        return Ok(Err(E5Unplaced::Faces(refused)));
    }
    Ok(Ok(topology
        .vertex_refs
        .iter()
        .filter_map(|vertex| assigned.get(vertex).copied())
        .collect()))
}

fn oriented_lift_endpoints(points: [Point3; 2], reversed: bool) -> [Point3; 2] {
    if reversed {
        [points[1], points[0]]
    } else {
        points
    }
}

fn fits_derived_endpoints(
    assigned: &HashMap<u32, Point3>,
    tolerances: &E5VertexTolerances,
    start: (u32, Point3),
    end: (u32, Point3),
) -> bool {
    let fits = |vertex: u32, point: Point3| {
        assigned
            .get(&vertex)
            .is_none_or(|existing| existing.distance(point) <= tolerances.at(vertex))
    };
    fits(start.0, start.1)
        && fits(end.0, end.1)
        && (start.0 != end.0 || start.1.distance(end.1) <= tolerances.at(start.0))
}

fn admit_derived_endpoint(
    assigned: &mut HashMap<u32, Point3>,
    tolerances: &E5VertexTolerances,
    vertex: u32,
    point: Point3,
) -> bool {
    match assigned.get(&vertex) {
        Some(existing) => existing.distance(point) <= tolerances.at(vertex),
        None => {
            assigned.insert(vertex, point);
            true
        }
    }
}

fn e5_named_occurrence_range(
    topology: &crate::families::e5::graph::E5Topology,
    edge_ref: u32,
    pcurve_ref: u32,
) -> Option<[f64; 2]> {
    topology
        .edge_representation_parameters(edge_ref, pcurve_ref)
        .map(|parameters| parameters.map(FiniteReal::get))
}

fn e5_native_uv_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    range: [f64; 2],
) -> Result<Option<[FiniteVector<2>; 2]>, cadmpeg_core::CodecError> {
    let finite = |[start, end]: [[f64; 2]; 2]| {
        let (Some(start), Some(end)) = (FiniteVector::new(start), FiniteVector::new(end)) else {
            return None;
        };
        Some([start, end])
    };
    match pcurve {
        crate::families::e5::graph::E5Pcurve::Line {
            origin, direction, ..
        } => Ok(finite(range.map(|parameter| {
            [
                origin[0].get() + parameter * direction[0].get(),
                origin[1].get() + parameter * direction[1].get(),
            ]
        }))),
        crate::families::e5::graph::E5Pcurve::Circle { center, radius, .. } => {
            Ok(finite(range.map(|parameter| {
                let radius = radius.get();
                let angle = parameter / radius;
                [
                    center[0].get() + radius * angle.cos(),
                    center[1].get() + radius * angle.sin(),
                ]
            })))
        }
        crate::families::e5::graph::E5Pcurve::Ellipse {
            center,
            radii,
            rotation,
            ..
        } => {
            let [first, second] = radii.map(cadmpeg_ir::scalar::PositiveReal::get);
            let (turn_sine, turn_cosine) = rotation.get().sin_cos();
            Ok(finite(range.map(|parameter| {
                let (sine, cosine) = (parameter / first.hypot(second)).sin_cos();
                let along = [first * cosine, second * sine];
                [
                    center[0].get() + along[0] * turn_cosine - along[1] * turn_sine,
                    center[1].get() + along[0] * turn_sine + along[1] * turn_cosine,
                ]
            })))
        }
        crate::families::e5::graph::E5Pcurve::Functions { chart: [u, v], .. } => Ok(finite(
            range.map(|parameter| [u.value(parameter), v.value(parameter)]),
        )),
        crate::families::e5::graph::E5Pcurve::Jet { sites, .. } => {
            let mut knots = Vec::new();
            let mut points = Vec::new();
            let mut first_derivatives = Vec::new();
            let mut second_derivatives = Vec::new();
            for site in sites {
                knots.push(site.knot.get());
                points.push([site.point[0].get(), site.point[1].get()]);
                first_derivatives.push([
                    site.first_derivatives[0].get(),
                    site.first_derivatives[1].get(),
                ]);
                second_derivatives.push([
                    site.second_derivatives[0].get(),
                    site.second_derivatives[1].get(),
                ]);
            }
            let mut refusal = crate::nurbs::LaneRefusals::new();
            let Some(geometry) = quintic_jet_pcurve(
                crate::families::e5::graph::E5Pcurve::JET_DEGREE,
                &knots,
                &points,
                (&first_derivatives, &second_derivatives),
                &mut refusal,
                "e5 native jet pcurve",
            ) else {
                return Ok(None);
            };
            let Some(start) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, &geometry, range[0]),
                )?)?
            else {
                return Ok(None);
            };
            let Some(end) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, &geometry, range[1]),
                )?)?
            else {
                return Ok(None);
            };
            let (Some(start), Some(end)) = (
                FiniteVector::new([start.as_raw().u, start.as_raw().v]),
                FiniteVector::new([end.as_raw().u, end.as_raw().v]),
            ) else {
                return Ok(None);
            };
            Ok(Some([start, end]))
        }
        crate::families::e5::graph::E5Pcurve::Nurbs {
            degree,
            knots,
            control_points,
            weights,
            ..
        } => {
            let weights: Option<Vec<f64>> = weights
                .as_ref()
                .map(|weights| weights.iter().copied().map(FiniteReal::get).collect());
            let mut scalar_knots = Vec::new();

            scalar_knots.extend(knots.iter().copied().map(FiniteReal::get));
            let mut scalar_controls = Vec::new();

            scalar_controls.extend(
                control_points
                    .iter()
                    .map(|[u, v]| Point2::new(u.get(), v.get())),
            );
            let start = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
                ctx,
                *degree,
                &scalar_knots,
                &scalar_controls,
                weights.as_deref(),
                range[0],
            ))?;
            let end = cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_pcurve_uv(
                ctx,
                *degree,
                &scalar_knots,
                &scalar_controls,
                weights.as_deref(),
                range[1],
            ))?;
            Ok(start
                .zip(end)
                .map(|(start, end)| [start.into(), end.into()]))
        }
    }
}

fn e5_pcurve_native_uv(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    parameter: f64,
) -> Result<Option<FiniteVector<2>>, cadmpeg_core::CodecError> {
    Ok(e5_native_uv_endpoints(ctx, pcurve, [parameter, parameter])?.map(|endpoints| endpoints[0]))
}

fn attach_e5_free_vertices(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let body_id = BodyId::mint("catia:e5:body#unbound-points".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let region_id = RegionId::mint("catia:e5:region#unbound-points".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let shell_id = ShellId::mint("catia:e5:shell#unbound-points".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    for key in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
    ] {
        annotate(
            annotations,
            &key,
            "e5_0d_03",
            None,
            "unbound_point_owner",
            Exactness::Inferred,
        )?;
    }
    let shells = vec![shell_id.clone()];
    let free_vertices = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| vertex.id.clone())
        .collect::<Vec<_>>();
    admission.charge()?;
    ir.geometry.bodies.push(Body {
        id: body_id.clone(),
        kind: BodyKind::Wire,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    admission.charge()?;
    ir.geometry
        .regions
        .push(Region::new(region_id.clone(), body_id, shells));
    admission.charge()?;
    if free_vertices.is_empty() {
        return Ok(());
    }
    ir.geometry.shells.push(Shell::with_members(
        shell_id,
        region_id,
        Vec::new(),
        free_vertices,
    ));
    Ok(())
}

struct E5IntersectionSidePlan {
    surface: SurfaceId,
    pcurve: PcurveGeometry,
    pcurve_range: [f64; 2],
    curve: CurveGeometry,
    curve_range: [f64; 2],
}

#[derive(Clone)]
struct E5OccurrenceIntersectionSide {
    pcurve_record: u32,
    surface: SurfaceId,
    pcurve: PcurveGeometry,
    pcurve_range: [f64; 2],
    curve: Option<(CurveGeometry, [f64; 2])>,
}

/// The faces that one pass over a result refuses, and the refused lanes of
/// their records.
#[derive(Debug, Default)]
struct E5RefusedFaces {
    faces: HashSet<u32>,
    refusal: crate::nurbs::LaneRefusals,
}

/// The lowering of loop members.
#[derive(Default)]
struct E5MemberBoundary {
    pcurves: BTreeMap<u32, (PcurveGeometry, [f64; 2])>,
    occurrence_ranges: BTreeMap<(u32, usize), [f64; 2]>,
    pcurve_use_reversed: BTreeMap<(u32, usize), bool>,
    edge_curves: BTreeMap<u32, (CurveGeometry, [f64; 2])>,
    surface_curves: BTreeMap<u32, (SurfaceId, PcurveGeometry, [f64; 2])>,
    intersection_sides: BTreeMap<u32, Vec<E5OccurrenceIntersectionSide>>,
    vertex_tolerances: HashMap<u32, f64>,
}

impl E5MemberBoundary {
    /// Whether `other` lowers a loop member again, or states another curve for
    /// an edge or a p-curve.
    fn contradicts(&self, other: &Self) -> bool {
        // A spline can state one locus in more than one parameterization.
        let spline = |curve: &CurveGeometry| {
            matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)))
        };
        other
            .occurrence_ranges
            .keys()
            .any(|member| self.occurrence_ranges.contains_key(member))
            || other.edge_curves.iter().any(|(edge, curve)| {
                self.edge_curves.get(edge).is_some_and(|existing| {
                    !spline(&existing.0) && !spline(&curve.0) && existing != curve
                })
            })
            || other.pcurves.iter().any(|(pcurve, (geometry, _))| {
                self.pcurves
                    .get(pcurve)
                    .is_some_and(|(existing, _)| existing != geometry)
            })
    }

    /// Add `other`, or return `false` when it contradicts this boundary.
    fn add(&mut self, other: Self) -> bool {
        if self.contradicts(&other) {
            return false;
        }
        self.occurrence_ranges.extend(other.occurrence_ranges);
        self.pcurve_use_reversed.extend(other.pcurve_use_reversed);
        for (pcurve, (geometry, range)) in other.pcurves {
            let (_, stored) = self.pcurves.entry(pcurve).or_insert((geometry, range));
            *stored = [stored[0].min(range[0]), stored[1].max(range[1])];
        }
        for (edge, curve) in other.edge_curves {
            self.edge_curves.entry(edge).or_insert(curve);
        }
        for (edge, curve) in other.surface_curves {
            self.surface_curves.entry(edge).or_insert(curve);
        }
        for (edge, added) in other.intersection_sides {
            let sides = self.intersection_sides.entry(edge).or_default();
            for side in added {
                if !sides.iter().any(|existing| {
                    existing.pcurve_record == side.pcurve_record
                        && existing.surface == side.surface
                        && existing.pcurve == side.pcurve
                        && existing.pcurve_range == side.pcurve_range
                }) {
                    sides.push(side);
                }
            }
        }
        for (vertex, tolerance) in other.vertex_tolerances {
            let widest = self.vertex_tolerances.entry(vertex).or_insert(tolerance);
            *widest = widest.max(tolerance);
        }
        true
    }
}

/// Boundary lowering plan built by [`plan_e5_boundary`].
struct E5BoundaryPlan<'a> {
    faces: Vec<E5FacePlan<'a>>,
    pcurves: BTreeMap<u32, (PcurveGeometry, [f64; 2])>,
    /// Occurrence interval of each loop member, in the emitted pcurve parameter.
    occurrence_ranges: BTreeMap<(u32, usize), [f64; 2]>,
    /// Whether each native pcurve occurrence runs opposite to its edge's
    /// stored endpoint order.
    pcurve_use_reversed: BTreeMap<(u32, usize), bool>,
    edge_curves: BTreeMap<u32, (CurveGeometry, [f64; 2])>,
    surface_curves: BTreeMap<u32, (SurfaceId, PcurveGeometry, [f64; 2])>,
    intersections: BTreeMap<u32, IntcurveSupportContext>,
    /// Edges whose curve comes from the co-facet occurrence.
    cofacet_curves: u64,
    /// The tolerance of each vertex that an occurrence misses by more than the
    /// endpoint tolerance.
    vertex_tolerances: HashMap<u32, f64>,
}

struct E5FacePlan<'a> {
    source: &'a crate::families::e5::graph::E5Face,
    loops: Vec<E5LoopPlan<'a>>,
    sense: Sense,
}

struct E5LoopPlan<'a> {
    source: &'a crate::families::e5::graph::E5Loop,
    members: Vec<E5MemberPlan<'a>>,
}

struct E5MemberPlan<'a> {
    source: &'a crate::families::e5::graph::E5LoopMember,
    orientation: &'a crate::families::e5::graph::E5OrientedMember,
    id: CoedgeId,
}

impl<'a> E5LoopPlan<'a> {
    fn admit(source: &'a crate::families::e5::graph::E5Loop) -> Option<Self> {
        let oriented = source.resolved_members()?;
        if source.members.is_empty() || oriented.len() != source.members.len() {
            return None;
        }
        let mut seen = HashSet::new();
        let mut members = Vec::new();
        for orientation in oriented {
            let member = source.members.get(orientation.serialized_index)?;
            if !seen.insert(orientation.serialized_index) {
                return None;
            }
            members.push(E5MemberPlan {
                source: member,
                orientation,
                id: CoedgeId::compose(
                    &cadmpeg_ir::identity_namespace!("catia", "e5", "coedge"),
                    cadmpeg_ir::ids::IdentityKey::from(source.record_id)
                        .dash(orientation.serialized_index),
                ),
            });
        }
        Some(Self { source, members })
    }
}

/// Body/region/shell ownership resolved by [`resolve_e5_ownership`].
struct E5Ownership {
    bodies: Vec<E5BodyPlan>,
    face_shell: HashMap<u32, ShellId>,
}

/// Emit the bodies of `topology` on its boundary plan. `false` when the plan
/// is not total for the bodies.
fn transfer_e5_topology(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    (ir, annotations): (
        &mut CadIr,
        &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    ),
    topology: &E5Topology,
    mut boundary: E5BoundaryPlan<'_>,
    surface_for_ref: &HashMap<u32, (SurfaceId, &E5Surface)>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
    unused_surfaces: &mut Vec<Surface>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let mut vertex_for_ref = HashMap::new();
    for (index, reference) in topology.vertex_refs.iter().copied().enumerate() {
        vertex_for_ref.insert(
            reference,
            crate::resource::compose_index_id(
                &cadmpeg_ir::identity_namespace!("catia", "e5", "v"),
                index,
                VertexId::mint,
            )?,
        );
    }
    let root_signs = topology
        .bodies
        .iter()
        .flat_map(|body| &body.faces)
        .map(|occurrence| (occurrence.record_id, occurrence.orientation))
        .collect::<HashMap<_, _>>();
    for face in &mut boundary.faces {
        let (Some(root_sign), Some((_, surface))) = (
            root_signs.get(&face.source.record_id),
            surface_for_ref.get(&face.source.surface),
        ) else {
            return Ok(false);
        };
        face.sense = e5_stored_sense(surface, *root_sign);
    }
    prune_e5_unused_surfaces(
        ir,
        annotations,
        topology,
        surface_for_ref,
        (&boundary.intersections, &boundary.surface_curves),
        unused_surfaces,
    );

    let Some(e5_ownership) = resolve_e5_ownership(ctx, topology)? else {
        return Ok(false);
    };
    let E5Ownership { bodies, face_shell } = e5_ownership;

    let mut edge_ids = HashMap::new();
    for record_id in topology.edges.keys().copied() {
        edge_ids.insert(
            record_id,
            crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "e5", "edge"),
                record_id,
                EdgeId::mint,
            )?,
        );
    }
    if let Err(error) =
        emit_e5_curves_and_edges(crate::families::e5::decode::EmitE5CurvesAndEdgesInputs {
            ir,
            annotations,
            topology,
            vertex_for_ref: &vertex_for_ref,
            edge_ids: &edge_ids,
            edge_curves: &boundary.edge_curves,
            intersections: &boundary.intersections,
            surface_curves: &boundary.surface_curves,
            admission,
        })
    {
        return match error {
            cadmpeg_core::CodecError::ResourceLimit(_) => Err(error),
            _ => Ok(false),
        };
    }
    if let Err(error) = emit_e5_pcurves(ir, annotations, topology, &boundary.pcurves, admission) {
        return match error {
            cadmpeg_core::CodecError::ResourceLimit(_) => Err(error),
            _ => Ok(false),
        };
    }
    if let Err(error) = emit_e5_bodies(ir, annotations, &bodies, admission) {
        return match error {
            cadmpeg_core::CodecError::ResourceLimit(_) => Err(error),
            _ => Ok(false),
        };
    }
    if !emit_e5_faces_loops_coedges(crate::families::e5::decode::EmitE5FacesLoopsCoedgesInputs {
        ir,
        annotations,
        topology,
        surface_for_ref,
        face_shell: &face_shell,
        edge_ids: &edge_ids,
        vertex_for_ref: &vertex_for_ref,
        boundary: &boundary,
        admission,
    })? {
        return Ok(false);
    }
    Ok(true)
}

/// The sense that the root record states. A neutral chart that reverses the
/// native one also reverses the surface normal.
fn e5_stored_sense(surface: &E5Surface, root_sign: super::graph::Sign) -> Sense {
    let sign = if surface.reverses_native_chart() {
        root_sign.flipped()
    } else {
        root_sign
    };
    match sign {
        super::graph::Sign::Positive => Sense::Forward,
        super::graph::Sign::Negative => Sense::Reversed,
    }
}

/// Lowers the members of the loops of a result.
struct E5MemberPlanner<'a, 'b> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'b>,
    topology: &'a E5Topology,
    surface_for_ref: &'a HashMap<u32, (SurfaceId, &'a E5Surface)>,
    point_for_ref: &'a HashMap<u32, Point3>,
    tolerances: E5VertexTolerances,
    /// Native occurrence interval of each loop member.
    occurrences: HashMap<(u32, usize), [f64; 2]>,
    /// The ordered angles that the occurrences of each arc use as an end.
    arc_breaks: BTreeMap<u32, Vec<f64>>,
}

impl E5MemberPlanner<'_, '_> {
    /// Read the native occurrence of each member of `face`, and the breaks of
    /// its arcs. `false` when a member has no occurrence.
    fn read_occurrences(
        &mut self,
        face: &E5Face,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let Some((_, surface)) = self.surface_for_ref.get(&face.surface) else {
            return Ok(false);
        };
        let mut occurrences = Vec::new();
        let mut angles = Vec::new();
        for loop_ in &face.loops {
            for (index, member) in loop_.members.iter().enumerate() {
                let (Some(edge), Some(pcurve)) = (
                    self.topology.edges.get(&member.edge_use),
                    self.topology.pcurves.get(&member.pcurve),
                ) else {
                    return Ok(false);
                };
                let Some(ends) = self.ends(edge) else {
                    return Ok(false);
                };
                let site = E5OccurrenceSite {
                    edge_ref: member.edge_use,
                    pcurve_ref: member.pcurve,
                    ends,
                    tolerance: self.tolerances.edge(edge),
                };
                let Some(occurrence) =
                    e5_occurrence_range(self.ctx, self.topology, site, pcurve, surface, refusal)?
                else {
                    return Ok(false);
                };
                occurrences.push(((loop_.record_id, index), occurrence));
                if let Some(arc) = E5Arc::of(pcurve, surface) {
                    for parameter in pcurve.native_range().into_iter().chain(occurrence) {
                        angles.push((member.pcurve, arc.angle(parameter)));
                    }
                }
            }
        }
        if angles.iter().any(|(_, angle)| !angle.is_finite()) {
            return Ok(false);
        }
        self.occurrences.extend(occurrences);
        for (pcurve, angle) in angles {
            let breaks = self.arc_breaks.entry(pcurve).or_default();
            if e5_arc_break(breaks, angle).is_none() {
                breaks.push(angle);
            }
        }
        Ok(true)
    }

    /// The positions of the start and the end of `edge`.
    fn ends(&self, edge: &super::graph::E5Edge) -> Option<[Point3; 2]> {
        Some([
            *self.point_for_ref.get(&edge.start_vertex)?,
            *self.point_for_ref.get(&edge.end_vertex)?,
        ])
    }

    /// The boundary of `face`, or `None` when a member fails admission.
    fn face(
        &self,
        face: &E5Face,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Option<E5MemberBoundary>, cadmpeg_core::CodecError> {
        let mut boundary = E5MemberBoundary::default();
        for loop_ in &face.loops {
            for index in 0..loop_.members.len() {
                let member = self.member(face, loop_, index, refusal)?;
                if !member.is_some_and(|member| boundary.add(member)) {
                    return Ok(None);
                }
            }
        }
        Ok(Some(boundary))
    }

    fn member(
        &self,
        face: &E5Face,
        loop_: &super::graph::E5Loop,
        index: usize,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Result<Option<E5MemberBoundary>, cadmpeg_core::CodecError> {
        let topology = self.topology;
        let use_ref = (loop_.record_id, index);
        let E5LoopMember {
            pcurve: pcurve_ref,
            edge_use: edge_ref,
            ..
        } = loop_.members[index];
        let (Some((surface_id, surface)), Some(edge), Some(pcurve), Some(&occurrence)) = (
            self.surface_for_ref.get(&face.surface),
            topology.edges.get(&edge_ref),
            topology.pcurves.get(&pcurve_ref),
            self.occurrences.get(&use_ref),
        ) else {
            return Ok(None);
        };
        let (Some(support), Some([start, end])) =
            (topology.curve_supports.get(&edge.support), self.ends(edge))
        else {
            return Ok(None);
        };
        let breaks = self.arc_breaks.get(&pcurve_ref);
        let Some((geometry, range, endpoints)) = e5_pcurve_on_surface(
            self.ctx,
            pcurve,
            surface,
            Some(occurrence),
            breaks.map_or(&[], Vec::as_slice),
            refusal,
        )?
        else {
            return Ok(None);
        };
        let forward = endpoints[0].distance(start).max(endpoints[1].distance(end));
        let reverse_error = endpoints[0].distance(end).max(endpoints[1].distance(start));
        // A degenerate native bound has no parameter sign. Endpoint positions
        // are an independent constraint, but they only select a direction when
        // exactly one order meets the model tolerance. Never choose the smaller
        // of two failing errors.
        let tolerance = self.tolerances.edge(edge);
        let reversed = e5_stored_pcurve_reversed(topology, edge_ref, pcurve_ref, occurrence, range)
            .or_else(|| unique_endpoint_direction(forward, reverse_error, tolerance));
        let Some(reversed) = reversed else {
            return Ok(None);
        };
        if if reversed { reverse_error } else { forward } > tolerance {
            return Ok(None);
        }
        let mut boundary = E5MemberBoundary::default();
        boundary.pcurve_use_reversed.insert(use_ref, reversed);
        boundary.occurrence_ranges.insert(use_ref, range);
        let ends = oriented_lift_endpoints(endpoints, reversed);
        for (vertex, offset) in [
            (edge.start_vertex, ends[0].distance(start)),
            (edge.end_vertex, ends[1].distance(end)),
        ] {
            if offset > E5_ENDPOINT_MATCH_TOLERANCE {
                let widened = boundary.vertex_tolerances.entry(vertex).or_insert(offset);
                *widened = widened.max(offset).max(self.tolerances.at(vertex));
            }
        }
        let ascending = e5_ascending_occurrence((range, endpoints, reversed));
        let Some((oriented_pcurve, oriented_range)) = e5_oriented_occurrence_pcurve(
            pcurve,
            surface,
            &geometry,
            ascending.0,
            ascending.2,
            refusal,
            &format!(
                "e5 boundary pcurve of loop record {} member {index}",
                loop_.record_id
            ),
        ) else {
            return Ok(None);
        };
        // A lifted spline keeps the knot domain, so its edge range must ascend.
        // The other lifts take their range from the endpoints.
        let (lift_range, lift_endpoints, lift_reversed) = if matches!(
            pcurve,
            crate::families::e5::graph::E5Pcurve::Jet { .. }
                | crate::families::e5::graph::E5Pcurve::Nurbs { .. }
        ) {
            ascending
        } else {
            (range, endpoints, reversed)
        };
        let mut lifted_curve = e5_boundary_curve(
            self.ctx,
            surface,
            pcurve,
            &geometry,
            (lift_range, lift_endpoints),
            refusal,
        )?;
        if let (Some((curve, curve_range)), true) = (&lifted_curve, lift_reversed) {
            let record = format!(
                "e5 boundary curve of loop record {} member {index}",
                loop_.record_id
            );
            let range = ordered_range(*curve_range);
            lifted_curve = crate::nurbs::reverse_curve_geometry(curve, range, refusal, &record);
            if lifted_curve.is_none() {
                return Ok(None);
            }
        }
        if support.is_intersection() {
            let side = E5OccurrenceIntersectionSide {
                pcurve_record: pcurve_ref,
                surface: surface_id.clone(),
                pcurve: oriented_pcurve,
                pcurve_range: oriented_range,
                curve: lifted_curve,
            };
            boundary.intersection_sides.insert(edge_ref, vec![side]);
        } else if let Some(curve) = lifted_curve {
            boundary.edge_curves.insert(edge_ref, curve);
        } else {
            let curve = (surface_id.clone(), oriented_pcurve, oriented_range);
            boundary.surface_curves.insert(edge_ref, curve);
        }
        let stored = breaks
            .and_then(|breaks| Some([*breaks.first()?, *breaks.last()?]))
            .unwrap_or_else(|| pcurve.native_range());
        let used = ordered_range(range);
        let stored = [stored[0].min(used[0]), stored[1].max(used[1])];
        boundary.pcurves.insert(pcurve_ref, (geometry, stored));
        Ok(Some(boundary))
    }
}

/// Lowers every face loop to boundary curves, pcurves, and intersection contexts,
/// or names the faces whose bindings fail admission. A face without a carrier has
/// loops only.
///
/// `refusal` takes the refused lanes of an admitted plan only.
fn plan_e5_boundary<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &'a crate::families::e5::graph::E5Topology,
    surface_for_ref: &HashMap<u32, (SurfaceId, &crate::families::e5::records::E5Surface)>,
    point_for_ref: &HashMap<u32, Point3>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Result<E5BoundaryPlan<'a>, E5RefusedFaces>, cadmpeg_core::CodecError> {
    let mut refused = E5RefusedFaces::default();
    let mut faces = Vec::new();
    for face in &topology.faces {
        if let Some(loops) = face.loops.iter().map(E5LoopPlan::admit).collect() {
            faces.push(E5FacePlan {
                source: face,
                loops,
                sense: Sense::Forward,
            });
        } else {
            refused.faces.insert(face.record_id);
        }
    }
    let mut planner = E5MemberPlanner {
        ctx,
        topology,
        surface_for_ref,
        point_for_ref,
        tolerances: E5VertexTolerances::of(topology),
        occurrences: HashMap::new(),
        arc_breaks: BTreeMap::new(),
    };
    let mut admitted = crate::nurbs::LaneRefusals::new();
    for face in topology.faces.iter().filter(|face| face.has_carrier()) {
        let mut stated = crate::nurbs::LaneRefusals::new();
        if planner.read_occurrences(face, &mut stated)? {
            admitted.extend(stated.take_notes());
        } else {
            refused.refusal.extend(stated.take_notes());
            refused.faces.insert(face.record_id);
        }
    }
    for breaks in planner.arc_breaks.values_mut() {
        breaks.sort_by(f64::total_cmp);
    }
    let mut lowered = E5MemberBoundary::default();
    for face in topology.faces.iter().filter(|face| face.has_carrier()) {
        if refused.faces.contains(&face.record_id) {
            continue;
        }
        let mut stated = crate::nurbs::LaneRefusals::new();
        let boundary = planner.face(face, &mut stated)?;
        if boundary.is_some_and(|boundary| lowered.add(boundary)) {
            admitted.extend(stated.take_notes());
        } else {
            refused.refusal.extend(stated.take_notes());
            refused.faces.insert(face.record_id);
        }
    }
    if !refused.faces.is_empty() {
        return Ok(Err(refused));
    }
    refusal.extend(admitted.take_notes());
    let E5MemberBoundary {
        pcurves,
        occurrence_ranges,
        pcurve_use_reversed,
        mut edge_curves,
        mut surface_curves,
        intersection_sides: occurrence_intersection_sides,
        vertex_tolerances,
    } = lowered;
    let tolerances = &planner.tolerances;
    let mut intersection_sides = BTreeMap::<u32, BTreeMap<u32, E5IntersectionSidePlan>>::new();
    for (&edge_ref, edge) in &topology.edges {
        let Some(support) = topology.curve_supports.get(&edge.support) else {
            continue;
        };
        if !support.is_intersection() {
            continue;
        }
        let (Some(start), Some(end)) = (
            point_for_ref.get(&edge.start_vertex),
            point_for_ref.get(&edge.end_vertex),
        ) else {
            continue;
        };
        for child in support.pcurves() {
            let Some(pcurve_ref) = topology.facet_pcurve(*child) else {
                continue;
            };
            let Some(pcurve) = topology.pcurves.get(&pcurve_ref) else {
                continue;
            };
            let Some((surface_id, decoded_surface)) =
                surface_for_ref.get(&pcurve.surface_record_id())
            else {
                continue;
            };
            let Some(occurrence) = e5_occurrence_range(
                ctx,
                topology,
                E5OccurrenceSite {
                    edge_ref,
                    pcurve_ref,
                    ends: [*start, *end],
                    tolerance: tolerances.edge(edge),
                },
                pcurve,
                decoded_surface,
                refusal,
            )?
            else {
                continue;
            };
            let Some((geometry, range, endpoints)) =
                e5_pcurve_on_surface(ctx, pcurve, decoded_surface, Some(occurrence), &[], refusal)?
            else {
                continue;
            };
            let forward = endpoints[0]
                .distance(*start)
                .max(endpoints[1].distance(*end));
            let reverse_error = endpoints[0]
                .distance(*end)
                .max(endpoints[1].distance(*start));
            let reversed =
                e5_stored_pcurve_reversed(topology, edge_ref, pcurve_ref, occurrence, range)
                    .or_else(|| {
                        unique_endpoint_direction(forward, reverse_error, tolerances.edge(edge))
                    });
            let Some(reversed) = reversed else {
                continue;
            };
            if if reversed { reverse_error } else { forward } > tolerances.edge(edge) {
                continue;
            }
            let Some((mut curve, mut curve_range)) = e5_boundary_curve(
                ctx,
                decoded_surface,
                pcurve,
                &geometry,
                (range, endpoints),
                refusal,
            )?
            else {
                continue;
            };
            if reversed {
                let record = format!("e5 boundary curve of edge {edge_ref} pcurve {pcurve_ref}");
                let Some(reversed_curve) = crate::nurbs::reverse_curve_geometry(
                    &curve,
                    ordered_range(curve_range),
                    refusal,
                    &record,
                ) else {
                    continue;
                };
                (curve, curve_range) = reversed_curve;
            }
            let Some((pcurve, range)) = e5_oriented_occurrence_pcurve(
                pcurve,
                decoded_surface,
                &geometry,
                range,
                reversed,
                refusal,
                &format!("e5 boundary pcurve of edge {edge_ref} pcurve {pcurve_ref}"),
            ) else {
                continue;
            };

            intersection_sides.entry(edge_ref).or_default().insert(
                pcurve_ref,
                E5IntersectionSidePlan {
                    surface: surface_id.clone(),
                    pcurve,
                    pcurve_range: range,
                    curve,
                    curve_range,
                },
            );
        }
    }

    let mut intersections = BTreeMap::<u32, IntcurveSupportContext>::new();
    for (&edge_ref, sides) in &intersection_sides {
        let Some(edge) = topology.edges.get(&edge_ref) else {
            continue;
        };
        let Some(support) = topology.curve_supports.get(&edge.support) else {
            continue;
        };
        let [left_child, right_child] = support.pcurves() else {
            continue;
        };
        let (Some(left_ref), Some(right_ref)) = (
            topology.facet_pcurve(*left_child),
            topology.facet_pcurve(*right_child),
        ) else {
            continue;
        };
        let (Some(left), Some(right)) = (sides.get(&left_ref), sides.get(&right_ref)) else {
            continue;
        };
        // Rational UV arcs and spline facets do not have an affine angle
        // parameterization, even when their lifted locus is a circle.
        if !matches!(left.pcurve, PcurveGeometry::Line(_))
            || !matches!(right.pcurve, PcurveGeometry::Line(_))
        {
            continue;
        }
        let same_parameterization =
            parameter_range_agreement_tolerance(left.curve_range, right.curve_range).is_some();
        let same_carrier = equivalent_e5_curve_carriers(&left.curve, &right.curve);
        let same_ordered_sweep = e5_circle_carriers_have_same_ordered_sweep(
            ctx,
            &left.curve,
            left.curve_range,
            &right.curve,
            right.curve_range,
        )?;
        if !(same_carrier && same_parameterization || same_ordered_sweep) {
            continue;
        }
        edge_curves.insert(edge_ref, (left.curve.clone(), left.curve_range));
        let sides = [left, right].map(|side| IntcurveSupportSide {
            surface: Some(side.surface.clone()),
            pcurve: Some(SupportPcurve::new(
                side.pcurve.clone(),
                DirectedParameterRange::new(side.pcurve_range).ok(),
            )),
        });
        let Some(context) =
            IntcurveSupportContext::without_discontinuities(sides, left.curve_range).ok()
        else {
            continue;
        };
        intersections.insert(edge_ref, context);
    }
    let mut cofacet_curves = 0u64;
    for (&edge_ref, sides) in &occurrence_intersection_sides {
        if intersections.contains_key(&edge_ref) {
            continue;
        }
        let Some(edge) = topology.edges.get(&edge_ref) else {
            continue;
        };
        let Some(support) = topology.curve_supports.get(&edge.support) else {
            continue;
        };
        // A common analytic locus is a cache proof, independently of the
        // correspondence interpolation. It does not create a second map.
        if let [left, right] = sides.as_slice() {
            if let (Some((left_curve, left_range)), Some((right_curve, right_range))) =
                (&left.curve, &right.curve)
            {
                if (equivalent_e5_curve_carriers(left_curve, right_curve)
                    && parameter_range_agreement_tolerance(*left_range, *right_range).is_some())
                    || e5_circle_carriers_have_same_ordered_sweep(
                        ctx,
                        left_curve,
                        *left_range,
                        right_curve,
                        *right_range,
                    )?
                {
                    edge_curves.insert(edge_ref, (left_curve.clone(), *left_range));
                }
            }
        }
        // The first facet defines the curve's reference parameterization. A
        // co-facet supplies the curve when only its lift is exact and the
        // support keeps it within the model tolerance of the first facet.
        // A first facet that is a curve in model space has no p-curve.
        let reference = topology.facet_pcurve(support.pcurves()[0]);
        let mut selected = sides
            .iter()
            .filter(|side| Some(side.pcurve_record) == reference);
        let named = selected.next();
        let unique_named = named.filter(|_| selected.next().is_none());
        let side = if let Some(side) = unique_named {
            side
        } else if named.is_some() {
            continue;
        } else if let Some(facet) = intersection_sides
            .get(&edge_ref)
            .zip(reference)
            .and_then(|(facets, reference)| facets.get(&reference))
        {
            // The first facet can lie on a face outside the result body.
            edge_curves
                .entry(edge_ref)
                .or_insert_with(|| (facet.curve.clone(), facet.curve_range));
            continue;
        } else {
            // Each co-facet states the same locus in its own parameter.
            match sides.first() {
                Some(side) if !edge_curves.contains_key(&edge_ref) => {
                    cofacet_curves += 1;
                    side
                }
                _ => continue,
            }
        };
        let co_facet = support
            .map_accuracy()
            .filter(|accuracy| accuracy.get() <= E5_ENDPOINT_MATCH_TOLERANCE)
            .and_then(|_| sides.iter().find_map(|side| side.curve.as_ref()));
        if let Some((curve, range)) = side.curve.as_ref().or(co_facet) {
            edge_curves.insert(edge_ref, (curve.clone(), *range));
        } else {
            surface_curves.insert(
                edge_ref,
                (side.surface.clone(), side.pcurve.clone(), side.pcurve_range),
            );
        }
    }

    for (&edge_ref, (_, _, range)) in &surface_curves {
        edge_curves.entry(edge_ref).or_insert((
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            *range,
        ));
    }
    Ok(Ok(E5BoundaryPlan {
        faces,
        pcurves,
        occurrence_ranges,
        pcurve_use_reversed,
        edge_curves,
        surface_curves,
        intersections,
        cofacet_curves,
        vertex_tolerances,
    }))
}

/// The period of each axis of the neutral chart of an analytic surface.
fn e5_chart_periods(geometry: &SurfaceGeometry) -> [Option<f64>; 2] {
    let turn = Some(std::f64::consts::TAU);
    match geometry {
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_),
        ) => [turn, None],
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => [turn, turn],
        _ => [None, None],
    }
}

/// `value` moved by whole periods to at most half a period from `previous`, or
/// `None` when the spacing of floats at `value` is too coarse to place the
/// image.
fn e5_unwrap(previous: f64, value: f64, period: f64) -> Option<f64> {
    let step = value - previous;
    let excess = step.abs() - period * 0.5;
    if excess <= 0.0 {
        return Some(value);
    }
    let image = value - ((excess / period).ceil() * period).copysign(step);
    let spacing = f64::EPSILON * value.abs().max(previous.abs());
    (image.is_finite() && spacing <= EPS_E5_DECODE_POSITION * period.min(1.0)).then_some(image)
}

fn e5_point_radial(origin: Point3, axis: Vector3, point: Point3) -> Vector3 {
    let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    Vector3::new(
        delta.x - axis.x * delta.dot(axis),
        delta.y - axis.y * delta.dot(axis),
        delta.z - axis.z * delta.dot(axis),
    )
}

fn e5_point_height(origin: Point3, axis: Vector3, point: Point3) -> f64 {
    (point.x - origin.x) * axis.x + (point.y - origin.y) * axis.y + (point.z - origin.z) * axis.z
}

fn prune_e5_unused_surfaces(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    topology: &crate::families::e5::graph::E5Topology,
    surface_for_ref: &HashMap<u32, (SurfaceId, &crate::families::e5::records::E5Surface)>,
    (intersections, surface_curves): E5CurvePlans<'_>,
    unused_surfaces: &mut Vec<Surface>,
) {
    let mut used_surfaces: HashSet<String> = topology
        .faces
        .iter()
        .filter_map(|face| surface_for_ref.get(&face.surface))
        .map(|(id, _)| id.as_str())
        .chain(intersections.values().flat_map(|context| {
            context
                .sides()
                .iter()
                .filter_map(|side| side.surface.as_ref().map(SurfaceId::as_str))
        }))
        .chain(
            surface_curves
                .values()
                .map(|(surface, _, _)| surface.as_str()),
        )
        .map(str::to_owned)
        .collect();
    let offset_supports: HashMap<&str, &str> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .filter_map(|procedural| match procedural.definition() {
            ProceduralSurfaceDefinition::Offset(offset) => {
                Some((procedural.id.as_str(), offset.support().as_str()))
            }
            _ => None,
        })
        .collect();
    loop {
        let mut added = false;
        for surface in &ir.geometry.surfaces {
            if !used_surfaces.contains(surface.id.as_str()) {
                continue;
            }
            if let Some(support) = surface
                .geometry
                .procedural_construction()
                .and_then(|id| offset_supports.get(id.as_str()))
            {
                if used_surfaces.insert((*support).to_owned()) {
                    added = true;
                }
            }
        }
        if !added {
            break;
        }
    }
    for surface in ir
        .geometry
        .surfaces
        .extract_if(.., |surface| !used_surfaces.contains(surface.id.as_str()))
    {
        annotations.remove_entity(surface.id.as_str());
        unused_surfaces.push(surface);
    }
}

/// Drops the construction, and the profile it owns, of each procedural
/// surface in `dropped`.
fn drop_unowned_e5_constructions(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    dropped: &[Surface],
) {
    let mut unowned = HashSet::new();
    for surface in dropped {
        if let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry {
            unowned.insert(construction.as_str());
        }
    }
    let mut profiles = HashSet::new();
    ir.geometry.procedural_surfaces.retain(|procedural| {
        let owned = !unowned.contains(procedural.id.as_str());
        if !owned {
            annotations.remove_entity(procedural.id.as_str());
            profiles.extend(match procedural.definition() {
                ProceduralSurfaceDefinition::LinearSweep(sweep) => Some(sweep.directrix().clone()),
                ProceduralSurfaceDefinition::AxisRevolution(sweep) => {
                    Some(sweep.directrix().clone())
                }
                _ => None,
            });
        }
        owned
    });
    ir.geometry.curves.retain(|curve| {
        let owned = !profiles.contains(&curve.id);
        if !owned {
            annotations.remove_entity(curve.id.as_str());
        }
        owned
    });
}

/// Resolves body face groupings into region/shell components, or `None` on failure.
fn resolve_e5_ownership(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &crate::families::e5::graph::E5Topology,
) -> Result<Option<E5Ownership>, cadmpeg_core::CodecError> {
    let mut body_faces = Vec::new();
    for body in &topology.bodies {
        let mut faces = Vec::new();
        for face in &body.faces {
            faces.push(face.record_id);
        }
        body_faces.push((body.record_id, faces));
    }
    let Some(mut bodies) = e5_ownership_plan(ctx, topology, &body_faces)? else {
        return Ok(None);
    };
    for (plan, body) in bodies.iter_mut().zip(&topology.bodies) {
        if body.skin && plan.kind == BodyKind::Solid {
            plan.kind = BodyKind::Sheet;
        }
    }
    let mut face_shell = HashMap::new();
    for (body, plan) in bodies.iter().enumerate() {
        for (component, faces) in plan.components.iter().enumerate() {
            let shell = ShellId::mint(format!("catia:e5:shell#{body}-{component}"))
                .map_err(cadmpeg_core::CodecError::malformed)?;
            for face in faces {
                face_shell.insert(*face, shell.clone());
            }
        }
    }
    Ok(Some(E5Ownership { bodies, face_shell }))
}

/// Emits the boundary curve, intersection/surface-curve procedural, and edge layers.
struct EmitE5CurvesAndEdgesInputs<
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
    AnnotationAccount,
> {
    ir: &'input0 mut CadIr,
    annotations: &'input1 mut AnnotationBuilder<AnnotationAccount>,
    topology: &'input2 crate::families::e5::graph::E5Topology,
    vertex_for_ref: &'input3 HashMap<u32, VertexId>,
    edge_ids: &'input4 HashMap<u32, EdgeId>,
    edge_curves: &'input5 BTreeMap<u32, (CurveGeometry, [f64; 2])>,
    intersections: &'input6 BTreeMap<u32, IntcurveSupportContext>,
    surface_curves: &'input7 BTreeMap<u32, (SurfaceId, PcurveGeometry, [f64; 2])>,
    admission: &'input10 mut FamilyEntityAdmission<'input8, 'input9>,
}

fn emit_e5_curves_and_edges(
    inputs: EmitE5CurvesAndEdgesInputs<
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
    let EmitE5CurvesAndEdgesInputs {
        ir,
        annotations,
        topology,
        vertex_for_ref,
        edge_ids,
        edge_curves,
        intersections,
        surface_curves,
        admission,
    } = inputs;

    let mut edge_curve_ids = HashMap::new();
    for record_id in edge_curves.keys().copied() {
        edge_curve_ids.insert(
            record_id,
            crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "e5", "curve"),
                record_id,
                CurveId::mint,
            )?,
        );
    }
    for (&record_id, (geometry, _)) in edge_curves {
        let id = edge_curve_ids[&record_id].clone();
        annotate(
            annotations,
            &id,
            "e5_0d_03",
            None,
            "lifted_boundary_curve",
            Exactness::Derived,
        )?;
        annotations.derived(&id, "geometry")?;
        admission.charge()?;
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id,
            geometry: (geometry).clone(),
            source_object: None,
        });
    }
    for (&record_id, context) in intersections {
        let curve = edge_curve_ids[&record_id].clone();
        let id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "intersection"),
            record_id,
            ProceduralCurveId::mint,
        )?;
        annotate(
            annotations,
            &id,
            "e5_0d_03",
            None,
            "c1_surface_intersection",
            Exactness::Derived,
        )?;
        annotations.derived(&id, "definition")?;
        admission.charge()?;
        let _attached = ir.geometry.add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                id,
                ProceduralCurveDefinition::Intersection {
                    context: context.clone(),
                    asm: None,
                    cache: None,
                },
            ),
        );
    }
    for (&record_id, (surface, pcurve, range)) in surface_curves {
        if intersections.contains_key(&record_id) {
            continue;
        }
        let curve = edge_curve_ids[&record_id].clone();
        let id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "surface-curve"),
            record_id,
            ProceduralCurveId::mint,
        )?;
        annotate(
            annotations,
            &id,
            "e5_0d_03",
            None,
            "parametric_surface_curve",
            Exactness::Derived,
        )?;
        annotations.derived(&id, "definition")?;
        admission.charge()?;
        let _attached = ir.geometry.add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                id,
                ProceduralCurveDefinition::SurfaceCurve {
                    family: SurfaceCurveFamily::Parametric {
                        context: IntcurveSupportContext::without_discontinuities(
                            [
                                IntcurveSupportSide {
                                    surface: Some(surface.clone()),
                                    pcurve: Some(SupportPcurve::new(pcurve.clone(), None)),
                                },
                                IntcurveSupportSide {
                                    surface: None,
                                    pcurve: None,
                                },
                            ],
                            *range,
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                        tail: None,
                    },

                    fit_tolerance: None,
                },
            ),
        );
    }
    for (&record_id, edge) in &topology.edges {
        let id = edge_ids[&record_id].clone();
        annotate(
            annotations,
            &id,
            "e5_0d_03",
            None,
            "ff_edge_use",
            Exactness::ByteExact,
        )?;
        for field in ["ends.start", "ends.end"] {
            annotations.derived(&id, field)?;
        }
        if edge_curve_ids.contains_key(&record_id) {
            annotations.derived(&id, "carrier.curve")?;
            annotations.derived(&id, "carrier.param_range")?;
        }
        admission.charge()?;
        ir.geometry.edges.push(Edge {
            id,
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(
                edge_curve_ids.get(&record_id).cloned(),
                edge_curves.get(&record_id).map(|(_, range)| *range),
            )
            .map_err(cadmpeg_core::CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_for_ref[&edge.start_vertex].clone(),
                vertex_for_ref[&edge.end_vertex].clone(),
            )),
            tolerance: None,
        });
    }
    Ok(())
}

/// The stored distance bound between each facet of an intersection and the
/// other facet, over every support that names the facet.
fn e5_facet_accuracies(
    topology: &crate::families::e5::graph::E5Topology,
) -> HashMap<u32, FitTolerance> {
    let mut accuracies = HashMap::<u32, FitTolerance>::new();
    for support in topology.curve_supports.values() {
        let Some(accuracy) = support
            .map_accuracy()
            .and_then(|accuracy| FitTolerance::try_new(accuracy.get()).ok())
        else {
            continue;
        };
        for facet in support.pcurves() {
            let Some(pcurve) = topology.facet_pcurve(*facet) else {
                continue;
            };
            let widest = accuracies.entry(pcurve).or_insert(accuracy);
            if accuracy.get() > widest.get() {
                *widest = accuracy;
            }
        }
    }
    accuracies
}

/// Emits the surface pcurve layer.
fn emit_e5_pcurves(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    topology: &crate::families::e5::graph::E5Topology,
    pcurves: &BTreeMap<u32, (PcurveGeometry, [f64; 2])>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let accuracies = e5_facet_accuracies(topology);
    for (&record_id, (geometry, range)) in pcurves {
        let id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "pcurve"),
            record_id,
            PcurveId::mint,
        )?;
        annotate(
            annotations,
            &id,
            "e5_0d_03",
            None,
            "surface_parameter_curve",
            Exactness::ByteExact,
        )?;
        annotations.derived(&id, "geometry")?;
        admission.charge()?;
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry: geometry.clone(),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                Some(
                    cadmpeg_ir::units::FiniteVector::new(*range)
                        .ok_or(
                            cadmpeg_ir::geometry::pcurve::PcurveMetadata::NON_FINITE_PARAMETER_RANGE,
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                ),
                accuracies.get(&record_id).copied(),
            ),
        });
    }
    Ok(())
}

/// Emits the body/region/shell layer.
fn emit_e5_bodies(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    bodies: &[E5BodyPlan],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    for (body_index, plan) in bodies.iter().enumerate() {
        let body_id = BodyId::mint(format!("catia:e5:body#{}", plan.record_id))
            .map_err(cadmpeg_core::CodecError::malformed)?;
        let mut region_ids = Vec::new();

        for component in 0..plan.components.len() {
            region_ids.push(
                RegionId::mint(format!("catia:e5:region#{body_index}-{component}"))
                    .map_err(cadmpeg_core::CodecError::malformed)?,
            );
        }
        annotate(
            annotations,
            &body_id,
            "e5_0d_03",
            None,
            "01_body",
            Exactness::ByteExact,
        )?;
        annotations.derived(&body_id, "kind")?;
        admission.charge()?;
        ir.geometry.bodies.push(Body {
            id: body_id.clone(),
            kind: plan.kind,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        for (component, component_faces) in plan.components.iter().enumerate() {
            let region_id = region_ids[component].clone();
            let shell_id = ShellId::mint(format!("catia:e5:shell#{body_index}-{component}"))
                .map_err(cadmpeg_core::CodecError::malformed)?;
            annotate(
                annotations,
                &region_id,
                "e5_0d_03",
                None,
                "derived_region",
                Exactness::Inferred,
            )?;
            annotations.derived(&region_id, "body")?;
            annotations.derived(&region_id, "shells")?;
            let shells = vec![shell_id.clone()];
            admission.charge()?;
            ir.geometry
                .regions
                .push(Region::new(region_id.clone(), body_id.clone(), shells));
            annotate(
                annotations,
                &shell_id,
                "e5_0d_03",
                None,
                "derived_shell",
                Exactness::Inferred,
            )?;
            annotations.derived(&shell_id, "region")?;
            admission.charge()?;
            let mut face_ids = Vec::new();

            for face in component_faces {
                face_ids.push(crate::resource::compose_u32_id(
                    &cadmpeg_ir::identity_namespace!("catia", "e5", "face"),
                    *face,
                    FaceId::mint,
                )?);
            }
            if face_ids.is_empty() {
                return Err(cadmpeg_core::CodecError::malformed(
                    "shell owns no topology",
                ));
            }
            ir.geometry.shells.push(Shell::new(shell_id, region_id));
        }
    }
    Ok(())
}

/// Emits the face/loop/coedge layer and the radial-next fixup.
///
/// Returns `false` when the lowering plan is not total for a serialized loop
/// member.
struct EmitE5FacesLoopsCoedgesInputs<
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
    AnnotationAccount,
> {
    ir: &'input0 mut CadIr,
    annotations: &'input1 mut AnnotationBuilder<AnnotationAccount>,
    topology: &'input2 crate::families::e5::graph::E5Topology,
    surface_for_ref:
        &'input3 HashMap<u32, (SurfaceId, &'input4 crate::families::e5::records::E5Surface)>,
    face_shell: &'input5 HashMap<u32, ShellId>,
    edge_ids: &'input6 HashMap<u32, EdgeId>,
    vertex_for_ref: &'input7 HashMap<u32, VertexId>,
    boundary: &'input9 E5BoundaryPlan<'input8>,
    admission: &'input12 mut FamilyEntityAdmission<'input10, 'input11>,
}

fn emit_e5_faces_loops_coedges(
    inputs: EmitE5FacesLoopsCoedgesInputs<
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
) -> Result<bool, cadmpeg_core::CodecError> {
    let EmitE5FacesLoopsCoedgesInputs {
        ir,
        annotations,
        topology,
        surface_for_ref,
        face_shell,
        edge_ids,
        vertex_for_ref,
        boundary,
        admission,
    } = inputs;

    let mut coedges_by_edge = HashMap::<u32, Vec<usize>>::new();
    for face_plan in &boundary.faces {
        let face = face_plan.source;
        let face_id = crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "face"),
            face.record_id,
            FaceId::mint,
        )?;
        let mut loop_ids = Vec::new();

        for loop_ in &face.loops {
            loop_ids.push(crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "e5", "loop"),
                loop_.record_id,
                LoopId::mint,
            )?);
        }
        annotate(
            annotations,
            &face_id,
            "e5_0d_03",
            None,
            "00_advanced_face",
            Exactness::ByteExact,
        )?;
        for field in ["shell", "surface", "sense", "loops"] {
            annotations.derived(&face_id, field)?;
        }
        admission.charge()?;
        let loops = match loop_ids.split_first() {
            // The source states the outer boundary first.
            Some((outer, inner)) => {
                cadmpeg_ir::topology::FaceLoops::classified(outer.clone(), inner.to_vec())
            }
            None => crate::assemble::unspecified_loops_on(
                ir,
                &surface_for_ref[&face.surface].0,
                Vec::new(),
            ),
        };
        ir.geometry.faces.push(Face {
            id: face_id.clone(),
            shell: face_shell[&face.record_id].clone(),
            surface: surface_for_ref[&face.surface].0.clone(),
            sense: face_plan.sense,
            loops,
            name: None,
            color: None,
            tolerance: None,
        });

        for loop_plan in &face_plan.loops {
            let loop_ = loop_plan.source;
            let loop_id = crate::resource::compose_u32_id(
                &cadmpeg_ir::identity_namespace!("catia", "e5", "loop"),
                loop_.record_id,
                LoopId::mint,
            )?;
            let members = &loop_plan.members;
            let mut coedge_ids = Vec::new();
            let mut vertex_uses = Vec::new();
            for member in members {
                coedge_ids.push(member.id.clone());
                let edge_ref = member.source.edge_use;
                let Some(edge) = topology.edges.get(&edge_ref) else {
                    return Ok(false);
                };
                let endpoint_ref = if member.orientation.reversed {
                    edge.start_vertex
                } else {
                    edge.end_vertex
                };
                let Some(vertex_id) = vertex_for_ref.get(&endpoint_ref) else {
                    return Ok(false);
                };
                let vertex_use = AnchoredVertexUse {
                    vertex: vertex_id.clone(),
                    after: member.id.clone(),
                    pcurves: Vec::new(),
                };
                vertex_uses.push(vertex_use);
            }
            annotate(
                annotations,
                &loop_id,
                "e5_0d_03",
                None,
                "09_loop",
                Exactness::ByteExact,
            )?;
            for field in ["face", "boundary.coedges", "boundary.vertex_uses"] {
                annotations.derived(&loop_id, field)?;
            }
            let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(coedge_ids, vertex_uses) else {
                return Ok(false);
            };
            admission.charge()?;
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
            });
            for member in members {
                let index = member.orientation.serialized_index;
                let edge_ref = member.source.edge_use;
                let pcurves = if face.has_carrier() {
                    let Some(pcurve) = e5_pcurve_use(boundary, (loop_.record_id, index), member)?
                    else {
                        return Ok(false);
                    };
                    vec![pcurve]
                } else {
                    Vec::new()
                };
                let id = member.id.clone();
                annotate(
                    annotations,
                    &id,
                    "e5_0d_03",
                    None,
                    "serialized_loop_member",
                    Exactness::ByteExact,
                )?;
                for field in ["owner_loop", "edge", "sense", "pcurves"] {
                    annotations.derived(&id, field)?;
                }
                let arena_index = ir.geometry.coedges.len();

                coedges_by_edge
                    .entry(edge_ref)
                    .or_default()
                    .push(arena_index);
                admission.charge()?;
                ir.geometry.coedges.push(Coedge {
                    id: id.clone(),
                    owner_loop: loop_id.clone(),
                    edge: edge_ids[&edge_ref].clone(),
                    radial_next: id,
                    sense: if member.orientation.reversed {
                        Sense::Reversed
                    } else {
                        Sense::Forward
                    },
                    pcurves,
                    use_curve: None,
                });
            }
        }
    }
    for occurrences in coedges_by_edge.values() {
        for (position, &arena_index) in occurrences.iter().enumerate() {
            let radial = occurrences[(position + 1) % occurrences.len()];
            let next = ir.geometry.coedges[radial].id.clone();
            ir.geometry.coedges[arena_index].radial_next = next;
        }
    }
    Ok(true)
}

/// The p-curve of one loop member, with its range along the coedge.
fn e5_pcurve_use(
    boundary: &E5BoundaryPlan<'_>,
    occurrence: (u32, usize),
    member: &E5MemberPlan<'_>,
) -> Result<Option<cadmpeg_ir::topology::PcurveUse>, cadmpeg_core::CodecError> {
    let (Some(&reversed), Some(&range)) = (
        boundary.pcurve_use_reversed.get(&occurrence),
        boundary.occurrence_ranges.get(&occurrence),
    ) else {
        return Ok(None);
    };
    let oriented = if member.orientation.reversed ^ reversed {
        [range[1], range[0]]
    } else {
        range
    };
    let Ok(parameter_range) = DirectedParameterRange::new(oriented) else {
        return Ok(None);
    };
    Ok(Some(cadmpeg_ir::topology::PcurveUse {
        pcurve: crate::resource::compose_u32_id(
            &cadmpeg_ir::identity_namespace!("catia", "e5", "pcurve"),
            member.source.pcurve,
            PcurveId::mint,
        )?,
        isoparametric: None,
        parameter_range: Some(parameter_range),
    }))
}

/// Whether an edge runs against `native_range`, from the stored parameters of
/// its ends on the pcurve. One stored end fixes the direction when it equals
/// exactly one end of `occurrence`.
fn e5_stored_pcurve_reversed(
    topology: &crate::families::e5::graph::E5Topology,
    edge_ref: u32,
    pcurve_ref: u32,
    occurrence: [f64; 2],
    native_range: [f64; 2],
) -> Option<bool> {
    let mut along = None;
    for at_start in [true, false] {
        let Some(stored) = topology
            .edge_representation_parameter(edge_ref, pcurve_ref, at_start)
            .or_else(|| topology.edge_corresponding_parameter(edge_ref, pcurve_ref, at_start))
        else {
            continue;
        };
        let distances = occurrence.map(|parameter| (parameter - stored.get()).abs());
        let tolerance = EPS_E5_DECODE_EXACT_GEOMETRY * (1.0 + stored.get().abs());
        if distances[0] == distances[1] || distances[0].min(distances[1]) > tolerance {
            continue;
        }
        let vote = (distances[0] < distances[1]) == at_start;
        if along.is_some_and(|existing| existing != vote) {
            return None;
        }
        along = Some(vote);
    }
    let parameters = if along? {
        occurrence
    } else {
        [occurrence[1], occurrence[0]]
    };
    parameter_ranges_reversed(parameters, native_range)
}

/// Whether an edge runs against a lift, when one order of the ends alone meets
/// the model tolerance, or else `tolerance`.
fn unique_endpoint_direction(
    forward_error: f64,
    reverse_error: f64,
    tolerance: f64,
) -> Option<bool> {
    [E5_ENDPOINT_MATCH_TOLERANCE, tolerance]
        .into_iter()
        .find_map(
            |limit| match (forward_error <= limit, reverse_error <= limit) {
                (true, false) => Some(false),
                (false, true) => Some(true),
                (true, true) | (false, false) => None,
            },
        )
}

fn parameter_ranges_reversed(parameters: [f64; 2], native_range: [f64; 2]) -> Option<bool> {
    if !parameters
        .into_iter()
        .chain(native_range)
        .all(f64::is_finite)
        || parameters[0] == parameters[1]
        || native_range[0] == native_range[1]
    {
        return None;
    }
    Some((parameters[1] < parameters[0]) != (native_range[1] < native_range[0]))
}

#[derive(Clone, Copy)]
struct E5OccurrenceSite {
    edge_ref: u32,
    pcurve_ref: u32,
    ends: [Point3; 2],
    /// Largest distance between the lift of an end and `ends`.
    tolerance: f64,
}

fn e5_occurrence_range(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &crate::families::e5::graph::E5Topology,
    site: E5OccurrenceSite,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    surface: &crate::families::e5::records::E5Surface,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    if let Some(range) = e5_named_occurrence_range(topology, site.edge_ref, site.pcurve_ref) {
        return Ok(Some(range));
    }
    let mut stored = [None; 2];
    for ((parameter, point), at_start) in stored.iter_mut().zip(site.ends).zip([true, false]) {
        *parameter = topology
            .edge_representation_parameter(site.edge_ref, site.pcurve_ref, at_start)
            .map(FiniteReal::get);
        if parameter.is_some() {
            continue;
        }
        let Some(image) =
            topology.edge_corresponding_parameter(site.edge_ref, site.pcurve_ref, at_start)
        else {
            continue;
        };
        if e5_parameter_lifts_to_point(ctx, pcurve, surface, image.get(), (point, site.tolerance))?
        {
            *parameter = Some(image.get());
        }
    }
    if let [Some(start), Some(end)] = stored {
        if start != end {
            return Ok(Some([start, end]));
        }
    }
    let native = pcurve.native_range();
    let states_native_ends = stored.iter().flatten().all(|parameter| {
        let tolerance = EPS_E5_DECODE_EXACT_GEOMETRY * (1.0 + parameter.abs());
        native
            .iter()
            .any(|limit| (limit - parameter).abs() <= tolerance)
    });
    if states_native_ends {
        let Some((_, _, endpoints)) =
            e5_pcurve_on_surface(ctx, pcurve, surface, Some(native), &[], refusal)?
        else {
            return Ok(None);
        };
        let [start, end] = site.ends;
        let forward = endpoints[0].distance(start).max(endpoints[1].distance(end));
        let reverse = endpoints[0].distance(end).max(endpoints[1].distance(start));
        if forward.min(reverse) <= site.tolerance {
            return Ok(Some(native));
        }
    }
    // One stored end also fixes the branch of a closed pcurve at its seam.
    let mut range = [0.0; 2];
    for ((parameter, point), stored) in range.iter_mut().zip(site.ends).zip(stored) {
        let Some(value) = (match stored {
            Some(stored) => Some(stored),
            None => e5_parameter_of_point(ctx, pcurve, surface, (point, site.tolerance))?,
        }) else {
            return Ok(None);
        };
        *parameter = value;
    }
    Ok(Some(range))
}

fn e5_parameter_of_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    surface: &crate::families::e5::records::E5Surface,
    (point, tolerance): (Point3, f64),
) -> Result<Option<f64>, cadmpeg_core::CodecError> {
    let Some(native_uv) = e5_native_uv_of_point(surface, point) else {
        return e5_sampled_parameter_of_point(ctx, pcurve, surface, (point, tolerance));
    };
    match pcurve {
        crate::families::e5::graph::E5Pcurve::Line {
            origin, direction, ..
        } => {
            let direction = [direction[0].get(), direction[1].get()];
            let length_squared = direction[0] * direction[0] + direction[1] * direction[1];
            if !length_squared.is_finite() || length_squared == 0.0 {
                return Ok(None);
            }
            let offset = [
                native_uv[0] - origin[0].get(),
                native_uv[1] - origin[1].get(),
            ];
            let parameter = (offset[0] * direction[0] + offset[1] * direction[1]) / length_squared;
            let native = ordered_range(pcurve.native_range());
            let slack = EPS_E5_DECODE_COARSE_GEOMETRY * (1.0 + parameter.abs());
            let holds = |value: f64| value >= native[0] - slack && value <= native[1] + slack;
            if !holds(parameter) {
                let middle = 0.5 * (native[0] + native[1]);
                for turn in e5_line_turns(surface, direction).into_iter().flatten() {
                    let inside = parameter + ((middle - parameter) / turn).round() * turn;
                    if holds(inside)
                        && e5_parameter_lifts_to_point(
                            ctx,
                            pcurve,
                            surface,
                            inside,
                            (point, tolerance),
                        )?
                    {
                        return Ok(Some(inside));
                    }
                }
            }
            Ok(
                e5_parameter_lifts_to_point(ctx, pcurve, surface, parameter, (point, tolerance))?
                    .then_some(parameter),
            )
        }
        crate::families::e5::graph::E5Pcurve::Circle { center, radius, .. } => {
            let radius = radius.get();
            let angle = (native_uv[1] - center[1].get()).atan2(native_uv[0] - center[0].get());
            let parameter = angle * radius;
            let native = pcurve.native_range();
            let period = std::f64::consts::TAU * radius;
            if !period.is_finite() || period <= 0.0 {
                return Ok(None);
            }
            let middle = 0.5 * (native[0] + native[1]);
            let Some(parameter) = e5_unwrap(middle, parameter, period) else {
                return Ok(None);
            };
            Ok(
                e5_parameter_lifts_to_point(ctx, pcurve, surface, parameter, (point, tolerance))?
                    .then_some(parameter),
            )
        }
        crate::families::e5::graph::E5Pcurve::Ellipse { .. }
        | crate::families::e5::graph::E5Pcurve::Functions { .. }
        | crate::families::e5::graph::E5Pcurve::Jet { .. }
        | crate::families::e5::graph::E5Pcurve::Nurbs { .. } => {
            e5_sampled_parameter_of_point(ctx, pcurve, surface, (point, tolerance))
        }
    }
}

/// The parameter length of one turn of a chart line around each periodic axis.
fn e5_line_turns(
    surface: &crate::families::e5::records::E5Surface,
    direction: [f64; 2],
) -> [Option<f64>; 2] {
    let periods = e5_chart_periods(&surface.geometry);
    [0, 1].map(|axis: usize| {
        let speed = (direction[axis] * surface.uv_scale[axis].get()).abs();
        periods[axis]
            .filter(|_| speed > 0.0)
            .map(|period| period / speed)
    })
}

fn e5_native_uv_of_point(
    surface: &crate::families::e5::records::E5Surface,
    point: Point3,
) -> Option<[f64; 2]> {
    let uv = cadmpeg_ir::eval::analytic_surface_parameters(&surface.geometry, point)?;
    let scale = surface.uv_scale.map(FiniteReal::get);
    if scale.into_iter().any(|value| value == 0.0) {
        return None;
    }
    Some([uv.as_raw().u / scale[0], uv.as_raw().v / scale[1]])
}

fn e5_parameter_lifts_to_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    surface: &crate::families::e5::records::E5Surface,
    parameter: f64,
    (point, tolerance): (Point3, f64),
) -> Result<bool, cadmpeg_core::CodecError> {
    Ok(e5_lift_pcurve_at(ctx, pcurve, surface, parameter)?
        .is_some_and(|lifted| lifted.distance(point) <= tolerance))
}

fn e5_sampled_parameter_of_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    surface: &crate::families::e5::records::E5Surface,
    (point, tolerance): (Point3, f64),
) -> Result<Option<f64>, cadmpeg_core::CodecError> {
    let native = pcurve.native_range();
    let mut best = None;
    let mut best_distance = f64::INFINITY;
    for step in 0..=64 {
        let parameter = native[0] + (native[1] - native[0]) * f64::from(step) / 64.0;
        let Some(lifted) = e5_lift_pcurve_at(ctx, pcurve, surface, parameter)? else {
            return Ok(None);
        };
        let distance = lifted.distance(point);
        if distance < best_distance {
            best_distance = distance;
            best = Some(parameter);
        }
    }
    let Some(mut parameter) = best else {
        return Ok(None);
    };
    let grid_parameter = parameter;
    let grid_distance = best_distance;
    let span = native[1] - native[0];
    if span.is_finite() && span > 0.0 {
        let step = span / 64.0;
        for _ in 0..12 {
            let left = (parameter - step).max(native[0]);
            let right = (parameter + step).min(native[1]);
            let Some(lifted) = e5_lift_pcurve_at(ctx, pcurve, surface, parameter)? else {
                break;
            };
            let Some(lifted_left) = e5_lift_pcurve_at(ctx, pcurve, surface, left)? else {
                break;
            };
            let Some(lifted_right) = e5_lift_pcurve_at(ctx, pcurve, surface, right)? else {
                break;
            };
            let derivative = [
                (lifted_right.x - lifted_left.x) / (right - left).max(f64::EPSILON),
                (lifted_right.y - lifted_left.y) / (right - left).max(f64::EPSILON),
                (lifted_right.z - lifted_left.z) / (right - left).max(f64::EPSILON),
            ];
            let delta = [lifted.x - point.x, lifted.y - point.y, lifted.z - point.z];
            let denom = derivative[0] * derivative[0]
                + derivative[1] * derivative[1]
                + derivative[2] * derivative[2];
            if !denom.is_finite() || denom <= 0.0 {
                break;
            }
            let next = parameter
                - (delta[0] * derivative[0] + delta[1] * derivative[1] + delta[2] * derivative[2])
                    / denom;
            if !next.is_finite() {
                break;
            }
            parameter = next.clamp(native[0], native[1]);
        }
    }
    if e5_parameter_lifts_to_point(ctx, pcurve, surface, parameter, (point, tolerance))? {
        return Ok(Some(parameter));
    }
    if grid_distance <= tolerance {
        return Ok(Some(grid_parameter));
    }
    Ok(None)
}

/// Evaluate a decoded carrier at neutral `(u, v)`.
fn e5_surface_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &crate::families::e5::records::E5Surface,
    u: f64,
    v: f64,
) -> Result<Option<FinitePoint3>, cadmpeg_core::CodecError> {
    let Some(procedure) = &surface.procedure else {
        return Ok(cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
                ctx,
                &surface.geometry,
                u,
                v,
            ))?,
        )?);
    };
    match (&procedure.definition, &procedure.directrix) {
        (ProceduralSurfaceDefinition::RollingBallJet(jet), _) => {
            let [Some(first), Some(last)] = [jet.stations().first(), jet.stations().last()] else {
                return Ok(None);
            };
            let (Some(u), Some(v)) = (
                e5_within(u, [first.knot.get(), last.knot.get()]),
                e5_within(v, [0.0, 1.0]),
            ) else {
                return Ok(None);
            };
            Ok(cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::rolling_ball_jet_point(&procedure.definition, u, v),
            )?)
        }
        (ProceduralSurfaceDefinition::LinearSweep(sweep), Some((_, profile))) => {
            let direction = sweep.direction().get();
            Ok(e5_profile_point(ctx, profile, u)?
                .and_then(|point| FinitePoint3::new(point.translated(direction, v))))
        }
        (ProceduralSurfaceDefinition::AxisRevolution(sweep), Some((_, profile))) => {
            let axis = (sweep.axis_origin().get(), *sweep.axis_direction().as_raw());
            Ok(e5_profile_point(ctx, profile, v)?
                .and_then(|point| FinitePoint3::new(e5_turned_point(axis, u, point))))
        }
        (ProceduralSurfaceDefinition::Offset(offset), _) => {
            let Some((_, base)) = &procedure.offset_base else {
                return Ok(None);
            };
            e5_offset_point(ctx, base, offset.distance().get(), u, v)
        }
        _ => Ok(None),
    }
}

fn e5_offset_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    base: &crate::families::e5::records::E5Surface,
    distance: f64,
    u: f64,
    v: f64,
) -> Result<Option<FinitePoint3>, cadmpeg_core::CodecError> {
    let partials = match &base.procedure {
        None => match base.geometry.solved() {
            Some(solved) => cadmpeg_ir::eval::finite_or_refusal(
                cadmpeg_ir::eval::surface_partials_solved(ctx, solved, u, v),
            )?
            .map(|at| {
                let raw = at.into_raw();
                (raw.point, raw.du, raw.dv)
            }),
            None => None,
        },
        Some(procedure) => match (&procedure.definition, &procedure.directrix) {
            (ProceduralSurfaceDefinition::LinearSweep(sweep), Some((_, profile))) => {
                let dv = sweep.direction().get();
                match (
                    e5_profile_point(ctx, profile, u)?,
                    e5_profile_tangent(ctx, profile, u)?,
                ) {
                    (Some(point), Some(du)) => Some((point.translated(dv, v), du, dv)),
                    _ => None,
                }
            }
            _ => None,
        },
    };
    let Some((point, du, dv)) = partials else {
        return Ok(None);
    };
    let Some(normal) = du.cross(dv).unit() else {
        return Ok(None);
    };
    Ok(FinitePoint3::new(point.translated(normal, distance)))
}

fn e5_profile_tangent(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profile: &CurveGeometry,
    parameter: f64,
) -> Result<Option<Vector3>, cadmpeg_core::CodecError> {
    let Some(solved) = profile.solved() else {
        return Ok(None);
    };
    let parameter = match solved {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            let knots = nurbs.knots();
            let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
                return Ok(None);
            };
            let Some(parameter) = e5_within(parameter, [first, last]) else {
                return Ok(None);
            };
            parameter
        }
        _ => parameter,
    };
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::curve_tangent_solved(
            ctx, solved, parameter,
        ))?
        .map(cadmpeg_ir::units::FiniteVector3::get),
    )
}

/// `value` inside `range`, for a value that leaves it by rounding only.
fn e5_within(value: f64, range: [f64; 2]) -> Option<f64> {
    let clamped = value.clamp(range[0], range[1]);
    ((value - clamped).abs() <= EPS_E5_DECODE_POSITION).then_some(clamped)
}

fn e5_profile_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    profile: &CurveGeometry,
    parameter: f64,
) -> Result<Option<Point3>, cadmpeg_core::CodecError> {
    let parameter = match profile.solved() {
        Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let knots = nurbs.knots();
            let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
                return Ok(None);
            };
            let Some(parameter) = e5_within(parameter, [first, last]) else {
                return Ok(None);
            };
            parameter
        }
        _ => parameter,
    };
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, profile, parameter),
        )?)?
        .map(FinitePoint3::get),
    )
}

pub(super) fn e5_lift_pcurve_at(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    surface: &crate::families::e5::records::E5Surface,
    parameter: f64,
) -> Result<Option<Point3>, cadmpeg_core::CodecError> {
    let Some(native_uv) = e5_pcurve_native_uv(ctx, pcurve, parameter)? else {
        return Ok(None);
    };
    let scaled = surface.neutral_uv(native_uv.get());
    let Some(point) = e5_surface_point(ctx, surface, scaled.u, scaled.v)? else {
        return Ok(None);
    };
    Ok(Some(point.get()))
}

/// The break of an arc that states `angle`.
fn e5_arc_break(breaks: &[f64], angle: f64) -> Option<f64> {
    breaks
        .iter()
        .copied()
        .find(|stored| (stored - angle).abs() <= EPS_E5_DECODE_EXACT_GEOMETRY * (1.0 + angle.abs()))
}

/// State an occurrence over increasing parameters.
///
/// A descending range runs against the pcurve, so the ascending form takes the
/// opposite direction and exchanges the endpoints.
fn e5_ascending_occurrence(
    (range, endpoints, reversed): ([f64; 2], [Point3; 2], bool),
) -> ([f64; 2], [Point3; 2], bool) {
    if range[0] > range[1] {
        (
            [range[1], range[0]],
            [endpoints[1], endpoints[0]],
            !reversed,
        )
    } else {
        (range, endpoints, reversed)
    }
}

fn e5_oriented_occurrence_pcurve(
    native: &crate::families::e5::graph::E5Pcurve,
    decoded_surface: &crate::families::e5::records::E5Surface,
    geometry: &PcurveGeometry,
    range: [f64; 2],
    reversed: bool,
    refusal: &mut crate::nurbs::LaneRefusals,
    record: &str,
) -> Option<(PcurveGeometry, [f64; 2])> {
    if !reversed {
        return Some((geometry.clone(), range));
    }
    let range = ordered_range(range);
    if let Some(arc) = E5Arc::of(native, decoded_surface) {
        let source = arc.geometry(&range, refusal, record)?;
        let reversed = crate::nurbs::reverse_pcurve_geometry(&source, range, refusal, record)?;
        return Some((reversed, range));
    }
    if let PcurveGeometry::Nurbs { nurbs } = geometry {
        let knots = nurbs.knots();
        let (&first, &last) = knots.first().zip(knots.last())?;
        let domain = ordered_range([first, last]);
        let reversed = crate::nurbs::reverse_pcurve_geometry(geometry, domain, refusal, record)?;
        let mapped = ordered_range([
            domain[0] + domain[1] - range[1],
            domain[0] + domain[1] - range[0],
        ]);
        return Some((reversed, mapped));
    }
    let reversed = crate::nurbs::reverse_pcurve_geometry(geometry, range, refusal, record)?;
    Some((reversed, range))
}

/// The neutral chart curve of `pcurve`, its occurrence range, and the lifted
/// ends. `breaks` holds the ordered angles that every occurrence of an arc
/// uses as an end; an arc without them breaks at its native range.
fn e5_pcurve_on_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &crate::families::e5::graph::E5Pcurve,
    decoded_surface: &crate::families::e5::records::E5Surface,
    range_override: Option<[f64; 2]>,
    breaks: &[f64],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> E5PcurveLiftOutput {
    let record = format!(
        "e5 pcurve on surface record {} at byte {}",
        decoded_surface.record_id, decoded_surface.pos
    );
    let native = pcurve.native_range();
    let range = range_override.unwrap_or(native);
    let (geometry, range, uv) = if let Some(arc) = E5Arc::of(pcurve, decoded_surface) {
        let mut breaks = breaks.to_vec();
        if breaks.is_empty() {
            breaks.extend(native.map(|parameter| arc.angle(parameter)));
        }
        let range = ordered_range(range.map(|parameter| {
            let angle = arc.angle(parameter);
            e5_arc_break(&breaks, angle).unwrap_or(angle)
        }));
        breaks.extend(range);
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        let Some(geometry) = arc.geometry(&breaks, refusal, &record) else {
            return Ok(None);
        };
        (geometry, range, range.map(|angle| arc.uv(angle)))
    } else {
        let geometry = match pcurve {
            crate::families::e5::graph::E5Pcurve::Line {
                origin, direction, ..
            } => cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                decoded_surface.neutral_uv(origin.map(FiniteReal::get)),
                decoded_surface.neutral_uv(direction.map(FiniteReal::get)),
            )
            .ok()
            .map(PcurveGeometry::Line),
            crate::families::e5::graph::E5Pcurve::Functions { .. } => {
                great_circle(pcurve, decoded_surface).map(PcurveGeometry::SphericalGreatCircle)
            }
            _ => e5_spline_pcurve(pcurve, decoded_surface, refusal),
        };
        let Some(geometry) = geometry else {
            return Ok(None);
        };
        let mut uv = [Point2::new(0.0, 0.0); 2];
        for (uv, parameter) in uv.iter_mut().zip(range) {
            let Some(value) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, &geometry, parameter),
                )?)?
            else {
                return Ok(None);
            };
            *uv = value.get();
        }
        (geometry, range, uv)
    };
    let (Some(start), Some(end)) = (
        e5_surface_point(ctx, decoded_surface, uv[0].u, uv[0].v)?,
        e5_surface_point(ctx, decoded_surface, uv[1].u, uv[1].v)?,
    ) else {
        return Ok(None);
    };
    Ok(Some((geometry, range, [start.get(), end.get()])))
}

/// The neutral chart curve of a jet or NURBS p-curve, in its native parameter.
pub(super) fn e5_spline_pcurve(
    pcurve: &crate::families::e5::graph::E5Pcurve,
    decoded_surface: &crate::families::e5::records::E5Surface,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<PcurveGeometry> {
    let record = format!(
        "e5 spline pcurve on surface record {} at byte {}",
        decoded_surface.record_id, decoded_surface.pos
    );
    let neutral = |values: [FiniteReal; 2]| decoded_surface.neutral_uv(values.map(FiniteReal::get));
    match pcurve {
        crate::families::e5::graph::E5Pcurve::Jet { sites, .. } => {
            let lane =
                |value: fn(&crate::families::e5::graph::E5PcurveJetSite) -> [FiniteReal; 2]| {
                    sites
                        .iter()
                        .map(|site| {
                            let value = neutral(value(site));
                            [value.u, value.v]
                        })
                        .collect::<Vec<_>>()
                };
            let knots = sites.iter().map(|site| site.knot.get()).collect::<Vec<_>>();
            quintic_jet_pcurve(
                crate::families::e5::graph::E5Pcurve::JET_DEGREE,
                &knots,
                &lane(|site| site.point),
                (
                    &lane(|site| site.first_derivatives),
                    &lane(|site| site.second_derivatives),
                ),
                refusal,
                record,
            )
        }
        crate::families::e5::graph::E5Pcurve::Nurbs {
            degree,
            knots,
            control_points,
            weights,
            ..
        } => {
            let weights = weights
                .as_ref()
                .map(|weights| weights.iter().copied().map(FiniteReal::get).collect());
            let knots = knots
                .iter()
                .copied()
                .map(FiniteReal::get)
                .collect::<Vec<_>>();
            let points = control_points
                .iter()
                .copied()
                .map(neutral)
                .collect::<Vec<_>>();
            crate::nurbs::note_refusal(
                PcurveNurbs::from_lanes(*degree, knots, points, weights, false),
                refusal,
                record,
            )
            .map(|nurbs| PcurveGeometry::Nurbs { nurbs })
        }
        _ => None,
    }
}

pub(super) fn e5_lift_plane_nurbs(
    plane: &cadmpeg_ir::geometry::analytic::PlaneSurface,
    nurbs: &PcurveNurbs,
    surface_record_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoles3, WeightedPole3};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;

    let origin = plane.origin().get();
    let normal = plane.frame().axis().as_raw();
    let u_axis = plane.frame().reference().as_raw();
    let v_axis = (*normal).cross(*u_axis);
    if !v_axis.is_finite() {
        return None;
    }
    let lift = |point: FinitePoint2| {
        let point = point.get();
        FinitePoint3::new(
            origin
                .translated(*u_axis, point.u)
                .translated(v_axis, point.v),
        )
    };
    let poles = match nurbs.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => {
            let points = points
                .iter()
                .copied()
                .map(lift)
                .collect::<Option<Vec<_>>>()?;
            NurbsPoles3::Polynomial { points }
        }
        PcurveNurbsPoles::Rational { points } => {
            let points = points
                .iter()
                .map(|pole| {
                    Some(WeightedPole3 {
                        point: lift(pole.point)?,
                        weight: pole.weight,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            NurbsPoles3::Rational { points }
        }
    };
    let knots = nurbs.knots().clone();
    crate::nurbs::note_refusal(
        NurbsCurve::new(nurbs.degree(), knots, poles, nurbs.periodic()),
        refusal,
        format_args!(
            "e5 boundary curve lifted from the pcurve on surface record {surface_record_id}"
        ),
    )
}

fn e5_boundary_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    decoded_surface: &crate::families::e5::records::E5Surface,
    native_pcurve: &crate::families::e5::graph::E5Pcurve,
    pcurve: &PcurveGeometry,
    (range, endpoints): ([f64; 2], [Point3; 2]),
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(CurveGeometry, [f64; 2])>, cadmpeg_core::CodecError> {
    let surface = &decoded_surface.geometry;
    (|| -> Option<Result<(CurveGeometry, [f64; 2]), cadmpeg_core::CodecError>> {
        if !range.into_iter().all(f64::is_finite)
            || !endpoints.iter().copied().all(|point| point.is_finite())
        {
            return None;
        }
        let plane = match surface {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
            _ => None,
        };
        let columns =
            E5Arc::of(native_pcurve, decoded_surface).and_then(|arc| arc.ellipse_columns());
        if let (Some(plane), Some(columns)) = (plane, columns) {
            let (curve, phase) = plane_conic(plane, columns)?;
            let range = range.map(|angle| angle - phase);
            return Some(Ok((curve, crate::nurbs::canonical_periodic_range(range)?)));
        }
        if let (Some(plane_surface), PcurveGeometry::Nurbs { nurbs }) = (plane, pcurve) {
            let nurbs = e5_lift_plane_nurbs(
                plane_surface,
                nurbs,
                native_pcurve.surface_record_id(),
                refusal,
            )?;
            return Some(Ok((
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
                range,
            )));
        }
        let PcurveGeometry::Line(line_pcurve) = pcurve else {
            return None;
        };
        let direction = line_pcurve.direction().as_raw();
        let start_uv = match cadmpeg_ir::eval::finite_or_refusal(
            match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                ctx, pcurve, range[0],
            )) {
                Ok(value) => value,
                Err(error) => return Some(Err(error.into())),
            },
        ) {
            Ok(Some(point)) => point,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit.into())),
        };
        let end_uv = match cadmpeg_ir::eval::finite_or_refusal(
            match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                ctx, pcurve, range[1],
            )) {
                Ok(value) => value,
                Err(error) => return Some(Err(error.into())),
            },
        ) {
            Ok(Some(point)) => point,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit.into())),
        };

        let isoparametric = e5_isoparametric_direction(*direction);
        if let Some(procedure) = &decoded_surface.procedure {
            return e5_swept_isoparametric_curve(
                procedure,
                isoparametric?,
                [start_uv.get(), end_uv.get()],
                endpoints,
                refusal,
            )
            .map(Ok);
        }
        if let (SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)), Some(direction)) =
            (surface, isoparametric)
        {
            return e5_spline_isoparametric_curve(
                ctx,
                nurbs,
                direction,
                [start_uv.get(), end_uv.get()],
                refusal,
            )
            .transpose();
        }
        let circle = match isoparametric {
            Some(E5IsoparametricDirection::ConstantV) => {
                e5_constant_v_circle(surface, start_uv.as_raw().v)
            }
            Some(E5IsoparametricDirection::ConstantU) => {
                e5_constant_u_circle(surface, start_uv.as_raw().u)
            }
            None => None,
        };
        if let Some((center, radius, axis)) = circle {
            if !center.is_finite() || !axis.is_finite() || !radius.is_finite() || radius <= 0.0 {
                return None;
            }
            let span_direction = FinitePoint2::new(Point2::new(
                end_uv.as_raw().u - start_uv.as_raw().u,
                end_uv.as_raw().v - start_uv.as_raw().v,
            ))?;
            let mut choices = [None, None];
            for (index, axis) in [axis, axis.scale(-1.0)].into_iter().enumerate() {
                let ref_direction = cadmpeg_ir::geometry::derive_reference_direction(axis);
                let range = match circle_parameter_range_from_surface_branch(
                    ctx,
                    crate::assemble::CircleParameterRangeFromSurfaceBranchInputs {
                        surface,
                        center,
                        radius,
                        axis,
                        ref_direction,
                        start: endpoints[0],
                        end: endpoints[1],
                        pcurve_origin: start_uv,
                        pcurve_direction: span_direction,
                    },
                ) {
                    Ok(Some(range)) => range,
                    Ok(None) => continue,
                    Err(limit) => return Some(Err(limit.into())),
                };
                let Some(range) = crate::nurbs::canonical_periodic_range(range) else {
                    continue;
                };
                choices[index] = Some((axis, ref_direction, range));
            }
            let [first, second] = choices;
            let ((Some((axis, ref_direction, curve_range)), None)
            | (None, Some((axis, ref_direction, curve_range)))) = (first, second)
            else {
                return None;
            };
            return Some(Ok((
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                        center,
                        axis,
                        ref_direction,
                        radius,
                    )
                    .ok()?,
                )),
                curve_range,
            )));
        }

        if !(matches!(
            surface,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ) || (direction.u == 0.0
            && matches!(
                surface,
                SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_)
                )
            )))
        {
            return None;
        }
        e5_line_through(endpoints).map(Ok)
    })()
    .transpose()
}

fn e5_line_through(endpoints: [Point3; 2]) -> Option<(CurveGeometry, [f64; 2])> {
    let delta = endpoints[1].vector_from(endpoints[0]);
    let length = delta.x.hypot(delta.y).hypot(delta.z);
    if !length.is_finite() || length <= 0.0 {
        return None;
    }
    let direction = Vector3::new(delta.x / length, delta.y / length, delta.z / length);
    Some((
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(endpoints[0], direction).ok()?,
        )),
        [0.0, length],
    ))
}

/// The exact isoparametric curve of a spline surface, from `uv[0]` to `uv[1]`.
fn e5_spline_isoparametric_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &NurbsSurface,
    direction: E5IsoparametricDirection,
    uv: [Point2; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(CurveGeometry, [f64; 2])>, cadmpeg_core::CodecError> {
    let (axis, level, range) = match direction {
        E5IsoparametricDirection::ConstantU => {
            (SurfaceParameterAxis::U, uv[0].u, uv.map(|point| point.v))
        }
        E5IsoparametricDirection::ConstantV => {
            (SurfaceParameterAxis::V, uv[0].v, uv.map(|point| point.u))
        }
    };
    let Some(curve) = cadmpeg_ir::eval::nurbs_surface_isocurve(ctx, surface, axis, level)? else {
        return Ok(None);
    };
    Ok(e5_curve_from_to(
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        range,
        refusal,
        "e5 isoparametric boundary of a spline surface",
    ))
}

/// `curve` from the parameter `range[0]` to the parameter `range[1]`, over an
/// increasing range.
fn e5_curve_from_to(
    curve: CurveGeometry,
    range: [f64; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
    record: &str,
) -> Option<(CurveGeometry, [f64; 2])> {
    let ordered =
        crate::nurbs::canonical_model_curve_range(&curve, ordered_range(range), refusal, record)?;
    if range[0] < range[1] {
        return Some((curve, ordered));
    }
    crate::nurbs::reverse_curve_geometry(&curve, ordered, refusal, record)
}

/// The model-space curve of a chart line along one axis of an extrusion or a
/// revolution, from `uv[0]` to `uv[1]`.
fn e5_swept_isoparametric_curve(
    procedure: &crate::families::e5::records::E5Procedure,
    direction: E5IsoparametricDirection,
    uv: [Point2; 2],
    endpoints: [Point3; 2],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<(CurveGeometry, [f64; 2])> {
    if let (ProceduralSurfaceDefinition::Offset(_), E5IsoparametricDirection::ConstantU) =
        (&procedure.definition, direction)
    {
        let is_sweep = procedure
            .offset_base
            .as_ref()
            .and_then(|(_, base)| base.procedure.as_ref())
            .is_some_and(|base| {
                matches!(base.definition, ProceduralSurfaceDefinition::LinearSweep(_))
            });
        return is_sweep.then(|| e5_line_through(endpoints)).flatten();
    }
    let (_, profile) = procedure.directrix.as_ref()?;
    match (&procedure.definition, direction) {
        (ProceduralSurfaceDefinition::LinearSweep(_), E5IsoparametricDirection::ConstantU) => {
            e5_line_through(endpoints)
        }
        (ProceduralSurfaceDefinition::LinearSweep(sweep), E5IsoparametricDirection::ConstantV) => {
            let curve = e5_translated_curve(profile, sweep.direction().get().scale(uv[0].v))?;
            e5_curve_from_to(
                curve,
                uv.map(|point| point.u),
                refusal,
                "e5 profile of an extrusion boundary",
            )
        }
        (
            ProceduralSurfaceDefinition::AxisRevolution(sweep),
            E5IsoparametricDirection::ConstantV,
        ) => {
            let origin = sweep.axis_origin().get();
            let axis = *sweep.axis_direction().as_raw();
            let radial = e5_point_radial(origin, axis, endpoints[0]);
            let radius = radial.dot(radial).sqrt();
            let turn = uv[1].u - uv[0].u;
            let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                origin.translated(axis, e5_point_height(origin, axis, endpoints[0])),
                axis.scale(turn.signum()),
                radial.scale(1.0 / radius),
                radius,
            )
            .ok()?;
            Some((
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
                crate::nurbs::canonical_periodic_range([0.0, turn.abs()])?,
            ))
        }
        (
            ProceduralSurfaceDefinition::AxisRevolution(sweep),
            E5IsoparametricDirection::ConstantU,
        ) => {
            let axis = (sweep.axis_origin().get(), *sweep.axis_direction().as_raw());
            let curve = e5_turned_curve(profile, axis, uv[0].u)?;
            e5_curve_from_to(
                curve,
                uv.map(|point| point.v),
                refusal,
                "e5 profile of a revolution boundary",
            )
        }
        _ => None,
    }
}

fn e5_translated_curve(curve: &CurveGeometry, offset: Vector3) -> Option<CurveGeometry> {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
    let moved = |point: FinitePoint3| FinitePoint3::new(point.get().translated(offset, 1.0));
    Some(CurveGeometry::Solved(match curve.solved()? {
        SolvedCurveGeometry::Circle(circle) => SolvedCurveGeometry::Circle(CircleCurve::new(
            moved(circle.center())?,
            *circle.frame(),
            circle.radius(),
        )),
        SolvedCurveGeometry::Ellipse(ellipse) => SolvedCurveGeometry::Ellipse(EllipseCurve::new(
            moved(ellipse.center())?,
            *ellipse.frame(),
            ellipse.radii(),
        )),
        SolvedCurveGeometry::Nurbs(nurbs) => SolvedCurveGeometry::Nurbs(
            nurbs.map_control_points(|point| point.translated(offset, 1.0))?,
        ),
        _ => return None,
    }))
}

/// `point` turned by `angle` about the axis through `origin`.
fn e5_turned_point((origin, axis): (Point3, Vector3), angle: f64, point: Point3) -> Point3 {
    let radial = e5_point_radial(origin, axis, point);
    let foot = origin.translated(axis, e5_point_height(origin, axis, point));
    foot.translated(radial, angle.cos())
        .translated(axis.cross(radial), angle.sin())
}

fn e5_turned_curve(
    curve: &CurveGeometry,
    axis: (Point3, Vector3),
    angle: f64,
) -> Option<CurveGeometry> {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
    let moved = |point: Point3| e5_turned_point(axis, angle, point);
    let frame = |frame: &OrthonormalFrame3| {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let turned = |direction: Vector3| {
            let tip = e5_turned_point((origin, axis.1), angle, origin.translated(direction, 1.0));
            UnitVector3::normalized(tip.vector_from(origin))
        };
        OrthonormalFrame3::from_units(
            turned(*frame.axis().as_raw())?,
            turned(*frame.reference().as_raw())?,
        )
    };
    Some(CurveGeometry::Solved(match curve.solved()? {
        SolvedCurveGeometry::Circle(circle) => SolvedCurveGeometry::Circle(CircleCurve::new(
            FinitePoint3::new(moved(circle.center().get()))?,
            frame(circle.frame())?,
            circle.radius(),
        )),
        SolvedCurveGeometry::Ellipse(ellipse) => SolvedCurveGeometry::Ellipse(EllipseCurve::new(
            FinitePoint3::new(moved(ellipse.center().get()))?,
            frame(ellipse.frame())?,
            ellipse.radii(),
        )),
        SolvedCurveGeometry::Nurbs(nurbs) => {
            SolvedCurveGeometry::Nurbs(nurbs.map_control_points(moved)?)
        }
        _ => return None,
    }))
}

#[cfg(test)]
fn e5_occurrence_intersection_context(
    sides: &[(SurfaceId, PcurveGeometry, [f64; 2])],
) -> Option<IntcurveSupportContext> {
    let [left, right] = sides else {
        return None;
    };
    let tolerance = parameter_range_agreement_tolerance(left.2, right.2)?;
    if (left.2[0] - right.2[0]).abs() > tolerance || (left.2[1] - right.2[1]).abs() > tolerance {
        return None;
    }
    IntcurveSupportContext::without_discontinuities(
        [left, right].map(|side| IntcurveSupportSide {
            surface: Some(side.0.clone()),
            pcurve: Some(SupportPcurve::new(side.1.clone(), None)),
        }),
        left.2,
    )
    .ok()
}

fn e5_parameter_range_is_valid(range: [f64; 2]) -> bool {
    range.into_iter().all(f64::is_finite) && range[0] != range[1]
}

fn parameter_span_magnitudes(left: [f64; 2], right: [f64; 2]) -> (f64, f64, f64) {
    let left_span = (left[1] - left[0]).abs();
    let right_span = (right[1] - right[0]).abs();
    if left_span.is_finite() && right_span.is_finite() {
        (left_span, right_span, 1.0)
    } else {
        (
            (left[1] * 0.5 - left[0] * 0.5).abs(),
            (right[1] * 0.5 - right[0] * 0.5).abs(),
            2.0,
        )
    }
}

fn parameter_span_agreement(left: [f64; 2], right: [f64; 2]) -> Option<f64> {
    if !e5_parameter_range_is_valid(left) || !e5_parameter_range_is_valid(right) {
        return None;
    }
    let (left_span, right_span, scale_factor) = parameter_span_magnitudes(left, right);
    let parameter_scale = left_span.max(right_span);
    if parameter_scale == 0.0
        || (left_span - right_span).abs() > E5_PARAMETER_RELATIVE_TOLERANCE * parameter_scale
    {
        return None;
    }
    Some(E5_PARAMETER_RELATIVE_TOLERANCE * parameter_scale * scale_factor)
}

fn parameter_range_agreement_tolerance(left: [f64; 2], right: [f64; 2]) -> Option<f64> {
    if !left.into_iter().chain(right).all(f64::is_finite) {
        return None;
    }
    let (left_span, right_span, scale_factor) = parameter_span_magnitudes(left, right);
    let parameter_scale = left_span.max(right_span);
    if parameter_scale == 0.0
        || (left_span - right_span).abs() > E5_PARAMETER_RELATIVE_TOLERANCE * parameter_scale
        || (left[0] - right[0]).abs()
            > E5_PARAMETER_RELATIVE_TOLERANCE * parameter_scale * scale_factor
        || (left[1] - right[1]).abs()
            > E5_PARAMETER_RELATIVE_TOLERANCE * parameter_scale * scale_factor
    {
        return None;
    }
    Some(E5_PARAMETER_RELATIVE_TOLERANCE * parameter_scale * scale_factor)
}

fn e5_circle_carriers_have_same_ordered_sweep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    left: &CurveGeometry,
    left_range: [f64; 2],
    right: &CurveGeometry,
    right_range: [f64; 2],
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let (
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve_2)),
    ) = (left, right)
    else {
        return Ok(false);
    };
    let left_center = circle_curve.center().get();
    let left_axis = circle_curve.frame().axis().as_raw();
    let left_radius = circle_curve.radius().get();
    let right_center = circle_curve_2.center().get();
    let right_axis = circle_curve_2.frame().axis().as_raw();
    let right_radius = circle_curve_2.radius().get();
    if (left_center).distance(right_center) > E5_ENDPOINT_MATCH_TOLERANCE
        || (left_radius - right_radius).abs() > E5_ENDPOINT_MATCH_TOLERANCE
        || (*left_axis).dot(*right_axis) < 1.0 - E5_CARRIER_AXIS_COSINE_TOLERANCE
    {
        return Ok(false);
    }
    let left_span = left_range[1] - left_range[0];
    let right_span = right_range[1] - right_range[0];
    if left_span.signum() != right_span.signum()
        || parameter_span_agreement(left_range, right_range).is_none()
    {
        return Ok(false);
    }
    let Some(left_start) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, left, left_range[0]),
        )?)?
    else {
        return Ok(false);
    };
    let Some(left_end) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, left, left_range[1]),
        )?)?
    else {
        return Ok(false);
    };
    let Some(right_start) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, right, right_range[0]),
        )?)?
    else {
        return Ok(false);
    };
    let Some(right_end) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, right, right_range[1]),
        )?)?
    else {
        return Ok(false);
    };
    Ok(
        left_start.distance(right_start.get()) <= E5_ENDPOINT_MATCH_TOLERANCE
            && left_end.distance(right_end.get()) <= E5_ENDPOINT_MATCH_TOLERANCE,
    )
}

fn equivalent_e5_curve_carriers(left: &CurveGeometry, right: &CurveGeometry) -> bool {
    match (left, right) {
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve_2)),
        ) => {
            let left_origin = line_curve.origin().get();
            let left_direction = *line_curve.direction().as_raw();
            let right_origin = line_curve_2.origin().get();
            let right_direction = *line_curve_2.direction().as_raw();
            left_origin.distance(right_origin) <= 2e-3
                && left_direction.dot(right_direction) >= 1.0 - EPS_E5_DECODE_GEOMETRY
        }
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve_2)),
        ) => {
            let left_center = circle_curve.center().get();
            let left_axis = circle_curve.frame().axis().as_raw();
            let left_ref_direction = circle_curve.frame().reference().as_raw();
            let left_radius = circle_curve.radius().get();
            let right_center = circle_curve_2.center().get();
            let right_axis = circle_curve_2.frame().axis().as_raw();
            let right_ref_direction = circle_curve_2.frame().reference().as_raw();
            let right_radius = circle_curve_2.radius().get();
            (left_center).distance(right_center) <= 2e-3
                && (left_radius - right_radius).abs() <= 2e-3
                && (*left_axis).dot(*right_axis) >= 1.0 - EPS_E5_DECODE_GEOMETRY
                && (*left_ref_direction).dot(*right_ref_direction) >= 1.0 - EPS_E5_DECODE_GEOMETRY
        }
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(left)),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(right)),
        ) => left == right,
        _ => false,
    }
}

fn e5_constant_v_circle(surface: &SurfaceGeometry, v: f64) -> Option<(Point3, f64, Vector3)> {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            Some((origin.translated(*axis, v), radius, *axis))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            Some((
                origin.translated(*axis, v),
                (radius + v * half_angle.tan()).abs(),
                *axis,
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let center = sphere_surface.center().get();
            let axis = sphere_surface.frame().axis().as_raw();
            let radius = sphere_surface.radius().get();
            Some((
                center.translated(*axis, radius * v.sin()),
                radius * v.cos().abs(),
                *axis,
            ))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            Some((
                center.translated(*axis, minor_radius * v.sin()),
                (major_radius + minor_radius * v.cos()).abs(),
                *axis,
            ))
        }
        _ => None,
    }
}

fn e5_constant_u_circle(surface: &SurfaceGeometry, u: f64) -> Option<(Point3, f64, Vector3)> {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let center = sphere_surface.center().get();
            let axis = sphere_surface.frame().axis().as_raw();
            let ref_direction = sphere_surface.frame().reference().as_raw();
            let radius = sphere_surface.radius().get();
            let tangent = (*axis).cross(*ref_direction);
            let radial = (*ref_direction).scale(u.cos()) + tangent.scale(u.sin());
            Some((center, radius, (*axis).cross(radial)))
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let ref_direction = torus_surface.frame().reference().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let tangent = (*axis).cross(*ref_direction);
            let radial = (*ref_direction).scale(u.cos()) + tangent.scale(u.sin());
            Some((
                center.translated(radial, major_radius),
                minor_radius,
                (*axis).cross(radial),
            ))
        }
        _ => None,
    }
}

struct E5BodyPlan {
    record_id: u32,
    kind: BodyKind,
    components: Vec<Vec<u32>>,
}

fn e5_ownership_plan(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    topology: &crate::families::e5::graph::E5Topology,
    body_faces: &[(u32, Vec<u32>)],
) -> Result<Option<Vec<E5BodyPlan>>, cadmpeg_core::CodecError> {
    if body_faces.is_empty() || body_faces.iter().any(|(_, faces)| faces.is_empty()) {
        return Ok(None);
    }
    let mut body_by_face = HashMap::new();
    for (body, (_, faces)) in body_faces.iter().enumerate() {
        for face in faces {
            if body_by_face.contains_key(face) {
                return Ok(None);
            }
            body_by_face.insert(*face, body);
        }
    }
    let mut uses = ctx.alloc_filled(
        body_faces.len(),
        HashMap::<u32, usize>::new(),
        "catia_e5_body_uses",
    )?;
    let mut faces_by_body =
        ctx.alloc_filled(body_faces.len(), Vec::new(), "catia_e5_body_faces")?;
    let mut bodies_by_edge = HashMap::new();
    for &edge in topology.edges.keys() {
        bodies_by_edge.insert(edge, HashSet::new());
    }
    for face in &topology.faces {
        let Some(&body) = body_by_face.get(&face.record_id) else {
            return Ok(None);
        };
        faces_by_body[body].push(face);
        for edge in face
            .loops
            .iter()
            .flat_map(|loop_| loop_.members.iter().map(|member| member.edge_use))
        {
            let Some(edge_bodies) = bodies_by_edge.get_mut(&edge) else {
                return Ok(None);
            };
            edge_bodies.insert(body);
            if let Some(count) = uses[body].get_mut(&edge) {
                *count += 1;
            } else {
                uses[body].insert(edge, 1usize);
            }
        }
    }
    if body_by_face.len() != topology.faces.len()
        || bodies_by_edge.values().any(|bodies| bodies.len() != 1)
    {
        return Ok(None);
    }
    let mut plans = Vec::new();
    for (body, (record_id, faces)) in body_faces.iter().enumerate() {
        let mut face_indices = HashMap::new();
        for (index, &face) in faces.iter().enumerate() {
            face_indices.insert(face, index);
        }
        if face_indices.len() != faces.len() {
            return Ok(None);
        }
        let mut parents = UnionFind::new(faces.len());
        let mut first_face_by_edge = HashMap::<u32, usize>::new();
        for face in &faces_by_body[body] {
            let face_index = face_indices[&face.record_id];
            for edge in face
                .loops
                .iter()
                .flat_map(|loop_| loop_.members.iter().map(|member| member.edge_use))
            {
                if let Some(other) = first_face_by_edge.get_mut(&edge) {
                    parents.union(face_index, *other)?;
                    *other = face_index;
                } else {
                    first_face_by_edge.insert(edge, face_index);
                }
            }
        }
        let mut labels = HashMap::<usize, usize>::new();
        let mut components = Vec::<Vec<u32>>::new();
        let mut face_components = Vec::new();
        for (face_index, face) in faces.iter().copied().enumerate() {
            let root = parents.find(face_index)?;
            let component = if let Some(&existing) = labels.get(&root) {
                existing
            } else {
                let next = labels.len();
                labels.insert(root, next);
                next
            };
            face_components.push(component);
            if component == components.len() {
                components.push(Vec::new());
            }
            components[component].push(face);
        }
        let body_uses = &uses[body];
        let mut closed_components =
            ctx.alloc_filled(components.len(), true, "catia_e5_closed_components")?;
        let mut component_has_edges =
            ctx.alloc_filled(components.len(), false, "catia_e5_component_edges")?;
        for (&edge, &count) in body_uses {
            let component = face_components[first_face_by_edge[&edge]];
            component_has_edges[component] = true;
            closed_components[component] &= count == 2;
        }
        let closed_component_count = closed_components
            .iter()
            .zip(component_has_edges)
            .filter(|(closed, has_edges)| **closed && *has_edges)
            .count();
        let kind = if body_uses.values().any(|count| *count > 2)
            || (closed_component_count != 0 && closed_component_count != components.len())
        {
            BodyKind::General
        } else if closed_component_count == components.len() && !components.is_empty() {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        };
        plans.push(E5BodyPlan {
            record_id: *record_id,
            kind,
            components,
        });
    }
    Ok(Some(plans))
}

#[cfg(test)]
mod route_tests {
    mod body_ownership;
    mod edge_carriers;
    mod loop_admission;
    mod occurrence_ranges;
    mod orientation;
    mod plane_frames;

    use crate::assemble::{quintic_jet_pcurve, rational_pcurve_arc};
    use crate::families::e5::decode::{
        e5_boundary_curve, e5_circle_carriers_have_same_ordered_sweep, e5_native_uv_endpoints,
        e5_occurrence_intersection_context, e5_ownership_plan, e5_pcurve_on_surface,
        e5_stored_pcurve_reversed, equivalent_e5_curve_carriers, parameter_ranges_reversed,
        plan_e5_boundary, EPS_E5_DECODE_EXACT_GEOMETRY,
    };
    use crate::families::e5::tests::e5_loop_members;

    use crate::families::e5::graph::{
        E5BoundEntry, E5Bounds, E5Edge, E5Face, E5Loop, E5OrientedMember, E5Pcurve,
        E5PcurveJetSite, E5Topology,
    };
    use crate::families::e5::records::E5Surface;
    use crate::families::e5::support::{E5CurveSupport, E5CurveSupportKind, E5EdgeSupport};
    use crate::test_support::test_e5::affine_support;

    use cadmpeg_ir::document::CadIr;

    use cadmpeg_ir::geometry::{
        nurbs::NurbsSurface,
        pcurve::{PcurveGeometry, PcurveNurbs},
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{PointId, SurfaceId, VertexId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::topology::{BodyKind, Point, Vertex};
    use cadmpeg_ir::AnnotationBuilder;

    use crate::test_support::test_b5::{finite, finite_lane, finite_pair, point, positive};
    use std::collections::{BTreeMap, HashMap};

    /// Plan `topology` on `surface` with the vertices of `ir`, then transfer it.
    fn transferred(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        (ir, annotations): (
            &mut CadIr,
            &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
        ),
        topology: &E5Topology,
        surface: &E5Surface,
        admission: &mut super::FamilyEntityAdmission<'_, '_>,
    ) -> bool {
        let surface_for_ref =
            super::e5_surface_ids(std::slice::from_ref(surface)).expect("surface identity");
        let points = topology
            .vertex_refs
            .iter()
            .copied()
            .zip(
                ir.geometry
                    .points
                    .iter()
                    .map(|point| point.position().get()),
            )
            .collect();
        let boundary = plan_e5_boundary(
            ctx,
            topology,
            &surface_for_ref,
            &points,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("plan E5 boundary")
        .expect("boundary plan");
        super::transfer_e5_topology(
            ctx,
            (ir, annotations),
            topology,
            boundary,
            &surface_for_ref,
            admission,
            &mut Vec::new(),
        )
        .expect("transfer E5 topology")
    }

    /// The model point of a chart curve at `parameter`.
    fn e5_lift_chart_point(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        surface: &SurfaceGeometry,
        geometry: &PcurveGeometry,
        parameter: f64,
    ) -> Result<Option<Point3>, cadmpeg_core::CodecError> {
        let Some(uv) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
            )?)?
        else {
            return Ok(None);
        };
        let uv = uv.get();
        Ok(
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.u, uv.v),
            )?)?
            .map(cadmpeg_ir::units::FinitePoint3::get),
        )
    }

    fn fixture_carrier(
        geometry: &SurfaceGeometry,
        uv_scale: [cadmpeg_ir::scalar::FiniteReal; 2],
    ) -> E5Surface {
        E5Surface {
            pos: 0,
            record_id: 0,
            geometry: geometry.clone(),
            uv_scale,
            procedure: None,
            assumed_form: false,
        }
    }

    fn fixture_pcurve_on_surface(
        pcurve: &E5Pcurve,
        surface: &E5Surface,
        refusal: &mut crate::nurbs::LaneRefusals,
    ) -> Option<(PcurveGeometry, [f64; 2], [Point3; 2])> {
        crate::test_support::with_service_context(|ctx| {
            e5_pcurve_on_surface(ctx, pcurve, surface, None, &[], refusal)
        })
        .expect("compute the E5 pcurve on surface")
    }

    fn jet_pcurve(
        surface: u32,
        knots: Vec<f64>,
        multiplicities: Vec<u32>,
        points: Vec<[f64; 2]>,
        first_derivatives: Vec<[f64; 2]>,
        second_derivatives: Vec<[f64; 2]>,
        range: [f64; 2],
    ) -> E5Pcurve {
        E5Pcurve::Jet {
            surface,
            first_arc: 0,
            sites: E5PcurveJetSite::zip(
                knots.into_iter().map(finite).collect(),
                multiplicities,
                points.into_iter().map(finite_pair).collect(),
                first_derivatives.into_iter().map(finite_pair).collect(),
                second_derivatives.into_iter().map(finite_pair).collect(),
            ),
            range: finite_pair(range),
        }
    }

    #[test]
    fn e5_native_uv_endpoints_reject_nonfinite_results() {
        let line = E5Pcurve::Line {
            surface: 0,
            origin: finite_pair([f64::MAX, 0.0]),
            direction: finite_pair([f64::MAX, 0.0]),
            range: finite_pair([1.0, 2.0]),
        };
        assert!(crate::test_support::with_service_context(|ctx| {
            e5_native_uv_endpoints(ctx, &line, line.native_range())
        })
        .expect("compute the E5 native UV endpoints")
        .is_none());

        let circle = E5Pcurve::Circle {
            surface: 0,
            center: finite_pair([f64::MAX, 0.0]),
            arcs: [1, 1],
            radius: positive(f64::MAX),
            range: finite_pair([0.0, 1.0]),
            tail: finite_pair([0.0, 0.0]),
        };
        assert!(crate::test_support::with_service_context(|ctx| {
            e5_native_uv_endpoints(ctx, &circle, circle.native_range())
        })
        .expect("compute the E5 native UV endpoints")
        .is_none());
    }

    #[test]
    fn affine_bound_parameters_preserve_or_reverse_native_direction() {
        assert_eq!(
            parameter_ranges_reversed([0.0, 13.0], [0.0, 122.0]),
            Some(false)
        );
        assert_eq!(
            parameter_ranges_reversed([13.0, 0.0], [0.0, 122.0]),
            Some(true)
        );
        assert_eq!(
            parameter_ranges_reversed([0.0, 1e-200], [0.0, 1e-200]),
            Some(false)
        );
        assert_eq!(parameter_ranges_reversed([1.0, 1.0], [0.0, 1.0]), None);
        assert_eq!(
            parameter_ranges_reversed([0.0, f64::INFINITY], [0.0, 1.0]),
            None
        );
    }

    #[test]
    fn affine_bound_parameters_keep_direction_across_finite_wide_ranges() {
        assert_eq!(
            parameter_ranges_reversed([-f64::MAX, f64::MAX], [-f64::MAX, f64::MAX]),
            Some(false)
        );
        assert_eq!(
            parameter_ranges_reversed([f64::MAX, -f64::MAX], [-f64::MAX, f64::MAX]),
            Some(true)
        );
    }

    #[test]
    fn degenerate_bound_parameters_do_not_select_pcurve_direction() {
        let topology = E5Topology {
            bodies: Vec::new(),
            faces: Vec::new(),
            edges: BTreeMap::from([(
                1,
                E5Edge {
                    support: 0,
                    start_vertex: 0,
                    end_vertex: 0,
                    parameter_start: 10,
                    parameter_end: 11,
                },
            )]),
            pcurves: BTreeMap::from([(
                20,
                E5Pcurve::Line {
                    surface: 1,
                    origin: finite_pair([0.0, 0.0]),
                    direction: finite_pair([1.0, 0.0]),
                    range: finite_pair([0.0, 1.0]),
                },
            )]),
            bounds: BTreeMap::from([
                (
                    10,
                    E5Bounds {
                        entries: vec![E5BoundEntry {
                            representation: 20,
                            parameter: crate::test_support::test_b5::finite(1.0),
                            code: 1,
                        }],
                    },
                ),
                (
                    11,
                    E5Bounds {
                        entries: vec![E5BoundEntry {
                            representation: 20,
                            parameter: crate::test_support::test_b5::finite(1.0),
                            code: 1,
                        }],
                    },
                ),
            ]),
            curve_supports: BTreeMap::new(),
            vertex_refs: Vec::new(),
        };

        assert_eq!(
            crate::test_support::with_service_context(|_ctx| e5_stored_pcurve_reversed(
                &topology,
                1,
                20,
                [0.0, 1.0],
                [0.0, 1.0]
            )),
            None
        );
    }

    #[test]
    fn boundary_planning_rejects_degenerate_occurrence_direction() {
        let surface = E5Surface {
            pos: 0,
            record_id: 100,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let topology = E5Topology {
            bodies: Vec::new(),
            faces: vec![E5Face {
                record_id: 1,
                surface: 100,
                trailer_sign: crate::families::e5::graph::Sign::Positive,
                loops: vec![E5Loop {
                    record_id: 2,
                    surface: 100,
                    members: e5_loop_members(&[20], &[200], &[false]),
                    oriented_members: Some(vec![E5OrientedMember {
                        serialized_index: 0,
                        reversed: false,
                    }]),
                    outer: true,
                    absolute_orientation: crate::families::e5::graph::Sign::Positive,
                }],
            }],
            edges: BTreeMap::from([(
                200,
                E5Edge {
                    support: 300,
                    start_vertex: 400,
                    end_vertex: 401,
                    parameter_start: 500,
                    parameter_end: 501,
                },
            )]),
            pcurves: BTreeMap::from([(
                20,
                E5Pcurve::Line {
                    surface: 100,
                    origin: finite_pair([0.0, 0.0]),
                    direction: finite_pair([1.0, 0.0]),
                    range: finite_pair([0.0, 1.0]),
                },
            )]),
            bounds: BTreeMap::from([
                (
                    500,
                    E5Bounds {
                        entries: vec![E5BoundEntry {
                            representation: 20,
                            parameter: crate::test_support::test_b5::finite(0.0),
                            code: 1,
                        }],
                    },
                ),
                (
                    501,
                    E5Bounds {
                        entries: vec![E5BoundEntry {
                            representation: 20,
                            parameter: crate::test_support::test_b5::finite(0.0),
                            code: 1,
                        }],
                    },
                ),
            ]),
            curve_supports: BTreeMap::from([(
                300,
                E5EdgeSupport::Read(E5CurveSupport {
                    kind: E5CurveSupportKind::Boundary {
                        reference_curve: 20,
                    },
                    range: finite_pair([0.0, 1.0]),
                }),
            )]),
            vertex_refs: vec![400, 401],
        };
        let surfaces = HashMap::from([(
            100,
            (
                SurfaceId::mint("catia:test:surface#surface".to_string())
                    .expect("identity grammar"),
                &surface,
            ),
        )]);
        let points = HashMap::from([
            (400, Point3::new(0.0, 0.0, 0.0)),
            (401, Point3::new(0.0, 0.0, 0.0)),
        ]);

        assert!(
            crate::test_support::with_service_context(|ctx| plan_e5_boundary(
                ctx,
                &topology,
                &surfaces,
                &points,
                &mut crate::nurbs::LaneRefusals::new()
            ))
            .expect("plan E5 boundary")
            .is_err()
        );
    }

    #[test]
    fn intersection_side_planning_withholds_ambiguous_degenerate_direction() {
        let surface = E5Surface {
            pos: 0,
            record_id: 100,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let line = || E5Pcurve::Line {
            surface: 100,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([0.001, 0.0]),
            range: finite_pair([0.0, 1.0]),
        };
        let topology = E5Topology {
            bodies: Vec::new(),
            faces: Vec::new(),
            edges: BTreeMap::from([(
                200,
                E5Edge {
                    support: 300,
                    start_vertex: 400,
                    end_vertex: 401,
                    parameter_start: 500,
                    parameter_end: 501,
                },
            )]),
            pcurves: BTreeMap::from([(20, line()), (21, line())]),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::from([(
                300,
                E5EdgeSupport::Read(affine_support([20, 21], finite_pair([0.0, 1.0]))),
            )]),
            vertex_refs: vec![400, 401],
        };
        let surfaces = HashMap::from([(
            100,
            (
                SurfaceId::mint("catia:test:surface#surface".to_string())
                    .expect("identity grammar"),
                &surface,
            ),
        )]);
        let points = HashMap::from([
            (400, Point3::new(0.0001, 0.0, 0.0)),
            (401, Point3::new(0.0004, 0.0, 0.0)),
        ]);

        let plan = crate::test_support::with_service_context(|ctx| {
            plan_e5_boundary(
                ctx,
                &topology,
                &surfaces,
                &points,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("plan E5 boundary")
        .expect("boundary plan");
        assert!(plan.intersections.is_empty());
        assert!(plan.edge_curves.is_empty());
    }

    #[test]
    fn intersection_side_planning_retains_reference_facet_without_conflicting_intersection() {
        let surface = E5Surface {
            pos: 0,
            record_id: 100,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let topology = E5Topology {
            bodies: Vec::new(),
            faces: vec![
                E5Face {
                    record_id: 1,
                    surface: 100,
                    trailer_sign: crate::families::e5::graph::Sign::Positive,
                    loops: vec![E5Loop {
                        record_id: 2,
                        surface: 100,
                        members: e5_loop_members(&[20], &[200], &[false]),
                        oriented_members: Some(vec![E5OrientedMember {
                            serialized_index: 0,
                            reversed: false,
                        }]),
                        outer: true,
                        absolute_orientation: crate::families::e5::graph::Sign::Positive,
                    }],
                },
                E5Face {
                    record_id: 3,
                    surface: 100,
                    trailer_sign: crate::families::e5::graph::Sign::Positive,
                    loops: vec![E5Loop {
                        record_id: 4,
                        surface: 100,
                        members: e5_loop_members(&[21], &[200], &[false]),
                        oriented_members: Some(vec![E5OrientedMember {
                            serialized_index: 0,
                            reversed: false,
                        }]),
                        outer: true,
                        absolute_orientation: crate::families::e5::graph::Sign::Positive,
                    }],
                },
            ],
            edges: BTreeMap::from([(
                200,
                E5Edge {
                    support: 300,
                    start_vertex: 400,
                    end_vertex: 401,
                    parameter_start: 500,
                    parameter_end: 501,
                },
            )]),
            pcurves: BTreeMap::from([
                (
                    20,
                    E5Pcurve::Line {
                        surface: 100,
                        origin: finite_pair([0.0, 0.0]),
                        direction: finite_pair([1.0, 0.0]),
                        range: finite_pair([0.0, 1.0]),
                    },
                ),
                (
                    21,
                    E5Pcurve::Circle {
                        surface: 100,
                        center: finite_pair([0.5, 0.0]),
                        arcs: [1, 1],
                        radius: positive(0.5),
                        range: finite_pair([0.0, std::f64::consts::FRAC_PI_2]),
                        tail: finite_pair([0.0, 0.0]),
                    },
                ),
            ]),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::from([(
                300,
                E5EdgeSupport::Read(affine_support([20, 21], finite_pair([0.0, 1.0]))),
            )]),
            vertex_refs: vec![400, 401],
        };
        let surfaces = HashMap::from([(
            100,
            (
                SurfaceId::mint("catia:test:surface#surface".to_string())
                    .expect("identity grammar"),
                &surface,
            ),
        )]);
        let points = HashMap::from([
            (400, Point3::new(0.0, 0.0, 0.0)),
            (401, Point3::new(1.0, 0.0, 0.0)),
        ]);

        let plan = crate::test_support::with_service_context(|ctx| {
            plan_e5_boundary(
                ctx,
                &topology,
                &surfaces,
                &points,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget")
        .expect("boundary plan");
        assert!(plan.intersections.is_empty());
        assert!(!plan.surface_curves.contains_key(&200));
        let (reference, range) = plan.edge_curves.get(&200).expect("source reference facet");
        assert_eq!(*range, [0.0, 1.0]);
        assert!(matches!(
            reference,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ));

        // Equal circular loci do not make their rational UV parameters
        // affine in the exact analytic circle's angle parameter.
        let mut circular = topology;
        let circle = E5Pcurve::Circle {
            surface: 100,
            center: finite_pair([0.0, 0.0]),
            arcs: [1, 1],
            radius: positive(1.0),
            range: finite_pair([0.0, std::f64::consts::FRAC_PI_2]),
            tail: finite_pair([0.0, 0.0]),
        };
        circular.pcurves.insert(20, circle.clone());
        circular.pcurves.insert(21, circle);
        let points = HashMap::from([
            (400, Point3::new(1.0, 0.0, 0.0)),
            (401, Point3::new(0.0, 1.0, 0.0)),
        ]);
        let plan = crate::test_support::with_service_context(|ctx| {
            plan_e5_boundary(
                ctx,
                &circular,
                &surfaces,
                &points,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service budget")
        .expect("circular boundary plan");
        assert!(plan.intersections.is_empty());
        assert!(matches!(
            plan.edge_curves.get(&200),
            Some((CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)), _))
        ));
    }

    #[test]
    fn intersection_side_planning_walks_a_boundary_support_child() {
        let plane = |record_id, normal, u_axis| E5Surface {
            pos: 0,
            record_id,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    u_axis,
                )
                .expect("valid PlaneSurface fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let left = plane(
            100,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let right = plane(
            101,
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let line = |surface| E5Pcurve::Line {
            surface,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        };
        let topology = E5Topology {
            bodies: Vec::new(),
            faces: vec![
                E5Face {
                    record_id: 1,
                    surface: 100,
                    trailer_sign: crate::families::e5::graph::Sign::Positive,
                    loops: vec![E5Loop {
                        record_id: 2,
                        surface: 100,
                        members: e5_loop_members(&[20], &[200], &[false]),
                        oriented_members: Some(vec![E5OrientedMember {
                            serialized_index: 0,
                            reversed: false,
                        }]),
                        outer: true,
                        absolute_orientation: crate::families::e5::graph::Sign::Positive,
                    }],
                },
                E5Face {
                    record_id: 3,
                    surface: 101,
                    trailer_sign: crate::families::e5::graph::Sign::Positive,
                    loops: vec![E5Loop {
                        record_id: 4,
                        surface: 101,
                        members: e5_loop_members(&[21], &[200], &[false]),
                        oriented_members: Some(vec![E5OrientedMember {
                            serialized_index: 0,
                            reversed: false,
                        }]),
                        outer: true,
                        absolute_orientation: crate::families::e5::graph::Sign::Positive,
                    }],
                },
            ],
            edges: BTreeMap::from([(
                200,
                E5Edge {
                    support: 300,
                    start_vertex: 400,
                    end_vertex: 401,
                    parameter_start: 500,
                    parameter_end: 501,
                },
            )]),
            pcurves: BTreeMap::from([
                (20, line(100)),
                (21, line(101)),
                (40, line(100)),
                (41, line(101)),
            ]),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::from([
                (
                    300,
                    E5EdgeSupport::Read(affine_support([301, 41], finite_pair([0.0, 1.0]))),
                ),
                (
                    301,
                    E5EdgeSupport::Read(E5CurveSupport {
                        kind: E5CurveSupportKind::Boundary {
                            reference_curve: 40,
                        },
                        range: finite_pair([0.0, 1.0]),
                    }),
                ),
            ]),
            vertex_refs: vec![400, 401],
        };
        let surfaces = HashMap::from([
            (
                100,
                (
                    SurfaceId::mint("catia:test:surface#left".to_string())
                        .expect("identity grammar"),
                    &left,
                ),
            ),
            (
                101,
                (
                    SurfaceId::mint("catia:test:surface#right".to_string())
                        .expect("identity grammar"),
                    &right,
                ),
            ),
        ]);
        let points = HashMap::from([
            (400, Point3::new(0.0, 0.0, 0.0)),
            (401, Point3::new(1.0, 0.0, 0.0)),
        ]);
        let plan = crate::test_support::with_service_context(|ctx| {
            plan_e5_boundary(
                ctx,
                &topology,
                &surfaces,
                &points,
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("service resource budget")
        .expect("boundary plan");
        assert!(plan.intersections.contains_key(&200));
        assert!(matches!(
            plan.edge_curves.get(&200),
            Some((CurveGeometry::Solved(SolvedCurveGeometry::Line(_)), _))
        ));
    }

    #[test]
    fn a_sole_cofacet_occurrence_supplies_the_edge_curve_and_is_counted() {
        let plane = |record_id, normal, u_axis| E5Surface {
            pos: 0,
            record_id,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    normal,
                    u_axis,
                )
                .expect("valid PlaneSurface fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let co_facet = plane(
            101,
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let line = |surface| E5Pcurve::Line {
            surface,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, 1.0]),
        };
        let mut topology = E5Topology {
            bodies: Vec::new(),
            faces: vec![E5Face {
                record_id: 3,
                surface: 101,
                trailer_sign: crate::families::e5::graph::Sign::Positive,
                loops: vec![E5Loop {
                    record_id: 4,
                    surface: 101,
                    members: e5_loop_members(&[21], &[200], &[false]),
                    oriented_members: Some(vec![E5OrientedMember {
                        serialized_index: 0,
                        reversed: false,
                    }]),
                    outer: true,
                    absolute_orientation: crate::families::e5::graph::Sign::Positive,
                }],
            }],
            edges: BTreeMap::from([(
                200,
                E5Edge {
                    support: 300,
                    start_vertex: 400,
                    end_vertex: 401,
                    parameter_start: 500,
                    parameter_end: 501,
                },
            )]),
            pcurves: BTreeMap::from([(20, line(100)), (21, line(101))]),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::from([(
                300,
                E5EdgeSupport::Read(affine_support([20, 21], finite_pair([0.0, 1.0]))),
            )]),
            vertex_refs: vec![400, 401],
        };
        let surfaces = HashMap::from([(
            101,
            (
                SurfaceId::mint("catia:test:surface#cofacet".to_string())
                    .expect("identity grammar"),
                &co_facet,
            ),
        )]);
        let points = HashMap::from([
            (400, Point3::new(0.0, 0.0, 0.0)),
            (401, Point3::new(1.0, 0.0, 0.0)),
        ]);
        // Without its p-curve the first facet is a curve in model space.
        for in_chart in [true, false] {
            if !in_chart {
                topology.pcurves.remove(&20);
            }
            let plan = crate::test_support::with_service_context(|ctx| {
                plan_e5_boundary(
                    ctx,
                    &topology,
                    &surfaces,
                    &points,
                    &mut crate::nurbs::LaneRefusals::new(),
                )
            })
            .expect("service resource budget")
            .expect("boundary plan");
            assert!(plan.pcurves.contains_key(&21));
            assert!(!plan.intersections.contains_key(&200));
            assert!(matches!(
                plan.edge_curves.get(&200),
                Some((CurveGeometry::Solved(SolvedCurveGeometry::Line(_)), _))
            ));
            assert_eq!(plan.cofacet_curves, 1);
        }
    }

    #[test]
    fn e5_coedge_pcurve_use_composes_native_and_edge_direction() {
        let mut topology = E5Topology {
            bodies: Vec::new(),
            faces: vec![E5Face {
                record_id: 1,
                surface: 100,
                trailer_sign: crate::families::e5::graph::Sign::Positive,
                loops: vec![E5Loop {
                    record_id: 2,
                    surface: 100,
                    members: e5_loop_members(&[30], &[20], &[false]),
                    oriented_members: Some(vec![crate::families::e5::graph::E5OrientedMember {
                        serialized_index: 0,
                        reversed: false,
                    }]),
                    outer: true,
                    absolute_orientation: crate::families::e5::graph::Sign::Positive,
                }],
            }],
            edges: BTreeMap::from([(
                20,
                E5Edge {
                    support: 40,
                    start_vertex: 10,
                    end_vertex: 11,
                    parameter_start: 0,
                    parameter_end: 0,
                },
            )]),
            pcurves: BTreeMap::from([(
                30,
                E5Pcurve::Line {
                    surface: 100,
                    origin: finite_pair([1.0, 0.0]),
                    direction: finite_pair([-1.0, 0.0]),
                    range: finite_pair([0.0, 1.0]),
                },
            )]),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::from([(
                40,
                E5EdgeSupport::Read(E5CurveSupport {
                    kind: E5CurveSupportKind::Boundary {
                        reference_curve: 30,
                    },
                    range: finite_pair([0.0, 1.0]),
                }),
            )]),
            vertex_refs: vec![10, 11],
        };
        for (edge, start, end, pcurve, origin, direction) in [
            (21, 11, 12, 31, [1.0, 0.0], [-1.0, 1.0]),
            (22, 12, 10, 32, [0.0, 1.0], [0.0, -1.0]),
        ] {
            topology.edges.insert(
                edge,
                E5Edge {
                    support: pcurve + 10,
                    start_vertex: start,
                    end_vertex: end,
                    parameter_start: 0,
                    parameter_end: 0,
                },
            );
            topology.pcurves.insert(
                pcurve,
                E5Pcurve::Line {
                    surface: 100,
                    origin: finite_pair(origin),
                    direction: finite_pair(direction),
                    range: finite_pair([0.0, 1.0]),
                },
            );
            topology.curve_supports.insert(
                pcurve + 10,
                E5EdgeSupport::Read(E5CurveSupport {
                    kind: E5CurveSupportKind::Boundary {
                        reference_curve: pcurve,
                    },
                    range: finite_pair([0.0, 1.0]),
                }),
            );
        }
        topology.bodies.push(crate::families::e5::graph::E5Body {
            record_id: 99,
            skin: false,
            faces: vec![crate::families::e5::graph::E5BodyFace {
                record_id: 1,
                orientation: crate::families::e5::graph::Sign::Positive,
            }],
        });
        topology.vertex_refs.push(12);
        topology.faces[0].loops[0].members =
            e5_loop_members(&[30, 31, 32], &[20, 21, 22], &[false; 3]);
        topology.faces[0].loops[0].oriented_members = Some(
            (0..3)
                .map(|serialized_index| E5OrientedMember {
                    serialized_index,
                    reversed: false,
                })
                .collect(),
        );
        let mut ir = CadIr::empty();
        ir.geometry.points.extend([
            Point::new(
                PointId::mint("catia:test:point#point-10".to_string()).expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                PointId::mint("catia:test:point#point-11".to_string()).expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        ir.geometry.vertices.extend([
            Vertex {
                id: VertexId::mint("catia:test:vertex#vertex-10".to_string())
                    .expect("identity grammar"),
                point: PointId::mint("catia:test:point#point-10".to_string())
                    .expect("identity grammar"),
                tolerance: None,
            },
            Vertex {
                id: VertexId::mint("catia:test:vertex#vertex-11".to_string())
                    .expect("identity grammar"),
                point: PointId::mint("catia:test:point#point-11".to_string())
                    .expect("identity grammar"),
                tolerance: None,
            },
        ]);
        ir.geometry.points.push(Point::new(
            PointId::mint("catia:test:point#point-12".to_string()).expect("identity grammar"),
            point([0.0, 1.0, 0.0]),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: VertexId::mint("catia:test:vertex#vertex-12".to_string())
                .expect("identity grammar"),
            point: PointId::mint("catia:test:point#point-12".to_string())
                .expect("identity grammar"),
            tolerance: None,
        });
        let surface = crate::families::e5::records::E5Surface {
            pos: 0,
            record_id: 100,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let mut annotations = AnnotationBuilder::new();
        crate::test_support::with_service_context(|ctx| {
            let mut admission = super::FamilyEntityAdmission::new(ctx);
            assert!(transferred(
                ctx,
                (&mut ir, &mut annotations),
                &topology,
                &surface,
                &mut admission,
            ));
        });
        assert_eq!(
            ir.geometry.coedges[0].pcurves[0]
                .parameter_range
                .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints),
            Some([1.0, 0.0])
        );
        let vertex_uses = ir.geometry.loops[0].anchored_vertex_uses();
        assert_eq!(vertex_uses.len(), 3);
        let vertex_use = &vertex_uses[0];
        assert_eq!(
            vertex_use.vertex,
            VertexId::mint("catia:e5:v#1".to_string()).expect("identity grammar")
        );
        assert_eq!(vertex_use.after.as_str(), "catia:e5:coedge#2-0");
    }

    #[test]
    fn e5_ownership_requires_complete_bodies_and_partitions_face_components() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
            .expect("fixture fits input limit");
        let face = |record_id, edge_use| E5Face {
            record_id,
            surface: 100 + record_id,
            trailer_sign: crate::families::e5::graph::Sign::Positive,
            loops: vec![E5Loop {
                record_id: 200 + record_id,
                surface: 100 + record_id,
                members: e5_loop_members(&[300 + record_id], &[edge_use], &[false]),
                oriented_members: Some(vec![crate::families::e5::graph::E5OrientedMember {
                    serialized_index: 0,
                    reversed: false,
                }]),
                outer: true,
                absolute_orientation: crate::families::e5::graph::Sign::Positive,
            }],
        };
        let edge = || E5Edge {
            support: 20,
            start_vertex: 30,
            end_vertex: 31,
            parameter_start: 40,
            parameter_end: 41,
        };
        let topology = |faces: Vec<E5Face>, edges: Vec<u32>| E5Topology {
            bodies: Vec::new(),
            faces,
            edges: edges
                .into_iter()
                .map(|record_id| (record_id, edge()))
                .collect(),
            pcurves: BTreeMap::new(),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::new(),
            vertex_refs: Vec::new(),
        };

        let plan = e5_ownership_plan(
            &ctx,
            &topology(vec![face(1, 10)], vec![10]),
            &[(1, vec![1])],
        )
        .expect("build the E5 ownership plan")
        .expect("required invariant");
        assert_eq!(plan[0].kind, BodyKind::Sheet);
        assert_eq!(plan[0].components, vec![vec![1]]);

        let plan = e5_ownership_plan(
            &ctx,
            &topology(vec![face(1, 10), face(2, 10)], vec![10]),
            &[(1, vec![1, 2])],
        )
        .expect("build the E5 ownership plan")
        .expect("required invariant");
        assert_eq!(plan[0].kind, BodyKind::Solid);
        assert_eq!(plan[0].components, vec![vec![1, 2]]);

        let plan = e5_ownership_plan(
            &ctx,
            &topology(vec![face(1, 10), face(2, 11)], vec![10, 11]),
            &[(1, vec![1, 2])],
        )
        .expect("build the E5 ownership plan")
        .expect("required invariant");
        assert_eq!(plan[0].kind, BodyKind::Sheet);
        assert_eq!(plan[0].components, vec![vec![1], vec![2]]);

        let plan = e5_ownership_plan(
            &ctx,
            &topology(vec![face(1, 10), face(2, 10), face(3, 11)], vec![10, 11]),
            &[(1, vec![1, 2, 3])],
        )
        .expect("build the E5 ownership plan")
        .expect("required invariant");
        assert_eq!(plan[0].kind, BodyKind::General);
        assert_eq!(plan[0].components, vec![vec![1, 2], vec![3]]);

        assert!(e5_ownership_plan(
            &ctx,
            &topology(vec![face(1, 10), face(2, 10)], vec![10]),
            &[(1, vec![1]), (2, vec![2])],
        )
        .expect("build the E5 ownership plan")
        .is_none());
        assert!(e5_ownership_plan(
            &ctx,
            &topology(vec![face(1, 10)], vec![10, 11]),
            &[(1, vec![1])],
        )
        .expect("build the E5 ownership plan")
        .is_none());
        assert!(
            e5_ownership_plan(&ctx, &topology(Vec::new(), Vec::new()), &[])
                .expect("build the E5 ownership plan")
                .is_none()
        );
    }

    #[test]
    fn rational_arc_preserves_angular_parameterization() {
        let arc = rational_pcurve_arc(
            [2.0, -3.0],
            4.0,
            [0.0, std::f64::consts::PI],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record",
        )
        .expect("semicircle");
        for (parameter, expected) in [
            (0.0, [6.0, -3.0]),
            (std::f64::consts::FRAC_PI_2, [2.0, 1.0]),
            (std::f64::consts::PI, [-2.0, -3.0]),
        ] {
            let point = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &arc,
                parameter,
            )
            .expect("arc evaluation");
            assert!((point.u - expected[0]).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
            assert!((point.v - expected[1]).abs() < EPS_E5_DECODE_EXACT_GEOMETRY);
        }
    }

    #[test]
    fn rational_arc_rejects_unbounded_subdivision_counts() {
        assert!(rational_pcurve_arc(
            [0.0, 0.0],
            1.0,
            [0.0, 1.0e300],
            &mut crate::nurbs::LaneRefusals::new(),
            "test record"
        )
        .is_none());
    }

    #[test]
    fn e5_cylinder_isoparametric_boundary_lifts_to_circle_carrier() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("valid CylinderSurface fixture"),
        ));
        let pcurve = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                cadmpeg_ir::math::Point2::new(0.0, 3.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            )
            .expect("valid LinePcurve fixture"),
        );
        let native = crate::families::e5::graph::E5Pcurve::Line {
            surface: 0,
            origin: finite_pair([0.0, 3.0]),
            direction: finite_pair([1.0, 0.0]),
            range: finite_pair([0.0, std::f64::consts::FRAC_PI_2]),
        };
        let (curve, range) = crate::test_support::with_service_context(|ctx| {
            e5_boundary_curve(
                ctx,
                &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
                &native,
                &pcurve,
                (
                    [0.0, std::f64::consts::FRAC_PI_2],
                    [Point3::new(2.0, 0.0, 3.0), Point3::new(0.0, 2.0, 3.0)],
                ),
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("build the E5 boundary curve")
        .expect("cylinder boundary circle");
        assert!(
            matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))
                    if {
                        let center = circle_curve.center().get();
            let radius = circle_curve.radius().get();
                        center == Point3::new(0.0, 0.0, 3.0) && radius == 2.0
                    })
        );
        assert!(
            (range[1] - range[0] - std::f64::consts::FRAC_PI_2).abs()
                < EPS_E5_DECODE_EXACT_GEOMETRY
        );
    }

    #[test]
    fn e5_nearly_isoparametric_boundary_lifts_to_circle_carrier() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("valid CylinderSurface fixture"),
        ));
        let transverse_noise = f64::EPSILON;
        let pcurve = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 3.0),
                Point2::new(1.0, transverse_noise),
            )
            .expect("valid LinePcurve fixture"),
        );
        let native = crate::families::e5::graph::E5Pcurve::Line {
            surface: 0,
            origin: finite_pair([0.0, 3.0]),
            direction: finite_pair([1.0, transverse_noise]),
            range: finite_pair([0.0, std::f64::consts::FRAC_PI_2]),
        };
        let (curve, _) = crate::test_support::with_service_context(|ctx| {
            e5_boundary_curve(
                ctx,
                &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
                &native,
                &pcurve,
                (
                    [0.0, std::f64::consts::FRAC_PI_2],
                    [Point3::new(2.0, 0.0, 3.0), Point3::new(0.0, 2.0, 3.0)],
                ),
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("build the E5 boundary curve")
        .expect("near-isoparametric cylinder boundary circle");
        assert!(
            matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) if { circle_curve.radius().get() == 2.0 })
        );
    }

    #[test]
    fn e5_boundary_classification_is_scale_independent() {
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("valid CylinderSurface fixture"),
        ));
        let direction = 1e-200;
        let parameter_end = 1e200;
        assert!(matches!(
            super::e5_isoparametric_direction(Point2::new(direction, 0.0)),
            Some(super::E5IsoparametricDirection::ConstantV)
        ));
        let pcurve = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 3.0),
                Point2::new(1.0, 0.0),
            )
            .expect("valid LinePcurve fixture"),
        );
        let native = crate::families::e5::graph::E5Pcurve::Line {
            surface: 0,
            origin: finite_pair([0.0, 3.0]),
            direction: finite_pair([direction, 0.0]),
            range: finite_pair([0.0, parameter_end]),
        };
        let (curve, _) = crate::test_support::with_service_context(|ctx| {
            e5_boundary_curve(
                ctx,
                &fixture_carrier(&surface, finite_pair([1.0, 1.0])),
                &native,
                &pcurve,
                (
                    [0.0, direction * parameter_end],
                    [
                        Point3::new(2.0, 0.0, 3.0),
                        Point3::new(2.0 * 1.0f64.cos(), 2.0 * 1.0f64.sin(), 3.0),
                    ],
                ),
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("build the E5 boundary curve")
        .expect("cylinder boundary circle");
        assert!(
            matches!(curve, CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) if { circle_curve.radius().get() == 2.0 })
        );

        let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        ));
        let plane_pcurve = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
            .expect("valid LinePcurve fixture"),
        );
        let plane_native = crate::families::e5::graph::E5Pcurve::Line {
            surface: 0,
            origin: finite_pair([0.0, 0.0]),
            direction: finite_pair([direction, 0.0]),
            range: finite_pair([0.0, 1.0]),
        };
        let tiny_endpoint = Point3::new(direction, 0.0, 0.0);
        let (curve, range) = crate::test_support::with_service_context(|ctx| {
            e5_boundary_curve(
                ctx,
                &fixture_carrier(&plane, finite_pair([1.0, 1.0])),
                &plane_native,
                &plane_pcurve,
                (
                    [0.0, direction],
                    [Point3::new(0.0, 0.0, 0.0), tiny_endpoint],
                ),
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("build the E5 boundary curve")
        .expect("finite nonzero plane line");
        assert!(matches!(
            curve,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ));
        assert_eq!(range, [0.0, direction]);
    }

    mod boundary_cases;

    #[test]
    fn unreferenced_e5_surface_moves_to_the_unused_list() {
        let topology = E5Topology {
            bodies: Vec::new(),
            faces: Vec::new(),
            edges: BTreeMap::new(),
            pcurves: BTreeMap::new(),
            bounds: BTreeMap::new(),
            curve_supports: BTreeMap::new(),
            vertex_refs: Vec::new(),
        };
        let run = |_: &cadmpeg_core::decode::DecodeContext<'_>| {
            let mut ir = CadIr::empty();
            ir.geometry.surfaces.push(super::Surface {
                id: SurfaceId::compose(
                    &cadmpeg_ir::identity_namespace!("catia", "e5", "surf"),
                    0usize,
                ),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("valid test plane"),
                )),
                source_object: None,
            });
            let mut unused = Vec::new();
            super::prune_e5_unused_surfaces(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &topology,
                &HashMap::new(),
                (&BTreeMap::new(), &BTreeMap::new()),
                &mut unused,
            );
            Ok::<_, cadmpeg_core::CodecError>((ir.geometry.surfaces, unused))
        };
        let (surfaces, unused) =
            crate::test_support::with_service_context(run).expect("prune the unused E5 surfaces");
        assert!(surfaces.is_empty());
        assert_eq!(unused.len(), 1);
    }

    #[test]
    fn e5_jet_pcurve_lowers_onto_a_plane() {
        let surface = E5Surface {
            pos: 0,
            record_id: 7,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid plane fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        };
        let pcurve = jet_pcurve(
            7,
            vec![0.0, 1.0],
            vec![6, 6],
            vec![[0.0, 0.0], [1.0, 0.0]],
            vec![[1.0, 0.0]; 2],
            vec![[0.0, 0.0]; 2],
            [0.0, 1.0],
        );
        let run = |ctx: &cadmpeg_core::decode::DecodeContext<'_>| {
            e5_pcurve_on_surface(
                ctx,
                &pcurve,
                &surface,
                None,
                &[],
                &mut crate::nurbs::LaneRefusals::new(),
            )
        };
        assert!(crate::test_support::with_service_context(run)
            .expect("compute the E5 pcurve on surface")
            .is_some());
    }

    fn plane_surface() -> E5Surface {
        E5Surface {
            pos: 0,
            record_id: 7,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid plane fixture"),
            )),
            uv_scale: finite_pair([1.0, 1.0]),
            procedure: None,
            assumed_form: false,
        }
    }

    fn line_nurbs() -> E5Pcurve {
        E5Pcurve::Nurbs {
            surface: 7,
            degree: 1,
            knots: vec![finite(0.0), finite(0.0), finite(1.0), finite(1.0)],
            control_points: vec![finite_pair([0.0, 0.0]), finite_pair([10.0, 0.0])],
            weights: None,
            range: finite_pair([0.0, 1.0]),
        }
    }

    #[test]
    fn e5_sampled_inverse_recovers_an_off_grid_nurbs_parameter() {
        let surface = plane_surface();
        let pcurve = line_nurbs();
        let parameter = 0.5 + 0.5 / 64.0;
        let point = Point3::new(10.0 * parameter, 0.0, 0.0);
        let recovered = crate::test_support::with_service_context(|ctx| {
            super::e5_sampled_parameter_of_point(
                ctx,
                &pcurve,
                &surface,
                (point, super::E5_ENDPOINT_MATCH_TOLERANCE),
            )
        })
        .expect("invert the NURBS occurrence")
        .expect("off-grid NURBS parameter");
        assert!((recovered - parameter).abs() <= 1.0e-9);
    }

    #[test]
    fn e5_sampled_inverse_refines_a_near_grid_nurbs_parameter() {
        let surface = plane_surface();
        let pcurve = line_nurbs();
        let parameter = 0.5 + 1.0e-4;
        let point = Point3::new(10.0 * parameter, 0.0, 0.0);
        let recovered = crate::test_support::with_service_context(|ctx| {
            super::e5_sampled_parameter_of_point(
                ctx,
                &pcurve,
                &surface,
                (point, super::E5_ENDPOINT_MATCH_TOLERANCE),
            )
        })
        .expect("invert the NURBS occurrence")
        .expect("near-grid NURBS parameter");
        assert!((recovered - parameter).abs() <= 1.0e-9);
    }

    #[test]
    fn e5_sampled_inverse_keeps_a_sample_inside_the_lift_tolerance() {
        let surface = plane_surface();
        let pcurve = line_nurbs();
        let parameter = 0.5;
        let point = Point3::new(10.0 * parameter, 0.0, 0.0);
        let recovered = crate::test_support::with_service_context(|ctx| {
            super::e5_sampled_parameter_of_point(
                ctx,
                &pcurve,
                &surface,
                (point, super::E5_ENDPOINT_MATCH_TOLERANCE),
            )
        })
        .expect("invert the NURBS occurrence")
        .expect("on-grid NURBS parameter");
        assert_eq!(recovered, parameter);
    }

    #[test]
    fn e5_reversed_nurbs_occurrence_maps_a_subset_interval() {
        let surface = plane_surface();
        let pcurve = line_nurbs();
        let (geometry, _, _) = crate::test_support::with_service_context(|ctx| {
            e5_pcurve_on_surface(
                ctx,
                &pcurve,
                &surface,
                None,
                &[],
                &mut crate::nurbs::LaneRefusals::new(),
            )
        })
        .expect("decode the NURBS pcurve")
        .expect("NURBS pcurve geometry");
        let (oriented, mapped) = super::e5_oriented_occurrence_pcurve(
            &pcurve,
            &surface,
            &geometry,
            [0.1, 0.4],
            true,
            &mut crate::nurbs::LaneRefusals::new(),
            "e5 reversed subset occurrence",
        )
        .expect("reverse the NURBS occurrence");
        assert_eq!(mapped, [0.6, 0.9]);
        assert_ne!(oriented, geometry);
    }
}
