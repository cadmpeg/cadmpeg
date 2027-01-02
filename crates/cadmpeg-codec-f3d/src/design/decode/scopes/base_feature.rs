#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::decode::text::{fixed_guid_end, fixed_relaxed_guid_text, fixed_utf16_ascii_eq};
use crate::layout::base_feature_class_377_prefix as class_377;
use crate::layout::base_feature_class_452_262_compact as class_452_compact;
use crate::layout::base_feature_class_452_262_expanded as class_452_expanded;
use crate::loss::F3dLossCode;
use cadmpeg_core::bytes::take_at;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::property_block::{Property, PropertyBlock, PropertyValue};
use cadmpeg_f3d_native::bytes::{zeros_in, Utf16Controls};
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureConstruction;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureEntry;
use cadmpeg_f3d_native::records::feature::base_feature::DesignLegacyBaseFeatureBody;
use cadmpeg_f3d_native::records::feature::base_feature::DesignPasteSource;
use cadmpeg_f3d_native::records::feature::base_feature::{
    local_reference_field, DesignBaseFeatureBodyReferenceForm,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::identity::Located;
use std::collections::HashMap;

use super::parameter_scope::tail_label;
use super::shared_frames::marked_record_reference;

mod moved_bodies;
mod owned_body_runs;
pub(super) mod paste_groups;

fn marked_u64_reference(bytes: &[u8], marker_offset: usize, marker_value: u8) -> Option<u64> {
    if bytes.get(marker_offset) != Some(&marker_value) {
        return None;
    }
    View::u64_le_at(bytes, marker_offset.checked_add(1)?)
}

fn is_body_based_on_faces(bytes: &[u8], at: usize) -> bool {
    PropertyBlock::read(bytes, at).is_some_and(|properties| {
        properties.count() == 1
            && matches!(
                properties.find("TagBodyBasedOnFaces"),
                Some(Property {
                    value: PropertyValue::Bool(true),
                    ..
                })
            )
            && bytes.get(properties.end()) == Some(&0)
    })
}

#[derive(Clone, Copy)]
struct BaseFeatureScopeTailLayout {
    frame_length: usize,
    reference_count: usize,
    generic_scope_reference_marker: usize,
    generic_scope_reference_record: usize,
    history_state_id: usize,
    kind_length: usize,
    kind: usize,
    feature_ordinal: usize,
    previous_history_state_id: usize,
}

fn exact_base_feature_scope_tail(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
    layout: BaseFeatureScopeTailLayout,
) -> Option<()> {
    let base = scope.byte_offset();
    if scope.reference_members().len() != 1
        || base.checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || scope.frame_length() != u64::try_from(layout.frame_length).ok()?
        || scope.reference_count_offset()
            != base.checked_add(u64::try_from(layout.reference_count).ok()?)?
        || !scope
            .reference_members()
            .offsets()
            .copied()
            .eq([base.checked_add(u64::try_from(layout.generic_scope_reference_record).ok()?)?])
        || scope.kind_offset() != base.checked_add(u64::try_from(layout.kind).ok()?)?
        || scope.feature_ordinal_offset()
            != base.checked_add(u64::try_from(layout.feature_ordinal).ok()?)?
        || scope.previous_history_state_id_offset()
            != Some(base.checked_add(u64::try_from(layout.previous_history_state_id).ok()?)?)
        || View::u32_le_at(bytes, start.checked_add(layout.reference_count)?)?
            != class_377::REFERENCE_COUNT_VALUE
        || marked_record_reference(
            bytes,
            start.checked_add(layout.generic_scope_reference_marker)?,
        ) != Some(*scope.reference_members().values().next()?)
        || View::u32_le_at(bytes, start.checked_add(layout.history_state_id)?)?
            != scope
                .history_state_id()
                .and_then(|id| u32::try_from(id).ok())?
        || View::u32_le_at(bytes, start.checked_add(layout.kind_length)?)?
            != class_377::KIND_LENGTH_VALUE
    {
        return None;
    }
    let kind_end = fixed_utf16_ascii_eq(
        bytes,
        start.checked_add(layout.kind_length)?,
        "Base Feature",
    )?;
    if kind_end != start.checked_add(layout.feature_ordinal)?
        || View::u32_le_at(bytes, start.checked_add(layout.feature_ordinal)?)?
            != scope.feature_ordinal.get()
    {
        return None;
    }
    let previous_state =
        View::u32_le_at(bytes, start.checked_add(layout.previous_history_state_id)?)?;
    let previous_matches = match scope.previous_history_state_id() {
        Some(id) => u32::try_from(id).ok() == Some(previous_state),
        None => previous_state == u32::MAX,
    };
    previous_matches.then_some(())
}

fn exact_base_feature_legacy_body_based_on_faces(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignBaseFeatureConstruction> {
    if scope.class_tag.as_str() != "452" || scope.paired_class_tag.as_str() != "262" {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    match View::u32_le_at(bytes, start.checked_add(class_452_compact::BODY_COUNT)?)? {
        1 => exact_base_feature_legacy_compact(bytes, scope, start),
        2 => exact_base_feature_legacy_expanded(bytes, scope, start),
        _ => None,
    }
}

fn exact_base_feature_legacy_compact(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    if scope.frame_length() != u64::try_from(class_452_compact::LEN).ok()? {
        return None;
    }
    let at = |offset: usize| start.checked_add(offset);
    let scope_at = |offset: usize| scope.byte_offset().checked_add(u64::try_from(offset).ok()?);
    if bytes.get(at(class_452_compact::ZERO_RUN_8)?..at(class_452_compact::BODY_COUNT_MARKER)?)?
        != [0; 8]
        || bytes.get(at(class_452_compact::BODY_COUNT_MARKER)?)
            != Some(&class_452_compact::BODY_COUNT_MARKER_VALUE)
        || View::u32_le_at(bytes, at(class_452_compact::BODY_COUNT)?)?
            != class_452_compact::BODY_COUNT_VALUE
    {
        return None;
    }
    let body_entity_suffix = marked_u64_reference(
        bytes,
        at(class_452_compact::BODY_ENTITY_REFERENCE_MARKER)?,
        class_452_compact::BODY_ENTITY_REFERENCE_MARKER_VALUE,
    )?;
    if body_entity_suffix == 0 {
        return None;
    }
    let body_entity_field = local_reference_field(bytes.get(
        at(class_452_compact::BODY_ENTITY_REFERENCE_FIELD)?
            ..at(class_452_compact::TAG_BODY_BASED_ON_FACES_MARKER)?,
    )?)?;
    if !is_body_based_on_faces(
        bytes,
        at(class_452_compact::TAG_BODY_BASED_ON_FACES_MARKER)?,
    ) {
        return None;
    }
    let mode =
        cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureCompactMode::try_from(
            *bytes.get(at(class_452_compact::MODE)?)?,
        )
        .ok()?;
    let parameter_body_record = marked_u64_reference(
        bytes,
        at(class_452_compact::PARAMETER_BODY_REFERENCE_MARKER)?,
        class_452_compact::PARAMETER_BODY_REFERENCE_MARKER_VALUE,
    )?;
    let scope_reference = marked_u64_reference(
        bytes,
        at(class_452_compact::SCOPE_REFERENCE_MARKER)?,
        class_452_compact::SCOPE_REFERENCE_MARKER_VALUE,
    )?;
    let auxiliary_record = marked_u64_reference(
        bytes,
        at(class_452_compact::AUXILIARY_REFERENCE_MARKER)?,
        class_452_compact::AUXILIARY_REFERENCE_MARKER_VALUE,
    )?;
    if bytes.get(at(class_452_compact::PARAMETER_BODY_COUNT)?)
        != Some(&class_452_compact::PARAMETER_BODY_COUNT_VALUE)
        || bytes.get(
            at(class_452_compact::PARAMETER_BODY_ZERO_RUN)?
                ..at(class_452_compact::PARAMETER_BODY_REFERENCE_MARKER)?,
        )? != [0; 3]
        || parameter_body_record == 0
        || bytes.get(
            at(class_452_compact::PARAMETER_BODY_REFERENCE_FIELD)?
                ..at(class_452_compact::SCOPE_REFERENCE_MARKER)?,
        )? != [0; 3]
        || scope_reference == 0
        || bytes.get(
            at(class_452_compact::SCOPE_REFERENCE_FIELD)?
                ..at(class_452_compact::AUXILIARY_GROUP_MARKER)?,
        )? != [0; 2]
        || bytes.get(at(class_452_compact::AUXILIARY_GROUP_MARKER)?)
            != Some(&class_452_compact::AUXILIARY_GROUP_MARKER_VALUE)
        || bytes.get(
            at(class_452_compact::AUXILIARY_GROUP_ZERO_RUN)?
                ..at(class_452_compact::AUXILIARY_REFERENCE_MARKER)?,
        )? != [0; 3]
        || auxiliary_record == 0
        || bytes.get(
            at(class_452_compact::AUXILIARY_REFERENCE_FIELD)?
                ..at(class_452_compact::ENVELOPE_GUID_CODE_UNIT_COUNT)?,
        )? != [0; 10]
        || !scope
            .reference_members()
            .values()
            .copied()
            .eq([u32::try_from(scope_reference).ok()?])
    {
        return None;
    }
    let (envelope_guid, guid_end) =
        fixed_relaxed_guid_text(bytes, at(class_452_compact::ENVELOPE_GUID_CODE_UNIT_COUNT)?)?;
    if guid_end != at(class_452_compact::ZERO_RUN_AFTER_GUID)?
        || bytes.get(
            at(class_452_compact::ZERO_RUN_AFTER_GUID)?..at(class_452_compact::REFERENCE_COUNT)?,
        )? != [0; 3]
    {
        return None;
    }
    exact_base_feature_scope_tail(
        bytes,
        scope,
        start,
        BaseFeatureScopeTailLayout {
            frame_length: class_452_compact::LEN,
            reference_count: class_452_compact::REFERENCE_COUNT,
            generic_scope_reference_marker: class_452_compact::GENERIC_SCOPE_REFERENCE_MARKER,
            generic_scope_reference_record: class_452_compact::GENERIC_SCOPE_REFERENCE_RECORD,
            history_state_id: class_452_compact::HISTORY_STATE_ID,
            kind_length: class_452_compact::KIND_LENGTH,
            kind: class_452_compact::KIND,
            feature_ordinal: class_452_compact::FEATURE_ORDINAL,
            previous_history_state_id: class_452_compact::PREVIOUS_HISTORY_STATE_ID,
        },
    )?;
    Some(DesignBaseFeatureConstruction::LegacyBodyBasedOnFaces {
        form: DesignBaseFeatureBodyReferenceForm::CompactOneBody {
            mode: Located {
                value: mode,
                offset: scope_at(class_452_compact::MODE)?,
            },
            body: DesignLegacyBaseFeatureBody {
                entity: DesignBaseFeatureEntry {
                    value: u32::try_from(body_entity_suffix).ok()?,
                    offset: scope_at(class_452_compact::BODY_ENTITY_SUFFIX)?,
                    field: body_entity_field,
                },
                parameter_body: Located {
                    value: parameter_body_record,
                    offset: scope_at(class_452_compact::PARAMETER_BODY_RECORD)?,
                },
                auxiliary: Located {
                    value: auxiliary_record,
                    offset: scope_at(class_452_compact::AUXILIARY_RECORD)?,
                },
            },
        },
        scope_reference,
        scope_reference_offset: scope_at(class_452_compact::SCOPE_REFERENCE)?,
        envelope_guid,
        envelope_guid_offset: scope_at(class_452_compact::ENVELOPE_GUID)?,
        tag_body_based_on_faces_offset: scope_at(class_452_compact::TAG_BODY_BASED_ON_FACES_VALUE)?,
    })
}

fn exact_base_feature_legacy_expanded(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    if scope.frame_length() != u64::try_from(class_452_expanded::LEN).ok()? {
        return None;
    }
    let at = |offset: usize| start.checked_add(offset);
    let scope_at = |offset: usize| scope.byte_offset().checked_add(u64::try_from(offset).ok()?);
    if bytes.get(at(class_452_expanded::ZERO_RUN_8)?..at(class_452_expanded::BODY_COUNT_MARKER)?)?
        != [0; 8]
        || bytes.get(at(class_452_expanded::BODY_COUNT_MARKER)?)
            != Some(&class_452_expanded::BODY_COUNT_MARKER_VALUE)
        || View::u32_le_at(bytes, at(class_452_expanded::BODY_COUNT)?)?
            != class_452_expanded::BODY_COUNT_VALUE
    {
        return None;
    }
    let body_entity_suffixes = [
        marked_u64_reference(
            bytes,
            at(class_452_expanded::BODY_ENTITY_ONE_MARKER)?,
            class_452_expanded::BODY_ENTITY_ONE_MARKER_VALUE,
        )?,
        marked_u64_reference(
            bytes,
            at(class_452_expanded::BODY_ENTITY_TWO_MARKER)?,
            class_452_expanded::BODY_ENTITY_TWO_MARKER_VALUE,
        )?,
    ];
    if body_entity_suffixes.contains(&0) {
        return None;
    }
    let body_entity_fields = [
        local_reference_field(bytes.get(
            at(class_452_expanded::BODY_ENTITY_ONE_FIELD)?
                ..at(class_452_expanded::BODY_ENTITY_TWO_MARKER)?,
        )?)?,
        local_reference_field(bytes.get(
            at(class_452_expanded::BODY_ENTITY_TWO_FIELD)?
                ..at(class_452_expanded::TAG_BODY_BASED_ON_FACES_MARKER)?,
        )?)?,
    ];
    if !is_body_based_on_faces(
        bytes,
        at(class_452_expanded::TAG_BODY_BASED_ON_FACES_MARKER)?,
    ) {
        return None;
    }
    let parameter_body_records = [
        marked_record_reference(bytes, at(class_452_expanded::PARAMETER_BODY_ONE_MARKER)?)?,
        marked_record_reference(bytes, at(class_452_expanded::PARAMETER_BODY_TWO_MARKER)?)?,
    ];
    let scope_reference =
        marked_record_reference(bytes, at(class_452_expanded::SCOPE_REFERENCE_MARKER)?)?;
    let auxiliary_records = [
        marked_record_reference(bytes, at(class_452_expanded::AUXILIARY_BODY_ONE_MARKER)?)?,
        marked_record_reference(bytes, at(class_452_expanded::AUXILIARY_BODY_TWO_MARKER)?)?,
    ];
    if parameter_body_records.contains(&0)
        || auxiliary_records.contains(&0)
        || bytes.get(at(class_452_expanded::PARAMETER_BODY_GROUP_MARKER)?)
            != Some(&class_452_expanded::PARAMETER_BODY_GROUP_MARKER_VALUE)
        || View::u32_le_at(bytes, at(class_452_expanded::PARAMETER_BODY_COUNT)?)?
            != class_452_expanded::PARAMETER_BODY_COUNT_VALUE
        || bytes.get(
            at(class_452_expanded::PARAMETER_BODY_ONE_FIELD)?
                ..at(class_452_expanded::PARAMETER_BODY_TWO_MARKER)?,
        )? != [0; 6]
        || bytes.get(
            at(class_452_expanded::PARAMETER_BODY_TWO_FIELD)?
                ..at(class_452_expanded::PARAMETER_BODY_SEPARATOR)?,
        )? != [0; 6]
        || bytes.get(at(class_452_expanded::PARAMETER_BODY_SEPARATOR)?)
            != Some(&class_452_expanded::PARAMETER_BODY_SEPARATOR_VALUE)
        || scope_reference != scope.reference_members().values().next().copied()?
        || bytes.get(
            at(class_452_expanded::SCOPE_REFERENCE_FIELD)?
                ..at(class_452_expanded::AUXILIARY_BODY_COUNT)?,
        )? != [0; 6]
        || View::u32_le_at(bytes, at(class_452_expanded::AUXILIARY_BODY_COUNT)?)?
            != class_452_expanded::AUXILIARY_BODY_COUNT_VALUE
        || bytes.get(
            at(class_452_expanded::AUXILIARY_BODY_ONE_FIELD)?
                ..at(class_452_expanded::AUXILIARY_BODY_TWO_MARKER)?,
        )? != [0; 6]
        || bytes.get(
            at(class_452_expanded::AUXILIARY_BODY_TWO_FIELD)?
                ..at(class_452_expanded::AUXILIARY_BODY_ZERO_RUN)?,
        )? != [0; 6]
        || bytes.get(
            at(class_452_expanded::AUXILIARY_BODY_ZERO_RUN)?
                ..at(class_452_expanded::ENVELOPE_GUID_CODE_UNIT_COUNT)?,
        )? != [0; 8]
    {
        return None;
    }
    let (envelope_guid, guid_end) = fixed_relaxed_guid_text(
        bytes,
        at(class_452_expanded::ENVELOPE_GUID_CODE_UNIT_COUNT)?,
    )?;
    if guid_end != at(class_452_expanded::ZERO_RUN_AFTER_GUID)?
        || bytes.get(
            at(class_452_expanded::ZERO_RUN_AFTER_GUID)?..at(class_452_expanded::REFERENCE_COUNT)?,
        )? != [0; 3]
    {
        return None;
    }
    exact_base_feature_scope_tail(
        bytes,
        scope,
        start,
        BaseFeatureScopeTailLayout {
            frame_length: class_452_expanded::LEN,
            reference_count: class_452_expanded::REFERENCE_COUNT,
            generic_scope_reference_marker: class_452_expanded::GENERIC_SCOPE_REFERENCE_MARKER,
            generic_scope_reference_record: class_452_expanded::GENERIC_SCOPE_REFERENCE_RECORD,
            history_state_id: class_452_expanded::HISTORY_STATE_ID,
            kind_length: class_452_expanded::KIND_LENGTH,
            kind: class_452_expanded::KIND,
            feature_ordinal: class_452_expanded::FEATURE_ORDINAL,
            previous_history_state_id: class_452_expanded::PREVIOUS_HISTORY_STATE_ID,
        },
    )?;
    Some(DesignBaseFeatureConstruction::LegacyBodyBasedOnFaces {
        form: DesignBaseFeatureBodyReferenceForm::ExpandedTwoBody {
            bodies: [
                DesignLegacyBaseFeatureBody {
                    entity: DesignBaseFeatureEntry {
                        value: u32::try_from(body_entity_suffixes[0]).ok()?,
                        offset: scope_at(class_452_expanded::BODY_ENTITY_ONE_SUFFIX)?,
                        field: body_entity_fields[0],
                    },
                    parameter_body: Located {
                        value: u64::from(parameter_body_records[0]),
                        offset: scope_at(class_452_expanded::PARAMETER_BODY_ONE_RECORD)?,
                    },
                    auxiliary: Located {
                        value: u64::from(auxiliary_records[0]),
                        offset: scope_at(class_452_expanded::AUXILIARY_BODY_ONE_RECORD)?,
                    },
                },
                DesignLegacyBaseFeatureBody {
                    entity: DesignBaseFeatureEntry {
                        value: u32::try_from(body_entity_suffixes[1]).ok()?,
                        offset: scope_at(class_452_expanded::BODY_ENTITY_TWO_SUFFIX)?,
                        field: body_entity_fields[1],
                    },
                    parameter_body: Located {
                        value: u64::from(parameter_body_records[1]),
                        offset: scope_at(class_452_expanded::PARAMETER_BODY_TWO_RECORD)?,
                    },
                    auxiliary: Located {
                        value: u64::from(auxiliary_records[1]),
                        offset: scope_at(class_452_expanded::AUXILIARY_BODY_TWO_RECORD)?,
                    },
                },
            ],
        },
        scope_reference: u64::from(scope_reference),
        scope_reference_offset: scope_at(class_452_expanded::SCOPE_REFERENCE)?,
        envelope_guid,
        envelope_guid_offset: scope_at(class_452_expanded::ENVELOPE_GUID)?,
        tag_body_based_on_faces_offset: scope_at(
            class_452_expanded::TAG_BODY_BASED_ON_FACES_VALUE,
        )?,
    })
}

fn exact_base_feature_direct_body_based_on_faces(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignBaseFeatureConstruction> {
    if !matches!(
        (scope.class_tag.as_str(), scope.paired_class_tag.as_str()),
        ("365", "262") | ("377", "259")
    ) {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let at = |offset: usize| start.checked_add(offset);
    let scope_at = |offset: usize| scope.byte_offset().checked_add(u64::try_from(offset).ok()?);
    if bytes.get(at(class_377::ZERO_RUN_8)?..at(class_377::BODY_REFERENCE_COUNT_MARKER)?)? != [0; 8]
        || bytes.get(at(class_377::BODY_REFERENCE_COUNT_MARKER)?)
            != Some(&class_377::BODY_REFERENCE_COUNT_MARKER_VALUE)
        || View::u32_le_at(bytes, at(class_377::BODY_REFERENCE_COUNT)?)?
            != class_377::BODY_REFERENCE_COUNT_VALUE
    {
        return None;
    }
    let parameter_body_record =
        marked_record_reference(bytes, at(class_377::PARAMETER_BODY_REFERENCE_MARKER)?)?;
    let body_entity_suffix =
        marked_record_reference(bytes, at(class_377::BODY_ENTITY_REFERENCE_MARKER)?)?;
    if parameter_body_record == 0
        || body_entity_suffix == 0
        || View::u32_le_at(bytes, at(class_377::PARAMETER_BODY_RECORD)?)? != parameter_body_record
        || View::u32_le_at(bytes, at(class_377::BODY_ENTITY_SUFFIX)?)? != body_entity_suffix
        || bytes.get(
            at(class_377::PARAMETER_BODY_REFERENCE_FIELD)?
                ..at(class_377::BODY_ENTITY_REFERENCE_MARKER)?,
        )? != [0; 10]
        || bytes.get(
            at(class_377::BODY_ENTITY_REFERENCE_FIELD)?
                ..at(class_377::TAG_BODY_BASED_ON_FACES_MARKER)?,
        )? != [0; 10]
    {
        return None;
    }
    if !is_body_based_on_faces(bytes, at(class_377::TAG_BODY_BASED_ON_FACES_MARKER)?) {
        return None;
    }
    if bytes.get(at(class_377::PARAMETER_REFERENCE_GROUP_MARKER)?)
        != Some(&class_377::PARAMETER_REFERENCE_GROUP_MARKER_VALUE)
        || View::u32_le_at(bytes, at(class_377::PARAMETER_REFERENCE_GROUP_COUNT)?)?
            != class_377::PARAMETER_REFERENCE_GROUP_COUNT_VALUE
        || marked_record_reference(bytes, at(class_377::PARAMETER_REFERENCE_MARKER)?)?
            != parameter_body_record
        || bytes.get(
            at(class_377::PARAMETER_REFERENCE_FIELD)?
                ..at(class_377::SCOPE_REFERENCE_MEMBER_MARKER)?,
        )? != [0; 7]
        || marked_record_reference(bytes, at(class_377::SCOPE_REFERENCE_MEMBER_MARKER)?)?
            != *scope.reference_members().values().next()?
        || bytes.get(
            at(class_377::SCOPE_REFERENCE_MEMBER_FIELD)?..at(class_377::AUXILIARY_GROUP_MARKER)?,
        )? != [0; 6]
        || bytes.get(at(class_377::AUXILIARY_GROUP_MARKER)?)
            != Some(&class_377::AUXILIARY_GROUP_MARKER_VALUE)
        || bytes.get(
            at(class_377::AUXILIARY_GROUP_ZERO_RUN)?..at(class_377::AUXILIARY_REFERENCE_MARKER)?,
        )? != [0; 3]
    {
        return None;
    }
    let auxiliary_record =
        marked_record_reference(bytes, at(class_377::AUXILIARY_REFERENCE_MARKER)?)?;
    if auxiliary_record == 0
        || bytes.get(
            at(class_377::AUXILIARY_REFERENCE_FIELD)?
                ..at(class_377::ENVELOPE_GUID_CODE_UNIT_COUNT)?,
        )? != [0; 14]
        || View::u32_le_at(bytes, at(class_377::ENVELOPE_GUID_CODE_UNIT_COUNT)?)?
            != class_377::ENVELOPE_GUID_CODE_UNIT_COUNT_VALUE
    {
        return None;
    }
    let (envelope_guid, guid_end) =
        fixed_relaxed_guid_text(bytes, at(class_377::ENVELOPE_GUID_CODE_UNIT_COUNT)?)?;
    if guid_end != at(class_377::ZERO_RUN_3)?
        || bytes.get(at(class_377::ZERO_RUN_3)?..at(class_377::REFERENCE_COUNT)?)? != [0; 3]
    {
        return None;
    }
    exact_base_feature_scope_tail(
        bytes,
        scope,
        start,
        BaseFeatureScopeTailLayout {
            frame_length: class_377::LEN,
            reference_count: class_377::REFERENCE_COUNT,
            generic_scope_reference_marker: class_377::GENERIC_SCOPE_REFERENCE_MARKER,
            generic_scope_reference_record: class_377::GENERIC_SCOPE_REFERENCE_RECORD,
            history_state_id: class_377::HISTORY_STATE_ID,
            kind_length: class_377::KIND_LENGTH,
            kind: class_377::KIND_LENGTH + 4,
            feature_ordinal: class_377::FEATURE_ORDINAL,
            previous_history_state_id: class_377::PREVIOUS_HISTORY_STATE_ID,
        },
    )?;
    Some(DesignBaseFeatureConstruction::BodyBasedOnFaces {
        body: cadmpeg_f3d_native::records::identity::Located {
            value: body_entity_suffix,
            offset: scope_at(class_377::BODY_ENTITY_SUFFIX)?,
        },
        parameter_body_record,
        parameter_body_record_offset: scope_at(class_377::PARAMETER_BODY_RECORD)?,
        auxiliary_record,
        auxiliary_record_offset: scope_at(class_377::AUXILIARY_RECORD)?,
        envelope_guid,
        envelope_guid_offset: scope_at(class_377::ENVELOPE_GUID)?,
        tag_body_based_on_faces_offset: scope_at(class_377::TAG_BODY_BASED_ON_FACES_VALUE)?,
    })
}

use crate::layout::base_feature_body_snapshot_body_entry as snapshot_entry;
use crate::layout::base_feature_body_snapshot_compact_preamble as snapshot_compact_preamble;
use crate::layout::base_feature_body_snapshot_expanded_preamble as snapshot_expanded_preamble;
use crate::layout::base_feature_body_snapshot_guid as snapshot_guid;
use crate::layout::base_feature_body_snapshot_linkage_tail as snapshot_tail;
use crate::layout::base_feature_body_snapshot_prefix as snapshot;
use crate::layout::base_feature_body_snapshot_scope_prefix as snapshot_scope;
use crate::layout::base_feature_compact_repeated_body_entry as compact_entry;
use crate::layout::base_feature_compact_result_body_count as compact_count;
use crate::layout::base_feature_legacy_444_zero_body as legacy_444_zero_body;
use crate::layout::base_feature_legacy_zero_body as legacy_zero_body;
use crate::layout::base_feature_null_reference_count as null_count;
use crate::layout::base_feature_property_zero_body as property_zero_body;
use crate::layout::base_feature_result_body_entry as result_body_entry;
use crate::layout::base_feature_result_body_prefix as result_body;
use crate::layout::base_feature_suffix_result_body as suffix_layout;
use crate::layout::base_feature_typed_reference_zero_body as typed_zero_body;
use crate::layout::base_feature_wide_shifted_zero_body as shifted_zero_body;
use crate::layout::base_feature_wide_zero_body as wide_zero_body;
use crate::layout::timeline_owned_paste_source_pairs as paste_pairs;
use crate::layout::timeline_paste_name_prefix as name_prefix;
use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureResults;
use cadmpeg_f3d_native::records::feature::scope;

fn read_base_feature_entry_at(
    bytes: &[u8],
    cursor: &mut usize,
) -> Option<DesignBaseFeatureEntry<u64>> {
    let at = *cursor;
    if bytes.get(at) != Some(&1) {
        return None;
    }
    let entry = DesignBaseFeatureEntry {
        value: View::u64_le_at(bytes, at.checked_add(result_body_entry::REFERENCE_VALUE)?)?,
        offset: u64::try_from(at.checked_add(result_body_entry::REFERENCE_VALUE)?).ok()?,
        field: local_reference_field(bytes.get(
            at.checked_add(result_body_entry::REFERENCE_FIELD)?
                ..at.checked_add(result_body_entry::LEN)?,
        )?)?,
    };
    *cursor = at.checked_add(result_body_entry::LEN)?;
    Some(entry)
}

fn marked_null_reference_flag(bytes: &[u8], at: usize) -> Option<bool> {
    if bytes.get(at.checked_add(null_count::NULL_REFERENCE_MARKER)?) != Some(&1)
        || bytes.get(
            at.checked_add(null_count::NULL_REFERENCE)?
                ..at.checked_add(null_count::NULL_REFERENCE_FLAG)?,
        ) != Some(&[0; 8])
        || bytes.get(at.checked_add(null_count::NULL_REFERENCE_TERMINAL)?) != Some(&0)
    {
        return None;
    }
    match bytes.get(at.checked_add(null_count::NULL_REFERENCE_FLAG)?)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UnclassedResultBodyCount {
    /// `u8 1`, six zero bytes, u32 count: the passive references repeat.
    Passive,
    /// `u8 1`, four zero bytes, `u8 1`, a zero byte, u32 count: the passive
    /// references repeat, and the flag of the null reference is set.
    FlaggedPassive,
    /// `u8 1`, five zero bytes, `u8 1`, u32 count: the body suffixes repeat.
    BodySuffix,
}

fn unclassed_result_body_count(
    bytes: &[u8],
    count_field: usize,
    body_count: usize,
) -> Option<UnclassedResultBodyCount> {
    if bytes.get(count_field.checked_add(compact_count::COUNT_MARKER)?) != Some(&1)
        || bytes.get(
            count_field.checked_add(compact_count::ZERO_RUN_4)?
                ..count_field.checked_add(compact_count::NULL_REFERENCE_FLAG)?,
        ) != Some(&[0; 4])
        || usize::try_from(View::u32_le_at(
            bytes,
            count_field.checked_add(compact_count::BODY_COUNT)?,
        )?)
        .ok()?
            != body_count
    {
        return None;
    }
    let flag = bytes.get(count_field.checked_add(compact_count::NULL_REFERENCE_FLAG)?)?;
    let repeat = bytes.get(count_field.checked_add(compact_count::REPEAT_MARKER)?)?;
    match (flag, repeat) {
        (0, 0) => Some(UnclassedResultBodyCount::Passive),
        (1, 0) => Some(UnclassedResultBodyCount::FlaggedPassive),
        (0, 1) => Some(UnclassedResultBodyCount::BodySuffix),
        _ => None,
    }
}

const TYPED_ZERO_BODY_GUID_COUNT_BEFORE_KIND: usize = 142;
const ZERO_BODY_SHORT_TAIL_KIND_OFFSET: u64 = 157;
const SHORT_TAIL_PREVIOUS_STATE: u64 = 30;
const ZERO_BODY_LENGTH: u64 = 234;
const ENGLISH_KIND_LENGTH: u64 = 24;

fn kind_length(bytes: &[u8], scope: &DesignParameterScope) -> u64 {
    usize::try_from(scope.kind_offset())
        .ok()
        .and_then(|offset| View::u32_le_at(bytes, offset.checked_sub(4)?))
        .and_then(|units| u64::from(units).checked_mul(2))
        .filter(|length| {
            scope.kind_offset().checked_add(*length) == Some(scope.feature_ordinal_offset())
        })
        .unwrap_or(ENGLISH_KIND_LENGTH)
}

fn length_without_kind(bytes: &[u8], scope: &DesignParameterScope) -> Option<u64> {
    scope.frame_length().checked_sub(kind_length(bytes, scope))
}

/// Whether the previous history-state identity of `scope` is at its place in
/// a 76-byte scope tail.
fn has_short_tail(bytes: &[u8], scope: &DesignParameterScope) -> bool {
    scope.previous_history_state_id_offset()
        == kind_length(bytes, scope)
            .checked_add(SHORT_TAIL_PREVIOUS_STATE)
            .and_then(|offset| scope.kind_offset().checked_add(offset))
}

/// A Base Feature without result bodies, whose shared-metadata reference to
/// `metadata_record` is at `record_at` and ends with the bytes of `field`.
fn zero_body_construction(
    bytes: &[u8],
    metadata_record: u32,
    record_at: usize,
    field: std::ops::Range<usize>,
) -> Option<DesignBaseFeatureConstruction> {
    Some(DesignBaseFeatureConstruction::ResultBodies {
        null_reference_flag_offset: None,
        repeats_body_suffixes: false,
        bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
        metadata_record,
        metadata_record_offset: u64::try_from(record_at).ok()?,
        metadata_field: bytes.get(field)?.to_vec().into(),
    })
}

/// The typed-reference zero-body form: the class-409 zero-body prefix with a
/// 51-byte typed shared-metadata reference, then zero bytes up to the null
/// GUID length field.
fn exact_typed_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    let at = |offset: usize| start.checked_add(offset);
    let reference_at = at(typed_zero_body::SHARED_METADATA_MARKER)?;
    let metadata_record =
        cadmpeg_f3d_native::bytes::typed_local_reference_target(bytes, reference_at)?;
    let reference_end = at(typed_zero_body::LEN)?;
    let guid_count_at = usize::try_from(scope.kind_offset())
        .ok()?
        .checked_sub(TYPED_ZERO_BODY_GUID_COUNT_BEFORE_KIND)?;
    if bytes.get(at(typed_zero_body::ZERO_RUN_9)?..at(typed_zero_body::ZERO_BODY_MARKER)?)?
        != [0; 9]
        || bytes.get(at(typed_zero_body::ZERO_BODY_MARKER)?) != Some(&1)
        || bytes.get(at(typed_zero_body::ZERO_RUN_11)?..reference_at)? != [0; 11]
        || !scope
            .reference_members()
            .values()
            .copied()
            .eq([metadata_record])
        || guid_count_at < reference_end
        || !zeros_in(bytes, reference_end..guid_count_at)
    {
        return None;
    }
    zero_body_construction(
        bytes,
        metadata_record,
        at(typed_zero_body::SHARED_METADATA_RECORD)?,
        at(typed_zero_body::SHARED_METADATA_FIELD)?..reference_end,
    )
}

pub(crate) const PASTE_BODIES_TYPE_GUID: &str = "BA3059E4-4B23-4D02-9D18-E7BB95C991F3";
pub(crate) const BODY_TO_COMPONENT_TYPE_GUID: &str = "56225BC7-69B7-446A-9AEA-6AA25BC7806E";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TimelineBodyOwner {
    record: u32,
    body_count: usize,
    groups_at: usize,
    reference_offset: u64,
    paired: bool,
    pastes: bool,
    keeps_sources: bool,
    tail: Option<(usize, usize)>,
}

impl TimelineBodyOwner {
    pub(super) fn keeps_sources(&self) -> bool {
        self.keeps_sources
    }

    pub(super) fn pastes(&self) -> bool {
        self.pastes
    }

    /// The scope record of an owner that keeps the sources of its copy.
    pub(super) fn kept_copy(&self) -> Option<u32> {
        self.keeps_sources.then_some(self.record)
    }
}

const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
const GUID_CODE_UNITS: usize = 36;

fn names_null_removal_key(envelope: &[u8], at: usize) -> bool {
    envelope
        .get(at..)
        .and_then(|rest| rest.iter().position(|byte| *byte != 0))
        .and_then(|key_at| {
            cadmpeg_f3d_native::bytes::lp_utf16_bounded(
                envelope,
                at.checked_add(key_at)?,
                GUID_CODE_UNITS..=GUID_CODE_UNITS,
            )
        })
        .is_some_and(|(key, _)| key == NULL_GUID)
}

fn owner_timeline_name(
    bytes: &[u8],
    (at, frame_end): (usize, usize),
) -> Option<cadmpeg_f3d_native::records::feature::base_feature::DesignTimelineName> {
    let bytes = bytes.get(..frame_end)?;
    sole((at..frame_end).filter_map(|key_at| {
        let (_, after_key) = cadmpeg_f3d_native::bytes::lp_utf16_bounded_view(
            bytes,
            key_at,
            GUID_CODE_UNITS..=GUID_CODE_UNITS,
            Utf16Controls::Allow,
        )?;
        name_after_key(bytes, after_key)
    }))
}

/// The kind and family-local ordinal that a timeline object stores after its
/// removal key: three zero bytes, a u32 reference count, that many
/// same-segment references, u32 `0xffffffff`, the LP-UTF16 kind, the u32
/// ordinal, and a custom label.
fn name_after_key(
    bytes: &[u8],
    after_key: usize,
) -> Option<cadmpeg_f3d_native::records::feature::base_feature::DesignTimelineName> {
    if bytes.get(
        after_key.checked_add(name_prefix::ZERO_RUN_3)?
            ..after_key.checked_add(name_prefix::REFERENCE_COUNT)?,
    )? != [0; 3]
    {
        return None;
    }
    let mut cursor = after_key.checked_add(name_prefix::LEN)?;
    let references = cadmpeg_core::decode::bounded_len(
        u64::from(View::u32_le_at(
            bytes,
            after_key.checked_add(name_prefix::REFERENCE_COUNT)?,
        )?),
        1,
        bytes.len().checked_sub(cursor)?,
    )?;
    for _ in 0..references {
        cadmpeg_f3d_native::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    }
    if View::u32_le_at(bytes, cursor)? != u32::MAX {
        return None;
    }
    let kind_at = cursor.checked_add(4)?;
    let (kind, after_kind) = cadmpeg_f3d_native::bytes::lp_utf16_bounded(bytes, kind_at, 1..=64)?;
    let ordinal = View::u32_le_at(bytes, after_kind)?;
    Some(
        cadmpeg_f3d_native::records::feature::base_feature::DesignTimelineName {
            kind: Located {
                value: kind,
                offset: u64::try_from(kind_at).ok()?,
            },
            ordinal: Located {
                value: ordinal,
                offset: u64::try_from(after_kind).ok()?,
            },
            label: tail_label(bytes, after_kind).and_then(|(value, end)| {
                let units = value.encode_utf16().count();
                let label_at = after_kind
                    .checked_add(end)?
                    .checked_sub(2_usize.checked_mul(units)?)?;
                Some(Located {
                    offset: u64::try_from(label_at).ok()?,
                    value,
                })
            }),
        },
    )
}

pub(super) fn timeline_body_owners<'a>(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    types: impl Iterator<Item = &'a cadmpeg_f3d_native::records::entity_header::SegmentType>,
) -> HashMap<u32, Vec<TimelineBodyOwner>> {
    let mut owners = HashMap::<u32, Vec<TimelineBodyOwner>>::new();
    for (entity, row) in crate::metastream::sole_types(types.map(|row| &**row)) {
        let pastes = row.is_type(PASTE_BODIES_TYPE_GUID);
        if !pastes && !row.is_type(BODY_TO_COMPONENT_TYPE_GUID) {
            continue;
        }
        let Some((scope, owner)) = u32::try_from(entity)
            .ok()
            .and_then(|record| parse_timeline_body_owner(bytes, records, record, pastes))
        else {
            continue;
        };
        owners.entry(scope).or_default().push(owner);
    }
    for named in owners.values_mut() {
        named.sort_by_key(|owner| owner.record);
    }
    owners
}

fn parse_timeline_body_owner(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    record: u32,
    pastes: bool,
) -> Option<(u32, TimelineBodyOwner)> {
    let offsets = records.offsets(record);
    let start = *offsets.first()?;
    let end = start
        .checked_add(1)
        .and_then(|after| records.first_at_or_after(after, record));
    let bytes = match end {
        Some(end) => bytes.get(..end)?,
        None => bytes,
    };
    let count_at = empty_prologue_end(bytes, start)?;
    let body_count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    if body_count == 0 {
        return None;
    }
    let groups_at = count_at.checked_add(4)?;
    let mut cursor = groups_at;
    for _ in 0..body_count {
        cadmpeg_f3d_native::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    }
    let reference_offset = u64::try_from(cursor.checked_add(1)?).ok()?;
    let (scope, _) = cadmpeg_f3d_native::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    let keeps_sources = pastes && end.is_some() && names_null_removal_key(bytes, cursor);
    Some((
        u32::try_from(scope).ok()?,
        TimelineBodyOwner {
            record,
            body_count,
            groups_at,
            reference_offset,
            paired: end.is_some(),
            pastes,
            keeps_sources,
            tail: end.map(|end| (cursor, end)),
        },
    ))
}

fn paste_source_pairs(bytes: &[u8], at: usize, body_count: usize) -> Option<Vec<PasteGuidPair>> {
    if bytes.get(at.checked_add(paste_pairs::MARKER)?) != Some(&1)
        || bytes.get(
            at.checked_add(paste_pairs::ZERO_RUN_4)?..at.checked_add(paste_pairs::PAIR_COUNT)?,
        )? != [0; 4]
        || usize::try_from(View::u32_le_at(
            bytes,
            at.checked_add(paste_pairs::PAIR_COUNT)?,
        )?)
        .ok()?
            != body_count
    {
        return None;
    }
    let mut cursor = at.checked_add(paste_pairs::LEN)?;
    let mut guid = || {
        let (guid, after) = cadmpeg_f3d_native::bytes::lp_utf16_bounded(
            bytes,
            cursor,
            GUID_CODE_UNITS..=GUID_CODE_UNITS,
        )
        .filter(|(guid, _)| cadmpeg_f3d_native::bytes::is_guid_prefix(guid))?;
        let code_units =
            u64::try_from(after.checked_sub(2_usize.checked_mul(GUID_CODE_UNITS)?)?).ok()?;
        cursor = after;
        Some((guid, code_units))
    };
    (0..body_count)
        .map(|_| {
            let (source, source_offset) = guid()?;
            let (copy, _) = guid()?;
            Some(PasteGuidPair {
                source,
                source_offset,
                copy,
            })
        })
        .collect()
}

struct PasteGuidPair {
    source: String,
    source_offset: u64,
    copy: String,
}

/// The body that a browser node names, and the scope that created the node.
pub(super) struct PlacedBody {
    pub(super) body: u64,
    pub(super) scope: u64,
}

/// The browser nodes of a stream that name the scope that created them, by
/// record index.
pub(super) fn placed_bodies<'a>(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    types: impl Iterator<Item = &'a cadmpeg_f3d_native::records::entity_header::SegmentType>,
) -> HashMap<u64, PlacedBody> {
    use crate::layout::combine_body_node_prefix as node_prefix;
    crate::metastream::sole_types(types.map(|row| &**row))
        .into_iter()
        .filter(|(_, row)| {
            row.is_type(cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID)
        })
        .filter_map(|(entity, _)| {
            let start = records.sole_start(bytes, u32::try_from(entity).ok()?)?;
            let node = crate::design::decode::presentation::parse_browser_node_from_guid(
                bytes,
                start.checked_add(node_prefix::GUID_CODE_UNIT_COUNT)?,
            )?;
            let placed = PlacedBody {
                body: node.entity_suffix,
                scope: node.creating_scope?,
            };
            Some((entity, placed))
        })
        .collect()
}

#[derive(Default)]
pub(super) struct PasteNodes {
    pub(super) placed: HashMap<u64, PlacedBody>,
    pub(super) sources: HashMap<String, Option<u64>>,
    pub(super) copies: HashMap<u64, String>,
    pub(super) groups: HashMap<u64, DesignPasteSource>,
    pub(super) moves: paste_groups::MoveGroups,
}

fn paste_sources(
    pairs: Vec<PasteGuidPair>,
    parameter_bodies: &[DesignBaseFeatureEntry<u64>],
    nodes: &PasteNodes,
) -> Option<Vec<DesignPasteSource>> {
    let mut sources = vec![None; parameter_bodies.len()];
    let single = parameter_bodies.len() == 1;
    for pair in pairs {
        let copy = pair.copy.to_ascii_lowercase();
        let (ordinal, _) = sole(parameter_bodies.iter().enumerate().filter(|(_, body)| {
            single
                || nodes
                    .copies
                    .get(&body.value)
                    .is_some_and(|guid| *guid == copy)
        }))?;
        let source = DesignPasteSource {
            entity_suffix: (*nodes.sources.get(&pair.source.to_ascii_lowercase())?)?,
            node_guid_offset: pair.source_offset,
        };
        if sources.get_mut(ordinal)?.replace(source).is_some() {
            return None;
        }
    }
    sources.into_iter().collect()
}

pub(super) fn timeline_owned_base_feature(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    scope: &DesignParameterScope,
    owners: &[TimelineBodyOwner],
    nodes: &PasteNodes,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    let mut admitted = None;
    for &owner in owners {
        if let Some(construction) =
            exact_timeline_owned_base_feature(ctx, stream, scope, owner, nodes)?
        {
            admitted = Some((owner, construction));
            break;
        }
    }
    let Some((owner, (mut construction, source_losses))) = admitted else {
        return Ok(None);
    };
    if owners.len() > 1 {
        losses.push(F3dLossCode::FeatureTimelineOwnerCompeting.note(format!(
            "{} is named by timeline objects {}; object {}, the lowest record whose owned runs read, owns it.",
            scope.id,
            owners
                .iter()
                .map(|owner| owner.record.to_string())
                .collect::<crate::loss::named_records::NamedRecords>(),
            owner.record
        )));
        if let DesignBaseFeatureConstruction::TimelineOwnedBodies {
            copy_sources,
            moved_bodies,
            ..
        } = &mut construction
        {
            copy_sources.clear();
            moved_bodies.clear();
        }
        if !owner.pastes {
            losses.extend(source_losses);
        }
    } else {
        losses.extend(source_losses);
    }
    if owner.pastes && !owner.paired {
        losses.push(F3dLossCode::FeatureTimelineOwnerUnpaired.note(format!(
            "{} is owned by timeline object {}, which has no same-index paired header; its copy form stays unread.",
            scope.id, owner.record
        )));
    }
    Ok(Some(construction))
}

/// Read the parallel parameter-body and body-entity runs of an owned scope.
/// A paste object's scope also stores a GUID pair per body before its
/// reference table; the source of each copy is read when the paste keeps its
/// sources. Where the pairs do not name the sources, the body groups of the
/// object do. Sources that neither names stay empty and give a loss.
pub(super) fn exact_timeline_owned_base_feature(
    ctx: &DecodeContext<'_>,
    stream: View<'_>,
    scope: &DesignParameterScope,
    owner: TimelineBodyOwner,
    nodes: &PasteNodes,
) -> Result<
    Option<(
        DesignBaseFeatureConstruction,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    )>,
    CodecError,
> {
    let Some(owned_body_runs::OwnedBodyRuns {
        parameter_bodies,
        bodies,
        end,
        typed,
    }) = owned_body_runs::decode(ctx, stream, scope, owner)?
        .or_else(|| owned_body_runs::from_faces(stream, scope, owner, nodes))
    else {
        return Ok(None);
    };
    let mut source_losses = Vec::new();
    if typed {
        source_losses.push(F3dLossCode::FeatureOwnedBodyPairingAssumed.note(format!(
            "{} pairs its typed parameter-body and result-body runs by position",
            scope.id
        )));
    }
    let copy_sources = if owner.keeps_sources {
        copy_sources(
            stream.window(),
            scope,
            owner,
            &parameter_bodies,
            end,
            nodes,
            &mut source_losses,
        )
    } else {
        Vec::new()
    };
    let moved = match owner.tail.filter(|_| owner.pastes && !owner.keeps_sources) {
        None => Vec::new(),
        Some(span) => {
            let bytes = stream.window();
            let entries = moved_bodies::read(bytes, owner, span);
            let grouped = entries
                .is_none()
                .then(|| moved_bodies::read_groups(bytes, owner, span, &nodes.moves))
                .flatten();
            let grouped = grouped.map(|moves| {
                if moves.bodies.len() > 1 {
                    source_losses.push(F3dLossCode::FeatureOwnedBodyPairingAssumed.note(format!(
                        "{} pairs its moved bodies and the sources that its body groups select by position.",
                        scope.id
                    )));
                }
                for (listed, name) in [
                    (moves.joint_origins, "the joint origins"),
                    (moves.joints, "the joints"),
                ] {
                    if listed != 0 {
                        source_losses.push(F3dLossCode::FeatureDesignOperandOmitted.note(format!(
                            "{}: the design operation does not state {name} that move with the bodies ({listed} in timeline object {}, DR-5490).",
                            scope.id, owner.record
                        )));
                    }
                }
                moves.bodies
            });
            entries.or(grouped).unwrap_or_else(|| {
                source_losses.push(F3dLossCode::FeaturePasteSourcesUnresolved.note(format!(
                    "{} belongs to a paste object that keeps no source bodies; the moved bodies and their placement in timeline object {} are unreadable.",
                    scope.id, owner.record
                )));
                Vec::new()
            })
        }
    };
    Ok(Some((
        DesignBaseFeatureConstruction::TimelineOwnedBodies {
            parameter_bodies,
            bodies,
            owner_record: owner.record,
            owner_reference_offset: owner.reference_offset,
            copy_sources,
            owner_timeline_name: owner
                .tail
                .and_then(|tail| owner_timeline_name(stream.window(), tail)),
            moved_bodies: moved,
        },
        source_losses,
    )))
}

fn copy_sources(
    bytes: &[u8],
    scope: &DesignParameterScope,
    owner: TimelineBodyOwner,
    parameter_bodies: &[DesignBaseFeatureEntry<u64>],
    runs_end: usize,
    nodes: &PasteNodes,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<DesignPasteSource> {
    let pairs = usize::try_from(scope.reference_count_offset())
        .ok()
        .and_then(|references| bytes.get(..references))
        .and_then(|bounded| paste_source_pairs(bounded, runs_end, owner.body_count));
    let reason = match pairs {
        None => "its source GUID pairs are missing or unreadable",
        Some(pairs) => match paste_sources(pairs, parameter_bodies, nodes) {
            Some(sources) => return sources,
            None => {
                "a source GUID names no unique browser node, or a copy GUID names no unique copy"
            }
        },
    };
    let Some(sources) = paste_groups::selected_sources(bytes, owner, nodes) else {
        losses.push(F3dLossCode::FeaturePasteSourcesUnresolved.note(format!(
            "{} keeps its pasted copies as stored bodies: {reason}, and its body groups do not select one source body each.",
            scope.id
        )));
        return Vec::new();
    };
    if sources.len() > 1 {
        losses.push(F3dLossCode::FeatureOwnedBodyPairingAssumed.note(format!(
            "{} pairs its copies and the sources that its body groups select by position: {reason}.",
            scope.id
        )));
    }
    sources
}

/// Read the zero-body frame whose shared-metadata reference starts at offset 36.
fn exact_wide_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    let at = |offset: usize| start.checked_add(offset);
    if scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || bytes.get(at(wide_zero_body::ZERO_RUN_9)?..at(wide_zero_body::ZERO_BODY_MARKER)?)?
            != [0; 9]
        || bytes.get(at(wide_zero_body::ZERO_BODY_MARKER)?) != Some(&1)
        || bytes
            .get(at(wide_zero_body::ZERO_RUN_15)?..at(wide_zero_body::SHARED_METADATA_MARKER)?)?
            != [0; 15]
        || bytes.get(at(wide_zero_body::SHARED_METADATA_MARKER)?) != Some(&1)
        || bytes
            .get(at(wide_zero_body::ZERO_PADDING_8)?..at(wide_zero_body::GUID_CODE_UNIT_COUNT)?)?
            != [0; 8]
        || View::u32_le_at(bytes, at(wide_zero_body::GUID_CODE_UNIT_COUNT)?)? != 36
    {
        return None;
    }
    let metadata_record = u32::try_from(View::u64_le_at(
        bytes,
        at(wide_zero_body::SHARED_METADATA_RECORD)?,
    )?)
    .ok()?;
    if !scope
        .reference_members()
        .values()
        .copied()
        .eq([metadata_record])
    {
        return None;
    }
    zero_body_construction(
        bytes,
        metadata_record,
        at(wide_zero_body::SHARED_METADATA_RECORD)?,
        at(wide_zero_body::SHARED_METADATA_FIELD)?..at(wide_zero_body::ZERO_PADDING_8)?,
    )
}

/// Read the zero-body frame with a twelve-byte zero run before its GUID count
/// and no property block.
fn exact_wide_shifted_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    let at = |offset: usize| start.checked_add(offset);
    if bytes.get(at(shifted_zero_body::ZERO_RUN_9)?..at(shifted_zero_body::ZERO_BODY_MARKER)?)?
        != [0; 9]
        || bytes.get(at(shifted_zero_body::ZERO_BODY_MARKER)?) != Some(&1)
        || bytes.get(
            at(shifted_zero_body::PROLOGUE_ZERO_RUN_8)?..at(shifted_zero_body::PROLOGUE_FLAG)?,
        )? != [0; 8]
        || !matches!(
            bytes.get(at(shifted_zero_body::PROLOGUE_FLAG)?),
            Some(0 | 1)
        )
        || bytes.get(
            at(shifted_zero_body::PROLOGUE_ZERO_RUN_6)?
                ..at(shifted_zero_body::SHARED_METADATA_MARKER)?,
        )? != [0; 6]
    {
        return None;
    }
    shifted_zero_body_construction(bytes, scope, start)
}

fn exact_property_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    let at = |offset: usize| start.checked_add(offset);
    if bytes.get(at(property_zero_body::ZERO_RUN_9)?..at(property_zero_body::PROPERTY_BLOCK)?)?
        != [0; 9]
        || !is_body_based_on_faces(bytes, at(property_zero_body::PROPERTY_BLOCK)?)
        || bytes
            .get(at(property_zero_body::ZERO_RUN_4)?..at(property_zero_body::ZERO_BODY_MARKER)?)?
            != [0; 4]
        || bytes.get(at(property_zero_body::ZERO_BODY_MARKER)?) != Some(&1)
        || bytes.get(
            at(property_zero_body::ZERO_RUN_6)?..at(property_zero_body::SHARED_METADATA_MARKER)?,
        )? != [0; 6]
    {
        return None;
    }
    shifted_zero_body_construction(
        bytes,
        scope,
        at(property_zero_body::SHARED_METADATA_MARKER)?
            .checked_sub(shifted_zero_body::SHARED_METADATA_MARKER)?,
    )
}

fn shifted_zero_body_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    base: usize,
) -> Option<DesignBaseFeatureConstruction> {
    let at = |offset: usize| base.checked_add(offset);
    if scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || bytes.get(at(shifted_zero_body::SHARED_METADATA_MARKER)?) != Some(&1)
        || bytes.get(
            at(shifted_zero_body::ZERO_PADDING_12)?..at(shifted_zero_body::GUID_CODE_UNIT_COUNT)?,
        )? != [0; 12]
        || View::u32_le_at(bytes, at(shifted_zero_body::GUID_CODE_UNIT_COUNT)?)? != 36
    {
        return None;
    }
    let metadata_record = u32::try_from(View::u64_le_at(
        bytes,
        at(shifted_zero_body::SHARED_METADATA_RECORD)?,
    )?)
    .ok()?;
    if scope.reference_members().len() != 1
        || !scope
            .reference_members()
            .values()
            .copied()
            .eq([metadata_record])
    {
        return None;
    }
    if bytes.get(at(shifted_zero_body::ZERO_RUN_3)?..at(shifted_zero_body::REFERENCE_COUNT)?)?
        != [0; 3]
        || View::u32_le_at(bytes, at(shifted_zero_body::REFERENCE_COUNT)?)?
            != shifted_zero_body::REFERENCE_COUNT_VALUE
        || bytes.get(at(shifted_zero_body::SCOPE_REFERENCE_MARKER)?)
            != Some(&shifted_zero_body::SCOPE_REFERENCE_MARKER_VALUE)
        || View::u32_le_at(bytes, at(shifted_zero_body::SCOPE_REFERENCE_RECORD)?)?
            != metadata_record
        || bytes.get(
            at(shifted_zero_body::SCOPE_REFERENCE_FIELD)?..at(shifted_zero_body::HISTORY_STATE)?,
        )? != [0; 6]
    {
        return None;
    }
    let history_state = match View::u32_le_at(bytes, at(shifted_zero_body::HISTORY_STATE)?)? {
        u32::MAX => None,
        state => Some(i64::from(state)),
    };
    if history_state != scope.history_state_id() {
        return None;
    }
    let kind_units = View::u32_le_at(bytes, at(shifted_zero_body::KIND_LENGTH)?)?;
    let ordinal_offset = at(shifted_zero_body::KIND_LENGTH)?
        .checked_add(4)?
        .checked_add(usize::try_from(kind_units.checked_mul(2)?).ok()?)?;
    if View::u32_le_at(bytes, ordinal_offset)? != scope.feature_ordinal.get() {
        return None;
    }
    zero_body_construction(
        bytes,
        metadata_record,
        at(shifted_zero_body::SHARED_METADATA_RECORD)?,
        at(shifted_zero_body::SHARED_METADATA_FIELD)?..at(shifted_zero_body::ZERO_PADDING_12)?,
    )
}

