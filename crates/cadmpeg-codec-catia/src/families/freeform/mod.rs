// SPDX-License-Identifier: Apache-2.0
//! Freeform decode route composing a5a8 and consolidated NURBS record carriers.
//! Source face counts use FBB rows, surface rosters, census face identities,
//! and non-datum consolidated class-`5f` records outside axis-system groups.
//! Consolidated plane carriers supply support geometry without face ownership.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(in crate::families) mod owner_pcurves;
pub(in crate::families) mod standard_carriers;
pub(crate) mod surface_caches;
pub(in crate::families) mod weighted_edges;
mod weighted_plane;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::{u64_from_index, WorkBudget};
use cadmpeg_core::text::NamedCount;

use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::end_order::EndMisses;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::revolved::revolved_circle;
use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
use cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, RegionId, ShellId, SurfaceId, UnknownId, VertexId,
};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse, Point,
    Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;
use cadmpeg_ir::SourceObjectAssociation;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

mod bezier;
mod owned_patch;
mod parameter_cache;
pub(crate) mod rolling_ball_patch;
#[cfg(test)]
mod standard_carriers_tests;

use crate::admission::FamilyEntityAdmission;
use crate::analytic::ChartMap;
use crate::assemble::{
    annotate, give_up_faces, inadmissible_faces, link_payload_carriers,
    neutral_model_is_admissible, preserve_raw_payload, quintic_jet_pcurve,
};
use crate::assemble::{cgm_source, cgm_source_key};
use crate::container;
use crate::families::b5::graph::body_groups::B5BodyGroup;
use crate::families::b5::graph::controls::{
    B5EdgeTerminalControl, B5FramingControl, B5VertexIncidenceControl,
};
use crate::families::b5::graph::{
    counted_references, parameter_incidence, parse_edge, parse_face_record, parse_loop_record,
    parse_vertex_incidence_link, spline_pcurve, typed_records,
};
use crate::families::scan::FamilyScan;
use crate::families::FamilyOutput;
use crate::loss::CatiaLossCode;

const EPS_TORUS_FRAME: f64 = 1.0e-12;
/// The distance to the axis below which a revolved circle is centered on it.
const REVOLVED_CENTER_TOLERANCE_MM: f64 = 1.0e-6;
const EPS_LOCUS_ALIGNMENT: f64 = 1.0e-12;
// resource-cap: MAX_PATCH_RECORD_VISITS_PER_RECORD = 4
const MAX_PATCH_RECORD_VISITS_PER_RECORD: usize = 64;

fn interval_parameter([lo, hi]: [f64; 2], fraction: f64) -> f64 {
    if fraction == 0.0 {
        lo
    } else if fraction == 1.0 {
        hi
    } else {
        (hi - lo).mul_add(fraction, lo)
    }
}

#[derive(Clone)]
struct FreeformSurfaceCarrier {
    pos: usize,
    geometry: SurfaceGeometry,
    source_object: cadmpeg_ir::SourceObjectAssociation,
    source_tag: String,
}

#[derive(Clone)]
pub(super) struct ConsolidatedRevolutionBinding {
    pub(super) geometry: SurfaceGeometry,
    pub(super) profile_sweep: f64,
}

pub(super) fn append_consolidated_revolutions(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    resolved: &[crate::families::b2::records::B2ResolvedRevolution],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<Vec<ConsolidatedRevolutionBinding>, cadmpeg_core::CodecError> {
    let mut bindings = Vec::new();
    for carrier in resolved {
        let index = carrier.revolution_index;
        let revolution = &carrier.revolution;
        let profile = &carrier.profile;
        let direction_x = Vector3::from(revolution.profile_frame.axis().get());
        let direction_y = Vector3::from(revolution.profile_frame.reference().get());
        let axis = Vector3::from(revolution.axis.get());
        let origin = revolution.origin.get();
        let transverse_coordinate =
            origin.x * direction_x.x + origin.y * direction_x.y + origin.z * direction_x.z;
        let center = Point3::new(
            transverse_coordinate * direction_x.x
                + profile.center_pair[0] * direction_y.x
                + profile.center_pair[1] * axis.x,
            transverse_coordinate * direction_x.y
                + profile.center_pair[0] * direction_y.y
                + profile.center_pair[1] * axis.y,
            transverse_coordinate * direction_x.z
                + profile.center_pair[0] * direction_y.z
                + profile.center_pair[1] * axis.z,
        );
        let directrix = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!(
                "catia",
                "consolidated",
                "surface-revolution-directrix"
            ),
            index,
            CurveId::mint,
        )?;
        let Some(admitted_center) = FinitePoint3::new(center) else {
            continue;
        };
        let payload = cadmpeg_ir::geometry::analytic::CircleCurve::new(
            admitted_center,
            revolution.profile_frame.into(),
            profile.radius,
        );
        annotate(
            annotations,
            &directrix,
            "consolidated_b2_03_19",
            u64_from_index(profile.pos),
            format_args!("circle:{}", profile.record_id),
            Exactness::ByteExact,
        )?;
        admission.charge()?;
        ir.geometry.curves.push(Curve {
            source_object: Some(cgm_source("profile-circle", profile.record_id)?),
            ..Curve::new(
                directrix.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(payload)),
            )
        });
        let surface = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "consolidated", "surface-revolution-surface"),
            index,
            SurfaceId::mint,
        )?;
        let geometry = revolved_circle(
            admitted_center,
            profile.radius,
            (origin, revolution.axis.into()),
            revolution.profile_frame.reference().into(),
            REVOLVED_CENTER_TOLERANCE_MM,
        )
        .filter(|geometry| match geometry {
            SolvedSurfaceGeometry::Torus(torus) => {
                let along = torus.frame().reference().as_raw().dot(direction_y);
                (along.abs() - 1.0).abs() <= EPS_TORUS_FRAME
            }
            _ => true,
        })
        .map(SurfaceGeometry::Solved);
        annotate(
            annotations,
            &surface,
            "consolidated_b2_03_2d",
            u64_from_index(revolution.pos),
            format_args!("profile-reference:{}", revolution.profile_reference),
            Exactness::ByteExact,
        )?;
        let procedural_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "consolidated", "surface-revolution"),
            index,
            ProceduralSurfaceId::mint,
        )?;
        let unknown = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        admission.charge()?;
        admission.charge()?;
        ir.geometry
            .add_constructed(
                Surface::new(surface, geometry.clone().unwrap_or(unknown)),
                ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::Revolution(RevolutionSurfaceConstruction::legacy(
                        directrix,
                        (revolution.origin, revolution.axis.into()),
                        revolution.angular_interval,
                        Some(revolution.angular_range),
                        Some(revolution.profile_range),
                        false,
                        None,
                    )),
                    None,
                ),
            )
            .map_err(cadmpeg_core::CodecError::malformed)?;
        if let Some(geometry) = geometry {
            bindings.push(ConsolidatedRevolutionBinding {
                geometry,
                profile_sweep: (revolution.profile_range.upper()
                    - revolution.profile_range.lower())
                .abs()
                    / profile.radius.get(),
            });
        }
    }
    Ok(bindings)
}

fn typed_face_counts(
    records: &std::collections::BTreeMap<u32, crate::families::b5::graph::B5FaceRecord>,
    resolved_faces: &[crate::families::b5::graph::B5Face],
) -> Result<[usize; 4], cadmpeg_core::CodecError> {
    let resolved_ids = resolved_faces
        .iter()
        .map(|face| face.object_id)
        .collect::<std::collections::HashSet<_>>();
    let mut counts = [0_usize; 4];
    for face in records.values() {
        let slot = match face.terminal_control {
            Some(B5FramingControl::Control03) => 0,
            Some(B5FramingControl::Control05) => 1,
            None => 2,
        };
        counts[slot] = counts[slot].checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("typed face control count overflow")
        })?;
        if !resolved_ids.contains(&face.object_id) {
            counts[3] = counts[3].checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("unresolved typed face count overflow")
            })?;
        }
    }
    Ok(counts)
}

fn typed_multi_surface_face_count(graph: &crate::families::b5::graph::B5Graph) -> usize {
    graph
        .face_records
        .values()
        .filter(|face| {
            let Some(&carrier) = face.references.first() else {
                return false;
            };
            let Some(canonical_carrier) =
                crate::families::b5::graph::canonical_surface_id(&graph.surface_aliases, carrier)
            else {
                return false;
            };
            face.references[1..].iter().any(|reference| {
                graph.surfaces.contains_key(reference)
                    && crate::families::b5::graph::canonical_surface_id(
                        &graph.surface_aliases,
                        *reference,
                    )
                    .is_some_and(|candidate| candidate != canonical_carrier)
            })
        })
        .count()
}

fn loop_metadata_counts<'a>(
    records: impl Iterator<Item = &'a crate::families::b5::graph::B5Loop>,
) -> Result<[usize; 5], cadmpeg_core::CodecError> {
    let mut counts = [0_usize; 5];
    for loop_ in records {
        let index = match loop_.metadata.framing_controls {
            [B5FramingControl::Control03, B5FramingControl::Control03] => 0,
            [B5FramingControl::Control03, B5FramingControl::Control05] => 1,
            [B5FramingControl::Control05, B5FramingControl::Control03] => 2,
            [B5FramingControl::Control05, B5FramingControl::Control05] => 3,
        };
        counts[index] = counts[index].checked_add(1).ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("loop framing control count overflow")
        })?;
        if loop_.metadata.extension.is_some() {
            counts[4] = counts[4].checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("loop extension count overflow")
            })?;
        }
    }
    Ok(counts)
}

/// One give-up for each distinct class-`5f` face of a graph that does not close.
fn unclosed_face_losses(faces: &[u32]) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let faces = faces
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|object_id| {
            cadmpeg_ir::ids::Identity::compose(
                &cadmpeg_ir::identity_namespace!("catia", "b5", "face"),
                object_id,
            )
        });
    give_up_faces(
        faces,
        CatiaLossCode::TopologyB5GraphUnclosed,
        "the face/loop/pcurve/edge graph did not close",
    )
    .collect()
}

