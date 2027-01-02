//! Compact body, edge and surface selection decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::component_paths::{
    component_path_features, component_path_input_features, component_path_terminal_feature,
    with_named_producer,
};
use super::curve_cells::{is_identity, marker_locus, CurveHead, Locus};
use super::endpoints::{legacy_wide_profile_roster_curve, wide_indexed_curve_endpoint_indices};
use super::feature_sources::FeatureIndex;
use super::markers::{
    has_prefix, linked_profile_point, marker_coordinates, marker_head, marker_native_code,
};
use super::operations::repeated_class_token;
use super::scalars::{operand_kind, FeatureObjects};
use super::terminations::{
    compact_extrusion_offset_from_face_at, compact_extrusion_to_face_at,
    compact_extrusion_to_vertex_at, compact_single_face_reference_record_at,
    compact_termination_reference_path_at,
};
use super::{is_class_token, CLASS_MARKER, LEGACY_SKETCH_MARKER};
use crate::brep::feature_source::FeatureSourceId;
use crate::carchive::rules::feature::body_id_list_len;
use crate::classification::{
    classify_type_token, native_object_class, FeatureClass, NativeClassKind,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::variable_fillet_dimension_index_for_feature;
use crate::records::{
    BodyRetention, FeatureInputBodySelection, FeatureInputComponentPathEntry,
    FeatureInputEdgeSelection, FeatureInputLane, FeatureInputOperandKind,
    FeatureInputSurfaceSelection, SketchInputKind,
};
use crate::stored::marker_header;
use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
use cadmpeg_core::CodecError;
use std::{
    cell::LazyCell,
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

use crate::loss::SldprtLossCode;
use crate::sole::{sole, unanimous};
use cadmpeg_ir::report::loss::LossNote;

use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::layout::{
    component_face_compact_reference_prefix as compact_face,
    component_face_flagged_operation_prefix as flagged_face,
    component_face_nested_reference_prefix as nested_face,
    component_face_shell_extended_operation_prefix as extended_shell_face,
    component_face_shell_operation_prefix as shell_face,
    component_profile_source_placements as placement,
    component_source_three_handle_record as three, component_source_two_handle_record as two,
    component_vector_header as vector,
    cosmetic_thread_component_edge_wrapper_prefix as component_edge,
    cosmetic_thread_repeated_edge_ref_prefix as repeated_edge_ref,
    sweep_component_profile_extended_prefix as sweep_profile,
    sweep_section_source_prefix as section,
};
use crate::records::ObjectId;
use cadmpeg_core::decode::u64_from_index;

pub(crate) mod edge_owners;

const SURFACE_SIGNATURE_LEN: usize = 12;
const SURFACE_COMPONENT_LEN: usize = SURFACE_SIGNATURE_LEN + 4;

const SELECTION_ORDINAL_OVERFLOW: &str = "SLDPRT feature-input selection ordinal overflows u32";

pub(crate) fn compact_body_selections(
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
) -> Result<Vec<FeatureInputBodySelection>, CodecError> {
    let objects = FeatureObjects::new(histories, lane);
    let lane_key = lane.key();
    let state_token = compact_body_state_token(lane);
    let mut result = Vec::new();
    for (feature, Range { start, end }) in objects.spans() {
        let kind = native_object_class(feature.input_class.as_deref().unwrap_or_default());
        let Some(name) = objects.names().of(feature) else {
            continue;
        };
        let next_token = objects.after(start).first().and_then(|&(next, feature)| {
            (native_object_class(feature.input_class.as_deref().unwrap_or_default())
                == NativeClassKind::DeleteBody)
                .then(|| repeated_class_token(&lane.native_payload, next))
                .flatten()
        });
        let selection = if kind == NativeClassKind::DeleteBody {
            compact_body_selection_vector(&lane.native_payload[start..end], start, next_token)
        } else if kind == NativeClassKind::Operation(FeatureClass::MoveBody) {
            match sole(lane.classes.iter().filter(|class| {
                class.name == "moMoveCopyBodyData_c"
                    && (u64_from_index(start)..u64_from_index(end)).contains(&class.offset)
            })) {
                Some(class) => super::direct_edits::move_body_translation_record(
                    &lane.native_payload,
                    start,
                    end,
                    class.offset,
                )
                .map(|record| (record.selection_offset, record.local_body_ids)),
                _ => None,
            }
        } else {
            None
        };
        let Some((offset, local_body_ids)) = selection else {
            continue;
        };
        let ordinal = u32::try_from(result.len())
            .map_err(|_| CodecError::malformed(SELECTION_ORDINAL_OVERFLOW))?;
        let id = format!("sldprt:feature-input:body-selection#{lane_key}:{offset}");
        let parent = lane.id.clone();
        let object_name_ref = name.id.clone();
        let feature_ref = feature.id.clone();
        let (body_state_ids, mode) = match (kind, state_token) {
            (NativeClassKind::DeleteBody, Some(token)) => (
                compact_body_state_ids(&lane.native_payload, start, offset, token),
                compact_body_retention_mode(&lane.native_payload, start, offset, token),
            ),
            _ => (Vec::new(), None),
        };
        result.push(FeatureInputBodySelection {
            id,
            parent,
            ordinal,
            offset: u64_from_index(offset),
            object_name_ref,
            feature_ref,
            local_body_ids,
            body_state_ids,
            mode,
        });
    }
    Ok(result)
}

fn compact_body_state_token(lane: &FeatureInputLane) -> Option<u16> {
    let class = sole(
        lane.classes
            .iter()
            .filter(|class| class.name == "moDeleteBodyData_c"),
    )?;
    let offset = usize::try_from(class.offset).ok()?;
    let class_len = 8_usize.checked_add(class.name.len())?;
    View::u16_le_at(&lane.native_payload, offset.checked_add(class_len)?)
}

fn slice_at(payload: &[u8], base: usize, start: usize, end: usize) -> Option<&[u8]> {
    payload.get(base.checked_add(start)?..base.checked_add(end)?)
}

fn compact_body_retention_mode(
    payload: &[u8],
    start: usize,
    end: usize,
    token: u16,
) -> Option<BodyRetention> {
    const HEADER_LEN: usize = 83;
    let scan_end = end.checked_sub(HEADER_LEN - 1)?;
    (|| {
        let token = token.to_le_bytes();
        let state_end = (start..scan_end)
            .filter(|offset| compact_body_state_id(payload, *offset, token).is_some())
            .filter_map(|offset| offset.checked_add(HEADER_LEN))
            .max()?;
        let field = slice_at(payload, state_end, 0, 10)?;
        if field[0..2] != [0x30, 0x80] || field[6..10] != [0; 4] {
            return None;
        }
        match View::u32_le_at(field, 2)? {
            0 => Some(BodyRetention::KeepSelected),
            1 => Some(BodyRetention::DeleteSelected),
            _ => None,
        }
    })()
}

fn compact_body_state_id(payload: &[u8], offset: usize, token: [u8; 2]) -> Option<u32> {
    const HEADER_LEN: usize = 83;
    let header = slice_at(payload, offset, 0, HEADER_LEN)?;
    let body_id = View::u32_le_at(header, 11)?;
    (header[0..2] == token
        && header[2..11] == [0x2b, 0x80, 0x02, 0, 0, 0, 0, 0, 0]
        && header[11..15] == header[15..19]
        && header[19..47].iter().all(|byte| *byte == 0)
        && header[47..63].iter().all(|byte| *byte == 0xff)
        && header[63..83].iter().all(|byte| *byte == 0))
    .then_some(body_id)
}

fn compact_body_state_ids(payload: &[u8], start: usize, end: usize, token: u16) -> Vec<u32> {
    const HEADER_LEN: usize = 83;
    let token = token.to_le_bytes();
    let mut result = Vec::new();
    let Some(scan_end) = end.checked_sub(HEADER_LEN - 1) else {
        return result;
    };
    for offset in start..scan_end {
        let Some(body_id) = compact_body_state_id(payload, offset, token) else {
            continue;
        };
        result.push(body_id);
    }
    result
}

pub(crate) fn compact_edge_reference_list_for_feature(
    payload: &[u8],
    offset: usize,
    variable_fillet: bool,
) -> Option<Vec<Vec<FeatureInputComponentPathEntry>>> {
    compact_component_reference_list_at(payload, offset)
        .or_else(|| unpadded_edge_reference_list(payload, offset, variable_fillet))
}

fn unpadded_edge_reference_list(
    payload: &[u8],
    offset: usize,
    variable_fillet: bool,
) -> Option<Vec<Vec<FeatureInputComponentPathEntry>>> {
    if !variable_fillet {
        return None;
    }
    let count = edge_vector_count(payload, offset)?;
    compact_component_reference_list(payload, offset, false)
        .filter(|references| references.len() == count)
}

pub(super) fn compact_edge_selections(
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
    notes: &mut Vec<LossNote>,
) -> Result<Vec<FeatureInputEdgeSelection>, CodecError> {
    let features = LazyCell::new(|| {
        FeatureIndex::for_lane(histories.iter().flat_map(|history| &history.features), lane)
    });
    let objects = FeatureObjects::new(histories, lane);
    let lane_key = lane.key();
    let mut result = Vec::new();
    for (feature, Range { start, end }) in objects.spans() {
        let kind = native_object_class(feature.input_class.as_deref().unwrap_or_default());
        let break_corner = feature.input_class.as_deref() == Some("moBreakCornerFeat_c");
        if !break_corner
            && !matches!(
                kind,
                NativeClassKind::Fillet | NativeClassKind::Chamfer | NativeClassKind::LinearPattern
            )
        {
            continue;
        }
        let Some(name) = objects.names().of(feature) else {
            continue;
        };
        let end = if kind == NativeClassKind::Fillet {
            fillet_edge_roster_end(lane, start, end).unwrap_or(end)
        } else {
            end
        };
        let Some(markers_start) = start.checked_add(12) else {
            continue;
        };
        let markers = component_vector_markers(&lane.native_payload, markers_start..end);
        let mut selections = markers
            .filter_map(|marker| {
                Some((
                    marker,
                    compact_edge_selection_at(&lane.native_payload, marker)?,
                ))
            })
            .collect::<Vec<_>>();
        if kind == NativeClassKind::LinearPattern {
            direction_edges(&mut selections, &lane.native_payload, start, end);
        }
        let consumer_source = unique_consumer_source(&features, &feature.id);
        let mut feature_selections = Vec::new();
        for (offset, local_edge_ids) in selections {
            let listed = compact_component_reference_list_at(&lane.native_payload, offset);
            let references = listed
                .clone()
                .or_else(|| {
                    unpadded_edge_reference_list(
                        &lane.native_payload,
                        offset,
                        crate::history::project::modify::variable_fillet(feature),
                    )
                })
                .unwrap_or_default();
            if bounds_a_consumer_face(&references, consumer_source) {
                continue;
            }
            let path = CompactEdgePath::with_listed(&lane.native_payload, offset, listed);
            let components = path
                .components(&lane.native_payload, offset)
                .unwrap_or_default();
            let terminal_feature_ref =
                edge_owners::resolve_path(&path, &components, &features, &feature.id)
                    .into_feature();
            let producer_feature_refs = with_named_producer(
                component_path_input_features(&components, &features, &feature.id),
                terminal_feature_ref.as_deref(),
            );
            let id = format!("sldprt:feature-input:edge-selection#{lane_key}:{offset}");
            let parent = lane.id.clone();
            let object_name_ref = name.id.clone();
            let feature_ref = feature.id.clone();
            feature_selections.push(FeatureInputEdgeSelection {
                id,
                parent,
                ordinal: 0,
                offset: u64_from_index(offset),
                object_name_ref,
                feature_ref,
                local_edge_ids,
                components,
                references,
                producer_feature_refs,
                terminal_feature_ref,
                mark_reference: false,
            });
        }
        if !break_corner
            && feature_selections
                .iter()
                .any(|selection| !selection.producer_feature_refs.is_empty())
        {
            let own = |selection: &FeatureInputEdgeSelection| {
                let mut sources = selection.components.iter().map(component_source);
                consumer_source.is_some() && sources.any(|source| source == consumer_source)
            };
            let unowned = feature_selections
                .extract_if(.., |selection| selection.producer_feature_refs.is_empty())
                .filter(|selection| !own(selection))
                .count();
            if unowned != 0 {
                notes.push(SldprtLossCode::FeatureSelectionDropped.note(format!(
                    "{} leaves out {unowned} edge selection(s) whose feature is not known.",
                    feature.name
                )));
            }
        }
        for mut selection in feature_selections {
            selection.ordinal = u32::try_from(result.len())
                .map_err(|_| CodecError::malformed(SELECTION_ORDINAL_OVERFLOW))?;
            result.push(selection);
        }
    }
    Ok(result)
}

fn direction_edges(vectors: &mut Vec<(usize, Vec<u32>)>, payload: &[u8], start: usize, end: usize) {
    if crate::archive::resolved_count(payload).is_none() {
        vectors.clear();
        return;
    }
    let mut from = start;
    let kept = super::axes::line_blocks(payload, start, end, None)
        .iter()
        .filter_map(|block| {
            let range = from..block.start;
            from = block.start;
            let last = vectors.iter().rev().find(|(at, _)| range.contains(at))?;
            let reference = last.0..block.start;
            (reference.len() <= DIRECTION_EDGE_REACH).then_some(last.0)
        })
        .collect::<Vec<_>>();
    vectors.retain(|(at, _)| kept.contains(at));
}

const DIRECTION_EDGE_REACH: usize = 400;

fn unique_consumer_source(features: &FeatureIndex<'_>, consumer: &str) -> Option<u32> {
    let source = features.first_by_id(consumer)?.source_value()?;
    features.unique_by_source(source).map(|_| source)
}

fn bounds_a_consumer_face(
    references: &[Vec<FeatureInputComponentPathEntry>],
    consumer: Option<u32>,
) -> bool {
    consumer.is_some()
        && references.iter().take(2).any(|reference| {
            reference.first().and_then(|hop| {
                View::u32_le_at(
                    hop.type_signature.as_ref(),
                    crate::layout::component_edge_type_signature::NATIVE_FEATURE_OBJECT_ID,
                )
            }) == consumer
        })
}

fn fillet_edge_roster_end(lane: &FeatureInputLane, start: usize, end: usize) -> Option<usize> {
    let mut first = None;
    for class_name in ["moEdgeDim_c", "moVertDim_c"] {
        if let Some(offset) = first_class_object_in_interval(lane, start, end, class_name) {
            first = Some(first.map_or(offset, |first: usize| first.min(offset)));
        }
    }
    first
}

fn first_class_object_in_interval(
    lane: &FeatureInputLane,
    start: usize,
    end: usize,
    class_name: &str,
) -> Option<usize> {
    let mut direct = None;
    let mut token = None;
    let mut ambiguous = false;
    for class in &lane.classes {
        if class.name != class_name {
            continue;
        }
        let Some(offset) = usize::try_from(class.offset).ok() else {
            continue;
        };
        if (start..end).contains(&offset) {
            let record = offset
                .checked_sub(4)
                .filter(|record| {
                    slice_at(&lane.native_payload, *record, 0, 2) == Some(&[0x20, 0x81])
                })
                .unwrap_or(offset);
            direct = Some(direct.map_or(record, |direct: usize| direct.min(record)));
        }
        let candidate = 6_usize
            .checked_add(class.name.len())
            .and_then(|class_len| offset.checked_add(class_len))
            .and_then(|body| View::u16_le_at(&lane.native_payload, body))
            .filter(|token| is_class_token(*token));
        if let Some(candidate) = candidate {
            if token.is_some_and(|token| token != candidate) {
                ambiguous = true;
            } else {
                token = Some(candidate);
            }
        }
    }
    let mut repeated = None;
    if let (Some(token), false, Some(scan_end)) = (token, ambiguous, end.checked_sub(7)) {
        let token = token.to_le_bytes();
        for offset in start..scan_end {
            if slice_at(&lane.native_payload, offset, 0, 2) == Some(&[0x20, 0x81])
                && slice_at(&lane.native_payload, offset, 2, 4) == Some(&[0x10, 0x00])
                && offset
                    .checked_add(4)
                    .and_then(|at| View::u16_le_at(&lane.native_payload, at))
                    .is_some_and(is_class_token)
                && slice_at(&lane.native_payload, offset, 6, 8) == Some(token.as_slice())
            {
                repeated = Some(offset);
                break;
            }
        }
    }
    direct.into_iter().chain(repeated).min()
}

pub(super) fn compact_surface_selections(
    histories: &[crate::records::FeatureHistory],
    lane: &FeatureInputLane,
    notes: &mut Vec<LossNote>,
) -> Result<Vec<FeatureInputSurfaceSelection>, CodecError> {
    let features = LazyCell::new(|| {
        FeatureIndex::for_lane(histories.iter().flat_map(|history| &history.features), lane)
    });
    let classes = lane
        .classes
        .iter()
        .filter(|class| class.name == "moCompSurfaceBody_c");
    let surface_class = sole(classes);
    let surface_token = surface_class.and_then(|class| {
        let class_len = 6_usize.checked_add(class.name.len())?;
        usize::try_from(class.offset)
            .ok()
            .and_then(|offset| offset.checked_add(class_len))
            .and_then(|offset| slice_at(&lane.native_payload, offset, 0, 2))
    });
    let mut cylinder_reference_tokens = HashSet::new();
    for class in &lane.classes {
        if class.name != "moCylinderRef_w" {
            continue;
        }
        let Some(body) = 6_usize.checked_add(class.name.len()).and_then(|class_len| {
            usize::try_from(class.offset)
                .ok()
                .and_then(|offset| offset.checked_add(class_len))
        }) else {
            continue;
        };
        let Some(token) =
            View::u16_le_at(&lane.native_payload, body).filter(|token| is_class_token(*token))
        else {
            continue;
        };
        cylinder_reference_tokens.insert(token);
    }
    let mirror_surface_prefix = mirror_surface_type_prefix(lane);
    let objects = FeatureObjects::new(histories, lane);
    let lane_key = lane.key();
    let mut result = Vec::new();
    let mut ranges = Vec::new();
    let mut generated_identities = None;
    for (feature, Range { start, end }) in objects.spans() {
        let classified = native_object_class(feature.input_class.as_deref().unwrap_or_default());
        let kind = match classified {
            NativeClassKind::Unknown if matches!(feature.xml_tag.as_str(), "Extrusion" | "Cut") => {
                NativeClassKind::Extrusion
            }
            NativeClassKind::Unknown => {
                classify_type_token(&feature.kind).map_or(NativeClassKind::Unknown, |class| {
                    match class {
                        FeatureClass::Extrude => NativeClassKind::Extrusion,
                        class => NativeClassKind::Operation(class),
                    }
                })
            }
            classified => classified,
        };
        let Some(name) = objects.names().of(feature) else {
            continue;
        };
        let candidates = match kind {
            _ if feature.input_class.as_deref() == Some(super::conversions::CONVERT_CLASS) => {
                super::conversions::fixed_face(histories, lane, feature)
                    .into_iter()
                    .collect()
            }
            NativeClassKind::Thicken => {
                let mut candidates = Vec::new();
                if let (Some(token), Some(scan_end)) = (surface_token, end.checked_sub(105)) {
                    for offset in start..scan_end {
                        if slice_at(&lane.native_payload, offset, 0, 2) != Some(token) {
                            continue;
                        }
                        let Some(marker) = offset.checked_add(103) else {
                            continue;
                        };
                        if let Some(ids) =
                            compact_surface_selection_at(&lane.native_payload, marker)
                        {
                            candidates.push((marker, ids));
                        }
                    }
                }
                candidates
            }
            NativeClassKind::Extrusion => {
                let mut candidates = Vec::new();
                if let Some(scan_end) = end.checked_sub(103) {
                    for offset in start..scan_end {
                        let marker =
                            match compact_extrusion_to_face_at(&lane.native_payload, offset, end) {
                                Some(marker) => Some(marker),
                                None => match compact_extrusion_to_vertex_at(
                                    &lane.native_payload,
                                    offset,
                                    end,
                                ) {
                                    Some((marker, _, _)) => Some(marker),
                                    None => compact_extrusion_offset_from_face_at(
                                        &lane.native_payload,
                                        offset,
                                        end,
                                    ),
                                },
                            };
                        let reference = match marker {
                            Some(marker) => {
                                compact_termination_reference_path_at(&lane.native_payload, marker)
                                    .map(|ids| (marker, ids))
                            }
                            None => None,
                        };
                        if let Some((marker, ids)) = reference {
                            candidates.push((marker, ids));
                        }
                    }
                }
                candidates
            }
            NativeClassKind::CosmeticThread => {
                let cylinder_references = cosmetic_thread_cylinder_references(
                    feature,
                    lane,
                    start,
                    end,
                    &cylinder_reference_tokens,
                );
                let mut component_face_references = Vec::new();
                for class in &lane.classes {
                    let Some(offset) = usize::try_from(class.offset).ok() else {
                        continue;
                    };
                    if class.name != "moCompFace_c" || !(start..end).contains(&offset) {
                        continue;
                    }
                    let reference = match 6_usize
                        .checked_add(class.name.len())
                        .and_then(|class_len| offset.checked_add(class_len))
                    {
                        Some(body) => component_face_reference_at(
                            &lane.native_payload,
                            body,
                            FaceCarrier::Support,
                        ),
                        None => None,
                    };
                    if let Some(reference) = reference {
                        component_face_references.push(reference);
                    }
                }
                let component_references =
                    if cylinder_references.is_empty() && component_face_references.is_empty() {
                        cosmetic_thread_component_references(lane, start, end)
                    } else {
                        Vec::new()
                    };
                let mut candidates = Vec::new();
                for candidate in cylinder_references
                    .into_iter()
                    .chain(component_references)
                    .chain(component_face_references)
                {
                    candidates.push(candidate);
                }
                candidates
            }
            NativeClassKind::Fillet if feature.input_class.as_deref() == Some("Fillet_c") => {
                fillet_face_selection_candidates(lane, start, end)
            }
            NativeClassKind::Fillet => continue,
            NativeClassKind::MirrorPattern => {
                let payload = &lane.native_payload;
                let mut candidates = start
                    .checked_add(12)
                    .map(|from| component_vector_markers(payload, from..end))
                    .into_iter()
                    .flatten()
                    .filter_map(|marker| {
                        Some((marker, counted_surface_component_path_at(payload, marker)?))
                    })
                    .collect::<Vec<_>>();
                if let Some(prefix) = mirror_surface_prefix {
                    candidates.extend(
                        surface_chains(&lane.native_payload, start..end, &HashSet::from([prefix]))
                            .into_iter()
                            .map(|chain| (chain.offset, chain.components)),
                    );
                }
                candidates
            }
            NativeClassKind::ReferencePlane | NativeClassKind::ProfileFeature => {
                face_reference_plane_selection_candidates(lane, start, end)
            }
            NativeClassKind::PlanarSurface => {
                planar_surface_selection_candidates(&lane.native_payload, start, end)
            }
            NativeClassKind::Operation(operation) => operation_surface_selection_candidates(
                operation,
                lane,
                start,
                end,
                name.object_id.and_then(ObjectId::value),
                &mut generated_identities,
            )?,
            _ => continue,
        };
        let expected_count = match kind {
            NativeClassKind::MirrorPattern
            | NativeClassKind::Operation(FeatureClass::Shell | FeatureClass::SplitFace) => None,
            NativeClassKind::Operation(FeatureClass::CutWithSurface)
            | NativeClassKind::PlanarSurface => Some(2),
            NativeClassKind::Fillet => Some(3),
            _ => Some(1),
        };
        if expected_count.is_some_and(|count| count != candidates.len()) {
            if !candidates.is_empty() {
                notes.push(SldprtLossCode::FeatureSelectionDropped.note(format!(
                    "{} leaves out its {} face selection(s), a number that it does not take.",
                    feature.name,
                    candidates.len()
                )));
            }
            continue;
        }
        for (offset, components) in candidates {
            let endpoint_selector = if kind == NativeClassKind::Extrusion {
                compact_extrusion_endpoint_selector_for_marker(
                    &lane.native_payload,
                    start,
                    end,
                    offset,
                )
            } else {
                None
            };
            let terminal_feature_ref = surface_selection_terminal_feature_at(
                &lane.native_payload,
                offset,
                &components,
                &features,
            );
            let producer_feature_refs = with_named_producer(
                component_path_features(&components, &features),
                terminal_feature_ref.as_deref(),
            );
            let id = format!("sldprt:feature-input:surface-selection#{lane_key}:{offset}");
            let parent = lane.id.clone();
            let object_name_ref = name.id.clone();
            let feature_ref = feature.id.clone();
            let ordinal = u32::try_from(result.len())
                .map_err(|_| CodecError::malformed(SELECTION_ORDINAL_OVERFLOW))?;
            result.push(FeatureInputSurfaceSelection {
                id,
                parent,
                ordinal,
                offset: u64_from_index(offset),
                selector: lane.native_payload
                    [offset.checked_sub(8).map_or(0, std::convert::identity)],
                kind: match endpoint_selector {
                    Some(endpoint_selector) => {
                        crate::records::FeatureInputSurfaceSelectionKind::ExtrusionEndpoint {
                            endpoint_selector,
                        }
                    }
                    None => crate::records::FeatureInputSurfaceSelectionKind::Component,
                },
                object_name_ref,
                feature_ref,
                producer_feature_refs,
                terminal_feature_ref,
                components,
            });
            ranges.push(start..end);
        }
    }
    Ok(owned_by_containing_object(result, &ranges))
}

pub(super) fn owned_by_containing_object(
    selections: Vec<FeatureInputSurfaceSelection>,
    ranges: &[std::ops::Range<usize>],
) -> Vec<FeatureInputSurfaceSelection> {
    let unique_offsets =
        cadmpeg_core::decode::unique_keys(selections.iter().map(|selection| selection.offset));
    let mut kept = Vec::new();
    for (selection, range) in selections.into_iter().zip(ranges) {
        let shared = !unique_offsets.contains(&selection.offset);
        let contains =
            usize::try_from(selection.offset).is_ok_and(|offset| range.contains(&offset));
        if shared && !contains {
            continue;
        }
        kept.push(selection);
    }
    for (ordinal, selection) in kept.iter_mut().enumerate() {
        selection.ordinal = u32::try_from(ordinal).unwrap_or(selection.ordinal);
    }
    kept
}

fn compact_extrusion_endpoint_selector_for_marker(
    payload: &[u8],
    start: usize,
    end: usize,
    marker: usize,
) -> Option<u32> {
    for body in start..end {
        let Some((candidate, kind, _)) = compact_extrusion_to_vertex_at(payload, body, end) else {
            continue;
        };
        if candidate == marker {
            if let Some(selector) = kind.endpoint_selector() {
                return Some(selector);
            }
        }
    }
    None
}

fn fillet_face_selection_candidates(
    lane: &FeatureInputLane,
    start: usize,
    end: usize,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let mut class_bodies = Vec::new();
    for class in &lane.classes {
        if class.name != "moCompFace_c" {
            continue;
        }
        let Some(class_offset) = usize::try_from(class.offset).ok() else {
            continue;
        };
        if !(start..end).contains(&class_offset) {
            continue;
        }
        let Some(body) = class
            .name
            .len()
            .checked_add(6)
            .and_then(|len| class_offset.checked_add(len))
        else {
            continue;
        };
        let Some(token) =
            View::u16_le_at(&lane.native_payload, body).filter(|token| is_class_token(*token))
        else {
            continue;
        };
        class_bodies.push((body, token));
    }
    class_bodies.sort_unstable_by(Ord::cmp);
    class_bodies.dedup();
    let mut candidates = Vec::new();
    if let Some(scan_end) = end.checked_sub(6) {
        for (body, token) in class_bodies {
            let token = token.to_le_bytes();
            for offset in body..scan_end {
                let header = offset
                    .checked_add(6)
                    .and_then(|header_end| lane.native_payload.get(offset..header_end));
                if offset != body
                    && (header.and_then(|header| header.get(..2)) != Some(token.as_slice())
                        || header.and_then(|header| header.get(2..6)) != Some(&[2, 0, 0, 0]))
                {
                    continue;
                }
                let Some((marker, components)) = component_face_reference_at(
                    &lane.native_payload,
                    offset,
                    FaceCarrier::FullRoundFillet,
                ) else {
                    continue;
                };
                if component_vector_at(&lane.native_payload, marker).is_some_and(|(_, selector)| {
                    is_component_vector_selector_for_role(&selector, 3)
                }) {
                    candidates.push((marker, components));
                }
            }
        }
    }
    order_surface_candidates(&mut candidates);
    candidates
}

fn planar_surface_selection_candidates(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    component_vectors_of_role(payload, start..end, 2)
        .filter_map(|marker| Some((marker, component_vector_path_at(payload, marker)?)))
        .collect()
}

fn component_vectors_of_role(
    payload: &[u8],
    range: Range<usize>,
    role: u8,
) -> impl Iterator<Item = usize> + '_ {
    component_vector_markers(payload, range).filter(move |marker| {
        component_vector_at(payload, *marker)
            .is_some_and(|(_, selector)| is_component_vector_selector_for_role(&selector, role))
    })
}

fn face_reference_plane_selection_candidates(
    lane: &FeatureInputLane,
    start: usize,
    end: usize,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let data_classes = lane.classes.iter().filter(|class| {
        class.name == "moFaceRefPlnData_c"
            && (u64_from_index(start)..u64_from_index(end)).contains(&class.offset)
    });
    let mut candidates = Vec::new();
    if let Some(data_class) = sole(data_classes) {
        let Some(body) = usize::try_from(data_class.offset)
            .ok()
            .zip(data_class.name.len().checked_add(6))
            .and_then(|(offset, len)| offset.checked_add(len))
        else {
            return Vec::new();
        };
        candidates.extend(
            component_vector_markers(&lane.native_payload, body..end).filter_map(|marker| {
                let path = counted_surface_component_path_at(&lane.native_payload, marker)?;
                Some((marker, path))
            }),
        );
    }
    for class in &lane.classes {
        if class.name != "moCompFace_c" {
            continue;
        }
        let Some(offset) = usize::try_from(class.offset)
            .ok()
            .filter(|offset| (start..end).contains(offset))
        else {
            continue;
        };
        let reference = match class
            .name
            .len()
            .checked_add(6)
            .and_then(|len| offset.checked_add(len))
        {
            Some(body) => {
                component_face_reference_at(&lane.native_payload, body, FaceCarrier::Support)
            }
            None => None,
        };
        if let Some(candidate) = reference {
            candidates.push(candidate);
        }
    }
    order_surface_candidates(&mut candidates);
    candidates
}

fn order_surface_candidates(candidates: &mut Vec<(usize, Vec<FeatureInputComponentPathEntry>)>) {
    let mut indexed = Vec::new();
    for (index, (offset, components)) in candidates.drain(..).enumerate() {
        indexed.push((offset, components, index));
    }
    indexed.sort_unstable_by(
        |(left_offset, _, left_index), (right_offset, _, right_index)| {
            (left_offset, left_index).cmp(&(right_offset, right_index))
        },
    );
    indexed.dedup_by(|left, right| left.0 == right.0 && left.1 == right.1);
    for (offset, components, _) in indexed {
        candidates.push((offset, components));
    }
}

type GeneratedIdentityCache = Option<Vec<crate::records::FeatureInputGeneratedSurfaceIdentity>>;

fn operation_surface_selection_candidates(
    operation: FeatureClass,
    lane: &FeatureInputLane,
    start: usize,
    end: usize,
    object_source: Option<u32>,
    generated_identities: &mut GeneratedIdentityCache,
) -> Result<Vec<(usize, Vec<FeatureInputComponentPathEntry>)>, CodecError> {
    if operation == FeatureClass::Shell {
        let payload = &lane.native_payload;
        let candidates = component_vectors_of_role(payload, start..end, 3)
            .filter_map(|marker| Some((marker, component_vector_path_at(payload, marker)?)))
            .collect::<Vec<_>>();
        if !candidates.is_empty() {
            return Ok(candidates);
        }
    }
    if operation == FeatureClass::CutWithSurface {
        // The first role-02 vector is the target-body reference list;
        // the later vector belongs to the moCompSurfaceBody_c cutting
        // surface child. The selector's low byte is lane-local.
        let payload = &lane.native_payload;
        let candidates = component_vectors_of_role(payload, start..end, 2).filter_map(|marker| {
            let references = compact_component_reference_list(payload, marker, false);
            let components = flatten_surface_references(references)
                .or_else(|| compact_surface_selection_at(payload, marker))?;
            Some((marker, components))
        });
        return Ok(candidates.collect());
    }
    if operation == FeatureClass::SplitFace {
        if !["moPLineProjIdRep_c", "moPLineSurfIdRep_c"]
            .into_iter()
            .all(|required| lane.classes.iter().any(|class| class.name == required))
        {
            return Ok(Vec::new());
        }
        let Some(object_source) = object_source else {
            return Ok(Vec::new());
        };
        if generated_identities.is_none() {
            *generated_identities = Some(generated_surface_identities(lane)?);
        }
        let mut candidates = Vec::new();
        for identity in generated_identities.iter().flatten() {
            let (Some(first), Some(last)) =
                (identity.components.first(), identity.components.last())
            else {
                continue;
            };
            if component_source(first) != Some(object_source)
                || component_source(last).is_none_or(|source| source == object_source)
                || last.local_id.is_none()
            {
                continue;
            }
            let Ok(offset) = usize::try_from(identity.offset) else {
                continue;
            };
            candidates.push((offset, identity.components.clone()));
        }
        return Ok(candidates);
    }
    if !matches!(
        operation,
        FeatureClass::Dome
            | FeatureClass::Shell
            | FeatureClass::OffsetSurface
            | FeatureClass::KnitSurface
            | FeatureClass::FilledSurface
            | FeatureClass::TrimSurface
            | FeatureClass::ExtendSurface
            | FeatureClass::Draft
            | FeatureClass::DeleteFace
            | FeatureClass::MoveFace
    ) {
        return Ok(Vec::new());
    }

    let mut surface_classes = lane.classes.iter().filter(|class| {
        class.name == "moCompSurfaceBody_c"
            && usize::try_from(class.offset)
                .ok()
                .is_some_and(|offset| (start..end).contains(&offset))
    });
    let mut candidates = match (surface_classes.next(), surface_classes.next()) {
        (Some(class), None) => {
            compact_surface_selection_candidates_for_class(&lane.native_payload, class, start, end)
        }
        _ => Vec::new(),
    };
    let mut component_face_tokens = HashSet::new();
    for class in &lane.classes {
        if class.name != "moCompFace_c" {
            continue;
        }
        let Some(offset) = usize::try_from(class.offset).ok() else {
            continue;
        };
        let Some(body) = class
            .name
            .len()
            .checked_add(6)
            .and_then(|len| offset.checked_add(len))
        else {
            continue;
        };
        if (start..end).contains(&offset) {
            if let Some(candidate) =
                component_face_reference_at(&lane.native_payload, body, FaceCarrier::Operation)
            {
                candidates.push(candidate);
            }
        }
        let Some(token) =
            View::u16_le_at(&lane.native_payload, body).filter(|token| is_class_token(*token))
        else {
            continue;
        };
        component_face_tokens.insert(token);
    }
    for token in component_face_tokens {
        let repeated = component_face_reference_candidates(&lane.native_payload, token, start, end);
        candidates.extend(repeated);
    }
    order_surface_candidates(&mut candidates);
    Ok(candidates)
}

fn component_source(component: &FeatureInputComponentPathEntry) -> Option<u32> {
    View::u32_le_at(component.type_signature.as_ref(), 4)
}

fn compact_surface_selection_candidates_for_class(
    payload: &[u8],
    class: &crate::records::FeatureInputClass,
    start: usize,
    end: usize,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let Some(class_offset) = usize::try_from(class.offset).ok() else {
        return Vec::new();
    };
    if !(start..end).contains(&class_offset) {
        return Vec::new();
    }
    let Some(body) = class
        .name
        .len()
        .checked_add(6)
        .and_then(|len| class_offset.checked_add(len))
    else {
        return Vec::new();
    };
    let Some(bounded_payload) =
        super::DeclaredEnd::of(end, payload.len()).and_then(|end| payload.get(..end.get()))
    else {
        return Vec::new();
    };
    component_vector_markers(bounded_payload, body..bounded_payload.len())
        .filter_map(|marker| {
            Some((
                marker,
                compact_surface_selection_at(bounded_payload, marker)?,
            ))
        })
        .collect()
}

fn cosmetic_thread_cylinder_references(
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
    cylinder_reference_tokens: &HashSet<u16>,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    for range in cosmetic_thread_reference_ranges(feature, lane, object_start, object_end) {
        for offset in range {
            if !View::u16_le_at(&lane.native_payload, offset)
                .is_some_and(|token| cylinder_reference_tokens.contains(&token))
            {
                continue;
            }
            if let Some(reference) =
                cosmetic_thread_cylinder_reference_at(&lane.native_payload, offset)
            {
                return vec![reference];
            }
        }
    }
    Vec::new()
}

fn cosmetic_thread_reference_ranges(
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> [Range<usize>; 2] {
    let tail = cosmetic_thread_diameter_child_tail(feature, lane).unwrap_or(0..0);
    [object_start..object_end, tail]
}

/// Decode component-edge references owned by a cosmetic-thread object.
///
/// Some native lanes carry the selected cylindrical support as a `moCompEdge_c`
/// child instead of wrapping the same component path in `moCylinderRef_w`.
/// The component edge can be a declared class or a repeated class-token
/// instance. It can own the vector directly or through its immediate
/// `moEdgeRef_c` child. Restrict both scans to that wrapper and keep the normal
/// single-candidate check in `compact_surface_selections`; unrelated compact
/// vectors in the thread's other children must not become face selections.
fn cosmetic_thread_component_references(
    lane: &FeatureInputLane,
    object_start: usize,
    object_end: usize,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let mut classes = Vec::new();
    for class in &lane.classes {
        let Some(offset) = usize::try_from(class.offset)
            .ok()
            .filter(|offset| (object_start..object_end).contains(offset))
        else {
            continue;
        };
        classes.push((offset, class));
    }
    classes.sort_unstable_by_key(|(left, _)| *left);

    let mut class_ranges = Vec::<Range<usize>>::new();
    for (index, &(class_offset, class)) in classes.iter().enumerate() {
        if class.name != "moCompEdge_c" {
            continue;
        }
        let Some(body) = 6_usize
            .checked_add(class.name.len())
            .and_then(|class_len| class_offset.checked_add(class_len))
        else {
            continue;
        };
        let direct_end = index
            .checked_add(1)
            .and_then(|next| classes.get(next))
            .map_or(object_end, |(offset, _)| *offset);
        if body >= direct_end {
            continue;
        }
        class_ranges.push(body..direct_end);

        let Some((edge_ref_offset, edge_ref)) =
            index.checked_add(1).and_then(|next| classes.get(next))
        else {
            continue;
        };
        if edge_ref.name != "moEdgeRef_c"
            || !cosmetic_thread_component_edge_wrapper_at(&lane.native_payload, body)
        {
            continue;
        }
        let Some(edge_ref_body) = 6_usize
            .checked_add(edge_ref.name.len())
            .and_then(|class_len| edge_ref_offset.checked_add(class_len))
        else {
            continue;
        };
        let edge_ref_end = index
            .checked_add(2)
            .and_then(|next| classes.get(next))
            .map_or(object_end, |(offset, _)| *offset);
        if edge_ref_body < edge_ref_end {
            class_ranges.push(edge_ref_body..edge_ref_end);
        }
    }
    let repeated = cosmetic_thread_repeated_component_edge_ranges(
        &lane.native_payload,
        object_start,
        object_end,
    );
    class_ranges.extend(repeated);
    let payload = &lane.native_payload;
    let mut references = class_ranges
        .into_iter()
        .flat_map(|range| component_vector_markers(payload, range))
        .filter_map(|marker| Some((marker, compact_edge_component_path_at(payload, marker)?)))
        .collect::<Vec<_>>();
    order_surface_candidates(&mut references);
    references.dedup_by_key(|(marker, _)| *marker);
    references
}

fn cosmetic_thread_repeated_component_edge_ranges(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
) -> Vec<Range<usize>> {
    const EDGE_PREFIX_LEN: usize = 2 + component_edge::LEN;
    const CHILD_PREFIX_LEN: usize = 2 + repeated_edge_ref::LEN;
    let Some(end) = super::DeclaredEnd::of(object_end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    let Some(last_token) = end.checked_sub(EDGE_PREFIX_LEN) else {
        return Vec::new();
    };
    if object_start > last_token {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    for token_offset in object_start..=last_token {
        let Some(body) = token_offset.checked_add(2) else {
            continue;
        };
        if !View::u16_le_at(payload, token_offset).is_some_and(is_class_token)
            || !cosmetic_thread_component_edge_wrapper_at(payload, body)
        {
            continue;
        }
        let Some(child_start) = body.checked_add(component_edge::COMPONENT_COUNT) else {
            continue;
        };
        let Some(last_child) = end.checked_sub(CHILD_PREFIX_LEN) else {
            continue;
        };
        let mut child_token = None;
        if child_start <= last_child {
            for offset in child_start..=last_child {
                if View::u16_le_at(payload, offset).is_some_and(is_class_token)
                    && slice_at(payload, offset, 2, CHILD_PREFIX_LEN)
                        == Some(repeated_edge_ref::PREFIX_VALUE.as_slice())
                {
                    child_token = Some(offset);
                    break;
                }
            }
        }
        if let Some(edge_ref_token) = child_token {
            if let Some(start) = edge_ref_token.checked_add(2) {
                ranges.push(start..end);
            }
        } else {
            ranges.push(body..end);
        }
    }
    ranges
}

fn cosmetic_thread_component_edge_wrapper_at(payload: &[u8], body: usize) -> bool {
    let Some(flags_start) = body.checked_add(component_edge::WRAPPER_FLAGS) else {
        return false;
    };
    let Some(flags_end) = body.checked_add(component_edge::COMPONENT_COUNT) else {
        return false;
    };
    let Some(class_token) = body
        .checked_add(component_edge::INNER_CLASS_TOKEN)
        .and_then(|at| View::u16_le_at(payload, at))
    else {
        return false;
    };
    let Some(count) = View::u32_le_at(payload, flags_end) else {
        return false;
    };
    is_class_token(class_token)
        && payload.get(flags_start..flags_end)
            == Some(component_edge::WRAPPER_FLAGS_VALUE.as_slice())
        && count != 0
        && body
            .checked_add(component_edge::COMPONENT_COUNT_COPY)
            .and_then(|at| View::u32_le_at(payload, at))
            == Some(count)
}

fn cosmetic_thread_diameter_child_tail(
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
) -> Option<std::ops::Range<usize>> {
    let diameter_id = feature.source_value().and_then(|id| id.checked_sub(1))?;
    let mut diameter = None;
    for scalar in &lane.scalars {
        if scalar.object_id != Some(diameter_id) {
            continue;
        }
        let mut name_value = None;
        for name in lane.names.iter().rev() {
            if name.id == scalar.name {
                name_value = Some(name.value.as_str());
                break;
            }
        }
        if name_value == Some("D2") && diameter.replace(scalar).is_some() {
            return None;
        }
    }
    let diameter = diameter?;
    (|| {
        let start = usize::try_from(diameter.offset).ok()?.checked_add(8)?;
        let end = lane
            .scalars
            .iter()
            .map(|scalar| scalar.offset)
            .chain(
                lane.names
                    .iter()
                    .filter(|name| name.object_id != Some(ObjectId::Absent))
                    .map(|name| name.offset),
            )
            .filter(|offset| *offset >= u64_from_index(start))
            .min()
            .and_then(|offset| usize::try_from(offset).ok())
            .unwrap_or(lane.native_payload.len());
        (start < end).then_some(start..end)
    })()
}

fn cosmetic_thread_cylinder_reference_at(
    payload: &[u8],
    body_offset: usize,
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let marker = cosmetic_thread_cylinder_reference_marker_layout_at(payload, body_offset)?;
    compact_sketch_surface_component_path_at(payload, marker)
        .or_else(|| compact_termination_reference_path_at(payload, marker))
        .or_else(|| compact_edge_component_path_at(payload, marker))
        .map(|components| (marker, components))
}

fn cosmetic_thread_cylinder_reference_marker_layout_at(
    payload: &[u8],
    body_offset: usize,
) -> Option<usize> {
    let body = slice_at(payload, body_offset, 0, 11)?;
    let nested_token = View::u16_le_at(body, 2)?;
    if !is_class_token(nested_token)
        || body[4..8] != 2u32.to_le_bytes()
        || !matches!(body[8], 0 | 0x40)
        || body[9..11] != [0, 0]
    {
        return None;
    }
    [46_usize, 62, 66, 70, 90, 94, 102, 106, 110]
        .into_iter()
        .filter_map(|relative| body_offset.checked_add(relative))
        .find(|marker| {
            component_vector_at(payload, *marker)
                .is_some_and(|(_, selector)| is_component_vector_selector(&selector))
        })
}

/// The object that holds a `moCompFace_c` body, on which the places of the
/// component marker depend.
#[derive(Clone, Copy, PartialEq)]
enum FaceCarrier {
    Support,
    Operation,
    FullRoundFillet,
}

fn component_face_reference_at(
    payload: &[u8],
    body_offset: usize,
    carrier: FaceCarrier,
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>)> {
    const NESTED_FACE_CLASS: &[u8] = b"moFaceRef_c";
    const NESTED_HEADER_LEN: usize = CLASS_MARKER.len() + 2 + NESTED_FACE_CLASS.len();
    const CLASS_LEN_END: usize = CLASS_MARKER.len() + 2;

    let token = View::u16_le_at(payload, body_offset)?;
    let flags = slice_at(payload, body_offset, 6, 8)?;
    if !is_class_token(token)
        || slice_at(payload, body_offset, 2, 6)? != 2u32.to_le_bytes()
        || !matches!(flags, [0 | 0x40, 0])
    {
        return None;
    }
    let nested_face_class_length = u16::try_from(NESTED_FACE_CLASS.len()).ok()?;
    let nested_face_class = slice_at(payload, body_offset, 0, nested_face::COMPONENT_MARKER)
        .is_some_and(|body| {
            body.windows(NESTED_HEADER_LEN).any(|header| {
                &header[..CLASS_MARKER.len()] == CLASS_MARKER
                    && header[CLASS_MARKER.len()..CLASS_LEN_END]
                        == nested_face_class_length.to_le_bytes()
                    && &header[CLASS_LEN_END..] == NESTED_FACE_CLASS
            })
        });
    let marker_offsets: &[usize] = if flags == [0x40, 0] && carrier == FaceCarrier::Operation {
        &[
            100,
            shell_face::COMPONENT_MARKER,
            extended_shell_face::COMPONENT_MARKER,
            flagged_face::COMPONENT_MARKER,
        ]
    } else if flags == [0x40, 0] {
        &[100]
    } else if nested_face_class {
        &[nested_face::COMPONENT_MARKER]
    } else if carrier == FaceCarrier::FullRoundFillet {
        &[compact_face::COMPONENT_MARKER, 68, 92]
    } else {
        &[68, 92]
    };
    let mut references = Vec::new();
    for relative in marker_offsets {
        let Some(marker) = body_offset.checked_add(*relative) else {
            continue;
        };
        if let Some(components) = compact_surface_reference_at(payload, marker) {
            references.push((marker, components));
        }
    }
    if carrier == FaceCarrier::FullRoundFillet {
        sole(references)
    } else {
        references.into_iter().next()
    }
}

fn component_face_reference_candidates(
    payload: &[u8],
    class_token: u16,
    start: usize,
    end: usize,
) -> Vec<(usize, Vec<FeatureInputComponentPathEntry>)> {
    let Some(bounded_end) = super::DeclaredEnd::of(end, payload.len()).map(super::DeclaredEnd::get)
    else {
        return Vec::new();
    };
    let Some(bounded_payload) = payload.get(..bounded_end) else {
        return Vec::new();
    };
    let mut candidates = Vec::new();
    if let Some(scan_end) = bounded_end.checked_sub(8) {
        for offset in start..scan_end {
            if View::u16_le_at(bounded_payload, offset) != Some(class_token) {
                continue;
            }
            if let Some(candidate) =
                component_face_reference_at(bounded_payload, offset, FaceCarrier::Operation)
            {
                candidates.push(candidate);
            }
        }
    }
    order_surface_candidates(&mut candidates);
    candidates
}

pub(super) fn component_face_reference_in_record(
    payload: &[u8],
) -> Option<(usize, Vec<FeatureInputComponentPathEntry>)> {
    const DECLARATION: &[u8] = b"\xff\xff\x01\x00\x0c\x00moCompFace_c";
    let mut references = Vec::new();
    for at in memchr::memmem::find_iter(payload, DECLARATION) {
        let Some(body) = at.checked_add(DECLARATION.len()) else {
            continue;
        };
        references.extend(component_face_reference_at(
            payload,
            body,
            FaceCarrier::Support,
        ));
    }
    unanimous(references)
}

fn compact_sketch_surface_component_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    let (5, kind) = component_vector_at(payload, marker)? else {
        return None;
    };
    let selector = View::u32_le_at(payload, marker.checked_sub(4)?)?;
    let (components, end) =
        compact_heterogeneous_component_path(payload, marker.checked_add(18)?, 3)?;
    match kind {
        [_, 3, 0, 0] => Some(components),
        [_, 2, 0, 0] if selector != 0 => {
            let extended = slice_at(payload, end, 0, 44).is_some_and(|trailer| {
                trailer[..20] == [0; 20]
                    && trailer[20..24] == 1u32.to_le_bytes()
                    && trailer[24..28] == [0; 4]
                    && trailer[28..32] != [0; 4]
                    && trailer[32..] == [0; 12]
            });
            let compact = slice_at(payload, end, 0, 36).is_some_and(|trailer| {
                trailer[..4] != [0; 4]
                    && trailer[4..12] == [0; 8]
                    && trailer[12..16] == 1u32.to_le_bytes()
                    && trailer[16..20] == [0; 4]
                    && trailer[20..24] != [0; 4]
                    && trailer[24..] == [0; 12]
            });
            let short = slice_at(payload, end, 0, 32).is_some_and(|trailer| {
                trailer[..8] == [0; 8]
                    && trailer[8..12] == 1u32.to_le_bytes()
                    && trailer[12..16] == [0; 4]
                    && trailer[16..20] != [0; 4]
                    && trailer[20..] == [0; 12]
            });
            (extended || compact || short).then_some(components)
        }
        _ => None,
    }
}

fn compact_surface_selection_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    let (6, [_, 2, 0, 0]) = component_vector_at(payload, marker)? else {
        return None;
    };
    let mut cursor = marker.checked_add(18)?;
    let signature: [u8; 12] = slice_at(payload, cursor, 4, 16)?.try_into().ok()?;
    let mut components = Vec::new();
    loop {
        if slice_at(payload, cursor, 4, 16) != Some(signature.as_slice()) {
            break;
        }
        let entry = (|| {
            Some(FeatureInputComponentPathEntry {
                instance: Some(View::u16_le_at(payload, cursor)?),
                type_signature: signature.into(),
                local_id: Some(View::u32_le_at(payload, cursor.checked_add(16)?)?),
            })
        })();
        let entry = entry?;
        components.push(entry);
        cursor = cursor.checked_add(20)?;
        if slice_at(payload, cursor, 4, 16) != Some(signature.as_slice())
            && slice_at(payload, cursor, 8, 20) == Some(signature.as_slice())
        {
            cursor = cursor.checked_add(4)?;
        }
    }
    (!components.is_empty()).then_some(components)
}

fn flatten_surface_references(
    references: Option<Vec<Vec<FeatureInputComponentPathEntry>>>,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    Some(references?.concat())
}

type SurfaceForm = fn(&[u8], usize) -> Option<Vec<FeatureInputComponentPathEntry>>;

const SURFACE_FORMS: [SurfaceForm; 8] = [
    counted_surface_component_path_at,
    compact_surface_selection_at,
    component_vector_path_at,
    |payload, marker| {
        flatten_surface_references(compact_component_reference_list_at(payload, marker))
    },
    |payload, marker| {
        flatten_surface_references(compact_component_reference_list(payload, marker, false))
    },
    compact_termination_reference_path_at,
    compact_sketch_surface_component_path_at,
    surface_chain_at,
];

fn compact_surface_reference_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    SURFACE_FORMS.iter().find_map(|read| read(payload, marker))
}

pub(crate) fn surface_reference_matches_at(
    payload: &[u8],
    marker: usize,
    expected: &[FeatureInputComponentPathEntry],
) -> bool {
    SURFACE_FORMS
        .iter()
        .any(|read| read(payload, marker).as_deref() == Some(expected))
}

/// The markers of the component vectors in `range` of `payload`.
pub(crate) fn component_vector_markers(
    payload: &[u8],
    range: Range<usize>,
) -> impl Iterator<Item = usize> + '_ {
    let searched = payload.get(range.clone()).unwrap_or_default();
    memchr::memmem::find_iter(searched, &MARKER_VALUE)
        .filter_map(move |relative| range.start.checked_add(relative))
}

