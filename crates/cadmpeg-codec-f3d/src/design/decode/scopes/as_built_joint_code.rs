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

#[cfg(test)]
mod tests {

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
        let types = crate::design::decode::meta::StreamTypes::from_iter([(
            u64::from(JOINT),
            (JOINT_TYPE_GUID, version),
        )]);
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
        for version in [2, 4, 7] {
            assert_eq!(code(&bytes, version), None);
        }
        assert_eq!(code(&bytes[..at + 3], 6), None);
    }

    /// The parts of an older joint record that differ between records.
    #[derive(Clone, Copy)]
    struct Older {
        version: u32,
        /// The connectors; every second one has an identity frame.
        connectors: u32,
        typed: bool,
        slot: Option<usize>,
        name: &'static str,
        /// Whether the record names a joint list after its name.
        listed: bool,
        /// Bytes between the last reference and the next record.
        surplus: usize,
    }

    const OLDER: Older = Older {
        version: 4,
        connectors: 2,
        typed: false,
        slot: None,
        name: "",
        listed: true,
        surplus: 0,
    };

    /// A version-3 or version-4 joint record with the kind code `code` after
    /// its connectors, the record after it, and the offset of the code.
    fn older_record(older: Older, code: u32) -> (Vec<u8>, usize) {
        let reference = |out: &mut Vec<u8>, target: u32| {
            if older.typed {
                out.push(1);
                out.extend(u64::from(target).to_le_bytes());
                out.extend(36_u32.to_le_bytes());
                out.extend(JOINT_TYPE_GUID.as_bytes());
                out.extend([0; 2]);
            } else {
                push_marked_reference(out, target);
            }
        };
        let mut bytes = vec![0; 7];
        indexed_header(&mut bytes, *b"331", JOINT);
        bytes.extend([0; 8]);
        bytes.extend([1, 1, 0, 0, 0]);
        reference(&mut bytes, 40);
        bytes.extend(2_u32.to_le_bytes());
        // An empty property block, then the joint ordinal.
        bytes.extend([1, 0, 0, 0, 0]);
        bytes.extend(7_u32.to_le_bytes());
        if older.version == 4 {
            bytes.push(0);
        }
        let slots = bytes.len();
        bytes.extend([0; 24]);
        if let Some(slot) = older.slot {
            bytes[slots + 4 * slot] = 1;
        }
        bytes.extend(older.connectors.to_le_bytes());
        for connector in 0..older.connectors {
            let identity = connector % 2 == 1;
            bytes.push(u8::from(identity));
            if !identity {
                bytes.extend([0; FRAME_MATRIX_LEN]);
            }
            let path = connector % 3;
            bytes.extend(path.to_le_bytes());
            for step in 0..path {
                reference(&mut bytes, 50 + step);
            }
            reference(&mut bytes, 60);
        }
        let code_at = bytes.len();
        bytes.extend(code.to_le_bytes());
        bytes.extend(u32::try_from(older.name.len()).unwrap().to_le_bytes());
        bytes.extend(older.name.encode_utf16().flat_map(u16::to_le_bytes));
        bytes.push(0);
        if older.listed {
            reference(&mut bytes, 70);
        } else {
            bytes.push(0);
        }
        bytes.resize(bytes.len() + older.surplus, 0);
        indexed_header(&mut bytes, *b"332", SCOPE);
        (bytes, code_at)
    }

    #[test]
    fn versions_3_and_4_store_the_code_after_the_connectors() {
        for version in [3, 4] {
            for connectors in [0, 2, 3, 48] {
                for typed in [false, true] {
                    for (name, listed) in [("", true), ("Hinge", true), ("", false)] {
                        for value in [0, 11, 5] {
                            let older = Older {
                                version,
                                connectors,
                                typed,
                                name,
                                listed,
                                ..OLDER
                            };
                            let (bytes, at) = older_record(older, value);
                            assert_eq!(
                                code(&bytes, version),
                                Some((value, u64_from_index(at))),
                                "{version} {connectors} {typed} {name} {listed}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn an_older_joint_record_outside_the_grammar_has_no_code() {
        for version in [3, 4] {
            let older = Older { version, ..OLDER };
            for slot in 0..6 {
                let slot = Some(slot);
                assert_eq!(
                    code(&older_record(Older { slot, ..older }, 0).0, version),
                    None
                );
            }
            let surplus = 1;
            assert_eq!(
                code(&older_record(Older { surplus, ..older }, 11).0, version),
                None
            );
        }
        // The versions place the slots at different offsets.
        assert_eq!(code(&older_record(OLDER, 11).0, 3), None);
    }
}