pub(crate) fn flagged_base_feature_body_entities(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> Result<std::collections::HashSet<u64>, CodecError> {
    let records = crate::metastream::IndexedRecordOffsets::build(bytes);
    let mut entities = std::collections::HashSet::new();
    for header in super::parameter_scope::parameter_scope_candidate_headers(bytes, &records)? {
        let type_guid = metadata
            .tagged_type(header.class_tag.as_str())
            .map(|(_, row)| row.type_guid.as_str());
        if type_guid
            .and_then(super::parameter_scope::family::from_type_guid)
            .is_some_and(|kind| kind != scope::DesignFeatureKind::BaseFeature)
        {
            continue;
        }
        let Some(scope) = super::parameter_scope::parse_parameter_scope_with_type_guid(
            bytes,
            &records,
            header.record_index,
            &header.class_tag,
            header.byte_offset,
            type_guid,
        )?
        else {
            continue;
        };
        if let Some((construction, true)) = exact_base_feature_construction_flagged(bytes, &scope) {
            entities.extend(construction.body_entity_suffixes());
        }
    }
    Ok(entities)
}

pub(super) fn exact_base_feature_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignBaseFeatureConstruction> {
    exact_base_feature_construction_flagged(bytes, scope).map(|(value, _)| value)
}

pub(in crate::design::decode) fn exact_base_feature_construction_flagged(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<(DesignBaseFeatureConstruction, bool)> {
    use cadmpeg_f3d_native::records::feature::base_feature::{
        DesignBaseFeatureEntry, DesignBaseFeatureResultBody,
    };
    let mut edited = false;
    let edited_flag = &mut edited;
    if scope.kind() != scope::DesignFeatureKind::BaseFeature {
        return None;
    }
    if let Some(snapshot) = exact_base_feature_body_snapshot(bytes, scope) {
        return Some((snapshot, false));
    }
    if let Some(value) = exact_base_feature_legacy_body_based_on_faces(bytes, scope) {
        return Some((value, false));
    }
    if let Some(value) = exact_base_feature_direct_body_based_on_faces(bytes, scope) {
        return Some((value, false));
    }
    (|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let at = |offset: usize| start.checked_add(offset);
        let scope_at = |offset: usize| scope.byte_offset().checked_add(u64::try_from(offset).ok()?);
        if let Some(construction) = exact_typed_zero_body_base_feature(bytes, scope, start) {
            return Some(construction);
        }
        let legacy_290_261 =
            scope.class_tag.as_str() == "290" && scope.paired_class_tag.as_str() == "261";
        let legacy_360_258 =
            scope.class_tag.as_str() == "360" && scope.paired_class_tag.as_str() == "258";
        let legacy_444_263 =
            scope.class_tag.as_str() == "444" && scope.paired_class_tag.as_str() == "263";
        let zero_body_length = length_without_kind(bytes, scope)?;
        let short_zero_body = zero_body_length.checked_add(1) == Some(ZERO_BODY_LENGTH);
        if !legacy_444_263 && (short_zero_body || zero_body_length == ZERO_BODY_LENGTH) {
            if scope.byte_offset().checked_add(scope.frame_length())
                != Some(scope.paired_byte_offset())
                || (short_zero_body
                    && (scope.kind_offset().checked_sub(scope.byte_offset())
                        != Some(ZERO_BODY_SHORT_TAIL_KIND_OFFSET)
                        || !has_short_tail(bytes, scope)))
            {
                return None;
            }
            let metadata_record = u32::try_from(View::u64_le_at(
                bytes,
                at(legacy_zero_body::SHARED_METADATA_RECORD)?,
            )?)
            .ok()?;
            if bytes
                .get(at(legacy_zero_body::ZERO_RUN_9)?..at(legacy_zero_body::ZERO_BODY_MARKER)?)?
                != [0; 9]
                || bytes.get(at(legacy_zero_body::ZERO_BODY_MARKER)?) != Some(&1)
                || bytes.get(
                    at(legacy_zero_body::ZERO_RUN_11)?
                        ..at(legacy_zero_body::SHARED_METADATA_MARKER)?,
                )? != [0; 11]
                || bytes.get(at(legacy_zero_body::SHARED_METADATA_MARKER)?) != Some(&1)
                || !scope
                    .reference_members()
                    .values()
                    .copied()
                    .eq([metadata_record])
            {
                return None;
            }
            let uuid_offset = usize::try_from(scope.kind_offset())
                .ok()?
                .checked_sub(102)?;
            if uuid_offset < at(legacy_zero_body::ZERO_PADDING_8)? {
                return None;
            }
            if !zeros_in(bytes, at(legacy_zero_body::ZERO_PADDING_8)?..uuid_offset) {
                return None;
            }
            return zero_body_construction(
                bytes,
                metadata_record,
                at(legacy_zero_body::SHARED_METADATA_RECORD)?,
                at(legacy_zero_body::SHARED_METADATA_FIELD)?..at(legacy_zero_body::ZERO_PADDING_8)?,
            );
        }
        if let Some(construction) = exact_wide_zero_body_base_feature(bytes, scope, start) {
            return Some(construction);
        }
        if let Some(construction) = exact_wide_shifted_zero_body_base_feature(bytes, scope, start) {
            return Some(construction);
        }
        if let Some(construction) = exact_property_zero_body_base_feature(bytes, scope, start) {
            return Some(construction);
        }
        if legacy_444_263 && matches!(scope.frame_length(), 257 | 258) {
            if scope.byte_offset().checked_add(scope.frame_length())
                != Some(scope.paired_byte_offset())
                || scope.reference_members().len() != 1
                || scope.reference_count_offset()
                    != scope_at(legacy_444_zero_body::REFERENCE_COUNT)?
                || !scope
                    .reference_members()
                    .offsets()
                    .copied()
                    .eq([scope_at(legacy_444_zero_body::SCOPE_REFERENCE_RECORD)?])
                || scope.kind_offset() != scope_at(legacy_444_zero_body::KIND_LENGTH + 4)?
            {
                return None;
            }
            let metadata_record = u32::try_from(View::u64_le_at(
                bytes,
                at(legacy_444_zero_body::SHARED_METADATA_RECORD)?,
            )?)
            .ok()?;
            let guid_end = fixed_guid_end(bytes, at(legacy_444_zero_body::GUID_CODE_UNIT_COUNT)?)?;
            if bytes.get(
                at(legacy_444_zero_body::ZERO_RUN_9)?..at(legacy_444_zero_body::ZERO_BODY_MARKER)?,
            )? != [0; 9]
                || bytes.get(at(legacy_444_zero_body::ZERO_BODY_MARKER)?)
                    != Some(&legacy_444_zero_body::ZERO_BODY_MARKER_VALUE)
                || bytes.get(
                    at(legacy_444_zero_body::ZERO_RUN_11)?
                        ..at(legacy_444_zero_body::SHARED_METADATA_MARKER)?,
                )? != [0; 11]
                || bytes.get(at(legacy_444_zero_body::SHARED_METADATA_MARKER)?)
                    != Some(&legacy_444_zero_body::SHARED_METADATA_MARKER_VALUE)
                || !scope
                    .reference_members()
                    .values()
                    .copied()
                    .eq([metadata_record])
                || bytes.get(
                    at(legacy_444_zero_body::SHARED_METADATA_ZERO_TAIL)?
                        ..at(legacy_444_zero_body::GUID_CODE_UNIT_COUNT)?,
                )? != [0; 14]
                || guid_end != at(legacy_444_zero_body::ZERO_RUN_3)?
                || bytes.get(
                    at(legacy_444_zero_body::ZERO_RUN_3)?
                        ..at(legacy_444_zero_body::REFERENCE_COUNT)?,
                )? != [0; 3]
                || View::u32_le_at(bytes, at(legacy_444_zero_body::REFERENCE_COUNT)?)?
                    != legacy_444_zero_body::REFERENCE_COUNT_VALUE
                || bytes.get(at(legacy_444_zero_body::SCOPE_REFERENCE_MARKER)?)
                    != Some(&legacy_444_zero_body::SCOPE_REFERENCE_MARKER_VALUE)
                || View::u32_le_at(bytes, at(legacy_444_zero_body::SCOPE_REFERENCE_RECORD)?)?
                    != metadata_record
                || bytes.get(
                    at(legacy_444_zero_body::SCOPE_REFERENCE_FIELD)?
                        ..at(legacy_444_zero_body::HISTORY_STATE_ID)?,
                )? != [0; 6]
                || View::u32_le_at(bytes, at(legacy_444_zero_body::KIND_LENGTH)?)?
                    != legacy_444_zero_body::KIND_LENGTH_VALUE
            {
                return None;
            }
            return zero_body_construction(
                bytes,
                metadata_record,
                at(legacy_444_zero_body::SHARED_METADATA_RECORD)?,
                at(legacy_444_zero_body::SHARED_METADATA_ZERO_TAIL)?
                    ..at(legacy_444_zero_body::GUID_CODE_UNIT_COUNT)?,
            );
        }
        if bytes.get(at(result_body::ZERO_RUN_8)?..at(result_body::BODY_COUNT_MARKER)?)? != [0; 8]
            || bytes.get(at(result_body::BODY_COUNT_MARKER)?) != Some(&1)
        {
            return None;
        }
        let combined_count = usize::try_from(View::u32_le_at(
            bytes,
            at(result_body::COMBINED_BODY_REFERENCE_COUNT)?,
        )?)
        .ok()?;
        if combined_count > 200_000 || !combined_count.is_multiple_of(2) {
            return None;
        }
        let body_count = combined_count.checked_div(2)?;
        let body_run_length = u64::try_from(body_count.checked_mul(52)?).ok()?;
        let ordinary = matches!(
            scope.kind_offset().checked_sub(scope.byte_offset())?,
            kind if Some(kind) == 169_u64.checked_add(body_run_length)
                || Some(kind) == 165_u64.checked_add(body_run_length)
        );
        if body_count == 0 && !ordinary {
            return None;
        }
        let legacy_290_261 = legacy_290_261 && !ordinary;
        let legacy_360_258 = legacy_360_258 && !ordinary;
        let legacy_444_263 = legacy_444_263 && !ordinary;
        let class_expanded = legacy_290_261
            || legacy_360_258
            || (!ordinary
                && matches!(
                    (scope.class_tag.as_str(), scope.paired_class_tag.as_str()),
                    ("384", "264") | ("409", "262")
                ));
        let class_compact = !ordinary
            && matches!(
                (scope.class_tag.as_str(), scope.paired_class_tag.as_str()),
                ("420", "258") | ("452", "266")
            );
        let count_field = at(result_body::LEN)?.checked_add(
            body_count
                .checked_mul(2)?
                .checked_mul(result_body_entry::LEN)?,
        )?;
        let flagged_null_reference =
            ordinary && marked_null_reference_flag(bytes, count_field) == Some(true);
        let unclassed_count = if body_count == 0
            || class_expanded
            || class_compact
            || legacy_444_263
            || flagged_null_reference
        {
            None
        } else {
            unclassed_result_body_count(bytes, count_field, body_count)
        };
        let flagged_passive = unclassed_count == Some(UnclassedResultBodyCount::FlaggedPassive);
        let expanded = class_expanded
            || flagged_passive
            || unclassed_count == Some(UnclassedResultBodyCount::Passive);
        let compact =
            class_compact || unclassed_count == Some(UnclassedResultBodyCount::BodySuffix);
        let base_length = if legacy_290_261 {
            Some((261_u64, false))
        } else if expanded || compact || legacy_444_263 {
            Some((262_u64, true))
        } else {
            None
        };
        let ordinary_metadata_width = match base_length {
            Some((base_length, short_tail)) => {
                let length = length_without_kind(bytes, scope)?;
                let expected = base_length
                    .checked_sub(ENGLISH_KIND_LENGTH)?
                    .checked_add(body_run_length)?;
                let short = short_tail
                    && length.checked_add(1) == Some(expected)
                    && has_short_tail(bytes, scope);
                if length != expected && !short {
                    return None;
                }
                None
            }
            None => match scope.kind_offset().checked_sub(scope.byte_offset())? {
                kind if Some(kind) == 169_u64.checked_add(body_run_length) => Some(6_usize),
                kind if Some(kind) == 165_u64.checked_add(body_run_length) => Some(2_usize),
                _ => return None,
            },
        };
        let mut cursor = at(result_body::LEN)?;
        let mut entities = Vec::new();
        for _ in 0..body_count {
            entities.push(read_base_feature_entry_at(bytes, &mut cursor)?);
        }
        let mut references = Vec::new();
        let mut null_reference_flag_offset = None;
        for _ in 0..body_count {
            let entry = read_base_feature_entry_at(bytes, &mut cursor)?;
            references.push(DesignBaseFeatureEntry {
                value: u32::try_from(entry.value).ok()?,
                offset: entry.offset,
                field: entry.field,
            });
        }
        if expanded {
            let flag_at = cursor.checked_add(compact_count::NULL_REFERENCE_FLAG)?;
            if flagged_passive {
                null_reference_flag_offset = Some(u64::try_from(flag_at).ok()?);
            }
            if bytes.get(cursor.checked_add(compact_count::COUNT_MARKER)?) != Some(&1)
                || bytes.get(cursor.checked_add(compact_count::ZERO_RUN_4)?..flag_at)
                    != Some(&[0; 4])
                || bytes.get(flag_at) != Some(&u8::from(flagged_passive))
                || bytes.get(cursor.checked_add(compact_count::REPEAT_MARKER)?) != Some(&0)
                || usize::try_from(View::u32_le_at(
                    bytes,
                    cursor.checked_add(compact_count::BODY_COUNT)?,
                )?)
                .ok()?
                    != body_count
            {
                return None;
            }
            cursor = cursor.checked_add(compact_count::LEN)?;
        } else if legacy_444_263 {
            if bytes.get(cursor.checked_add(compact_count::COUNT_MARKER)?) != Some(&1)
                || bytes.get(
                    cursor.checked_add(compact_count::ZERO_RUN_4)?
                        ..cursor.checked_add(compact_count::REPEAT_MARKER)?,
                ) != Some(&[0; 5])
                || bytes.get(cursor.checked_add(compact_count::REPEAT_MARKER)?) != Some(&0)
                || usize::try_from(View::u32_le_at(
                    bytes,
                    cursor.checked_add(compact_count::BODY_COUNT)?,
                )?)
                .ok()?
                    != body_count
            {
                return None;
            }
            cursor = cursor.checked_add(compact_count::LEN)?;
        } else if compact {
            if bytes.get(cursor.checked_add(compact_count::COUNT_MARKER)?) != Some(&1)
                || bytes.get(
                    cursor.checked_add(compact_count::ZERO_RUN_4)?
                        ..cursor.checked_add(compact_count::REPEAT_MARKER)?,
                ) != Some(&[0; 5])
                || bytes.get(cursor.checked_add(compact_count::REPEAT_MARKER)?) != Some(&1)
                || usize::try_from(View::u32_le_at(
                    bytes,
                    cursor.checked_add(compact_count::BODY_COUNT)?,
                )?)
                .ok()?
                    != body_count
            {
                return None;
            }
            cursor = cursor.checked_add(compact_count::LEN)?;
        } else {
            if marked_null_reference_flag(bytes, cursor)? {
                null_reference_flag_offset =
                    Some(u64::try_from(cursor.checked_add(null_count::NULL_REFERENCE_FLAG)?).ok()?);
            }
            if usize::try_from(View::u32_le_at(
                bytes,
                cursor.checked_add(null_count::BODY_COUNT)?,
            )?)
            .ok()?
                != body_count
            {
                return None;
            }
            cursor = cursor.checked_add(null_count::LEN)?;
        }
        let repeated_value = |ordinal: usize| {
            View::u32_le_at(
                bytes,
                cursor
                    .checked_add(ordinal.checked_mul(compact_entry::LEN)?)?
                    .checked_add(compact_entry::BODY_ENTITY_SUFFIX)?,
            )
        };
        let repeats_body_suffixes = ordinary_metadata_width.is_some()
            && !(0..body_count)
                .all(|ordinal| repeated_value(ordinal) == Some(references[ordinal].value))
            && (0..body_count).all(|ordinal| {
                repeated_value(ordinal).map(u64::from) == Some(entities[ordinal].value)
            });
        let mut repeated_reference_fields = Vec::new();
        for ordinal in 0..body_count {
            let expected = if compact || repeats_body_suffixes {
                u32::try_from(entities[ordinal].value).ok()?
            } else {
                references[ordinal].value
            };
            if bytes.get(cursor.checked_add(compact_entry::BODY_MARKER)?) != Some(&1)
                || View::u32_le_at(
                    bytes,
                    cursor.checked_add(compact_entry::BODY_ENTITY_SUFFIX)?,
                )? != expected
            {
                return None;
            }
            repeated_reference_fields.push(
                bytes
                    .get(
                        cursor.checked_add(compact_entry::BODY_FIELD)?
                            ..cursor.checked_add(compact_entry::LEN)?,
                    )?
                    .try_into()
                    .ok()?,
            );
            cursor = cursor.checked_add(compact_entry::LEN)?;
        }
        let result_run_flag = *bytes.get(cursor)?;
        if result_run_flag > u8::from(ordinary_metadata_width.is_some()) {
            return None;
        }
        cursor = cursor.checked_add(1)?;
        if bytes.get(cursor) != Some(&1) {
            return None;
        }
        let metadata_at = cursor.checked_add(1)?;
        let metadata_record = u32::try_from(View::u64_le_at(bytes, metadata_at)?).ok()?;
        let metadata_record_offset = u64::try_from(metadata_at).ok()?;
        let metadata_field_width = ordinary_metadata_width.unwrap_or(2_usize);
        cursor = cursor.checked_add(9)?;
        let metadata_field = take_at(bytes, &mut cursor, metadata_field_width)?.to_vec();
        if usize::try_from(View::u32_le_at(bytes, cursor)?).ok()? != body_count {
            return None;
        }
        cursor = cursor.checked_add(4)?;
        let mut first = None;
        let mut rest = Vec::new();
        for ((entity, reference), field) in entities
            .into_iter()
            .zip(references)
            .zip(repeated_reference_fields)
        {
            if bytes.get(cursor) != Some(&1) {
                return None;
            }
            let result_at = cursor.checked_add(1)?;
            let result = DesignBaseFeatureEntry {
                value: View::u32_le_at(bytes, result_at)?,
                offset: u64::try_from(result_at).ok()?,
                field: bytes
                    .get(cursor.checked_add(5)?..cursor.checked_add(11)?)?
                    .try_into()
                    .ok()?,
            };
            let row = (
                DesignBaseFeatureResultBody {
                    entity,
                    reference,
                    result,
                },
                field,
            );
            if first.is_none() {
                first = Some(row);
            } else {
                rest.push(row);
            }
            cursor = cursor.checked_add(11)?;
        }
        let uuid_offset = usize::try_from(scope.kind_offset())
            .ok()?
            .checked_sub(102)?;
        let admitted = cursor <= uuid_offset && zeros_in(bytes, cursor..uuid_offset);
        let bodies = match first {
            Some(first) => DesignBaseFeatureResults::WithRepeatedFields { first, rest },
            None if scope
                .reference_members()
                .values()
                .copied()
                .eq([metadata_record]) =>
            {
                DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new())
            }
            None => return None,
        };
        *edited_flag = admitted && result_run_flag == 1;
        admitted.then_some(DesignBaseFeatureConstruction::ResultBodies {
            null_reference_flag_offset,
            repeats_body_suffixes,
            bodies,
            metadata_record,
            metadata_record_offset,
            metadata_field: metadata_field.into(),
        })
    })()
    .map(|value| (value, edited))
    .or_else(|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        exact_suffix_result_bodies(bytes, scope, start)
            .map(|value| (value, false))
            .or_else(|| exact_typed_result_bodies(bytes, scope, start))
    })
}

