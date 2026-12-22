// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::direct_face::exact_direct_face_operation;
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::records::feature::direct_face::{
    DesignDirectFaceOperation, DesignShellOperation, DesignShellPrefixFlag,
};
use crate::records::references::DesignClassTag;
use crate::test_support::{indexed_header, lp_utf16};
use cadmpeg_ir::report::loss::LossNote;

const SHELL_TYPE_GUID: &str = "E8063467-BC05-4688-8196-AECB90F0EFEE";
const GROUP: u32 = 91;
const MEMBER: u32 = 92;
const INSIDE: u32 = 93;
const OUTSIDE: u32 = 94;

#[derive(Clone, Copy, PartialEq)]
enum Prefix {
    Cornered,
    Compact,
}

#[derive(Clone)]
struct Fixture {
    prefix: Prefix,
    shifted: bool,
    /// Zero bytes between the slots and the auxiliary-reference count.
    slot_gap: usize,
    auxiliary: Vec<u32>,
    flag: u8,
    class_tag: [u8; 3],
    tangent_chain: u8,
    rounded_corners: u8,
    inside: Option<u32>,
    outside: Option<u32>,
    table: Vec<u32>,
    group_reference: u32,
    zeros_before_table: usize,
    scalars: Vec<(u32, f64)>,
    corrupt: Option<(usize, u8)>,
    lead: usize,
    typed: bool,
}

impl Fixture {
    fn new(inside: Option<u32>, outside: Option<u32>) -> Self {
        let mut table = vec![GROUP, MEMBER];
        table.extend(inside);
        table.extend(outside);
        Self {
            prefix: Prefix::Cornered,
            shifted: false,
            slot_gap: 4,
            auxiliary: Vec::new(),
            flag: 0,
            class_tag: *b"412",
            tangent_chain: 0,
            rounded_corners: 0,
            inside,
            outside,
            table,
            group_reference: GROUP,
            zeros_before_table: 3,
            scalars: vec![(INSIDE, 0.25), (OUTSIDE, 0.5)],
            corrupt: None,
            lead: 0,
            typed: false,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        self.encode().0
    }

    /// The frame and the offset of its reference-table count.
    fn encode(&self) -> (Vec<u8>, usize) {
        let typed = self.typed;
        let marked = move |bytes: &mut Vec<u8>, record: u32| {
            if typed {
                crate::test_support::typed_reference_scopes::typed_reference(bytes, record);
            } else {
                bytes.push(1);
                bytes.extend_from_slice(&record.to_le_bytes());
                bytes.extend_from_slice(&[0; 6]);
            }
        };
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, self.class_tag, 90);
        if self.shifted {
            bytes.extend_from_slice(&[0; 9]);
            bytes.push(1);
            bytes.extend_from_slice(&[0; 4]);
        } else {
            bytes.extend_from_slice(&[0; 10]);
        }
        match self.prefix {
            Prefix::Cornered => {
                bytes.extend_from_slice(&[self.tangent_chain, self.rounded_corners]);
            }
            Prefix::Compact => bytes.push(self.flag),
        }
        for slot in [self.inside, self.outside] {
            match slot {
                Some(record) => marked(&mut bytes, record),
                None => bytes.push(0),
            }
        }
        bytes.resize(bytes.len() + self.slot_gap, 0);
        bytes.extend_from_slice(&u32::try_from(self.auxiliary.len()).unwrap().to_le_bytes());
        for record in &self.auxiliary {
            marked(&mut bytes, *record);
        }
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        marked(&mut bytes, self.group_reference);
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
        bytes.resize(bytes.len() + self.zeros_before_table, 0);
        let table_at = bytes.len();
        bytes.extend_from_slice(&u32::try_from(self.table.len()).unwrap().to_le_bytes());
        for record in &self.table {
            marked(&mut bytes, *record);
        }
        bytes.extend_from_slice(&17_u32.to_le_bytes());
        lp_utf16(&mut bytes, "Coque");
        let mut tail = vec![
            0;
            if self.typed {
                crate::layout::typed_reference_parameter_scope_tail::LEN
            } else {
                78
            }
        ];
        tail[0..4].copy_from_slice(&2_u32.to_le_bytes());
        if self.typed {
            use crate::layout::typed_reference_parameter_scope_tail as layout;
            for at in [
                layout::FIRST_REFERENCE,
                layout::SECOND_REFERENCE,
                layout::THIRD_REFERENCE,
            ] {
                tail[at] = 1;
                tail[at + 1..at + 9].copy_from_slice(&91_u64.to_le_bytes());
                tail[at + 9..at + 13].copy_from_slice(&36_u32.to_le_bytes());
                tail[at + 13..at + 49].copy_from_slice(SHELL_TYPE_GUID.as_bytes());
            }
            tail[layout::PREVIOUS_HISTORY_STATE_ID..layout::PREVIOUS_HISTORY_STATE_ID + 4]
                .copy_from_slice(&16_u32.to_le_bytes());
        } else {
            tail[31..35].copy_from_slice(&16_u32.to_le_bytes());
        }
        bytes.extend_from_slice(&tail);
        indexed_header(&mut bytes, *b"259", 90);
        for (record, value) in &self.scalars {
            let mut scalar = vec![0; if self.typed { 303 } else { 105 }];
            scalar[0..4].copy_from_slice(&3_u32.to_le_bytes());
            scalar[4..7].copy_from_slice(b"321");
            scalar[7..11].copy_from_slice(&record.to_le_bytes());
            if self.typed {
                scalar[19..24].copy_from_slice(&[1, 1, 0, 0, 0]);
                let mut reference = |at: usize, target: u32, guid: &[u8; 36]| {
                    scalar[at] = 1;
                    scalar[at + 1..at + 9].copy_from_slice(&u64::from(target).to_le_bytes());
                    scalar[at + 9..at + 13].copy_from_slice(&36_u32.to_le_bytes());
                    scalar[at + 13..at + 49].copy_from_slice(guid);
                };
                for at in [24, 147, 252] {
                    reference(at, 90, SHELL_TYPE_GUID.as_bytes().try_into().unwrap());
                }
                reference(88, record + 1, b"7A6A3D31-BE74-4E19-9115-20642944C2E4");
                reference(200, record + 2, b"6CCF41D5-40BE-48ED-A834-18F3EAED6C57");
                scalar[80..88].copy_from_slice(&value.to_le_bytes());
            } else {
                scalar[24] = 1;
                scalar[25..29].copy_from_slice(&42_u32.to_le_bytes());
                scalar[40..48].copy_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&scalar);
            indexed_header(&mut bytes, *b"265", *record);
        }
        if let Some((offset, value)) = self.corrupt {
            bytes[offset] = value;
        }
        (bytes, table_at)
    }

