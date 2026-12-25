// SPDX-License-Identifier: Apache-2.0
//! The walk of a joint record, and the kind code and the ordinal in it.

use cadmpeg_core::decode::{u64_from_index, View};

use crate::design::decode::joint_motion::entries::{skip_properties, skip_reference};
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::design::decode::meta::StreamTypes;
use crate::metastream::IndexedRecordOffsets;
use crate::records::identity::Located;

/// The bytes of a connector frame whose identity flag is clear.
const FRAME_MATRIX_LEN: usize = 128;
/// The freedom slots of a joint record.
const SLOTS: usize = 6;
/// The bytes of a filled slot after its self reference: the flags, the rest
/// flag, the limits, the rest value, and the freedom code.
const LANE_AFTER_SELF_REFERENCE_LEN: usize = 40;

/// The kind of a joint record and its place among the relations of its
/// component.
pub(super) struct JointMembers {
    /// Whether a freedom slot is filled.
    moves: bool,
    pub(super) ordinal: Option<Located<u32>>,
    pub(super) code: Located<u32>,
}

/// The kind code of the joint record before `scope`. `None` where a slot is
/// filled and where [`members`] reads none.
pub(super) fn read(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: u32,
    types: &StreamTypes<'_>,
) -> Option<Located<u32>> {
    let joint = members(bytes, records, scope.checked_sub(1)?, types)?;
    (!joint.moves).then_some(joint.code)
}

/// The members of the joint record `joint`. Versions 5 and 6 store the kind
/// code and the ordinal after the six freedom slots, versions 3 and 4 the
/// ordinal before the slots and the kind code after the connectors. `None` in
/// a joint record of another version, and in one that does not follow the
/// grammar.
pub(super) fn members(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    joint: u32,
    types: &StreamTypes<'_>,
) -> Option<JointMembers> {
    let (guid, version) = types.get(u64::from(joint))?;
    if !guid.eq_ignore_ascii_case(JOINT_TYPE_GUID) || !matches!(version, 3..=6) {
        return None;
    }
    let (record, mut view) = after_properties(bytes, records, joint)?;
    let mut ordinal = None;
    if version < 5 {
        ordinal = Some(word(&mut view)?);
        // Version 4 stores one byte after the ordinal.
        view.skip(usize::from(version == 4))?;
    }
    let moves = !filled_slots(record, &mut view)?.is_empty();
    if version > 4 {
        let code = word(&mut view)?;
        // Version 6 stores one zero byte before the ordinal.
        let separated = version == 5 || flag(&mut view) == Some(false);
        let ordinal = word(&mut view).filter(|_| separated && flag(&mut view) == Some(false));
        return Some(JointMembers {
            moves,
            ordinal,
            code,
        });
    }
    for _ in 0..view.u32_le()? {
        connector(record, &mut view)?;
    }
    let code = word(&mut view)?;
    ends(record, &mut view)?.then_some(JointMembers {
        moves,
        ordinal,
        code,
    })
}

/// The bytes up to the end of the record `index`, and the cursor after its
/// parent run and property block.
pub(super) fn after_properties<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    index: u32,
) -> Option<(&'a [u8], View<'a>)> {
    let (record, mut view) = after_parents(bytes, records, index)?;
    skip_properties(record, &mut view)?;
    Some((record, view))
}

/// The bytes up to the end of the record `index`, and the cursor after its
/// parent run.
pub(super) fn after_parents<'a>(
    bytes: &'a [u8],
    records: &IndexedRecordOffsets,
    index: u32,
) -> Option<(&'a [u8], View<'a>)> {
    let start = *records.offsets(index).first()?;
    let record = bytes.get(..records.next_offset(start + 1).unwrap_or(bytes.len()))?;
    let mut view = View::over_retained(record);
    view.seek(start)?;
    view.skip(crate::layout::indexed_design_record_header::LEN)?;
    if view.take(8)? != [0; 8] {
        return None;
    }
    if flag(&mut view)? {
        for _ in 0..view.u32_le()? {
            skip_reference(record, &mut view)?;
            view.skip(size_of::<u32>())?;
        }
    }
    Some((record, view))
}

/// Move past the six freedom slots. Gives the target of the self-reference of
/// each filled slot, where it is a record of the same segment.
pub(super) fn filled_slots(record: &[u8], view: &mut View<'_>) -> Option<Vec<Option<u64>>> {
    let mut filled = Vec::new();
    for _ in 0..SLOTS {
        match view.u32_le()? {
            0 => {}
            1 => {
                filled.push(skip_reference(record, view)?.local);
                view.skip(LANE_AFTER_SELF_REFERENCE_LEN)?;
            }
            _ => return None,
        }
    }
    Some(filled)
}

/// The u32 at the cursor.
pub(super) fn word(view: &mut View<'_>) -> Option<Located<u32>> {
    Some(Located {
        offset: u64_from_index(view.position()),
        value: view.u32_le()?,
    })
}

/// Move past a connector: its identity flag with the matrix that a clear flag
/// has, the counted references of its occurrence path, and the reference to
/// the component where that path starts. Gives the target of each reference of
/// the path, where it is a record of the same segment.
pub(super) fn connector(record: &[u8], view: &mut View<'_>) -> Option<Vec<Option<u64>>> {
    if !flag(view)? {
        view.skip(FRAME_MATRIX_LEN)?;
    }
    let mut path = Vec::new();
    for _ in 0..view.u32_le()? {
        path.push(skip_reference(record, view)?.local);
    }
    skip_reference(record, view)?;
    Some(path)
}

/// Whether the record ends after its LP-UTF16 name, a zero byte, and one
/// reference.
fn ends(record: &[u8], view: &mut View<'_>) -> Option<bool> {
    let units = usize::try_from(view.u32_le()?).ok()?;
    view.skip(units.checked_mul(2)?)?;
    if flag(view)? {
        return Some(false);
    }
    skip_reference(record, view)?;
    Some(view.position() == record.len())
}

pub(super) fn flag(view: &mut View<'_>) -> Option<bool> {
    match view.u8()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