/// Distance from the LP-UTF16 GUID length of the scope tail to its reference
/// count.
const TYPED_RESULT_BODY_GUID_BEFORE_REFERENCE_COUNT: u64 = 79;
const TYPED_RESULT_BODY_KIND_AFTER_REFERENCE_COUNT: u64 = 12 + 51;

fn typed_local_target(bytes: &[u8], at: usize) -> Option<(u64, &str)> {
    use cadmpeg_f3d_native::bytes::{take_reference, TYPED_LOCAL_REFERENCE_LEN};
    let mut next = at;
    let (target, guid) = take_reference(bytes, &mut next)?.into_local()?;
    (next.checked_sub(at)? == TYPED_LOCAL_REFERENCE_LEN).then_some(())?;
    Some((target, guid?))
}

fn inline_body_reference_entry(
    bytes: &[u8],
    cursor: &mut usize,
) -> Option<DesignBaseFeatureEntry<u64>> {
    use cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN;
    let at = *cursor;
    let (target, guid) = typed_local_target(bytes, at)?;
    if !guid.eq_ignore_ascii_case(
        cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID,
    ) {
        return None;
    }
    *cursor = at.checked_add(TYPED_LOCAL_REFERENCE_LEN)?;
    Some(DesignBaseFeatureEntry {
        value: target,
        offset: u64::try_from(at.checked_add(1)?).ok()?,
        field: [0; 6],
    })
}