/// Non-datum class-`5f` consolidated face records outside axis-system groups.
fn consolidated_face_count(
    data: &[u8],
    sources: &[Vec<crate::wire::records::SourceExtent>],
    records: &[crate::wire::records::ConsolidatedRecord],
) -> usize {
    use crate::families::consolidated::allocation::AllocationJournal;
    use crate::families::freeform::owned_patch::sheet_group::shown_wires::{
        axis_system_carrier_start, is_axis_system_group,
    };
    use crate::wire::bytes::{allocation_reference, leading_count};
    use crate::wire::records::{ConsolidatedFamily as Family, ConsolidatedFrameFlag as Flag};
    use cadmpeg_core::decode::WorkBudget;
    // resource-cap: MAX_AXIS_MEMBER_READS_PER_RECORD = 4
    const MAX_AXIS_MEMBER_READS_PER_RECORD: usize = 16;
    const REF_BYTES: usize = 5;

    let candidates = records
        .iter()
        .enumerate()
        .filter(|(_, record)| {
            record.family() == Family::B && record.class() == 0x5f && record.flag() == Flag::Flag03
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return 0;
    }
    let journal = AllocationJournal::with_sources(data, sources, records);
    let Some(budget_limit) = records.len().checked_mul(MAX_AXIS_MEMBER_READS_PER_RECORD) else {
        return 0;
    };
    let budget = WorkBudget::new(budget_limit.max(1 << 12));
    let mut members_cache = std::collections::HashMap::<usize, Option<Vec<usize>>>::new();
    let mut members = |index: usize| -> Option<Vec<usize>> {
        if let Some(cached) = members_cache.get(&index) {
            return cached.clone();
        }
        let parsed = (|| {
            let record = records.get(index)?;
            let head = record.payload_prefix(data, sources, 3)?;
            let (count, mut at) = leading_count(&head)?;
            if !budget.charge_by(count) {
                return None;
            }
            let prefix_len = at.checked_add(count.checked_mul(REF_BYTES)?)?;
            let payload = record.payload_prefix(data, sources, prefix_len)?;
            (0..count)
                .map(|_| {
                    let target = journal
                        .resolve_reference(index, allocation_reference(&payload, &mut at)?)?;
                    journal.index(target.source_index(), target.source_range().start)
                })
                .collect()
        })();
        members_cache.insert(index, parsed.clone());
        parsed
    };
    let mut axis_faces = HashSet::new();
    let mut checked_sheets = HashSet::new();
    for (group, record) in records.iter().enumerate() {
        if !record.is_sheet_group() {
            continue;
        }
        let Some(carrier_start) = axis_system_carrier_start(records, group) else {
            continue;
        };
        let Some(mut group_members) = members(group) else {
            continue;
        };
        group_members.sort_unstable();
        group_members.dedup();
        for member in group_members {
            let sheet = &records[member];
            if sheet.family() != Family::B
                || sheet.class() != 0x61
                || sheet.flag() != Flag::Flag03
                || !checked_sheets.insert((group, member))
            {
                continue;
            }
            let Some(faces) = members(member) else {
                continue;
            };
            let is_axes = is_axis_system_group(records, carrier_start, &faces, |face| {
                members(face).and_then(|refs| refs.first().copied())
            });
            if is_axes {
                axis_faces.extend(faces);
            }
        }
    }
    candidates
        .into_iter()
        .filter(|index| !axis_faces.contains(index))
        .count()
}

pub(crate) fn try_decode_freeform_surfaces(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &FamilyScan,
    refusal: &mut crate::nurbs::LaneRefusals,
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
        let logical_streams = match container::logical_record_streams(ctx, scan) {
            Ok(streams) => streams,
            Err(error) => return Some(Err(error)),
        };
        let selection_budget = cadmpeg_core::decode::WorkBudget::new(
            crate::families::b5::graph::MAX_OBJECT_STREAM_SELECTION_WORK,
        );
        let shown_groups = admitted!(container::body_selection::shown(ctx, scan));
        let shown_ids = shown_groups
            .iter()
            .flatten()
            .filter_map(|&id| u32::try_from(id).ok())
            .collect::<std::collections::HashSet<_>>();
        let object_selection = crate::families::b5::graph::select_object_stream_population(
            &logical_streams,
            &shown_ids,
            Some(&selection_budget),
            Some(refusal),
        );
        let (
            object_stream_run_count,
            selected_object_stream_run_count,
            object_stream_selection_exhausted,
            object_source,
            object_frames,
            selected_object_records,
            body_groups,
            excluded_groups,
            census_object_records,
        ) = match object_selection {
            crate::families::b5::graph::ObjectStreamSelection::Exhausted { run_count } => (
                run_count,
                0,
                true,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                0,
                Vec::new(),
            ),
            crate::families::b5::graph::ObjectStreamSelection::Unselected {
                run_count,
                census_records,
            } => (
                run_count,
                0,
                false,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                0,
                census_records,
            ),
            crate::families::b5::graph::ObjectStreamSelection::Selected {
                source,
                frames,
                records,
                groups,
                excluded_groups,
                census_records,
                run_count,
            } => (
                run_count,
                1,
                false,
                source,
                frames,
                records,
                groups,
                excluded_groups,
                census_records,
            ),
        };
        drop(logical_streams);
        let sources = container::consolidated_record_sources(scan);
        let consolidated_records =
            match crate::wire::records::consolidated_records_in_sources(&scan.data, &sources) {
                Ok(records) => records,
                Err(error) => return Some(Err(error)),
            };
        let mut b5_graph = match crate::families::b5::graph::parse_from_records(
            ctx,
            &object_source,
            &selected_object_records,
            &object_frames,
            crate::families::b5::graph::B5GraphScope::Topology,
            refusal,
        ) {
            Ok(graph) => graph,
            Err(error) => return Some(Err(error)),
        };
        let face_terminal_controls = match b5_graph.as_ref() {
            Some(graph) => match graph
                .faces
                .iter()
                .try_fold([0_usize; 3], |mut counts, face| {
                    let slot = match face.terminal_control {
                        Some(B5FramingControl::Control03) => 0,
                        Some(B5FramingControl::Control05) => 1,
                        None => 2,
                    };
                    counts[slot] = counts[slot].checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("face terminal control count overflow")
                    })?;
                    Ok(counts)
                }) {
                Ok(counts) => Some(counts),
                Err(error) => return Some(Err(error)),
            },
            None => None,
        };
        let typed_face_counts = if let Some(graph) = &b5_graph {
            match typed_face_counts(&graph.face_records, &graph.faces) {
                Ok(counts) => Some(counts),
                Err(error) => return Some(Err(error)),
            }
        } else {
            let records = typed_records(&census_object_records, parse_face_record);
            if records.is_empty() {
                None
            } else {
                match typed_face_counts(&records, &[]) {
                    Ok(counts) => Some(counts),
                    Err(error) => return Some(Err(error)),
                }
            }
        };
        let typed_multi_surface_face_count = b5_graph
            .as_ref()
            .map(typed_multi_surface_face_count)
            .unwrap_or_default();
        let typed_edge_records = typed_records(&census_object_records, parse_edge);
        let edge_terminal_controls = if typed_edge_records.is_empty() {
            None
        } else {
            match typed_edge_records
                .values()
                .try_fold([0_usize; 8], |mut counts, edge| {
                    let index = match edge.terminal_control {
                        B5EdgeTerminalControl::Control01 => 0,
                        B5EdgeTerminalControl::Control02 => 1,
                        B5EdgeTerminalControl::Control21 => 2,
                        B5EdgeTerminalControl::Control22 => 3,
                        B5EdgeTerminalControl::Control25 => 4,
                        B5EdgeTerminalControl::Control26 => 5,
                        B5EdgeTerminalControl::Control29 => 6,
                        B5EdgeTerminalControl::Control2A => 7,
                    };
                    counts[index] = counts[index].checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("edge terminal control count overflow")
                    })?;
                    Ok(counts)
                }) {
                Ok(counts) => Some(counts),
                Err(error) => return Some(Err(error)),
            }
        };
        let typed_vertex_incidence_links =
            typed_records(&census_object_records, parse_vertex_incidence_link);
        let vertex_incidence_terminal_controls = if typed_vertex_incidence_links.is_empty() {
            None
        } else {
            match typed_vertex_incidence_links.values().try_fold(
                [0_usize; 2],
                |mut counts, link| {
                    let slot = match link.terminal_control {
                        B5VertexIncidenceControl::Control00 => 0,
                        B5VertexIncidenceControl::Control04 => 1,
                    };
                    counts[slot] = counts[slot].checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed(
                            "vertex incidence control count overflow",
                        )
                    })?;
                    Ok(counts)
                },
            ) {
                Ok(counts) => Some(counts),
                Err(error) => return Some(Err(error)),
            }
        };
        let resolved_loop_metadata_counts = match b5_graph.as_ref() {
            Some(graph) => match loop_metadata_counts(graph.loops.values()) {
                Ok(counts) => Some(counts),
                Err(error) => return Some(Err(error)),
            },
            None => None,
        };
        let typed_loop_records = typed_records(&census_object_records, parse_loop_record);
        let typed_loop_metadata_counts = if typed_loop_records.is_empty() {
            None
        } else {
            let counts = match loop_metadata_counts(typed_loop_records.values()) {
                Ok(counts) => counts,
                Err(error) => return Some(Err(error)),
            };
            Some((
                counts,
                typed_loop_records
                    .keys()
                    .filter(|id| {
                        b5_graph
                            .as_ref()
                            .is_none_or(|graph| !graph.loops.contains_key(id))
                    })
                    .count(),
            ))
        };
        let class_21_suffix_scalar_count = b5_graph.as_ref().map(|graph| {
            graph
                .pcurves
                .values()
                .filter(|pcurve| pcurve.class_21_suffix_scalar.is_some())
                .count()
        });
        let pcurves = typed_records(&census_object_records, spline_pcurve::parse);
        let typed_class_21_pcurve_count = pcurves.len();
        let typed_parameter_incidences = typed_records(&census_object_records, parameter_incidence);
        let typed_parameter_incidence_member_count = typed_parameter_incidences
            .values()
            .map(|incidence| incidence.lanes.len())
            .sum();
        let typed_vertex_incidence_rosters = typed_records(&census_object_records, |record| {
            counted_references(record, 0x05)
        });
        let typed_vertex_incidence_roster_member_count =
            typed_vertex_incidence_rosters.values().map(Vec::len).sum();
        let mut scoped_carrier_refusals = ScopedCarrierRefusals::default();
        let mut fallback_surfaces = if b5_graph.is_none() {
            match freeform_surface_carriers_scoped(
                ctx,
                &scan.data,
                &sources,
                &consolidated_records,
                &mut scoped_carrier_refusals,
            ) {
                Ok(surfaces) => Some(surfaces),
                Err(error) => return Some(Err(error)),
            }
        } else {
            None
        };
        let b2_nurbs_curves = crate::families::spline_record::space_splines_from_records(
            &scan.data,
            &consolidated_records,
            crate::wire::records::ConsolidatedFamily::B,
            refusal,
        );
        let b2_nurbs_curve_count = b2_nurbs_curves.len();
        let a5_nurbs_curves = crate::families::spline_record::space_splines_from_records(
            &scan.data,
            &consolidated_records,
            crate::wire::records::ConsolidatedFamily::A,
            refusal,
        );
        let a5_nurbs_curve_count = a5_nurbs_curves.len();
        let b2_spatial_circles = (crate::families::b2::records::b2_spatial_circles_from_records(
            &scan.data,
            &consolidated_records,
        ))
        .collect::<Vec<_>>();
        let b2_line_profile_count = crate::families::b2::records::b2_line_profiles_from_records(
            &scan.data,
            &consolidated_records,
        )
        .count();
        let resolved_consolidated_revolutions =
            crate::families::b2::records::b2_resolved_revolutions_with_refusals(
                &scan.data,
                &consolidated_records,
                Some(refusal),
            );
        let resolved_consolidated_revolution_count = resolved_consolidated_revolutions.len();
        let b2_spatial_circle_count = b2_spatial_circles.len();
        let no_a8_jets = if fallback_surfaces.as_ref().is_some_and(Vec::is_empty) {
            let jets = crate::families::a5a8::records::a8_freeform_curves(
                &scan.data,
                crate::families::object_frames::object_stream_frames(&scan.data),
            );
            jets.is_empty()
        } else {
            false
        };
        let b2_plane_carrier_count = crate::families::b2::records::b2_plane_carriers_from_records(
            &scan.data,
            &consolidated_records,
        )
        .len();
        let planar_two_edge_candidate = b2_plane_carrier_count == 1
            && [
                crate::wire::records::ConsolidatedFamily::A,
                crate::wire::records::ConsolidatedFamily::B,
            ]
            .into_iter()
            .map(|family| {
                crate::wire::records::family_pcurves_from_records(
                    &scan.data,
                    &consolidated_records,
                    family,
                )
                .len()
            })
            .sum::<usize>()
                == 2;
        if no_a8_jets
            && b2_nurbs_curves.is_empty()
            && a5_nurbs_curves.is_empty()
            && b2_spatial_circles.is_empty()
            && b2_line_profile_count == 0
            && resolved_consolidated_revolution_count == 0
            && !planar_two_edge_candidate
            && !owned_patch::has_sheet_group_root(&scan.data, &consolidated_records)
        {
            refusal.extend(scoped_carrier_refusals.unscoped);
            for notes in scoped_carrier_refusals.by_a5_offset.into_values() {
                refusal.extend(notes);
            }
            return None;
        }
        let mut ir = CadIr::empty();
        let mut admission = FamilyEntityAdmission::new(ctx);
        let mut annotations = AnnotationBuilder::new();
        let mut unknowns = Vec::new();
        let payload_id = admitted!(
            UnknownId::mint(("catia:payload:unknown#freeform").to_owned())
                .map_err(cadmpeg_core::CodecError::malformed)
        );
        let payload_index = match preserve_raw_payload(
            ctx,
            &mut unknowns,
            &mut annotations,
            scan,
            scan.variant,
            payload_id.clone(),
        ) {
            Ok(index) => index,
            Err(error) => return Some(Err(error)),
        };
        let census_face_object_ids = (census_object_records
            .iter()
            .filter(|record| crate::families::b5::graph::is_valid_face_record(record))
            .map(|record| record.object_id))
        .collect::<Vec<_>>();
        let payload_stream = if scan.brep.is_some() {
            "MainDataStream+SurfacicReps"
        } else {
            "CATPart"
        };
        let payload_annotations = || {
            let mut annotations = AnnotationBuilder::new().copy_transaction();
            annotate(
                &mut annotations,
                &payload_id,
                payload_stream,
                0,
                scan.variant.id(),
                Exactness::Unknown,
            )?;
            Ok::<_, cadmpeg_core::CodecError>(annotations)
        };
        let mut topology_ir = CadIr::empty();
        let mut topology_annotations = admitted!(payload_annotations());
        let (placed_faces, mut gauged_faces) = b5_graph
            .as_ref()
            .map(|graph| (graph.placed_faces(), graph.gauged_faces()))
            .unwrap_or_default();
        let mut gapped_vertices = BTreeSet::new();
        let b5_faces = match b5_graph.take() {
            Some(graph) if body_groups.is_empty() => {
                let faces = graph
                    .faces
                    .iter()
                    .map(|face| face.object_id)
                    .collect::<Vec<_>>();
                let transferred = admitted!(admission.attempt(|admission| {
                    let kept = crate::families::b5::transfer::transfer(
                        &mut topology_ir,
                        &mut topology_annotations,
                        &graph,
                        &payload_id,
                        refusal,
                        admission,
                    )? && neutral_model_is_admissible(ctx, &mut topology_ir, &unknowns)?;
                    Ok(kept.then_some(()))
                }))
                .is_some();
                gapped_vertices = graph.gapped_vertices();
                crate::families::b5::transfer::GroupTransfer {
                    transferred: if transferred { faces } else { Vec::new() },
                    refused: Vec::new(),
                    refused_alone: BTreeSet::new(),
                }
            }
            Some(mut graph) => {
                let mut groups = body_groups.iter().collect::<Vec<_>>();
                let mut inadmissible = Vec::new();
                let base_faces = graph.faces.clone();
                let base_loops = graph.loops.clone();
                let base_chart_senses = graph.chart_senses.clone();
                loop {
                    let mut attempt_refusal = crate::nurbs::LaneRefusals::new();
                    let attempt = ctx.scratch(object_source.len(), |scratch| {
                        let mut attempt_ir = CadIr::empty();
                        let mut attempt_annotations = payload_annotations()?;
                        let mut attempt_admission =
                            crate::admission::FamilyEntityAdmission::new(scratch);
                        let transfer = crate::families::b5::transfer::transfer_groups(
                            &mut attempt_ir,
                            &mut attempt_annotations,
                            &mut graph,
                            &groups,
                            &payload_id,
                            &mut attempt_refusal,
                            &mut attempt_admission,
                        )?;
                        let named_faces = if transfer.transferred.is_empty() {
                            None
                        } else {
                            inadmissible_faces(scratch, &mut attempt_ir, &unknowns)?
                        };
                        Ok((
                            transfer,
                            named_faces,
                            attempt_ir,
                            attempt_annotations,
                            attempt_admission.admitted(),
                        ))
                    });
                    let (
                        mut transfer,
                        named_faces,
                        attempt_ir,
                        attempt_annotations,
                        attempt_admitted,
                    ) = match attempt {
                        Ok(Ok(value)) => value,
                        Ok(Err(limit)) => return Some(Err(limit.into())),
                        Err(error) => return Some(Err(error)),
                    };
                    if let Some(faces) = named_faces {
                        let (kept, removed) =
                            groups
                                .into_iter()
                                .partition::<Vec<&B5BodyGroup>, _>(|group| {
                                    group.faces.iter().all(|&face| {
                                        crate::resource::compose_u32_id(
                                            &cadmpeg_ir::identity_namespace!("catia", "b5", "face"),
                                            face,
                                            FaceId::mint,
                                        )
                                        .is_ok_and(|id| !faces.contains(&id))
                                    })
                                });
                        if !removed.is_empty() {
                            inadmissible
                                .extend(removed.iter().flat_map(|group| group.faces.iter()));
                            let mut next_kept = Vec::new();
                            for group in kept {
                                if transfer.refused_alone.contains(&group.object_id) {
                                    inadmissible.extend(&group.faces);
                                } else {
                                    next_kept.push(group);
                                }
                            }
                            groups = next_kept;
                            graph.faces.clone_from(&base_faces);
                            graph.loops.clone_from(&base_loops);
                            graph.chart_senses.clone_from(&base_chart_senses);
                            continue;
                        }
                        transfer.refused.append(&mut transfer.transferred);
                    }
                    refusal.extend(attempt_refusal.take_notes());
                    if !transfer.transferred.is_empty() {
                        admitted!(admission
                            .charge_count(attempt_admitted, "admit CATIA B5 topology entity"));
                        topology_ir = attempt_ir;
                        topology_annotations = attempt_annotations;
                    }
                    transfer.refused.append(&mut inadmissible);
                    gapped_vertices = graph.gapped_vertices();
                    gauged_faces = graph.gauged_faces();
                    break transfer;
                }
            }
            None => crate::families::b5::transfer::GroupTransfer {
                transferred: Vec::new(),
                refused: body_groups
                    .iter()
                    .flat_map(|group| group.faces.iter().copied())
                    .collect(),
                refused_alone: BTreeSet::new(),
            },
        };
        let topology_transferred = !b5_faces.transferred.is_empty();
        let unclosed_faces = if body_groups.is_empty() && !topology_transferred {
            &census_face_object_ids
        } else {
            &b5_faces.refused
        };
        if topology_transferred {
            ir = topology_ir;
            annotations = topology_annotations.into_retained();
        }
        let mut owned_carriers = BTreeMap::new();
        if !topology_transferred {
            let surfaces = match fallback_surfaces.take() {
                Some(surfaces) => surfaces,
                None => {
                    match freeform_surface_carriers_scoped(
                        ctx,
                        &scan.data,
                        &sources,
                        &consolidated_records,
                        &mut scoped_carrier_refusals,
                    ) {
                        Ok(surfaces) => surfaces,
                        Err(error) => return Some(Err(error)),
                    }
                }
            };
            for (index, surface) in surfaces.into_iter().enumerate() {
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "a8", "surf"),
                    index,
                    SurfaceId::mint
                ));
                admitted!(annotate(
                    &mut annotations,
                    &id,
                    "object_stream_a8_03",
                    u64_from_index(surface.pos),
                    &surface.source_tag,
                    Exactness::ByteExact
                ));
                admitted!(admission.charge());
                owned_carriers.insert(surface.pos, ir.geometry.surfaces.len());
                ir.geometry.surfaces.push(Surface {
                    source_object: Some(surface.source_object),
                    ..Surface::new(id, surface.geometry)
                });
            }
        }
        if let Err(error) = append_consolidated_revolutions(
            &mut ir,
            &mut annotations,
            &resolved_consolidated_revolutions,
            &mut admission,
        ) {
            return Some(Err(error));
        }
        if let Err(error) = append_a8_rolling_ball_pools(
            &mut ir,
            &mut annotations,
            &scan.data,
            refusal,
            &mut admission,
        ) {
            return Some(Err(error));
        }
        owned_carriers.extend(admitted!(append_a5_rolling_ball_pools(
            &mut ir,
            &mut annotations,
            &scan.data,
            &sources,
            &consolidated_records,
            refusal,
            &mut admission,
        )));
        let consolidated_shown =
            if crate::families::b5::graph::body_groups::holds_group(&object_frames, &shown_ids) {
                None
            } else {
                shown_groups
            };
        let body_selection = container::body_selection::bind(scan, &sources, consolidated_shown);
        let owned_patch_outcome = if topology_transferred {
            owned_patch::OwnedPatchOutcome {
                loss: None,
                complete_exact: false,
                selection_resolved: false,
                shown_wires: None,
                referenced_tensors: std::collections::BTreeSet::new(),
            }
        } else {
            admitted!(owned_patch::append(
                &mut ir,
                &mut annotations,
                &owned_patch::Stream {
                    data: &scan.data,
                    sources: &sources,
                    records: &consolidated_records,
                    selection: body_selection.as_ref(),
                },
                &owned_carriers,
                refusal,
                &mut admission,
            ))
        };
        let owned_patch_loss = owned_patch_outcome.loss;
        let owned_patch_complete =
            owned_patch_outcome.complete_exact && census_face_object_ids.is_empty();
        refusal.extend(scoped_carrier_refusals.unscoped);
        extend_scoped_a5_refusals(
            refusal,
            scoped_carrier_refusals.by_a5_offset,
            owned_patch_outcome.selection_resolved || owned_patch_complete,
            owned_patch_complete,
            &owned_patch_outcome.referenced_tensors,
        );
        if owned_patch_complete {
            let referenced_surfaces = ir
                .geometry
                .faces
                .iter()
                .map(|face| face.surface.clone())
                .collect::<std::collections::BTreeSet<_>>();
            ir.geometry.surfaces.retain(|surface| {
                if referenced_surfaces.contains(&surface.id) {
                    true
                } else {
                    annotations.remove_entity(surface.id.as_str());
                    false
                }
            });
            let referenced_curves = ir
                .geometry
                .edges
                .iter()
                .filter_map(|edge| edge.carrier.curve().cloned())
                .collect::<std::collections::BTreeSet<_>>();
            ir.geometry.curves.retain(|curve| {
                if referenced_curves.contains(&curve.id) {
                    true
                } else {
                    annotations.remove_entity(curve.id.as_str());
                    false
                }
            });
        }
        if planar_two_edge_candidate {
            if let Err(error) = append_planar_two_edge_pool(
                &mut ir,
                &mut annotations,
                &scan.data,
                &consolidated_records,
                refusal,
                &mut admission,
            ) {
                return Some(Err(error));
            }
        }
        let mut standalone_wires = Vec::new();
        if !owned_patch_complete {
            let line_profiles = admitted!(consolidated_line_profiles(
                &scan.data,
                &consolidated_records,
                refusal,
            ));
            for profile in &line_profiles {
                let id = profile.curve.id.clone();
                standalone_wires.push((id, Some(profile.range), profile.pos));
            }
            if let Err(error) = append_consolidated_line_profiles(
                &mut ir,
                &mut annotations,
                line_profiles,
                &mut admission,
            ) {
                return Some(Err(error));
            }
        }
        if !owned_patch_complete {
            for curve in b2_nurbs_curves {
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "b2", "nurbs-curve"),
                    ir.geometry.curves.len(),
                    CurveId::mint
                ));
                admitted!(annotate(
                    &mut annotations,
                    &id,
                    "consolidated_b2_03_16",
                    u64_from_index(curve.pos),
                    format_args!("header_token:{:08x}", curve.header_token),
                    Exactness::ByteExact
                ));
                admitted!(admission.charge());
                ir.geometry.curves.push(Curve {
                    source_object: Some(admitted!(cgm_source_key(
                        "b2-nurbs-curve-frame",
                        format_args!("{:010}", curve.pos)
                    ))),
                    ..Curve::new(
                        id.clone(),
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.spline.nurbs)),
                    )
                });
                standalone_wires.push((id, curve.spline.range, curve.pos));
            }
            for curve in a5_nurbs_curves {
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "a5", "nurbs-curve"),
                    ir.geometry.curves.len(),
                    CurveId::mint
                ));
                admitted!(annotate(
                    &mut annotations,
                    &id,
                    "consolidated_a5_13_16",
                    u64_from_index(curve.pos),
                    format_args!("header_token:{:08x}", curve.header_token),
                    Exactness::ByteExact
                ));
                admitted!(admission.charge());
                ir.geometry.curves.push(Curve {
                    source_object: Some(admitted!(cgm_source_key(
                        "a5-nurbs-curve-frame",
                        format_args!("{:010}", curve.pos)
                    ))),
                    ..Curve::new(
                        id.clone(),
                        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve.spline.nurbs)),
                    )
                });
                standalone_wires.push((id, curve.spline.range, curve.pos));
            }
            for circle in b2_spatial_circles {
                let id = admitted!(crate::resource::compose_index_id(
                    &cadmpeg_ir::identity_namespace!("catia", "b2", "circle"),
                    ir.geometry.curves.len(),
                    CurveId::mint
                ));
                let parameter_range = [
                    circle.range.lower() / circle.radius.get(),
                    circle.range.upper() / circle.radius.get(),
                ];
                admitted!(annotate(
                    &mut annotations,
                    &id,
                    "consolidated_b2_03_0f",
                    u64_from_index(circle.pos),
                    format_args!(
                        "header_token:{:08x}:range:{:?}:chart_shift:{}",
                        circle.header_token,
                        circle.range.endpoints(),
                        circle.chart_shift.get()
                    ),
                    Exactness::ByteExact
                ));
                admitted!(admission.charge());
                ir.geometry.curves.push(Curve {
                    source_object: Some(admitted!(cgm_source_key(
                        "b2-spatial-circle-frame",
                        format_args!("{:010}", circle.pos)
                    ))),
                    ..Curve::new(
                        id.clone(),
                        CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                            cadmpeg_ir::geometry::analytic::CircleCurve::new(
                                circle.center,
                                circle.frame,
                                circle.radius,
                            ),
                        )),
                    )
                });
                standalone_wires.push((id, Some(parameter_range), circle.pos));
            }
        }
        let standalone_population = !topology_transferred
            && ir.geometry.surfaces.is_empty()
            && standalone_wires.len() == ir.geometry.curves.len()
            && !standalone_wires.is_empty();
        let shown_wires = owned_patch_outcome.shown_wires;
        let standalone_wires = standalone_wires
            .into_iter()
            .filter(|(_, _, position)| {
                shown_wires
                    .as_ref()
                    .is_none_or(|shown| shown.curves.contains(position))
            })
            .filter_map(|(id, range, position)| {
                if standalone_population && range.is_none() {
                    refusal.push_free_curve_limits(position);
                }
                Some((id, range?, position))
            })
            .collect::<Vec<_>>();
        let wire_topology_transferred = if standalone_population && !standalone_wires.is_empty() {
            match attach_standalone_wires(
                &mut ir,
                &mut annotations,
                &standalone_wires,
                &mut admission,
            ) {
                Ok(transferred) => transferred,
                Err(error) => return Some(Err(error)),
            }
        } else {
            false
        };
        let surface_roster_census = match scan.brep.as_deref() {
            Some(brep) => Some(admitted!(
                crate::families::standard::records::surface_roster_census(ctx, brep)
            )),
            None => None,
        };
        let source_face_count = scan
            .census
            .fbb_face_rows
            .max(
                surface_roster_census
                    .as_ref()
                    .map_or(0, |census| census.records),
            )
            .max(census_face_object_ids.len())
            .max(consolidated_face_count(
                &scan.data,
                &sources,
                &consolidated_records,
            ));
        let shown_wires_transferred =
            shown_wires
                .as_ref()
                .map_or(wire_topology_transferred, |shown| {
                    let wire_positions = standalone_wires
                        .iter()
                        .map(|(_, _, position)| *position)
                        .collect::<BTreeSet<_>>();
                    shown.unread_groups == 0
                        && shown.curves.is_subset(&wire_positions)
                        && (standalone_wires.is_empty() || wire_topology_transferred)
                });
        let face_graph_missing =
            standalone_population && source_face_count > ir.geometry.faces.len();
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        if !(standalone_population && (shown_wires_transferred || face_graph_missing))
            && !owned_patch_complete
        {
            if topology_transferred {
                let gauged = b5_faces
                    .transferred
                    .iter()
                    .copied()
                    .filter(|face| gauged_faces.contains(face))
                    .collect::<Vec<_>>();
                if !gauged.is_empty() {
                    losses.push(CatiaLossCode::TopologyB5GaugeSubstituted.note(format!(
                        "No b5 03 61 roster states the sense of these faces. The stored loop \
                         traversal and the opposite uses of shared edges select it, which does \
                         not establish an outward shell. b5 03 5f face records, by object id \
                         ({}): {}.",
                        gauged.len(),
                        NamedCount::of(&gauged)
                    )));
                }
                if let Some(body) = body_groups.iter().find(|body| !body.shown) {
                    losses.push(CatiaLossCode::TopologyB5HiddenBodyAssumed.note(format!(
                        "The visible-body list names no result body. The one body root of the \
                         object stream, b5 13 5b group {}, transferred as a hidden body.",
                        body.object_id
                    )));
                }
                if !gapped_vertices.is_empty() {
                    let vertices = gapped_vertices.iter().copied().collect::<Vec<_>>();
                    losses.push(CatiaLossCode::TopologyB5VertexGapAssumed.note(format!(
                        "The pcurves that meet at a vertex end more than 0.01 mm apart. The \
                         vertex is at the point that most of them share, or the first station \
                         when none agree within 0.001 mm, and its tolerance is the gap. b5 03 5d \
                         vertex records, by object id ({}): {}.",
                        vertices.len(),
                        NamedCount::of(&vertices)
                    )));
                }
                let placed = b5_faces
                    .transferred
                    .iter()
                    .copied()
                    .filter(|face| placed_faces.contains(face))
                    .collect::<Vec<_>>();
                if !placed.is_empty() {
                    losses.push(CatiaLossCode::GeometrySurfaceCopyAssumed.note(format!(
                        "A b5 03 3d record copies another surface under a rotation and a \
                         translation. b5 03 5f face records on such a surface, by object id \
                         ({}): {}.",
                        placed.len(),
                        NamedCount::of(&placed)
                    )));
                }
                losses.extend(unclosed_face_losses(unclosed_faces));
            } else if object_stream_selection_exhausted {
                let why = CatiaLossCode::TopologyObjectStreamWorkSliceExhausted.note(format!(
                    "The object-stream graph exceeds the bounded frame-index and \
                     record-materialization work slice; its topology remains native. The \
                     {object_stream_run_count} object runs stay inside retained record \
                     {payload_id}."
                ));
                if ir.geometry.faces.is_empty() {
                    given_up.push(admitted!(give_up_object_stream(
                        ctx,
                        scan,
                        &payload_id,
                        &why
                    )));
                } else {
                    losses.push(why);
                }
            } else if !ir.geometry.faces.is_empty() || unclosed_faces.is_empty() {
                losses.push((CatiaLossCode::TopologyB5GraphUnclosed).note(format!(
                    "Object-stream and consolidated NURBS carriers were decoded, but the \
             face/loop/pcurve/edge graph did not close. Unclosed b5 03 5f face records, by object \
             id ({}): {}. The records stay inside retained record {payload_id}.",
                    unclosed_faces.len(),
                    NamedCount::of(unclosed_faces)
                )));
            } else {
                losses.extend(unclosed_face_losses(unclosed_faces));
            }
        }
        if face_graph_missing {
            losses.push(CatiaLossCode::TopologyGraphNotBuilt.note(format!(
                "The source face population has at least \
                 {source_face_count} face(s) and {} face(s) were transferred. The face boundary \
                 graph was not built.",
                ir.geometry.faces.len(),
            )));
        }
        losses.extend(owned_patch_loss);
        if excluded_groups != 0 && (!body_groups.is_empty() || !topology_transferred) {
            losses.push(
                CatiaLossCode::TopologyUnselectedBodiesRetained
                    .note(format!(
                        "{excluded_groups} closed class-5b body group(s) of the object stream \
                         are not named by the visible-body list and were omitted under the \
                         assumption that each is an earlier state or a hidden body. The records \
                         stay inside retained record {payload_id}."
                    ))
                    .with_count(u64_from_index(excluded_groups)),
            );
        }
        if let Err(error) =
            link_payload_carriers(&ir, &mut unknowns[payload_index], &mut annotations)
        {
            return Some(Err(error));
        }
        let annotations = annotations.build();
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        coverage.record(
            crate::coverage::DECODED_OBJECT_STREAM_RUN_COUNT,
            object_stream_run_count,
        );
        coverage.record(
            crate::coverage::SELECTED_OBJECT_STREAM_RUN_COUNT,
            selected_object_stream_run_count,
        );
        let Some(unselected_object_stream_run_count) =
            object_stream_run_count.checked_sub(selected_object_stream_run_count)
        else {
            return Some(Err(cadmpeg_core::CodecError::malformed(
                "selected object stream run count exceeds decoded runs",
            )));
        };
        coverage.record(
            crate::coverage::UNSELECTED_OBJECT_STREAM_RUN_COUNT,
            unselected_object_stream_run_count,
        );
        coverage.record(
            crate::coverage::EXHAUSTED_OBJECT_STREAM_SELECTION_COUNT,
            usize::from(object_stream_selection_exhausted),
        );
        if let Some(census) = surface_roster_census.filter(|_| !wire_topology_transferred) {
            coverage.record(crate::coverage::CLOSED_SURFACE_ROSTER_COUNT, census.rosters);
            coverage.record(
                crate::coverage::CLOSED_SURFACE_ROSTER_RECORD_COUNT,
                census.records,
            );
            coverage.record(
                crate::coverage::SUPPORTED_SURFACE_ROSTER_COUNT,
                census.supported_rosters,
            );
            coverage.record(
                crate::coverage::SUPPORTED_SURFACE_ROSTER_RECORD_COUNT,
                census.supported_records,
            );
        }
        coverage.record(
            crate::coverage::DECODED_B2_NURBS_CURVE_COUNT,
            b2_nurbs_curve_count,
        );
        coverage.record(
            crate::coverage::DECODED_A5_NURBS_CURVE_COUNT,
            a5_nurbs_curve_count,
        );
        coverage.record(
            crate::coverage::DECODED_B2_SPATIAL_CIRCLE_COUNT,
            b2_spatial_circle_count,
        );
        coverage.record(
            crate::coverage::ATTACHED_STANDALONE_WIRE_EDGE_COUNT,
            if wire_topology_transferred {
                standalone_wires.len()
            } else {
                0
            },
        );
        if let Some([control_03, control_05, uncounted]) = face_terminal_controls {
            coverage.record(
                crate::coverage::RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT,
                control_03,
            );
            coverage.record(
                crate::coverage::RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT,
                control_05,
            );
            coverage.record(
                crate::coverage::RESOLVED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT,
                uncounted,
            );
        }
        if topology_transferred {
            coverage.record(
                crate::coverage::TRANSFERRED_OBJECT_STREAM_FACE_COUNT,
                ir.geometry.faces.len(),
            );
            coverage.record(
                crate::coverage::TRANSFERRED_OBJECT_STREAM_LOOP_COUNT,
                ir.geometry.loops.len(),
            );
        }
        if let Some([control_03, control_05, uncounted, unresolved]) = typed_face_counts {
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT,
                control_03,
            );
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT,
                control_05,
            );
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT,
                uncounted,
            );
            coverage.record(
                crate::coverage::TYPED_UNRESOLVED_OBJECT_STREAM_FACE_COUNT,
                unresolved,
            );
        }
        if typed_multi_surface_face_count != 0 {
            coverage.record(
                crate::coverage::TYPED_MULTI_SURFACE_OBJECT_STREAM_FACE_COUNT,
                typed_multi_surface_face_count,
            );
        }
        if let Some(counts) = edge_terminal_controls {
            for (key, count) in [
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_01_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_02_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_21_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_22_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_25_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_26_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_29_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_2A_COUNT,
            ]
            .into_iter()
            .zip(counts)
            {
                coverage.record(key, count);
            }
        }
        if let Some([control_00, control_04]) = vertex_incidence_terminal_controls {
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_00_COUNT,
                control_00,
            );
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_04_COUNT,
                control_04,
            );
        }
        if let Some([controls_03_03, controls_03_05, controls_05_03, controls_05_05, extended]) =
            resolved_loop_metadata_counts
        {
            for (key, count) in [
                (
                    crate::coverage::RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_03_COUNT,
                    controls_03_03,
                ),
                (
                    crate::coverage::RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_05_COUNT,
                    controls_03_05,
                ),
                (
                    crate::coverage::RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_03_COUNT,
                    controls_05_03,
                ),
                (
                    crate::coverage::RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT,
                    controls_05_05,
                ),
            ] {
                coverage.record(key, count);
            }
            coverage.record(
                crate::coverage::RESOLVED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT,
                extended,
            );
        }
        if let Some((counts, unresolved)) = typed_loop_metadata_counts {
            for (key, count) in [
                crate::coverage::TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_03_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_05_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_03_COUNT,
                crate::coverage::TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT,
            ]
            .into_iter()
            .zip(counts[..4].iter().copied())
            {
                coverage.record(key, count);
            }
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT,
                counts[4],
            );
            coverage.record(
                crate::coverage::TYPED_UNRESOLVED_OBJECT_STREAM_LOOP_COUNT,
                unresolved,
            );
        }
        if let Some(count) = class_21_suffix_scalar_count {
            coverage.record(
                crate::coverage::RESOLVED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT,
                count,
            );
        }
        if typed_class_21_pcurve_count != 0 {
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT,
                typed_class_21_pcurve_count,
            );
        }
        if !typed_parameter_incidences.is_empty() {
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_PARAMETER_INCIDENCE_COUNT,
                typed_parameter_incidences.len(),
            );
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_PARAMETER_INCIDENCE_MEMBER_COUNT,
                typed_parameter_incidence_member_count,
            );
        }
        if !typed_vertex_incidence_rosters.is_empty() {
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_ROSTER_COUNT,
                typed_vertex_incidence_rosters.len(),
            );
            coverage.record(
                crate::coverage::TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_ROSTER_MEMBER_COUNT,
                typed_vertex_incidence_roster_member_count,
            );
        }
        Some(Ok(FamilyOutput {
            ir,
            report: {
                let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                    cadmpeg_core::decode::DecodeDepth::Design,
                    true,
                ));
                body.coverage = coverage;
                body.losses = losses;
                body
            },
            annotations,
            unknowns,
            given_up,
            admitted_model_entities: admission.admitted(),
            face_families: crate::face_family::FaceFamilies::default(),
        }))
    })()
    .transpose()
}

