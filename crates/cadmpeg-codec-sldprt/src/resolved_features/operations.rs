//! Boolean operation codes for extrusion, revolution and sweep.

use super::is_class_token;
use super::scalars::FeatureObjectNames;
use crate::classification::{classify, FeatureClass};
use crate::history::classify::{
    extrude_feature_op, has_default_extrusion_operation, joins_by_default,
};
use crate::layout::extrusion_boundary_operation_trailer as boundary_tr;
use crate::layout::extrusion_compact_operation_trailer as compact_tr;
use crate::layout::extrusion_narrow_boundary_operation_trailer as narrow_boundary_tr;
use crate::layout::extrusion_sparse_long_zero_operation_trailer as sparse_long_tr;
use crate::layout::extrusion_sparse_operation_trailer as sparse_tr;
use crate::layout::mfc_new_class_header as class_hdr;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureInputLane, FeatureInputName};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::features::operation_settings::BooleanOp as DecodedOp;
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use std::collections::HashMap;

pub(crate) const SPLIT_LINE_MODE_PROPERTY: &str = "SplitLineMode";
pub(crate) const SPLIT_LINE_PROJECTION_MODE: &str = "Projection";
pub(crate) const SPLIT_LINE_TOOL_PROPERTY: &str = "SplitLineTool";

pub(super) fn repeated_class_token(payload: &[u8], name_offset: usize) -> Option<u16> {
    let start = name_offset.checked_sub(2)?;
    View::u16_le_at(payload, start)
}

/// Selects one operation code from byte-valid layout candidates.
///
/// A declared padding selects at most one versioned candidate. Without a
/// declaration, all byte-valid candidates must agree; their order is not
/// evidence and cannot choose the operation.
fn consistent_operation_code(
    mut candidates: impl Iterator<Item = u32>,
    padding_declared: bool,
) -> Option<u32> {
    let first = candidates.next()?;
    if !padding_declared && candidates.any(|candidate| candidate != first) {
        return None;
    }
    Some(first)
}

fn feature_operation_code(
    lane: &FeatureInputLane,
    name: &FeatureInputName,
    class: Option<&str>,
    form_padding: Option<usize>,
) -> Option<u32> {
    let name_offset = usize::try_from(name.offset).ok()?;
    let direct_class = lane
        .classes
        .iter()
        .find(|class| class.offset + 6 + u64_from_index(class.name.len()) == name.offset);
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
                let code_offset = class_offset.checked_sub(4 + padding)?;
                if !lane
                    .native_payload
                    .get(code_offset + 4..class_offset)?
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
            && lane.native_payload.get(code_offset + 4..code_offset + 8) == Some(&[0; 4])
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
        let code_offset = name_offset.checked_sub(6 + padding)?;
        if !lane
            .native_payload
            .get(code_offset + 4..name_offset - 2)?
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
        (Some("moRevolution_c"), 8) => Some(BooleanOp::Join),
        _ => None,
    }
}

fn extrusion_operation(class: Option<&str>, code: u32) -> Option<BooleanOp> {
    match (class, code) {
        (Some("moExtrusion_c"), 1 | 4 | 82) | (Some("moICE_c"), 6 | 21 | 0x3ee4_f8b5) | (_, 3) => {
            Some(BooleanOp::Join)
        }
        (Some("moICE_c"), 0 | 1 | 2 | 5 | 7 | 10 | 14 | 15 | 22_993) => Some(BooleanOp::Cut),
        _ => None,
    }
}

/// Bind operation discriminators shared by geometry and metadata decode.
pub(crate) fn bind_feature_operations(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    form_padding: Option<usize>,
) {
    bind_extrusion_operations(features, histories, lanes, form_padding);
    bind_revolution_operations(features, histories, lanes, form_padding);
    bind_sweep_operations(features, histories, lanes, form_padding);
}

/// The v10 form of `op`.
pub(crate) fn decoded(op: &BooleanOp) -> DecodedOp {
    match op {
        BooleanOp::Join => DecodedOp::Join,
        BooleanOp::Cut => DecodedOp::Cut,
        BooleanOp::Intersect => DecodedOp::Intersect,
        _ => DecodedOp::Unresolved,
    }
}