    fn decode(&self) -> Option<DesignShellOperation> {
        self.decode_with_losses().0
    }

    fn decode_with_losses(&self) -> (Option<DesignShellOperation>, Vec<LossNote>) {
        let mut bytes = vec![0; self.lead];
        bytes.extend(self.bytes());
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let class_tag =
            DesignClassTag::try_from(String::from_utf8(self.class_tag.to_vec()).unwrap()).unwrap();
        let scope = parse_parameter_scope_with_type_guid(
            &bytes,
            &records,
            90,
            &class_tag,
            u64::try_from(self.lead).unwrap(),
            Some(SHELL_TYPE_GUID),
        )
        .unwrap()
        .expect("Shell scope");
        let mut losses = Vec::new();
        let operation = match exact_direct_face_operation(&bytes, &records, &scope, &mut losses) {
            Some(DesignDirectFaceOperation::Shell(operation)) => Some(operation),
            Some(_) => panic!("expected a Shell operation"),
            None => None,
        };
        (operation, losses)
    }
}

#[test]
fn typed_references_read_as_the_plain_slots_group_and_table() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let decode = |typed: bool| {
        let mut fixture = Fixture::new(Some(INSIDE), None);
        fixture.prefix = Prefix::Compact;
        fixture.slot_gap = 0;
        fixture.flag = 1;
        fixture.typed = typed;
        let (bytes, table_at) = fixture.encode();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let mut scope =
            DesignParameterScope::empty("f3d:test:scope#90", DesignFeatureKind::Shell, 90);
        scope
            .try_edit(|draft| {
                // The table stores its references at the stride of their
                // spelling; the kind follows the last reference, and the
                // fixed tail closes the frame.
                let (stride, tail_length) = if typed {
                    (
                        crate::bytes::TYPED_LOCAL_REFERENCE_LEN,
                        crate::layout::typed_reference_parameter_scope_tail::LEN,
                    )
                } else {
                    (11, 72)
                };
                let stride = cadmpeg_core::decode::u64_from_index(stride);
                draft.reference_count_offset = cadmpeg_core::decode::u64_from_index(table_at);
                draft.reference_members = crate::records::identity::ReferenceRun::located(
                    fixture
                        .table
                        .iter()
                        .zip(0_u64..)
                        .map(|(value, ordinal)| crate::records::identity::Located {
                            value: *value,
                            offset: draft.reference_count_offset + 5 + stride * ordinal,
                        })
                        .collect(),
                );
                draft.kind_offset = draft.reference_count_offset
                    + 12
                    + stride * cadmpeg_core::decode::u64_from_index(fixture.table.len());
                draft.frame_length = cadmpeg_core::decode::u64_from_index(bytes.len());
                draft.paired_byte_offset = draft.frame_length;
                draft.feature_ordinal_offset =
                    draft.paired_byte_offset - cadmpeg_core::decode::u64_from_index(tail_length);
            })
            .unwrap();
        let mut losses = Vec::new();
        let operation = crate::design::decode::scopes::thicken_shell::exact_shell_wall_slots(
            &bytes,
            &records,
            &scope,
            &mut losses,
        );
        (operation, losses)
    };
    let (plain, _) = decode(false);
    let (typed, losses) = decode(true);
    let Some(DesignDirectFaceOperation::Shell(typed)) = typed else {
        panic!("a typed-reference Shell frame decodes");
    };
    let Some(DesignDirectFaceOperation::Shell(plain)) = plain else {
        panic!("the plain Shell frame decodes");
    };
    assert_eq!(typed.thickness.get(), 0.25);
    assert_eq!(typed.thickness_record_index, INSIDE);
    assert!(!typed.outward);
    assert_eq!(typed.outward_offset, plain.outward_offset);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.shell-prefix-flag-assumed"
    );
}