fn give_up_object_stream(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &FamilyScan,
    payload: &UnknownId,
    why: &cadmpeg_ir::report::loss::LossNote,
) -> Result<cadmpeg_ir::unknown::part::GivenUpPart, cadmpeg_core::CodecError> {
    use cadmpeg_ir::unknown::part::{DecodeParts, Part};
    let (bytes, stream) = match scan.brep.as_ref() {
        Some(brep) => (brep.as_slice(), "MainDataStream+SurfacicReps"),
        None => (scan.data.as_ref(), "CATPart"),
    };
    let part = Part::at(
        "catia",
        OBJECT_STREAM_PART,
        0,
        bytes,
        [cadmpeg_core::decode::ArenaClass::Model],
    )
    .in_stream(cadmpeg_ir::stream_name!("catia:").with_suffix(stream))
    .contained_in(cadmpeg_ir::ids::Identity::from(payload.clone()))
    .digest_only();
    ctx.give_up_part(
        part,
        cadmpeg_ir::unknown::part::Cause::Undecoded,
        cadmpeg_core::CodecError::NotImplemented(format!("{}: {}", why.code, why.message)),
    )
}

/// The part an object stream is (`catia.md`, Partial decode).
const OBJECT_STREAM_PART: &str = "object-stream";

const EPS_CLOSED_WIRE_RANGE: f64 = 1.0e-9;

fn is_closed_traversal(geometry: &CurveGeometry, [start, end]: [f64; 2]) -> bool {
    let Some(solved) = geometry.solved() else {
        return false;
    };
    let Some(domain) = solved.closed_traversal_range() else {
        return false;
    };
    let width = domain.upper() - domain.lower();
    let slack = EPS_CLOSED_WIRE_RANGE * width;
    (end - start - width).abs() <= slack
        && (solved.period().is_some() || (start - domain.lower()).abs() <= slack)
}

fn attach_standalone_wires(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    wires: &[(CurveId, [f64; 2], usize)],
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<bool, cadmpeg_core::CodecError> {
    let mut plans = Vec::new();
    let curves = ir
        .geometry
        .curves
        .iter()
        .map(|curve| (&curve.id, &curve.geometry))
        .collect::<HashMap<_, _>>();
    for (index, (curve_id, range, pos)) in wires.iter().enumerate() {
        let Some(&geometry) = curves.get(curve_id) else {
            return Ok(false);
        };
        let Some(start) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(admission.context(), geometry, range[0]),
            )?)?
        else {
            return Ok(false);
        };
        let Some(end) =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(admission.context(), geometry, range[1]),
            )?)?
        else {
            return Ok(false);
        };
        let closed = is_closed_traversal(geometry, *range)
            && start.distance(end.get()) <= ir.tolerances.linear.get();
        let Ok(carrier) = cadmpeg_ir::topology::EdgeCarrier::new(
            Some(curve_id.clone()),
            (!closed).then_some(*range),
        ) else {
            return Ok(false);
        };
        plans.push((index, carrier, *pos, (!closed).then_some([start, end])));
    }
    let body_id = BodyId::mint("catia:freeform:wire-body#0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let region_id = RegionId::mint("catia:freeform:wire-region#0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let shell_id = ShellId::mint("catia:freeform:wire-shell#0".to_owned())
        .map_err(cadmpeg_core::CodecError::malformed)?;
    if plans.is_empty() {
        return Ok(false);
    }
    for key in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
    ] {
        annotate(
            annotations,
            &key,
            "consolidated_curve_wire",
            None,
            "standalone_wire_owner",
            Exactness::Inferred,
        )?;
    }
    let mut edge_ids = Vec::new();
    let mut vertices = PointGrid::<Point3, 3>::new(ir.tolerances.linear.get());
    let mut vertex_ids = Vec::<VertexId>::new();
    for (index, carrier, pos, ends) in plans {
        let mut derive = |key: cadmpeg_ir::annotations::AnnotationKey| {
            annotate(
                annotations,
                &key,
                "consolidated_curve_wire",
                u64_from_index(pos),
                "curve_domain_endpoint",
                Exactness::Derived,
            )
        };
        let mut vertex = |side: &str, position: FinitePoint3| {
            if let Some(known) = vertices.first_near(position.get()) {
                return Ok(vertex_ids[known].clone());
            }
            let point = PointId::mint(format!("catia:freeform:wire-point#{index}:{side}"))
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let id = VertexId::mint(format!("catia:freeform:wire-vertex#{index}:{side}"))
                .map_err(cadmpeg_core::CodecError::malformed)?;
            derive((&point).into())?;
            derive((&id).into())?;
            admission.charge()?;
            admission.charge()?;
            ir.geometry
                .points
                .push(Point::new(point.clone(), position, None));
            ir.geometry.vertices.push(Vertex::new(id.clone(), point));
            vertices.push(position.get());
            vertex_ids.push(id.clone());
            Ok::<_, cadmpeg_core::CodecError>(id)
        };
        let ends = match ends {
            Some([start, end]) => {
                let end = vertex("end", end)?;
                Some(cadmpeg_ir::topology::EdgeEnds::new(
                    vertex("start", start)?,
                    end,
                ))
            }
            None => None,
        };
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "freeform", "wire-edge"),
            index,
            EdgeId::mint,
        )?;
        derive((&id).into())?;
        admission.charge()?;
        edge_ids.push(id.clone());
        ir.geometry.edges.push(Edge {
            ends,
            ..Edge::new(id, carrier)
        });
    }
    for _ in 0..3 {
        admission.charge()?;
    }
    ir.geometry.push_wire_body(
        WireBodyIds {
            body: body_id,
            region: region_id,
            shell: shell_id,
        },
        edge_ids,
        Vec::new(),
    );
    Ok(true)
}

#[derive(Default)]
struct ScopedCarrierRefusals {
    unscoped: Vec<cadmpeg_ir::report::loss::LossNote>,
    by_a5_offset: BTreeMap<usize, Vec<cadmpeg_ir::report::loss::LossNote>>,
}

fn surface_lane_charge_survives_scope(note: &cadmpeg_ir::report::loss::LossNote) -> bool {
    note.code == CatiaLossCode::GeometrySurfaceWeightGridInferred.kind()
        || note.code == CatiaLossCode::GeometryNurbsDegree4InteriorInferred.kind()
}

fn extend_scoped_a5_refusals(
    refusal: &mut crate::nurbs::LaneRefusals,
    notes_by_offset: BTreeMap<usize, Vec<cadmpeg_ir::report::loss::LossNote>>,
    scope_unreferenced: bool,
    patch_complete: bool,
    referenced_tensors: &std::collections::BTreeSet<usize>,
) {
    for (pos, notes) in notes_by_offset {
        if !scope_unreferenced || referenced_tensors.contains(&pos) {
            refusal.extend(notes);
        } else if !patch_complete {
            refusal.extend(notes.into_iter().filter(surface_lane_charge_survives_scope));
        }
    }
}

fn freeform_surface_carriers_scoped(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<crate::wire::records::SourceExtent>],
    records: &[crate::wire::records::ConsolidatedRecord],
    scoped: &mut ScopedCarrierRefusals,
) -> Result<Vec<FreeformSurfaceCarrier>, cadmpeg_core::CodecError> {
    let mut a8_refusal = crate::nurbs::LaneRefusals::new();
    let resolved = crate::families::a5a8::records::a8_surfaces_in_sources(
        ctx,
        data,
        sources,
        &mut a8_refusal,
    )?;
    scoped.unscoped.extend(a8_refusal.take_notes());
    let extents = sources
        .iter()
        .map(|source| crate::wire::records::LogicalExtents::of_source(source))
        .collect::<Result<Vec<_>, _>>()?;
    let mut a5 = Vec::new();
    for record in records.iter().filter(|record| {
        record.family() == crate::wire::records::ConsolidatedFamily::A && record.class() == 0x34
    }) {
        let mut local = crate::nurbs::LaneRefusals::new();
        let decoded = crate::families::a5a8::records::a5_surfaces_from_records(
            ctx,
            data,
            std::slice::from_ref(record),
            crate::families::a5a8::records::A5SurfaceScope::Standard,
            &mut local,
        )?;
        let notes = local.take_notes();
        if !notes.is_empty() {
            let pos = extents
                .get(record.source_index())
                .and_then(|extents| extents.physical(record.source_range().start))
                .unwrap_or_else(|| record.byte_offset());
            scoped.by_a5_offset.entry(pos).or_default().extend(notes);
        }
        a5.extend(decoded);
    }
    let mut surfaces = Vec::new();
    for surface in resolved.into_iter().chain(a5) {
        let (source_object, source_tag) = freeform_surface_source(&surface)?;
        let source_tag = format!("freeform:{source_tag}");
        surfaces.push(FreeformSurfaceCarrier {
            pos: surface.pos,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.geometry)),
            source_object,
            source_tag,
        });
    }
    let mut analytic_refusal = crate::nurbs::LaneRefusals::new();
    for surface in crate::families::b2::records::b2_cylinders_with_refusals(
        data,
        records,
        Some(&mut analytic_refusal),
    ) {
        let source_object = cgm_source_key("b2-03-28-frame", format_args!("{:010}", surface.pos))?;
        let source_tag = format!("b2_03_28:frame_offset:{:010}", surface.pos);
        surfaces.push(FreeformSurfaceCarrier {
            pos: surface.pos,
            geometry: surface.surface_geometry(),
            source_object,
            source_tag,
        });
    }
    for surface in crate::families::b2::records::b2_cones_with_refusals(
        data,
        records,
        Some(&mut analytic_refusal),
    ) {
        let source_object = cgm_source_key("b2-03-29-frame", format_args!("{:010}", surface.pos))?;
        let source_tag = format!("b2_03_29:frame_offset:{:010}", surface.pos);
        surfaces.push(FreeformSurfaceCarrier {
            pos: surface.pos,
            geometry: crate::families::b2::records::b2_cone_geometry(&surface),
            source_object,
            source_tag,
        });
    }
    for surface in crate::families::b2::records::b2_spheres_with_refusals(
        data,
        records,
        Some(&mut analytic_refusal),
    ) {
        let source_object = cgm_source_key("b2-03-2a-frame", format_args!("{:010}", surface.pos))?;
        let source_tag = format!("b2_03_2a:frame_offset:{:010}", surface.pos);
        surfaces.push(FreeformSurfaceCarrier {
            pos: surface.pos,
            geometry: crate::families::b2::records::b2_sphere_geometry(&surface),
            source_object,
            source_tag,
        });
    }
    for surface in crate::families::b2::records::b2_tori_with_refusals(
        data,
        records,
        Some(&mut analytic_refusal),
    ) {
        let source_object = cgm_source_key("b2-03-2b-frame", format_args!("{:010}", surface.pos))?;
        let source_tag = format!("b2_03_2b:frame_offset:{:010}", surface.pos);
        surfaces.push(FreeformSurfaceCarrier {
            pos: surface.pos,
            geometry: crate::families::b2::records::b2_torus_geometry(&surface),
            source_object,
            source_tag,
        });
    }
    scoped.unscoped.extend(analytic_refusal.take_notes());
    Ok(surfaces)
}

fn freeform_surface_source(
    surface: &crate::families::a5a8::records::FreeformSurface,
) -> Result<(cadmpeg_ir::SourceObjectAssociation, String), cadmpeg_core::CodecError> {
    Ok(match surface.identity {
        Some(object_id) => (
            cgm_source("surface", object_id)?,
            format!("object_id:{object_id:08x}"),
        ),
        None => (
            cgm_source_key("a5-surface-frame", format_args!("{:010}", surface.pos))?,
            format!("frame_offset:{:010}", surface.pos),
        ),
    })
}

fn standard_carrier_surface_ids(ir: &CadIr) -> HashMap<u32, Option<SurfaceId>> {
    let mut by_tag = HashMap::new();
    for surface in &ir.geometry.surfaces {
        let Some(source) = surface.source_object.as_ref() else {
            continue;
        };
        if source.format != cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT) {
            continue;
        }
        let Some(tag) = source
            .object_id
            .as_str()
            .strip_prefix("cgm-carrier:")
            .and_then(|value| u32::from_str_radix(value, 16).ok())
        else {
            continue;
        };
        let candidate = (!matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ))
        .then(|| surface.id.clone());
        cadmpeg_core::decode::insert_unique_with(&mut by_tag, tag, || candidate);
    }
    by_tag
}

fn standard_carrier_endpoint_loci(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    surface: &SurfaceGeometry,
    range: [f64; 2],
) -> Result<Option<[Point3; 2]>, cadmpeg_core::CodecError> {
    let start = match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        ctx, pcurve, range[0],
    ))? {
        Ok(start) => start,
        Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
        Err(_) => return Ok(None),
    };
    let end = match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        ctx, pcurve, range[1],
    ))? {
        Ok(end) => end,
        Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => return Err(limit.into()),
        Err(_) => return Ok(None),
    };
    let locus = |uv: cadmpeg_ir::scalar::FinitePoint2| -> Result<_, cadmpeg_core::CodecError> {
        match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx, surface, uv.u, uv.v,
        ))? {
            Ok(point) => Ok(Some(point.get())),
            Err(failure) => Ok(failure.non_finite()?),
        }
    };
    let Some(start) = locus(start)? else {
        return Ok(None);
    };
    let Some(end) = locus(end)? else {
        return Ok(None);
    };
    Ok(Some([start, end]))
}

struct ConsolidatedLineProfile {
    curve: Curve,
    range: [f64; 2],
    pos: usize,
}

fn consolidated_line_profiles(
    data: &[u8],
    records: &[crate::wire::records::ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<ConsolidatedLineProfile>, cadmpeg_core::CodecError> {
    let mut profiles = Vec::new();
    for (index, line) in
        crate::families::b2::records::b2_line_profiles_with_refusals(data, records, Some(refusal))
            .into_iter()
            .enumerate()
    {
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "consolidated", "line-profile-curve"),
            index,
            CurveId::mint,
        )?;
        let payload =
            cadmpeg_ir::geometry::analytic::LineCurve::new(line.origin, line.direction.into());
        profiles.push(ConsolidatedLineProfile {
            curve: Curve {
                parameter_range: Some(line.range),
                source_object: Some(cgm_source_key(
                    "b2-03-0e-frame",
                    format_args!("{:010}", line.pos),
                )?),
                ..Curve::new(
                    id,
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(payload)),
                )
            },
            range: line.range.endpoints(),
            pos: line.pos,
        });
    }
    Ok(profiles)
}

fn append_consolidated_line_profiles(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    profiles: Vec<ConsolidatedLineProfile>,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    for profile in profiles {
        annotate(
            annotations,
            &profile.curve.id,
            "consolidated_b2_03_0e",
            u64_from_index(profile.pos),
            "line_profile_carrier",
            Exactness::ByteExact,
        )?;
        admission.charge()?;
        ir.geometry.curves.push(profile.curve);
    }
    Ok(())
}

fn append_planar_two_edge_pool(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    data: &[u8],
    records: &[crate::wire::records::ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let planes = crate::families::b2::records::b2_plane_carriers_from_records(data, records);
    let [plane] = planes.as_slice() else {
        return Ok(());
    };
    let Some(geometry) = crate::families::b2::records::b2_plane_geometry(plane) else {
        return Ok(());
    };
    let Some(source_index) = records
        .iter()
        .find(|record| record.byte_offset() == plane.pos)
        .map(crate::wire::records::ConsolidatedRecord::source_index)
    else {
        return Ok(());
    };
    let Some(closed) =
        rolling_ball_patch::closed_patch(ir, &geometry, data, records, source_index, None, refusal)
    else {
        return Ok(());
    };
    let [Some(first), Some(second)] = closed
        .edges
        .each_ref()
        .map(|edge| rolling_ball_patch::fit_edge(ir, &geometry, edge, None))
    else {
        return Ok(());
    };
    let owners = records
        .windows(2)
        .filter(|pair| {
            pair[0].source_index() == source_index
                && pair[1].source_index() == source_index
                && pair[0].family() == crate::wire::records::ConsolidatedFamily::B
                && pair[0].class() == 0x62
                && pair[1].family() == crate::wire::records::ConsolidatedFamily::B
                && pair[1].class() == 0x5e
        })
        .map(|pair| pair[0].byte_offset())
        .collect::<Vec<_>>();
    let [owner_pos] = owners.as_slice() else {
        return Ok(());
    };
    let Some(face_orientation) =
        selected_singleton_face_orientation(data, records, source_index, *owner_pos)
    else {
        return Ok(());
    };
    attach_closed_two_edge_face(
        ir,
        annotations,
        TwoEdgeFace {
            closed: &closed,
            geometry,
            boundary_curves: [first, second],
            origin: ClosedFaceOrigin {
                source_kind: "planar",
                annotation_source: "consolidated_b2_03_27_face",
                carrier_pos: plane.pos,
                fitted_surface: false,
            },
            source_index,
            owner_pos: *owner_pos,
            desired_forward: Some(face_orientation),
            data,
            records,
        },
        refusal,
        admission,
    )?;
    Ok(())
}

fn selected_singleton_face_orientation(
    data: &[u8],
    records: &[crate::wire::records::ConsolidatedRecord],
    source_index: usize,
    owner_pos: usize,
) -> Option<bool> {
    let pair = records.windows(2).rfind(|pair| {
        pair[0].source_index() == source_index
            && pair[1].source_index() == source_index
            && pair[0].family() == crate::wire::records::ConsolidatedFamily::B
            && pair[0].class() == 0x61
            && pair[1].family() == crate::wire::records::ConsolidatedFamily::B
            && pair[1].class() == 0x5f
            && pair[1].byte_offset() < owner_pos
            && crate::wire::records::records_are_contiguous(pair)
    })?;
    let face_pos = pair[1].byte_offset();
    if records.iter().any(|record| {
        record.source_index() == source_index
            && record.byte_offset() > face_pos
            && record.byte_offset() < owner_pos
            && record.family() == crate::wire::records::ConsolidatedFamily::B
            && matches!(record.class(), 0x5f | 0x61 | 0x62)
    }) {
        return None;
    }
    crate::families::b2::records::singleton_face_orientation_bit(data, &pair[0])
}

fn append_a5_rolling_ball_pools(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    data: &[u8],
    sources: &[Vec<crate::wire::records::SourceExtent>],
    records: &[crate::wire::records::ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<BTreeMap<usize, usize>, cadmpeg_core::CodecError> {
    let mut carriers = BTreeMap::new();
    let mut face_construction_positions = HashMap::new();
    for pair in records.windows(2) {
        if pair[1].family() == crate::wire::records::ConsolidatedFamily::B
            && pair[1].class() == 0x62
            && pair[0].source_index() == pair[1].source_index()
        {
            face_construction_positions
                .entry((pair[0].source_index(), pair[0].byte_offset()))
                .or_insert(pair[1].byte_offset());
        }
    }
    let rolling_ball_carriers =
        crate::families::b2::records::b2_rolling_ball_constructions_from_records(data, records)
            .into_iter()
            .filter_map(|construction| {
                let source = construction.source_index;
                let &owner = face_construction_positions.get(&(source, construction.pos))?;
                let start = records.partition_point(|record| record.source_index() < source);
                let end = start.checked_add(
                    records
                        .get(start..)?
                        .partition_point(|record| record.source_index() == source),
                )?;
                Some((construction.carrier_pos, (source, owner, start..end)))
            })
            .collect::<HashMap<_, _>>();
    let patch_limit = records
        .len()
        .max(1)
        .checked_mul(MAX_PATCH_RECORD_VISITS_PER_RECORD)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("CATIA patch work budget overflow"))?;
    let patch_budget = WorkBudget::new(patch_limit);
    for jet in records.iter().filter_map(|record| {
        crate::families::a5a8::records::a5_rolling_curve_from_record_in_sources(
            data, sources, record, false, None,
        )
    }) {
        if jet.tail_flag_inferred {
            refusal.push_rolling_tail_flag_inferred(jet.pos);
        }
        for second_limit in [false, true] {
            let Some(curve) = crate::families::a5a8::records::rolling_ball_limit_curve(
                &jet,
                second_limit,
                refusal,
            ) else {
                continue;
            };
            let side = usize::from(second_limit);
            let id = CurveId::mint(format!("catia:rolling-ball:limit#{}:{side}", jet.pos))
                .map_err(cadmpeg_core::CodecError::malformed)?;
            annotate(
                annotations,
                &id,
                "consolidated_a5_03_32",
                u64_from_index(jet.pos),
                format_args!("limit_{}", if second_limit { 2 } else { 1 }),
                Exactness::Derived,
            )?;
            admission.charge()?;
            ir.geometry.curves.push(Curve::new(
                id,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
            ));
        }
        let tag = format!("header_token:{:08x}", jet.header_token);
        let Some(surface_index) = push_rolling_ball_surface(
            ir,
            annotations,
            RollingBallSurface {
                pos: jet.pos,
                record: "consolidated_a5_03_32",
                definition: jet.definition(),
                source_object: None,
                tags: [&tag, &tag],
                namespaces: [
                    cadmpeg_ir::identity_namespace!("catia", "rolling-ball", "surf"),
                    cadmpeg_ir::identity_namespace!("catia", "rolling-ball", "construction"),
                ],
            },
            refusal,
            admission,
        )?
        else {
            continue;
        };
        carriers.insert(jet.pos, surface_index);
        if let Some((source_index, owner_pos, source_records)) = rolling_ball_carriers
            .get(&jet.pos)
            .and_then(|(source, owner, range)| {
                patch_budget
                    .charge_by(range.len())
                    .then(|| (*source, *owner, &records[range.clone()]))
            })
        {
            let carrier = &ir.geometry.surfaces[surface_index].geometry;
            if let Some(closed) = rolling_ball_patch::closed_patch(
                ir,
                carrier,
                data,
                source_records,
                source_index,
                Some([0.0, 1.0]),
                refusal,
            ) {
                let chart = [closed.u_range, closed.v_range];
                if let Some(patch) = jet.definition().and_then(|definition| {
                    owned_patch::surface_fit::rolling(&definition, false, chart)
                }) {
                    if let [Some(first), Some(second)] = closed.edges.each_ref().map(|edge| {
                        rolling_ball_patch::fit_edge(ir, carrier, edge, Some([0.0, 1.0]))
                    }) {
                        attach_closed_two_edge_face(
                            ir,
                            annotations,
                            TwoEdgeFace {
                                closed: &closed,
                                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                                    patch,
                                )),
                                boundary_curves: [first, second],
                                origin: ClosedFaceOrigin {
                                    source_kind: "rolling-ball",
                                    annotation_source: "consolidated_a5_03_32_face",
                                    carrier_pos: jet.pos,
                                    fitted_surface: true,
                                },
                                source_index,
                                owner_pos,
                                desired_forward: None,
                                data,
                                records,
                            },
                            refusal,
                            admission,
                        )?;
                    }
                }
            }
        }
    }

    if patch_budget.exhausted() {
        refusal.push_sheet_patch_search_bounded(
            "rolling-ball patch search",
            patch_limit,
            "record visits",
        );
    }
    Ok(carriers)
}