fn typed_body_run_entry(bytes: &[u8], cursor: &mut usize) -> Option<DesignBaseFeatureEntry<u64>> {
    use crate::layout::timeline_owned_base_feature_typed_body_entry as typed_row;
    const _: () = assert!(typed_row::REFERENCE_VALUE == 1);
    let at = *cursor;
    let mut next = at;
    let entry = inline_body_reference_entry(bytes, &mut next)?;
    let end = at.checked_add(typed_row::LEN)?;
    let field =
        local_reference_field(bytes.get(at.checked_add(typed_row::REFERENCE_FIELD)?..end)?)?;
    *cursor = end;
    Some(DesignBaseFeatureEntry { field, ..entry })
}

/// One 51-byte typed reference without a member: its u32 target, its offset
/// and its type GUID.
fn typed_plain_entry<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
) -> Option<(DesignBaseFeatureEntry<u32>, &'a str)> {
    use cadmpeg_f3d_native::bytes::TYPED_LOCAL_REFERENCE_LEN;
    let at = *cursor;
    let (target, guid) = typed_local_target(bytes, at)?;
    *cursor = at.checked_add(TYPED_LOCAL_REFERENCE_LEN)?;
    Some((
        DesignBaseFeatureEntry {
            value: u32::try_from(target).ok()?,
            offset: u64::try_from(at.checked_add(1)?).ok()?,
            field: [0; 6],
        },
        guid,
    ))
}

