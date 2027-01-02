//! Boolean operation codes for extrusion, revolution and sweep.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::is_class_token;
use super::scalars::{FeatureObjectNames, FeatureObjects};
use super::stream_votes::{Reading, StreamVotes};
use crate::history::classify::{extrude_feature_op, joins_by_default};
use crate::layout::extrusion_boundary_operation_trailer as boundary_tr;
use crate::layout::extrusion_compact_operation_trailer as compact_tr;
use crate::layout::extrusion_narrow_boundary_operation_trailer as narrow_boundary_tr;
use crate::layout::extrusion_sparse_long_zero_operation_trailer as sparse_long_tr;
use crate::layout::extrusion_sparse_operation_trailer as sparse_tr;
use crate::layout::mfc_new_class_header as class_hdr;
use crate::records::is_sketch;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureInputLane, FeatureInputName};
use crate::sole::{sole, unanimous};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
use cadmpeg_ir::design::options::BooleanOp;
use std::collections::HashMap;

pub(crate) const SPLIT_LINE_MODE_PROPERTY: &str = "SplitLineMode";
pub(crate) const SPLIT_LINE_PROJECTION_MODE: &str = "Projection";
pub(crate) const SPLIT_LINE_TOOL_PROPERTY: &str = "SplitLineTool";

pub(super) fn repeated_class_token(payload: &[u8], name_offset: usize) -> Option<u16> {
    let start = name_offset.checked_sub(2)?;
    View::u16_le_at(payload, start)
}

/// The operation code of the candidate paddings: the declared one, else what all of them read.
fn consistent_operation_code(
    mut candidates: impl Iterator<Item = u32>,
    padding_declared: bool,
) -> Option<u32> {
    if padding_declared {
        candidates.next()
    } else {
        unanimous(candidates)
    }
}

fn feature_operation_code(
    lane: &FeatureInputLane,
    name: &FeatureInputName,
    class: Option<&str>,
    form_padding: Option<usize>,
) -> Option<u32> {
    let name_offset = usize::try_from(name.offset).ok()?;
    let direct_class = lane.classes.iter().find(|class| {
        class
            .offset
            .checked_add(6)
            .and_then(|offset| offset.checked_add(u64_from_index(class.name.len())))
            == Some(name.offset)
    });
    if let Some(class) = direct_class {
        let class_offset = usize::try_from(class.offset).ok()?;
        if lane
            .native_payload
            .get(class_offset.checked_sub(4)?..class_offset)
            == Some(&[0xff; 4])
        {
            return Some(u32::MAX);
        }
        let candidates = [8usize, 4]
            .into_iter()
            .filter(|padding| form_padding.is_none_or(|expected| expected == *padding))
            .filter_map(|padding| {
                let code_offset = class_offset.checked_sub(4_usize.checked_add(padding)?)?;
                if !lane
                    .native_payload
                    .get(code_offset.checked_add(4)?..class_offset)?
                    .iter()
                    .all(|byte| *byte == 0)
                {
                    return None;
                }
                View::u32_le_at(&lane.native_payload, code_offset)
            });
        return consistent_operation_code(candidates, form_padding.is_some());
    }

    let repeated_token = repeated_class_token(&lane.native_payload, name_offset)?;
    if !is_class_token(repeated_token) {
        return None;
    }
    if let Some(code_offset) = name_offset.checked_sub(14).filter(|code_offset| {
        repeated_token == 0x8000
            && code_offset
                .checked_add(4)
                .zip(code_offset.checked_add(8))
                .and_then(|(start, end)| lane.native_payload.get(start..end))
                == Some(&[0; 4])
    }) {
        return View::u32_le_at(&lane.native_payload, code_offset);
    }

    let paddings: &[usize] = if class == Some("moICE_c") {
        &[8, 4, 0]
    } else {
        &[8, 4]
    };
    let candidates = paddings.iter().copied().filter_map(|padding| {
        if padding != 0 && form_padding.is_some_and(|expected| expected != padding) {
            return None;
        }
        let code_offset = name_offset.checked_sub(6_usize.checked_add(padding)?)?;
        if !lane
            .native_payload
            .get(code_offset.checked_add(4)?..name_offset.checked_sub(2)?)?
            .iter()
            .all(|byte| *byte == 0)
        {
            return None;
        }
        View::u32_le_at(&lane.native_payload, code_offset)
    });
    consistent_operation_code(candidates, form_padding.is_some())
}

