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

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::View;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::up_axis::UpAxis;

use crate::bytes::{
    local_reference_target, lp_utf16_bounded_view_no_control, TYPED_LOCAL_REFERENCE_LEN,
};
use crate::container::ContainerScan;
use crate::design::decode::meta::{asset_settings_registration, AssetSettingsRegistration};
use crate::layout::asset_settings_v0 as first_form;
use crate::layout::base_feature_asset_settings as settings;
use crate::loss::F3dLossCode;
use crate::metastream::IndexedRecordOffsets;

/// The record index of `AssetSettings` where the type table names no single
/// record.
const RECORD_INDEX: u32 = 0;
/// Byte width of a plain local reference.
const PLAIN_REFERENCE_LEN: usize = 11;
/// The scene scale `AssetSettings` stores.
pub(crate) const SCENE_SCALE_VALUE: [f64; 3] = [1.8; 3];
/// Byte length of the separator of the 494-byte form: the flag byte and five
/// zero bytes.
const WIDE_SEPARATOR_LEN: usize = settings::LIGHTING - settings::NAMED_VIEWS - PLAIN_REFERENCE_LEN;
/// Offset of the u32 count of the viewport list, which ends at the
/// unit-system reference.
const VIEWPORT_COUNT: usize = settings::UNIT_SYSTEM - 4;
/// Byte length of one viewport: the `i32` values left, top, right, bottom.
const VIEWPORT_LEN: usize = 16;
/// Offset of the field after a plain unit-system reference in the 494-byte
/// form.
const UNIT_SYSTEM_END: usize = settings::UNIT_SYSTEM + PLAIN_REFERENCE_LEN;
/// Offset of the u32 count of the client-type name list in the 494-byte form.
const CLIENT_TYPE_COUNT: usize = settings::ZERO_D;
/// The most code units of one client-type name.
const CLIENT_TYPE_UNITS: usize = 256;
/// The most bytes of one record that the reader examines.
const RECORD_WINDOW: usize = 0x1_0000;
/// The stored (front, up) pair of a Z-up document.
pub(crate) const Z_UP_PAIR: ([f64; 3], [f64; 3]) = ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
/// The stored (front, up) pair of a Y-up document.
pub(crate) const Y_UP_PAIR: ([f64; 3], [f64; 3]) = ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0]);

/// The (front, up) pair `AssetSettings` stores twice for `axis`: the Y-up
/// form for `Y`, the Z-up form for `Z` or no stated axis.
pub(crate) fn stored_pair(axis: Option<UpAxis>) -> ([f64; 3], [f64; 3]) {
    match axis {
        Some(UpAxis::Y) => Y_UP_PAIR,
        Some(UpAxis::Z) | None => Z_UP_PAIR,
    }
}

/// What the `AssetSettings` record states about the up axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum UpAxisRead {
    /// No design stream holds a settings record: neither the record that
    /// the type table registers as `AssetSettings` nor, without a registered
    /// record other than 0, a record 0.
    Absent,
    /// A design stream holds a record 0 that closes no `AssetSettings` form
    /// and holds no agreeing stored pairs at the offsets of the 494-byte
    /// form, or that holds another key.
    RecordUnreadable,
    /// The type table registers `AssetSettings` as `record`, the stream
    /// holds no readable `AssetSettings` record at that index, and record 0
    /// states no form either.
    RegisteredRecordUnreadable { record: u32 },
    /// The type table registers `AssetSettings` as `record`, the stream holds
    /// no readable `AssetSettings` record at that index, and record 0 states
    /// `axis`.
    RecordZeroAssumed { axis: UpAxis, record: u32 },
    /// Both stored pairs agree and are one of the two stored forms.
    Stated(UpAxis),
    /// A recognised pair supplies the axis when the stored pairs differ.
    Assumed { axis: UpAxis, copy: u8 },
    /// Neither stored pair is a recognised form. The first pair is named.
    Unrecognized {
        front: [f64; 3],
        up: [f64; 3],
        copies_agree: bool,
    },
}

type Pair = ([f64; 3], [f64; 3]);

/// Whether two vectors store the same components, with `-0` equal to `0`.
fn same(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| (x + 0.0).to_bits() == (y + 0.0).to_bits())
}

fn pair_at(record: &[u8], at: usize) -> Option<Pair> {
    Some((
        View::f64s_le_at(record, at)?,
        View::f64s_le_at(record, at.checked_add(settings::UP_A - settings::FRONT_A)?)?,
    ))
}

/// The width of each reference form that fits at `at`: a plain reference, a
/// typed reference, and, where `nullable`, a null reference of one zero byte.
fn reference_widths(record: &[u8], at: usize, nullable: bool) -> impl Iterator<Item = usize> {
    [
        (nullable && record.get(at) == Some(&0)).then_some(1),
        local_reference_target(record, at, false).map(|_| PLAIN_REFERENCE_LEN),
        local_reference_target(record, at, true).map(|_| TYPED_LOCAL_REFERENCE_LEN),
    ]
    .into_iter()
    .flatten()
}

/// The width of the null or plain reference at `at`.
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
        let run = record.get(start..at.checked_add(WIDE_SEPARATOR_LEN)?)?;
        run.iter()
            .all(|byte| *byte == 0)
            .then_some(WIDE_SEPARATOR_LEN)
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