#[test]
fn each_wall_slot_selects_its_direction_and_scalar() {
    let inside = Fixture::new(Some(INSIDE), None).decode().unwrap();
    assert_eq!(inside.thickness.get(), 0.25);
    assert_eq!(inside.thickness_record_index, INSIDE);
    assert!(!inside.outward);
    assert_eq!(inside.outward_offset, 23);
    assert_eq!(inside.wall_slots.unwrap().outside, None);

    let outside = Fixture::new(None, Some(OUTSIDE)).decode().unwrap();
    assert_eq!(outside.thickness.get(), 0.5);
    assert_eq!(outside.thickness_record_index, OUTSIDE);
    assert!(outside.outward);
    assert_eq!(outside.outward_offset, 24);
    assert_eq!(outside.wall_slots.unwrap().outside, None);

    let both = Fixture::new(Some(INSIDE), Some(OUTSIDE)).decode().unwrap();
    assert_eq!(both.thickness.get(), 0.25);
    assert_eq!(both.thickness_record_index, INSIDE);
    assert!(!both.outward);
    let wall = both.wall_slots.unwrap().outside.unwrap();
    assert_eq!(wall.thickness.get(), 0.5);
    assert_eq!(wall.thickness_record_index, OUTSIDE);
}

#[test]
fn the_form_has_no_class_requirement() {
    for class_tag in [*b"262", *b"369", *b"412"] {
        let mut fixture = Fixture::new(Some(INSIDE), None);
        fixture.class_tag = class_tag;
        assert_eq!(fixture.decode().unwrap().thickness_record_index, INSIDE);
    }
}