#[derive(Clone, Copy)]
struct ClosedFaceOrigin {
    source_kind: &'static str,
    annotation_source: &'static str,
    carrier_pos: usize,
    fitted_surface: bool,
}

struct TwoEdgeFace<'a> {
    closed: &'a rolling_ball_patch::ClosedPatch,
    geometry: SurfaceGeometry,
    boundary_curves: [NurbsCurve; 2],
    origin: ClosedFaceOrigin,
    source_index: usize,
    owner_pos: usize,
    desired_forward: Option<bool>,
    data: &'a [u8],
    records: &'a [crate::wire::records::ConsolidatedRecord],
}

fn attach_closed_two_edge_face(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    face: TwoEdgeFace<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let TwoEdgeFace {
        closed,
        geometry,
        boundary_curves,
        origin:
            ClosedFaceOrigin {
                source_kind,
                annotation_source,
                carrier_pos,
                fitted_surface,
            },
        source_index,
        owner_pos,
        desired_forward,
        data,
        records,
    } = face;
    let source_records = records
        .iter()
        .filter(|record| record.source_index() == source_index)
        .cloned()
        .collect::<Vec<_>>();
    let next_owner = source_records
        .iter()
        .filter(|record| {
            record.family() == crate::wire::records::ConsolidatedFamily::B
                && record.class() == 0x62
                && record.byte_offset() > owner_pos
        })
        .map(crate::wire::records::ConsolidatedRecord::byte_offset)
        .min();
    let boundary_nodes =
        crate::families::b2::records::b2_edge_nodes_from_records(data, &source_records)
            .filter(|node| node.pos > owner_pos && next_owner.is_none_or(|next| node.pos < next))
            .collect::<Vec<_>>();
    if boundary_nodes.len() != 2 {
        return Ok(());
    }
    let Some((positions, same_order)) = closed.shared_vertices() else {
        return Ok(());
    };
    let [Some(first_point), Some(second_point)] = positions.map(FinitePoint3::new) else {
        return Ok(());
    };
    let Some(owner) = source_records
        .iter()
        .find(|record| record.byte_offset() == owner_pos)
    else {
        return Ok(());
    };
    if crate::families::b2::records::b2_two_edge_owner_relation(data, owner, &boundary_nodes)
        != Some(same_order)
    {
        return Ok(());
    }
    let Some(loop_is_forward) = closed.loop_is_forward(same_order) else {
        return Ok(());
    };
    let face_is_forward = desired_forward.unwrap_or(loop_is_forward);
    let reverse_loop = loop_is_forward != face_is_forward;
    let mint =
        |kind: &str, suffix: &str| format!("catia:{source_kind}:{kind}#{carrier_pos}:{suffix}");
    let body_id = BodyId::mint(mint("body", "0")).map_err(cadmpeg_core::CodecError::malformed)?;
    let region_id =
        RegionId::mint(mint("region", "0")).map_err(cadmpeg_core::CodecError::malformed)?;
    let shell_id =
        ShellId::mint(mint("shell", "0")).map_err(cadmpeg_core::CodecError::malformed)?;
    let face_id = FaceId::mint(mint("face", "0")).map_err(cadmpeg_core::CodecError::malformed)?;
    let loop_id = LoopId::mint(mint("loop", "0")).map_err(cadmpeg_core::CodecError::malformed)?;
    let point_ids = [0, 1]
        .map(|index| PointId::mint(mint("point", &index.to_string())))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let vertex_ids = [0, 1]
        .map(|index| VertexId::mint(mint("vertex", &index.to_string())))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let edge_ids = [0, 1]
        .map(|index| EdgeId::mint(mint("edge", &index.to_string())))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let coedge_ids = [0, 1]
        .map(|index| CoedgeId::mint(mint("coedge", &index.to_string())))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let pcurve_ids = [0, 1]
        .map(|index| PcurveId::mint(mint("pcurve", &index.to_string())))
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(cadmpeg_core::CodecError::malformed)?;
    let ring_coedges = if reverse_loop {
        coedge_ids.iter().rev().cloned().collect()
    } else {
        coedge_ids.clone()
    };
    let Ok(ring) = LoopRing::new(ring_coedges, Vec::new()) else {
        return Ok(());
    };
    let [first_id, second_id] = closed.edges.each_ref().map(|edge| {
        CurveId::mint(mint("boundary", &edge.pos.to_string()))
            .map_err(cadmpeg_core::CodecError::malformed)
    });
    let curve_ids = [first_id?, second_id?];
    let [Ok(first_carrier), Ok(second_carrier)] = [0, 1].map(|index| {
        cadmpeg_ir::topology::EdgeCarrier::new(
            Some(curve_ids[index].clone()),
            Some(closed.edges[index].range),
        )
    }) else {
        return Ok(());
    };
    let (surface_kind, surface_source, surface_tag, boundary_source) = if fitted_surface {
        (
            "patch",
            "consolidated_a5_03_32_patch",
            "closed_pcurve_fit",
            "consolidated_a5_03_32_boundary",
        )
    } else {
        (
            "surface",
            annotation_source,
            "plane_carrier",
            "consolidated_b2_03_27_boundary",
        )
    };
    let surface_id = SurfaceId::mint(format!("catia:{source_kind}:{surface_kind}#{carrier_pos}"))
        .map_err(cadmpeg_core::CodecError::malformed)?;
    annotate(
        annotations,
        &surface_id,
        surface_source,
        u64_from_index(carrier_pos),
        surface_tag,
        Exactness::Derived,
    )?;
    admission.charge()?;
    ir.geometry
        .surfaces
        .push(Surface::new(surface_id.clone(), geometry));
    for ((id, curve), edge) in curve_ids
        .into_iter()
        .zip(boundary_curves)
        .zip(&closed.edges)
    {
        annotate(
            annotations,
            &id,
            boundary_source,
            u64_from_index(edge.pos),
            "closed_pcurve_lift",
            Exactness::Derived,
        )?;
        admission.charge()?;
        ir.geometry.curves.push(Curve::new(
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        ));
    }
    for key in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&face_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&loop_id),
    ] {
        annotate(
            annotations,
            &key,
            annotation_source,
            u64_from_index(carrier_pos),
            "closed_two_edge_patch",
            Exactness::Inferred,
        )?;
    }
    annotations.field_exactness(&face_id, "sense", Exactness::Inferred)?;
    for (index, position) in [first_point, second_point].into_iter().enumerate() {
        for key in [
            cadmpeg_ir::annotations::AnnotationKey::from(&point_ids[index]),
            cadmpeg_ir::annotations::AnnotationKey::from(&vertex_ids[index]),
        ] {
            annotate(
                annotations,
                &key,
                annotation_source,
                u64_from_index(carrier_pos),
                "shared_boundary_endpoint",
                Exactness::Derived,
            )?;
        }
        admission.charge()?;
        ir.geometry
            .points
            .push(Point::new(point_ids[index].clone(), position, None));
        admission.charge()?;
        ir.geometry.vertices.push(Vertex::new(
            vertex_ids[index].clone(),
            point_ids[index].clone(),
        ));
    }
    for (index, carrier) in [first_carrier, second_carrier].into_iter().enumerate() {
        let end_vertices = if index == 0 || same_order {
            [vertex_ids[0].clone(), vertex_ids[1].clone()]
        } else {
            [vertex_ids[1].clone(), vertex_ids[0].clone()]
        };
        for key in [
            cadmpeg_ir::annotations::AnnotationKey::from(&edge_ids[index]),
            cadmpeg_ir::annotations::AnnotationKey::from(&coedge_ids[index]),
            cadmpeg_ir::annotations::AnnotationKey::from(&pcurve_ids[index]),
        ] {
            annotate(
                annotations,
                &key,
                annotation_source,
                u64_from_index(closed.edges[index].pos),
                "closed_boundary",
                Exactness::Derived,
            )?;
        }
        admission.charge()?;
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                end_vertices[0].clone(),
                end_vertices[1].clone(),
            )),
            ..Edge::new(edge_ids[index].clone(), carrier)
        });
        admission.charge()?;
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve_ids[index].clone(),
            geometry: closed.edges[index].geometry.clone(),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
        let against = (index == 0 || !same_order) == reverse_loop;
        let pcurve_use = PcurveUse::over(
            pcurve_ids[index].clone(),
            closed.edges[index].range,
            against,
        )
        .map_err(cadmpeg_core::CodecError::malformed)?;
        admission.charge()?;
        ir.geometry.coedges.push(Coedge {
            pcurves: vec![pcurve_use],
            ..Coedge::new(
                coedge_ids[index].clone(),
                loop_id.clone(),
                edge_ids[index].clone(),
                coedge_ids[index].clone(),
                if against {
                    Sense::Reversed
                } else {
                    Sense::Forward
                },
            )
        });
    }
    admission.charge()?;
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: LoopBoundary::Ring(ring),
    });
    admission.charge()?;
    ir.geometry.faces.push(Face::new(
        face_id.clone(),
        shell_id.clone(),
        surface_id,
        if face_is_forward {
            Sense::Forward
        } else {
            Sense::Reversed
        },
        FaceLoops::classified(loop_id, Vec::new()),
    ));
    admission.charge()?;
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    admission.charge()?;
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id],
    ));
    admission.charge()?;
    ir.geometry.bodies.push(Body::new(body_id, BodyKind::Sheet));
    let sense_evidence = if desired_forward.is_some() {
        "the class-61 singleton occurrence bit"
    } else {
        "the recovered loop winding"
    };
    refusal.push_note(
        CatiaLossCode::TopologyTwoEdgeBindingInferred,
        format!(
            "For the two-edge face at owner offset {owner_pos}, inferred pcurve binding from endpoint proximity and face sense from {sense_evidence}."
        ),
    );
    if fitted_surface {
        refusal.push_sheet_surface_fitted(1, 0, 0, 0);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(in crate::families) struct FreeformSurfacePoolSource<'a> {
    pub(in crate::families) data: &'a [u8],
    pub(in crate::families) sources: &'a [Vec<crate::wire::records::SourceExtent>],
    pub(in crate::families) predecoded_a5:
        Option<&'a [crate::families::a5a8::records::FreeformSurface]>,
}

pub(in crate::families) struct SharedFreeformPool {
    pub(in crate::families) surfaces: Vec<crate::families::a5a8::records::FreeformSurface>,
    pub(in crate::families) surface_ids: Vec<SurfaceId>,
}

impl SharedFreeformPool {
    pub(in crate::families) fn as_pool<'a>(
        &'a self,
        surface_alias_tags: &'a HashMap<u32, Option<u32>>,
        edge_blocks: &'a crate::families::consolidated::records::EdgeBlockCache,
    ) -> FreeformSurfacePool<'a> {
        FreeformSurfacePool {
            surfaces: &self.surfaces,
            surface_ids: &self.surface_ids,
            surface_alias_tags,
            edge_blocks,
        }
    }
}

pub(in crate::families) fn append_shared_freeform_pools(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    source: FreeformSurfacePoolSource<'_>,
    records: &[crate::wire::records::ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<SharedFreeformPool, cadmpeg_core::CodecError> {
    let FreeformSurfacePoolSource {
        data,
        sources,
        predecoded_a5,
    } = source;
    let mut surfaces = crate::families::a5a8::records::a8_surfaces_in_sources(
        admission.context(),
        data,
        sources,
        refusal,
    )?;
    if let Some(a5) = predecoded_a5 {
        surfaces.extend(a5.iter().cloned());
    } else {
        let a5 = crate::families::a5a8::records::a5_surfaces_from_records(
            admission.context(),
            data,
            records,
            crate::families::a5a8::records::A5SurfaceScope::Standard,
            refusal,
        )?;
        surfaces.extend(a5);
    }
    let mut carrier_ids = Vec::new();
    for surface in &surfaces {
        let (source_object, source_tag) = freeform_surface_source(surface)?;
        let index = ir.geometry.surfaces.len();
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "freeform", "surf"),
            index,
            SurfaceId::mint,
        )?;
        carrier_ids.push(id.clone());
        annotate(
            annotations,
            &id,
            "object_stream_a8_03_or_consolidated_a5_03",
            u64_from_index(surface.pos),
            source_tag,
            Exactness::ByteExact,
        )?;
        admission.charge()?;
        ir.geometry.surfaces.push(Surface {
            source_object: Some(source_object),
            ..Surface::new(
                id,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.geometry.clone())),
            )
        });
    }

    let offsets = crate::families::b2::records::b2_offset_supports_from_records(data, records);
    let bindings = crate::families::b2::records::offset_support_carriers(&offsets, &surfaces);
    let mut unbound = Vec::new();
    let mut ambiguous = Vec::new();
    for (offset, carrier) in offsets.iter().zip(bindings) {
        let carrier = match carrier {
            crate::families::b2::records::OffsetSupportBinding::Bound(carrier) => carrier,
            crate::families::b2::records::OffsetSupportBinding::Missing => {
                unbound.push(offset.pos);
                continue;
            }
            crate::families::b2::records::OffsetSupportBinding::Ambiguous => {
                ambiguous.push(offset.pos);
                continue;
            }
        };
        let surface_index = ir.geometry.surfaces.len();
        let surface_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "offset", "surf"),
            surface_index,
            SurfaceId::mint,
        )?;
        annotate(
            annotations,
            &surface_id,
            "consolidated_b2_03_31_cache",
            u64_from_index(offset.pos),
            format_args!("support_ref:{:08x}", offset.support_id),
            Exactness::Unknown,
        )?;
        admission.charge()?;
        ir.geometry.surfaces.push(Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));

        let procedural_id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "offset", "construction"),
            ir.geometry.procedural_surfaces.len(),
            ProceduralSurfaceId::mint,
        )?;
        annotate(
            annotations,
            &procedural_id,
            "consolidated_b2_03_31",
            u64_from_index(offset.pos),
            format_args!("support_ref:{:08x}", offset.support_id),
            Exactness::ByteExact,
        )?;
        admission.charge()?;
        let _attached = ir.geometry.add_procedural_surface(
            &surface_id,
            ProceduralSurface::new(
                procedural_id,
                ProceduralSurfaceDefinition::Offset(
                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                        carrier_ids[carrier].clone(),
                        offset.distance,
                    ),
                ),
                Some(RecordBounds::from_corners(offset.u_range, offset.v_range)),
            ),
        );
    }
    refusal.push_offset_supports_unbound(&unbound);
    refusal.push_offset_supports_ambiguous(&ambiguous);

    append_consolidated_line_profiles(
        ir,
        annotations,
        consolidated_line_profiles(data, records, refusal)?,
        admission,
    )?;

    for guide in
        crate::families::a5a8::records::a5_guide_curves_from_records(data, sources, records)
    {
        let solution = {
            let mut points = Vec::new();
            let mut first = Vec::new();
            let mut second = Vec::new();
            for site in &guide.sites {
                points.push(site.point.get());
                {
                    let value = site.first_derivative;
                    first.push([value[0], value[1], value[2]]);
                }
                {
                    let value = site.second_derivative;
                    second.push([value[0], value[1], value[2]]);
                }
            }
            let distinct_knots = guide.knots();
            crate::nurbs::quintic_jet_bspline(
                guide.degree,
                &distinct_knots,
                &points,
                &first,
                &second,
            )
        };
        let Some((knots, control_points)) = solution else {
            refusal.push_solver(
                format_args!("consolidated_a5_03_39 guide curve at byte {}", guide.pos),
                "states knot-aligned jet samples the degree-5 B-spline lowering does not close",
            );
            continue;
        };
        let mut poles = Vec::new();

        poles.extend(
            control_points
                .into_iter()
                .map(|point| Point3::new(point[0], point[1], point[2])),
        );
        let geometry = NurbsCurve::from_lanes(guide.degree, knots, poles, None, false)?;
        let id = crate::resource::compose_index_id(
            &cadmpeg_ir::identity_namespace!("catia", "guide", "curve"),
            ir.geometry.curves.len(),
            CurveId::mint,
        )?;
        annotate(
            annotations,
            &id,
            "consolidated_a5_03_39",
            u64_from_index(guide.pos),
            format_args!("header_token:{:08x}", guide.header_token),
            Exactness::Derived,
        )?;
        admission.charge()?;
        ir.geometry.curves.push(Curve::new(
            id,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
        ));
    }

    append_a5_rolling_ball_pools(ir, annotations, data, sources, records, refusal, admission)?;

    append_a8_rolling_ball_pools(ir, annotations, data, refusal, admission)?;
    Ok(SharedFreeformPool {
        surfaces,
        surface_ids: carrier_ids,
    })
}

type ConsolidatedCarrierKey = (usize, Option<u64>);

enum ConsolidatedCarrierChart {
    Identity,
    Scaled(ChartMap),
    RollingBall(ChartMap),
    /// A swept surface with an arc for its profile or its sweep.
    Swept(SweptArcs),
    Rigid {
        linear: [[f64; 2]; 2],
        offset: [f64; 2],
    },
}

#[derive(Clone, Copy, Default)]
pub(in crate::families) struct ConsolidatedCurveBindingCounts {
    pub(super) standard_edges: usize,
    pub(super) partner_supports: usize,
    pub(super) partner_face_pcurve_pairs: usize,
    pub(super) standard_face_surfaces: usize,
    pub(super) standard_face_pcurves: usize,
    pub(super) rechart_numeric_failures: usize,
}

struct ConsolidatedStandardFaceBinding {
    coedges: Vec<(usize, PcurveGeometry)>,
    standard_surfaces: [SurfaceId; 2],
    edge_pcurves: [PcurveGeometry; 2],
    inferred_partner: Option<(usize, usize)>,
}

/// The arcs of a swept surface. A coordinate that has an arc takes its stored
/// arc length or angle to the spline parameter.
#[derive(Debug, Clone, Copy)]
pub(super) struct SweptArcs {
    pub(super) profile: Option<RationalArc>,
    pub(super) turn: Option<RationalArc>,
}

impl SweptArcs {
    pub(super) fn point(self, [u, v]: [f64; 2]) -> [f64; 2] {
        let map = |arc: Option<RationalArc>, value| {
            arc.map_or(value, |arc| arc.parameter_from_even(value))
        };
        [map(self.profile, u), map(self.turn, v)]
    }
}

impl ConsolidatedCarrierChart {
    pub(super) fn point(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        match self {
            Self::Identity => [u, v],
            Self::Scaled(map) | Self::RollingBall(map) => map.point([u, v]),
            Self::Swept(arcs) => arcs.point([u, v]),
            Self::Rigid { linear, offset } => [
                linear[0][0] * u + linear[0][1] * v + offset[0],
                linear[1][0] * u + linear[1][1] * v + offset[1],
            ],
        }
    }

    /// The image of a derivative. `None` on an arc, whose map is not linear.
    fn derivative(&self, [u, v]: [f64; 2]) -> Option<[f64; 2]> {
        Some(match self {
            Self::Identity => [u, v],
            Self::Scaled(map) | Self::RollingBall(map) => map.derivative([u, v]),
            Self::Swept(_) => return None,
            Self::Rigid { linear, .. } => [
                linear[0][0] * u + linear[0][1] * v,
                linear[1][0] * u + linear[1][1] * v,
            ],
        })
    }
}

// Exactness bounds for matching two plane carrier frames (matches the `f32`
// coordinate precision used by consolidated plane records).
const PLANE_OFFSET_TOLERANCE: f64 = 2.0e-3;
const PLANE_NORMAL_TOLERANCE: f64 = 8.0 / 8_388_608.0;

fn plane_rigid_chart(
    source_plane: &cadmpeg_ir::geometry::analytic::PlaneSurface,
    face_plane: &cadmpeg_ir::geometry::analytic::PlaneSurface,
) -> Option<ConsolidatedCarrierChart> {
    let source_u = *source_plane.frame().reference().as_raw();
    let source_v = source_plane.frame().axis().as_raw().cross(source_u);
    let face_u = *face_plane.frame().reference().as_raw();
    let face_v = face_plane.frame().axis().as_raw().cross(face_u);
    let offset = source_plane
        .origin()
        .get()
        .vector_from(face_plane.origin().get());
    let face_axis = *face_plane.frame().axis().as_raw();
    let source_axis = *source_plane.frame().axis().as_raw();
    let compatible = source_axis.cross(face_axis).norm() <= PLANE_NORMAL_TOLERANCE
        && source_axis.dot(offset).abs() <= PLANE_OFFSET_TOLERANCE;
    compatible.then_some(ConsolidatedCarrierChart::Rigid {
        linear: [
            [source_u.dot(face_u), source_v.dot(face_u)],
            [source_u.dot(face_v), source_v.dot(face_v)],
        ],
        offset: [offset.dot(face_u), offset.dot(face_v)],
    })
}