/// The cell count and the selector of the component vector whose marker is at
/// `marker`. The payload can hold that many cells in their shortest form.
pub(crate) fn component_vector_at(payload: &[u8], marker: usize) -> Option<(usize, [u8; 4])> {
    let count = marker_header(payload, marker).filter(|count| *count != 0)?;
    let start = marker.checked_sub(vector::COMPONENT_MARKER)?;
    let cells = start.checked_add(vector::LEN)?;
    let count = bounded_len(
        u64::from(count),
        size_of::<u16>(),
        payload.len().checked_sub(cells)?,
    )?;
    let selector = payload
        .get(start.checked_add(vector::SELECTION_ROLE)?..start.checked_add(vector::SELECTOR)?)?;
    Some((count, selector.try_into().ok()?))
}

const COMPACT_COMPONENT_PATH_GAPS: &[usize] = &[0, 2, 4, 6, 8, 10, 12];
const COMPACT_ROOT_COMPONENT_PATH_GAPS: &[usize] = &[0, 2, 4, 6, 8, 10, 12, 16];

fn component_path_gaps(root_separators: bool) -> &'static [usize] {
    if root_separators {
        COMPACT_ROOT_COMPONENT_PATH_GAPS
    } else {
        COMPACT_COMPONENT_PATH_GAPS
    }
}

