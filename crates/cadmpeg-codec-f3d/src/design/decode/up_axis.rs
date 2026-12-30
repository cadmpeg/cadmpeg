// SPDX-License-Identifier: Apache-2.0
//! Read the document up axis from the Design `AssetSettings` record.
//!
//! The record (`base_feature_asset_settings`) stores a direction pair, the front
//! direction and the up direction, and stores the same pair a second time
//! later in the record. A Z-up document stores `(0, 1, 0)` and `(0, 0, 1)`; a
//! Y-up document stores `(0, 0, -1)` and `(0, 1, 0)`. The second vector of the
//! pair is the up axis. A viewport list, a client-type name list, the
//! unit-system reference and the reference slots between the pairs have
//! several widths, so the pairs move with them.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::bytes::{zeros_in, Utf16Controls};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::up_axis::UpAxis;

use crate::container::ContainerScan;
use crate::design::decode::meta::{asset_settings_registration, AssetSettingsRegistration};
use crate::layout::asset_settings_v0 as first_form;
use crate::layout::base_feature_asset_settings as settings;
use crate::loss::F3dLossCode;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::{
    local_reference_target, lp_utf16_bounded_view, TYPED_LOCAL_REFERENCE_LEN,
};

const RECORD_INDEX: u32 = 0;
const PLAIN_REFERENCE_LEN: usize = 11;
pub(crate) const SCENE_SCALE_VALUE: [f64; 3] = [1.8; 3];
const WIDE_SEPARATOR_LEN: usize = settings::LIGHTING - settings::NAMED_VIEWS - PLAIN_REFERENCE_LEN;
const VIEWPORT_COUNT: usize = settings::UNIT_SYSTEM - 4;
const VIEWPORT_LEN: usize = 16;
const UNIT_SYSTEM_END: usize = settings::UNIT_SYSTEM + PLAIN_REFERENCE_LEN;
const CLIENT_TYPE_COUNT: usize = settings::ZERO_D;
const CLIENT_TYPE_UNITS: usize = 256;
const RECORD_WINDOW: usize = 0x1_0000;
pub(crate) const Z_UP_PAIR: ([f64; 3], [f64; 3]) = ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
pub(crate) const Y_UP_PAIR: ([f64; 3], [f64; 3]) = ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);