fn revolution_operation(class: Option<&str>, code: u32) -> Option<BooleanOp> {
    match (class, code) {
        (Some("moRevolution_c"), 6 | 8) => Some(BooleanOp::Join),
        _ => None,
    }
}

fn extrusion_operation(class: Option<&str>, code: u32) -> Option<(BooleanOp, bool)> {
    match (class, code) {
        (Some("moExtrusion_c"), _) | (Some("moICE_c"), 0x3ee4_f8b5) | (_, 3) => {
            Some((BooleanOp::Join, false))
        }
        (None | Some("moCut_c" | "moICE_c"), 11)
        | (Some("moICE_c"), 0 | 2 | 7 | 10 | 14 | 15 | 22_993) => Some((BooleanOp::Cut, false)),
        (Some("moICE_c"), 1 | 5) => Some((BooleanOp::Cut, true)),
        _ => None,
    }
}

/// What each stream that holds `record` gives for it. `read` gets the name of
/// the record in the stream, and a stream that has no single name for the
/// record does not read.
fn operation_readings<'a, T>(
    record: &Feature,
    lane_names: &[(&'a FeatureInputLane, FeatureObjectNames<'_>)],
    read: impl Fn(&FeatureInputLane, &FeatureInputName) -> Option<T>,
) -> Vec<Reading<'a, T>> {
    lane_names
        .iter()
        .filter(|(_, names)| names.has_candidate(record))
        .map(|(lane, names)| (*lane, names.of(record).and_then(|name| read(lane, name))))
        .collect()
}

pub(crate) fn revolution_operation_of(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    votes: &StreamVotes,
) -> Option<BooleanOp> {
    let class = record.input_class.as_deref();
    if matches!(class, Some("moRevCut_c" | "moRevCutThin_c")) {
        return Some(BooleanOp::Cut);
    }
    let readings = operation_readings(record, lane_names, |lane, name| {
        let code = feature_operation_code(lane, name, class, form_padding)?;
        revolution_operation(class, code)
    });
    votes.decided(&readings).copied()
}

pub(crate) fn sweep_joins(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    votes: &StreamVotes,
) -> bool {
    let class = record.input_class.as_deref();
    if class != Some("moSweep_c") {
        return false;
    }
    let readings = operation_readings(record, lane_names, |lane, name| {
        Some(feature_operation_code(lane, name, class, form_padding)? == 15)
    });
    votes.decided(&readings) == Some(&true)
}

fn complete_long_zero_operation_trailer(payload: &[u8], trailer: usize) -> bool {
    trailer
        .checked_add(sparse_long_tr::LEN)
        .and_then(|end| payload.get(trailer..end))
        .is_some_and(|frame| {
            frame[sparse_tr::SPARSE_ZERO_PREFIX..sparse_tr::SPARSE_MARKER] == [0; 6]
                && View::u16_le_at(frame, sparse_tr::SPARSE_MARKER) == Some(1)
                && View::u16_le_at(frame, sparse_tr::FIRST_TOKEN).is_some_and(|token| token != 0)
                && View::u32_le_at(frame, sparse_tr::OPTIONAL_IDENTITY)
                    .is_some_and(|identity| identity != u32::MAX)
                && frame[sparse_long_tr::ZERO_BEFORE_FINAL_TOKEN..sparse_long_tr::FINAL_TOKEN]
                    == [0; 12]
                && View::u16_le_at(frame, sparse_long_tr::FINAL_TOKEN)
                    .is_some_and(|token| token != 0)
        })
}

fn compact_operation_trailer(payload: &[u8], trailer: usize, zero_continuation: bool) -> bool {
    trailer
        .checked_add(compact_tr::LEN)
        .and_then(|end| payload.get(trailer..end))
        .is_some_and(|frame| {
            let continuation_and_ref = if zero_continuation {
                View::u16_le_at(frame, compact_tr::CONTINUATION_WORD) == Some(0)
                    && View::u16_le_at(frame, compact_tr::REFERENCE)
                        .is_some_and(|reference| reference != 0)
            } else {
                View::u16_le_at(frame, compact_tr::REFERENCE)
                    .is_some_and(|reference| (1..0x7fff).contains(&reference))
            };
            continuation_and_ref
                && View::u16_le_at(frame, compact_tr::MARKER) == Some(1)
                && frame[compact_tr::ZERO_AFTER_REFERENCE..compact_tr::FINAL_TOKEN] == [0; 12]
                && View::u16_le_at(frame, compact_tr::FINAL_TOKEN).is_some_and(|token| token != 0)
                && frame[compact_tr::ZERO_TAIL..compact_tr::LEN] == [0; 4]
        })
}