pub(super) fn is_component_vector_selector(selector: &[u8]) -> bool {
    matches!(selector, [_, 2 | 3, 0, 0])
}

pub(super) fn is_component_vector_selector_for_role(selector: &[u8], role: u8) -> bool {
    matches!(role, 2 | 3) && selector.get(1) == Some(&role) && selector.get(2..4) == Some(&[0, 0])
}

pub(crate) fn component_vector_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    let (cell_count, _) = component_vector_at(payload, marker)?;
    if cell_count < 2 {
        return None;
    }
    let body_start = marker.checked_add(18)?;
    let mut candidate_results = [
        compact_heterogeneous_component_path(payload, body_start, cell_count.checked_sub(1)?),
        if cell_count > 2 {
            compact_heterogeneous_component_path(payload, body_start, cell_count.checked_sub(2)?)
        } else {
            None
        },
        compact_mixed_component_path(payload, body_start, cell_count, true),
        compact_mixed_component_path(payload, body_start, cell_count.checked_sub(1)?, true),
        if cell_count > 2 {
            compact_mixed_component_path(payload, body_start, cell_count.checked_sub(2)?, true)
        } else {
            None
        },
        if cell_count % 2 == 1 {
            let half = (cell_count / 2).checked_add(1)?;
            compact_mixed_component_path(payload, body_start, half, true)
        } else {
            None
        },
    ];
    if let Some((components, _)) = candidate_results[2].take() {
        return Some(components);
    }
    unanimous(
        candidate_results
            .into_iter()
            .flatten()
            .filter(|(_, end)| !component_path_continues(payload, *end, true)),
    )
    .map(|(components, _)| components)
}

