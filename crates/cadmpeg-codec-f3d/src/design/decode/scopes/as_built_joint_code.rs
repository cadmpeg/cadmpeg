// SPDX-License-Identifier: Apache-2.0
//! The kind code in the joint record of an `As-built` scope.

use cadmpeg_core::decode::{u64_from_index, View};

use super::assembly_operand_paths::StreamTypes;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::metastream::IndexedRecordOffsets;
use crate::records::identity::Located;

/// The kind code of the joint record before `scope`: the u32 after its six
/// freedom slots. `None` where a slot is filled, and in a joint record of
/// another version than 5 or 6, which stores no code there.
pub(super) fn read(
    bytes: &[u8],
    records: &IndexedRecordOffsets,
    scope: u32,
    types: &StreamTypes<'_>,
) -> Option<Located<u32>> {
    let joint = scope.checked_sub(1)?;
    let (guid, version) = types.get(&u64::from(joint))?;
    if !guid.eq_ignore_ascii_case(JOINT_TYPE_GUID) || !matches!(version, 5 | 6) {
        return None;
    }
    let start = *records.offsets(joint).first()?;
    let record = bytes.get(..records.next_offset(start + 1).unwrap_or(bytes.len()))?;
    let mut view = View::over_retained(record);
    view.seek(start)?;
    view.skip(crate::layout::indexed_design_record_header::LEN)?;
    if view.take(8)? != [0; 8] {
        return None;
    }
    if flag(&mut view)? {
        for _ in 0..view.u32_le()? {
            let mut at = view.position();
            crate::bytes::take_reference(record, &mut at)?;
            view.seek(at)?;
            view.skip(size_of::<u32>())?;
        }
    }
    if flag(&mut view)? && view.u32_le()? != 0 {
        return None;
    }
    if view
        .take(6 * size_of::<u32>())?
        .iter()
        .any(|byte| *byte != 0)
    {
        return None;
    }
    Some(Located {
        offset: u64_from_index(view.position()),
        value: view.u32_le()?,
    })
}

fn flag(view: &mut View<'_>) -> Option<bool> {
    match view.u8()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::test_support::{indexed_header, push_marked_reference};

    const SCOPE: u32 = 30;
    const JOINT: u32 = 29;

    /// A joint record with `parents` parents and one filled freedom slot where
    /// `slot` names it, the record after it, and the offset of the code.
    fn joint_record(
        parents: u32,
        properties: bool,
        slot: Option<usize>,
        code: u32,
    ) -> (Vec<u8>, usize) {
        let mut bytes = vec![0; 7];
        indexed_header(&mut bytes, *b"331", JOINT);
        bytes.extend([0; 8]);
        bytes.push(1);
        bytes.extend(parents.to_le_bytes());
        for parent in 0..parents {
            push_marked_reference(&mut bytes, 40 + parent);
            bytes.extend(2_u32.to_le_bytes());
        }
        bytes.push(u8::from(properties));
        if properties {
            bytes.extend([0; 4]);
        }
        let slots = bytes.len();
        bytes.extend([0; 24]);
        if let Some(slot) = slot {
            bytes[slots + 4 * slot] = 1;
        }
        let code_at = bytes.len();
        bytes.extend(code.to_le_bytes());
        bytes.extend([0; 60]);
        indexed_header(&mut bytes, *b"332", SCOPE);
        (bytes, code_at)
    }

    fn code(bytes: &[u8], version: u32) -> Option<(u32, u64)> {
        let types = HashMap::from([(u64::from(JOINT), (JOINT_TYPE_GUID, version))]);
        read(bytes, &IndexedRecordOffsets::build(bytes), SCOPE, &types)
            .map(|code| (code.value, code.offset))
    }

    #[test]
    fn the_code_follows_the_parents_the_property_block_and_six_empty_slots() {
        for version in [5, 6] {
            for parents in [0, 2, 3, 40] {
                for properties in [false, true] {
                    for value in [0, 11] {
                        let (bytes, at) = joint_record(parents, properties, None, value);
                        assert_eq!(code(&bytes, version), Some((value, u64_from_index(at))));
                    }
                }
            }
        }
    }

    #[test]
    fn a_filled_slot_and_another_joint_version_have_no_code() {
        for slot in 0..6 {
            let (bytes, _) = joint_record(2, false, Some(slot), 0);
            assert_eq!(code(&bytes, 6), None);
        }
        let (bytes, at) = joint_record(2, false, None, 11);
        assert_eq!(code(&bytes, 4), None);
        assert_eq!(code(&bytes[..at + 3], 6), None);
    }
}
