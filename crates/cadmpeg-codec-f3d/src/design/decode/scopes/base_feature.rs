use crate::bytes::property_block::{Property, PropertyBlock, PropertyValue};
use crate::design::decode::text::{fixed_guid_end, fixed_relaxed_guid_text, fixed_utf16_ascii_eq};
use crate::layout::base_feature_class_377_prefix as class_377;
use crate::layout::base_feature_class_452_262_compact as class_452_compact;
use crate::layout::base_feature_class_452_262_expanded as class_452_expanded;
use crate::loss::F3dLossCode;
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;
use crate::records::feature::base_feature::DesignBaseFeatureEntry;
use crate::records::feature::base_feature::DesignLegacyBaseFeatureBody;
use crate::records::feature::base_feature::DesignPasteSource;
use crate::records::feature::base_feature::{
    local_reference_field, DesignBaseFeatureBodyReferenceForm,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::records::identity::Located;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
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
    View::u64_le_at(bytes, marker_offset + 1)
}

/// Whether the block at `at` stores only a true `TagBodyBasedOnFaces` and a
/// zero byte follows it.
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
    generic_scope_reference_field: usize,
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
    if scope.reference_members().len() != 1
        || scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || scope.frame_length() != u64::try_from(layout.frame_length).ok()?
        || scope.reference_count_offset()
            != scope.byte_offset() + u64::try_from(layout.reference_count).ok()?
        || !scope.reference_members().offsets().copied().eq([
            scope.byte_offset() + u64::try_from(layout.generic_scope_reference_record).ok()?
        ])
        || scope.kind_offset() != scope.byte_offset() + u64::try_from(layout.kind).ok()?
        || scope.feature_ordinal_offset()
            != scope.byte_offset() + u64::try_from(layout.feature_ordinal).ok()?
        || scope.previous_history_state_id_offset()
            != Some(scope.byte_offset() + u64::try_from(layout.previous_history_state_id).ok()?)
        || View::u32_le_at(bytes, start + layout.reference_count)?
            != class_377::REFERENCE_COUNT_VALUE
        || bytes.get(start + layout.generic_scope_reference_marker)
            != Some(&class_377::GENERIC_SCOPE_REFERENCE_MARKER_VALUE)
        || marked_record_reference(bytes, start + layout.generic_scope_reference_marker)
            != Some(*scope.reference_members().values().next()?)
        || bytes
            .get(start + layout.generic_scope_reference_field..start + layout.history_state_id)?
            != [0; 6]
        || View::u32_le_at(bytes, start + layout.history_state_id)?
            != scope
                .history_state_id()
                .and_then(|id| u32::try_from(id).ok())?
        || View::u32_le_at(bytes, start + layout.kind_length)? != class_377::KIND_LENGTH_VALUE
    {
        return None;
    }
    let kind_end = fixed_utf16_ascii_eq(bytes, start + layout.kind_length, "Base Feature")?;
    if kind_end != start + layout.feature_ordinal
        || View::u32_le_at(bytes, start + layout.feature_ordinal)? != scope.feature_ordinal.get()
    {
        return None;
    }
    let previous_state = View::u32_le_at(bytes, start + layout.previous_history_state_id)?;
    let previous_matches = match scope.previous_history_state_id() {
        Some(id) => u32::try_from(id).ok() == Some(previous_state),
        None => previous_state == u32::MAX,
    };
    previous_matches.then_some(())
}

fn exact_base_feature_legacy_body_based_on_faces(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    if scope.class_tag.as_str() != "452" || scope.paired_class_tag.as_str() != "262" {
        return Ok(None);
    }
    let Ok(start) = usize::try_from(scope.byte_offset()) else {
        return Ok(None);
    };
    Ok(
        match View::u32_le_at(bytes, start + class_452_compact::BODY_COUNT) {
            Some(1) => exact_base_feature_legacy_compact(bytes, scope, start)?,
            Some(2) => exact_base_feature_legacy_expanded(bytes, scope, start)?,
            _ => None,
        },
    )
}

fn exact_base_feature_legacy_compact(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    (|| {
        if scope.frame_length() != u64::try_from(class_452_compact::LEN).ok()? {
            return None;
        }
        if bytes.get(
            start + class_452_compact::ZERO_RUN_8..start + class_452_compact::BODY_COUNT_MARKER,
        )? != [0; 8]
            || bytes.get(start + class_452_compact::BODY_COUNT_MARKER)
                != Some(&class_452_compact::BODY_COUNT_MARKER_VALUE)
            || View::u32_le_at(bytes, start + class_452_compact::BODY_COUNT)?
                != class_452_compact::BODY_COUNT_VALUE
        {
            return None;
        }
        let body_entity_suffix = marked_u64_reference(
            bytes,
            start + class_452_compact::BODY_ENTITY_REFERENCE_MARKER,
            class_452_compact::BODY_ENTITY_REFERENCE_MARKER_VALUE,
        )?;
        if body_entity_suffix == 0 {
            return None;
        }
        let body_entity_field = local_reference_field(bytes.get(
            start + class_452_compact::BODY_ENTITY_REFERENCE_FIELD
                ..start + class_452_compact::TAG_BODY_BASED_ON_FACES_MARKER,
        )?)?;
        if !is_body_based_on_faces(
            bytes,
            start + class_452_compact::TAG_BODY_BASED_ON_FACES_MARKER,
        ) {
            return None;
        }
        let mode = crate::records::feature::base_feature::DesignBaseFeatureCompactMode::try_from(
            *bytes.get(start + class_452_compact::MODE)?,
        )
        .ok()?;
        let parameter_body_record = marked_u64_reference(
            bytes,
            start + class_452_compact::PARAMETER_BODY_REFERENCE_MARKER,
            class_452_compact::PARAMETER_BODY_REFERENCE_MARKER_VALUE,
        )?;
        let scope_reference = marked_u64_reference(
            bytes,
            start + class_452_compact::SCOPE_REFERENCE_MARKER,
            class_452_compact::SCOPE_REFERENCE_MARKER_VALUE,
        )?;
        let auxiliary_record = marked_u64_reference(
            bytes,
            start + class_452_compact::AUXILIARY_REFERENCE_MARKER,
            class_452_compact::AUXILIARY_REFERENCE_MARKER_VALUE,
        )?;
        if bytes.get(start + class_452_compact::PARAMETER_BODY_COUNT)
            != Some(&class_452_compact::PARAMETER_BODY_COUNT_VALUE)
            || bytes.get(
                start + class_452_compact::PARAMETER_BODY_ZERO_RUN
                    ..start + class_452_compact::PARAMETER_BODY_REFERENCE_MARKER,
            )? != [0; 3]
            || parameter_body_record == 0
            || bytes.get(
                start + class_452_compact::PARAMETER_BODY_REFERENCE_FIELD
                    ..start + class_452_compact::SCOPE_REFERENCE_MARKER,
            )? != [0; 3]
            || scope_reference == 0
            || bytes.get(
                start + class_452_compact::SCOPE_REFERENCE_FIELD
                    ..start + class_452_compact::AUXILIARY_GROUP_MARKER,
            )? != [0; 2]
            || bytes.get(start + class_452_compact::AUXILIARY_GROUP_MARKER)
                != Some(&class_452_compact::AUXILIARY_GROUP_MARKER_VALUE)
            || bytes.get(
                start + class_452_compact::AUXILIARY_GROUP_ZERO_RUN
                    ..start + class_452_compact::AUXILIARY_REFERENCE_MARKER,
            )? != [0; 3]
            || auxiliary_record == 0
            || bytes.get(
                start + class_452_compact::AUXILIARY_REFERENCE_FIELD
                    ..start + class_452_compact::ENVELOPE_GUID_CODE_UNIT_COUNT,
            )? != [0; 10]
            || !scope
                .reference_members()
                .values()
                .copied()
                .eq([u32::try_from(scope_reference).ok()?])
        {
            return None;
        }
        let (envelope_guid, guid_end) = match fixed_relaxed_guid_text(
            bytes,
            start + class_452_compact::ENVELOPE_GUID_CODE_UNIT_COUNT,
        ) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        if guid_end != start + class_452_compact::ZERO_RUN_AFTER_GUID
            || bytes.get(
                start + class_452_compact::ZERO_RUN_AFTER_GUID
                    ..start + class_452_compact::REFERENCE_COUNT,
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
                generic_scope_reference_field: class_452_compact::GENERIC_SCOPE_REFERENCE_FIELD,
                history_state_id: class_452_compact::HISTORY_STATE_ID,
                kind_length: class_452_compact::KIND_LENGTH,
                kind: class_452_compact::KIND,
                feature_ordinal: class_452_compact::FEATURE_ORDINAL,
                previous_history_state_id: class_452_compact::PREVIOUS_HISTORY_STATE_ID,
            },
        )?;
        Some(Ok(DesignBaseFeatureConstruction::LegacyBodyBasedOnFaces {
            form: DesignBaseFeatureBodyReferenceForm::CompactOneBody {
                mode: Located {
                    value: mode,
                    offset: scope.byte_offset() + u64::try_from(class_452_compact::MODE).ok()?,
                },
                body: DesignLegacyBaseFeatureBody {
                    entity: DesignBaseFeatureEntry {
                        value: u32::try_from(body_entity_suffix).ok()?,
                        offset: scope.byte_offset()
                            + u64::try_from(class_452_compact::BODY_ENTITY_SUFFIX).ok()?,
                        field: body_entity_field,
                    },
                    parameter_body: Located {
                        value: parameter_body_record,
                        offset: scope.byte_offset()
                            + u64::try_from(class_452_compact::PARAMETER_BODY_RECORD).ok()?,
                    },
                    auxiliary: Located {
                        value: auxiliary_record,
                        offset: scope.byte_offset()
                            + u64::try_from(class_452_compact::AUXILIARY_RECORD).ok()?,
                    },
                },
            },
            scope_reference,
            scope_reference_offset: scope.byte_offset()
                + u64::try_from(class_452_compact::SCOPE_REFERENCE).ok()?,
            envelope_guid,
            envelope_guid_offset: scope.byte_offset()
                + u64::try_from(class_452_compact::ENVELOPE_GUID).ok()?,
            tag_body_based_on_faces_offset: scope.byte_offset()
                + u64::try_from(class_452_compact::TAG_BODY_BASED_ON_FACES_VALUE).ok()?,
        }))
    })()
    .transpose()
}