/// The operation of the revolution `record`: its class's, else the one every
/// lane that states it agrees on.
pub(crate) fn revolution_operation_of(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
) -> Option<BooleanOp> {
    let class = record.input_class.as_deref();
    if class == Some("moRevCut_c") {
        return Some(BooleanOp::Cut);
    }
    let mut operations = lane_names.iter().filter_map(|(lane, names)| {
        let name = names.of(record)?;
        revolution_operation(
            class,
            feature_operation_code(lane, name, class, form_padding)?,
        )
    });
    let first = operations.next()?;
    operations
        .all(|operation| operation == first)
        .then_some(first)
}

/// Project revolution Boolean form words from declared and compact objects.
pub(crate) fn bind_revolution_operations(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    form_padding: Option<usize>,
) {
    let history_features = crate::records::HistoryFeatures::new(histories);
    let lane_names = lanes
        .iter()
        .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
        .collect::<Vec<_>>();
    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        feature.evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Revolve { op, .. }) = definition
            else {
                return;
            };
            if *op != DecodedOp::Unresolved {
                return;
            }
            let stated = native_ref
                .and_then(|native| history_features.get(native))
                .and_then(|record| revolution_operation_of(record, &lane_names, form_padding));
            if let Some(stated) = stated {
                *op = decoded(&stated);
            }
        });
    }
}

/// Project compact solid-sweep Boolean operation discriminators.
pub(crate) fn bind_sweep_operations(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    form_padding: Option<usize>,
) {
    let history_features = crate::records::HistoryFeatures::new(histories);
    let lane_names = lanes
        .iter()
        .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
        .collect::<Vec<_>>();
    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        feature.evaluation.edit(|definition, _| 'feature_edit: {
            let FeatureDefinition::Operation(FeatureOperation::Sweep { shape, .. }) = definition
            else {
                break 'feature_edit;
            };
            'sweep_mode: {
                if !matches!(
                    shape.mode(),
                    cadmpeg_ir::features::sweeps::SweepMode::Unresolved { .. }
                ) {
                    break 'sweep_mode;
                }
                let Some(history) = native_ref.and_then(|native| history_features.get(native))
                else {
                    break 'sweep_mode;
                };
                if !sweep_joins(history, &lane_names, form_padding) {
                    break 'sweep_mode;
                }
                // The lane always names a solid result, which admits every
                // cross-section, so the shape is built once from the sections
                // it already holds.
                let (section, sections) = std::mem::replace(
                    shape,
                    cadmpeg_ir::features::sweeps::SweepShape::unresolved(),
                )
                .into_sections();
                *shape = cadmpeg_ir::features::sweeps::SweepShape::solid_sections(
                    cadmpeg_ir::features::sweeps::SolidSweepOperation::Join,
                    section,
                    sections,
                );
            }
        });
    }
}

