// SPDX-License-Identifier: Apache-2.0
//! The reference slots and the counted lists of the early distance-only Extrude
//! prologue.

use super::super::extrude::exact_extrude_prologue_with_canonical_length;
use crate::layout::early_distance_extrude_absent_prefix as early_absent;
use crate::test_support::{push_marked_reference, write_indexed_header};
use cadmpeg_f3d_native::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudeOperation, DesignExtrudePrologue,
};

const PROFILE_GROUP: u32 = 63;
const BODY_GROUP: u32 = 61;
const AGAINST: u32 = 67;
const MEMBERS: [u32; 6] = [BODY_GROUP, PROFILE_GROUP, 65, AGAINST, 69, 71];

struct Early<'a> {
    prefixed: bool,
    operation: u32,
    normal: [f64; 3],
    slots: [Option<u32>; 6],
    /// The profile groups, the created bodies, the consumed bodies, and the body groups.
    lists: [&'a [u32]; 4],
    /// The bytes between the lists and the reference count.
    gap: &'a [u8],
}

const JOIN: Early<'static> = Early {
    prefixed: true,
    operation: 1,
    normal: [0.0, 0.6, -0.8],
    slots: [None, Some(65), Some(71), None, Some(69), None],
    lists: [&[PROFILE_GROUP], &[], &[], &[BODY_GROUP]],
    gap: &[],
};

impl Early<'_> {
    /// The record up to its reference count, and the offset of the operation.
    fn bytes(&self) -> (Vec<u8>, usize) {
        let mut bytes = vec![0; early_absent::ABSENT_PREFIX];
        write_indexed_header(&mut bytes, *b"281", 60);
        bytes.push(u8::from(self.prefixed));
        if self.prefixed {
            bytes.extend_from_slice(&[0; 4]);
        }
        let operation = bytes.len();
        bytes.extend_from_slice(&self.operation.to_le_bytes());
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 1, 0, 0]);
        for value in self.normal {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for slot in self.slots {
            match slot {
                Some(target) => push_marked_reference(&mut bytes, target),
                None => bytes.push(0),
            }
        }
        for list in self.lists {
            bytes.extend_from_slice(&u32::try_from(list.len()).unwrap().to_le_bytes());
            for target in list {
                push_marked_reference(&mut bytes, *target);
            }
        }
        bytes.extend_from_slice(&36_u32.to_le_bytes());
        for unit in "00000000-0000-0000-0000-000000000000".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.push(0);
        bytes.extend_from_slice(self.gap);
        (bytes, operation)
    }

    fn read(&self) -> Option<DesignExtrudePrologue> {
        let (mut bytes, _) = self.bytes();
        let reference_count_at = bytes.len();
        bytes.extend_from_slice(&u32::try_from(MEMBERS.len()).unwrap().to_le_bytes());
        for member in MEMBERS {
            push_marked_reference(&mut bytes, member);
        }
        exact_extrude_prologue_with_canonical_length(
            &bytes,
            0,
            bytes.len(),
            "281",
            "263",
            reference_count_at,
            &MEMBERS,
        )
        .ok()
    }
}

#[test]
fn a_consumed_body_moves_the_reference_table_of_an_early_extrude() {
    let forms: [[&[u32]; 4]; 4] = [
        JOIN.lists,
        [&[PROFILE_GROUP], &[], &[58], &[BODY_GROUP]],
        [&[PROFILE_GROUP], &[], &[57, 58], &[BODY_GROUP]],
        [&[PROFILE_GROUP], &[58], &[], &[BODY_GROUP]],
    ];
    for prefixed in [false, true] {
        for lists in forms {
            let stored = Early {
                prefixed,
                lists,
                ..JOIN
            };
            let prologue = stored.read().expect("an early prologue");
            assert_eq!(prologue.operation(), DesignExtrudeOperation::Join);
            assert_eq!(
                prologue.operation_offset(),
                u64::try_from(stored.bytes().1).unwrap()
            );
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::OneSidedDistance)
            );
            assert!(prologue.solid_operation() && !prologue.direction_reversed());
        }
    }
}

#[test]
fn a_second_distance_owner_makes_an_early_extrude_two_sided() {
    let mut slots = JOIN.slots;
    slots[0] = Some(AGAINST);
    for prefixed in [false, true] {
        for consumed in [&[][..], &[58]] {
            let stored = Early {
                prefixed,
                slots,
                lists: [&[PROFILE_GROUP], &[], consumed, &[BODY_GROUP]],
                ..JOIN
            };
            let prologue = stored.read().expect("an early prologue");
            assert_eq!(
                prologue.extent(),
                Some(DesignExtrudeExtent::TwoSidedDistance)
            );
            let slots_at = stored.bytes().1 + (early_absent::LEN - early_absent::OPERATION);
            assert_eq!(
                prologue.against_reference_offset(),
                Some(u64::try_from(slots_at).unwrap())
            );
        }
    }
}

#[test]
fn an_early_extrude_is_refused_where_its_slots_and_lists_do_not_fill_the_record() {
    let longer = [&[PROFILE_GROUP][..], &[], &[58], &[BODY_GROUP]];
    let refused = |stored: Early<'_>| assert!(stored.read().is_none());
    refused(Early {
        normal: [0.0, 0.6, 0.6],
        lists: longer,
        ..JOIN
    });
    refused(Early {
        lists: [&[PROFILE_GROUP], &[], &[], &[BODY_GROUP, 58]],
        ..JOIN
    });
    refused(Early {
        slots: [None, Some(65), Some(71), Some(AGAINST), Some(69), None],
        lists: longer,
        ..JOIN
    });
    refused(Early {
        slots: [Some(58), Some(65), Some(71), None, Some(69), None],
        ..JOIN
    });
    refused(Early {
        lists: [&[PROFILE_GROUP, BODY_GROUP], &[], &[], &[BODY_GROUP]],
        ..JOIN
    });
    refused(Early {
        gap: &[0xff; 11],
        ..JOIN
    });
}

#[test]
fn the_geometry_kind_of_an_early_extrude_ends_before_its_profile_normal() {
    let normal: [f64; 3] = [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0];
    assert_ne!(normal[0].to_le_bytes()[0], 0);
    let prologue = Early { normal, ..JOIN }.read().expect("an early prologue");
    assert!(prologue.solid_operation());
}
