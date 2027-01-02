// SPDX-License-Identifier: Apache-2.0
//! Fixed settings of `PathPattern` scopes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::pattern::{suppressed_keys, PayloadForm, LAST_COMPUTE_OPTION};
use super::point_data::{point_data_places, PointDataVersion};
use crate::layout::{
    path_pattern_controls as controls_layout, path_pattern_early_controls as early_controls,
    path_pattern_early_settings as early_settings, path_pattern_settings as settings_layout,
    path_pattern_start as start_layout, rectangular_pattern_payload_suffix as suffix,
};
use crate::metastream::{next_indexed_record_offset, IndexedRecordOffsets};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};
use cadmpeg_f3d_native::bytes::empty_prologue_end;
use cadmpeg_f3d_native::bytes::finite_reals_at;
use cadmpeg_f3d_native::records::feature::patterns::{
    self, PATH_PATTERN_EARLY_SETTINGS_VERSION, PATH_PATTERN_SETTINGS_TYPE, PATH_PATTERN_START_TYPE,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::identity::Located;

const INSTANCE_ENTRY_LEN: usize = 16;
const FIXED_CONTROLS_LEN: usize = 267;
const REORDERED_FIXED_CONTROLS_LEN: usize = 298;

/// The form of a settings record: the spelling of its references, and whether
/// its type version is the one without a start fraction.
#[derive(Clone, Copy)]
pub(crate) struct SettingsForm {
    typed: bool,
    early: bool,
}

impl SettingsForm {
    pub(crate) fn new(version: u32, typed: bool) -> Option<Self> {
        let early = version == PATH_PATTERN_EARLY_SETTINGS_VERSION;
        (early || version == PATH_PATTERN_SETTINGS_TYPE.1).then_some(Self { typed, early })
    }

    fn payload(self) -> PayloadForm {
        PayloadForm::path(self.typed)
    }

    /// The offset of the field that a record of plain references stores at
    /// `offset`.
    pub(crate) fn field(self, offset: usize) -> usize {
        self.payload().widened(
            offset,
            &[
                settings_layout::COUNT_OWNER_REFERENCE,
                settings_layout::DISTANCE_OWNER_REFERENCE,
                settings_layout::PATH_GROUP_REFERENCE,
                settings_layout::DISTANCE_OWNER_REPEAT,
                settings_layout::START_REFERENCE,
            ],
        )
    }

    /// The length of a counted reference.
    pub(crate) fn reference_len(self) -> usize {
        self.payload().reference_len()
    }

    fn reference_count(self) -> usize {
        self.field(if self.early {
            early_settings::REFERENCE_COUNT
        } else {
            settings_layout::REFERENCE_COUNT
        })
    }

    /// The offset of the counted references, which the controls follow.
    pub(crate) fn references(self) -> usize {
        self.field(if self.early {
            early_settings::LEN
        } else {
            settings_layout::LEN
        })
    }

    pub(crate) fn start_fraction(self) -> Option<usize> {
        (!self.early).then(|| self.field(settings_layout::START_FRACTION))
    }

    pub(crate) fn compute_option(self) -> usize {
        if self.early {
            early_controls::COMPUTE_OPTION
        } else {
            controls_layout::COMPUTE_OPTION
        }
    }

    pub(crate) fn distance_type(self) -> usize {
        if self.early {
            early_controls::DISTANCE_TYPE
        } else {
            controls_layout::DISTANCE_TYPE
        }
    }

    fn instance_count(self) -> usize {
        if self.early {
            early_controls::INSTANCE_COUNT
        } else {
            controls_layout::INSTANCE_COUNT
        }
    }

    /// Whether the controls at `controls_at` hold the bytes before the distance
    /// type that their form stores.
    fn marks_distance_type(self, bytes: &[u8], controls_at: usize) -> bool {
        self.early
            || controls_at
                .checked_add(controls_layout::DISTANCE_TYPE_MARKER)
                .zip(controls_at.checked_add(controls_layout::DISTANCE_TYPE))
                .and_then(|(from, to)| bytes.get(from..to))
                == Some(&[0xff; 4])
    }
}

struct SettingsFrame {
    index: u32,
    at: usize,
    form: SettingsForm,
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
        let (typed, index) = [false, true].into_iter().find_map(|typed| {
            let index = PayloadForm::path(typed).reference(prefix, reference_at)?;
            Some((typed, index))
        })?;
        let (at, version) = typed_record(
            bytes,
            records,
            class_types,
            index,
            PATH_PATTERN_SETTINGS_TYPE.0,
        )?;
        let form = SettingsForm::new(version, typed)?;
        let owner = |offset: usize| {
            form.payload()
                .reference(bytes, at.checked_add(form.field(offset))?)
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
        let reordered = !form.early && owners.flatten() == Some((1, 2));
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
        if !fixed || form.typed || form.early {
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
            let (at, version) = typed_record(
                bytes,
                records,
                class_types,
                index,
                PATH_PATTERN_START_TYPE.0,
            )?;
            let point_version = PointDataVersion::new(version)?;
            let end = next_indexed_record_offset(bytes, at.checked_add(11)?)?;
            (version != PATH_PATTERN_START_TYPE.1 || at.checked_add(start_layout::LEN) == Some(end))
                .then_some((index, at, end, point_version))
        });
    let start_parameter = start_record.and_then(|(_, start_record_at, end, version)| {
        let start_parameter_at =
            point_data_places(bytes, start_record_at, end, version)?.parameters;
        let [start_parameter] = finite_reals_at::<1>(bytes, start_parameter_at)?;
        Some(Located {
            value: start_parameter,
            offset: u64_from_index(start_parameter_at),
        })
    });
    let mut result = patterns::DesignPathPatternSettings {
        start_record_index: start_record.map(|(index, _, _, _)| index),
        start_frame_end: start_record.map(|(_, _, end, _)| u64_from_index(end)),
        start_parameter,
        ..Default::default()
    };
    if let Some(frame) = settings_frame {
        let (settings_at, controls_at) = (frame.at, frame.controls_at);
        result.settings_record_index = Some(frame.index);
        result.settings_byte_offset = Some(u64_from_index(settings_at));
        let field = |offset| frame.form.field(offset);
        result.suppressed = frame.suppressed;
        result.reordered_owners = frame.reordered;
        result.assumed_frame = frame.assumed;
        if let Some(settings) =
            bytes.get(settings_at..settings_at.checked_add(frame.form.references())?)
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
                if frame.form.marks_distance_type(bytes, controls_at) {
                    result.total_extent = controls_at
                        .checked_add(frame.form.distance_type())
                        .and_then(flag);
                    result.compute_option = controls_at
                        .checked_add(frame.form.compute_option())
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
                result.start_fraction = frame
                    .form
                    .start_fraction()
                    .and_then(|offset| settings_at.checked_add(offset))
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
                    .payload()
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
    form: SettingsForm,
) -> Option<(usize, Located<Vec<u32>>)> {
    let after_list = |count_at: usize, width: usize| {
        let count = index_from_u32(View::u32_le_at(bytes, count_at)?);
        let end = count
            .checked_mul(width)?
            .checked_add(count_at.checked_add(size_of::<u32>())?)?;
        (end <= bytes.len()).then_some(end)
    };
    let controls_at = after_list(
        at.checked_add(form.reference_count())?,
        form.reference_len(),
    )?;
    let instances_at = controls_at.checked_add(form.instance_count())?;
    let elements_at = after_list(instances_at, INSTANCE_ENTRY_LEN)?;
    let tail = after_list(elements_at, form.reference_len())?;
    let (suppressed, end) = suppressed_keys(
        bytes,
        tail.checked_add(form.payload().suffix(suffix::SUPPRESSED_COUNT))?,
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

/// The place and the type version of the one record `record_index` of a type.
fn typed_record(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    class_types: &std::collections::HashMap<
        u32,
        &cadmpeg_f3d_native::records::entity_header::SegmentType,
    >,
    record_index: u32,
    type_guid: &str,
) -> Option<(usize, u32)> {
    let mut frames = record_frames_of_type(bytes, records, class_types, record_index, type_guid);
    let (at, row) = frames.next()?;
    (frames.next().is_none()
        && row
            .entities
            .values()
            .any(|entity| *entity == u64::from(record_index))
        && records.offsets(record_index).first() == Some(&at))
    .then_some((at, row.version))
}

fn record_ends_at(bytes: &[u8], at: usize, end: usize) -> bool {
    (|| {
        let window = bytes.get(..end.checked_add(11)?.min(bytes.len()))?;
        next_indexed_record_offset(window, at.checked_add(11)?)
    })() == Some(end)
}