fn exact_base_feature_legacy_expanded(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    (|| {
        if scope.frame_length() != u64::try_from(class_452_expanded::LEN).ok()? {
            return None;
        }
        if bytes.get(
            start + class_452_expanded::ZERO_RUN_8..start + class_452_expanded::BODY_COUNT_MARKER,
        )? != [0; 8]
            || bytes.get(start + class_452_expanded::BODY_COUNT_MARKER)
                != Some(&class_452_expanded::BODY_COUNT_MARKER_VALUE)
            || View::u32_le_at(bytes, start + class_452_expanded::BODY_COUNT)?
                != class_452_expanded::BODY_COUNT_VALUE
        {
            return None;
        }
        let body_entity_suffixes = [
            marked_u64_reference(
                bytes,
                start + class_452_expanded::BODY_ENTITY_ONE_MARKER,
                class_452_expanded::BODY_ENTITY_ONE_MARKER_VALUE,
            )?,
            marked_u64_reference(
                bytes,
                start + class_452_expanded::BODY_ENTITY_TWO_MARKER,
                class_452_expanded::BODY_ENTITY_TWO_MARKER_VALUE,
            )?,
        ];
        if body_entity_suffixes.contains(&0) {
            return None;
        }
        let body_entity_fields = [
            local_reference_field(bytes.get(
                start + class_452_expanded::BODY_ENTITY_ONE_FIELD
                    ..start + class_452_expanded::BODY_ENTITY_TWO_MARKER,
            )?)?,
            local_reference_field(bytes.get(
                start + class_452_expanded::BODY_ENTITY_TWO_FIELD
                    ..start + class_452_expanded::TAG_BODY_BASED_ON_FACES_MARKER,
            )?)?,
        ];
        if !is_body_based_on_faces(
            bytes,
            start + class_452_expanded::TAG_BODY_BASED_ON_FACES_MARKER,
        ) {
            return None;
        }
        let parameter_body_records = [
            marked_record_reference(bytes, start + class_452_expanded::PARAMETER_BODY_ONE_MARKER)?,
            marked_record_reference(bytes, start + class_452_expanded::PARAMETER_BODY_TWO_MARKER)?,
        ];
        let scope_reference =
            marked_record_reference(bytes, start + class_452_expanded::SCOPE_REFERENCE_MARKER)?;
        let auxiliary_records = [
            marked_record_reference(bytes, start + class_452_expanded::AUXILIARY_BODY_ONE_MARKER)?,
            marked_record_reference(bytes, start + class_452_expanded::AUXILIARY_BODY_TWO_MARKER)?,
        ];
        if parameter_body_records.contains(&0)
            || auxiliary_records.contains(&0)
            || bytes.get(start + class_452_expanded::PARAMETER_BODY_GROUP_MARKER)
                != Some(&class_452_expanded::PARAMETER_BODY_GROUP_MARKER_VALUE)
            || View::u32_le_at(bytes, start + class_452_expanded::PARAMETER_BODY_COUNT)?
                != class_452_expanded::PARAMETER_BODY_COUNT_VALUE
            || bytes.get(
                start + class_452_expanded::PARAMETER_BODY_ONE_FIELD
                    ..start + class_452_expanded::PARAMETER_BODY_TWO_MARKER,
            )? != [0; 6]
            || bytes.get(
                start + class_452_expanded::PARAMETER_BODY_TWO_FIELD
                    ..start + class_452_expanded::PARAMETER_BODY_SEPARATOR,
            )? != [0; 6]
            || bytes.get(start + class_452_expanded::PARAMETER_BODY_SEPARATOR)
                != Some(&class_452_expanded::PARAMETER_BODY_SEPARATOR_VALUE)
            || scope_reference != scope.reference_members().values().next().copied()?
            || bytes.get(
                start + class_452_expanded::SCOPE_REFERENCE_FIELD
                    ..start + class_452_expanded::AUXILIARY_BODY_COUNT,
            )? != [0; 6]
            || View::u32_le_at(bytes, start + class_452_expanded::AUXILIARY_BODY_COUNT)?
                != class_452_expanded::AUXILIARY_BODY_COUNT_VALUE
            || bytes.get(
                start + class_452_expanded::AUXILIARY_BODY_ONE_FIELD
                    ..start + class_452_expanded::AUXILIARY_BODY_TWO_MARKER,
            )? != [0; 6]
            || bytes.get(
                start + class_452_expanded::AUXILIARY_BODY_TWO_FIELD
                    ..start + class_452_expanded::AUXILIARY_BODY_ZERO_RUN,
            )? != [0; 6]
            || bytes.get(
                start + class_452_expanded::AUXILIARY_BODY_ZERO_RUN
                    ..start + class_452_expanded::ENVELOPE_GUID_CODE_UNIT_COUNT,
            )? != [0; 8]
        {
            return None;
        }
        let (envelope_guid, guid_end) = match fixed_relaxed_guid_text(
            bytes,
            start + class_452_expanded::ENVELOPE_GUID_CODE_UNIT_COUNT,
        ) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        if guid_end != start + class_452_expanded::ZERO_RUN_AFTER_GUID
            || bytes.get(
                start + class_452_expanded::ZERO_RUN_AFTER_GUID
                    ..start + class_452_expanded::REFERENCE_COUNT,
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
                generic_scope_reference_field: class_452_expanded::GENERIC_SCOPE_REFERENCE_FIELD,
                history_state_id: class_452_expanded::HISTORY_STATE_ID,
                kind_length: class_452_expanded::KIND_LENGTH,
                kind: class_452_expanded::KIND,
                feature_ordinal: class_452_expanded::FEATURE_ORDINAL,
                previous_history_state_id: class_452_expanded::PREVIOUS_HISTORY_STATE_ID,
            },
        )?;
        Some(Ok(DesignBaseFeatureConstruction::LegacyBodyBasedOnFaces {
            form: DesignBaseFeatureBodyReferenceForm::ExpandedTwoBody {
                bodies: [
                    DesignLegacyBaseFeatureBody {
                        entity: DesignBaseFeatureEntry {
                            value: u32::try_from(body_entity_suffixes[0]).ok()?,
                            offset: scope.byte_offset()
                                + u64::try_from(class_452_expanded::BODY_ENTITY_ONE_SUFFIX).ok()?,
                            field: body_entity_fields[0],
                        },
                        parameter_body: Located {
                            value: u64::from(parameter_body_records[0]),
                            offset: scope.byte_offset()
                                + u64::try_from(class_452_expanded::PARAMETER_BODY_ONE_RECORD)
                                    .ok()?,
                        },
                        auxiliary: Located {
                            value: u64::from(auxiliary_records[0]),
                            offset: scope.byte_offset()
                                + u64::try_from(class_452_expanded::AUXILIARY_BODY_ONE_RECORD)
                                    .ok()?,
                        },
                    },
                    DesignLegacyBaseFeatureBody {
                        entity: DesignBaseFeatureEntry {
                            value: u32::try_from(body_entity_suffixes[1]).ok()?,
                            offset: scope.byte_offset()
                                + u64::try_from(class_452_expanded::BODY_ENTITY_TWO_SUFFIX).ok()?,
                            field: body_entity_fields[1],
                        },
                        parameter_body: Located {
                            value: u64::from(parameter_body_records[1]),
                            offset: scope.byte_offset()
                                + u64::try_from(class_452_expanded::PARAMETER_BODY_TWO_RECORD)
                                    .ok()?,
                        },
                        auxiliary: Located {
                            value: u64::from(auxiliary_records[1]),
                            offset: scope.byte_offset()
                                + u64::try_from(class_452_expanded::AUXILIARY_BODY_TWO_RECORD)
                                    .ok()?,
                        },
                    },
                ],
            },
            scope_reference: u64::from(scope_reference),
            scope_reference_offset: scope.byte_offset()
                + u64::try_from(class_452_expanded::SCOPE_REFERENCE).ok()?,
            envelope_guid,
            envelope_guid_offset: scope.byte_offset()
                + u64::try_from(class_452_expanded::ENVELOPE_GUID).ok()?,
            tag_body_based_on_faces_offset: scope.byte_offset()
                + u64::try_from(class_452_expanded::TAG_BODY_BASED_ON_FACES_VALUE).ok()?,
        }))
    })()
    .transpose()
}