fn boundary_operation_trailer(payload: &[u8], name_offset: usize, trailer: usize) -> bool {
    let Some(name_token) = name_offset
        .checked_add(2)
        .and_then(|end| payload.get(name_offset..end))
    else {
        return false;
    };
    let next_object_at = |start: usize| {
        View::u16_le_at(payload, start).is_some_and(is_class_token)
            && start
                .checked_add(2)
                .zip(start.checked_add(4))
                .and_then(|(s, e)| payload.get(s..e))
                == Some(name_token)
            && start
                .checked_add(4)
                .zip(start.checked_add(7))
                .and_then(|(s, e)| payload.get(s..e))
                == Some(&STRING_MARKER)
    };
    let wide = |frame: &[u8]| {
        frame[boundary_tr::ZERO_PREFIX..boundary_tr::MARKER] == [0; 6]
            && View::u16_le_at(frame, boundary_tr::MARKER) == Some(1)
    };
    let narrow = |frame: &[u8]| {
        frame[narrow_boundary_tr::ZERO_PREFIX..narrow_boundary_tr::MARKER] == [0; 2]
            && View::u16_le_at(frame, narrow_boundary_tr::MARKER) == Some(1)
    };
    trailer
        .checked_add(boundary_tr::LEN)
        .and_then(|end| payload.get(trailer..end).map(|frame| (end, frame)))
        .is_some_and(|(end, frame)| wide(frame) && next_object_at(end))
        || trailer
            .checked_add(narrow_boundary_tr::LEN)
            .and_then(|end| payload.get(trailer..end).map(|frame| (end, frame)))
            .is_some_and(|(end, frame)| narrow(frame) && next_object_at(end))
}

pub(super) fn feature_inline_operation_fields(
    lane: &FeatureInputLane,
    name: &FeatureInputName,
) -> Option<(u16, u8)> {
    inline_operation_fields(lane, name, true)
}

fn inline_operation_fields(
    lane: &FeatureInputLane,
    name: &FeatureInputName,
    include_compact: bool,
) -> Option<(u16, u8)> {
    let name_offset = usize::try_from(name.offset).ok()?;
    let trailer = name.end()?;
    let bytes = lane.native_payload.get(trailer..trailer.checked_add(19)?)?;
    let terminated = bytes[sparse_tr::SPARSE_ZERO_PREFIX..19] == STRING_MARKER
        || trailer
            .checked_add(sparse_tr::SPARSE_ZERO_PREFIX)
            .zip(trailer.checked_add(sparse_tr::LEN))
            .and_then(|(start, end)| lane.native_payload.get(start..end))
            .is_some_and(|suffix| {
                (suffix[..sparse_tr::SPARSE_MARKER - sparse_tr::SPARSE_ZERO_PREFIX] == [0; 6]
                    && suffix[sparse_tr::SPARSE_MARKER - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::FIRST_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX]
                        == [1, 0]
                    && suffix[sparse_tr::FIRST_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::OPTIONAL_IDENTITY - sparse_tr::SPARSE_ZERO_PREFIX]
                        != [0, 0]
                    && suffix[sparse_tr::OPTIONAL_IDENTITY - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::SUPPRESSED - sparse_tr::SPARSE_ZERO_PREFIX]
                        != [0xff; 4]
                    // The u16 at +30 is the suppression flag of the lane's
                    // configuration; the second token is at +38.
                    && matches!(
                        View::u16_le_at(
                            suffix,
                            sparse_tr::SUPPRESSED - sparse_tr::SPARSE_ZERO_PREFIX
                        ),
                        Some(0 | 1)
                    )
                    && suffix[sparse_tr::ZERO_AFTER_FLAG - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX]
                        == [0; 6]
                    && suffix[sparse_tr::FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX..]
                        != [0, 0])
                    // A compact continuation retains a secondary family word
                    // in the first two bytes before the marker.
                    || (suffix[..4] == [0; 4]
                        && matches!(
                            View::u16_le_at(suffix, 4),
                            Some(0x00b2 | 0x00b3)
                        )
                        && suffix[6..8] == [1, 0]
                        && suffix[8..12] != [0; 4]
                        && suffix[12..22] == [0; 10]
                        && suffix[22..24] != [0, 0])
            });
    let terminated = terminated
        || (include_compact && compact_operation_trailer(&lane.native_payload, trailer, false))
        || compact_operation_trailer(&lane.native_payload, trailer, true)
        || complete_long_zero_operation_trailer(&lane.native_payload, trailer)
        || boundary_operation_trailer(&lane.native_payload, name_offset, trailer);
    if bytes[sparse_tr::ZERO_HEADER..sparse_tr::FAMILY] != [0; 4]
        || bytes[sparse_tr::OBJECT_ID..sparse_tr::ZERO_AFTER_OBJECT]
            != name.object_id.and_then(ObjectId::value)?.to_le_bytes()
        || bytes[sparse_tr::ZERO_AFTER_OBJECT..sparse_tr::SPARSE_ZERO_PREFIX] != [0; 4]
        || !terminated
        || !matches!(bytes[sparse_tr::OPERATION], 0 | 2)
    {
        return None;
    }
    Some((
        View::u16_le_at(bytes, sparse_tr::FAMILY)?,
        bytes[sparse_tr::OPERATION],
    ))
}