fn component_path_continues(payload: &[u8], end: usize, root_separators: bool) -> bool {
    component_path_gaps(root_separators)
        .iter()
        .copied()
        .any(|gap| {
            let root_separator = root_separators
                && gap == 10
                && slice_at(payload, end, 0, 10) == Some(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            (compact_component_separator(payload, end, gap) || root_separator)
                && end.checked_add(gap).is_some_and(|next| {
                    compact_component_entry_at(payload, next, false).is_some()
                        || compact_mixed_component_at(payload, next, 1).is_some()
                })
        })
}

pub(super) fn compact_mixed_component_at(
    payload: &[u8],
    offset: usize,
    remaining: usize,
) -> Option<(FeatureInputComponentPathEntry, usize)> {
    let signature_at = |offset: usize| -> Option<[u8; 12]> {
        let signature: [u8; 12] = slice_at(payload, offset, 0, 12)?.try_into().ok()?;
        let type_family = View::u16_le_at(&signature, 0)?;
        let type_variant = View::u16_le_at(&signature, 2)?;
        let source = View::u32_le_at(&signature, 4)?;
        let identity = View::u32_le_at(&signature, 8)?;
        (is_class_token(type_family) && type_variant != 0 && source != 0 && identity != 0)
            .then_some(signature)
    };
    let tagged = slice_at(payload, offset, 0, 4)
        .is_some_and(|bytes| {
            View::u16_le_at(bytes, 0).is_some_and(is_class_token) && bytes[2..4] == [0, 0]
        })
        .then(|| {
            let instance = View::u16_le_at(payload, offset)?;
            let type_signature = signature_at(offset.checked_add(4)?)?;
            let next_is_tagged = remaining > 1
                && slice_at(payload, offset, 16, 20).is_some_and(|bytes| {
                    View::u16_le_at(bytes, 0).is_some_and(is_class_token)
                        && bytes[2..4] == [0, 0]
                        && offset.checked_add(20).and_then(signature_at).is_some()
                });
            let local_id = if next_is_tagged {
                None
            } else {
                Some(View::u32_le_at(payload, offset.checked_add(16)?)?)
            };
            Some((
                FeatureInputComponentPathEntry {
                    instance: Some(instance),
                    type_signature: type_signature.into(),
                    local_id,
                },
                if next_is_tagged { 16 } else { 20 },
            ))
        })
        .flatten();
    tagged.or_else(|| {
        Some((
            FeatureInputComponentPathEntry {
                instance: None,
                type_signature: signature_at(offset)?.into(),
                local_id: Some(View::u32_le_at(payload, offset.checked_add(12)?)?),
            },
            16,
        ))
    })
}

pub(super) fn compact_mixed_component_path(
    payload: &[u8],
    mut cursor: usize,
    count: usize,
    root_separators: bool,
) -> Option<(Vec<FeatureInputComponentPathEntry>, usize)> {
    let mut components = Vec::new();
    (|| {
        for index in 0..count {
            let remaining = count.checked_sub(index)?;
            let (component, len) = compact_mixed_component_at(payload, cursor, remaining)?;
            components.push(component);
            cursor = cursor.checked_add(len)?;
            if index.checked_add(1) == Some(count) {
                continue;
            }
            let next_remaining = remaining.checked_sub(1)?;
            let gap = component_path_gaps(root_separators)
                .iter()
                .copied()
                .find(|gap| {
                    let root_separator = root_separators
                        && *gap == 10
                        && slice_at(payload, cursor, 0, 10)
                            == Some(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
                    (compact_component_separator(payload, cursor, *gap) || root_separator)
                        && cursor.checked_add(*gap).is_some_and(|next| {
                            compact_mixed_component_at(payload, next, next_remaining).is_some()
                        })
                })?;
            cursor = cursor.checked_add(gap)?;
        }
        Some((components, cursor))
    })()
}

fn counted_surface_component_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    let count = edge_vector_count(payload, marker)?;
    let body_start = marker.checked_add(18)?;
    let candidates = [
        compact_mixed_component_path(payload, body_start, count, false),
        if count > 1 {
            compact_mixed_component_path(payload, body_start, count.checked_sub(1)?, false)
        } else {
            None
        },
    ];
    unanimous(
        candidates
            .into_iter()
            .flatten()
            .filter(|(_, end)| !component_path_continues(payload, *end, false)),
    )
    .map(|(components, _)| components)
}

fn mirror_surface_type_prefix(lane: &FeatureInputLane) -> Option<[u8; 4]> {
    let classes = lane
        .classes
        .iter()
        .filter(|class| class.name == "moMirPatternSurfIdRep_c");
    let class = sole(classes)?;
    let offset = usize::try_from(class.offset).ok()?;
    let signature = 8_usize
        .checked_add(class.name.len())
        .and_then(|class_len| offset.checked_add(class_len))?;
    let prefix: [u8; 4] = slice_at(&lane.native_payload, signature, 0, 4)?
        .try_into()
        .ok()?;
    let family = View::u16_le_at(&prefix, 0)?;
    let variant = View::u16_le_at(&prefix, 2)?;
    (is_class_token(family) && variant != 0).then_some(prefix)
}

fn is_surface_signature(payload: &[u8], offset: usize, prefix: [u8; 4]) -> bool {
    let word = |at: usize| {
        offset
            .checked_add(at)
            .and_then(|pos| View::u32_le_at(payload, pos))
            .is_some_and(|word| word != 0)
    };
    slice_at(payload, offset, 0, prefix.len()) == Some(prefix.as_slice()) && word(4) && word(8)
}

fn surface_instance(payload: &[u8], offset: usize) -> Option<u16> {
    let bytes = payload.get(offset.checked_sub(4)?..offset)?;
    let instance = View::u16_le_at(bytes, 0)?;
    (is_class_token(instance) && bytes[2..] == [0, 0]).then_some(instance)
}

fn next_surface_signature(payload: &[u8], offset: usize, prefix: [u8; 4]) -> Option<usize> {
    let next = offset.checked_add(SURFACE_COMPONENT_LEN)?;
    surface_instance(payload, next)?;
    is_surface_signature(payload, next, prefix).then_some(next)
}

fn previous_surface_signature(payload: &[u8], offset: usize, prefix: [u8; 4]) -> Option<usize> {
    surface_instance(payload, offset)?;
    let previous = offset.checked_sub(SURFACE_COMPONENT_LEN)?;
    is_surface_signature(payload, previous, prefix).then_some(previous)
}

fn surface_chain_at(payload: &[u8], offset: usize) -> Option<Vec<FeatureInputComponentPathEntry>> {
    if slice_at(payload, offset, 0, MARKER_VALUE.len()) == Some(MARKER_VALUE.as_slice())
        || offset.checked_sub(8).is_some_and(|start| {
            slice_at(payload, start, 0, MARKER_VALUE.len()) == Some(MARKER_VALUE.as_slice())
        })
        || slice_at(payload, offset, 0, SURFACE_COMPONENT_LEN).is_some_and(|window| {
            window
                .windows(CLASS_MARKER.len())
                .any(|w| w == CLASS_MARKER)
        })
    {
        return None;
    }
    let prefix: [u8; 4] = slice_at(payload, offset, 0, 4)?.try_into().ok()?;
    let family = View::u16_le_at(&prefix, 0)?;
    let variant = View::u16_le_at(&prefix, 2)?;
    if !is_class_token(family) || variant == 0 || !is_surface_signature(payload, offset, prefix) {
        return None;
    }
    let mut components = Vec::new();
    let mut at = offset;
    loop {
        let tail = at.checked_add(SURFACE_SIGNATURE_LEN)?;
        let signature: [u8; SURFACE_SIGNATURE_LEN] = payload.get(at..tail)?.try_into().ok()?;
        let local_id = View::u32_le_at(payload, tail)?;
        let next = next_surface_signature(payload, at, prefix);
        components.push(FeatureInputComponentPathEntry {
            instance: surface_instance(payload, at),
            type_signature: signature.into(),
            local_id: next.is_none().then_some(local_id),
        });
        match next {
            Some(next) => at = next,
            None => return Some(components),
        }
    }
}

struct SurfaceChain {
    offset: usize,
    prefix: [u8; 4],
    components: Vec<FeatureInputComponentPathEntry>,
}

impl SurfaceChain {
    fn source(&self, payload: &[u8]) -> Option<(FeatureSourceId, u32)> {
        let named = |component| FeatureSourceId::try_from(component_source(component)?).ok();
        let (index, source) = self
            .components
            .iter()
            .enumerate()
            .rev()
            .find_map(|(index, component)| Some((index, named(component)?)))?;
        let tail = self
            .offset
            .checked_add(index.checked_mul(SURFACE_COMPONENT_LEN)?)?
            .checked_add(SURFACE_SIGNATURE_LEN)?;
        Some((source, View::u32_le_at(payload, tail)?))
    }
}

fn surface_chains(
    payload: &[u8],
    range: Range<usize>,
    prefixes: &HashSet<[u8; 4]>,
) -> Vec<SurfaceChain> {
    let mut signatures = prefixes
        .iter()
        .flat_map(|prefix| {
            crate::word::matching_offsets(payload, prefix, range.clone(), |_| true)
                .map(move |offset| (offset, *prefix))
        })
        .collect::<Vec<_>>();
    signatures.sort_unstable();
    let mut seen = HashSet::new();
    signatures
        .into_iter()
        .filter(|(last, _)| {
            last.checked_add(SURFACE_COMPONENT_LEN)
                .is_some_and(|end| end <= range.end)
        })
        .filter_map(|(last, prefix)| {
            if !is_surface_signature(payload, last, prefix)
                || next_surface_signature(payload, last, prefix).is_some()
            {
                return None;
            }
            let offset = std::iter::successors(Some(last), |&at| {
                previous_surface_signature(payload, at, prefix)
            })
            .last()?;
            let components = surface_chain_at(payload, offset)?;
            let bytes = payload.get(offset..last.checked_add(SURFACE_COMPONENT_LEN)?)?;
            seen.insert((surface_instance(payload, offset), bytes))
                .then_some(SurfaceChain {
                    offset,
                    prefix,
                    components,
                })
        })
        .collect()
}

pub(crate) fn generated_surface_identities(
    lane: &FeatureInputLane,
) -> Result<Vec<crate::records::FeatureInputGeneratedSurfaceIdentity>, CodecError> {
    let payload = &lane.native_payload;
    let prefixes = lane
        .classes
        .iter()
        .filter(|class| crate::word::is_surf_id_rep_class(&class.name))
        .filter_map(|class| {
            let class_len = 6_usize.checked_add(class.name.len())?;
            let body = usize::try_from(class.offset).ok()?.checked_add(class_len)?;
            if slice_at(payload, body, 0, 2)? != [0, 0] {
                return None;
            }
            let prefix: [u8; 4] = slice_at(payload, body, 2, 6)?.try_into().ok()?;
            let family = View::u16_le_at(&prefix, 0)?;
            let variant = View::u16_le_at(&prefix, 2)?;
            (is_class_token(family) && variant != 0).then_some(prefix)
        })
        .collect::<HashSet<_>>();
    let mut chains = surface_chains(payload, 0..payload.len(), &prefixes);
    chains.sort_by_key(|chain| chain.offset);
    let lane_key = lane.key();
    chains
        .into_iter()
        .filter_map(|chain| Some((chain.source(payload)?, chain)))
        .enumerate()
        .map(|(ordinal, ((source, local_identity), chain))| {
            let ordinal = u32::try_from(ordinal)
                .map_err(|_| CodecError::malformed(SELECTION_ORDINAL_OVERFLOW))?;
            Ok(crate::records::FeatureInputGeneratedSurfaceIdentity {
                id: format!(
                    "sldprt:feature-input:generated-surface#{lane_key}:{}",
                    chain.offset
                ),
                parent: lane.id.clone(),
                ordinal,
                offset: u64_from_index(chain.offset),
                type_prefix: chain.prefix.into(),
                feature_source_id: source,
                local_identity,
                components: chain.components,
            })
        })
        .collect()
}

pub(crate) fn compact_edge_selection_at(payload: &[u8], marker: usize) -> Option<Vec<u32>> {
    let count = edge_vector_count(payload, marker)?;
    let local_ids = |path: &[FeatureInputComponentPathEntry]| {
        path.iter()
            .filter_map(|component| component.local_id)
            .collect::<Vec<_>>()
    };
    if let Some(references) = compact_component_reference_list_at(payload, marker) {
        let named = references
            .iter()
            .filter_map(|reference| reference.last()?.local_id);
        return Some(named.collect());
    }
    let paths = compact_edge_component_path_candidates(payload, marker, count);
    let paths = paths
        .iter()
        .map(|ComponentPathReference(components, _)| local_ids(components));
    let body_start = marker.checked_add(18)?;
    unanimous(
        compact_homogeneous_edge_ids(payload, body_start, count)
            .into_iter()
            .chain(paths.filter(|ids| !ids.is_empty()))
            .chain(compact_u16_edge_ids(payload, body_start, count)),
    )
}

/// The cell count of the vector at `marker`, where its role is that of edges.
fn edge_vector_count(payload: &[u8], marker: usize) -> Option<usize> {
    let (count, selector) = component_vector_at(payload, marker)?;
    is_component_vector_selector_for_role(&selector, 2).then_some(count)
}

fn compact_edge_component_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    CompactEdgePath::at(payload, marker).components(payload, marker)
}