fn exact_base_feature_direct_body_based_on_faces(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    (|| {
        if !matches!(
            (scope.class_tag.as_str(), scope.paired_class_tag.as_str()),
            ("365", "262") | ("377", "259")
        ) || scope.frame_length() != u64::try_from(class_377::LEN).ok()?
            || scope.byte_offset().checked_add(scope.frame_length())
                != Some(scope.paired_byte_offset())
            || scope.reference_members().len() != 1
            || scope.reference_count_offset()
                != scope.byte_offset() + u64::try_from(class_377::REFERENCE_COUNT).ok()?
            || !scope
                .reference_members()
                .offsets()
                .copied()
                .eq([scope.byte_offset()
                    + u64::try_from(class_377::GENERIC_SCOPE_REFERENCE_RECORD).ok()?])
            || scope.kind_offset()
                != scope.byte_offset() + u64::try_from(class_377::KIND_LENGTH + 4).ok()?
            || scope.feature_ordinal_offset()
                != scope.byte_offset() + u64::try_from(class_377::FEATURE_ORDINAL).ok()?
            || scope.previous_history_state_id_offset()
                != Some(
                    scope.byte_offset()
                        + u64::try_from(class_377::PREVIOUS_HISTORY_STATE_ID).ok()?,
                )
        {
            return None;
        }
        let start = usize::try_from(scope.byte_offset()).ok()?;
        if bytes
            .get(start + class_377::ZERO_RUN_8..start + class_377::BODY_REFERENCE_COUNT_MARKER)?
            != [0; 8]
            || bytes.get(start + class_377::BODY_REFERENCE_COUNT_MARKER)
                != Some(&class_377::BODY_REFERENCE_COUNT_MARKER_VALUE)
            || View::u32_le_at(bytes, start + class_377::BODY_REFERENCE_COUNT)?
                != class_377::BODY_REFERENCE_COUNT_VALUE
        {
            return None;
        }
        let parameter_body_record =
            marked_record_reference(bytes, start + class_377::PARAMETER_BODY_REFERENCE_MARKER)?;
        let body_entity_suffix =
            marked_record_reference(bytes, start + class_377::BODY_ENTITY_REFERENCE_MARKER)?;
        if parameter_body_record == 0
            || body_entity_suffix == 0
            || View::u32_le_at(bytes, start + class_377::PARAMETER_BODY_RECORD)?
                != parameter_body_record
            || View::u32_le_at(bytes, start + class_377::BODY_ENTITY_SUFFIX)? != body_entity_suffix
            || bytes.get(
                start + class_377::PARAMETER_BODY_REFERENCE_FIELD
                    ..start + class_377::BODY_ENTITY_REFERENCE_MARKER,
            )? != [0; 10]
            || bytes.get(
                start + class_377::BODY_ENTITY_REFERENCE_FIELD
                    ..start + class_377::TAG_BODY_BASED_ON_FACES_MARKER,
            )? != [0; 10]
        {
            return None;
        }
        if !is_body_based_on_faces(bytes, start + class_377::TAG_BODY_BASED_ON_FACES_MARKER) {
            return None;
        }
        if bytes.get(start + class_377::PARAMETER_REFERENCE_GROUP_MARKER)
            != Some(&class_377::PARAMETER_REFERENCE_GROUP_MARKER_VALUE)
            || View::u32_le_at(bytes, start + class_377::PARAMETER_REFERENCE_GROUP_COUNT)?
                != class_377::PARAMETER_REFERENCE_GROUP_COUNT_VALUE
            || marked_record_reference(bytes, start + class_377::PARAMETER_REFERENCE_MARKER)?
                != parameter_body_record
            || bytes.get(
                start + class_377::PARAMETER_REFERENCE_FIELD
                    ..start + class_377::SCOPE_REFERENCE_MEMBER_MARKER,
            )? != [0; 7]
            || marked_record_reference(bytes, start + class_377::SCOPE_REFERENCE_MEMBER_MARKER)?
                != *scope.reference_members().values().next()?
            || bytes.get(
                start + class_377::SCOPE_REFERENCE_MEMBER_FIELD
                    ..start + class_377::AUXILIARY_GROUP_MARKER,
            )? != [0; 6]
            || bytes.get(start + class_377::AUXILIARY_GROUP_MARKER)
                != Some(&class_377::AUXILIARY_GROUP_MARKER_VALUE)
            || bytes.get(
                start + class_377::AUXILIARY_GROUP_ZERO_RUN
                    ..start + class_377::AUXILIARY_REFERENCE_MARKER,
            )? != [0; 3]
        {
            return None;
        }
        let auxiliary_record =
            marked_record_reference(bytes, start + class_377::AUXILIARY_REFERENCE_MARKER)?;
        if auxiliary_record == 0
            || bytes.get(
                start + class_377::AUXILIARY_REFERENCE_FIELD
                    ..start + class_377::ENVELOPE_GUID_CODE_UNIT_COUNT,
            )? != [0; 14]
            || View::u32_le_at(bytes, start + class_377::ENVELOPE_GUID_CODE_UNIT_COUNT)?
                != class_377::ENVELOPE_GUID_CODE_UNIT_COUNT_VALUE
        {
            return None;
        }
        let (envelope_guid, guid_end) = match fixed_relaxed_guid_text(
            bytes,
            start + class_377::ENVELOPE_GUID_CODE_UNIT_COUNT,
        ) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let previous_history_state_id =
            View::u32_le_at(bytes, start + class_377::PREVIOUS_HISTORY_STATE_ID)?;
        let previous_history_state_matches = match scope.previous_history_state_id() {
            Some(id) => u32::try_from(id).ok() == Some(previous_history_state_id),
            None => previous_history_state_id == u32::MAX,
        };
        if guid_end != start + class_377::ZERO_RUN_3
            || bytes.get(start + class_377::ZERO_RUN_3..start + class_377::REFERENCE_COUNT)?
                != [0; 3]
            || View::u32_le_at(bytes, start + class_377::REFERENCE_COUNT)?
                != class_377::REFERENCE_COUNT_VALUE
            || marked_record_reference(bytes, start + class_377::GENERIC_SCOPE_REFERENCE_MARKER)?
                != *scope.reference_members().values().next()?
            || View::u32_le_at(bytes, start + class_377::HISTORY_STATE_ID)?
                != scope
                    .history_state_id()
                    .and_then(|id| u32::try_from(id).ok())?
            || !previous_history_state_matches
            || View::u32_le_at(bytes, start + class_377::KIND_LENGTH)?
                != class_377::KIND_LENGTH_VALUE
        {
            return None;
        }
        let kind_end = fixed_utf16_ascii_eq(bytes, start + class_377::KIND_LENGTH, "Base Feature")?;
        if kind_end != start + class_377::FEATURE_ORDINAL
            || View::u32_le_at(bytes, start + class_377::FEATURE_ORDINAL)?
                != scope.feature_ordinal.get()
        {
            return None;
        }
        Some(Ok(DesignBaseFeatureConstruction::BodyBasedOnFaces {
            body: crate::records::identity::Located {
                value: body_entity_suffix,
                offset: scope.byte_offset() + u64::try_from(class_377::BODY_ENTITY_SUFFIX).ok()?,
            },
            parameter_body_record,
            parameter_body_record_offset: scope.byte_offset()
                + u64::try_from(class_377::PARAMETER_BODY_RECORD).ok()?,
            auxiliary_record,
            auxiliary_record_offset: scope.byte_offset()
                + u64::try_from(class_377::AUXILIARY_RECORD).ok()?,
            envelope_guid,
            envelope_guid_offset: scope.byte_offset()
                + u64::try_from(class_377::ENVELOPE_GUID).ok()?,
            tag_body_based_on_faces_offset: scope.byte_offset()
                + u64::try_from(class_377::TAG_BODY_BASED_ON_FACES_VALUE).ok()?,
        }))
    })()
    .transpose()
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
use crate::layout::timeline_body_owner_marked_prefix as owner_marked_prefix;
use crate::layout::timeline_body_owner_prefix as owner_prefix;
use crate::layout::timeline_owned_paste_source_pairs as paste_pairs;
use crate::layout::timeline_paste_name_prefix as name_prefix;
use crate::records::feature::scope;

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

/// Reads the marked null reference at `at` and returns its flag.
fn marked_null_reference_flag(bytes: &[u8], at: usize) -> Option<bool> {
    if bytes.get(at + null_count::NULL_REFERENCE_MARKER) != Some(&1)
        || bytes.get(at + null_count::NULL_REFERENCE..at + null_count::NULL_REFERENCE_FLAG)
            != Some(&[0; 8])
        || bytes.get(at + null_count::NULL_REFERENCE_TERMINAL) != Some(&0)
    {
        return None;
    }
    match bytes.get(at + null_count::NULL_REFERENCE_FLAG)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Repeated-run form selected by the count field of a result-body envelope
/// whose class pair has no row of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum UnclassedResultBodyCount {
    /// `u8 1`, six zero bytes, u32 count: the passive references repeat.
    Passive,
    /// `u8 1`, five zero bytes, `u8 1`, u32 count: the body suffixes repeat.
    BodySuffix,
}

fn unclassed_result_body_count(
    bytes: &[u8],
    count_field: usize,
    body_count: usize,
) -> Option<UnclassedResultBodyCount> {
    if bytes.get(count_field + compact_count::COUNT_MARKER) != Some(&1)
        || bytes.get(
            count_field + compact_count::ZERO_RUN_5..count_field + compact_count::REPEAT_MARKER,
        ) != Some(&[0; 5])
        || usize::try_from(View::u32_le_at(
            bytes,
            count_field + compact_count::BODY_COUNT,
        )?)
        .ok()?
            != body_count
    {
        return None;
    }
    match bytes.get(count_field + compact_count::REPEAT_MARKER)? {
        0 => Some(UnclassedResultBodyCount::Passive),
        1 => Some(UnclassedResultBodyCount::BodySuffix),
        _ => None,
    }
}

/// Distance from the null GUID length field of the typed zero-body form to
/// the scope kind.
const TYPED_ZERO_BODY_GUID_COUNT_BEFORE_KIND: usize = 142;
/// Offset of the kind payload in a zero-body frame with a 76-byte scope tail.
const ZERO_BODY_SHORT_TAIL_KIND_OFFSET: u64 = 157;
/// Distance from the end of the kind payload to the previous history-state
/// identity in a 76-byte scope tail.
const SHORT_TAIL_PREVIOUS_STATE: u64 = 30;
/// Length of a zero-body frame with a 77-byte scope tail, less its kind
/// payload.
const ZERO_BODY_LENGTH: u64 = 234;
/// UTF-16 length in bytes of the kind `Base Feature`.
const ENGLISH_KIND_LENGTH: u64 = 24;

/// Length in bytes of the kind payload of `scope`: the stored code-unit count
/// where the payload ends at the feature ordinal, else that of `Base Feature`.
/// The kind name follows the language of the design.
fn kind_length(bytes: &[u8], scope: &DesignParameterScope) -> u64 {
    usize::try_from(scope.kind_offset())
        .ok()
        .and_then(|offset| View::u32_le_at(bytes, offset.checked_sub(4)?))
        .map(|units| u64::from(units) * 2)
        .filter(|length| {
            scope.kind_offset().checked_add(*length) == Some(scope.feature_ordinal_offset())
        })
        .unwrap_or(ENGLISH_KIND_LENGTH)
}

/// Length of the frame of `scope` less its kind payload.
fn length_without_kind(bytes: &[u8], scope: &DesignParameterScope) -> Option<u64> {
    scope.frame_length().checked_sub(kind_length(bytes, scope))
}

/// Whether the previous history-state identity of `scope` is at its place in
/// a 76-byte scope tail.
fn has_short_tail(bytes: &[u8], scope: &DesignParameterScope) -> bool {
    scope.previous_history_state_id_offset()
        == scope
            .kind_offset()
            .checked_add(kind_length(bytes, scope) + SHORT_TAIL_PREVIOUS_STATE)
}

/// The typed-reference zero-body form: the class-409 zero-body prefix with a
/// 51-byte typed shared-metadata reference, then zero bytes up to the null
/// GUID length field.
fn exact_typed_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    use crate::records::feature::base_feature::DesignBaseFeatureResults;

    let reference_at = start + typed_zero_body::SHARED_METADATA_MARKER;
    let metadata_record = crate::bytes::typed_local_reference_target(bytes, reference_at)?;
    let reference_end = start + typed_zero_body::LEN;
    let guid_count_at = usize::try_from(scope.kind_offset())
        .ok()?
        .checked_sub(TYPED_ZERO_BODY_GUID_COUNT_BEFORE_KIND)?;
    if bytes.get(start + typed_zero_body::ZERO_RUN_9..start + typed_zero_body::ZERO_BODY_MARKER)?
        != [0; 9]
        || bytes.get(start + typed_zero_body::ZERO_BODY_MARKER) != Some(&1)
        || bytes.get(
            start + typed_zero_body::ZERO_RUN_11..start + typed_zero_body::SHARED_METADATA_MARKER,
        )? != [0; 11]
        || !scope
            .reference_members()
            .values()
            .copied()
            .eq([metadata_record])
        || guid_count_at < reference_end
        || !bytes
            .get(reference_end..guid_count_at)?
            .iter()
            .all(|byte| *byte == 0)
    {
        return None;
    }
    Some(DesignBaseFeatureConstruction::ResultBodies {
        null_reference_flag_offset: None,
        repeats_body_suffixes: false,
        bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
        metadata_record,
        metadata_record_offset: scope.byte_offset()
            + u64::try_from(typed_zero_body::SHARED_METADATA_RECORD).ok()?,
        metadata_field: bytes
            .get(start + typed_zero_body::SHARED_METADATA_FIELD..reference_end)?
            .to_vec()
            .into(),
    })
}