fn consolidated_jet_pcurve(
    pcurve: &crate::wire::records::ConsolidatedPcurve,
    chart: &ConsolidatedCarrierChart,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<PcurveGeometry> {
    let mut points = Vec::new();
    let mut first = Vec::new();
    let mut second = Vec::new();
    let mut knots = Vec::new();
    for site in &pcurve.sites {
        points.push(chart.point(site.point.get()));
        first.push(chart.derivative(site.first_derivatives.get())?);
        second.push(chart.derivative(site.second_derivatives.get())?);
        knots.push(site.knot.get());
    }
    quintic_jet_pcurve(
        crate::wire::records::ConsolidatedPcurve::DEGREE,
        &knots,
        &points,
        (&first, &second),
        refusal,
        format_args!(
            "consolidated quintic-jet pcurve record at byte {}",
            pcurve.pos
        ),
    )
}

#[derive(Clone, Copy)]
pub(in crate::families) struct FreeformSurfacePool<'a> {
    surfaces: &'a [crate::families::a5a8::records::FreeformSurface],
    surface_ids: &'a [SurfaceId],
    surface_alias_tags: &'a HashMap<u32, Option<u32>>,
    edge_blocks: &'a crate::families::consolidated::records::EdgeBlockCache,
}

pub(in crate::families) fn append_resolved_consolidated_surface_curves(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    data: &[u8],
    records: &[crate::wire::records::ConsolidatedRecord],
    pool: FreeformSurfacePool<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<ConsolidatedCurveBindingCounts, cadmpeg_core::CodecError> {
    let FreeformSurfacePool {
        surfaces: freeform_surfaces,
        surface_ids: freeform_surface_ids,
        surface_alias_tags,
        edge_blocks,
    } = pool;
    let ctx = admission.context();
    let mut standalone = HashMap::new();
    for cylinder in
        crate::families::b2::records::b2_cylinders_with_refusals(data, records, Some(refusal))
    {
        standalone.insert(cylinder.pos, cylinder);
    }
    let mut cones = HashMap::new();
    for cone in crate::families::b2::records::b2_cones_with_refusals(data, records, Some(refusal)) {
        cones.insert(cone.pos, cone);
    }
    let mut spheres = HashMap::new();
    for sphere in
        crate::families::b2::records::b2_spheres_with_refusals(data, records, Some(refusal))
    {
        spheres.insert(sphere.pos, sphere);
    }
    let mut tori = HashMap::new();
    for torus in crate::families::b2::records::b2_tori_with_refusals(data, records, Some(refusal)) {
        tori.insert(torus.pos, torus);
    }
    let mut planes = HashMap::new();
    for plane in crate::families::b2::records::b2_plane_carriers_from_records(data, records) {
        planes.insert(plane.pos, plane);
    }
    let mut complete_runs = HashMap::new();
    for run in crate::families::consolidated::records::consolidated_topology_edge_runs_from_records(
        data, records,
    )?
    .runs
    {
        complete_runs.insert(run.edge.pcurves[0].pos, run);
    }

    let mut surface_ids = HashMap::<ConsolidatedCarrierKey, SurfaceId>::new();
    let standard_carrier_surfaces = standard_carrier_surface_ids(ir);
    let solved = TopologyRecords::new(&ir.geometry);
    let mut vertex_positions = HashMap::new();
    let mut vertex_tolerances = HashMap::new();
    for vertex in &ir.geometry.vertices {
        if let Some(point) = solved.points(vertex.point.as_str()) {
            let id = vertex.id.clone();
            vertex_positions.insert(id, point.position().get());
        }
        let id = vertex.id.clone();
        vertex_tolerances.insert(id, vertex.tolerance);
    }
    let mut curve_indices = HashMap::new();
    for (index, curve) in ir.geometry.curves.iter().enumerate() {
        let id = curve.id.clone();
        curve_indices.insert(id, index);
    }
    let mut coedge_surfaces = Vec::new();
    let mut coedge_face_tolerances = Vec::new();
    for coedge in &ir.geometry.coedges {
        let face = (solved.loops(coedge.owner_loop.as_str()))
            .and_then(|loop_| solved.faces(loop_.face.as_str()));
        coedge_surfaces.push(face.map(|face| face.surface.clone()));
        coedge_face_tolerances.push(face.and_then(|face| face.tolerance));
    }
    let mut procedures = HashMap::<_, Vec<_>>::new();
    for (index, procedure) in ir.geometry.procedural_curves.iter().enumerate() {
        procedures
            .entry(&procedure.id)
            .or_default()
            .push((index, procedure));
    }
    let mut attachable_edges = Vec::new();
    for (edge_index, edge) in ir.geometry.edges.iter().enumerate() {
        let candidate = (|| {
            let curve_id = edge.curve()?;
            let curve_index = *curve_indices.get(curve_id)?;
            let CurveGeometry::Procedural {
                construction,
                cache: None | Some(SolvedCurveGeometry::Unknown { .. }),
            } = &ir.geometry.curves[curve_index].geometry
            else {
                return None;
            };
            let mut procedure_match = None;
            for &(index, procedure) in procedures.get(construction)? {
                let ProceduralCurveDefinition::Intersection { context, .. } =
                    procedure.definition()
                else {
                    continue;
                };
                let sides = context.sides();
                let (Some(first), Some(second)) = (
                    (sides[0].pcurve.is_none())
                        .then_some(sides[0].surface.as_ref())
                        .flatten(),
                    (sides[1].pcurve.is_none())
                        .then_some(sides[1].surface.as_ref())
                        .flatten(),
                ) else {
                    continue;
                };
                if procedure_match.replace((index, [first, second])).is_some() {
                    return None;
                }
            }
            let (procedure_index, standard_surfaces) = procedure_match?;
            Some((
                edge_index,
                procedure_index,
                curve_id,
                standard_surfaces,
                [
                    *edge
                        .start()
                        .and_then(|vertex| vertex_positions.get(vertex))?,
                    *edge.end().and_then(|vertex| vertex_positions.get(vertex))?,
                ],
            ))
        })();
        let Some((edge_index, procedure_index, curve_id, surfaces, points)) = candidate else {
            continue;
        };
        let curve_id = curve_id.clone();
        let standard_surfaces = [surfaces[0].clone(), surfaces[1].clone()];
        attachable_edges.push((
            edge_index,
            procedure_index,
            curve_id,
            standard_surfaces,
            points,
        ));
    }
    // A block can only attach to an edge with an end near its first locus.
    let edge_ends = PointGrid::<Point3, 3>::of(
        crate::families::ENDPOINT_MATCH_TOLERANCE_MM,
        attachable_edges.iter().flat_map(|(.., ends)| *ends),
    );
    let mut surface_indices = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .map(|(index, surface)| (surface.id.clone(), index))
        .collect::<HashMap<_, _>>();
    let carrier_indices = freeform_surfaces
        .iter()
        .enumerate()
        .rev()
        .map(|(index, surface)| (surface.pos, index))
        .collect::<HashMap<_, _>>();
    let mut coedges_by_edge = HashMap::<_, Vec<_>>::new();
    for (index, coedge) in ir.geometry.coedges.iter().enumerate() {
        coedges_by_edge
            .entry(coedge.edge.clone())
            .or_default()
            .push(index);
    }
    let mut attached_curves = HashSet::new();
    let mut binding_counts = ConsolidatedCurveBindingCounts::default();
    let mut partner_support_blocks = HashSet::new();

    let mut pending = VecDeque::new();
    let freeform_candidates = std::cell::OnceCell::new();
    for resolved in edge_blocks.resolve_all(ctx, data, records, refusal)? {
        pending.push_back(resolved);
    }
    while let Some(mut resolved) = pending.pop_front() {
        let Some(run) = complete_runs.get(&resolved.block.pcurves[0].pos) else {
            continue;
        };
        let mut sides: [IntcurveSupportSide; 2] =
            std::array::from_fn(|_| IntcurveSupportSide::new());
        let mut standard_endpoint_loci = None;
        for (side, binding) in resolved.supports.iter().enumerate() {
            let pcurve = &resolved.block.pcurves[side];
            let support_tag = match surface_alias_tags.get(&pcurve.support_id) {
                Some(canonical) => canonical.as_ref().copied(),
                None => Some(pcurve.support_id),
            };
            if let Some(surface_id) =
                support_tag.and_then(|tag| standard_carrier_surfaces.get(&tag))
            {
                let Some(surface_id) = surface_id else {
                    continue;
                };
                let Some(surface_geometry) = surface_indices
                    .get(surface_id)
                    .map(|&index| &ir.geometry.surfaces[index].geometry)
                else {
                    continue;
                };
                let Some(geometry) =
                    consolidated_jet_pcurve(pcurve, &ConsolidatedCarrierChart::Identity, refusal)
                else {
                    continue;
                };
                if standard_endpoint_loci.is_none() {
                    standard_endpoint_loci = standard_carrier_endpoint_loci(
                        admission.context(),
                        &geometry,
                        surface_geometry,
                        resolved.block.parameters.range.endpoints(),
                    )?;
                }
                sides[side] = IntcurveSupportSide {
                    surface: Some(surface_id.clone()),
                    pcurve: Some(geometry.into()),
                    ..IntcurveSupportSide::new()
                };
                continue;
            }
            if let Some(
                crate::families::consolidated::records::ConsolidatedSupportBinding::NurbsCarrier {
                    pos,
                    offset,
                },
            ) = binding
            {
                let Some(&carrier_index) = carrier_indices.get(pos) else {
                    continue;
                };
                let Some(support) = freeform_surface_ids.get(carrier_index) else {
                    continue;
                };
                let support = support.clone();
                let surface = if offset.get() == 0.0 {
                    support
                } else {
                    let key = (*pos, Some(offset.get().to_bits()));
                    if let Some(id) = surface_ids.get(&key) {
                        id.clone()
                    } else {
                        let id = crate::resource::compose_index_id(
                            &cadmpeg_ir::identity_namespace!(
                                "catia",
                                "consolidated",
                                "nurbs-offset"
                            ),
                            ir.geometry.surfaces.len(),
                            SurfaceId::mint,
                        )?;
                        annotate(
                            annotations,
                            &id,
                            "consolidated_a5_03_34_offset_cache",
                            u64_from_index(*pos),
                            "resolved_pcurve_support",
                            Exactness::Unknown,
                        )?;
                        admission.charge()?;
                        let surface_owner_id = id.clone();
                        surface_indices.insert(id.clone(), ir.geometry.surfaces.len());
                        ir.geometry.surfaces.push(Surface::new(
                            surface_owner_id,
                            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                                record: None,
                            }),
                        ));
                        let procedural_id = crate::resource::compose_index_id(
                            &cadmpeg_ir::identity_namespace!(
                                "catia",
                                "consolidated",
                                "nurbs-offset-construction"
                            ),
                            ir.geometry.procedural_surfaces.len(),
                            ProceduralSurfaceId::mint,
                        )?;
                        annotate(
                            annotations,
                            &procedural_id,
                            "consolidated_a5_03_34_constant_normal_offset",
                            u64_from_index(*pos),
                            "resolved_pcurve_support",
                            Exactness::Derived,
                        )?;
                        admission.charge()?;
                        let procedural_owner_id = id.clone();
                        let _attached = ir.geometry.add_procedural_surface(&procedural_owner_id, ProceduralSurface::new(
                                procedural_id,
                                ProceduralSurfaceDefinition::Offset(
                                    cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                                        support,
                                        *offset,
                                    ),
                                ),
                                None,
                            ));
                        let stored_id = id.clone();
                        surface_ids.insert(key, stored_id);
                        id
                    }
                };
                let chart = ConsolidatedCarrierChart::Identity;
                let Some(geometry) = consolidated_jet_pcurve(pcurve, &chart, refusal) else {
                    continue;
                };
                sides[side] = IntcurveSupportSide {
                    surface: Some(surface),
                    pcurve: Some(geometry.into()),
                    ..IntcurveSupportSide::new()
                };
                continue;
            }
            let (key, carrier, source_object, chart, annotation_kind, namespace) = match binding {
                Some(crate::families::consolidated::records::ConsolidatedSupportBinding::Cylinder { pos }) => {
                    let Some(cylinder) = standalone.get(pos) else {
                        continue;
                    };
                    (
                        (*pos, None),
                        cylinder.surface_geometry(),
                        None,
                        ConsolidatedCarrierChart::Scaled(cylinder.carrier.chart),
                        "consolidated_b2_03_28_cylinder",
                        cadmpeg_ir::identity_namespace!("catia", "consolidated", "cylinder"),
                    )
                }
            Some(crate::families::consolidated::records::ConsolidatedSupportBinding::Cone { pos }) => {
                let Some(cone) = cones.get(pos) else {
                    continue;
                };
                (
                    (*pos, None),
                    crate::families::b2::records::b2_cone_geometry(cone),
                    None,
                    ConsolidatedCarrierChart::Scaled(cone.chart()),
                    "consolidated_b2_03_29_cone",
                    cadmpeg_ir::identity_namespace!("catia", "consolidated", "cone"),
                )
            }
            Some(crate::families::consolidated::records::ConsolidatedSupportBinding::Sphere { pos }) => {
                let Some(sphere) = spheres.get(pos) else {
                    continue;
                };
                (
                    (*pos, None),
                    crate::families::b2::records::b2_sphere_geometry(sphere),
                    None,
                    ConsolidatedCarrierChart::Scaled(sphere.chart()),
                    "consolidated_b2_03_2a_sphere",
                    cadmpeg_ir::identity_namespace!("catia", "consolidated", "sphere"),
                )
            }
            Some(crate::families::consolidated::records::ConsolidatedSupportBinding::Torus { pos }) => {
                let Some(torus) = tori.get(pos) else {
                    continue;
                };
                (
                    (*pos, None),
                    crate::families::b2::records::b2_torus_geometry(torus),
                    None,
                    ConsolidatedCarrierChart::Scaled(torus.chart()),
                    "consolidated_b2_03_2b_torus",
                    cadmpeg_ir::identity_namespace!("catia", "consolidated", "torus"),
                )
            }
            Some(crate::families::consolidated::records::ConsolidatedSupportBinding::Plane { pos }) => {
                let Some(plane) = planes.get(pos) else {
                    continue;
                };
                let Some(carrier) = crate::families::b2::records::b2_plane_geometry(plane)
                else {
                    continue;
                };
                (
                    (*pos, None),
                    carrier,
                    None,
                    ConsolidatedCarrierChart::Identity,
                    "consolidated_b2_03_27_plane",
                    cadmpeg_ir::identity_namespace!("catia", "consolidated", "plane"),
                )
            }
            Some(
                crate::families::consolidated::records::ConsolidatedSupportBinding::Circle { .. }
                | crate::families::consolidated::records::ConsolidatedSupportBinding::NurbsCarrier { .. },
            )
            | None => continue,
        };
            let surface = if let Some(id) = surface_ids.get(&key) {
                id.clone()
            } else {
                let id = crate::resource::compose_index_id(
                    &namespace,
                    ir.geometry.surfaces.len(),
                    SurfaceId::mint,
                )?;
                annotate(
                    annotations,
                    &id,
                    annotation_kind,
                    u64_from_index(key.0),
                    "resolved_pcurve_support",
                    Exactness::ByteExact,
                )?;
                admission.charge()?;
                let surface_owner_id = id.clone();
                surface_indices.insert(id.clone(), ir.geometry.surfaces.len());
                ir.geometry.surfaces.push(Surface {
                    source_object,
                    ..Surface::new(surface_owner_id, carrier)
                });
                let stored_id = id.clone();
                surface_ids.insert(key, stored_id);
                id
            };

            let Some(geometry) = consolidated_jet_pcurve(pcurve, &chart, refusal) else {
                continue;
            };
            sides[side] = IntcurveSupportSide {
                surface: Some(surface),
                pcurve: Some(geometry.into()),
                ..IntcurveSupportSide::new()
            };
        }
        if resolved.endpoint_loci.is_none() {
            resolved.endpoint_loci = standard_endpoint_loci;
        }
        let resolved_side = match sides
            .each_ref()
            .map(|side| side.surface.is_some() && side.pcurve.is_some())
        {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        };
        let inferred_partner = if let Some(resolved_side) = resolved_side {
            let partner = usize::from(resolved_side == 0);
            let resolved_geometry = sides[resolved_side]
                .surface
                .as_ref()
                .and_then(|id| surface_indices.get(id))
                .map(|&index| &ir.geometry.surfaces[index].geometry);
            if let (Some(resolved_geometry), Some(resolved_pcurve)) =
                (resolved_geometry, sides[resolved_side].pcurve.as_ref())
            {
                if let Some(partner_pcurve) = consolidated_jet_pcurve(
                    &resolved.block.pcurves[partner],
                    &ConsolidatedCarrierChart::Identity,
                    refusal,
                ) {
                    let candidates = freeform_candidates.get_or_init(|| {
                        freeform_surfaces
                            .iter()
                            .map(|surface| {
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                                    surface.geometry.clone(),
                                ))
                            })
                            .collect::<Vec<_>>()
                    });
                    let carrier = unique_paired_surface_lift_match(
                        admission.context(),
                        &resolved_pcurve.geometry,
                        resolved_geometry,
                        &partner_pcurve,
                        resolved.block.parameters.range.endpoints(),
                        candidates.iter().enumerate(),
                    )?;
                    if let Some(carrier) = carrier {
                        sides[partner] = IntcurveSupportSide {
                            surface: Some(freeform_surface_ids[carrier].clone()),
                            pcurve: Some(partner_pcurve.into()),
                            ..IntcurveSupportSide::new()
                        };
                        partner_support_blocks.insert(resolved.block.pcurves[0].pos);
                        Some((resolved_side, carrier))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else if sides
            .iter()
            .all(|side| side.surface.is_some() && side.pcurve.is_some())
        {
            // A block can bind both sides itself. Where one of them is a NURBS
            // carrier, it is the partner of the other, as an inferred carrier is.
            let carriers = sides.each_ref().map(|side| {
                freeform_surface_ids
                    .iter()
                    .position(|id| side.surface.as_ref() == Some(id))
            });
            match carriers {
                [None, Some(carrier)] => Some((0, carrier)),
                [Some(carrier), None] => Some((1, carrier)),
                _ => None,
            }
        } else {
            None
        };
        let exact_side_count = sides
            .iter()
            .filter(|side| side.surface.is_some() && side.pcurve.is_some())
            .count();
        if exact_side_count == 0 {
            continue;
        }
        let selected_attachment = resolved.endpoint_loci.as_ref().and_then(|loci| {
            let near = |number: usize| {
                edge_ends.points()[number].distance(loci[0])
                    <= crate::families::ENDPOINT_MATCH_TOLERANCE_MM
            };
            unique_endpoint_pair_match(
                *loci,
                edge_ends
                    .nearby(loci[0])
                    // Each edge has two ends; take an edge with two near ends once.
                    .filter(|&(number, _)| number % 2 == 0 || !near(number ^ 1))
                    .map(|(number, _)| number / 2)
                    .filter(|&index| !attached_curves.contains(&attachable_edges[index].2))
                    .map(|index| (index, attachable_edges[index].4)),
            )
        });
        let attachment = selected_attachment.map(|(index, reversed)| {
            let (edge, procedure, curve, surfaces, _) = &attachable_edges[index];
            (
                (
                    *edge,
                    *procedure,
                    curve.clone(),
                    [surfaces[0].clone(), surfaces[1].clone()],
                ),
                reversed,
            )
        });
        macro_rules! option_or_none {
            ($value:expr) => {
                match $value {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }
        let attachment = match attachment {
            Some((identity, reversed)) => (|| -> Result<Option<_>, cadmpeg_core::CodecError> {
                if reversed {
                    let label = format!(
                            "consolidated surface-curve pcurve of the edge block at byte {} reversed onto its edge",
                            resolved.block.pcurves[0].pos);
                    let reversed_pcurves = sides.each_ref().map(|side| match &side.pcurve {
                        Some(pcurve) => crate::nurbs::reverse_pcurve_geometry(
                            &pcurve.geometry,
                            resolved.block.parameters.range.endpoints(),
                            refusal,
                            &label,
                        )
                        .map(Some),
                        None => Some(None),
                    });
                    let [Some(first), Some(second)] = reversed_pcurves else {
                        return Ok(None);
                    };
                    for (side, pcurve) in sides.iter_mut().zip([first, second]) {
                        side.pcurve = pcurve.map(Into::into);
                    }
                }
                let (_, _, _, standard_surfaces) = &identity;
                let unique_resolved_side = match sides
                    .each_ref()
                    .map(|side| side.surface.is_some() && side.pcurve.is_some())
                {
                    [true, false] => Some(0),
                    [false, true] => Some(1),
                    _ => None,
                };
                let resolved_side = inferred_partner
                    .map(|(resolved_side, _)| resolved_side)
                    .or(unique_resolved_side);
                let partner_pcurves = if let Some(resolved_side) = resolved_side {
                    let resolved_surface = option_or_none!(sides[resolved_side].surface.as_ref());
                    let geometry_of = |id: &SurfaceId| {
                        surface_indices
                            .get(id)
                            .map(|&index| &ir.geometry.surfaces[index].geometry)
                    };
                    let resolved_geometry = option_or_none!(geometry_of(resolved_surface));
                    let matches = standard_surfaces.each_ref().map(|id| {
                        geometry_of(id).is_some_and(|geometry| {
                            same_locus_chart_shift(geometry, resolved_geometry).is_some()
                        })
                    });
                    let standard_resolved_side = match matches {
                        [true, false] => Some(0),
                        [false, true] => Some(1),
                        _ => None,
                    };
                    if let Some(standard_resolved_side) = standard_resolved_side {
                        let partner = usize::from(resolved_side == 0);
                        let standard_partner_side = usize::from(standard_resolved_side == 0);
                        if let Some((_, carrier)) = inferred_partner {
                            let standard_partner = &standard_surfaces[standard_partner_side];
                            let standard_partner_geometry =
                                option_or_none!(geometry_of(standard_partner));
                            if !matches!(
                                standard_partner_geometry,
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                            ) && *standard_partner_geometry
                                != SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                                    freeform_surfaces[carrier].geometry.clone(),
                                ))
                            {
                                return Ok(Some((identity, None)));
                            }
                        }
                        let standard_partner_geometry =
                            option_or_none!(geometry_of(&standard_surfaces[standard_partner_side]));
                        let partner_pcurve = match &sides[partner].pcurve {
                            Some(pcurve) => pcurve.geometry.clone(),
                            None => {
                                let partner_points = resolved.block.pcurves[partner]
                                    .sites
                                    .iter()
                                    .map(|site| site.point.get())
                                    .collect::<Vec<_>>();
                                let Some(chart) = (match resolved.shared_loci.as_deref() {
                                    Some(loci) => solve_planar_chart_rechart(
                                        admission.context(),
                                        &partner_points,
                                        &resolved.block.pcurves[partner].sites.iter().flat_map(
                                            |site| {
                                                [
                                                    site.first_derivatives.get(),
                                                    site.second_derivatives.get(),
                                                ]
                                            },
                                        ),
                                        loci,
                                        standard_partner_geometry,
                                    )?,
                                    None => None,
                                }) else {
                                    return Ok(Some((identity, None)));
                                };
                                let Some(mut pcurve) = consolidated_jet_pcurve(
                                    &resolved.block.pcurves[partner],
                                    &chart,
                                    refusal,
                                ) else {
                                    return Ok(None);
                                };
                                if reversed {
                                    let label = format!(
                                            "consolidated partner pcurve of the edge block at byte {} reversed onto its edge",
                                            resolved.block.pcurves[0].pos);
                                    pcurve =
                                        option_or_none!(crate::nurbs::reverse_pcurve_geometry(
                                            &pcurve,
                                            resolved.block.parameters.range.endpoints(),
                                            refusal,
                                            &label,
                                        ));
                                }
                                pcurve
                            }
                        };
                        let standard_surface_geometry = option_or_none!(geometry_of(
                            &standard_surfaces[standard_resolved_side]
                        ));
                        let resolved_pcurve = match rechart_equivalent_surface_pcurve(
                            &option_or_none!(sides[resolved_side].pcurve.as_ref()).geometry,
                            resolved_geometry,
                            standard_surface_geometry,
                        ) {
                            Ok(Some(pcurve)) => pcurve,
                            Ok(None) => return Ok(None),
                            Err(RechartFailure) => {
                                binding_counts.rechart_numeric_failures = binding_counts
                                    .rechart_numeric_failures
                                    .checked_add(1)
                                    .ok_or_else(|| {
                                        cadmpeg_core::CodecError::malformed(
                                            "rechart numeric failure count overflow",
                                        )
                                    })?;
                                return Ok(None);
                            }
                        };
                        let standard_geometries = if standard_resolved_side == 0 {
                            [resolved_pcurve, partner_pcurve]
                        } else {
                            [partner_pcurve, resolved_pcurve]
                        };
                        let edge = &ir.geometry.edges[identity.0];
                        let edge_id = &edge.id;
                        let edge_endpoints = [
                            *option_or_none!(edge
                                .start()
                                .and_then(|vertex| vertex_positions.get(vertex))),
                            *option_or_none!(edge
                                .end()
                                .and_then(|vertex| vertex_positions.get(vertex))),
                        ];
                        let edge_allowance = [
                            edge.tolerance,
                            edge.start()
                                .and_then(|vertex| vertex_tolerances.get(vertex))
                                .copied()
                                .flatten(),
                            edge.end()
                                .and_then(|vertex| vertex_tolerances.get(vertex))
                                .copied()
                                .flatten(),
                        ]
                        .into_iter()
                        .flatten()
                        .map(cadmpeg_ir::scalar::PositiveLength::get)
                        .fold(cadmpeg_ir::units::COINCIDENCE_TOLERANCE, f64::max);
                        let mut coedges = Vec::new();
                        for (side, surface) in standard_surfaces.iter().enumerate() {
                            let mut selected_coedge = None;
                            for &index in coedges_by_edge.get(edge_id).into_iter().flatten() {
                                if ir.geometry.coedges[index].pcurves.is_empty()
                                    && coedge_surfaces[index].as_ref() == Some(surface)
                                    && selected_coedge.replace(index).is_some()
                                {
                                    selected_coedge = None;
                                    break;
                                }
                            }
                            let Some(coedge) = selected_coedge else {
                                continue;
                            };
                            let mut geometry = standard_geometries[side].clone();
                            if matches!(
                                ir.geometry.coedges[coedge].sense,
                                cadmpeg_ir::topology::Sense::Reversed
                            ) {
                                let label = format!(
                                        "standard pcurve of the edge block at byte {} reversed onto coedge {coedge}",
                                        resolved.block.pcurves[0].pos);
                                let Some(reversed_geometry) = crate::nurbs::reverse_pcurve_geometry(
                                    &geometry,
                                    resolved.block.parameters.range.endpoints(),
                                    refusal,
                                    &label,
                                ) else {
                                    continue;
                                };
                                geometry = reversed_geometry;
                            }
                            let Some(surface_geometry) = geometry_of(surface) else {
                                continue;
                            };
                            let Some(solved_surface) = surface_geometry.solved() else {
                                continue;
                            };
                            let face_allowance = coedge_face_tolerances
                                .get(coedge)
                                .copied()
                                .flatten()
                                .map_or(edge_allowance, |value| edge_allowance.max(value.get()));
                            if pcurve_lift_reaches_endpoints(
                                admission.context(),
                                &geometry,
                                solved_surface,
                                resolved.block.parameters.range.endpoints(),
                                edge_endpoints,
                                face_allowance,
                            )? {
                                coedges.push((coedge, geometry));
                            }
                        }
                        if coedges.is_empty() {
                            None
                        } else {
                            Some(ConsolidatedStandardFaceBinding {
                                coedges,
                                standard_surfaces: [
                                    standard_surfaces[0].clone(),
                                    standard_surfaces[1].clone(),
                                ],
                                edge_pcurves: standard_geometries,
                                inferred_partner: inferred_partner
                                    .map(|(_, carrier)| (standard_partner_side, carrier)),
                            })
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                Ok(Some((identity, partner_pcurves)))
            })()?,
            None => None,
        };
        let mut bound_new_standard_surface = false;
        if let Some((_, Some(binding))) = attachment.as_ref() {
            if let Some((standard_partner_side, carrier)) = binding.inferred_partner {
                let surface_id = &binding.standard_surfaces[standard_partner_side];
                if let Some(&index) = surface_indices.get(surface_id) {
                    let surface = &mut ir.geometry.surfaces[index];
                    if matches!(
                        surface.geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                    ) {
                        surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                            freeform_surfaces[carrier].geometry.clone(),
                        ));
                        annotations.derived(&surface.id, "geometry")?;
                        binding_counts.standard_face_surfaces = binding_counts
                            .standard_face_surfaces
                            .checked_add(1)
                            .ok_or_else(|| {
                                cadmpeg_core::CodecError::malformed(
                                    "standard face surface count overflow",
                                )
                            })?;
                        bound_new_standard_surface = true;
                    }
                    let copy_side = |side: usize| IntcurveSupportSide {
                        surface: Some(binding.standard_surfaces[side].clone()),
                        pcurve: Some(binding.edge_pcurves[side].clone().into()),
                        ..IntcurveSupportSide::new()
                    };
                    sides = [copy_side(0), copy_side(1)];
                }
            }
        }
        if bound_new_standard_surface {
            pending.push_back(resolved);
            continue;
        }
        if let Some(((_, _, _, standard_surfaces), _)) = &attachment {
            keep_other_face_surface(&mut sides, standard_surfaces, |id| {
                surface_indices
                    .get(id)
                    .map(|&index| &ir.geometry.surfaces[index].geometry)
            });
        }
        let context = IntcurveSupportContext::over_interval(sides, resolved.block.parameters.range);
        let definition = if exact_side_count == 2 {
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            }
        } else {
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context,
                    tail: None,
                },

                fit_tolerance: None,
            }
        };
        if let Some(((edge_index, procedure_index, curve_id, _), partner_pcurves)) = attachment {
            let attached_id = curve_id.clone();
            attached_curves.insert(attached_id);
            binding_counts.standard_edges = binding_counts
                .standard_edges
                .checked_add(1)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("standard edge count overflow")
                })?;
            if let Some(partner_pcurves) = partner_pcurves {
                if partner_pcurves.coedges.len() == 2 {
                    binding_counts.partner_face_pcurve_pairs = binding_counts
                        .partner_face_pcurve_pairs
                        .checked_add(1)
                        .ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed(
                                "partner face pcurve pair count overflow",
                            )
                        })?;
                }
                binding_counts.standard_face_pcurves = binding_counts
                    .standard_face_pcurves
                    .checked_add(partner_pcurves.coedges.len())
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("standard face pcurve count overflow")
                    })?;
                for (coedge_index, geometry) in partner_pcurves.coedges {
                    let pcurve_id = crate::resource::compose_index_id(
                        &cadmpeg_ir::identity_namespace!(
                            "catia",
                            "consolidated",
                            "standard-pcurve"
                        ),
                        ir.geometry.pcurves.len(),
                        PcurveId::mint,
                    )?;
                    annotate(
                        annotations,
                        &pcurve_id,
                        "consolidated_edge_run",
                        u64_from_index(run.edge.pcurves[0].pos),
                        "resolved_face_side_pcurve",
                        Exactness::Derived,
                    )?;
                    admission.charge()?;
                    let pcurve_owner_id = pcurve_id.clone();
                    ir.geometry.pcurves.push(Pcurve {
                        id: pcurve_owner_id,
                        geometry,
                        metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                            None,
                            Some(cadmpeg_ir::scalar::FiniteVector::from(
                                resolved.block.parameters.range,
                            )),
                            None,
                        ),
                    });
                    ir.geometry.coedges[coedge_index].pcurves.push(
                        PcurveUse::over(
                            pcurve_id,
                            resolved.block.parameters.range.endpoints(),
                            false,
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                    );
                    annotations.derived(&ir.geometry.coedges[coedge_index].id, "pcurves")?;
                }
            }
            ir.geometry.edges[edge_index].set_param_range(Some(
                cadmpeg_ir::scalar::ParameterInterval::from(resolved.block.parameters.range),
            ));
            let procedural = &mut ir.geometry.procedural_curves[procedure_index];
            procedural.replace_definition(definition);
            annotate(
                annotations,
                &procedural.id,
                "consolidated_edge_run",
                u64_from_index(run.edge.pcurves[0].pos),
                "resolved_surface_curve_bound_to_standard_edge",
                Exactness::Derived,
            )?;
            annotations.derived(&procedural.id, "definition")?;
        } else {
            let curve_id = crate::resource::compose_index_id(
                &cadmpeg_ir::identity_namespace!("catia", "consolidated", "curve"),
                ir.geometry.curves.len(),
                CurveId::mint,
            )?;
            annotate(
                annotations,
                &curve_id,
                "consolidated_edge_run",
                u64_from_index(run.edge.pcurves[0].pos),
                "procedural_curve_cache",
                Exactness::Unknown,
            )?;
            admission.charge()?;
            let curve_owner_id = curve_id.clone();
            ir.geometry.curves.push(Curve::new(
                curve_owner_id,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            ));
            let procedural_id = crate::resource::compose_index_id(
                &cadmpeg_ir::identity_namespace!("catia", "consolidated", "construction"),
                ir.geometry.procedural_curves.len(),
                ProceduralCurveId::mint,
            )?;
            annotate(
                annotations,
                &procedural_id,
                "consolidated_edge_run",
                u64_from_index(run.edge.pcurves[0].pos),
                "resolved_surface_curve",
                Exactness::Derived,
            )?;
            annotations.derived(&procedural_id, "definition")?;
            admission.charge()?;
            let _attached = ir
                .geometry
                .add_procedural_curve(&curve_id, ProceduralCurve::new(procedural_id, definition));
        }
    }
    binding_counts.partner_supports = partner_support_blocks.len();
    Ok(binding_counts)
}