#[test]
fn the_table_length_follows_the_member_count() {
    let mut fixture = Fixture::new(Some(INSIDE), Some(OUTSIDE));
    fixture.table = vec![GROUP, MEMBER, 95, INSIDE, OUTSIDE];
    assert!(fixture
        .decode()
        .unwrap()
        .wall_slots
        .unwrap()
        .outside
        .is_some());
}

#[test]
fn flags_read_tangent_chain_and_rounded_corners_apart() {
    for (tangent_chain, rounded_corners) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let mut fixture = Fixture::new(Some(INSIDE), None);
        fixture.tangent_chain = tangent_chain;
        fixture.rounded_corners = rounded_corners;
        let slots = fixture.decode().unwrap().wall_slots.unwrap();
        assert_eq!(slots.tangent_chain, tangent_chain == 1);
        assert_eq!(slots.rounded_corners, rounded_corners == 1);
    }
    let mut invalid = Fixture::new(Some(INSIDE), None);
    invalid.tangent_chain = 2;
    assert_eq!(invalid.decode(), None);
    let mut invalid = Fixture::new(Some(INSIDE), None);
    invalid.rounded_corners = 2;
    assert_eq!(invalid.decode(), None);
}

#[test]
fn a_frame_outside_the_grammar_is_not_this_form() {
    let mut no_wall = Fixture::new(None, None);
    no_wall.table = vec![GROUP, MEMBER, INSIDE];
    assert_eq!(no_wall.decode(), None);

    let mut invalid_marker = Fixture::new(Some(INSIDE), None);
    invalid_marker.corrupt = Some((23, 2));
    assert_eq!(invalid_marker.decode(), None);

    for offset in [11, 20] {
        let mut nonzero = Fixture::new(Some(INSIDE), None);
        nonzero.corrupt = Some((offset, 1));
        assert_eq!(nonzero.decode(), None, "offset {offset}");
    }

    let mut nonzero_after_slots = Fixture::new(Some(INSIDE), None);
    nonzero_after_slots.corrupt = Some((35, 1));
    assert_eq!(nonzero_after_slots.decode(), None);

    let mut group_count = Fixture::new(Some(INSIDE), None);
    group_count.corrupt = Some((47, 2));
    assert_eq!(group_count.decode(), None);

    let mut other_group = Fixture::new(Some(INSIDE), None);
    other_group.group_reference = MEMBER;
    assert_eq!(other_group.decode(), None);

    let mut gap = Fixture::new(Some(INSIDE), None);
    gap.zeros_before_table = 4;
    assert_eq!(gap.decode(), None);

    let mut short = Fixture::new(Some(INSIDE), None);
    short.zeros_before_table = 1;
    assert_eq!(short.decode(), None);
}

#[test]
fn the_table_names_the_group_every_wall_and_a_member() {
    for (prefix, shifted) in FORMS {
        for (table, group) in [
            (vec![GROUP, MEMBER, 95], GROUP),
            (vec![95, MEMBER, INSIDE], GROUP),
            (vec![GROUP, INSIDE], GROUP),
            (vec![GROUP, MEMBER, INSIDE], INSIDE),
        ] {
            let mut fixture = prefixed(prefix, shifted, Some(INSIDE), None);
            fixture.table = table;
            fixture.group_reference = group;
            assert_eq!(fixture.decode(), None);
        }
    }
    for shifted in [false, true] {
        let mut one_listed = prefixed(Prefix::Cornered, shifted, Some(INSIDE), Some(OUTSIDE));
        one_listed.table = vec![GROUP, MEMBER, 95, INSIDE];
        assert_eq!(one_listed.decode(), None);
    }
}