/// Paste object whose owned scope stores the pasted bodies.
pub(crate) const PASTE_BODIES_TYPE_GUID: &str = "BA3059E4-4B23-4D02-9D18-E7BB95C991F3";
/// Body-to-component object whose owned scope stores the moved bodies.
pub(crate) const BODY_TO_COMPONENT_TYPE_GUID: &str = "56225BC7-69B7-446A-9AEA-6AA25BC7806E";

/// A timeline object's reference to the Base Feature scope it owns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TimelineBodyOwner {
    record: u32,
    body_count: usize,
    /// Offset of the first of the `body_count` counted references. Those of a
    /// paste object name one body group for each pasted body.
    groups_at: usize,
    reference_offset: u64,
    /// A same-index paired header closes the object's frame.
    paired: bool,
    /// The object is a paste object: its scope stores a source pair per body.
    pastes: bool,
    /// The paste object stores a null removal key: it pastes copies and keeps
    /// its source bodies.
    keeps_sources: bool,
    /// The bytes from the owned-scope reference of a paired object to the end
    /// of its frame, which hold its kind and ordinal.
    tail: Option<(usize, usize)>,
}

impl TimelineBodyOwner {
    pub(super) fn keeps_sources(&self) -> bool {
        self.keeps_sources
    }

    /// Whether this is the paste object `record`, whose owned scope states
    /// the source and the copy of each pasted body.
    pub(super) fn is_copy_paste(&self, record: u32) -> bool {
        self.keeps_sources && self.record == record
    }
}

const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
const GUID_CODE_UNITS: usize = 36;

/// Whether an LP-UTF16 null-GUID key ends inside `envelope`, which is zero from
/// `at` up to it.
fn names_null_removal_key(envelope: &[u8], at: usize) -> bool {
    envelope
        .get(at..)
        .and_then(|rest| rest.iter().position(|byte| *byte != 0))
        .and_then(|key_at| {
            crate::bytes::lp_utf16_bounded(envelope, at + key_at, GUID_CODE_UNITS..=GUID_CODE_UNITS)
        })
        .is_some_and(|(key, _)| key == NULL_GUID)
}

/// The name of the timeline object whose bytes after the owned-scope reference
/// are `at..frame_end`: the only one that [`name_after_key`] reads after an
/// LP-UTF16 removal key in them.
fn owner_timeline_name(
    bytes: &[u8],
    (at, frame_end): (usize, usize),
) -> Option<crate::records::feature::base_feature::DesignTimelineName> {
    let bytes = bytes.get(..frame_end)?;
    let mut names = (at..frame_end).filter_map(|key_at| {
        let (_, after_key) =
            crate::bytes::lp_utf16_bounded_view(bytes, key_at, GUID_CODE_UNITS..=GUID_CODE_UNITS)?;
        name_after_key(bytes, after_key)
    });
    let name = names.next()?;
    names.next().is_none().then_some(name)
}

/// The kind and family-local ordinal that a timeline object stores after its
/// removal key: three zero bytes, a u32 reference count, that many
/// same-segment references, u32 `0xffffffff`, the LP-UTF16 kind, the u32
/// ordinal, and a custom label.
fn name_after_key(
    bytes: &[u8],
    after_key: usize,
) -> Option<crate::records::feature::base_feature::DesignTimelineName> {
    if bytes.get(after_key + name_prefix::ZERO_RUN_3..after_key + name_prefix::REFERENCE_COUNT)?
        != [0; 3]
    {
        return None;
    }
    let mut cursor = after_key + name_prefix::LEN;
    let references = cadmpeg_core::decode::bounded_len(
        u64::from(View::u32_le_at(
            bytes,
            after_key + name_prefix::REFERENCE_COUNT,
        )?),
        1,
        bytes.len().checked_sub(cursor)?,
    )?;
    for _ in 0..references {
        crate::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    }
    if View::u32_le_at(bytes, cursor)? != u32::MAX {
        return None;
    }
    let kind_at = cursor + 4;
    let (kind, after_kind) = crate::bytes::lp_utf16_bounded(bytes, kind_at, 1..=64)?;
    let ordinal = View::u32_le_at(bytes, after_kind)?;
    Some(crate::records::feature::base_feature::DesignTimelineName {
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
            Some(Located {
                offset: u64::try_from(after_kind + end - 2 * units).ok()?,
                value,
            })
        }),
    })
}