pub(crate) enum CompactEdgePath {
    References(Vec<Vec<FeatureInputComponentPathEntry>>),
    Path(ComponentPathReference),
    Ambiguous,
    Unresolved,
}

impl CompactEdgePath {
    pub(crate) fn at(payload: &[u8], marker: usize) -> Self {
        let listed = compact_component_reference_list_at(payload, marker);
        Self::with_listed(payload, marker, listed)
    }

    fn with_listed(
        payload: &[u8],
        marker: usize,
        listed: Option<Vec<Vec<FeatureInputComponentPathEntry>>>,
    ) -> Self {
        if let Some(references) = listed {
            return Self::References(references);
        }
        let Some(count) = edge_vector_count(payload, marker) else {
            return Self::Unresolved;
        };
        let mut paths = compact_edge_component_path_candidates(payload, marker, count);
        match paths.pop() {
            Some(path) if paths.is_empty() => Self::Path(path),
            Some(_) => Self::Ambiguous,
            None => Self::Unresolved,
        }
    }

    /// Every path that the bytes at `marker` can hold, with the owner that its trailer names.
    fn readings(payload: &[u8], marker: usize) -> Vec<ComponentPathReference> {
        if let Some(references) = compact_component_reference_list_at(payload, marker) {
            let references = references.into_iter();
            return references
                .map(|reference| ComponentPathReference(reference, None))
                .collect();
        }
        edge_vector_count(payload, marker)
            .map(|count| compact_edge_component_path_candidates(payload, marker, count))
            .unwrap_or_default()
    }