/// Whether every lane that names the solid sweep `record` states that it
/// joins.
pub(crate) fn sweep_joins(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
) -> bool {
    if record.input_class.as_deref() != Some("moSweep_c") {
        return false;
    }
    let mut joins = lane_names
        .iter()
        .filter(|(_, names)| names.has_candidate(record))
        .map(|(lane, names)| {
            names.of(record).and_then(|name| {
                feature_operation_code(lane, name, record.input_class.as_deref(), form_padding)
            }) == Some(15)
        })
        .peekable();
    joins.peek().is_some() && joins.all(|joins| joins)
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

fn complete_compact_operation_trailer(payload: &[u8], trailer: usize) -> bool {
    trailer
        .checked_add(compact_tr::LEN)
        .and_then(|end| payload.get(trailer..end))
        .is_some_and(|frame| {
            View::u16_le_at(frame, compact_tr::MARKER) == Some(1)
                && View::u16_le_at(frame, compact_tr::REFERENCE)
                    .is_some_and(|reference| (1..0x7fff).contains(&reference))
                && frame[compact_tr::ZERO_AFTER_REFERENCE..compact_tr::FINAL_TOKEN] == [0; 12]
                && View::u16_le_at(frame, compact_tr::FINAL_TOKEN).is_some_and(|token| token != 0)
                && frame[compact_tr::ZERO_TAIL..compact_tr::LEN] == [0; 4]
        })
}

fn boundary_operation_trailer(payload: &[u8], name_offset: usize, trailer: usize) -> bool {
    let Some(name_token) = payload.get(name_offset..name_offset + 2) else {
        return false;
    };
    let next_object_at = |start: usize| {
        View::u16_le_at(payload, start).is_some_and(is_class_token)
            && payload.get(start + 2..start + 4) == Some(name_token)
            && payload.get(start + 4..start + 7) == Some(&[0xff, 0xfe, 0xff])
    };
    let wide = |frame: &[u8]| {
        frame[boundary_tr::ZERO_PREFIX..boundary_tr::MARKER] == [0; 6]
            && View::u16_le_at(frame, boundary_tr::MARKER) == Some(1)
    };
    let narrow = |frame: &[u8]| {
        frame[narrow_boundary_tr::ZERO_PREFIX..narrow_boundary_tr::MARKER] == [0; 2]
            && View::u16_le_at(frame, narrow_boundary_tr::MARKER) == Some(1)
    };
    payload
        .get(trailer..trailer + boundary_tr::LEN)
        .is_some_and(|frame| wide(frame) && next_object_at(trailer + boundary_tr::LEN))
        || payload
            .get(trailer..trailer + narrow_boundary_tr::LEN)
            .is_some_and(|frame| narrow(frame) && next_object_at(trailer + narrow_boundary_tr::LEN))
}

fn operation_trailer_start(name: &FeatureInputName) -> Option<usize> {
    let name_offset = usize::try_from(name.offset).ok()?;
    let name_bytes = name.value.encode_utf16().count().checked_mul(2)?;
    name_offset.checked_add(6)?.checked_add(name_bytes)
}

/// Inline extrusion trailer fields: the family word and operation byte.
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
    let trailer = operation_trailer_start(name)?;
    let bytes = lane.native_payload.get(trailer..trailer + 19)?;
    let terminated = bytes[sparse_tr::SPARSE_ZERO_PREFIX..19] == [0xff, 0xfe, 0xff]
        || lane
            .native_payload
            .get(trailer + sparse_tr::SPARSE_ZERO_PREFIX..trailer + sparse_tr::LEN)
            .is_some_and(|suffix| {
                (suffix[..sparse_tr::SPARSE_MARKER - sparse_tr::SPARSE_ZERO_PREFIX] == [0; 6]
                    && suffix[sparse_tr::SPARSE_MARKER - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::FIRST_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX]
                        == [1, 0]
                    && suffix[sparse_tr::FIRST_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::OPTIONAL_IDENTITY - sparse_tr::SPARSE_ZERO_PREFIX]
                        != [0, 0]
                    && suffix[sparse_tr::OPTIONAL_IDENTITY - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::ZERO_BEFORE_FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX]
                        != [0xff; 4]
                    // The common sparse form places its second token at +38.
                    // Older files use u64(1) in the otherwise-zero field at +30.
                    && (suffix[sparse_tr::ZERO_BEFORE_FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX
                        ..sparse_tr::FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX]
                        == [0; 8]
                        || suffix[sparse_tr::ZERO_BEFORE_FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX
                            ..sparse_tr::FINAL_TOKEN - sparse_tr::SPARSE_ZERO_PREFIX]
                            == [1, 0, 0, 0, 0, 0, 0, 0])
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
                    || (suffix[..4] == [0, 0, 1, 0]
                        && suffix[4..8] != [0; 4]
                        && suffix[8..18] == [0; 10]
                        && suffix[18..20] != [0, 0]
                        && suffix[20..24] == [0; 4])
            });
    let terminated = terminated
        || (include_compact && complete_compact_operation_trailer(&lane.native_payload, trailer))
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

/// Project an inline Boolean operation from a recognized complete family.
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
    let Some(trailer) = operation_trailer_start(name) else {
        return false;
    };
    !complete_compact_operation_trailer(&lane.native_payload, trailer)
        || View::u16_le_at(
            &lane.native_payload,
            trailer + compact_tr::CONTINUATION_WORD,
        ) == Some(0)
}

pub(crate) fn ambiguous_thin_join_operation(
    feature: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
) -> bool {
    feature.input_class.as_deref() == Some("moCutThin_c")
        && lane_names.iter().any(|(lane, names)| {
            names.of(feature).is_some_and(|name| {
                feature_inline_operation_fields(lane, name) == Some((0x0140, 0))
            })
        })
}

/// The operation that the lanes state of the extrusion `record`, which
/// replaces a join by default only where its trailer is complete.
fn lane_operation(
    record: &Feature,
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
    default_join: bool,
) -> Option<BooleanOp> {
    if ambiguous_thin_join_operation(record, lane_names) {
        return None;
    }
    let mut operations = lane_names.iter().filter_map(|(lane, names)| {
        let name = names.of(record)?;
        if default_join && inline_operation_fields(lane, name, false).is_none() {
            return None;
        }
        if let Some(operation) = feature_inline_operation(lane, name).filter(|operation| {
            *operation != BooleanOp::Join || inline_join_has_class_scope(record, lane, name)
        }) {
            return Some(operation);
        }
        if default_join {
            return None;
        }
        let class = record.input_class.as_deref();
        extrusion_operation(
            class,
            feature_operation_code(lane, name, class, form_padding)?,
        )
    });
    let first = operations.next()?;
    operations
        .all(|operation| operation == first)
        .then_some(first)
}

/// The operation of the extrusion `record` of the history `records`.
pub(crate) fn extrusion_operation_of(
    record: &Feature,
    records: &[Feature],
    lane_names: &[(&FeatureInputLane, FeatureObjectNames<'_>)],
    form_padding: Option<usize>,
) -> Option<BooleanOp> {
    extrude_feature_op(record).or_else(|| {
        let default_join = joins_by_default(record, records);
        lane_operation(record, lane_names, form_padding, default_join)
            .or_else(|| default_join.then_some(BooleanOp::Join))
    })
}

/// Project the feature-input operation discriminator onto typed extrusions.
pub(crate) fn bind_extrusion_operations(
    features: &mut [cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    form_padding: Option<usize>,
) {
    let history_by_id = crate::records::HistoryFeatures::new(histories);
    let lane_names = lanes
        .iter()
        .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
        .collect::<Vec<_>>();
    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        feature.evaluation.edit(|definition, _| 'feature_edit: {
            let FeatureDefinition::Operation(FeatureOperation::Extrude { op, .. }) = definition
            else {
                break 'feature_edit;
            };
            let Some(record) = native_ref.and_then(|native| history_by_id.get(native)) else {
                break 'feature_edit;
            };
            let default_join = *op == DecodedOp::Join && has_default_extrusion_operation(record);
            if *op != DecodedOp::Unresolved && !default_join {
                break 'feature_edit;
            }
            if let Some(stated) = lane_operation(record, &lane_names, form_padding, default_join) {
                *op = decoded(&stated);
            }
        });
        crate::history::extrude_direction::settle_reversal(feature);
    }
}

#[derive(Clone, Copy)]
enum OperationKind {
    Extrusion,
    Revolution,
}

/// Preserve a Boolean operation that is invariant across a configuration lane
/// when that lane carries no independent operation carrier.
pub(crate) fn inherit_configuration_operations(
    features: &mut [cadmpeg_ir::features::Feature],
    base_features: &[cadmpeg_ir::features::Feature],
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
    form_padding: Option<usize>,
) {
    let history_by_id = crate::records::HistoryFeatures::new(histories);
    let base_definitions = base_features
        .iter()
        .map(|feature| (&feature.id, feature.evaluation.definition()))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let native_ref = feature.native_ref.as_deref();
        let feature_id = &feature.id;
        feature.evaluation.edit(|definition, _| 'feature_edit: {
            let Some(base_definition) = base_definitions.get(feature_id) else {
                break 'feature_edit;
            };
            let Some(history) = native_ref.and_then(|native| history_by_id.get(native)) else {
                break 'feature_edit;
            };
            let operation_kind = match (&*definition, *base_definition) {
                (
                    FeatureDefinition::Operation(FeatureOperation::Extrude { op, .. }),
                    FeatureDefinition::Operation(FeatureOperation::Extrude { op: base_op, .. }),
                ) if *op == DecodedOp::Unresolved && *base_op != DecodedOp::Unresolved => {
                    OperationKind::Extrusion
                }
                (
                    FeatureDefinition::Operation(FeatureOperation::Revolve { op, .. }),
                    FeatureDefinition::Operation(FeatureOperation::Revolve { op: base_op, .. }),
                ) if *op == DecodedOp::Unresolved && *base_op != DecodedOp::Unresolved => {
                    OperationKind::Revolution
                }
                _ => break 'feature_edit,
            };
            if lanes
                .iter()
                .any(|lane| operation_carrier_present(operation_kind, history, lane, form_padding))
            {
                break 'feature_edit;
            }
            match (definition, operation_kind, *base_definition) {
                (
                    FeatureDefinition::Operation(FeatureOperation::Extrude { op, .. }),
                    OperationKind::Extrusion,
                    FeatureDefinition::Operation(FeatureOperation::Extrude { op: base_op, .. }),
                )
                | (
                    FeatureDefinition::Operation(FeatureOperation::Revolve { op, .. }),
                    OperationKind::Revolution,
                    FeatureDefinition::Operation(FeatureOperation::Revolve { op: base_op, .. }),
                ) if *op == DecodedOp::Unresolved && *base_op != DecodedOp::Unresolved => {
                    *op = *base_op;
                }
                _ => {}
            }
        });
        crate::history::extrude_direction::settle_reversal(feature);
    }
}