#[test]
fn only_the_unshifted_cornered_prefix_fixes_the_order_of_the_table() {
    for (prefix, shifted) in FORMS {
        let fixed = prefix == Prefix::Cornered && !shifted;
        for (table, in_order) in [
            (vec![GROUP, MEMBER, INSIDE], true),
            (vec![INSIDE, GROUP, MEMBER], false),
            (vec![GROUP, INSIDE, MEMBER], false),
            (vec![MEMBER, GROUP, INSIDE], false),
        ] {
            let mut fixture = prefixed(prefix, shifted, Some(INSIDE), None);
            fixture.table = table;
            let actual = fixture.decode();
            assert_eq!(actual.is_some(), in_order || !fixed);
            assert!(actual.is_none_or(|shell| shell.thickness_record_index == INSIDE));
        }
    }
    for shifted in [false, true] {
        let mut swapped = prefixed(Prefix::Cornered, shifted, Some(INSIDE), Some(OUTSIDE));
        swapped.table = vec![GROUP, MEMBER, OUTSIDE, INSIDE];
        let actual = swapped.decode();
        assert_eq!(actual.is_some(), shifted);
        if let Some(actual) = actual {
            assert_eq!(actual.thickness_record_index, INSIDE);
            let outside = actual.wall_slots.unwrap().outside.unwrap();
            assert_eq!(outside.thickness_record_index, OUTSIDE);
        }
    }
}

#[test]
fn every_present_wall_needs_a_positive_scalar() {
    let mut missing_inside = Fixture::new(Some(INSIDE), Some(OUTSIDE));
    missing_inside.scalars = vec![(OUTSIDE, 0.5)];
    assert_eq!(missing_inside.decode(), None);

    let mut missing_outside = Fixture::new(Some(INSIDE), Some(OUTSIDE));
    missing_outside.scalars = vec![(INSIDE, 0.25)];
    assert_eq!(missing_outside.decode(), None);

    let mut zero_outside = Fixture::new(Some(INSIDE), Some(OUTSIDE));
    zero_outside.scalars = vec![(INSIDE, 0.25), (OUTSIDE, 0.0)];
    assert_eq!(zero_outside.decode(), None);

    let mut negative_inside = Fixture::new(Some(INSIDE), None);
    negative_inside.scalars = vec![(INSIDE, -0.25)];
    assert_eq!(negative_inside.decode(), None);
}

const FORMS: [(Prefix, bool); 4] = [
    (Prefix::Cornered, false),
    (Prefix::Compact, false),
    (Prefix::Cornered, true),
    (Prefix::Compact, true),
];

fn prefixed(prefix: Prefix, shifted: bool, inside: Option<u32>, outside: Option<u32>) -> Fixture {
    let mut fixture = Fixture::new(inside, outside);
    fixture.prefix = prefix;
    fixture.shifted = shifted;
    if prefix == Prefix::Compact {
        fixture.slot_gap = 0;
    }
    fixture
}

#[test]
fn each_prefix_starts_its_slots_at_its_offset() {
    for ((prefix, shifted), slots_at) in FORMS.into_iter().zip([23, 22, 27, 26]) {
        let inside = prefixed(prefix, shifted, Some(INSIDE), None)
            .decode()
            .unwrap();
        assert_eq!(inside.thickness.get(), 0.25);
        assert_eq!(inside.thickness_record_index, INSIDE);
        assert!(!inside.outward);
        assert_eq!(inside.outward_offset, slots_at);
        assert_eq!(inside.wall_slots.is_some(), prefix == Prefix::Cornered);
        assert!(inside.auxiliary_references.is_empty());

        let outside = prefixed(prefix, shifted, None, Some(OUTSIDE))
            .decode()
            .unwrap();
        assert_eq!(outside.thickness.get(), 0.5);
        assert_eq!(outside.thickness_record_index, OUTSIDE);
        assert!(outside.outward);
        assert_eq!(outside.outward_offset, slots_at + 1);
    }
}