/// Where one side of `sides` alone has a surface and a pcurve, and it is the
/// surface of one face of the edge, names the surface of the other face in the
/// other side.
fn keep_other_face_surface<'a>(
    sides: &mut [IntcurveSupportSide; 2],
    face_surfaces: &[SurfaceId; 2],
    geometry_of: impl Fn(&SurfaceId) -> Option<&'a SurfaceGeometry>,
) {
    let [first, second] = sides;
    let (exact, open) = match (&first.pcurve, &second.pcurve) {
        (Some(_), None) => (first, second),
        (None, Some(_)) => (second, first),
        _ => return,
    };
    let Some(exact) = exact.surface.as_ref() else {
        return;
    };
    let mut faces = face_surfaces.each_ref().map(|id| id == exact);
    if faces == [false, false] {
        let Some(exact) = geometry_of(exact) else {
            return;
        };
        faces = face_surfaces.each_ref().map(|id| {
            geometry_of(id).is_some_and(|face| same_locus_chart_shift(face, exact).is_some())
        });
    }
    let other = match faces {
        [true, false] => &face_surfaces[1],
        [false, true] => &face_surfaces[0],
        _ => return,
    };
    open.surface.get_or_insert_with(|| other.clone());
}

const CONSOLIDATED_SITE_TOLERANCE: f64 = 2e-3;
/// The relative difference at which two motions give one derivative.
const EPS_MOTION_DERIVATIVE: f64 = 1.0e-9;

fn solve_planar_chart_rechart(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    sites: &[[f64; 2]],
    derivatives: &(impl Iterator<Item = [f64; 2]> + Clone),
    loci: &[Point3],
    target: &SurfaceGeometry,
) -> Result<Option<ConsolidatedCarrierChart>, cadmpeg_core::CodecError> {
    if !matches!(
        target,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ) || sites.len() != loci.len()
    {
        return Ok(None);
    }
    let images = loci
        .iter()
        .map(|locus| -> Result<_, cadmpeg_core::decode::ResourceLimit> {
            let Some(uv) = cadmpeg_ir::eval::analytic_surface_parameters(target, *locus) else {
                return Ok(None);
            };
            let uv = cadmpeg_ir::math::Point2::from(uv);
            let Some(back) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::surface_point(ctx, target, uv.u, uv.v),
                )?)?
            else {
                return Ok(None);
            };
            Ok(((back.x - locus.x)
                .hypot(back.y - locus.y)
                .hypot(back.z - locus.z)
                <= CONSOLIDATED_SITE_TOLERANCE)
                .then_some([uv.u, uv.v]))
        })
        .collect::<Result<Option<Vec<_>>, _>>()?;
    let Some(images) = images else {
        return Ok(None);
    };
    let count = images.len();
    if count < 2 {
        return Ok(None);
    }
    let Some(count) = f64_from_index(count) else {
        return Ok(None);
    };
    let scale = 1.0 / count;
    let mean = |values: &[[f64; 2]]| {
        values.iter().fold([0.0, 0.0], |acc, value| {
            [acc[0] + value[0] * scale, acc[1] + value[1] * scale]
        })
    };
    let stored_center = mean(sites);
    let image_center = mean(&images);
    // Two-dimensional orthogonal Procrustes. `dot` and `cross` accumulate the
    // rotation's cosine and sine lanes; the reflected solution swaps the sign
    // of the image's second chart coordinate.
    let centered = |values: &[[f64; 2]], center: [f64; 2]| -> Option<Vec<[f64; 2]>> {
        if values
            .iter()
            .flatten()
            .chain(&center)
            .any(|value| !value.is_finite())
        {
            return None;
        }
        let mut offsets = values
            .iter()
            .map(|value| [value[0] - center[0], value[1] - center[1]])
            .collect::<Vec<_>>();
        let mut scale = offsets
            .iter()
            .flatten()
            .fold(0.0_f64, |scale, value| scale.max(value.abs()));
        if !scale.is_finite() {
            let frame = values
                .iter()
                .flatten()
                .chain(&center)
                .fold(0.0_f64, |scale, value| scale.max(value.abs()));
            offsets = values
                .iter()
                .map(|value| {
                    [
                        value[0] / frame - center[0] / frame,
                        value[1] / frame - center[1] / frame,
                    ]
                })
                .collect::<Vec<_>>();
            scale = offsets
                .iter()
                .flatten()
                .fold(0.0_f64, |scale, value| scale.max(value.abs()));
        }
        if scale == 0.0 {
            return None;
        }
        Some(
            offsets
                .into_iter()
                .map(|value| [value[0] / scale, value[1] / scale])
                .collect::<Vec<_>>(),
        )
    };
    let Some(stored_offsets) = centered(sites, stored_center) else {
        return Ok(None);
    };
    let Some(image_offsets) = centered(&images, image_center) else {
        return Ok(None);
    };
    let (mut dot, mut cross) = (0.0, 0.0);
    let (mut reflected_dot, mut reflected_cross) = (0.0, 0.0);
    for ([su, sv], [iu, iv]) in stored_offsets.into_iter().zip(image_offsets) {
        dot += su * iu + sv * iv;
        cross += su * iv - sv * iu;
        reflected_dot += su * iu - sv * iv;
        reflected_cross += su * iv + sv * iu;
    }
    let candidates = [(dot, cross, 1.0), (reflected_dot, reflected_cross, -1.0)];
    let mut admissible = None;
    for (dot, cross, determinant) in candidates {
        let norm = dot.hypot(cross);
        if !norm.is_finite() || norm <= f64::EPSILON {
            continue;
        }
        let (cosine, sine) = (dot / norm, cross / norm);
        let linear = [[cosine, -sine * determinant], [sine, cosine * determinant]];
        let offset = [
            image_center[0] - (linear[0][0] * stored_center[0] + linear[0][1] * stored_center[1]),
            image_center[1] - (linear[1][0] * stored_center[0] + linear[1][1] * stored_center[1]),
        ];
        let chart = ConsolidatedCarrierChart::Rigid { linear, offset };
        let residual = sites
            .iter()
            .zip(&images)
            .map(|(stored, image)| {
                let mapped = chart.point(*stored);
                (mapped[0] - image[0]).hypot(mapped[1] - image[1])
            })
            .fold(0.0f64, f64::max);
        if !residual.is_finite() {
            continue;
        }
        if residual <= CONSOLIDATED_SITE_TOLERANCE {
            let Some(first) = &admissible else {
                admissible = Some(chart);
                continue;
            };
            // Sites on one line admit a rotation and a reflection. They are one
            // answer when no stored value leaves that line.
            let one_answer = sites.iter().all(|&site| {
                let (a, b) = (first.point(site), chart.point(site));
                (a[0] - b[0]).hypot(a[1] - b[1]) <= CONSOLIDATED_SITE_TOLERANCE
            }) && derivatives.clone().all(|derivative| {
                let (Some(a), Some(b)) =
                    (first.derivative(derivative), chart.derivative(derivative))
                else {
                    return false;
                };
                (a[0] - b[0]).hypot(a[1] - b[1])
                    <= EPS_MOTION_DERIVATIVE * derivative[0].hypot(derivative[1])
            });
            if !one_answer {
                return Ok(None);
            }
        }
    }
    Ok(admissible)
}

fn pcurve_lift_reaches_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    surface: &SolvedSurfaceGeometry,
    range: [f64; 2],
    endpoints: [Point3; 2],
    allowance: f64,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if matches!(surface, SolvedSurfaceGeometry::Unknown { .. }) {
        return Ok(false);
    }
    let lift = |parameter| {
        let uv = match cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
        )? {
            Ok(uv) => uv,
            Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => return Err(limit),
            Err(_) => return Ok(None),
        };
        match cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::surface_point(
            ctx, surface, uv.u, uv.v,
        ))? {
            Ok(point) => Ok(Some(point.get())),
            Err(failure) => failure.non_finite(),
        }
    };
    let (Some(start), Some(end)) = (lift(range[0])?, lift(range[1])?) else {
        return Ok(false);
    };
    Ok(EndMisses::of_known_images([start, end], endpoints)
        .within(allowance)
        .is_some())
}

fn unique_endpoint_pair_match<T>(
    loci: [Point3; 2],
    candidates: impl Iterator<Item = (T, [Point3; 2])>,
) -> Option<(T, bool)> {
    const TOLERANCE: f64 = crate::families::ENDPOINT_MATCH_TOLERANCE_MM;
    let mut matches = candidates.filter_map(|(identity, endpoints)| {
        let sense = EndMisses::new(loci, endpoints).within(TOLERANCE)?.sense()?;
        Some((identity, sense == Sense::Reversed))
    });
    let winner = matches.next()?;
    matches.next().is_none().then_some(winner)
}

fn unique_paired_surface_lift_match<'a, T>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    resolved_pcurve: &PcurveGeometry,
    resolved_surface: &SurfaceGeometry,
    partner_pcurve: &PcurveGeometry,
    parameter_range: [f64; 2],
    candidates: impl Iterator<Item = (T, &'a SurfaceGeometry)>,
) -> Result<Option<T>, cadmpeg_core::decode::ResourceLimit> {
    const TOLERANCE: f64 = 2e-3;
    let ordinary_midpoint = parameter_range[0] + (parameter_range[1] - parameter_range[0]) * 0.5;
    let midpoint = if ordinary_midpoint.is_finite() {
        ordinary_midpoint
    } else {
        let Some(midpoint) =
            cadmpeg_ir::scalar::interpolate(parameter_range[0], parameter_range[1], 0.5)
        else {
            return Ok(None);
        };
        midpoint.get()
    };
    let parameters = [parameter_range[0], midpoint, parameter_range[1]];
    let resolved_lift =
        |parameter| -> Result<Option<FinitePoint3>, cadmpeg_core::decode::ResourceLimit> {
            let Some(uv) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, resolved_pcurve, parameter),
                )?)?
            else {
                return Ok(None);
            };
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, resolved_surface, uv.u, uv.v),
            )?)
        };
    let mut resolved_loci = [None; 3];
    let mut partner_uv = [None; 3];
    for (index, parameter) in parameters.into_iter().enumerate() {
        resolved_loci[index] = resolved_lift(parameter)?;
        partner_uv[index] =
            cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(ctx, partner_pcurve, parameter),
            )?)?;
        if resolved_loci[index].is_none() || partner_uv[index].is_none() {
            return Ok(None);
        }
    }
    let mut winner = None;
    for (identity, surface) in candidates {
        let mut matches = true;
        for (resolved, uv) in resolved_loci.iter().zip(&partner_uv) {
            let (Some(resolved), Some(uv)) = (resolved, uv) else {
                return Ok(None);
            };
            let Some(partner) =
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::surface_point(ctx, surface, uv.u, uv.v),
                )?)?
            else {
                matches = false;
                break;
            };
            let distance = (resolved.x - partner.x)
                .hypot(resolved.y - partner.y)
                .hypot(resolved.z - partner.z);
            if distance.partial_cmp(&TOLERANCE) != Some(std::cmp::Ordering::Less) {
                matches = false;
                break;
            }
        }
        if matches {
            if winner.is_some() {
                return Ok(None);
            }
            winner = Some(identity);
        }
    }
    Ok(winner)
}

/// The chart translation from `source` to `target` when both are the same locus.
fn same_locus_chart_shift(source: &SurfaceGeometry, target: &SurfaceGeometry) -> Option<[f64; 2]> {
    let (SurfaceGeometry::Solved(source), SurfaceGeometry::Solved(target)) = (source, target)
    else {
        return None;
    };
    same_locus_solved_shift(source, target)
}

fn same_locus_solved_shift(
    source: &SolvedSurfaceGeometry,
    target: &SolvedSurfaceGeometry,
) -> Option<[f64; 2]> {
    use SolvedSurfaceGeometry::{Cone, Cylinder, Plane};
    if source == target {
        return Some([0.0; 2]);
    }
    let ([left, right], frames, apex_offset) = match (source, target) {
        (Plane(left), Plane(right)) => (
            [left.origin(), right.origin()],
            [left.frame(), right.frame()],
            None,
        ),
        (Cylinder(left), Cylinder(right)) if left.radius() == right.radius() => (
            [left.origin(), right.origin()],
            [left.frame(), right.frame()],
            None,
        ),
        (Cone(left), Cone(right))
            if left.ratio() == right.ratio() && left.half_angle() == right.half_angle() =>
        {
            let tangent = left.half_angle().get().tan();
            (tangent.is_finite() && tangent != 0.0).then_some(())?;
            (
                [left.origin(), right.origin()],
                [left.frame(), right.frame()],
                Some(left.radius().get() / tangent - right.radius().get() / tangent),
            )
        }
        _ => return None,
    };
    if frames[0] != frames[1] {
        return None;
    }
    let shift = left.vector_from(right.get());
    let along = |axis: Vector3| shift.dot(axis);
    let axis = *frames[0].axis().as_raw();
    let axial = along(axis);
    let (chart, normal_offset) = match source {
        Plane(_) => {
            let reference = *frames[0].reference().as_raw();
            let chart = [along(reference), along(axis.cross(reference))];
            (chart, axial.abs())
        }
        _ => {
            let offset = apex_offset.unwrap_or(axial);
            let residual = |shift: f64, axis: f64| shift - axis * offset;
            let lateral = residual(shift.x, axis.x)
                .hypot(residual(shift.y, axis.y))
                .hypot(residual(shift.z, axis.z));
            ([0.0, axial], lateral)
        }
    };
    let scale = [left.x, left.y, left.z, right.x, right.y, right.z]
        .into_iter()
        .map(f64::abs)
        .fold(1.0f64, f64::max);
    (normal_offset <= EPS_LOCUS_ALIGNMENT * scale).then_some(chart)
}