    pub(crate) fn components(
        &self,
        payload: &[u8],
        marker: usize,
    ) -> Option<Vec<FeatureInputComponentPathEntry>> {
        edge_vector_count(payload, marker)?;
        match self {
            Self::References(references) => Some(
                references
                    .iter()
                    .filter(|reference| {
                        !reference
                            .iter()
                            .any(|component| component.instance == Some(0x8083))
                    })
                    .flatten()
                    .cloned()
                    .collect(),
            ),
            Self::Path(ComponentPathReference(components, _)) => Some(components.clone()),
            Self::Ambiguous | Self::Unresolved => None,
        }
    }
}

fn compact_component_reference_list_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<Vec<FeatureInputComponentPathEntry>>> {
    compact_component_reference_list(payload, marker, true)
}

pub(super) fn compact_component_reference_list(
    payload: &[u8],
    marker: usize,
    require_distinct_framing: bool,
) -> Option<Vec<Vec<FeatureInputComponentPathEntry>>> {
    let count = edge_vector_count(payload, marker)?;
    let signature_prefix: [u8; 4] = payload
        .get(marker.checked_add(22)?..marker.checked_add(26)?)?
        .try_into()
        .ok()?;
    if !View::u16_le_at(&signature_prefix, 0).is_some_and(is_class_token)
        || signature_prefix[2..] == [0, 0]
    {
        return None;
    }
    let hop_at = |offset: usize| -> Option<FeatureInputComponentPathEntry> {
        let instance = View::u16_le_at(payload, offset)?;
        if !is_class_token(instance)
            || payload.get(offset.checked_add(2)?..offset.checked_add(4)?)? != [0, 0]
        {
            return None;
        }
        let type_signature: [u8; 12] = payload
            .get(offset.checked_add(4)?..offset.checked_add(16)?)?
            .try_into()
            .ok()?;
        (type_signature[..4] == signature_prefix
            && type_signature[4..8] != [0; 4]
            && type_signature[8..12] != [0; 4])
            .then_some(FeatureInputComponentPathEntry {
                instance: Some(instance),
                type_signature: type_signature.into(),
                local_id: None,
            })
    };
    let terminal_null_at = |offset: usize| {
        (16..=18).any(|zero_count| {
            let Some(zero_end) = offset.checked_add(zero_count) else {
                return false;
            };
            let Some(marker_end) = zero_end.checked_add(3) else {
                return false;
            };
            payload
                .get(offset..zero_end)
                .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
                && payload.get(zero_end..marker_end) == Some(&STRING_MARKER)
        })
    };

    let mut cursor = marker.checked_add(18)?;
    let mut references = Vec::new();
    let mut has_reference_framing = false;
    for index in 0..count {
        let mut reference = Vec::new();
        while let Some(hop) = hop_at(cursor) {
            reference.push(hop);
            cursor = cursor.checked_add(16)?;
        }
        if reference.is_empty() && index.checked_add(1) == Some(count) && terminal_null_at(cursor) {
            return (!references.is_empty()).then_some(references);
        }
        if reference.is_empty() {
            return (!require_distinct_framing && !references.is_empty()).then_some(references);
        }
        has_reference_framing |= reference.len() > 1;
        let last = reference.last_mut()?;
        let local_id = View::u32_le_at(payload, cursor)?;
        last.local_id = Some(local_id);
        cursor = cursor.checked_add(4)?;
        if cursor
            .checked_add(4)
            .and_then(|end| payload.get(cursor..end))
            == Some(&[0xff; 4])
        {
            cursor = cursor.checked_add(4)?;
            has_reference_framing = true;
        }
        references.push(reference);
        if index.checked_add(2) == Some(count) && terminal_null_at(cursor) {
            return Some(references);
        }
        if index.checked_add(1) == Some(count) {
            continue;
        }
        let Some(gap) = (0..=10).find(|gap| {
            cursor
                .checked_add(*gap)
                .and_then(|end| payload.get(cursor..end))
                .is_some_and(|padding| padding.iter().all(|byte| *byte == 0))
                && cursor.checked_add(*gap).and_then(hop_at).is_some()
        }) else {
            return (!require_distinct_framing && !references.is_empty()).then_some(references);
        };
        cursor = cursor.checked_add(gap)?;
    }
    (!require_distinct_framing || has_reference_framing).then_some(references)
}

#[derive(Debug)]
pub(super) struct VariableFilletControl(pub String, pub Vec<Vec<FeatureInputComponentPathEntry>>);

pub(super) fn variable_fillet_control_references(
    feature: &crate::records::Feature,
    lane: &FeatureInputLane,
    object: &Range<usize>,
) -> Option<Vec<VariableFilletControl>> {
    if !crate::history::project::modify::variable_fillet(feature) {
        return None;
    }
    let control_start = fillet_edge_roster_end(lane, object.start, object.end)?;
    let markers = component_vector_markers(
        &lane.native_payload,
        control_start.checked_add(12)?..object.end,
    );
    let controls = markers.filter_map(|marker| {
        let references = compact_component_reference_list(&lane.native_payload, marker, false)?;
        (references.len() == 3).then_some((marker, references))
    });
    let mut result = Vec::new();
    let mut start = control_start;
    for (marker, references) in controls {
        let name = sole(
            lane.names
                .iter()
                .filter(|name| {
                    name.offset > u64_from_index(start) && name.offset < u64_from_index(marker)
                })
                .filter(|name| {
                    variable_fillet_dimension_index_for_feature(feature, &name.value).is_some()
                }),
        )?;
        result.push(VariableFilletControl(name.value.clone(), references));
        start = marker;
    }
    (!result.is_empty()).then_some(result)
}

pub(super) fn compact_component_path_end_at(payload: &[u8], marker: usize) -> Option<usize> {
    let count = edge_vector_count(payload, marker)?;
    unanimous(compact_component_paths(
        payload,
        marker.checked_add(18)?,
        count,
    ))
    .map(|(_, end)| end)
}

/// The readings of the `count` cells at `cursor` in each cell layout.
fn compact_component_paths(
    payload: &[u8],
    cursor: usize,
    count: usize,
) -> impl Iterator<Item = (Vec<FeatureInputComponentPathEntry>, usize)> + '_ {
    let layouts = [
        compact_wide_component_path,
        compact_heterogeneous_component_path,
        compact_sparse_component_path,
    ];
    layouts
        .into_iter()
        .filter_map(move |read| read(payload, cursor, count))
}

#[derive(Debug, PartialEq)]
pub(crate) struct ComponentPathReference(pub Vec<FeatureInputComponentPathEntry>, pub Option<u32>);

fn compact_edge_component_path_candidates(
    payload: &[u8],
    marker: usize,
    count: usize,
) -> Vec<ComponentPathReference> {
    let mut terminal_paths = Vec::new();
    if let (Some(prev_count), Some(start)) = (count.checked_sub(1), marker.checked_add(18)) {
        if prev_count > 0 {
            for (components, end) in compact_component_paths(payload, start, prev_count) {
                if let Some(source) = edge_terminal_source_at(payload, end) {
                    terminal_paths.push((components, end, source));
                }
            }
        }
    }
    let full_paths = marker
        .checked_add(18)
        .into_iter()
        .flat_map(|start| compact_component_paths(payload, start, count))
        .filter(|(components, end)| {
            !terminal_paths
                .iter()
                .any(|(prefix, prefix_end, _)| prefix_end < end && components.starts_with(prefix))
        })
        .map(|(components, _)| ComponentPathReference(components, None))
        .collect::<Vec<_>>();
    let terminal_paths = terminal_paths
        .into_iter()
        .map(|(components, _, source)| ComponentPathReference(components, Some(source)));
    let mut candidates = Vec::new();
    for candidate in terminal_paths.chain(full_paths) {
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    candidates
}

fn edge_terminal_source_at(payload: &[u8], end: usize) -> Option<u32> {
    let trailer = payload.get(end..end.checked_add(36)?)?;
    if trailer[..8] != [1, 0, 0, 0, 0, 0, 0, 0]
        || trailer[8..12] != [0x4a, 0x80, 0, 0]
        || trailer[12..14] == [0, 0]
        || trailer[14..16] != [0x37, 0]
        || trailer[20..24].iter().all(|byte| *byte == 0)
        || trailer[24..].iter().any(|byte| *byte != 0)
    {
        return None;
    }
    let source = View::u32_le_at(trailer, 16)?;
    (source != 0).then_some(source)
}

pub(crate) fn surface_selection_terminal_feature_at(
    payload: &[u8],
    marker: usize,
    components: &[FeatureInputComponentPathEntry],
    features: &FeatureIndex<'_>,
) -> Option<String> {
    compact_single_face_reference_record_at(payload, marker)
        .and_then(|ComponentPathReference(_, source)| features.unique_by_source(source?))
        .map(|owner| owner.feature.id.clone())
        .or_else(|| component_path_terminal_feature(components, features))
}

fn compact_homogeneous_edge_ids(
    payload: &[u8],
    mut cursor: usize,
    count: usize,
) -> Option<Vec<u32>> {
    let window = (|| {
        let signature = slice_at(payload, cursor, 4, 16)?;
        bounded_len(
            u64_from_index(count),
            20,
            payload.len().checked_sub(cursor)?,
        )?;
        Some(signature)
    })();
    let signature = window?;
    let mut ids = Vec::new();
    (|| {
        for index in 0..count {
            compact_component_entry_at(payload, cursor, false)?;
            if slice_at(payload, cursor, 4, 16)? != signature {
                return None;
            }
            ids.push(View::u32_le_at(payload, cursor.checked_add(16)?)?);
            cursor = cursor.checked_add(20)?;
            if index.checked_add(1).is_some_and(|next| next < count)
                && slice_at(payload, cursor, 4, 16)? != signature
            {
                if slice_at(payload, cursor, 0, 4)? == [0; 4]
                    && slice_at(payload, cursor, 8, 20)? == signature
                {
                    cursor = cursor.checked_add(4)?;
                } else {
                    match slice_at(payload, cursor, 0, 8)? {
                        [0, 0, 0, 0, 0, 0, 0, 0] | [0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0] => {
                            cursor = cursor.checked_add(8)?;
                        }
                        _ => return None,
                    }
                }
            }
        }
        Some(ids)
    })()
}

pub(super) fn compact_heterogeneous_component_path(
    payload: &[u8],
    cursor: usize,
    count: usize,
) -> Option<(Vec<FeatureInputComponentPathEntry>, usize)> {
    compact_component_path_with_layout(payload, cursor, count, false)
}

fn compact_wide_component_path(
    payload: &[u8],
    cursor: usize,
    count: usize,
) -> Option<(Vec<FeatureInputComponentPathEntry>, usize)> {
    compact_component_path_with_layout(payload, cursor, count, true)
}

fn compact_component_entry_at(payload: &[u8], offset: usize, wide: bool) -> Option<()> {
    let entry_length = if wide { 24 } else { 20 };
    let local_id_offset = if wide { 20 } else { 16 };

    let instance = slice_at(payload, offset, 0, 4)?;
    let token = View::u16_le_at(instance, 0)?;
    (is_class_token(token)
        && instance[2..4] == [0, 0]
        && slice_at(payload, offset, 4, 6)? != [0, 0]
        && (!wide || slice_at(payload, offset, 16, 20)? == [0; 4])
        && slice_at(payload, offset, local_id_offset, entry_length).is_some())
    .then_some(())
}

fn compact_component_path_with_layout(
    payload: &[u8],
    mut cursor: usize,
    count: usize,
    wide: bool,
) -> Option<(Vec<FeatureInputComponentPathEntry>, usize)> {
    let entry_length = if wide { 24 } else { 20 };
    let local_id_offset = if wide { 20 } else { 16 };

    bounded_len(
        u64_from_index(count),
        entry_length,
        payload.get(cursor..).map_or(0, <[u8]>::len),
    )?;
    let mut entries = Vec::new();
    (|| {
        for index in 0..count {
            compact_component_entry_at(payload, cursor, wide)?;
            entries.push(FeatureInputComponentPathEntry {
                instance: Some(View::u16_le_at(payload, cursor)?),
                type_signature: slice_at(payload, cursor, 4, 16)?.try_into().ok()?,
                local_id: Some(View::u32_le_at(
                    payload,
                    cursor.checked_add(local_id_offset)?,
                )?),
            });
            cursor = cursor.checked_add(entry_length)?;
            if index.checked_add(1) == Some(count) {
                continue;
            }
            let gap = COMPACT_COMPONENT_PATH_GAPS.iter().copied().find(|gap| {
                compact_component_separator(payload, cursor, *gap)
                    && cursor
                        .checked_add(*gap)
                        .and_then(|next| compact_component_entry_at(payload, next, wide))
                        .is_some()
            })?;
            cursor = cursor.checked_add(gap)?;
        }
        Some((entries, cursor))
    })()
}

fn compact_component_separator(payload: &[u8], cursor: usize, gap: usize) -> bool {
    match gap {
        0 => true,
        2 => slice_at(payload, cursor, 0, 2) == Some(&[0; 2]),
        4 => slice_at(payload, cursor, 0, 4).is_some_and(|bytes| {
            bytes == [0; 4]
                || bytes == [0xff; 4]
                || View::u16_le_at(bytes, 0).is_some_and(|token| {
                    (is_class_token(token) && bytes[2..4] == [1, 0])
                        || (token != 0 && bytes[0..2] != [0xff, 0xff] && bytes[2..4] == [0, 0])
                })
        }),
        6 => slice_at(payload, cursor, 0, 6).is_some_and(|bytes| {
            View::u16_le_at(bytes, 0).is_some_and(|token| token != u16::MAX) && bytes[2..] == [0; 4]
        }),
        8 => {
            let (Some(first), Some(second)) = (
                View::u32_le_at(payload, cursor),
                cursor
                    .checked_add(4)
                    .and_then(|at| View::u32_le_at(payload, at)),
            ) else {
                return false;
            };
            (first == 0 && second == 0)
                || (first == u32::MAX && second <= 1)
                || (first == 0 && is_identity(second))
                || (second == 0 && is_identity(first))
        }
        10 => slice_at(payload, cursor, 0, 10) == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0]),
        12 => slice_at(payload, cursor, 0, 12) == Some(&[0; 12]),
        16 => {
            slice_at(payload, cursor, 0, 16)
                == Some(&[0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0])
        }
        _ => false,
    }
}