pub(crate) fn stored_pair(axis: Option<UpAxis>) -> ([f64; 3], [f64; 3]) {
    match axis {
        Some(UpAxis::Y) => Y_UP_PAIR,
        Some(UpAxis::Z) | None => Z_UP_PAIR,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum UpAxisRead {
    Absent,
    /// A design stream holds a record 0 that closes no `AssetSettings` form
    /// and holds no agreeing stored pairs at the offsets of the 494-byte
    /// form, or that holds another key.
    RecordUnreadable,
    RegisteredRecordUnreadable {
        record: u32,
    },
    RecordZeroAssumed {
        axis: UpAxis,
        record: u32,
    },
    Stated(UpAxis),
    Assumed {
        axis: UpAxis,
        copy: u8,
    },
    Unrecognized {
        front: [f64; 3],
        up: [f64; 3],
        copies_agree: bool,
    },
}

type Pair = ([f64; 3], [f64; 3]);

fn same(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (x + 0.0).to_bits() == (y + 0.0).to_bits())
}

fn pair_at(record: &[u8], at: usize) -> Option<Pair> {
    let up_offset = settings::UP_A.checked_sub(settings::FRONT_A)?;
    Some((
        View::f64s_le_at(record, at)?,
        View::f64s_le_at(record, at.checked_add(up_offset)?)?,
    ))
}

fn reference_widths(record: &[u8], at: usize, nullable: bool) -> impl Iterator<Item = usize> {
    [
        (nullable && record.get(at) == Some(&0)).then_some(1),
        local_reference_target(record, at, false).map(|_| PLAIN_REFERENCE_LEN),
        local_reference_target(record, at, true).map(|_| TYPED_LOCAL_REFERENCE_LEN),
    ]
    .into_iter()
    .flatten()
}

fn untyped_slot_width(record: &[u8], at: usize) -> Option<usize> {
    if record.get(at) == Some(&0) {
        return Some(1);
    }
    local_reference_target(record, at, false).map(|_| PLAIN_REFERENCE_LEN)
}

/// The width of each separator form that fits at `at` between the two
/// reference slots. Each form starts with a flag byte `0` or `1`: the flag
/// alone, and, where `wide`, the flag and the five zero bytes of the 494-byte
/// form, and the long run.
fn separator_widths(record: &[u8], at: usize, wide: bool) -> impl Iterator<Item = usize> {
    let flag = matches!(record.get(at), Some(0 | 1));
    let zeros = || {
        let start = at.checked_add(1)?;
        zeros_in(record, start..at.checked_add(WIDE_SEPARATOR_LEN)?).then_some(WIDE_SEPARATOR_LEN)
    };
    [
        flag.then_some(1),
        (flag && wide).then(zeros).flatten(),
        (flag && wide)
            .then(|| long_separator_width(record, at))
            .flatten(),
    ]
    .into_iter()
    .flatten()
}

fn long_separator_width(record: &[u8], at: usize) -> Option<usize> {
    let first = at.checked_add(1)?;
    let word = first.checked_add(untyped_slot_width(record, first)?)?;
    (View::u32_le_at(record, word)? == 0).then_some(())?;
    let second = word.checked_add(4)?;
    second
        .checked_add(untyped_slot_width(record, second)?)?
        .checked_sub(at)
}

pub(crate) fn unit_system_at(record: &[u8]) -> usize {
    viewport_list_end(record).unwrap_or(settings::UNIT_SYSTEM)
}

fn viewport_list_end(record: &[u8]) -> Option<usize> {
    let count = usize::try_from(View::u32_le_at(record, VIEWPORT_COUNT)?).ok()?;
    let end = settings::UNIT_SYSTEM.checked_add(count.checked_mul(VIEWPORT_LEN)?)?;
    let viewports = record.get(settings::UNIT_SYSTEM..end)?;
    viewports
        .chunks_exact(VIEWPORT_LEN)
        .all(|viewport| {
            let side = |at| View::i32_le_at(viewport, at);
            side(0) <= side(8) && side(4) <= side(12)
        })
        .then_some(end)
}

fn client_type_names_len(record: &[u8], at: usize) -> Option<usize> {
    let names = at.checked_add(4)?;
    let mut end = names;
    for _ in 0..View::u32_le_at(record, at)? {
        (_, end) =
            lp_utf16_bounded_view(record, end, 1..=CLIENT_TYPE_UNITS, Utf16Controls::Reject)?;
    }
    end.checked_sub(names)
}

fn form(pair: Pair) -> Option<UpAxis> {
    if same(pair.0, Z_UP_PAIR.0) && same(pair.1, Z_UP_PAIR.1) {
        Some(UpAxis::Z)
    } else if same(pair.0, Y_UP_PAIR.0) && same(pair.1, Y_UP_PAIR.1) {
        Some(UpAxis::Y)
    } else {
        None
    }
}

fn stated((first, second): (Pair, Pair)) -> Option<UpAxis> {
    form(first).filter(|_| same(first.0, second.0) && same(first.1, second.1))
}

fn fixed_offset_pairs(record: &[u8]) -> Option<(Pair, Pair)> {
    let pairs = (
        pair_at(record, settings::FRONT_A)?,
        pair_at(record, settings::FRONT_B)?,
    );
    stated(pairs).map(|_| pairs)
}

/// The two pairs of the form of type version 0, when they state an axis. The
/// unit-system reference of that form directly follows the two zero bytes
/// after the key.
fn first_form_pairs(record: &[u8]) -> Option<(Pair, Pair)> {
    let scale = View::f64s_le_at(record, first_form::SCENE_SCALE)?;
    (record.get(first_form::ZERO_B..first_form::UNIT_SYSTEM)? == first_form::ZERO_B_VALUE
        && local_reference_target(record, first_form::UNIT_SYSTEM, false)
            .is_some_and(|target| target != 0)
        && same(scale, SCENE_SCALE_VALUE))
    .then_some(())?;
    let pairs = (
        pair_at(record, first_form::FRONT_A)?,
        pair_at(record, first_form::FRONT_B)?,
    );
    stated(pairs).map(|_| pairs)
}

/// The two stored pairs of the record whose header starts at `at`, when the
/// record holds the `AssetSettings` key and one choice of reference, slot,
/// and separator forms puts the scene scale before the scene radius. The
/// six-byte separator and the long run belong to the forms without a typed
/// reference. Where that choice states no axis, the offsets of the 494-byte
/// form or those of the form of type version 0 supply two pairs that state one.
fn pairs(bytes: &[u8], at: usize) -> Option<(Pair, Pair)> {
    let rest = bytes.get(at..)?;
    let record = rest.get(..RECORD_WINDOW).unwrap_or(rest);
    let key_end = settings::KEY.checked_add(settings::KEY_VALUE.len())?;
    (record.get(settings::KEY..key_end)? == settings::KEY_VALUE).then_some(())?;
    let unit_at = unit_system_at(record);
    let front_delta = settings::FRONT_A.checked_sub(UNIT_SYSTEM_END)?;
    let client_count_delta = CLIENT_TYPE_COUNT.checked_sub(UNIT_SYSTEM_END)?;
    let named_views_delta = settings::NAMED_VIEWS.checked_sub(UNIT_SYSTEM_END)?;
    let scale_delta = settings::SCENE_SCALE.checked_sub(settings::SCENE_CENTRE)?;
    let front_b_delta = settings::FRONT_B.checked_sub(settings::SCENE_CENTRE)?;
    let mut closed = reference_widths(record, unit_at, true).flat_map(|unit| {
        let Some(unit_end) = unit_at.checked_add(unit) else {
            return Vec::new();
        };
        let (Some(front), Some(client_at)) = (
            unit_end.checked_add(front_delta),
            unit_end.checked_add(client_count_delta),
        ) else {
            return Vec::new();
        };
        let names = client_type_names_len(record, client_at).unwrap_or(0);
        let Some(first_slot) = unit_end
            .checked_add(names)
            .and_then(|pos| pos.checked_add(named_views_delta))
        else {
            return Vec::new();
        };
        reference_widths(record, first_slot, true)
            .flat_map(move |first| {
                let Some(separator) = first_slot.checked_add(first) else {
                    return Vec::new();
                };
                let untyped =
                    unit != TYPED_LOCAL_REFERENCE_LEN && first != TYPED_LOCAL_REFERENCE_LEN;
                separator_widths(record, separator, untyped)
                    .flat_map(move |gap| {
                        let Some(second_slot) = separator.checked_add(gap) else {
                            return Vec::new();
                        };
                        reference_widths(record, second_slot, true)
                            .filter_map(move |second| {
                                (gap == 1 || second != TYPED_LOCAL_REFERENCE_LEN).then_some(())?;
                                let centre = second_slot.checked_add(second)?;
                                let scale =
                                    View::f64s_le_at(record, centre.checked_add(scale_delta)?)?;
                                same(scale, SCENE_SCALE_VALUE).then_some(())?;
                                Some((
                                    pair_at(record, front)?,
                                    pair_at(record, centre.checked_add(front_b_delta)?)?,
                                ))
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    });
    let closed = match (closed.next(), closed.next()) {
        (Some(pairs), None) => Some(pairs),
        _ => None,
    };
    closed
        .filter(|pairs| stated(*pairs).is_some())
        .or_else(|| fixed_offset_pairs(record))
        .or_else(|| first_form_pairs(record))
        .or(closed)
}

fn holds_settings_key(bytes: &[u8], at: usize) -> bool {
    let Some(key_at) = at.checked_add(settings::KEY) else {
        return false;
    };
    let Some(key_end) = key_at.checked_add(settings::KEY_VALUE.len()) else {
        return false;
    };
    bytes.get(key_at..key_end) == Some(settings::KEY_VALUE.as_slice())
}

fn read_registered_stream(
    bytes: &[u8],
    registration: AssetSettingsRegistration,
) -> Option<UpAxisRead> {
    match registration {
        AssetSettingsRegistration::Record(record) if record != RECORD_INDEX => {
            Some(match read_stream_record(bytes, record) {
                None | Some(UpAxisRead::RecordUnreadable) => match read_stream(bytes) {
                    Some(UpAxisRead::Stated(axis)) => {
                        UpAxisRead::RecordZeroAssumed { axis, record }
                    }
                    Some(read @ (UpAxisRead::Assumed { .. } | UpAxisRead::Unrecognized { .. })) => {
                        read
                    }
                    _ => UpAxisRead::RegisteredRecordUnreadable { record },
                },
                Some(read) => read,
            })
        }
        _ => read_stream(bytes),
    }
}

fn read_stream(bytes: &[u8]) -> Option<UpAxisRead> {
    read_stream_record(bytes, RECORD_INDEX)
}

fn read_stream_record(bytes: &[u8], record: u32) -> Option<UpAxisRead> {
    let offsets = IndexedRecordOffsets::build(bytes);
    let first = offsets
        .records()
        .flat_map(|(_, at)| at.iter().copied())
        .min();
    let candidates = offsets
        .offsets(record)
        .iter()
        .copied()
        .filter(|at| Some(*at) == first || holds_settings_key(bytes, *at))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return None;
    }
    Some(candidates.iter().find_map(|at| pairs(bytes, *at)).map_or(
        UpAxisRead::RecordUnreadable,
        |(first, second)| {
            if let Some(axis) = stated((first, second)) {
                UpAxisRead::Stated(axis)
            } else if let Some((axis, copy)) = form(first)
                .map(|axis| (axis, 1))
                .or_else(|| form(second).map(|axis| (axis, 2)))
            {
                UpAxisRead::Assumed { axis, copy }
            } else {
                UpAxisRead::Unrecognized {
                    front: first.0,
                    up: first.1,
                    copies_agree: same(first.0, second.0) && same(first.1, second.1),
                }
            }
        },
    ))
}

pub(crate) fn decode_document_up_axis(scan: &ContainerScan) -> UpAxisRead {
    let mut unreadable = None;
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        if let Ok(bytes) = scan.entry_bytes(&entry.name) {
            match read_registered_stream(bytes, asset_settings_registration(scan, &entry.name)) {
                Some(
                    read @ (UpAxisRead::RecordUnreadable
                    | UpAxisRead::RegisteredRecordUnreadable { .. }),
                ) => {
                    unreadable.get_or_insert(read);
                }
                Some(read) => return read,
                None => {}
            }
        }
    }
    unreadable.unwrap_or(UpAxisRead::Absent)
}

pub(crate) fn apply(read: UpAxisRead, up_axis: &mut Option<UpAxis>, losses: &mut Vec<LossNote>) {
    match read {
        UpAxisRead::Absent => {}
        UpAxisRead::Stated(axis) => *up_axis = Some(axis),
        UpAxisRead::Assumed { axis, copy } => {
            *up_axis = Some(axis);
            losses.push(F3dLossCode::SettingsUpAxisCopyAssumed.note(format!(
                "AssetSettings direction pairs differ; assume recognised copy {copy} states the document up axis"
            )));
        }
        UpAxisRead::RecordUnreadable => {
            *up_axis = None;
            losses.push(F3dLossCode::SettingsUpAxisRecordUnreadable.note(
                "record 0 holds no readable AssetSettings direction pairs, so the document \
                 states no up axis",
            ));
        }
        UpAxisRead::RegisteredRecordUnreadable { record } => {
            *up_axis = None;
            losses.push(F3dLossCode::SettingsUpAxisRecordUnreadable.note(format!(
                "record {record}, which the type table registers as AssetSettings, is missing or \
                 holds no readable direction pairs, and record 0 states no form, so the \
                 document states no up axis"
            )));
        }
        UpAxisRead::RecordZeroAssumed { axis, record } => {
            *up_axis = Some(axis);
            losses.push(F3dLossCode::SettingsUpAxisRecordZeroAssumed.note(format!(
                "record {record}, which the type table registers as AssetSettings, is missing or \
                 holds no readable direction pairs; assume record 0 states the document up axis"
            )));
        }
        UpAxisRead::Unrecognized {
            front,
            up,
            copies_agree,
        } => losses.push(F3dLossCode::SettingsUpAxisUnrecognized.note(format!(
            "AssetSettings stores the direction pair front {front:?}, up {up:?}{}; \
             neither is a Y-up or Z-up document form, so the document states no up axis",
            if copies_agree {
                ""
            } else {
                ", and its two copies differ"
            }
        ))),
    }
}

#[cfg(test)]
mod tests;