fn feature_inline_operation(lane: &FeatureInputLane, name: &FeatureInputName) -> Option<BooleanOp> {
    match feature_inline_operation_fields(lane, name)? {
        (0x0140, 0) => Some(BooleanOp::Join),
        (0x01ca, 0 | 2) => Some(BooleanOp::Cut),
        _ => None,
    }
}

fn inline_join_has_class_scope(
    feature: &Feature,
    lane: &FeatureInputLane,
    name: &FeatureInputName,
) -> bool {
    if feature.input_class.as_deref().is_some_and(|class| {
        matches!(class, "moExtrusion_c" | "moICE_c" | "moBossThin_c")
            && lane.classes.iter().any(|declaration| {
                declaration.name == class
                    && declaration
                        .offset
                        .checked_add(u64_from_index(class_hdr::LEN))
                        .and_then(|offset| offset.checked_add(u64_from_index(class.len())))
                        == Some(name.offset)
            })
    }) {
        return true;
    }
    let Some(trailer) = name.end() else {
        return false;
    };
    !compact_operation_trailer(&lane.native_payload, trailer, false)
        || trailer
            .checked_add(compact_tr::CONTINUATION_WORD)
            .and_then(|at| View::u16_le_at(&lane.native_payload, at))
            == Some(0)
}

fn ambiguous_thin_join_operation(
    record: &Feature,
    lane: &FeatureInputLane,
    name: &FeatureInputName,
) -> bool {
    record.input_class.as_deref() == Some("moCutThin_c")
        && feature_inline_operation_fields(lane, name) == Some((0x0140, 0))
}

fn lane_operation(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    default_join: bool,
    votes: &StreamVotes,
) -> Option<(BooleanOp, bool)> {
    let class = record.input_class.as_deref();
    let mut readings = Vec::new();
    for (lane, names) in lane_names {
        if !names.has_candidate(record) {
            continue;
        }
        let name = names.of(record);
        if default_join
            && name.is_some_and(|name| inline_operation_fields(lane, name, false).is_none())
        {
            continue;
        }
        let operation = name
            .filter(|name| !ambiguous_thin_join_operation(record, lane, name))
            .and_then(|name| {
                let inline = feature_inline_operation(lane, name).filter(|operation| {
                    *operation != BooleanOp::Join || inline_join_has_class_scope(record, lane, name)
                });
                match inline {
                    Some(operation) => Some((operation, false)),
                    None if default_join => None,
                    None => feature_operation_code(lane, name, class, form_padding)
                        .and_then(|code| extrusion_operation(class, code)),
                }
            });
        readings.push((*lane, operation));
    }
    let (operation, assumed) = votes
        .decided_by(&readings, |left, right| left.0 == right.0)?
        .clone();
    // The stream of the active configuration speaks for itself. Without it,
    // the operation is assumed only where every stream assumes it.
    let assumed = if readings.iter().any(|(lane, _)| votes.is_active(lane)) {
        assumed
    } else {
        readings
            .iter()
            .all(|(_, reading)| matches!(reading, Some((_, true))))
    };
    Some((operation, assumed))
}

