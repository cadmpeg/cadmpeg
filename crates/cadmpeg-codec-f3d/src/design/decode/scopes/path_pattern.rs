// SPDX-License-Identifier: Apache-2.0
//! Fixed settings of `PathPattern` scopes.

use super::shared_frames::{marked_record_reference, MARKED_REFERENCE_LEN};
use crate::bytes::finite_reals_at;
use crate::layout::{
    path_pattern_controls as controls_layout, path_pattern_settings as settings_layout,
    path_pattern_start as start_layout,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use crate::records::feature::patterns::{
    self, PATH_PATTERN_SETTINGS_TYPE, PATH_PATTERN_START_TYPE,
};
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};

/// Bytes of an instance entry: the instance ordinal and its identity, each a
/// u64.
const INSTANCE_ENTRY_LEN: usize = 16;
/// Bytes after the element references of a settings record: three marked
/// references and a zero word.
const SETTINGS_TAIL_LEN: usize = 37;
/// Length of a settings record whose controls are read directly after the fixed
/// settings when its lists do not give their place.
const FIXED_CONTROLS_LEN: usize = 267;
/// The same for a record whose owners stand before the seed group.
const REORDERED_FIXED_CONTROLS_LEN: usize = 298;
/// The largest Compute option, Adjust.
const LAST_COMPUTE_OPTION: u32 = 2;

/// Where a settings record and its controls are.
struct SettingsFrame {
    index: u32,
    at: usize,
    controls_at: usize,
    /// Both owners stand before the seed group.
    reordered: bool,
    /// The lists or the owner references do not agree with the place of the
    /// controls.
    assumed: bool,
}