/// A path whose cells can leave out their local identifier. Of the readings
/// with `count` cells, it takes the one that keeps the most of the first ones.
fn compact_sparse_component_path(
    payload: &[u8],
    cursor: usize,
    count: usize,
) -> Option<(Vec<FeatureInputComponentPathEntry>, usize)> {
    const CELL_LEN: usize = 20;
    const BARE_CELL_LEN: usize = 16;
    let next_cells = |at: usize| {
        [CELL_LEN, BARE_CELL_LEN].into_iter().flat_map(move |len| {
            let end = at.checked_add(len);
            let gaps = COMPACT_COMPONENT_PATH_GAPS.iter();
            gaps.filter(move |gap| {
                end.is_some_and(|end| compact_component_separator(payload, end, **gap))
            })
            .filter_map(move |gap| Some((len, end?.checked_add(*gap)?)))
        })
    };
    let mut cells = Vec::new();
    let mut unread = BTreeSet::from([cursor]);
    while let Some(at) = unread.pop_first() {
        if compact_component_entry_at(payload, at, false).is_some() {
            cells.push(at);
            unread.extend(next_cells(at).filter(|_| count > 1).map(|(_, next)| next));
        }
    }
    let mut reach = HashMap::<usize, usize>::new();
    for at in cells.into_iter().rev() {
        let longest = next_cells(at)
            .filter_map(|(_, next)| reach.get(&next))
            .max();
        let longest = 1_usize.checked_add(longest.copied().unwrap_or(0))?;
        reach.insert(at, longest);
    }
    let mut at = cursor;
    let mut entries = Vec::new();
    for remaining in (0..count).rev() {
        reach.get(&at)?;
        let (len, next) = if remaining == 0 {
            (CELL_LEN, at.checked_add(CELL_LEN)?)
        } else {
            next_cells(at).find(|(_, next)| reach.get(next) >= Some(&remaining))?
        };
        entries.push(FeatureInputComponentPathEntry {
            instance: Some(View::u16_le_at(payload, at)?),
            type_signature: slice_at(payload, at, 4, 16)?.try_into().ok()?,
            local_id: (len == CELL_LEN)
                .then(|| {
                    at.checked_add(16)
                        .and_then(|pos| View::u32_le_at(payload, pos))
                })
                .flatten(),
        });
        at = next;
    }
    Some((entries, at))
}

fn compact_u16_edge_ids(payload: &[u8], cursor: usize, count: usize) -> Option<Vec<u32>> {
    let end = count.checked_mul(2).and_then(|len| cursor.checked_add(len));
    let end = end?;
    let bytes = payload.get(cursor..end)?;
    let suffix = payload.get(end..)?;
    let mut ids = Vec::new();
    let mut view = View::over_retained(bytes);
    for _ in 0..count {
        let id = view.u16_le()?;
        ids.push(u32::from(id));
    }
    let sentinel_terminated = suffix.get(..19).is_some_and(|suffix| {
        suffix[..16].iter().all(|byte| *byte == 0) && suffix[16..19] == STRING_MARKER
    });
    let object_terminated = suffix.get(..10).is_some_and(|suffix| {
        suffix[..8].iter().all(|byte| *byte == 0)
            && View::u16_le_at(suffix, 8).is_some_and(is_class_token)
    });
    (ids.iter().all(|id| *id != 0) && (sentinel_terminated || object_terminated)).then_some(ids)
}

fn compact_body_selection_vector(
    payload: &[u8],
    base: usize,
    next_object_token: Option<u16>,
) -> Option<(usize, Vec<u32>)> {
    const SCHEMA: &[u8] = &11000u32.to_le_bytes();
    let last = payload.len().checked_sub(16)?;
    for relative in (0..=last).rev() {
        if slice_at(payload, relative, 0, 4) != Some(SCHEMA)
            || slice_at(payload, relative, 4, 12) != Some(&[0; 8])
        {
            continue;
        }
        let Some(list) = relative.checked_add(12) else {
            continue;
        };
        let Some(list_len) = View::u32_le_at(payload, list).and_then(body_id_list_len) else {
            continue;
        };
        let Some(ids_start) = relative.checked_add(16) else {
            continue;
        };
        let Some(ids_end) = list.checked_add(list_len) else {
            continue;
        };
        let Some(sentinel_end) = ids_end.checked_add(4) else {
            continue;
        };
        let Some(zeros_end) = sentinel_end.checked_add(12) else {
            continue;
        };
        let Some(suffix) = payload.get(zeros_end..) else {
            continue;
        };
        let valid_suffix = matches!(suffix, [] | [0, 0, 0, 0])
            || next_object_token.is_some_and(|token| suffix == token.to_le_bytes());
        if payload.get(ids_end..sentinel_end) != Some(u32::MAX.to_le_bytes().as_slice())
            || payload.get(sentinel_end..zeros_end) != Some([0; 12].as_slice())
            || !valid_suffix
        {
            continue;
        }
        let Some(ids) = payload.get(ids_start..ids_end) else {
            continue;
        };
        let local_body_ids = read_compact_body_ids(ids);
        let offset = base.checked_add(relative)?;
        return Some((offset, local_body_ids));
    }
    None
}

pub(super) fn read_compact_body_ids(bytes: &[u8]) -> Vec<u32> {
    let mut result = Vec::new();
    let mut view = View::over_retained(bytes);
    while let Some(id) = view.u32_le() {
        result.push(id);
    }
    result
}

const COMPACT_CHILD_PREFIX: &[u8] = &[0x2b, 0x80, 0x02, 0, 0, 0, 0, 0, 0, 0];

pub(super) fn compact_general_curve_ref_at(payload: &[u8], offset: usize) -> bool {
    slice_at(payload, offset, 2, 4) == Some(&[0; 2])
        && slice_at(payload, offset, 6, 16) == Some(COMPACT_CHILD_PREFIX)
}

pub(super) fn compact_profile_general_curve_ref_at(payload: &[u8], offset: usize) -> bool {
    slice_at(payload, offset, 0, 6) == Some(&[1, 0, 0xdd, 0x94, 0xdf, 0x94])
        && slice_at(payload, offset, 6, 16) == Some(COMPACT_CHILD_PREFIX)
}

pub(super) fn compact_child_prefix_at(payload: &[u8], prefix: usize) -> bool {
    slice_at(payload, prefix, 0, 10) == Some(COMPACT_CHILD_PREFIX)
}

pub(super) fn component_child_prefix_at(payload: &[u8], prefix: usize) -> bool {
    const KIND_END: usize = placement::CHILD_KIND + placement::CHILD_KIND_VALUE.len();
    prefix
        .checked_add(placement::CLASS_TOKEN)
        .and_then(|at| View::u16_le_at(payload, at))
        .is_some_and(is_class_token)
        && slice_at(payload, prefix, placement::CHILD_KIND, KIND_END)
            == Some(placement::CHILD_KIND_VALUE.as_slice())
}

pub(super) fn declared_general_curve_profile_prefix(
    payload: &[u8],
    offset: usize,
) -> Option<usize> {
    const COMPONENT_PROFILE: &[u8] = b"moCompProfile_c";
    let interval = payload.get(offset..offset.checked_add(96)?.min(payload.len()))?;
    let name = interval
        .windows(COMPONENT_PROFILE.len())
        .position(|bytes| bytes == COMPONENT_PROFILE)?;
    let prefix = offset.checked_add(name.checked_add(COMPONENT_PROFILE.len())?)?;
    component_child_prefix_at(payload, prefix).then_some(prefix)
}

fn component_source_record_at(payload: &[u8], source: usize) -> Option<(u32, usize)> {
    component_source_record_matching(payload, source, |reference| !is_identity(reference))
}

fn component_source_record_matching(
    payload: &[u8],
    source: usize,
    accepts: impl Fn(u32) -> bool,
) -> Option<(u32, usize)> {
    const HANDLE: &[u8] = &[0xc7, 0xcf, 0xff, 0xff];
    let id = View::u32_le_at(payload, source.checked_add(two::FEATURE_ID)?)?;
    let stamp = View::u32_le_at(payload, source.checked_add(two::STAMP)?)?;
    let reference = View::u32_le_at(payload, source.checked_add(two::REFERENCE_WORD)?)?;
    let zero_at = |offset: usize| {
        source
            .checked_add(offset)
            .and_then(|at| View::u32_le_at(payload, at))
            == Some(0)
    };
    let handle_at = |offset: usize| {
        offset
            .checked_add(4)
            .and_then(|end| slice_at(payload, source, offset, end))
            == Some(HANDLE)
    };
    let header = id != 0
        && stamp != 0
        && zero_at(two::ZERO_AFTER_STAMP_WORD)
        && zero_at(two::ZERO_AFTER_KIND)
        && accepts(reference)
        && zero_at(two::ZERO_AFTER_REFERENCE)
        && handle_at(two::FIRST_HANDLE)
        && handle_at(two::SECOND_HANDLE);
    let two_handles = zero_at(two::HANDLE_END)
        && source
            .checked_add(two::VERSION)
            .and_then(|at| View::u32_le_at(payload, at))
            .is_some();
    let three_handles = handle_at(three::THIRD_HANDLE)
        && zero_at(three::HANDLE_END)
        && source
            .checked_add(three::VERSION)
            .and_then(|at| View::u32_le_at(payload, at))
            .is_some();
    let len = if three_handles { three::LEN } else { two::LEN };
    (header && (two_handles || three_handles))
        .then(|| (id, source.checked_add(len)))
        .and_then(|pair| {
            let end = pair.1?;
            Some((pair.0, end))
        })
}

pub(super) fn sweep_section_source_at(payload: &[u8], prefix: usize) -> Option<(u32, bool)> {
    if let Some(source) = section_profile_source_at(payload, prefix) {
        return Some((source, false));
    }
    identified_section_source(payload, prefix).map(|source| (source, true))
}

/// The source ID of a sweep cross-section whose child prefix at `prefix`
/// stores the zero block and schema word of the feature-identifier form, and
/// whose source record at prefix +45 holds a feature identifier in its
/// reference word (open item DI-127).
fn identified_section_source(payload: &[u8], prefix: usize) -> Option<u32> {
    let frame = payload.get(prefix..prefix.checked_add(section::LEN)?)?;
    if !component_child_prefix_at(payload, prefix)
        || frame[section::ZERO_BLOCK..section::SCHEMA_WORD] != section::ZERO_BLOCK_VALUE
        || frame[section::ZERO_RUN..] != section::ZERO_RUN_VALUE
        || View::u32_le_at(frame, section::SCHEMA_WORD)? == 0
    {
        return None;
    }
    component_source_record_matching(payload, prefix.checked_add(section::LEN)?, is_identity)
        .map(|(source, _)| source)
}