#[derive(Debug)]
struct RechartFailure;

fn rechart_equivalent_surface_pcurve(
    pcurve: &PcurveGeometry,
    source: &SurfaceGeometry,
    target: &SurfaceGeometry,
) -> Result<Option<PcurveGeometry>, RechartFailure> {
    let (SurfaceGeometry::Solved(source), SurfaceGeometry::Solved(target)) = (source, target)
    else {
        return Ok(None);
    };
    rechart_solved_surface_pcurve(pcurve, source, target)
}

fn rechart_solved_surface_pcurve(
    pcurve: &PcurveGeometry,
    source: &SolvedSurfaceGeometry,
    target: &SolvedSurfaceGeometry,
) -> Result<Option<PcurveGeometry>, RechartFailure> {
    let Some(shift) = same_locus_solved_shift(source, target) else {
        return Ok(None);
    };
    if shift == [0.0; 2] {
        return Ok(Some(pcurve.clone()));
    }
    affine_pcurve_image(pcurve, |[u, v]| [u + shift[0], v + shift[1]], |step| step)
}

/// The image of a line or a NURBS under a map of points and the linear part of
/// that map. `None` for another curve.
fn affine_pcurve_image(
    pcurve: &PcurveGeometry,
    point: impl Fn([f64; 2]) -> [f64; 2],
    step: impl Fn([f64; 2]) -> [f64; 2],
) -> Result<Option<PcurveGeometry>, RechartFailure> {
    Ok(Some(match pcurve {
        PcurveGeometry::Line(line) => {
            let (origin, direction) = (line.origin().get(), *line.direction().as_raw());
            let image = LinePcurve::try_new(
                point([origin.u, origin.v]).into(),
                step([direction.u, direction.v]).into(),
            );
            PcurveGeometry::Line(image.map_err(|_| RechartFailure)?)
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let mut nurbs = nurbs.clone();
            nurbs.try_map_control_points_in_place(|pole| {
                let pole = pole.get();
                FinitePoint2::new(point([pole.u, pole.v]).into()).ok_or(RechartFailure)
            })?;
            PcurveGeometry::Nurbs { nurbs }
        }
        _ => return Ok(None),
    }))
}

fn append_a8_rolling_ball_pools(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    data: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<(), cadmpeg_core::CodecError> {
    for jet in crate::families::a5a8::records::a8_freeform_curves(
        data,
        crate::families::object_frames::object_stream_frames(data),
    ) {
        jet.charge_assumptions(refusal);
        let tag = format!("object_id:{:08x}", jet.object_id);
        push_rolling_ball_surface(
            ir,
            annotations,
            RollingBallSurface {
                pos: jet.pos,
                record: "object_stream_a8_03_32",
                definition: crate::families::a5a8::records::rolling_ball_jet_definition(&jet),
                source_object: Some(cgm_source("surface", jet.object_id)?),
                tags: [
                    &tag,
                    &format!("{tag}:multiplicities:{:?}", jet.multiplicities()),
                ],
                namespaces: [
                    cadmpeg_ir::identity_namespace!("catia", "a8-rolling-ball", "surf"),
                    cadmpeg_ir::identity_namespace!("catia", "a8-rolling-ball", "construction"),
                ],
            },
            refusal,
            admission,
        )?;
    }
    Ok(())
}

struct RollingBallSurface<'a> {
    pos: usize,
    record: &'a str,
    definition: Option<ProceduralSurfaceDefinition>,
    source_object: Option<SourceObjectAssociation>,
    /// Annotation tags of the surface and of its construction.
    tags: [&'a str; 2],
    /// Identity namespaces of the surface and of its construction.
    namespaces: [cadmpeg_ir::ids::IdentityNamespace; 2],
}

fn push_rolling_ball_surface(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl cadmpeg_ir::annotations::AnnotationStorage>,
    jet: RollingBallSurface<'_>,
    refusal: &mut crate::nurbs::LaneRefusals,
    admission: &mut FamilyEntityAdmission<'_, '_>,
) -> Result<Option<usize>, cadmpeg_core::CodecError> {
    let Some(definition) = jet.definition else {
        refusal.push_solver(
            format_args!("{} rolling ball at byte {}", jet.record, jet.pos),
            "states stations that no rolling-ball jet admits",
        );
        return Ok(None);
    };
    let surface_index = ir.geometry.surfaces.len();
    let surface_id =
        crate::resource::compose_index_id(&jet.namespaces[0], surface_index, SurfaceId::mint)?;
    let construction = crate::resource::compose_index_id(
        &jet.namespaces[1],
        ir.geometry.procedural_surfaces.len(),
        ProceduralSurfaceId::mint,
    )?;
    let offset = u64_from_index(jet.pos);
    annotate(
        annotations,
        &surface_id,
        &format!("{}_cache", jet.record),
        offset,
        jet.tags[0],
        Exactness::Unknown,
    )?;
    admission.charge()?;
    ir.geometry.surfaces.push(Surface {
        source_object: jet.source_object,
        ..Surface::new(
            surface_id,
            SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
        )
    });
    annotate(
        annotations,
        &construction,
        jet.record,
        offset,
        jet.tags[1],
        Exactness::ByteExact,
    )?;
    admission.charge()?;
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(construction, definition, None));
    Ok(Some(surface_index))
}

#[cfg(test)]
mod unselected_tests;

#[cfg(test)]
mod tests {
    use crate::test_support::test_geometry::{self, cone_surface, line_pcurve};