/// The width of the long run whose flag byte is at `at`: the flag, a null or
/// plain reference, a zero `u32`, and a second null or plain reference.
fn long_separator_width(record: &[u8], at: usize) -> Option<usize> {
    let first = at.checked_add(1)?;
    let word = first.checked_add(untyped_slot_width(record, first)?)?;
    (View::u32_le_at(record, word)? == 0).then_some(())?;
    let second = word.checked_add(4)?;
    second
        .checked_add(untyped_slot_width(record, second)?)?
        .checked_sub(at)
}

/// The offset of the unit-system reference of an `AssetSettings` record: the
/// end of its viewport list. A list with a viewport whose sides are out of
/// order is no list, and the reference is then at the offset of an empty one.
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

/// The byte length of the names of the client-type name list whose u32 count
/// is at `at`, or `None` where a counted name is not stored.
fn client_type_names_len(record: &[u8], at: usize) -> Option<usize> {
    let names = at.checked_add(4)?;
    let mut end = names;
    for _ in 0..View::u32_le_at(record, at)? {
        (_, end) = lp_utf16_bounded_view_no_control(record, end, 1..=CLIENT_TYPE_UNITS)?;
    }
    end.checked_sub(names)
}

/// The stored form that `pair` is.
fn form(pair: Pair) -> Option<UpAxis> {
    if same(pair.0, Z_UP_PAIR.0) && same(pair.1, Z_UP_PAIR.1) {
        Some(UpAxis::Z)
    } else if same(pair.0, Y_UP_PAIR.0) && same(pair.1, Y_UP_PAIR.1) {
        Some(UpAxis::Y)
    } else {
        None
    }
}

/// The axis that two agreeing copies of a stored form state.
fn stated((first, second): (Pair, Pair)) -> Option<UpAxis> {
    form(first).filter(|_| same(first.0, second.0) && same(first.1, second.1))
}

/// The two pairs at the offsets of the 494-byte form, when they state an axis.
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
    let mut closed = reference_widths(record, unit_at, true).flat_map(|unit| {
        let unit_end = unit_at + unit;
        let front = unit_end + (settings::FRONT_A - UNIT_SYSTEM_END);
        let names = client_type_names_len(record, unit_end + (CLIENT_TYPE_COUNT - UNIT_SYSTEM_END))
            .unwrap_or(0);
        let first_slot = unit_end + names + (settings::NAMED_VIEWS - UNIT_SYSTEM_END);
        reference_widths(record, first_slot, true).flat_map(move |first| {
            let separator = first_slot + first;
            let untyped = unit != TYPED_LOCAL_REFERENCE_LEN && first != TYPED_LOCAL_REFERENCE_LEN;
            separator_widths(record, separator, untyped).flat_map(move |gap| {
                let second_slot = separator + gap;
                reference_widths(record, second_slot, true).filter_map(move |second| {
                    (gap == 1 || second != TYPED_LOCAL_REFERENCE_LEN).then_some(())?;
                    let centre = second_slot + second;
                    let scale = View::f64s_le_at(
                        record,
                        centre + (settings::SCENE_SCALE - settings::SCENE_CENTRE),
                    )?;
                    same(scale, SCENE_SCALE_VALUE).then_some(())?;
                    Some((
                        pair_at(record, front)?,
                        pair_at(
                            record,
                            centre + (settings::FRONT_B - settings::SCENE_CENTRE),
                        )?,
                    ))
                })
            })
        })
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

/// Whether the record whose header starts at `at` holds the `AssetSettings`
/// key, whole or not.
fn holds_settings_key(bytes: &[u8], at: usize) -> bool {
    let Some(key_at) = at.checked_add(settings::KEY) else {
        return false;
    };
    let Some(key_end) = key_at.checked_add(settings::KEY_VALUE.len()) else {
        return false;
    };
    bytes.get(key_at..key_end) == Some(settings::KEY_VALUE.as_slice())
}

/// What one stream states for `registration`. A registered record other
/// than 0 is read at its own index. Where that record is missing or
/// unreadable, the record-0 rule of `read_stream` still supplies a stated
/// axis as `RecordZeroAssumed`, a recognised copy as `Assumed`, or a pair that
/// is neither form; otherwise the
/// stream states `RegisteredRecordUnreadable`. Record 0 and an unregistered
/// stream take the record-0 rule.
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

/// What one stream states under the record-0 rule.
fn read_stream(bytes: &[u8]) -> Option<UpAxisRead> {
    read_stream_record(bytes, RECORD_INDEX)
}

/// What one stream states at `record`: `None` where no candidate of that
/// index is the settings record, and `RecordUnreadable` where one is and
/// `pairs` cannot read it. A candidate is the settings record when it is the
/// stream's first indexed record or holds the `AssetSettings` key; a word that
/// the index scan reads inside another record's payload is neither.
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

/// The document up axis, read from the first design `BulkStream` that holds
/// a readable `AssetSettings` record. An entry whose bytes cannot be read is
/// skipped. Where streams hold settings records and none is readable, the
/// result is the first unreadable read.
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

/// Record the read: the stated axis on `up_axis`, or a loss for a pair that is
/// not one of the two stored forms or for an unreadable settings record,
/// leaving `up_axis` unstated.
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