const BODY_BASED_ON_FACES_PROPERTY_LENGTH: usize =
    class_377::PARAMETER_REFERENCE_GROUP_MARKER - class_377::TAG_BODY_BASED_ON_FACES_MARKER;

/// The ordinary result-body form whose local references all use the 51-byte
/// inline-typed spelling: `N` body entries and `N` passive-reference entries
/// with members, in either order, the count with its flag, `N` references that
/// repeat the passive run and so tell the two runs apart, the
/// result-run flag, the typed metadata reference, `u32 N`, and `N` typed
/// result references. With one body, a `TagBodyBasedOnFaces` property block
/// and a marked count can take the place of the count with its flag.
fn exact_typed_result_bodies(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<(DesignBaseFeatureConstruction, bool)> {
    use cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureResultBody;
    let at = |offset: usize| start.checked_add(offset);
    if scope.kind() != scope::DesignFeatureKind::BaseFeature
        || scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || scope
            .kind_offset()
            .checked_sub(scope.reference_count_offset())
            != Some(TYPED_RESULT_BODY_KIND_AFTER_REFERENCE_COUNT)
        || bytes.get(at(result_body::ZERO_RUN_8)?..at(result_body::BODY_COUNT_MARKER)?)? != [0; 8]
        || bytes.get(at(result_body::BODY_COUNT_MARKER)?) != Some(&1)
    {
        return None;
    }
    let combined = usize::try_from(View::u32_le_at(
        bytes,
        at(result_body::COMBINED_BODY_REFERENCE_COUNT)?,
    )?)
    .ok()?;
    if combined == 0 || combined > 200_000 || !combined.is_multiple_of(2) {
        return None;
    }
    let body_count = combined.checked_div(2)?;
    let mut cursor = at(result_body::LEN)?;
    let mut first_run = Vec::new();
    for _ in 0..body_count {
        first_run.push(typed_body_run_entry(bytes, &mut cursor)?);
    }
    let mut second_run = Vec::new();
    for _ in 0..body_count {
        second_run.push(typed_body_run_entry(bytes, &mut cursor)?);
    }
    let property_offset = if is_body_based_on_faces(bytes, cursor) {
        Some(
            cursor
                .checked_add(class_377::TAG_BODY_BASED_ON_FACES_VALUE)?
                .checked_sub(class_377::TAG_BODY_BASED_ON_FACES_MARKER)?,
        )
    } else {
        None
    };
    let mut null_reference_flag_offset = None;
    if property_offset.is_some() {
        cursor = cursor.checked_add(BODY_BASED_ON_FACES_PROPERTY_LENGTH)?;
        if body_count != 1
            || bytes.get(cursor) != Some(&class_377::PARAMETER_REFERENCE_GROUP_MARKER_VALUE)
            || View::u32_le_at(bytes, cursor.checked_add(1)?)?
                != class_377::PARAMETER_REFERENCE_GROUP_COUNT_VALUE
        {
            return None;
        }
        cursor = cursor.checked_add(
            class_377::PARAMETER_REFERENCE_MARKER - class_377::PARAMETER_REFERENCE_GROUP_MARKER,
        )?;
    } else {
        if bytes.get(cursor.checked_add(compact_count::COUNT_MARKER)?) != Some(&1)
            || bytes.get(
                cursor.checked_add(compact_count::ZERO_RUN_4)?
                    ..cursor.checked_add(compact_count::REPEAT_MARKER)?,
            )? != [0; 5]
            || usize::try_from(View::u32_le_at(
                bytes,
                cursor.checked_add(compact_count::BODY_COUNT)?,
            )?)
            .ok()?
                != body_count
        {
            return None;
        }
        match bytes.get(cursor.checked_add(compact_count::REPEAT_MARKER)?)? {
            0 => {}
            1 => {
                null_reference_flag_offset =
                    Some(u64::try_from(cursor.checked_add(compact_count::REPEAT_MARKER)?).ok()?);
            }
            _ => return None,
        }
        cursor = cursor.checked_add(compact_count::LEN)?;
    }
    let mut repeated_run = Vec::new();
    for _ in 0..body_count {
        let (repeated, guid) = typed_plain_entry(bytes, &mut cursor)?;
        if !guid.eq_ignore_ascii_case(
            cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID,
        ) {
            return None;
        }
        repeated_run.push(repeated);
    }
    let is_repeated = |run: &[DesignBaseFeatureEntry<u64>]| {
        run.iter()
            .map(|entry| entry.value)
            .eq(repeated_run.iter().map(|entry| u64::from(entry.value)))
    };
    let (entities, passive) = if is_repeated(&second_run) {
        (first_run, second_run)
    } else if is_repeated(&first_run) {
        (second_run, first_run)
    } else {
        return None;
    };
    let references = passive
        .into_iter()
        .map(|entry| {
            Some(DesignBaseFeatureEntry {
                value: u32::try_from(entry.value).ok()?,
                offset: entry.offset,
                field: entry.field,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let result_run_flag = *bytes.get(cursor)?;
    if result_run_flag > 1 {
        return None;
    }
    cursor = cursor.checked_add(1)?;
    let metadata_at = cursor;
    let (metadata, _) = typed_plain_entry(bytes, &mut cursor)?;
    if !scope
        .reference_members()
        .values()
        .copied()
        .eq([metadata.value])
    {
        return None;
    }
    let metadata_field = bytes.get(metadata_at.checked_add(49)?..cursor)?.to_vec();
    if usize::try_from(View::u32_le_at(bytes, cursor)?).ok()? != body_count {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    let mut rows = Vec::new();
    for ((entity, reference), repeated) in entities.into_iter().zip(references).zip(repeated_run) {
        let (result, _) = typed_plain_entry(bytes, &mut cursor)?;
        rows.push((
            DesignBaseFeatureResultBody {
                entity,
                reference,
                result,
            },
            repeated.field,
        ));
    }
    let uuid_offset = usize::try_from(
        scope
            .reference_count_offset()
            .checked_sub(TYPED_RESULT_BODY_GUID_BEFORE_REFERENCE_COUNT)?,
    )
    .ok()?;
    if !zeros_in(bytes, cursor..uuid_offset) {
        return None;
    }
    let mut rows = rows.into_iter();
    let first = rows.next()?;
    if let Some(property_offset) = property_offset {
        let (envelope_guid, _) = fixed_relaxed_guid_text(bytes, uuid_offset)?;
        let (row, _) = first;
        return Some((
            DesignBaseFeatureConstruction::BodyBasedOnFaces {
                body: Located {
                    value: u32::try_from(row.entity.value).ok()?,
                    offset: row.entity.offset,
                },
                parameter_body_record: row.reference.value,
                parameter_body_record_offset: row.reference.offset,
                auxiliary_record: row.result.value,
                auxiliary_record_offset: row.result.offset,
                envelope_guid,
                envelope_guid_offset: u64::try_from(uuid_offset.checked_add(4)?).ok()?,
                tag_body_based_on_faces_offset: u64::try_from(property_offset).ok()?,
            },
            result_run_flag == 1,
        ));
    }
    Some((
        DesignBaseFeatureConstruction::ResultBodies {
            null_reference_flag_offset,
            repeats_body_suffixes: false,
            bodies: DesignBaseFeatureResults::WithRepeatedFields {
                first,
                rest: rows.collect(),
            },
            metadata_record: metadata.value,
            metadata_record_offset: metadata.offset,
            metadata_field: metadata_field.into(),
        },
        result_run_flag == 1,
    ))
}

const SUFFIX_RESULT_BODY_KIND_STRIDE: usize = 37;
const SUFFIX_RESULT_BODY_KIND_BASE: usize = 169;
const SUFFIX_RESULT_BODY_TAIL_END_BEFORE_KIND: usize = 102;

/// The suffix result-body form: u32 `N` at offset 20, `N` body entries, the
/// marked null reference, u32 `N`, the repeated body suffixes, one zero byte,
/// the metadata record with a six-byte field, u32 `N`, and `N` result entries.
fn exact_suffix_result_bodies(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    let at = |offset: usize| start.checked_add(offset);
    if scope.kind() != scope::DesignFeatureKind::BaseFeature
        || bytes.get(at(suffix_layout::ZERO_RUN_8)?..at(suffix_layout::BODY_COUNT_MARKER)?)?
            != [0; 8]
        || bytes.get(at(suffix_layout::BODY_COUNT_MARKER)?) != Some(&1)
    {
        return None;
    }
    let body_count =
        usize::try_from(View::u32_le_at(bytes, at(suffix_layout::BODY_COUNT)?)?).ok()?;
    let kind_offset =
        usize::try_from(scope.kind_offset().checked_sub(scope.byte_offset())?).ok()?;
    if body_count == 0
        || kind_offset
            != SUFFIX_RESULT_BODY_KIND_BASE
                .checked_add(body_count.checked_mul(SUFFIX_RESULT_BODY_KIND_STRIDE)?)?
    {
        return None;
    }
    let mut cursor = at(suffix_layout::BODY_MARKER)?;
    let mut bodies = Vec::new();
    for _ in 0..body_count {
        bodies.push(read_base_feature_entry_at(bytes, &mut cursor)?);
    }
    let flagged = marked_null_reference_flag(bytes, cursor)?;
    let null_reference_flag_offset = if flagged {
        Some(u64::try_from(cursor.checked_add(null_count::NULL_REFERENCE_FLAG)?).ok()?)
    } else {
        None
    };
    if usize::try_from(View::u32_le_at(
        bytes,
        cursor.checked_add(null_count::BODY_COUNT)?,
    )?)
    .ok()?
        != body_count
    {
        return None;
    }
    cursor = cursor.checked_add(null_count::LEN)?;
    let mut repeated_fields = Vec::new();
    for body in &bodies {
        if body.value == 0
            || bytes.get(cursor.checked_add(compact_entry::BODY_MARKER)?) != Some(&1)
            || u64::from(View::u32_le_at(
                bytes,
                cursor.checked_add(compact_entry::BODY_ENTITY_SUFFIX)?,
            )?) != body.value
        {
            return None;
        }
        let field: [u8; 6] = bytes
            .get(
                cursor.checked_add(compact_entry::BODY_FIELD)?
                    ..cursor.checked_add(compact_entry::LEN)?,
            )?
            .try_into()
            .ok()?;
        repeated_fields.push(field.into());
        cursor = cursor.checked_add(compact_entry::LEN)?;
    }
    if bytes.get(cursor) != Some(&0) || bytes.get(cursor.checked_add(1)?) != Some(&1) {
        return None;
    }
    cursor = cursor.checked_add(1)?;
    let metadata_at = cursor.checked_add(1)?;
    let metadata_record = u32::try_from(View::u64_le_at(bytes, metadata_at)?).ok()?;
    let metadata_record_offset = u64::try_from(metadata_at).ok()?;
    let metadata_field = bytes
        .get(cursor.checked_add(9)?..cursor.checked_add(15)?)?
        .to_vec();
    cursor = cursor.checked_add(15)?;
    if usize::try_from(View::u32_le_at(bytes, cursor)?).ok()? != body_count {
        return None;
    }
    cursor = cursor.checked_add(4)?;
    let mut results = Vec::new();
    for _ in 0..body_count {
        if bytes.get(cursor) != Some(&1) {
            return None;
        }
        let result_at = cursor.checked_add(1)?;
        results.push(DesignBaseFeatureEntry {
            value: View::u32_le_at(bytes, result_at)?,
            offset: u64::try_from(result_at).ok()?,
            field: bytes
                .get(cursor.checked_add(5)?..cursor.checked_add(11)?)?
                .try_into()
                .ok()?,
        });
        cursor = cursor.checked_add(11)?;
    }
    let tail_end = start
        .checked_add(kind_offset)?
        .checked_sub(SUFFIX_RESULT_BODY_TAIL_END_BEFORE_KIND)?;
    if !zeros_in(bytes, cursor..tail_end) {
        return None;
    }
    Some(DesignBaseFeatureConstruction::SuffixResultBodies {
        bodies,
        repeated_fields,
        results,
        metadata_record,
        metadata_record_offset,
        metadata_field: metadata_field.into(),
        null_reference_flag_offset,
    })
}

fn exact_base_feature_body_snapshot(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<DesignBaseFeatureConstruction> {
    const FIXED_FRAME_LENGTH: u64 = 431;
    if scope.class_tag.as_str() != "314"
        || scope.paired_class_tag.as_str() != "259"
        || scope.reference_members().len() != 1
    {
        return None;
    }
    let start = usize::try_from(scope.byte_offset()).ok()?;
    let at = |offset: usize| start.checked_add(offset);
    let body_count = usize::try_from(View::u32_le_at(bytes, at(snapshot::BODY_COUNT)?)?).ok()?;
    let kind_width = scope
        .source_kind_name()
        .encode_utf16()
        .count()
        .checked_mul(2)?;
    let expected_frame_length = FIXED_FRAME_LENGTH
        .checked_add(u64::try_from(body_count.checked_mul(snapshot_entry::LEN)?).ok()?)?
        .checked_add(u64::try_from(kind_width).ok()?)?;
    if !(1..=200_000).contains(&body_count)
        || scope.frame_length() != expected_frame_length
        || bytes.get(at(snapshot::ZERO_RUN_8)?..at(snapshot::BODY_COUNT_MARKER)?)? != [0; 8]
        || bytes.get(at(snapshot::BODY_COUNT_MARKER)?) != Some(&1)
    {
        return None;
    }
    let mut cursor = at(snapshot::LEN)?;
    let mut bodies = Vec::new();
    for _ in 0..body_count {
        if bytes.get(cursor) != Some(&1) {
            return None;
        }
        let body_suffix_at = cursor.checked_add(snapshot_entry::BODY_ENTITY_SUFFIX)?;
        bodies.push(
            cadmpeg_f3d_native::records::feature::base_feature::DesignBaseFeatureEntry {
                value: View::u64_le_at(bytes, body_suffix_at)?,
                offset: u64::try_from(body_suffix_at).ok()?,
                field: local_reference_field(bytes.get(
                    cursor.checked_add(snapshot_entry::BODY_ENTITY_FIELD)?
                        ..cursor.checked_add(snapshot_entry::LEN)?,
                )?)?,
            },
        );
        cursor = cursor.checked_add(snapshot_entry::LEN)?;
    }
    let preamble = bytes.get(cursor..cursor.checked_add(snapshot_expanded_preamble::LEN)?)?;
    let packed_guid_preamble = if preamble == [1, 0, 0, 0, 0, 1, 0, 0, 0] {
        true
    } else if preamble.get(..snapshot_compact_preamble::LEN) == Some(&[1, 0, 0, 0, 1, 0, 0, 0][..])
    {
        false
    } else {
        return None;
    };
    cursor = cursor.checked_add(if packed_guid_preamble {
        snapshot_expanded_preamble::LEN
    } else {
        snapshot_compact_preamble::LEN
    })?;
    let first_guid_offset = cursor.checked_add(snapshot_guid::GUID_UTF16)?;
    let (first_guid, after_first_guid) = fixed_relaxed_guid_text(bytes, cursor)?;
    let second_guid_offset = after_first_guid.checked_add(snapshot_guid::GUID_UTF16)?;
    let (second_guid, after_second_guid) = fixed_relaxed_guid_text(bytes, after_first_guid)?;
    // The nine-byte preamble carries the linkage anchor in the final zero
    // byte of the second GUID's UTF-16 payload. Keep the full GUID for the
    // native record, but anchor the fixed tail at that shared byte.
    let after_guids = if packed_guid_preamble {
        after_second_guid.checked_sub(1)?
    } else {
        after_second_guid
    };
    let tail_at = |offset: usize| after_guids.checked_add(offset);
    if bytes.get(after_guids..tail_at(snapshot_tail::FIRST_BODY_MARKER)?)? != [0, 0, 1, 1, 0, 0, 0]
        || bytes.get(tail_at(snapshot_tail::FIRST_BODY_MARKER)?) != Some(&1)
        || View::u64_le_at(bytes, tail_at(snapshot_tail::FIRST_BODY_ENTITY_SUFFIX)?)?
            != bodies.first()?.value
        || bytes
            .get(tail_at(snapshot_tail::ZERO_RUN_3)?..tail_at(snapshot_tail::LINKAGE_MARKER)?)?
            != [0; 3]
        || bytes.get(tail_at(snapshot_tail::LINKAGE_MARKER)?) != Some(&1)
    {
        return None;
    }
    let linkage_record = u32::try_from(View::u64_le_at(
        bytes,
        tail_at(snapshot_tail::LINKAGE_RECORD)?,
    )?)
    .ok()?;
    if linkage_record != *scope.reference_members().values().next()?
        || bytes
            .get(tail_at(snapshot_tail::ZERO_RUN_6)?..tail_at(snapshot_tail::RELATION_COUNT)?)?
            != [0; 6]
        || View::u32_le_at(bytes, tail_at(snapshot_tail::RELATION_COUNT)?)? != 1
        || bytes.get(tail_at(snapshot_tail::AUXILIARY_MARKER)?) != Some(&1)
    {
        return None;
    }
    let auxiliary_record = u32::try_from(View::u64_le_at(
        bytes,
        tail_at(snapshot_tail::AUXILIARY_RECORD)?,
    )?)
    .ok()?;
    if bytes.get(
        tail_at(snapshot_tail::TRAILING_ZERO_RUN_6)?..tail_at(snapshot_tail::TRAILING_ZERO_RUN_4)?,
    )? != [0; 6]
        || bytes.get(tail_at(snapshot_tail::TRAILING_ZERO_RUN_4)?..tail_at(snapshot_tail::LEN)?)?
            != [0; 4]
    {
        return None;
    }
    let third_guid_at = tail_at(snapshot_tail::LEN)?;
    let third_guid_offset = third_guid_at.checked_add(snapshot_guid::GUID_UTF16)?;
    let (third_guid, after_third_guid) = fixed_relaxed_guid_text(bytes, third_guid_at)?;
    let reference_count_at = after_third_guid.checked_add(snapshot_scope::REFERENCE_COUNT)?;
    let reference_marker = after_third_guid.checked_add(snapshot_scope::REFERENCE_MARKER)?;
    let state_at = after_third_guid.checked_add(snapshot_scope::HISTORY_STATE_ID)?;
    let kind_at = after_third_guid.checked_add(snapshot_scope::KIND_CODE_UNIT_COUNT)?;
    let reference_value_at = reference_marker.checked_add(1)?;
    if bytes.get(after_third_guid..reference_count_at)? != [0; 3]
        || View::u32_le_at(bytes, reference_count_at)? != 1
        || bytes.get(reference_marker) != Some(&1)
        || View::u32_le_at(bytes, reference_value_at)?
            != *scope.reference_members().values().next()?
        || bytes.get(reference_marker.checked_add(5)?..state_at)? != [0; 6]
        || scope.reference_count_offset() != u64::try_from(reference_count_at).ok()?
        || scope.reference_members().offsets().next().copied()
            != Some(u64::try_from(reference_value_at).ok()?)
        || scope.kind_offset() != u64::try_from(kind_at.checked_add(4)?).ok()?
    {
        return None;
    }
    match scope.history_state_id() {
        Some(history_state_id)
            if View::u32_le_at(bytes, state_at)? != u32::try_from(history_state_id).ok()? =>
        {
            return None;
        }
        None if View::u32_le_at(bytes, state_at)? != u32::MAX => return None,
        _ => {}
    }
    let kind_count = usize::try_from(View::u32_le_at(bytes, kind_at)?).ok()?;
    if !(1..=256).contains(&kind_count) {
        return None;
    }
    let kind_start = kind_at.checked_add(4)?;
    let kind_end = kind_start.checked_add(kind_count.checked_mul(2)?)?;
    let mut kind_view = View::over_retained(bytes.get(kind_start..kind_end)?);
    if !std::iter::from_fn(|| kind_view.u16_le()).eq(scope.source_kind_name().encode_utf16())
        || View::u32_le_at(bytes, kind_end)? != scope.feature_ordinal.get()
        || scope.feature_ordinal_offset() != u64::try_from(kind_end).ok()?
        || scope.previous_history_state_id().is_some()
        || scope.previous_history_state_id_offset().is_some()
    {
        return None;
    }
    if scope.paired_byte_offset()
        != u64::try_from(start.checked_add(usize::try_from(scope.frame_length()).ok()?)?).ok()?
    {
        return None;
    }
    Some(DesignBaseFeatureConstruction::BodySnapshot {
        bodies,
        related_guids: [first_guid, second_guid, third_guid],
        related_guid_offsets: [
            u64::try_from(first_guid_offset).ok()?,
            u64::try_from(second_guid_offset).ok()?,
            u64::try_from(third_guid_offset).ok()?,
        ],
        linkage_record,
        linkage_record_offset: u64::try_from(tail_at(snapshot_tail::LINKAGE_RECORD)?).ok()?,
        auxiliary_record,
        auxiliary_record_offset: u64::try_from(tail_at(snapshot_tail::AUXILIARY_RECORD)?).ok()?,
    })
}

#[cfg(test)]
mod tests;