/// The complete source records that a sweep cross-section child stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionRecords {
    /// The record at an earlier placement alone, or with a record after the
    /// version word that names the same source.
    Placed,
    /// The record after the version word alone.
    Versioned,
    /// Both, where they name different sources.
    Contradicting,
}

/// The source ID that the record at an earlier placement or else the record
/// after the version word gives, and which of them are complete. The earlier
/// placement wins where the two name different sources.
fn placed_section_source(
    placed: Option<u32>,
    versioned: Option<u32>,
) -> Option<(u32, SectionRecords)> {
    match (placed, versioned) {
        (Some(placed), Some(versioned)) if placed != versioned => {
            Some((placed, SectionRecords::Contradicting))
        }
        (Some(placed), _) => Some((placed, SectionRecords::Placed)),
        (None, versioned) => Some((versioned?, SectionRecords::Versioned)),
    }
}

fn section_profile_record_at(payload: &[u8], prefix: usize) -> Option<(u32, SectionRecords)> {
    if !component_child_prefix_at(payload, prefix) {
        return None;
    }
    let versioned = prefix
        .checked_add(placement::VERSIONED_SOURCE)
        .and_then(|at| component_source_record_at(payload, at))
        .map(|(source, _)| source);
    placed_section_source(component_profile_source_at(payload, prefix), versioned)
}

/// Whether the ten-byte child prefix at `prefix` carries a complete sweep
/// section source record whose reference word holds a feature identifier, with
/// no class declaration before it (open item DI-127).
pub(super) fn identified_section_prefix_at(payload: &[u8], prefix: usize) -> bool {
    identified_section_source(payload, prefix).is_some()
}

pub(super) fn component_profile_source_at(payload: &[u8], prefix: usize) -> Option<u32> {
    component_profile_record_at(payload, prefix).map(|(source, _)| source)
}

pub(super) fn component_profile_record_at(payload: &[u8], prefix: usize) -> Option<(u32, usize)> {
    component_profile_placed_record_at(payload, prefix).map(|(source, end, _)| (source, end))
}

pub(super) fn component_profile_placed_record_at(
    payload: &[u8],
    prefix: usize,
) -> Option<(u32, usize, usize)> {
    const SENTINEL_END: usize =
        sweep_profile::REFERENCE_SENTINEL + sweep_profile::REFERENCE_SENTINEL_VALUE.len();
    if !component_child_prefix_at(payload, prefix) {
        return None;
    }
    let placements: &[usize] = if slice_at(
        payload,
        prefix,
        sweep_profile::REFERENCE_SENTINEL,
        SENTINEL_END,
    ) == Some(sweep_profile::REFERENCE_SENTINEL_VALUE.as_slice())
    {
        &[placement::EXTENDED_SOURCE, placement::LATE_EXTENDED_SOURCE]
    } else {
        &[placement::SHORT_SOURCE, placement::SOURCE]
    };
    sole(placements.iter().filter_map(|&at| {
        component_source_record_at(payload, prefix.checked_add(at)?)
            .map(|(source, end)| (source, end, at))
    }))
}

/// Whether the child prefix at `prefix` places its one complete source record
/// at prefix +41.
pub(super) fn short_component_source_at(payload: &[u8], prefix: usize) -> bool {
    component_profile_placed_record_at(payload, prefix)
        .is_some_and(|(_, _, at)| at == placement::SHORT_SOURCE)
}

pub(super) fn component_profile_path_record_at(
    payload: &[u8],
    prefix: usize,
) -> Option<(u32, usize, bool)> {
    if let Some((source, end)) = component_profile_record_at(payload, prefix) {
        return Some((source, end, false));
    }
    if !component_child_prefix_at(payload, prefix) {
        return None;
    }
    let sentinel = prefix.checked_add(sweep_profile::REFERENCE_SENTINEL)?;
    let sentinel_end = sentinel.checked_add(sweep_profile::REFERENCE_SENTINEL_VALUE.len())?;
    if payload.get(sentinel..sentinel_end)? != sweep_profile::REFERENCE_SENTINEL_VALUE {
        return None;
    }
    View::u32_le_at(payload, prefix.checked_add(sweep_profile::HEADER_WORD)?)?;
    let (source, end) =
        component_source_record_at(payload, prefix.checked_add(sweep_profile::LEN)?)?;
    Some((source, end, true))
}

pub(super) fn section_profile_source_at(payload: &[u8], prefix: usize) -> Option<u32> {
    section_profile_record_at(payload, prefix).map(|(source, _)| source)
}

/// Whether the sweep cross-section child prefix at `prefix` names its source
/// only through the record after the u32 word at prefix +81.
pub(super) fn header_word_source_at(payload: &[u8], prefix: usize) -> bool {
    section_profile_record_at(payload, prefix)
        .is_some_and(|(_, records)| records == SectionRecords::Versioned)
}

/// Whether the sweep cross-section child prefix at `prefix` holds two complete
/// source records that name different sources.
pub(super) fn contradicting_sources_at(payload: &[u8], prefix: usize) -> bool {
    section_profile_record_at(payload, prefix)
        .is_some_and(|(_, records)| records == SectionRecords::Contradicting)
}

pub(super) fn component_reference_curve_path_at(
    payload: &[u8],
    marker: usize,
) -> Option<Vec<FeatureInputComponentPathEntry>> {
    let (count, [4, 2, 0, 0]) = component_vector_at(payload, marker)? else {
        return None;
    };
    let parse = |count: usize| -> Option<(Vec<FeatureInputComponentPathEntry>, usize)> {
        let mut cursor = marker.checked_add(18)?;
        let signature =
            slice_at(payload, cursor, 4, 16).and_then(|bytes| <[u8; 12]>::try_from(bytes).ok());
        let signature = signature?;
        let mut components = Vec::new();
        for index in 0..count {
            if slice_at(payload, cursor, 4, 16) != Some(signature.as_slice()) {
                return None;
            }
            let entry = (|| {
                Some(FeatureInputComponentPathEntry {
                    instance: Some(View::u16_le_at(payload, cursor)?),
                    type_signature: signature.into(),
                    local_id: Some(View::u32_le_at(payload, cursor.checked_add(16)?)?),
                })
            })();
            let entry = entry?;
            components.push(entry);
            cursor = cursor.checked_add(20)?;
            if index.checked_add(1) != Some(count) {
                let gap_valid = |gap: usize| {
                    let Some(next) = cursor.checked_add(gap) else {
                        return false;
                    };
                    slice_at(payload, next, 4, 16) == Some(signature.as_slice())
                        && (gap == 0
                            || (slice_at(payload, cursor, 0, 2) != Some(&[0, 0])
                                && slice_at(payload, cursor, 2, 6) == Some(&[0; 4])))
                };
                let gap = match (gap_valid(0), gap_valid(6)) {
                    (true, false) => 0,
                    (false, true) => 6,
                    _ => return None,
                };
                cursor = cursor.checked_add(gap)?;
            }
        }
        Some((components, cursor))
    };
    if let Some((components, _)) = parse(count) {
        return Some(components);
    }
    if count <= 1 {
        return None;
    }
    let (components, end) = parse(count.checked_sub(1)?)?;
    (slice_at(payload, end, 0, 12) == Some(&[0, 0, 0, 0, 0, 0, 0, 0, 0xf8, 0x2a, 0, 0]))
        .then_some(components)
}

pub(super) fn unique_marker_candidate(candidates: &[(String, bool)]) -> Option<&str> {
    let mut coordinate = candidates
        .iter()
        .filter(|(_, coordinate)| *coordinate)
        .map(|(id, _)| id.as_str());
    if let Some(first) = coordinate.next() {
        return sole(std::iter::once(first).chain(coordinate));
    }
    sole(candidates.iter().map(|(id, _)| id.as_str()))
}

pub(super) fn operand_accepts_marker(
    kind: FeatureInputOperandKind,
    marker: SketchInputKind,
) -> bool {
    match kind {
        FeatureInputOperandKind::D6
        | FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_80CC
            | NativeOperandTag::TAG_8152
            | NativeOperandTag::TAG_81B2
            | NativeOperandTag::TAG_8AB6
            | NativeOperandTag::TAG_8DCB
            | NativeOperandTag::TAG_929D
            | NativeOperandTag::TAG_BC7C
            | NativeOperandTag::TAG_BD69
            | NativeOperandTag::TAG_81DD,
        ) => {
            matches!(
                marker,
                SketchInputKind::Point | SketchInputKind::ConstrainedPoint
            )
        }
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_837B) => matches!(
            marker,
            SketchInputKind::Point
                | SketchInputKind::ConstrainedPoint
                | SketchInputKind::LineOrCircle
                | SketchInputKind::Arc
        ),
        FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_80AC | NativeOperandTag::TAG_80D5 | NativeOperandTag::TAG_8138,
        ) => matches!(
            marker,
            SketchInputKind::Point
                | SketchInputKind::ConstrainedPoint
                | SketchInputKind::Relation(_)
        ),
        FeatureInputOperandKind::E1
        | FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_8386
            | NativeOperandTag::TAG_83FE
            | NativeOperandTag::TAG_8DDA
            | NativeOperandTag::TAG_BC87
            | NativeOperandTag::TAG_81E7,
        ) => {
            // 81e7 also selects curve markers in coordinate-marker link cells;
            // scalar relation operands use the solver-line path separately.
            matches!(marker, SketchInputKind::LineOrCircle | SketchInputKind::Arc)
        }
        FeatureInputOperandKind::Native(_) => true,
    }
}

pub(super) fn operand_uses_compatible_ordinal(kind: FeatureInputOperandKind) -> bool {
    matches!(
        kind,
        FeatureInputOperandKind::D6
            | FeatureInputOperandKind::E1
            | FeatureInputOperandKind::Native(
                NativeOperandTag::TAG_80CC
                    | NativeOperandTag::TAG_81B2
                    | NativeOperandTag::TAG_81DD
                    | NativeOperandTag::TAG_83FE
                    | NativeOperandTag::TAG_8AB6
                    | NativeOperandTag::TAG_929D
                    | NativeOperandTag::TAG_BD69
            )
    )
}

pub(super) fn operand_allows_compatible_ordinal_fallback(kind: FeatureInputOperandKind) -> bool {
    matches!(
        kind,
        FeatureInputOperandKind::Native(
            NativeOperandTag::TAG_837B
                | NativeOperandTag::TAG_8386
                | NativeOperandTag::TAG_8DCB
                | NativeOperandTag::TAG_8DDA
                | NativeOperandTag::TAG_BC7C
                | NativeOperandTag::TAG_BC87
        )
    )
}

pub(super) fn marker_local_links(payload: &[u8], offset: usize) -> Option<([u16; 2], u16)> {
    if legacy_wide_profile_roster_curve(payload, offset)
        || wide_indexed_curve_endpoint_indices(payload, offset).is_some()
    {
        return None;
    }
    if slice_at(payload, offset, 70, 72)? != [0, 0]
        || slice_at(payload, offset, 72, 80)? != (-1.0f64).to_le_bytes()
    {
        return None;
    }
    Some((
        [
            View::u16_le_at(payload, offset.checked_add(64)?)?,
            View::u16_le_at(payload, offset.checked_add(66)?)?,
        ],
        View::u16_le_at(payload, offset.checked_add(68)?)?,
    ))
}

pub(super) fn coordinate_marker_local_links(
    payload: &[u8],
    offset: usize,
) -> Option<(Vec<u16>, u16)> {
    let parsed = (|| {
        let legacy_geometry_linked_point = has_prefix(payload, offset, LEGACY_SKETCH_MARKER)
            && marker_native_code(payload, offset) == Some(1)
            && marker_locus(payload, offset) == Some(Locus::Geometry);
        if legacy_geometry_linked_point {
            let (_, links) = linked_profile_point(payload, offset)?;
            let selector = links.first()?.0;
            return Some(([links[0].1, links[1].1], 2, selector));
        }
        if marker_coordinates(payload, offset).is_none()
            && !counted_legacy_profile_line_layout(payload, offset)
        {
            return None;
        }
        let mut links = [0; 2];
        let mut selector = None;
        for index in 0_usize..=2 {
            let start = offset.checked_add(86_usize.checked_add(index.checked_mul(12)?)?)?;
            if slice_at(payload, start, 0, 6)? == [0, 0, 0xfe, 0xff, 0xff, 0xff] {
                return (index != 0).then_some((links, index, selector?));
            }
            if index == 2 {
                return None;
            }
            let cell = slice_at(payload, start, 0, 12)?;
            let tag = View::u16_le_at(cell, 0)?;
            let kind = operand_kind([cell[0], cell[1]])?;
            if !operand_accepts_marker(kind, SketchInputKind::LineOrCircle)
                || !operand_accepts_marker(kind, SketchInputKind::Arc)
                || selector.is_some_and(|selector| selector != tag)
                || cell[4..8] != [0xff; 4]
                || cell[8..12] != [0; 4]
            {
                return None;
            }
            selector = Some(tag);
            links[index] = View::u16_le_at(cell, 2)?;
        }
        None
    })();
    let (local_ids, count, selector) = parsed?;
    let links = local_ids.into_iter().take(count).collect();
    Some((links, selector))
}

fn counted_legacy_profile_line_layout(payload: &[u8], offset: usize) -> bool {
    marker_head(payload, offset, LEGACY_SKETCH_MARKER)
        && matches!(
            CurveHead::at(payload, offset),
            Some(CurveHead(0, Locus::Profile, 1, _, 0x04))
        )
        && slice_at(payload, offset, 84, 86) == Some(&2u16.to_le_bytes())
}

#[cfg(test)]
mod tests;
