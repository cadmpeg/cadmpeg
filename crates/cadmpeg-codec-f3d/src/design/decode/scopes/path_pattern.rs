// SPDX-License-Identifier: Apache-2.0
//! Fixed settings of `PathPattern` scopes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::pattern::{suppressed_keys, PayloadForm, LAST_COMPUTE_OPTION};
use super::point_data::{point_data_places, PointDataVersion};
use crate::layout::{
    path_pattern_controls as controls_layout, path_pattern_settings as settings_layout,
    path_pattern_start as start_layout, rectangular_pattern_payload_suffix as suffix,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::finite_reals_at;
use cadmpeg_f3d_native::records::feature::patterns::{
    self, PATH_PATTERN_SETTINGS_TYPE, PATH_PATTERN_START_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;

const INSTANCE_ENTRY_LEN: usize = 16;
const FIXED_CONTROLS_LEN: usize = 267;
const REORDERED_FIXED_CONTROLS_LEN: usize = 298;

/// The offset of a settings field when its record has references of `form`.
pub(crate) fn settings_field(typed: bool, offset: usize) -> usize {
    PayloadForm::path(typed).widened(
        offset,
        &[
            settings_layout::COUNT_OWNER_REFERENCE,
            settings_layout::DISTANCE_OWNER_REFERENCE,
            settings_layout::PATH_GROUP_REFERENCE,
        ],
    )
}

/// The length of a counted reference in a settings record.
pub(crate) fn settings_reference_len(typed: bool) -> usize {
    PayloadForm::path(typed).reference_len()
}

struct SettingsFrame {
    index: u32,
    at: usize,
    form: PayloadForm,
    controls_at: usize,
    suppressed: Option<Located<Vec<u32>>>,
    reordered: bool,
    assumed: bool,
}

pub(super) fn exact_path_pattern_settings(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    class_types: &std::collections::HashMap<
        u32,
        &cadmpeg_f3d_native::records::entity_header::SegmentType,
    >,
) -> Option<patterns::DesignPathPatternSettings> {
    if scope.kind() != cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::PathPattern {
        return None;
    }
    let settings_frame = (|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let prefix_end = usize::try_from(scope.reference_count_offset()).ok()?;
        let prefix = bytes.get(..prefix_end)?;
        let reference_at = empty_prologue_end(prefix, start)?;
        let (form, index) = [false, true].into_iter().find_map(|typed| {
            let form = PayloadForm::path(typed);
            Some((form, form.reference(prefix, reference_at)?))
        })?;
        let at = typed_record(
            bytes,
            records,
            class_types,
            index,
            PATH_PATTERN_SETTINGS_TYPE,
        )?;
        let owner = |offset: usize| {
            form.reference(bytes, at.checked_add(settings_field(form.typed, offset))?)
        };
        let place = |record: u32| {
            scope
                .reference_members()
                .values()
                .position(|member| *member == record)
        };
        let owners = owner(settings_layout::COUNT_OWNER_REFERENCE)
            .zip(owner(settings_layout::DISTANCE_OWNER_REFERENCE))
            .map(|(count, distance)| place(count).zip(place(distance)));
        let linked =
            owners.is_none_or(|places| places.is_some_and(|(count, distance)| count < distance));
        let reordered = owners.flatten() == Some((1, 2));
        if let Some((controls_at, suppressed)) =
            settings_controls(bytes, at, form).filter(|_| linked)
        {
            return Some(SettingsFrame {
                index,
                at,
                form,
                controls_at,
                suppressed: Some(suppressed).filter(|keys| !keys.value.is_empty()),
                reordered,
                assumed: false,
            });
        }
        let ends_at = |length: usize| {
            at.checked_add(length)
                .is_some_and(|end| record_ends_at(bytes, at, end))
        };
        let fixed =
            ends_at(FIXED_CONTROLS_LEN) || (reordered && ends_at(REORDERED_FIXED_CONTROLS_LEN));
        if !fixed || form.typed {
            return None;
        }
        Some(SettingsFrame {
            index,
            at,
            form,
            suppressed: None,
            controls_at: at.checked_add(settings_layout::LEN)?,
            reordered,
            assumed: true,
        })
    })();
    let mut starts = scope.reference_members().values().filter(|record_index| {
        record_frames_of_type(
            bytes,
            records,
            class_types,
            **record_index,
            PATH_PATTERN_START_TYPE.0,
        )
        .next()
        .is_some()
    });
    let start_record = starts
        .next()
        .copied()
        .filter(|_| starts.next().is_none())
        .and_then(|index| {
            let at = typed_record(bytes, records, class_types, index, PATH_PATTERN_START_TYPE)?;
            let end = at.checked_add(start_layout::LEN)?;
            record_ends_at(bytes, at, end).then_some((index, at, end))
        });
    let start_parameter = start_record.and_then(|(_, start_record_at, end)| {
        let version = PointDataVersion::new(PATH_PATTERN_START_TYPE.1)?;
        let start_parameter_at =
            point_data_places(bytes, start_record_at, end, version)?.parameters;
        let [start_parameter] = finite_reals_at::<1>(bytes, start_parameter_at)?;
        Some(Located {
            value: start_parameter,
            offset: u64_from_index(start_parameter_at),
        })
    });
    let mut result = patterns::DesignPathPatternSettings {
        start_record_index: start_record.map(|(index, _, _)| index),
        start_frame_end: start_record.map(|(_, _, end)| u64_from_index(end)),
        start_parameter,
        ..Default::default()
    };
    if let Some(frame) = settings_frame {
        let (settings_at, controls_at) = (frame.at, frame.controls_at);
        result.settings_record_index = Some(frame.index);
        result.settings_byte_offset = Some(u64_from_index(settings_at));
        let field = |offset| settings_field(frame.form.typed, offset);
        result.suppressed = frame.suppressed;
        result.reordered_owners = frame.reordered;
        result.assumed_frame = frame.assumed;
        if let Some(settings) =
            bytes.get(settings_at..settings_at.checked_add(field(settings_layout::LEN))?)
        {
            if settings.get(field(settings_layout::SETTINGS_MARKER))
                == Some(&settings_layout::SETTINGS_MARKER_VALUE)
            {
                let flag = |at: usize| {
                    let value = match bytes.get(at)? {
                        0 => false,
                        1 => true,
                        _ => return None,
                    };
                    Some(Located {
                        value,
                        offset: u64_from_index(at),
                    })
                };
                if controls_at
                    .checked_add(controls_layout::DISTANCE_TYPE_MARKER)
                    .zip(controls_at.checked_add(controls_layout::DISTANCE_TYPE))
                    .and_then(|(from, to)| bytes.get(from..to))
                    == Some(&[0xff; 4])
                {
                    result.total_extent = controls_at
                        .checked_add(controls_layout::DISTANCE_TYPE)
                        .and_then(flag);
                    result.compute_option = controls_at
                        .checked_add(controls_layout::COMPUTE_OPTION)
                        .and_then(|compute_at| {
                            View::u32_le_at(bytes, compute_at)
                                .filter(|option| *option <= LAST_COMPUTE_OPTION)
                                .map(|value| Located {
                                    value,
                                    offset: u64_from_index(compute_at),
                                })
                        });
                }
                let real = |at: usize| {
                    finite_reals_at::<1>(bytes, at).map(|[value]| Located {
                        value,
                        offset: u64_from_index(at),
                    })
                };
                result.first_distance = settings_at
                    .checked_add(field(settings_layout::FIRST_DISTANCE))
                    .and_then(real);
                result.start_fraction = settings_at
                    .checked_add(field(settings_layout::START_FRACTION))
                    .and_then(real);
                result.flipped = settings_at
                    .checked_add(field(settings_layout::FLIPPED))
                    .and_then(flag);
                result.path_oriented = settings_at
                    .checked_add(field(settings_layout::PATH_ORIENTED))
                    .and_then(flag);
                result.symmetric = settings_at
                    .checked_add(field(settings_layout::SYMMETRIC))
                    .and_then(flag);
                result.path_group_record_index = frame
                    .form
                    .reference(settings, field(settings_layout::PATH_GROUP_REFERENCE));
            }
        }
    }
    (result != patterns::DesignPathPatternSettings::default()).then_some(result)
}

/// The end of the counted references of a settings record at `at`, and the
/// suppressed instances that end the record.
fn settings_controls(
    bytes: &[u8],
    at: usize,
    form: PayloadForm,
) -> Option<(usize, Located<Vec<u32>>)> {
    let after_list = |count_at: usize, width: usize| {
        let count = index_from_u32(View::u32_le_at(bytes, count_at)?);
        let end = count
            .checked_mul(width)?
            .checked_add(count_at.checked_add(size_of::<u32>())?)?;
        (end <= bytes.len()).then_some(end)
    };
    let controls_at = after_list(
        at.checked_add(settings_field(form.typed, settings_layout::REFERENCE_COUNT))?,
        form.reference_len(),
    )?;
    let instances_at = controls_at.checked_add(controls_layout::INSTANCE_COUNT)?;
    let elements_at = after_list(instances_at, INSTANCE_ENTRY_LEN)?;
    let tail = after_list(elements_at, form.reference_len())?;
    let (suppressed, end) = suppressed_keys(
        bytes,
        tail.checked_add(form.suffix(suffix::SUPPRESSED_COUNT))?,
    )?;
    record_ends_at(bytes, at, end).then_some((controls_at, suppressed))
}

fn record_frames_of_type<'a>(
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    class_types: &'a std::collections::HashMap<
        u32,
        &cadmpeg_f3d_native::records::entity_header::SegmentType,
    >,
    record_index: u32,
    type_guid: &'a str,
) -> impl Iterator<
    Item = (
        usize,
        &'a cadmpeg_f3d_native::records::entity_header::SegmentType,
    ),