fn operation_carrier_present(
    kind: OperationKind,
    feature: &Feature,
    lane: &FeatureInputLane,
    form_padding: Option<usize>,
) -> bool {
    let source_id = feature.source_value();
    let mut source_matches = lane.names.iter().filter(|name| {
        source_id
            .is_some_and(|source_id| name.object_id.and_then(ObjectId::value) == Some(source_id))
    });
    let name = if let Some(first) = source_matches.next() {
        if source_matches.next().is_some() {
            return true;
        }
        first
    } else {
        let mut name_matches = lane.names.iter().filter(|name| name.value == feature.name);
        let Some(first) = name_matches.next() else {
            return false;
        };
        if name_matches.next().is_some() {
            return true;
        }
        first
    };
    if matches!(kind, OperationKind::Extrusion)
        && feature_inline_operation_fields(lane, name).is_some()
    {
        return true;
    }
    let Some(code) =
        feature_operation_code(lane, name, feature.input_class.as_deref(), form_padding)
    else {
        return false;
    };
    matches!(kind, OperationKind::Revolution)
        || !(code == 11
            && matches!(
                feature.input_class.as_deref(),
                Some("moExtrusion_c" | "moICE_c" | "moCut_c")
            ))
}

/// Establish projected split-line mode and source sketch from each
/// `moPLine_c` feature-input object while native dimension values remain raw.
pub(crate) fn enrich_history_split_lines(
    histories: &mut [crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) {
    let projections = split_line_projections(histories, lanes);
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

/// The split lines that project a sketch, each by its history record with
/// the record of that sketch where one is established.
pub(crate) fn split_line_projections(
    histories: &[crate::records::FeatureHistory],
    lanes: &[FeatureInputLane],
) -> HashMap<String, Option<String>> {
    let mut observations = HashMap::<String, (bool, bool)>::new();
    for lane in lanes {
        let names = FeatureObjectNames::new(&lane.names);
        let mut objects = Vec::new();
        for feature in histories.iter().flat_map(|history| &history.features) {
            if let Some(name) = names.of(feature) {
                objects.push((name.offset, feature));
            }
        }
        objects.sort_unstable_by_key(|(left, _)| *left);
        for (index, (start, feature)) in objects.iter().enumerate() {
            if feature.input_class.as_deref() != Some("moPLine_c") {
                continue;
            }
            let end = objects
                .get(index + 1)
                .map_or(u64_from_index(lane.native_payload.len()), |(offset, _)| {
                    *offset
                });
            let project_classes = lane
                .classes
                .iter()
                .filter(|class| {
                    class.name == "moPLineProject_c" && class.offset >= *start && class.offset < end
                })
                .count();
            if let Some(observation) = observations.get_mut(&feature.id) {
                if project_classes == 1 {
                    observation.0 = true;
                } else {
                    observation.1 = true;
                }
            } else {
                let key = feature.id.clone();
                observations.insert(key, (project_classes == 1, project_classes != 1));
            }
        }
    }
    let mut projections = HashMap::new();
    for history in histories {
        for feature in &history.features {
            if observations.get(&feature.id) == Some(&(true, false)) {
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
    let mut candidates = history_features.iter().filter(|candidate| {
        candidate.parent == feature.parent
            && classify(candidate) == Some(FeatureClass::Sketch)
            && candidate.input_class.as_deref() == Some("moProfileFeature_c")
            && candidate.parameters == feature.parameters
            && candidate
                .source_value()
                .is_some_and(|candidate_source| candidate_source > 0 && candidate_source < source)
    });
    let tool = candidates.next()?;
    candidates.next().is_none().then_some(tool)
}

#[cfg(test)]
mod operations_tests;