/// Index the paste and body-to-component timeline objects that name each
/// scope, in ascending object record order.
pub(super) fn timeline_body_owners<'a>(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    types: impl Iterator<Item = &'a crate::records::entity_header::SegmentType>,
) -> HashMap<u32, Vec<TimelineBodyOwner>> {
    let mut owners = HashMap::<u32, Vec<TimelineBodyOwner>>::new();
    for design_type in types.filter(|design_type| {
        [PASTE_BODIES_TYPE_GUID, BODY_TO_COMPONENT_TYPE_GUID]
            .iter()
            .any(|guid| guid.eq_ignore_ascii_case(design_type.type_guid.as_str()))
    }) {
        let pastes = PASTE_BODIES_TYPE_GUID.eq_ignore_ascii_case(design_type.type_guid.as_str());
        for &entity in design_type.entities.values() {
            let Some((scope, owner)) = u32::try_from(entity)
                .ok()
                .and_then(|record| parse_timeline_body_owner(bytes, records, record, pastes))
            else {
                continue;
            };
            owners.entry(scope).or_default().push(owner);
        }
    }
    for named in owners.values_mut() {
        named.sort_by_key(|owner| owner.record);
        named.dedup_by_key(|owner| owner.record);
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
    // The object's frame ends at its next same-index header.
    let end = offsets.iter().copied().find(|offset| *offset > start);
    let bytes = match end {
        Some(end) => bytes.get(..end)?,
        None => bytes,
    };
    let count_at = if bytes
        .get(start + owner_prefix::ZERO_RUN_10..start + owner_prefix::BODY_COUNT)?
        == [0; 10]
    {
        start + owner_prefix::BODY_COUNT
    } else if bytes
        .get(start + owner_marked_prefix::ZERO_RUN_9..start + owner_marked_prefix::MARKER)?
        == [0; 9]
        && bytes.get(start + owner_marked_prefix::MARKER) == Some(&1)
        && bytes
            .get(start + owner_marked_prefix::ZERO_U32..start + owner_marked_prefix::BODY_COUNT)?
            == [0; 4]
    {
        start + owner_marked_prefix::BODY_COUNT
    } else {
        return None;
    };
    let body_count = usize::try_from(View::u32_le_at(bytes, count_at)?).ok()?;
    if body_count == 0 {
        return None;
    }
    let groups_at = count_at + 4;
    let mut cursor = groups_at;
    for _ in 0..body_count {
        crate::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
    }
    let reference_offset = u64::try_from(cursor.checked_add(1)?).ok()?;
    let (scope, _) = crate::bytes::take_reference(bytes, &mut cursor)?.into_local()?;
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

/// Read the counted GUID pair of each pasted body after the body runs: the
/// first GUID of each pair and the offset of its code units.
fn paste_source_pairs(bytes: &[u8], at: usize, body_count: usize) -> Option<Vec<PasteGuidPair>> {
    if bytes.get(at + paste_pairs::MARKER) != Some(&1)
        || bytes.get(at + paste_pairs::ZERO_RUN_4..at + paste_pairs::PAIR_COUNT)? != [0; 4]
        || usize::try_from(View::u32_le_at(bytes, at + paste_pairs::PAIR_COUNT)?).ok()?
            != body_count
    {
        return None;
    }
    let mut cursor = at + paste_pairs::LEN;
    let mut guid = || {
        let (guid, after) =
            crate::bytes::lp_utf16_bounded(bytes, cursor, GUID_CODE_UNITS..=GUID_CODE_UNITS)
                .filter(|(guid, _)| crate::bytes::is_guid_prefix(guid))?;
        let code_units = u64::try_from(after - 2 * GUID_CODE_UNITS).ok()?;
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

/// One GUID pair of a paste: the browser-node GUID of the source body and the
/// scene-node GUID that the copy's body presentation stores.
struct PasteGuidPair {
    source: String,
    source_offset: u64,
    copy: String,
}

/// The joins that name the source and the copy of each pasted body.
#[derive(Default)]
pub(super) struct PasteNodes {
    /// Browser-node GUID, in lower case, to the Design entity suffix of the
    /// node; `None` when two typed browser-node frames store the GUID.
    pub(super) sources: HashMap<String, Option<u64>>,
    /// Body-presentation entity to the scene-node GUID it stores, in lower
    /// case.
    pub(super) copies: HashMap<u64, String>,
    /// Body group to the source body that its one member selects.
    pub(super) groups: HashMap<u64, DesignPasteSource>,
}

/// The source of each pasted body, in the order of the scope's body runs.
/// Each pair's copy GUID names the copy's parameter-body presentation, and
/// every pair joins one distinct copy and one source. The one pair of a
/// one-body scope belongs to its body.
fn paste_sources(
    pairs: Vec<PasteGuidPair>,
    parameter_bodies: &[DesignBaseFeatureEntry<u64>],
    nodes: &PasteNodes,
) -> Option<Vec<DesignPasteSource>> {
    let mut sources = vec![None; parameter_bodies.len()];
    let single = parameter_bodies.len() == 1;
    for pair in pairs {
        let copy = pair.copy.to_ascii_lowercase();
        let mut copies = parameter_bodies.iter().enumerate().filter(|(_, body)| {
            single
                || nodes
                    .copies
                    .get(&body.value)
                    .is_some_and(|guid| *guid == copy)
        });
        let (ordinal, _) = copies.next()?;
        if copies.next().is_some() {
            return None;
        }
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

/// The owned construction of the first object, in record order, whose owned
/// runs read. Several objects add a loss and leave the copy sources empty; a
/// paste object without a paired header and copy sources that do not resolve
/// each add a loss.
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
                .collect::<Vec<_>>()
                .join(", "),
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
    let moved = match owner
        .tail
        .filter(|_| owner.pastes && !owner.keeps_sources)
    {
        None => Vec::new(),
        Some(span) => {
            moved_bodies::read(stream.window(), owner, span).unwrap_or_else(|| {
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

/// The source of each copy of a paste object that keeps its sources: the
/// source that its GUID pair names, else the one that its body group selects.
/// `runs_end` is the offset after the body runs of `scope`.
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
    use crate::records::feature::base_feature::DesignBaseFeatureResults;
    if scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || bytes
            .get(start + wide_zero_body::ZERO_RUN_9..start + wide_zero_body::ZERO_BODY_MARKER)?
            != [0; 9]
        || bytes.get(start + wide_zero_body::ZERO_BODY_MARKER) != Some(&1)
        || bytes.get(
            start + wide_zero_body::ZERO_RUN_15..start + wide_zero_body::SHARED_METADATA_MARKER,
        )? != [0; 15]
        || bytes.get(start + wide_zero_body::SHARED_METADATA_MARKER) != Some(&1)
        || bytes.get(
            start + wide_zero_body::ZERO_PADDING_8..start + wide_zero_body::GUID_CODE_UNIT_COUNT,
        )? != [0; 8]
        || View::u32_le_at(bytes, start + wide_zero_body::GUID_CODE_UNIT_COUNT)? != 36
    {
        return None;
    }
    let metadata_record = u32::try_from(View::u64_le_at(
        bytes,
        start + wide_zero_body::SHARED_METADATA_RECORD,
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
    Some(DesignBaseFeatureConstruction::ResultBodies {
        null_reference_flag_offset: None,
        repeats_body_suffixes: false,
        bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
        metadata_record,
        metadata_record_offset: scope.byte_offset()
            + u64::try_from(wide_zero_body::SHARED_METADATA_RECORD).ok()?,
        metadata_field: bytes
            .get(
                start + wide_zero_body::SHARED_METADATA_FIELD
                    ..start + wide_zero_body::ZERO_PADDING_8,
            )?
            .to_vec()
            .into(),
    })
}

/// Read the zero-body frame with a twelve-byte zero run before its GUID count
/// and no property block.
fn exact_wide_shifted_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    if bytes
        .get(start + shifted_zero_body::ZERO_RUN_9..start + shifted_zero_body::ZERO_BODY_MARKER)?
        != [0; 9]
        || bytes.get(start + shifted_zero_body::ZERO_BODY_MARKER) != Some(&1)
        || bytes.get(
            start + shifted_zero_body::ZERO_RUN_15
                ..start + shifted_zero_body::SHARED_METADATA_MARKER,
        )? != [0; 15]
    {
        return None;
    }
    shifted_zero_body_construction(bytes, scope, start)
}

/// Read the zero-body frame that stores a `TagBodyBasedOnFaces` property block.
fn exact_property_zero_body_base_feature(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    if bytes
        .get(start + property_zero_body::ZERO_RUN_9..start + property_zero_body::PROPERTY_BLOCK)?
        != [0; 9]
        || !is_body_based_on_faces(bytes, start + property_zero_body::PROPERTY_BLOCK)
        || bytes.get(
            start + property_zero_body::ZERO_RUN_4..start + property_zero_body::ZERO_BODY_MARKER,
        )? != [0; 4]
        || bytes.get(start + property_zero_body::ZERO_BODY_MARKER) != Some(&1)
        || bytes.get(
            start + property_zero_body::ZERO_RUN_6
                ..start + property_zero_body::SHARED_METADATA_MARKER,
        )? != [0; 6]
    {
        return None;
    }
    shifted_zero_body_construction(
        bytes,
        scope,
        start + property_zero_body::SHARED_METADATA_MARKER
            - shifted_zero_body::SHARED_METADATA_MARKER,
    )
}

/// Read a zero-body frame from its shared-metadata marker on, where the marker
/// is at its offset in the shifted wide form counted from `base`.
fn shifted_zero_body_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
    base: usize,
) -> Option<DesignBaseFeatureConstruction> {
    use crate::records::feature::base_feature::DesignBaseFeatureResults;
    if scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || bytes.get(base + shifted_zero_body::SHARED_METADATA_MARKER) != Some(&1)
        || bytes.get(
            base + shifted_zero_body::ZERO_PADDING_12
                ..base + shifted_zero_body::GUID_CODE_UNIT_COUNT,
        )? != [0; 12]
        || View::u32_le_at(bytes, base + shifted_zero_body::GUID_CODE_UNIT_COUNT)? != 36
    {
        return None;
    }
    let metadata_record = u32::try_from(View::u64_le_at(
        bytes,
        base + shifted_zero_body::SHARED_METADATA_RECORD,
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
    if bytes.get(base + shifted_zero_body::ZERO_RUN_3..base + shifted_zero_body::REFERENCE_COUNT)?
        != [0; 3]
        || View::u32_le_at(bytes, base + shifted_zero_body::REFERENCE_COUNT)?
            != shifted_zero_body::REFERENCE_COUNT_VALUE
        || bytes.get(base + shifted_zero_body::SCOPE_REFERENCE_MARKER)
            != Some(&shifted_zero_body::SCOPE_REFERENCE_MARKER_VALUE)
        || View::u32_le_at(bytes, base + shifted_zero_body::SCOPE_REFERENCE_RECORD)?
            != metadata_record
        || bytes.get(
            base + shifted_zero_body::SCOPE_REFERENCE_FIELD
                ..base + shifted_zero_body::HISTORY_STATE,
        )? != [0; 6]
    {
        return None;
    }
    let history_state = match View::u32_le_at(bytes, base + shifted_zero_body::HISTORY_STATE)? {
        u32::MAX => None,
        state => Some(i64::from(state)),
    };
    if history_state != scope.history_state_id() {
        return None;
    }
    let kind_units = View::u32_le_at(bytes, base + shifted_zero_body::KIND_LENGTH)?;
    let ordinal_offset = base
        .checked_add(shifted_zero_body::KIND_LENGTH)?
        .checked_add(4)?
        .checked_add(usize::try_from(kind_units.checked_mul(2)?).ok()?)?;
    if View::u32_le_at(bytes, ordinal_offset)? != scope.feature_ordinal.get() {
        return None;
    }
    Some(DesignBaseFeatureConstruction::ResultBodies {
        null_reference_flag_offset: None,
        repeats_body_suffixes: false,
        bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
        metadata_record,
        metadata_record_offset: u64::try_from(base + shifted_zero_body::SHARED_METADATA_RECORD)
            .ok()?,
        metadata_field: bytes
            .get(
                base + shifted_zero_body::SHARED_METADATA_FIELD
                    ..base + shifted_zero_body::ZERO_PADDING_12,
            )?
            .to_vec()
            .into(),
    })
}

/// Body entity suffixes of each Base Feature in one Design `BulkStream` whose
/// ordinary result run stores `1` in the byte before its shared metadata record.
pub(crate) fn flagged_base_feature_body_entities(
    bytes: &[u8],
    metadata: &crate::metastream::MetaStream,
) -> Result<std::collections::HashSet<u64>, CodecError> {
    let records = crate::metastream::IndexedRecordOffsets::build(bytes);
    let mut entities = std::collections::HashSet::new();
    for header in super::parameter_scope::parameter_scope_candidate_headers(bytes, &records)? {
        let type_guid = header
            .class_tag
            .as_str()
            .parse::<usize>()
            .ok()
            .and_then(|tag| tag.checked_sub(256))
            .and_then(|ordinal| metadata.types.get(ordinal))
            .map(|row| row.type_guid.as_str());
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
        if let Some((construction, true)) = exact_base_feature_construction_flagged(bytes, &scope)?
        {
            entities.extend(construction.body_entity_suffixes());
        }
    }
    Ok(entities)
}

pub(super) fn exact_base_feature_construction(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    exact_base_feature_construction_flagged(bytes, scope).map(|found| found.map(|(value, _)| value))
}

/// The construction of a Base Feature scope and whether its ordinary result-run
/// form stores `1` in the byte before the shared metadata record.
pub(in crate::design::decode) fn exact_base_feature_construction_flagged(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Result<Option<(DesignBaseFeatureConstruction, bool)>, CodecError> {
    use crate::records::feature::base_feature::{
        DesignBaseFeatureEntry, DesignBaseFeatureResultBody, DesignBaseFeatureResults,
    };
    let mut edited = false;
    let edited_flag = &mut edited;
    if scope.kind() != scope::DesignFeatureKind::BaseFeature {
        return Ok(None);
    }
    if let Some(snapshot) = exact_base_feature_body_snapshot(bytes, scope)? {
        return Ok(Some((snapshot, false)));
    }
    if let Some(value) = exact_base_feature_legacy_body_based_on_faces(bytes, scope)? {
        return Ok(Some((value, false)));
    }
    if let Some(value) = exact_base_feature_direct_body_based_on_faces(bytes, scope)? {
        return Ok(Some((value, false)));
    }
    (|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        if let Some(construction) = exact_typed_zero_body_base_feature(bytes, scope, start) {
            return Some(Ok(construction));
        }
        // Another kind name can give a frame of another form this length.
        if scope.frame_length() == 267 && kind_length(bytes, scope) == ENGLISH_KIND_LENGTH {
            return Some(Ok(DesignBaseFeatureConstruction::ResultBodies {
                null_reference_flag_offset: None,
                repeats_body_suffixes: false,
                bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
                metadata_record: View::u32_le_at(
                    bytes,
                    usize::try_from(scope.byte_offset()).ok()? + 37,
                )?,
                metadata_record_offset: scope.byte_offset() + 37,
                metadata_field: bytes.get(start + 45..start + 51)?.to_vec().into(),
            }));
        }
        let legacy_290_261 =
            scope.class_tag.as_str() == "290" && scope.paired_class_tag.as_str() == "261";
        let legacy_360_258 =
            scope.class_tag.as_str() == "360" && scope.paired_class_tag.as_str() == "258";
        let legacy_444_263 =
            scope.class_tag.as_str() == "444" && scope.paired_class_tag.as_str() == "263";
        let zero_body_length = length_without_kind(bytes, scope)?;
        let short_zero_body = zero_body_length + 1 == ZERO_BODY_LENGTH;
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
                start + legacy_zero_body::SHARED_METADATA_RECORD,
            )?)
            .ok()?;
            if bytes.get(
                start + legacy_zero_body::ZERO_RUN_9..start + legacy_zero_body::ZERO_BODY_MARKER,
            )? != [0; 9]
                || bytes.get(start + legacy_zero_body::ZERO_BODY_MARKER) != Some(&1)
                || bytes.get(
                    start + legacy_zero_body::ZERO_RUN_11
                        ..start + legacy_zero_body::SHARED_METADATA_MARKER,
                )? != [0; 11]
                || bytes.get(start + legacy_zero_body::SHARED_METADATA_MARKER) != Some(&1)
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
            if uuid_offset < start + legacy_zero_body::ZERO_PADDING_8 {
                return None;
            }
            if !bytes
                .get(start + legacy_zero_body::ZERO_PADDING_8..uuid_offset)?
                .iter()
                .all(|byte| *byte == 0)
            {
                return None;
            }
            return Some(Ok(DesignBaseFeatureConstruction::ResultBodies {
                null_reference_flag_offset: None,
                repeats_body_suffixes: false,
                bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
                metadata_record,
                metadata_record_offset: scope.byte_offset()
                    + u64::try_from(legacy_zero_body::SHARED_METADATA_RECORD).ok()?,
                metadata_field: bytes
                    .get(
                        start + legacy_zero_body::SHARED_METADATA_FIELD
                            ..start + legacy_zero_body::ZERO_PADDING_8,
                    )?
                    .to_vec()
                    .into(),
            }));
        }
        if let Some(construction) = exact_wide_zero_body_base_feature(bytes, scope, start) {
            return Some(Ok(construction));
        }
        if let Some(construction) = exact_wide_shifted_zero_body_base_feature(bytes, scope, start) {
            return Some(Ok(construction));
        }
        if let Some(construction) = exact_property_zero_body_base_feature(bytes, scope, start) {
            return Some(Ok(construction));
        }
        if legacy_444_263 && matches!(scope.frame_length(), 257 | 258) {
            if scope.byte_offset().checked_add(scope.frame_length())
                != Some(scope.paired_byte_offset())
                || scope.reference_members().len() != 1
                || scope.reference_count_offset()
                    != scope.byte_offset()
                        + u64::try_from(legacy_444_zero_body::REFERENCE_COUNT).ok()?
                || !scope
                    .reference_members()
                    .offsets()
                    .copied()
                    .eq([scope.byte_offset()
                        + u64::try_from(legacy_444_zero_body::SCOPE_REFERENCE_RECORD).ok()?])
                || scope.kind_offset()
                    != scope.byte_offset()
                        + u64::try_from(legacy_444_zero_body::KIND_LENGTH + 4).ok()?
            {
                return None;
            }
            let metadata_record = u32::try_from(View::u64_le_at(
                bytes,
                start + legacy_444_zero_body::SHARED_METADATA_RECORD,
            )?)
            .ok()?;
            let guid_end =
                fixed_guid_end(bytes, start + legacy_444_zero_body::GUID_CODE_UNIT_COUNT)?;
            if bytes.get(
                start + legacy_444_zero_body::ZERO_RUN_9
                    ..start + legacy_444_zero_body::ZERO_BODY_MARKER,
            )? != [0; 9]
                || bytes.get(start + legacy_444_zero_body::ZERO_BODY_MARKER)
                    != Some(&legacy_444_zero_body::ZERO_BODY_MARKER_VALUE)
                || bytes.get(
                    start + legacy_444_zero_body::ZERO_RUN_11
                        ..start + legacy_444_zero_body::SHARED_METADATA_MARKER,
                )? != [0; 11]
                || bytes.get(start + legacy_444_zero_body::SHARED_METADATA_MARKER)
                    != Some(&legacy_444_zero_body::SHARED_METADATA_MARKER_VALUE)
                || !scope
                    .reference_members()
                    .values()
                    .copied()
                    .eq([metadata_record])
                || bytes.get(
                    start + legacy_444_zero_body::SHARED_METADATA_ZERO_TAIL
                        ..start + legacy_444_zero_body::GUID_CODE_UNIT_COUNT,
                )? != [0; 14]
                || guid_end != start + legacy_444_zero_body::ZERO_RUN_3
                || bytes.get(
                    start + legacy_444_zero_body::ZERO_RUN_3
                        ..start + legacy_444_zero_body::REFERENCE_COUNT,
                )? != [0; 3]
                || View::u32_le_at(bytes, start + legacy_444_zero_body::REFERENCE_COUNT)?
                    != legacy_444_zero_body::REFERENCE_COUNT_VALUE
                || bytes.get(start + legacy_444_zero_body::SCOPE_REFERENCE_MARKER)
                    != Some(&legacy_444_zero_body::SCOPE_REFERENCE_MARKER_VALUE)
                || View::u32_le_at(bytes, start + legacy_444_zero_body::SCOPE_REFERENCE_RECORD)?
                    != metadata_record
                || bytes.get(
                    start + legacy_444_zero_body::SCOPE_REFERENCE_FIELD
                        ..start + legacy_444_zero_body::HISTORY_STATE_ID,
                )? != [0; 6]
                || View::u32_le_at(bytes, start + legacy_444_zero_body::KIND_LENGTH)?
                    != legacy_444_zero_body::KIND_LENGTH_VALUE
            {
                return None;
            }
            return Some(Ok(DesignBaseFeatureConstruction::ResultBodies {
                null_reference_flag_offset: None,
                repeats_body_suffixes: false,
                bodies: DesignBaseFeatureResults::WithoutRepeatedFields(Vec::new()),
                metadata_record,
                metadata_record_offset: scope.byte_offset()
                    + u64::try_from(legacy_444_zero_body::SHARED_METADATA_RECORD).ok()?,
                metadata_field: bytes
                    .get(
                        start + legacy_444_zero_body::SHARED_METADATA_ZERO_TAIL
                            ..start + legacy_444_zero_body::GUID_CODE_UNIT_COUNT,
                    )?
                    .to_vec()
                    .into(),
            }));
        }
        if bytes.get(start + result_body::ZERO_RUN_8..start + result_body::BODY_COUNT_MARKER)?
            != [0; 8]
            || bytes.get(start + result_body::BODY_COUNT_MARKER) != Some(&1)
        {
            return None;
        }
        let combined_count = usize::try_from(View::u32_le_at(
            bytes,
            start + result_body::COMBINED_BODY_REFERENCE_COUNT,
        )?)
        .ok()?;
        if combined_count > 200_000 || combined_count % 2 != 0 {
            return None;
        }
        let body_count = combined_count / 2;
        let body_run_length = u64::try_from(body_count.checked_mul(52)?).ok()?;
        let ordinary = matches!(
            scope.kind_offset().checked_sub(scope.byte_offset())?,
            kind if kind == 169 + body_run_length || kind == 165 + body_run_length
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
        let count_field = start
            + result_body::LEN
            + body_count
                .checked_mul(2)?
                .checked_mul(result_body_entry::LEN)?;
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
        let expanded = class_expanded || unclassed_count == Some(UnclassedResultBodyCount::Passive);
        let compact =
            class_compact || unclassed_count == Some(UnclassedResultBodyCount::BodySuffix);
        // Length for no bodies, and whether the 76-byte scope tail can end it.
        let base_length = if legacy_290_261 {
            Some((261, false))
        } else if expanded || compact || legacy_444_263 {
            Some((262, true))
        } else {
            None
        };
        // The ordinary form is measured to its scope kind, which the fixed
        // scope tail of either length follows; the kind position selects the
        // width of its metadata field.
        let ordinary_metadata_width = match base_length {
            Some((base_length, short_tail)) => {
                let length = length_without_kind(bytes, scope)?;
                let expected = base_length - ENGLISH_KIND_LENGTH + body_run_length;
                let short = short_tail && length + 1 == expected && has_short_tail(bytes, scope);
                if length != expected && !short {
                    return None;
                }
                None
            }
            None => match scope.kind_offset().checked_sub(scope.byte_offset())? {
                kind if kind == 169 + body_run_length => Some(6),
                kind if kind == 165 + body_run_length => Some(2),
                _ => return None,
            },
        };
        let mut cursor = start + result_body::LEN;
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
            if bytes.get(cursor) != Some(&1)
                || bytes.get(cursor + 1..cursor + 7) != Some(&[0; 6])
                || usize::try_from(View::u32_le_at(bytes, cursor + 7)?).ok()? != body_count
            {
                return None;
            }
            cursor += 11;
        } else if legacy_444_263 {
            if bytes.get(cursor + compact_count::COUNT_MARKER) != Some(&1)
                || bytes
                    .get(cursor + compact_count::ZERO_RUN_5..cursor + compact_count::REPEAT_MARKER)
                    != Some(&[0; 5])
                || bytes.get(cursor + compact_count::REPEAT_MARKER) != Some(&0)
                || usize::try_from(View::u32_le_at(bytes, cursor + compact_count::BODY_COUNT)?)
                    .ok()?
                    != body_count
            {
                return None;
            }
            cursor += compact_count::LEN;
        } else if compact {
            if bytes.get(cursor + compact_count::COUNT_MARKER) != Some(&1)
                || bytes
                    .get(cursor + compact_count::ZERO_RUN_5..cursor + compact_count::REPEAT_MARKER)
                    != Some(&[0; 5])
                || bytes.get(cursor + compact_count::REPEAT_MARKER) != Some(&1)
                || usize::try_from(View::u32_le_at(bytes, cursor + compact_count::BODY_COUNT)?)
                    .ok()?
                    != body_count
            {
                return None;
            }
            cursor += compact_count::LEN;
        } else {
            if marked_null_reference_flag(bytes, cursor)? {
                null_reference_flag_offset =
                    Some(u64::try_from(cursor + null_count::NULL_REFERENCE_FLAG).ok()?);
            }
            if usize::try_from(View::u32_le_at(bytes, cursor + null_count::BODY_COUNT)?).ok()?
                != body_count
            {
                return None;
            }
            cursor += null_count::LEN;
        }
        let repeated_value = |ordinal: usize| {
            View::u32_le_at(
                bytes,
                cursor + ordinal * compact_entry::LEN + compact_entry::BODY_ENTITY_SUFFIX,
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
            if bytes.get(cursor + compact_entry::BODY_MARKER) != Some(&1)
                || View::u32_le_at(bytes, cursor + compact_entry::BODY_ENTITY_SUFFIX)? != expected
            {
                return None;
            }
            repeated_reference_fields.push(
                bytes
                    .get(cursor + compact_entry::BODY_FIELD..cursor + compact_entry::LEN)?
                    .try_into()
                    .ok()?,
            );
            cursor += compact_entry::LEN;
        }
        let result_run_flag = *bytes.get(cursor)?;
        if result_run_flag > u8::from(ordinary_metadata_width.is_some()) {
            return None;
        }
        cursor += 1;
        if bytes.get(cursor) != Some(&1) {
            return None;
        }
        let metadata_record = u32::try_from(View::u64_le_at(bytes, cursor + 1)?).ok()?;
        let metadata_record_offset = u64::try_from(cursor + 1).ok()?;
        let metadata_field_width = ordinary_metadata_width.unwrap_or(2);
        let metadata_field = bytes
            .get(cursor + 9..cursor + 9 + metadata_field_width)?
            .to_vec();
        cursor += 9 + metadata_field_width;
        if usize::try_from(View::u32_le_at(bytes, cursor)?).ok()? != body_count {
            return None;
        }
        cursor += 4;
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
            let result = DesignBaseFeatureEntry {
                value: View::u32_le_at(bytes, cursor + 1)?,
                offset: u64::try_from(cursor + 1).ok()?,
                field: bytes.get(cursor + 5..cursor + 11)?.try_into().ok()?,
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
            cursor += 11;
        }
        let uuid_offset = usize::try_from(scope.kind_offset())
            .ok()?
            .checked_sub(102)?;
        let admitted = cursor <= uuid_offset
            && bytes
                .get(cursor..uuid_offset)
                .is_some_and(|padding| padding.iter().all(|byte| *byte == 0));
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
        admitted.then_some(Ok(DesignBaseFeatureConstruction::ResultBodies {
            null_reference_flag_offset,
            repeats_body_suffixes,
            bodies,
            metadata_record,
            metadata_record_offset,
            metadata_field: metadata_field.into(),
        }))
    })()
    .transpose()
    .map(|construction| {
        construction.map(|value| (value, edited)).or_else(|| {
            usize::try_from(scope.byte_offset())
                .ok()
                .and_then(|start| exact_suffix_result_bodies(bytes, scope, start))
                .map(|value| (value, false))
        })
    })
    .and_then(|construction| match construction {
        Some(construction) => Ok(Some(construction)),
        None => usize::try_from(scope.byte_offset())
            .ok()
            .and_then(|start| exact_typed_result_bodies(bytes, scope, start))
            .transpose(),
    })
}

/// Distance from the LP-UTF16 GUID length of the scope tail to its reference
/// count.
const TYPED_RESULT_BODY_GUID_BEFORE_REFERENCE_COUNT: u64 = 79;
/// Distance from the reference count to the scope kind with one typed
/// reference in the table: the count, the reference, and eight bytes.
const TYPED_RESULT_BODY_KIND_AFTER_REFERENCE_COUNT: u64 = 12 + 51;

/// The 51-byte typed local reference at `at`: its u64 target and type GUID.
fn typed_local_target(bytes: &[u8], at: usize) -> Option<(u64, &str)> {
    use crate::bytes::{take_reference, TYPED_LOCAL_REFERENCE_LEN};
    let mut next = at;
    let (target, guid) = take_reference(bytes, &mut next)?.into_local()?;
    (next.checked_sub(at)? == TYPED_LOCAL_REFERENCE_LEN).then_some(())?;
    Some((target, guid?))
}

/// One 55-byte body-run element: a typed Body reference and its member.
fn typed_body_run_entry(bytes: &[u8], cursor: &mut usize) -> Option<DesignBaseFeatureEntry<u64>> {
    use crate::layout::timeline_owned_base_feature_typed_body_entry as typed_row;
    let at = *cursor;
    let (target, guid) = typed_local_target(bytes, at)?;
    if !guid.eq_ignore_ascii_case(crate::records::presentation::BODY_PRESENTATION_TYPE_GUID) {
        return None;
    }
    let end = at.checked_add(typed_row::LEN)?;
    let field =
        local_reference_field(bytes.get(at.checked_add(typed_row::REFERENCE_FIELD)?..end)?)?;
    *cursor = end;
    Some(DesignBaseFeatureEntry {
        value: target,
        offset: u64::try_from(at.checked_add(typed_row::REFERENCE_VALUE)?).ok()?,
        field,
    })
}

/// One 51-byte typed reference without a member: its u32 target, its offset
/// and its type GUID.
fn typed_plain_entry<'a>(
    bytes: &'a [u8],
    cursor: &mut usize,
) -> Option<(DesignBaseFeatureEntry<u32>, &'a str)> {
    use crate::bytes::TYPED_LOCAL_REFERENCE_LEN;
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

/// The length of a `TagBodyBasedOnFaces` property block with its marker.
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
) -> Option<Result<(DesignBaseFeatureConstruction, bool), CodecError>> {
    use crate::records::feature::base_feature::{
        DesignBaseFeatureResultBody, DesignBaseFeatureResults,
    };
    if scope.kind() != scope::DesignFeatureKind::BaseFeature
        || scope.byte_offset().checked_add(scope.frame_length()) != Some(scope.paired_byte_offset())
        || scope
            .kind_offset()
            .checked_sub(scope.reference_count_offset())
            != Some(TYPED_RESULT_BODY_KIND_AFTER_REFERENCE_COUNT)
        || bytes.get(start + result_body::ZERO_RUN_8..start + result_body::BODY_COUNT_MARKER)?
            != [0; 8]
        || bytes.get(start + result_body::BODY_COUNT_MARKER) != Some(&1)
    {
        return None;
    }
    let combined = usize::try_from(View::u32_le_at(
        bytes,
        start + result_body::COMBINED_BODY_REFERENCE_COUNT,
    )?)
    .ok()?;
    if combined == 0 || combined > 200_000 || combined % 2 != 0 {
        return None;
    }
    let body_count = combined / 2;
    let mut cursor = start + result_body::LEN;
    let mut first_run = Vec::new();
    for _ in 0..body_count {
        first_run.push(typed_body_run_entry(bytes, &mut cursor)?);
    }
    let mut second_run = Vec::new();
    for _ in 0..body_count {
        second_run.push(typed_body_run_entry(bytes, &mut cursor)?);
    }
    let property_offset = is_body_based_on_faces(bytes, cursor).then(|| {
        cursor + class_377::TAG_BODY_BASED_ON_FACES_VALUE
            - class_377::TAG_BODY_BASED_ON_FACES_MARKER
    });
    let mut null_reference_flag_offset = None;
    if property_offset.is_some() {
        cursor += BODY_BASED_ON_FACES_PROPERTY_LENGTH;
        if body_count != 1
            || bytes.get(cursor) != Some(&class_377::PARAMETER_REFERENCE_GROUP_MARKER_VALUE)
            || View::u32_le_at(bytes, cursor + 1)?
                != class_377::PARAMETER_REFERENCE_GROUP_COUNT_VALUE
        {
            return None;
        }
        cursor +=
            class_377::PARAMETER_REFERENCE_MARKER - class_377::PARAMETER_REFERENCE_GROUP_MARKER;
    } else {
        if bytes.get(cursor + compact_count::COUNT_MARKER) != Some(&1)
            || bytes
                .get(cursor + compact_count::ZERO_RUN_5..cursor + compact_count::REPEAT_MARKER)?
                != [0; 5]
            || usize::try_from(View::u32_le_at(bytes, cursor + compact_count::BODY_COUNT)?).ok()?
                != body_count
        {
            return None;
        }
        match bytes.get(cursor + compact_count::REPEAT_MARKER)? {
            0 => {}
            1 => {
                null_reference_flag_offset =
                    Some(u64::try_from(cursor + compact_count::REPEAT_MARKER).ok()?);
            }
            _ => return None,
        }
        cursor += compact_count::LEN;
    }
    let mut repeated_run = Vec::new();
    for _ in 0..body_count {
        let (repeated, guid) = typed_plain_entry(bytes, &mut cursor)?;
        if !guid.eq_ignore_ascii_case(crate::records::presentation::BODY_PRESENTATION_TYPE_GUID) {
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
    cursor += 1;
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
    let metadata_field = bytes.get(metadata_at + 49..cursor)?.to_vec();
    if usize::try_from(View::u32_le_at(bytes, cursor)?).ok()? != body_count {
        return None;
    }
    cursor += 4;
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
    if bytes
        .get(cursor..uuid_offset)?
        .iter()
        .any(|byte| *byte != 0)
    {
        return None;
    }
    let mut rows = rows.into_iter();
    let first = rows.next()?;
    if let Some(property_offset) = property_offset {
        let (envelope_guid, _) = match fixed_relaxed_guid_text(bytes, uuid_offset) {
            Ok(guid) => guid?,
            Err(error) => return Some(Err(error)),
        };
        let (row, _) = first;
        return Some(Ok((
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
                envelope_guid_offset: u64::try_from(uuid_offset + 4).ok()?,
                tag_body_based_on_faces_offset: u64::try_from(property_offset).ok()?,
            },
            result_run_flag == 1,
        )));
    }
    Some(Ok((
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
    )))
}

/// Kind-offset increase per body of a suffix result-body frame: one entity
/// entry, one repeated entry and one result entry.
const SUFFIX_RESULT_BODY_KIND_STRIDE: usize = 37;
/// Kind offset of a suffix result-body frame less one stride per body.
const SUFFIX_RESULT_BODY_KIND_BASE: usize = 169;
/// Distance from the end of the zero tail to the scope kind.
const SUFFIX_RESULT_BODY_TAIL_END_BEFORE_KIND: usize = 102;

/// The suffix result-body form: u32 `N` at offset 20, `N` body entries, the
/// marked null reference, u32 `N`, the repeated body suffixes, one zero byte,
/// the metadata record with a six-byte field, u32 `N`, and `N` result entries.
fn exact_suffix_result_bodies(
    bytes: &[u8],
    scope: &DesignParameterScope,
    start: usize,
) -> Option<DesignBaseFeatureConstruction> {
    if scope.kind() != scope::DesignFeatureKind::BaseFeature
        || bytes.get(start + suffix_layout::ZERO_RUN_8..start + suffix_layout::BODY_COUNT_MARKER)?
            != [0; 8]
        || bytes.get(start + suffix_layout::BODY_COUNT_MARKER) != Some(&1)
    {
        return None;
    }
    let body_count =
        usize::try_from(View::u32_le_at(bytes, start + suffix_layout::BODY_COUNT)?).ok()?;
    let kind_offset =
        usize::try_from(scope.kind_offset().checked_sub(scope.byte_offset())?).ok()?;
    if body_count == 0
        || kind_offset
            != SUFFIX_RESULT_BODY_KIND_BASE
                .checked_add(body_count.checked_mul(SUFFIX_RESULT_BODY_KIND_STRIDE)?)?
    {
        return None;
    }
    let mut cursor = start + suffix_layout::BODY_MARKER;
    let mut bodies = Vec::new();
    for _ in 0..body_count {
        bodies.push(read_base_feature_entry_at(bytes, &mut cursor)?);
    }
    let flagged = marked_null_reference_flag(bytes, cursor)?;
    let null_reference_flag_offset = if flagged {
        Some(u64::try_from(cursor + null_count::NULL_REFERENCE_FLAG).ok()?)
    } else {
        None
    };
    if usize::try_from(View::u32_le_at(bytes, cursor + null_count::BODY_COUNT)?).ok()? != body_count
    {
        return None;
    }
    cursor += null_count::LEN;
    let mut repeated_fields = Vec::new();
    for body in &bodies {
        if body.value == 0
            || bytes.get(cursor + compact_entry::BODY_MARKER) != Some(&1)
            || u64::from(View::u32_le_at(
                bytes,
                cursor + compact_entry::BODY_ENTITY_SUFFIX,
            )?) != body.value
        {
            return None;
        }
        let field: [u8; 6] = bytes
            .get(cursor + compact_entry::BODY_FIELD..cursor + compact_entry::LEN)?
            .try_into()
            .ok()?;
        repeated_fields.push(field.into());
        cursor += compact_entry::LEN;
    }
    if bytes.get(cursor) != Some(&0) || bytes.get(cursor + 1) != Some(&1) {
        return None;
    }
    cursor += 1;
    let metadata_record = u32::try_from(View::u64_le_at(bytes, cursor + 1)?).ok()?;
    let metadata_record_offset = u64::try_from(cursor + 1).ok()?;
    let metadata_field = bytes.get(cursor + 9..cursor + 15)?.to_vec();
    cursor += 15;
    if usize::try_from(View::u32_le_at(bytes, cursor)?).ok()? != body_count {
        return None;
    }
    cursor += 4;
    let mut results = Vec::new();
    for _ in 0..body_count {
        if bytes.get(cursor) != Some(&1) {
            return None;
        }
        results.push(DesignBaseFeatureEntry {
            value: View::u32_le_at(bytes, cursor + 1)?,
            offset: u64::try_from(cursor + 1).ok()?,
            field: bytes.get(cursor + 5..cursor + 11)?.try_into().ok()?,
        });
        cursor += 11;
    }
    let tail_end = start
        .checked_add(kind_offset)?
        .checked_sub(SUFFIX_RESULT_BODY_TAIL_END_BEFORE_KIND)?;
    if bytes.get(cursor..tail_end)?.iter().any(|byte| *byte != 0) {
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
) -> Result<Option<DesignBaseFeatureConstruction>, CodecError> {
    (|| {
        // Fixed prefix, linkage and GUID blocks, generic scope prefix, kind
        // prefix, ordinal, and closing tail; the kind payload adds 2L bytes.
        const FIXED_FRAME_LENGTH: u64 = 431;
        if scope.class_tag.as_str() != "314"
            || scope.paired_class_tag.as_str() != "259"
            || scope.reference_members().len() != 1
        {
            return None;
        }
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let body_count =
            usize::try_from(View::u32_le_at(bytes, start + snapshot::BODY_COUNT)?).ok()?;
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
            || bytes.get(start + snapshot::ZERO_RUN_8..start + snapshot::BODY_COUNT_MARKER)?
                != [0; 8]
            || bytes.get(start + snapshot::BODY_COUNT_MARKER) != Some(&1)
        {
            return None;
        }
        let mut cursor = start + snapshot::LEN;
        let mut bodies = Vec::new();
        for _ in 0..body_count {
            if bytes.get(cursor) != Some(&1) {
                return None;
            }
            bodies.push(
                crate::records::feature::base_feature::DesignBaseFeatureEntry {
                    value: View::u64_le_at(bytes, cursor + snapshot_entry::BODY_ENTITY_SUFFIX)?,
                    offset: u64::try_from(cursor + snapshot_entry::BODY_ENTITY_SUFFIX).ok()?,
                    field: local_reference_field(bytes.get(
                        cursor + snapshot_entry::BODY_ENTITY_FIELD..cursor + snapshot_entry::LEN,
                    )?)?,
                },
            );
            cursor += snapshot_entry::LEN;
        }
        let preamble = bytes.get(cursor..cursor + snapshot_expanded_preamble::LEN)?;
        let packed_guid_preamble = if preamble == [1, 0, 0, 0, 0, 1, 0, 0, 0] {
            true
        } else if preamble[..snapshot_compact_preamble::LEN] == [1, 0, 0, 0, 1, 0, 0, 0] {
            false
        } else {
            return None;
        };
        cursor += if packed_guid_preamble {
            snapshot_expanded_preamble::LEN
        } else {
            snapshot_compact_preamble::LEN
        };
        let first_guid_offset = cursor + snapshot_guid::GUID_UTF16;
        let (first_guid, after_first_guid) = match fixed_relaxed_guid_text(bytes, cursor) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let second_guid_offset = after_first_guid + snapshot_guid::GUID_UTF16;
        let (second_guid, after_second_guid) =
            match fixed_relaxed_guid_text(bytes, after_first_guid) {
                Ok(Some(value)) => value,
                Ok(None) => return None,
                Err(error) => return Some(Err(error)),
            };
        // The nine-byte preamble carries the linkage anchor in the final zero
        // byte of the second GUID's UTF-16 payload. Keep the full GUID for the
        // native record, but anchor the fixed tail at that shared byte.
        let after_guids = if packed_guid_preamble {
            after_second_guid.checked_sub(1)?
        } else {
            after_second_guid
        };
        if bytes.get(after_guids..after_guids + snapshot_tail::FIRST_BODY_MARKER)?
            != [0, 0, 1, 1, 0, 0, 0]
            || bytes.get(after_guids + snapshot_tail::FIRST_BODY_MARKER) != Some(&1)
            || View::u64_le_at(bytes, after_guids + snapshot_tail::FIRST_BODY_ENTITY_SUFFIX)?
                != bodies.first()?.value
            || bytes.get(
                after_guids + snapshot_tail::ZERO_RUN_3
                    ..after_guids + snapshot_tail::LINKAGE_MARKER,
            )? != [0; 3]
            || bytes.get(after_guids + snapshot_tail::LINKAGE_MARKER) != Some(&1)
        {
            return None;
        }
        let linkage_record = u32::try_from(View::u64_le_at(
            bytes,
            after_guids + snapshot_tail::LINKAGE_RECORD,
        )?)
        .ok()?;
        if linkage_record != *scope.reference_members().values().next()?
            || bytes.get(
                after_guids + snapshot_tail::ZERO_RUN_6
                    ..after_guids + snapshot_tail::RELATION_COUNT,
            )? != [0; 6]
            || View::u32_le_at(bytes, after_guids + snapshot_tail::RELATION_COUNT)? != 1
            || bytes.get(after_guids + snapshot_tail::AUXILIARY_MARKER) != Some(&1)
        {
            return None;
        }
        let auxiliary_record = u32::try_from(View::u64_le_at(
            bytes,
            after_guids + snapshot_tail::AUXILIARY_RECORD,
        )?)
        .ok()?;
        if bytes.get(
            after_guids + snapshot_tail::TRAILING_ZERO_RUN_6
                ..after_guids + snapshot_tail::TRAILING_ZERO_RUN_4,
        )? != [0; 6]
            || bytes.get(
                after_guids + snapshot_tail::TRAILING_ZERO_RUN_4..after_guids + snapshot_tail::LEN,
            )? != [0; 4]
        {
            return None;
        }
        let third_guid_at = after_guids + snapshot_tail::LEN;
        let third_guid_offset = third_guid_at + snapshot_guid::GUID_UTF16;
        let (third_guid, after_third_guid) = match fixed_relaxed_guid_text(bytes, third_guid_at) {
            Ok(Some(value)) => value,
            Ok(None) => return None,
            Err(error) => return Some(Err(error)),
        };
        let reference_count_at = after_third_guid.checked_add(snapshot_scope::REFERENCE_COUNT)?;
        let reference_marker = after_third_guid.checked_add(snapshot_scope::REFERENCE_MARKER)?;
        let state_at = after_third_guid.checked_add(snapshot_scope::HISTORY_STATE_ID)?;
        let kind_at = after_third_guid.checked_add(snapshot_scope::KIND_CODE_UNIT_COUNT)?;
        if bytes.get(after_third_guid..reference_count_at)? != [0; 3]
            || View::u32_le_at(bytes, reference_count_at)? != 1
            || bytes.get(reference_marker) != Some(&1)
            || View::u32_le_at(bytes, reference_marker + 1)?
                != *scope.reference_members().values().next()?
            || bytes.get(reference_marker + 5..state_at)? != [0; 6]
            || scope.reference_count_offset() != u64::try_from(reference_count_at).ok()?
            || scope.reference_members().offsets().next().copied()
                != Some(u64::try_from(reference_marker + 1).ok()?)
            || scope.kind_offset() != u64::try_from(kind_at + 4).ok()?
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
            != u64::try_from(start.checked_add(usize::try_from(scope.frame_length()).ok()?)?)
                .ok()?
        {
            return None;
        }
        Some(Ok(DesignBaseFeatureConstruction::BodySnapshot {
            bodies,
            related_guids: [first_guid, second_guid, third_guid],
            related_guid_offsets: [
                u64::try_from(first_guid_offset).ok()?,
                u64::try_from(second_guid_offset).ok()?,
                u64::try_from(third_guid_offset).ok()?,
            ],
            linkage_record,
            linkage_record_offset: u64::try_from(after_guids + snapshot_tail::LINKAGE_RECORD)
                .ok()?,
            auxiliary_record,
            auxiliary_record_offset: u64::try_from(after_guids + snapshot_tail::AUXILIARY_RECORD)
                .ok()?,
        }))
    })()
    .transpose()
}

#[cfg(test)]
mod tests;