/// Whether the `moICE_c` extrusion `record` writes form code `11` in the
/// stream of the active configuration, or without that stream in every stream
/// that holds it. The code does not state the operation (§2.3); the caller
/// reads it as a subtraction only when no other source states one.
pub(crate) fn extrusion_form_11_cut(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    votes: &StreamVotes,
) -> bool {
    let class = record.input_class.as_deref();
    if class != Some("moICE_c") {
        return false;
    }
    let readings = operation_readings(record, lane_names, |lane, name| {
        Some(feature_operation_code(lane, name, class, form_padding)? == 11)
    });
    votes.decided(&readings) == Some(&true)
}

pub(crate) fn extrusion_operation_of(
    record: &Feature,
    records: &[Feature],
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    votes: &StreamVotes,
) -> Option<BooleanOp> {
    extrude_feature_op(record).or_else(|| {
        extrusion_lane_operation_of(record, records, lane_names, form_padding, votes)
            .map(|(operation, _)| operation)
    })
}

pub(crate) fn extrusion_lane_operation_of(
    record: &Feature,
    records: &[Feature],
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    votes: &StreamVotes,
) -> Option<(BooleanOp, bool)> {
    lane_operation(
        record,
        lane_names,
        form_padding,
        joins_by_default(record, records),
        votes,
    )
    .filter(|&(_, assumed)| !assumed || extrude_feature_op(record).is_none())
}

pub(crate) fn enrich_history_split_lines(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) {
    let projections = split_line_projections(histories, lanes, votes);
    for feature in histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
    {
        let Some(tool) = projections.get(&feature.id) else {
            continue;
        };
        let mode_key = cadmpeg_core::nonblank_const!(SPLIT_LINE_MODE_PROPERTY);
        feature
            .properties
            .insert(mode_key, SPLIT_LINE_PROJECTION_MODE.into());
        if let Some(tool) = tool {
            let tool_key = cadmpeg_core::nonblank_const!(SPLIT_LINE_TOOL_PROPERTY);
            feature.properties.insert(tool_key, tool.to_owned());
        }
    }
}

pub(crate) fn split_line_projections(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    votes: &StreamVotes,
) -> HashMap<String, Option<String>> {
    let mut observations = HashMap::<&str, Vec<Reading<'_, bool>>>::new();
    for lane in lanes {
        let objects = FeatureObjects::new(histories, lane);
        for feature in histories.iter().flat_map(|history| &history.features) {
            if feature.input_class.as_deref() != Some("moPLine_c") {
                continue;
            }
            let Some(span) = objects.span(feature) else {
                continue;
            };
            let span = u64_from_index(span.start)..u64_from_index(span.end);
            let project_classes = lane
                .classes
                .iter()
                .filter(|class| class.name == "moPLineProject_c" && span.contains(&class.offset))
                .count();
            let observed = observations.entry(feature.id.as_str()).or_default();
            observed.push((lane, Some(project_classes == 1)));
        }
    }
    let mut projections = HashMap::new();
    for history in histories {
        for feature in &history.features {
            let Some(observed) = observations.get(feature.id.as_str()) else {
                continue;
            };
            if votes.decided(observed) == Some(&true) {
                let tool = split_line_source_sketch(feature, &history.features);
                projections.insert(feature.id.clone(), tool.map(|tool| tool.id.clone()));
            }
        }
    }
    projections
}

fn split_line_source_sketch<'a>(
    feature: &Feature,
    history_features: &'a [Feature],
) -> Option<&'a Feature> {
    if feature.parameters.is_empty() {
        return None;
    }
    let source = feature.source_value()?;
    sole(history_features.iter().filter(|candidate| {
        candidate.parent == feature.parent
            && is_sketch(candidate)
            && candidate.input_class.as_deref() == Some("moProfileFeature_c")
            && candidate.parameters == feature.parameters
            && candidate
                .source_value()
                .is_some_and(|candidate_source| candidate_source > 0 && candidate_source < source)
    }))
}

#[cfg(test)]
mod operations_tests;