    use super::{
        append_consolidated_line_profiles, append_resolved_consolidated_surface_curves,
        append_shared_freeform_pools, attach_standalone_wires, consolidated_line_profiles,
        pcurve_lift_reaches_endpoints, rechart_equivalent_surface_pcurve, same_locus_chart_shift,
        standard_carrier_surface_ids, unique_paired_surface_lift_match, ConsolidatedCarrierChart,
        FreeformSurfacePool, RechartFailure,
    };
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
        SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralCurveId, ShellId, SurfaceId,
        VertexId,
    };
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::topology::{Coedge, Edge, Face, Loop, Point, Sense, Vertex};
    use cadmpeg_ir::AnnotationBuilder;
    use std::collections::HashMap;

    fn solve_planar_chart_rechart(
        sites: &[[f64; 2]],
        loci: &[Point3],
        target: &SurfaceGeometry,
    ) -> Option<ConsolidatedCarrierChart> {
        crate::test_support::with_service_context(|ctx| {
            // A derivative across the line y = x: collinear sites on it stay ambiguous.
            let across = std::iter::once([1.0, -1.0]);
            super::solve_planar_chart_rechart(ctx, sites, &across, loci, target)
        })
        .expect("solve planar chart rechart")
    }

    fn with_admission<T>(run: impl FnOnce(&mut super::FamilyEntityAdmission<'_, '_>) -> T) -> T {
        crate::test_support::with_service_context(|ctx| {
            let mut admission = super::FamilyEntityAdmission::new(ctx);
            run(&mut admission)
        })
    }

    fn pooled_rolling_ball_codes(angle: f64) -> Vec<String> {
        let mut bytes = crate::test_support::test_a5a8::a8_freeform_curve_stream();
        let chord = 0.005_f64;
        for (at, value) in [(60, chord.cos()), (68, chord.sin()), (108, angle)] {
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        let mut ir = CadIr::empty();
        let mut refusal = crate::nurbs::LaneRefusals::new();
        with_admission(|admission| {
            super::append_a8_rolling_ball_pools(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &bytes,
                &mut refusal,
                admission,
            )
        })
        .expect("append the pool");
        assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
        let notes = refusal.take_notes();
        notes.iter().map(|note| note.code.to_string()).collect()
    }

    #[test]
    fn a_pooled_rolling_ball_charges_the_angle_of_its_chord() {
        assert!(pooled_rolling_ball_codes(0.005).is_empty());
        let codes = pooled_rolling_ball_codes(0.0);
        assert_eq!(codes.len(), 1);
        assert!(codes[0].ends_with("geometry.rolling-ball-angle-assumed"));
    }

    #[test]
    fn freeform_surface_pool_entity_limit_refuses_before_curve_append() {
        let bytes = crate::test_support::test_a5a8::a5_freeform_curve_stream();
        crate::test_support::with_entity_limit(0, |ctx| {
            let mut ir = CadIr::empty();
            let mut admission = super::FamilyEntityAdmission::new(ctx);
            let records = crate::wire::records::consolidated_records(&bytes);
            let Err(error) = append_shared_freeform_pools(
                &mut ir,
                &mut AnnotationBuilder::new(),
                super::FreeformSurfacePoolSource {
                    data: &bytes,
                    sources: &[vec![crate::wire::records::SourceExtent::whole(&bytes)]],
                    predecoded_a5: None,
                },
                &records,
                &mut crate::nurbs::LaneRefusals::new(),
                &mut admission,
            ) else {
                panic!("an A5 limiting curve exceeds the zero-entity allowance");
            };
            assert!(matches!(
                error,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                        && limit.operation == "admit CATIA family model entity"
            ));
            assert_eq!(ir.entity_count(), 0);
        });
    }

    #[test]
    fn freeform_wire_entity_limit_refuses_before_endpoint_append() {
        let mut ir = CadIr::empty();
        let curve_id = CurveId::mint("catia:test:curve#wire").expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                NurbsCurve::from_lanes(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                    None,
                    false,
                )
                .expect("valid linear wire curve"),
            )),
        ));
        crate::test_support::with_entity_limit(0, |ctx| {
            let mut admission = super::FamilyEntityAdmission::new(ctx);
            let error = attach_standalone_wires(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &[(curve_id, [0.0, 1.0], 0)],
                &mut admission,
            )
            .expect_err("the first endpoint exceeds the zero-entity allowance");
            assert!(matches!(
                error,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                        && limit.operation == "admit CATIA family model entity"
            ));
            assert!(ir.geometry.points.is_empty());
        });
    }

    #[test]
    fn consolidated_revolution_entity_limit_refuses_before_directrix_append() {
        let bytes = crate::test_support::test_b2::b2_resolved_revolution_stream();
        let records = crate::wire::records::consolidated_records(&bytes);
        let resolved =
            crate::families::b2::records::b2_resolved_revolutions_from_records(&bytes, &records);
        assert_eq!(resolved.len(), 1);
        crate::test_support::with_entity_limit(0, |ctx| {
            let mut ir = CadIr::empty();
            let mut admission = super::FamilyEntityAdmission::new(ctx);
            let Err(error) = super::append_consolidated_revolutions(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &resolved,
                &mut admission,
            ) else {
                panic!("the directrix exceeds the zero-entity allowance");
            };
            assert!(matches!(
                error,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                        && limit.operation == "admit CATIA family model entity"
            ));
            assert_eq!(ir.entity_count(), 0);
        });
    }

    #[test]
    fn incidental_face_header_bytes_in_float_stream_are_not_valid_face_roots() {
        let topology = crate::test_support::test_b5::b5_closed_triangle_stream();
        let mut float_stream = vec![0xb5, 0x03, 0x5f, 0x10];
        float_stream.extend_from_slice(&(-123.456_f32).to_le_bytes());
        for value in [1.25_f32, -2.5_f32, 3.75_f32, -4.125_f32] {
            float_stream.extend_from_slice(&value.to_le_bytes());
        }

        let selection = crate::families::b5::graph::select_object_stream_population(
            &[float_stream.clone(), topology.clone()],
            &std::collections::HashSet::new(),
            None,
            None,
        );
        assert!(selection.selected());
        assert_eq!(selection.source(), topology);

        let raw = crate::families::b5::graph::B5Record {
            offset: 0,
            family: 0xb5,
            class: 0x5f,
            object_id: u32::from_le_bytes((-123.456_f32).to_le_bytes()),
            payload: float_stream[8..].to_vec(),
        };
        assert!(!crate::families::b5::graph::is_valid_face_record(&raw));
    }

    #[test]
    fn object_stream_selection_stops_before_materializing_over_budget_records() {
        let topology = crate::test_support::test_b5::b5_closed_triangle_stream();
        let budget = cadmpeg_core::decode::WorkBudget::new(1);

        let selection = crate::families::b5::graph::select_object_stream_population(
            &[topology],
            &std::collections::HashSet::new(),
            Some(&budget),
            None,
        );

        assert_eq!(selection.run_count(), 1);
        assert!(!selection.selected());
        assert!(selection.source().is_empty());
        assert!(selection.records().is_empty());
        assert!(selection.exhausted());
        assert!(budget.exhausted());
    }

    #[test]
    fn paired_surface_lifts_keep_a_finite_midpoint_in_a_wide_parameter_range() {
        let plane = test_geometry::xy_plane(Point3::new(0.0, 0.0, 0.0));
        let pcurve = line_pcurve(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0));
        assert_eq!(
            crate::test_support::with_service_context(|ctx| unique_paired_surface_lift_match(
                ctx,
                &pcurve,
                &plane,
                &pcurve,
                [-f64::MAX, f64::MAX],
                [(7, &plane)].into_iter(),
            )),
            Ok(Some(7))
        );
    }

    #[test]
    fn cone_locus_equality_accepts_only_the_same_apex_shift() {
        let cone = |origin, radius| {
            cone_surface(
                origin,
                Vector3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                radius,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
        };
        let apex_form = cone(Point3::new(111.0, 0.0, 0.0), 0.0);
        let shifted = cone(Point3::new(107.5, 0.0, 0.0), 3.5);
        let other = cone(Point3::new(107.0, 0.0, 0.0), 3.5);
        assert!(same_locus_chart_shift(&apex_form, &shifted).is_some());
        assert!(same_locus_chart_shift(&apex_form, &other).is_none());
    }

    #[test]
    fn a_shifted_cylinder_or_plane_keeps_the_points_of_its_pcurve() {
        let axis = Vector3::new(0.0, 0.6, 0.8);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let origin = Point3::new(1.0, -2.0, 3.0);
        let along = origin.translated(axis, 5.0);
        let in_plane = origin
            .translated(reference, 4.0)
            .translated(axis.cross(reference), -7.0);
        let cylinder =
            |origin, radius| test_geometry::cylinder_surface(origin, axis, reference, radius);
        let plane = |origin| test_geometry::plane(origin, axis, reference);
        let pcurve = line_pcurve(Point2::new(0.25, 1.5), Point2::new(2.0, -0.5));
        for (source, target) in [
            (cylinder(along, 2.0), cylinder(origin, 2.0)),
            (plane(in_plane), plane(origin)),
        ] {
            let moved = rechart_equivalent_surface_pcurve(&pcurve, &source, &target)
                .expect("finite pcurve rechart")
                .expect("one locus");
            let lifted = |pcurve: &PcurveGeometry, surface| {
                let PcurveGeometry::Line(line) = pcurve else {
                    panic!("line pcurve")
                };
                cadmpeg_ir::eval::decode::surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    surface,
                    line.origin().u,
                    line.origin().v,
                )
                .expect("surface point")
                .get()
            };
            assert!(lifted(&pcurve, &source).distance(lifted(&moved, &target)) < 1.0e-12);
        }
        for (source, target) in [
            (cylinder(along, 2.0), cylinder(origin, 2.5)),
            (cylinder(in_plane, 2.0), cylinder(origin, 2.0)),
            (plane(along), plane(origin)),
        ] {
            assert!(same_locus_chart_shift(&source, &target).is_none());
        }
    }

    #[test]
    fn a_pool_record_without_a_carrier_is_reported() {
        let mut overflowing_guide = crate::test_support::test_a5a8::a5_guide_curve_stream();
        let derivatives = overflowing_guide.len() - 48 - 2 * 96;
        let first_site = derivatives - 96;
        for (at, value) in [
            (first_site, f64::MAX),
            (first_site + 24, f64::MAX),
            (first_site + 32, 1.0),
            (derivatives, f64::MAX),
        ] {
            overflowing_guide[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        for (bytes, code) in [
            (
                crate::test_support::test_b2::b2_offset_support_stream_for([0.0, 0.0, 1.0, 1.0]),
                crate::loss::CatiaLossCode::GeometryOffsetSupportUnbound,
            ),
            (
                overflowing_guide,
                crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid,
            ),
        ] {
            let mut refusal = crate::nurbs::LaneRefusals::new();
            let mut ir = CadIr::empty();
            with_admission(|admission| {
                let records = crate::wire::records::consolidated_records(&bytes);
                let mut annotations = AnnotationBuilder::new();
                let source = super::FreeformSurfacePoolSource {
                    data: &bytes,
                    sources: &[vec![crate::wire::records::SourceExtent::whole(&bytes)]],
                    predecoded_a5: None,
                };
                let pool = append_shared_freeform_pools(
                    &mut ir,
                    &mut annotations,
                    source,
                    &records,
                    &mut refusal,
                    admission,
                )?;
                let alias_tags = HashMap::new();
                let edge_blocks = crate::families::consolidated::records::EdgeBlockCache::default();
                append_resolved_consolidated_surface_curves(
                    &mut ir,
                    &mut annotations,
                    &bytes,
                    &records,
                    pool.as_pool(&alias_tags, &edge_blocks),
                    &mut refusal,
                    admission,
                )
                .map(|_| ())
            })
            .expect("append the pool");
            assert_eq!(ir.entity_count(), 0);
            let codes: Vec<_> = refusal
                .take_notes()
                .into_iter()
                .map(|note| note.code)
                .collect();
            assert_eq!(codes, [code.kind()]);
        }
    }

    #[test]
    fn equivalent_cone_pcurve_moves_to_the_target_axial_origin() {
        let cone = |origin, radius| {
            cone_surface(
                origin,
                Vector3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                radius,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
        };
        let source = cone(Point3::new(107.5, 0.0, 0.0), 3.5);
        let target = cone(Point3::new(111.0, 0.0, 0.0), 0.0);
        let pcurve = line_pcurve(Point2::new(0.25, 1.5), Point2::new(2.0, -0.5));
        assert_eq!(
            rechart_equivalent_surface_pcurve(&pcurve, &source, &target)
                .expect("finite pcurve rechart"),
            Some(line_pcurve(Point2::new(0.25, 5.0), Point2::new(2.0, -0.5)))
        );
    }

    #[test]
    fn equivalent_cone_rechart_reports_overflow_for_finite_nurbs_poles() {
        let cone = |origin, radius| {
            cone_surface(
                origin,
                Vector3::new(-1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                radius,
                1.0,
                std::f64::consts::FRAC_PI_4,
            )
        };
        let shift = f64::MAX * 0.5;
        let source = cone(
            Point3::new(-shift / std::f64::consts::FRAC_PI_4.tan(), 0.0, 0.0),
            shift,
        );
        let target = cone(Point3::new(0.0, 0.0, 0.0), 0.0);
        assert!(same_locus_chart_shift(&source, &target).is_some());
        let pcurve = PcurveGeometry::Nurbs {
            nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![
                    Point2::new(0.0, f64::MAX * 0.75),
                    Point2::new(1.0, f64::MAX * 0.75),
                ],
                None,
                false,
            )
            .expect("finite NURBS fixture"),
        };
        assert!(matches!(
            rechart_equivalent_surface_pcurve(&pcurve, &source, &target),
            Err(RechartFailure),
        ));
    }

    #[test]
    fn consolidated_surface_curve_reuses_one_matching_unresolved_edge_and_keeps_both_faces() {
        let mut ir = CadIr::empty();
        let points = [
            Point3::new(1.0, 4.0, 3.0),
            Point3::new(2.0, 2.0 + 2.0 * 0.5f64.cos(), 3.0 + 2.0 * 0.5f64.sin()),
        ];
        let mut bytes = crate::test_support::test_b2::b2_cylinder_stream();
        for point in points {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            for value in [point.x, point.y, point.z] {
                bytes.extend_from_slice(
                    &(cadmpeg_core::convert::f32_from_f64(value).expect("fixture value fits f32"))
                        .to_le_bytes(),
                );
            }
        }
        let mut edge_run =
            crate::test_support::test_a5_bound::a5_native_edge_run_stream(6, 139, 142);
        let second_pcurve = crate::test_support::test_a5a8::a5_pcurve_stream().len();
        for (offset, value) in [10.0f64, 11.0, 20.0, 21.0].into_iter().enumerate() {
            let start = second_pcurve + 33 + 8 * offset;
            edge_run[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&edge_run);
        let cylinder = crate::families::b2::records::b2_cylinders(&bytes)
            .into_iter()
            .next()
            .expect("one exact cylinder")
            .surface_geometry();

        for (index, position) in points.into_iter().enumerate() {
            ir.geometry.points.push(Point::new(
                PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar"),
                cadmpeg_ir::scalar::FinitePoint3::new(position)
                    .expect("a finite position is a point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex::new(
                VertexId::mint(format!("catia:test:vertex#vertex%23{index}"))
                    .expect("identity grammar"),
                PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar"),
            ));
        }
        let curve_id =
            CurveId::mint("catia:test:curve#standard-curve".to_string()).expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("catia:test:vertex#vertex%231".to_string())
                    .expect("identity grammar"),
                VertexId::mint("catia:test:vertex#vertex%230".to_string())
                    .expect("identity grammar"),
            )),
            ..Edge::new(
                EdgeId::mint("catia:test:edge#standard-edge".to_string())
                    .expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 1.0]))
                    .expect("valid edge carrier"),
            )
        });
        let support_ids = [
            SurfaceId::mint("catia:test:surface#support%230".to_string())
                .expect("identity grammar"),
            SurfaceId::mint("catia:test:surface#support%231".to_string())
                .expect("identity grammar"),
        ];
        ir.geometry
            .surfaces
            .push(Surface::new(support_ids[0].clone(), cylinder));
        ir.geometry.surfaces.push(Surface::new(
            support_ids[1].clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        for (side, support_id) in support_ids.iter().enumerate() {
            let face_id =
                FaceId::mint(format!("catia:test:face#face%23{side}")).expect("identity grammar");
            let loop_id =
                LoopId::mint(format!("catia:test:loop#loop%23{side}")).expect("identity grammar");
            let coedge_id = CoedgeId::mint(format!("catia:test:coedge#coedge%23{side}"))
                .expect("identity grammar");
            ir.geometry.faces.push(Face::new(
                face_id.clone(),
                ShellId::mint("catia:test:shell#shell".to_string()).expect("identity grammar"),
                support_id.clone(),
                Sense::Forward,
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
            ));
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id,
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                        .expect("valid loop ring"),
                ),
            });
            ir.geometry.coedges.push(Coedge::new(
                coedge_id.clone(),
                loop_id,
                EdgeId::mint("catia:test:edge#standard-edge".to_string())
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
        let _attached = ir.geometry.add_procedural_curve(
            &curve_id,
            ProceduralCurve::new(
                ProceduralCurveId::mint(
                    "catia:test:proceduralcurve#standard-intersection".to_string(),
                )
                .expect("identity grammar"),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::without_discontinuities(
                        std::array::from_fn(|side| IntcurveSupportSide {
                            surface: Some(support_ids[side].clone()),
                            ..IntcurveSupportSide::new()
                        }),
                        [0.0, 1.0],
                    )
                    .expect("valid IntcurveSupportContext fixture"),
                    asm: None,
                    cache: None,
                },
            ),
        );

        let attached = with_admission(|admission| {
            append_resolved_consolidated_surface_curves(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                FreeformSurfacePool {
                    surfaces: &[],
                    surface_ids: &[],
                    surface_alias_tags: &HashMap::new(),
                    edge_blocks: &crate::families::consolidated::records::EdgeBlockCache::default(),
                },
                &mut crate::nurbs::LaneRefusals::new(),
                admission,
            )
        })
        .expect("valid source object identity");
        assert_eq!(attached.standard_edges, 1);
        assert_eq!(attached.partner_face_pcurve_pairs, 0);
        assert_eq!(ir.geometry.pcurves.len(), 0);
        assert_eq!(ir.geometry.coedges[0].pcurves.len(), 0);
        assert_eq!(ir.geometry.coedges[1].pcurves.len(), 0);
        assert_eq!(ir.geometry.curves.len(), 1);
        assert_eq!(ir.geometry.edges[0].curve(), Some(&curve_id));
        let ProceduralCurveDefinition::SurfaceCurve { family, .. } =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("one exact support remains a parametric surface curve");
        };
        let context = family.context();
        assert!(
            context
                .sides()
                .iter()
                .any(|side| side.surface.as_ref() == Some(&support_ids[1])),
            "the face surface without a pcurve stays named"
        );
        assert_eq!(
            context
                .sides()
                .iter()
                .filter(|side| side.pcurve.is_some())
                .count(),
            1
        );
        let start = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &context.sides()[0]
                .pcurve
                .as_ref()
                .expect("first pcurve")
                .geometry,
            context.parameter_range().endpoints()[0],
        )
        .expect("reversed pcurve start");
        assert_eq!([start.u, start.v], [0.5, 1.0]);
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([0.0, 1.0])
        );
    }

    fn a_block_that_binds_a_cylinder_and_a_carrier_writes_both_face_pcurves() {
        let mut ir = CadIr::empty();
        let points = [
            Point3::new(1.0, 4.0, 3.0),
            Point3::new(2.0, 2.0 + 2.0 * 0.5f64.cos(), 3.0 + 2.0 * 0.5f64.sin()),
        ];
        let mut bytes = crate::test_support::test_b2::b2_cylinder_stream();
        for point in points {
            bytes.extend_from_slice(&[0x05, 0x08, 0x01]);
            for value in [point.x, point.y, point.z] {
                bytes.extend_from_slice(
                    &(cadmpeg_core::convert::f32_from_f64(value).expect("fixture value fits f32"))
                        .to_le_bytes(),
                );
            }
        }
        let mut edge_run =
            crate::test_support::test_a5_bound::a5_native_edge_run_stream(6, 139, 142);
        let second_pcurve = crate::test_support::test_a5a8::a5_pcurve_stream().len();
        for (offset, value) in [10.0f64, 11.0, 20.0, 21.0].into_iter().enumerate() {
            let start = second_pcurve + 33 + 8 * offset;
            edge_run[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&edge_run);
        let cylinder = crate::families::b2::records::b2_cylinders(&bytes)
            .into_iter()
            .next()
            .expect("one exact cylinder")
            .surface_geometry();

        for (index, position) in points.into_iter().enumerate() {
            ir.geometry.points.push(Point::new(
                PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar"),
                cadmpeg_ir::scalar::FinitePoint3::new(position)
                    .expect("a finite position is a point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex::new(
                VertexId::mint(format!("catia:test:vertex#vertex%23{index}"))
                    .expect("identity grammar"),
                PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar"),
            ));
        }
        let curve_id =
            CurveId::mint("catia:test:curve#standard-curve".to_string()).expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("catia:test:vertex#vertex%231".to_string())
                    .expect("identity grammar"),
                VertexId::mint("catia:test:vertex#vertex%230".to_string())
                    .expect("identity grammar"),
            )),
            ..Edge::new(
                EdgeId::mint("catia:test:edge#standard-edge".to_string())
                    .expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id.clone()), Some([0.0, 1.0]))
                    .expect("valid edge carrier"),
            )
        });
        // The second parameter curve runs from (10, 20) to (11, 21) on this
        // carrier, through the two points that the first one has on the cylinder.
        let carrier = cadmpeg_ir::geometry::NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                1,
                vec![10.0, 10.0, 11.0, 11.0],
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(
                1,
                vec![20.0, 20.0, 21.0, 21.0],
                false,
            ),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![points[0], Point3::new(1.0, 8.0, 3.0)],
                    vec![Point3::new(6.0, 4.0, 3.0), points[1]],
                ],
                None,
            ),
            false,
        )
        .expect("a bilinear carrier");
        let support_ids = [
            SurfaceId::mint("catia:test:surface#support%230".to_string())
                .expect("identity grammar"),
            SurfaceId::mint("catia:test:surface#support%231".to_string())
                .expect("identity grammar"),
        ];
        ir.geometry
            .surfaces
            .push(Surface::new(support_ids[0].clone(), cylinder));
        ir.geometry.surfaces.push(Surface::new(
            support_ids[1].clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(carrier.clone())),
        ));
        let carriers = [crate::families::a5a8::records::FreeformSurface {
            pos: 0,
            identity: None,
            geometry: carrier,
        }];
        for (side, support_id) in support_ids.iter().enumerate() {
            let face_id =
                FaceId::mint(format!("catia:test:face#face%23{side}")).expect("identity grammar");
            let loop_id =
                LoopId::mint(format!("catia:test:loop#loop%23{side}")).expect("identity grammar");
            let coedge_id = CoedgeId::mint(format!("catia:test:coedge#coedge%23{side}"))
                .expect("identity grammar");
            ir.geometry.faces.push(Face::new(
                face_id.clone(),
                ShellId::mint("catia:test:shell#shell".to_string()).expect("identity grammar"),
                support_id.clone(),
                Sense::Forward,
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
            ));
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id,
                boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                        .expect("valid loop ring"),
                ),
            });
            ir.geometry.coedges.push(Coedge::new(
                coedge_id.clone(),
                loop_id,
                EdgeId::mint("catia:test:edge#standard-edge".to_string())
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
        let _attached = ir.geometry.add_procedural_curve(
            &curve_id,
            ProceduralCurve::new(
                ProceduralCurveId::mint(
                    "catia:test:proceduralcurve#standard-intersection".to_string(),
                )
                .expect("identity grammar"),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::without_discontinuities(
                        std::array::from_fn(|side| IntcurveSupportSide {
                            surface: Some(support_ids[side].clone()),
                            ..IntcurveSupportSide::new()
                        }),
                        [0.0, 1.0],
                    )
                    .expect("valid IntcurveSupportContext fixture"),
                    asm: None,
                    cache: None,
                },
            ),
        );

        let attached = with_admission(|admission| {
            append_resolved_consolidated_surface_curves(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                FreeformSurfacePool {
                    surfaces: &carriers,
                    surface_ids: &support_ids[1..],
                    surface_alias_tags: &HashMap::new(),
                    edge_blocks: &crate::families::consolidated::records::EdgeBlockCache::default(),
                },
                &mut crate::nurbs::LaneRefusals::new(),
                admission,
            )
        })
        .expect("valid source object identity");
        assert_eq!(attached.partner_face_pcurve_pairs, 1);
        assert_eq!(ir.geometry.coedges[0].pcurves.len(), 1);
        assert_eq!(ir.geometry.coedges[1].pcurves.len(), 1);
    }

    #[test]
    #[test]
    fn consolidated_pcurve_uses_unique_canonical_surface_alias_tag() {
        let bytes = crate::test_support::test_a5_bound::a5_native_edge_run_stream_with_support(
            6, 139, 142, 0x5678,
        );
        let mut ir = CadIr::empty();
        let surface_id = SurfaceId::mint("catia:test:surface#standard-carrier".to_string())
            .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            source_object: Some(
                crate::assemble::cgm_source("carrier", 0x1234)
                    .expect("build the CGM source object"),
            ),
            ..Surface::new(
                surface_id.clone(),
                test_geometry::xy_plane(Point3::new(0.0, 0.0, 0.0)),
            )
        });

        let counts = with_admission(|admission| {
            append_resolved_consolidated_surface_curves(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                FreeformSurfacePool {
                    surfaces: &[],
                    surface_ids: &[],
                    surface_alias_tags: &HashMap::from([(0x5678, Some(0x1234))]),
                    edge_blocks: &crate::families::consolidated::records::EdgeBlockCache::default(),
                },
                &mut crate::nurbs::LaneRefusals::new(),
                admission,
            )
        })
        .expect("valid source object identity");

        assert_eq!(counts.standard_edges, 0);
        let [procedural] = ir.geometry.procedural_curves.as_slice() else {
            panic!("one consolidated surface curve");
        };
        let context = match procedural.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => context,
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => family.context(),
            _ => panic!("consolidated surface-curve construction"),
        };
        assert!(context
            .sides()
            .iter()
            .all(|side| { side.surface.as_ref() == Some(&surface_id) && side.pcurve.is_some() }));
    }

    #[test]
    fn standard_carrier_index_rejects_duplicate_or_unknown_geometry() {
        let mut ir = CadIr::empty();
        for (id, geometry) in [
            (
                "known-0",
                test_geometry::xy_plane(Point3::new(0.0, 0.0, 0.0)),
            ),
            (
                "known-1",
                test_geometry::xy_plane(Point3::new(0.0, 0.0, 0.0)),
            ),
            (
                "unknown",
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            ),
        ] {
            ir.geometry.surfaces.push(Surface {
                source_object: Some(
                    crate::assemble::cgm_source("carrier", 0x1234)
                        .expect("build the CGM source object"),
                ),
                ..Surface::new(
                    SurfaceId::mint(format!("catia:test:surface#{id}")).expect("identity grammar"),
                    geometry,
                )
            });
        }

        assert_eq!(standard_carrier_surface_ids(&ir).get(&0x1234), Some(&None));
    }

    #[test]
    fn consolidated_sphere_support_lowers_radius_scaled_jets() {
        let bytes = crate::test_support::test_a5_bound::a5_sphere_bound_sixth_turn_stream();
        let sphere = crate::families::b2::records::b2_spheres_from_records(
            &bytes,
            &crate::wire::records::consolidated_records(&bytes),
        )
        .next()
        .expect("sphere carrier");
        let sixth = std::f64::consts::FRAC_PI_3;
        let points = [
            Point3::new(6.0, 2.0, 3.0),
            Point3::new(1.0 + 5.0 * sixth.cos(), 2.0 + 5.0 * sixth.sin(), 3.0),
        ];
        let mut ir = CadIr::empty();
        for (index, position) in points.into_iter().enumerate() {
            ir.geometry.points.push(Point::new(
                PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar"),
                cadmpeg_ir::scalar::FinitePoint3::new(position)
                    .expect("a finite position is a point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex::new(
                VertexId::mint(format!("catia:test:vertex#vertex%23{index}"))
                    .expect("identity grammar"),
                PointId::mint(format!("catia:test:point#point%23{index}"))
                    .expect("identity grammar"),
            ));
        }
        let curve_id = CurveId::mint("catia:test:curve#standard-sphere-curve".to_string())
            .expect("identity grammar");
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
                EdgeId::mint("catia:test:edge#standard-sphere-edge".to_string())
                    .expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::unbounded(Some(curve_id.clone())),
            )
        });
        let support_ids = [
            SurfaceId::mint("catia:test:surface#standard-sphere%230".to_string())
                .expect("identity grammar"),
            SurfaceId::mint("catia:test:surface#standard-sphere%231".to_string())
                .expect("identity grammar"),
        ];
        for support_id in &support_ids {
            ir.geometry.surfaces.push(Surface::new(
                support_id.clone(),
                crate::families::b2::records::b2_sphere_geometry(&sphere),
            ));
        }
        let _attached = ir.geometry.add_procedural_curve(
            &curve_id,
            ProceduralCurve::new(
                ProceduralCurveId::mint(
                    "catia:test:proceduralcurve#standard-sphere-intersection".to_string(),
                )
                .expect("identity grammar"),
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::without_discontinuities(
                        std::array::from_fn(|side| IntcurveSupportSide {
                            surface: Some(support_ids[side].clone()),
                            ..IntcurveSupportSide::new()
                        }),
                        [0.0, 1.0],
                    )
                    .expect("valid IntcurveSupportContext fixture"),
                    asm: None,
                    cache: None,
                },
            ),
        );

        let attached = with_admission(|admission| {
            append_resolved_consolidated_surface_curves(
                &mut ir,
                &mut AnnotationBuilder::new(),
                &bytes,
                &crate::wire::records::consolidated_records(&bytes),
                FreeformSurfacePool {
                    surfaces: &[],
                    surface_ids: &[],
                    surface_alias_tags: &HashMap::new(),
                    edge_blocks: &crate::families::consolidated::records::EdgeBlockCache::default(),
                },
                &mut crate::nurbs::LaneRefusals::new(),
                admission,
            )
        })
        .expect("valid source object identity");
        assert_eq!(attached.standard_edges, 1);
        let context = match ir.geometry.procedural_curves[0].definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => context,
            ProceduralCurveDefinition::SurfaceCurve { family, .. } => family.context(),
            _ => panic!("sphere support keeps a surface construction"),
        };
        let [_, end] = context.parameter_range().endpoints();
        let mut lowered = 0;
        for side in context.sides() {
            let Some(pcurve) = side.pcurve.as_ref() else {
                continue;
            };
            assert!(side
                .surface
                .as_ref()
                .is_some_and(|id| id.as_str().starts_with("catia:consolidated:sphere#")));
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve.geometry,
                end,
            )
            .expect("lowered pcurve end");
            assert!((uv.u - sixth).abs() < 1e-6 && uv.v.abs() < 1e-6, "{uv:?}");
            lowered += 1;
        }
        assert!(lowered > 0);
    }

    fn foreign_plane_chart_sites(
        angle: f64,
        shift: [f64; 2],
    ) -> (SurfaceGeometry, Vec<[f64; 2]>, Vec<Point3>) {
        let origin = Point3::new(7.0, -2.0, 11.0);
        let u_axis = Vector3::new(0.0, 1.0, 0.0);
        let normal = Vector3::new(1.0, 0.0, 0.0);
        let target = SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, normal, u_axis)
                .expect("valid PlaneSurface fixture"),
        );
        let target_sites = [[0.0, 0.0], [3.0, 1.0], [5.0, -2.0], [8.0, 4.0]];
        let loci = target_sites
            .iter()
            .map(|[u, v]| {
                cadmpeg_ir::eval::decode::surface_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &target,
                    *u,
                    *v,
                )
                .expect("plane evaluates")
                .get()
            })
            .collect::<Vec<_>>();
        let (cosine, sine) = (angle.cos(), angle.sin());
        let stored = target_sites
            .iter()
            .map(|[u, v]| {
                [
                    cosine * u - sine * v + shift[0],
                    sine * u + cosine * v + shift[1],
                ]
            })
            .collect::<Vec<_>>();
        (SurfaceGeometry::Solved(target), stored, loci)
    }

    mod rechart_cases;
    mod standalone_wires;

    #[test]
    fn an_exhausted_object_stream_is_given_up_as_a_part_of_the_retained_payload() {
        let bytes = crate::test_support::test_container::standard_catpart();
        crate::test_support::with_service_context(|ctx| {
            let scan = crate::families::scan::FamilyScan::read(ctx, bytes.clone())
                .expect("complete container");
            let payload =
                cadmpeg_ir::ids::UnknownId::mint("catia:payload:unknown#freeform".to_owned())
                    .expect("payload identity");
            let why = crate::loss::CatiaLossCode::TopologyObjectStreamWorkSliceExhausted
                .note("the object-stream graph exceeds its work slice".to_owned());
            let part = super::give_up_object_stream(ctx, &scan, &payload, &why)
                .expect("the part is given up");
            let stub = part.id().as_str().to_owned();
            assert!(stub.starts_with("catia:source:part#"), "{stub}");
            let mut ir = CadIr::empty();
            let mut fidelity = cadmpeg_ir::SourceFidelity::new(
                cadmpeg_ir::hash::digest::Sha256Digest::digest(&bytes),
            );
            let loss = part
                .commit(ctx, &mut ir, &mut fidelity)
                .expect("the part commits");
            assert_eq!(
                loss.code,
                cadmpeg_ir::unknown::part::record_undecoded_kind()
            );
            assert!(
                loss.message
                    .contains("catia/topology.object-stream-work-slice-exhausted: "),
                "{}",
                loss.message
            );
            assert!(
                loss.message.contains(&format!(" record={stub}: ")),
                "{}",
                loss.message
            );
            assert!(
                !loss.message.contains("catia:b5:object-stream"),
                "{}",
                loss.message
            );
            let stubs = ir.native_unknowns("catia").expect("native unknowns");
            let [stub_record] = stubs.as_slice() else {
                panic!("one stub: {stubs:?}");
            };
            assert_eq!(stub_record.id.as_str(), stub);
            assert_eq!(
                stub_record.links,
                [cadmpeg_ir::ids::Identity::from(payload)]
            );
            let retained = fidelity
                .retained_record(&stub)
                .expect("the part is retained");
            assert!(retained.data().is_none(), "the part keeps only a digest");
            assert!(retained.byte_len() > 0);
        });
    }

    #[test]
    fn scoped_a5_refusals_retain_nonzero_extent_notes_for_selected_visible_sheets() {
        use super::{
            freeform_surface_carriers_scoped, owned_patch, FamilyEntityAdmission,
            ScopedCarrierRefusals,
        };
        use crate::layout::surface_terminal_span_tail as layout;
        use std::collections::BTreeMap;

        fn b5_group(reference: u8) -> Vec<u8> {
            let mut payload = vec![0x81, reference, 5, 1];
            for value in [-1.0_f32, 1.0, -1.0, 1.0, -1.0, 1.0] {
                payload.extend(value.to_le_bytes());
            }
            payload.push(3);
            let mut bytes = vec![
                0xb2,
                0x13,
                0x5b,
                u8::try_from(payload.len()).expect("short root"),
                5,
            ];
            bytes.extend(payload);
            bytes
        }

        let mut tail = crate::test_support::test_a5a8::a5_surface_tail();
        tail[layout::PARAMETERS + 8..layout::PARAMETERS + 16]
            .copy_from_slice(&2.0_f64.to_le_bytes());
        let mut a5_record = crate::test_support::test_a5a8::a5_surface_stream_with_tail(&tail);
        a5_record[7] = 0x05;

        let prefix_len = 0x400usize;
        let mut data = vec![0xaa_u8; prefix_len];
        let add_sheet_unit = |bytes: &mut Vec<u8>| -> usize {
            let a5_phys = bytes.len();
            bytes.extend_from_slice(&a5_record);
            bytes.extend([0xb2, 0x03, 0x5f, 4, 0x05, 0x82, 0x05, 0x03, 0x05]);
            bytes.extend([0xb2, 0x03, 0x61, 5, 0x05, 0x81, 0x05, 0x00, 0x13, 0x03]);
            bytes.extend(b5_group(0x05));
            a5_phys
        };
        let selected_a5_phys = add_sheet_unit(&mut data);
        let excluded_a5_phys = add_sheet_unit(&mut data);

        let sources = vec![vec![crate::wire::records::SourceExtent::within(
            &data,
            prefix_len,
            data.len(),
        )
        .expect("extent")]];
        let records = crate::wire::records::consolidated_records_in_sources(&data, &sources)
            .expect("consolidated records");

        let mut scoped = ScopedCarrierRefusals::default();
        let _carriers = crate::test_support::with_service_context(|ctx| {
            freeform_surface_carriers_scoped(ctx, &data, &sources, &records, &mut scoped)
        })
        .expect("scoped carriers");
        assert!(scoped.by_a5_offset.contains_key(&selected_a5_phys));
        assert!(scoped.by_a5_offset.contains_key(&excluded_a5_phys));

        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &data,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::desktop(),
        )
        .expect("context");
        let mut ir = CadIr::empty();
        let mut admission = FamilyEntityAdmission::new(&ctx);
        let mut annotations = AnnotationBuilder::new();
        let mut patch_refusal = crate::nurbs::LaneRefusals::new();
        let selection = crate::container::body_selection::BodySelection {
            source: 0,
            allocation_ends: vec![4],
        };
        let outcome = owned_patch::append(
            &mut ir,
            &mut annotations,
            &owned_patch::Stream {
                data: &data,
                sources: &sources,
                records: &records,
                selection: Some(&selection),
            },
            &BTreeMap::new(),
            &mut patch_refusal,
            &mut admission,
        )
        .expect("owned_patch append");

        assert!(outcome.selection_resolved);
        assert!(outcome.referenced_tensors.contains(&selected_a5_phys));
        assert!(!outcome.referenced_tensors.contains(&excluded_a5_phys));

        let excluded = scoped
            .by_a5_offset
            .get_mut(&excluded_a5_phys)
            .expect("excluded sheet notes");
        excluded.push(
            crate::loss::CatiaLossCode::GeometrySurfaceWeightGridInferred
                .note("unmarked weight grid on the excluded sheet"),
        );
        excluded.push(
            crate::loss::CatiaLossCode::GeometryNurbsDegree4InteriorInferred
                .note("degree-4 interior on the excluded sheet"),
        );
        let parked = scoped.by_a5_offset.clone();

        let mut scoped_notes = crate::nurbs::LaneRefusals::new();
        super::extend_scoped_a5_refusals(
            &mut scoped_notes,
            scoped.by_a5_offset,
            outcome.selection_resolved,
            false,
            &outcome.referenced_tensors,
        );
        let retained = scoped_notes.take_notes();
        assert_eq!(
            retained
                .iter()
                .filter(|note| {
                    note.code
                        == crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred
                            .kind()
                })
                .count(),
            1
        );
        assert!(retained.iter().any(|note| {
            note.code == crate::loss::CatiaLossCode::GeometrySurfaceWeightGridInferred.kind()
        }));
        assert!(retained.iter().any(|note| {
            note.code == crate::loss::CatiaLossCode::GeometryNurbsDegree4InteriorInferred.kind()
        }));
        assert_eq!(retained.len(), 3);

        let mut completed = crate::nurbs::LaneRefusals::new();
        super::extend_scoped_a5_refusals(
            &mut completed,
            parked,
            true,
            true,
            &outcome.referenced_tensors,
        );
        let completed_notes = completed.take_notes();
        assert_eq!(completed_notes.len(), 1);
        assert_eq!(
            completed_notes[0].code,
            crate::loss::CatiaLossCode::GeometrySurfaceParametersNotTransferred.kind()
        );
    }

    #[test]
    fn refused_b2_cone_record_reports_a_loss_note() {
        use crate::families::freeform::{freeform_surface_carriers_scoped, ScopedCarrierRefusals};
        let mut data = crate::test_support::test_b2::b2_cone_stream();
        data[101..109].copy_from_slice(&2.0_f64.to_le_bytes());
        let sources = vec![vec![crate::wire::records::SourceExtent::whole(&data)]];
        let records = crate::wire::records::consolidated_records_in_sources(&data, &sources)
            .expect("consolidated records");
        let mut scoped = ScopedCarrierRefusals::default();
        let carriers = crate::test_support::with_service_context(|ctx| {
            freeform_surface_carriers_scoped(ctx, &data, &sources, &records, &mut scoped)
        })
        .expect("scoped carriers");
        assert!(
            carriers.is_empty(),
            "invalid cone radial angle must be refused"
        );
        assert!(
            scoped.unscoped.iter().any(|note| {
                note.code == crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid.kind()
            }),
            "refused cone record must report a loss note, got {:?}",
            scoped.unscoped
        );
    }
}