/// Fixed settings of a `PathPattern` scope: the settings record that the scope
/// prefix names and the path-start record in the scope reference table.
pub(super) fn exact_path_pattern_settings(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: &DesignParameterScope,
    class_types: &std::collections::HashMap<u32, &crate::records::entity_header::SegmentType>,
) -> Option<patterns::DesignPathPatternSettings> {
    use crate::records::identity::Located;

    if scope.kind() != crate::records::feature::scope::DesignFeatureKind::PathPattern {
        return None;
    }
    let settings_frame = (|| {
        let start = usize::try_from(scope.byte_offset()).ok()?;
        let prefix_end = usize::try_from(scope.reference_count_offset()).ok()?;
        let prefix = bytes.get(..prefix_end)?;
        let reference_at = if prefix.get(start.checked_add(11)?..start.checked_add(20)?)? == [0; 9]
            && View::u32_le_at(prefix, start.checked_add(20)?)? == 1
            && *prefix.get(start.checked_add(24)?)? == 0
        {
            start.checked_add(25)?
        } else if prefix.get(start.checked_add(11)?..start.checked_add(21)?)? == [0; 10] {
            start.checked_add(21)?
        } else {
            return None;
        };
        let index = marked_record_reference(prefix, reference_at)?;
        let at = typed_record(
            bytes,
            records,
            class_types,
            index,
            PATH_PATTERN_SETTINGS_TYPE,
        )?;
        let owner = |offset: usize| marked_record_reference(bytes, at.checked_add(offset)?);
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
        if let Some(controls_at) = settings_controls(bytes, at).filter(|_| linked) {
            return Some(SettingsFrame {
                index,
                at,
                controls_at,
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
        if !fixed {
            return None;
        }
        Some(SettingsFrame {
            index,
            at,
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
    let start_parameter = start_record.and_then(|(_, start_record_at, _)| {
        let start_parameter_at = start_record_at.checked_add(start_layout::START_PARAMETER)?;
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
        result.reordered_owners = frame.reordered;
        result.assumed_frame = frame.assumed;
        if let Some(settings) =
            bytes.get(settings_at..settings_at.checked_add(settings_layout::LEN)?)
        {
            if settings.get(settings_layout::SETTINGS_MARKER)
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
                if bytes.get(
                    controls_at + controls_layout::DISTANCE_TYPE_MARKER
                        ..controls_at + controls_layout::DISTANCE_TYPE,
                ) == Some(&[0xff; 4])
                {
                    result.total_extent = flag(controls_at + controls_layout::DISTANCE_TYPE);
                    let compute_at = controls_at + controls_layout::COMPUTE_OPTION;
                    result.compute_option = View::u32_le_at(bytes, compute_at)
                        .filter(|option| *option <= LAST_COMPUTE_OPTION)
                        .map(|value| Located {
                            value,
                            offset: u64_from_index(compute_at),
                        });
                }
                let real = |at: usize| {
                    finite_reals_at::<1>(bytes, at).map(|[value]| Located {
                        value,
                        offset: u64_from_index(at),
                    })
                };
                result.first_distance = real(settings_at + settings_layout::FIRST_DISTANCE);
                result.start_fraction = real(settings_at + settings_layout::START_FRACTION);
                result.flipped = flag(settings_at + settings_layout::FLIPPED);
                result.path_oriented = flag(settings_at + settings_layout::PATH_ORIENTED);
                result.symmetric = flag(settings_at + settings_layout::SYMMETRIC);
                result.path_group_record_index =
                    marked_record_reference(settings, settings_layout::PATH_GROUP_REFERENCE);
            }
        }
    }
    (result != patterns::DesignPathPatternSettings::default()).then_some(result)
}

/// Offset of the controls of the settings record at `at`: they follow its
/// counted references. `None` when the counted lists after the controls do not
/// end the record at the next indexed header.
fn settings_controls(bytes: &[u8], at: usize) -> Option<usize> {
    let after_list = |count_at: usize, width: usize| {
        let count = index_from_u32(View::u32_le_at(bytes, count_at)?);
        let end = count
            .checked_mul(width)?
            .checked_add(count_at.checked_add(size_of::<u32>())?)?;
        (end <= bytes.len()).then_some(end)
    };
    let controls_at = after_list(
        at.checked_add(settings_layout::REFERENCE_COUNT)?,
        MARKED_REFERENCE_LEN,
    )?;
    let instances_at = controls_at.checked_add(controls_layout::INSTANCE_COUNT)?;
    let elements_at = after_list(instances_at, INSTANCE_ENTRY_LEN)?;
    let end = after_list(elements_at, MARKED_REFERENCE_LEN)?.checked_add(SETTINGS_TAIL_LEN)?;
    record_ends_at(bytes, at, end).then_some(controls_at)
}

/// Header offsets of the frames of `record_index` whose class tag names
/// `type_guid`, at any version.
fn record_frames_of_type<'a>(
    bytes: &'a [u8],
    records: &'a IndexedRecordOffsets,
    class_types: &'a std::collections::HashMap<u32, &crate::records::entity_header::SegmentType>,
    record_index: u32,
    type_guid: &'a str,
) -> impl Iterator<Item = (usize, &'a crate::records::entity_header::SegmentType)> + 'a {
    records.offsets(record_index).iter().filter_map(move |at| {
        let row = bytes
            .get(at + 4..at + 7)
            .and_then(|tag| std::str::from_utf8(tag).ok())
            .and_then(|tag| tag.parse::<u32>().ok())
            .and_then(|tag| class_types.get(&tag))?;
        row.type_guid
            .as_str()
            .eq_ignore_ascii_case(type_guid)
            .then_some((*at, *row))
    })
}

/// Header offset of the frame of `record_index` whose class tag names the
/// type GUID. That frame must be unique, carry `version`, and be the first one
/// of its record index.
fn typed_record(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    class_types: &std::collections::HashMap<u32, &crate::records::entity_header::SegmentType>,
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

/// Whether the record at `at` ends at the next indexed header, at `end`.
fn record_ends_at(bytes: &[u8], at: usize, end: usize) -> bool {
    (|| {
        let window = bytes.get(..end.checked_add(11)?.min(bytes.len()))?;
        next_indexed_record_offset(window, at.checked_add(11)?)
    })() == Some(end)
}

#[cfg(test)]
mod tests;