#[test]
fn the_shifted_cornered_prefix_reads_its_flags_by_position_with_a_loss() {
    use crate::loss::F3dLossCode;
    for head_flag in [0, 1] {
        for (tangent_chain, rounded_corners) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let mut fixture = prefixed(Prefix::Cornered, true, Some(INSIDE), Some(OUTSIDE));
            fixture.tangent_chain = tangent_chain;
            fixture.rounded_corners = rounded_corners;
            fixture.corrupt = Some((21, head_flag));
            let (operation, losses) = fixture.decode_with_losses();
            let operation = operation.unwrap();
            assert_eq!(
                operation.prefix_flag,
                Some(DesignShellPrefixFlag {
                    value: head_flag == 1,
                    offset: 21,
                })
            );
            let mut expected = vec![F3dLossCode::FeatureShellPrefixFlagAssumed.kind()];
            if rounded_corners == 1 {
                expected.push(F3dLossCode::FeatureShellSlotOrderAssumed.kind());
            }
            assert_eq!(
                losses
                    .iter()
                    .map(|loss| loss.code.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            let message = &losses[0].message;
            assert!(
                message.contains(&format!(
                    "byte {tangent_chain} at primary-header offset 25 and byte {rounded_corners} at offset 26"
                )),
                "{message}"
            );
            assert!(
                message.contains(&format!("Boolean {head_flag} at primary-header offset 21")),
                "{message}"
            );
            let slots = operation.wall_slots.unwrap();
            assert_eq!(slots.tangent_chain, tangent_chain == 1);
            assert_eq!(slots.rounded_corners, rounded_corners == 1);
            assert_eq!(slots.outside.unwrap().thickness_record_index, OUTSIDE);
        }
    }
    for (offset, value) in [
        (11, 1),
        (20, 0),
        (20, 2),
        (21, 2),
        (22, 1),
        (24, 1),
        (25, 2),
        (26, 2),
    ] {
        let mut fixture = prefixed(Prefix::Cornered, true, Some(INSIDE), None);
        fixture.corrupt = Some((offset, value));
        assert_eq!(fixture.decode(), None, "offset {offset}");
    }
}

#[test]
fn the_shifted_compact_prefix_keeps_both_of_its_booleans() {
    for head_flag in [0, 1] {
        for flag in [0, 1] {
            let mut fixture = prefixed(Prefix::Compact, true, Some(INSIDE), None);
            fixture.flag = flag;
            fixture.corrupt = Some((21, head_flag));
            let (operation, losses) = fixture.decode_with_losses();
            let operation = operation.unwrap();
            assert_eq!(operation.thickness_record_index, INSIDE);
            assert_eq!(
                operation.prefix_flag,
                Some(DesignShellPrefixFlag {
                    value: head_flag == 1,
                    offset: 21,
                })
            );
            assert_eq!(losses.len(), 1);
            let message = &losses[0].message;
            for stored in [
                format!("Boolean {flag} at byte 25 (primary-header offset 25"),
                format!("Boolean {head_flag} at primary-header offset 21"),
            ] {
                assert!(message.contains(&stored), "{message}");
            }
        }
    }
}

#[test]
fn the_unshifted_cornered_prefix_assumes_nothing() {
    for tangent_chain in [0, 1] {
        for rounded_corners in [0, 1] {
            let mut fixture = Fixture::new(Some(INSIDE), Some(OUTSIDE));
            fixture.tangent_chain = tangent_chain;
            fixture.rounded_corners = rounded_corners;
            let (operation, losses) = fixture.decode_with_losses();
            assert_eq!(operation.unwrap().prefix_flag, None);
            assert!(losses.is_empty(), "{losses:?}");
        }
    }
}

#[test]
fn two_walls_of_one_scalar_read_only_in_the_unshifted_prefix() {
    for shifted in [false, true] {
        let mut same = prefixed(Prefix::Cornered, shifted, Some(INSIDE), Some(INSIDE));
        same.table = vec![GROUP, MEMBER, INSIDE, INSIDE];
        let actual = same.decode();
        assert_eq!(actual.is_some(), !shifted);
        if let Some(actual) = actual {
            assert_eq!(actual.thickness.get(), 0.25);
            let outside = actual.wall_slots.unwrap().outside.unwrap();
            assert_eq!(outside.thickness.get(), 0.25);
        }
    }
}

#[test]
fn two_walls_need_a_further_reference() {
    for shifted in [false, true] {
        let mut no_other = prefixed(Prefix::Cornered, shifted, Some(INSIDE), Some(OUTSIDE));
        no_other.table = vec![GROUP, INSIDE, OUTSIDE];
        assert_eq!(no_other.decode(), None);
    }
}

#[test]
fn the_compact_boolean_is_stored_reported_and_leaves_the_wall_direction() {
    for (shifted, header_offset) in [(false, 21), (true, 25)] {
        for flag in [0, 1] {
            let mut fixture = prefixed(Prefix::Compact, shifted, Some(INSIDE), None);
            fixture.flag = flag;
            fixture.lead = 48_192;
            let (operation, losses) = fixture.decode_with_losses();
            let operation = operation.unwrap();
            let offset = 48_192 + header_offset;
            assert!(!operation.outward);
            assert_eq!(
                operation.prefix_flag,
                Some(DesignShellPrefixFlag {
                    value: flag == 1 && !shifted,
                    offset: 48_192 + 21,
                })
            );
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::FeatureShellPrefixFlagAssumed.kind()
            );
            assert!(
                losses[0].message.contains(&format!(
                    "Boolean {flag} at byte {offset} (primary-header offset {header_offset} of its compact prefix)"
                )),
                "{}",
                losses[0].message
            );
            assert!(losses[0].message.contains("DR-315"));
        }
        let mut invalid = prefixed(Prefix::Compact, shifted, Some(INSIDE), None);
        invalid.flag = 2;
        assert_eq!(invalid.decode(), None);
    }
}