> + 'a {
    records.offsets(record_index).iter().filter_map(move |at| {
        let row = bytes
            .get(*at..)?
            .get(4..7)
            .and_then(|tag| std::str::from_utf8(tag).ok())
            .and_then(|tag| tag.parse::<u32>().ok())
            .and_then(|tag| class_types.get(&tag))?;
        row.is_type(type_guid).then_some((*at, *row))
    })
}

fn typed_record(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    class_types: &std::collections::HashMap<
        u32,
        &cadmpeg_f3d_native::records::entity_header::SegmentType,
    >,
    record_index: u32,
    (type_guid, version): (&str, u32),
) -> Option<usize> {
    let mut frames = record_frames_of_type(bytes, records, class_types, record_index, type_guid);
    let (at, row) = frames.next()?;
    (frames.next().is_none()
        && row.version == version
        && row
            .entities
            .values()
            .any(|entity| *entity == u64::from(record_index))
        && records.offsets(record_index).first() == Some(&at))
    .then_some(at)
}

fn record_ends_at(bytes: &[u8], at: usize, end: usize) -> bool {
    (|| {
        let window = bytes.get(..end.checked_add(11)?.min(bytes.len()))?;
        next_indexed_record_offset(window, at.checked_add(11)?)
    })() == Some(end)
}