#[test]
fn every_prefix_keeps_its_auxiliary_references() {
    for (prefix, shifted) in FORMS {
        for typed in [false, true] {
            let mut fixture = prefixed(prefix, shifted, Some(INSIDE), None);
            fixture.auxiliary = vec![95, 96];
            fixture.typed = typed;
            let operation = fixture.decode().unwrap();
            assert_eq!(operation.auxiliary_references, vec![95, 96]);
            assert_eq!(operation.thickness_record_index, INSIDE);
        }
    }

    // The zero run at 39, the count at 43, its reference at 47 and the zero
    // run at 58.
    for (offset, value) in [(42, 1), (43, 2), (47, 2), (58, 1)] {
        let mut fixture = prefixed(Prefix::Cornered, true, Some(INSIDE), None);
        fixture.auxiliary = vec![95];
        fixture.corrupt = Some((offset, value));
        assert_eq!(fixture.decode(), None, "offset {offset}");
    }
}

#[test]
fn a_prefix_without_the_corner_boolean_stores_one_wall() {
    for shifted in [false, true] {
        let both = prefixed(Prefix::Compact, shifted, Some(INSIDE), Some(OUTSIDE));
        assert_eq!(both.decode(), None);
    }
    for (prefix, shifted) in FORMS {
        let mut none = prefixed(prefix, shifted, None, None);
        none.table = vec![GROUP, MEMBER, INSIDE];
        assert_eq!(none.decode(), None);
    }
}

#[test]
fn the_compact_prefix_admits_four_zero_bytes_before_the_auxiliary_count() {
    for shifted in [false, true] {
        for outside in [None, Some(OUTSIDE)] {
            let inside = outside.is_none().then_some(INSIDE);
            let mut fixture = prefixed(Prefix::Compact, shifted, inside, outside);
            fixture.slot_gap = 4;
            fixture.class_tag = *b"511";
            let actual = fixture.decode().expect("compact Shell with a zero run");
            assert_eq!(actual.outward, outside.is_some());
            assert_eq!(actual.thickness_record_index, outside.or(inside).unwrap());
            fixture.slot_gap = 8;
            assert_eq!(fixture.decode(), None);
        }
    }
    let mut cornered = Fixture::new(Some(INSIDE), None);
    cornered.slot_gap = 0;
    assert_eq!(cornered.decode(), None);
}

#[test]
fn typed_references_admit_one_or_three_zero_bytes_before_the_table() {
    for (prefix, shifted) in FORMS {
        for (zeros, decodes) in [(1, true), (2, false), (3, true), (4, false)] {
            let mut fixture = prefixed(prefix, shifted, Some(INSIDE), None);
            fixture.typed = true;
            fixture.zeros_before_table = zeros;
            let actual = fixture.decode();
            assert_eq!(actual.is_some(), decodes, "{zeros} zero bytes");
            if let Some(actual) = actual {
                assert_eq!(actual.thickness.get(), 0.25);
                assert_eq!(actual.thickness_record_index, INSIDE);
                assert!(!actual.outward);
            }
        }
    }
}
