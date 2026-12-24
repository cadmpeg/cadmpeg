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

#[derive(Clone)]
enum Prefix {
    Cornered,
    Compact,
    CompactTwelveZero,
    Marked,
    Counted(Vec<u32>),
}

#[derive(Clone)]
struct Fixture {
    prefix: Prefix,
    flag: u8,
    class_tag: [u8; 3],
    tangent_chain: u8,
    rounded_corners: u8,
    inside: Option<u32>,
    outside: Option<u32>,
    table: Vec<u32>,
    group_reference: u32,
    zeros_before_table: usize,
    /// Counted references after the slots of a prefix other than `Counted`.
    auxiliary: Vec<u32>,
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
            flag: 0,
            class_tag: *b"412",
            tangent_chain: 0,
            rounded_corners: 0,
            inside,
            outside,
            table,
            group_reference: GROUP,
            zeros_before_table: 3,
            auxiliary: Vec::new(),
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
        match self.prefix {
            Prefix::Cornered => {
                bytes.extend_from_slice(&[0; 10]);
                bytes.push(self.tangent_chain);
                bytes.push(self.rounded_corners);
            }
            Prefix::Compact | Prefix::CompactTwelveZero => {
                bytes.extend_from_slice(&[0; 10]);
                bytes.push(self.flag);
            }
            Prefix::Marked | Prefix::Counted(_) => {
                bytes.extend_from_slice(&[0; 9]);
                bytes.push(1);
                bytes.push(self.flag);
                bytes.extend_from_slice(&[0, 0, 0, 1]);
            }
        }
        if matches!(self.prefix, Prefix::Counted(_)) {
            bytes.push(0);
        }
        for slot in [self.inside, self.outside] {
            match slot {
                Some(record) => marked(&mut bytes, record),
                None => bytes.push(0),
            }
        }
        if !matches!(self.prefix, Prefix::Compact | Prefix::Marked) {
            bytes.extend_from_slice(&[0; 4]);
        }
        let auxiliary = match &self.prefix {
            Prefix::Counted(auxiliary) => auxiliary,
            _ => &self.auxiliary,
        };
        bytes.extend_from_slice(&u32::try_from(auxiliary.len()).unwrap().to_le_bytes());
        for record in auxiliary {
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
        self.decode_bytes(self.bytes())
    }

    fn decode_bytes(&self, frame: Vec<u8>) -> (Option<DesignShellOperation>, Vec<LossNote>) {
        let mut bytes = vec![0; self.lead];
        bytes.extend(frame);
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
    assert_eq!(inside.group_record_index, Some(GROUP));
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
}

#[test]
fn the_table_must_end_with_every_wall_in_slot_order() {
    let mut swapped = Fixture::new(Some(INSIDE), Some(OUTSIDE));
    swapped.table = vec![GROUP, MEMBER, OUTSIDE, INSIDE];
    assert_eq!(swapped.decode(), None);

    let mut one_listed = Fixture::new(Some(INSIDE), Some(OUTSIDE));
    one_listed.table = vec![GROUP, MEMBER, 95, INSIDE];
    assert_eq!(one_listed.decode(), None);

    let mut no_selection = Fixture::new(Some(INSIDE), None);
    no_selection.table = vec![GROUP, INSIDE];
    assert_eq!(no_selection.decode(), None);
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

fn prefixed(prefix: Prefix, inside: Option<u32>, outside: Option<u32>) -> Fixture {
    let mut fixture = Fixture::new(inside, outside);
    fixture.prefix = prefix;
    fixture
}

#[test]
fn each_prefix_starts_its_slots_at_its_offset() {
    for (prefix, slots_at) in [
        (Prefix::Compact, 22),
        (Prefix::Marked, 26),
        (Prefix::Counted(Vec::new()), 27),
    ] {
        let inside = prefixed(prefix.clone(), Some(INSIDE), None)
            .decode()
            .unwrap();
        assert_eq!(inside.thickness.get(), 0.25);
        assert_eq!(inside.thickness_record_index, INSIDE);
        assert!(!inside.outward);
        assert_eq!(inside.outward_offset, slots_at);
        assert_eq!(inside.wall_slots, None);
        assert_eq!(inside.group_record_index, Some(GROUP));
        assert!(inside.auxiliary_references.is_empty());

        let outside = prefixed(prefix, None, Some(OUTSIDE)).decode().unwrap();
        assert_eq!(outside.thickness.get(), 0.5);
        assert_eq!(outside.thickness_record_index, OUTSIDE);
        assert!(outside.outward);
        assert_eq!(outside.outward_offset, slots_at + 1);
    }
}

#[test]
fn the_offset_21_boolean_leaves_the_wall_direction_to_the_slot() {
    for prefix in [Prefix::Compact, Prefix::Marked, Prefix::Counted(Vec::new())] {
        for flag in [0, 1] {
            let mut fixture = prefixed(prefix.clone(), Some(INSIDE), None);
            fixture.flag = flag;
            assert!(!fixture.decode().unwrap().outward);
        }
        let mut invalid = prefixed(prefix, Some(INSIDE), None);
        invalid.flag = 2;
        assert_eq!(invalid.decode(), None);
    }
}

#[test]
fn the_offset_21_boolean_is_stored_and_reported() {
    for (prefix, name) in [
        (Prefix::Compact, "compact"),
        (Prefix::Marked, "marked"),
        (Prefix::Counted(Vec::new()), "counted"),
    ] {
        let mut stored = Vec::new();
        for flag in [0, 1] {
            let mut fixture = prefixed(prefix.clone(), Some(INSIDE), None);
            fixture.flag = flag;
            let (operation, losses) = fixture.decode_with_losses();
            let operation = operation.unwrap();
            assert_eq!(
                operation.prefix_flag,
                Some(DesignShellPrefixFlag {
                    value: flag == 1,
                    offset: 21,
                })
            );
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::FeatureShellPrefixFlagAssumed.kind()
            );
            assert!(
                losses[0].message.contains(&format!(
                    "Boolean {flag} at byte 21 (primary-header offset 21 of its {name} prefix)"
                )),
                "{}",
                losses[0].message
            );
            assert!(losses[0].message.contains("DR-315"));
            stored.push(operation);
        }
        assert_ne!(stored[0], stored[1]);

        let mut placed = prefixed(prefix, Some(INSIDE), None);
        placed.flag = 1;
        placed.lead = 48_192;
        let (operation, losses) = placed.decode_with_losses();
        assert_eq!(operation.unwrap().prefix_flag.unwrap().offset, 48_213);
        assert!(
            losses[0].message.contains(&format!(
                "Boolean 1 at byte 48213 (primary-header offset 21 of its {name} prefix)"
            )),
            "{}",
            losses[0].message
        );
    }

    let (cornered, losses) = Fixture::new(Some(INSIDE), None).decode_with_losses();
    assert_eq!(cornered.unwrap().prefix_flag, None);
    assert!(losses.is_empty());
}

#[test]
fn the_counted_prefix_keeps_its_auxiliary_references() {
    let fixture = prefixed(Prefix::Counted(vec![95, 96]), Some(INSIDE), None);
    let operation = fixture.decode().unwrap();
    assert_eq!(operation.auxiliary_references, vec![95, 96]);
    assert_eq!(operation.thickness_record_index, INSIDE);
    assert_eq!(operation.outward_offset, 27);

    let mut unmarked = prefixed(Prefix::Counted(vec![95]), Some(INSIDE), None);
    unmarked.corrupt = Some((47, 2));
    assert_eq!(unmarked.decode(), None);

    let mut trailing = prefixed(Prefix::Counted(vec![95]), Some(INSIDE), None);
    trailing.corrupt = Some((58, 1));
    assert_eq!(trailing.decode(), None);
}

#[test]
fn the_wall_scalar_can_be_any_ordered_reference_but_the_group() {
    for table in [
        vec![INSIDE, GROUP, MEMBER],
        vec![GROUP, MEMBER, INSIDE],
        vec![GROUP, MEMBER, 95, INSIDE],
    ] {
        let mut fixture = prefixed(Prefix::Marked, Some(INSIDE), None);
        fixture.table = table;
        assert_eq!(fixture.decode().unwrap().thickness_record_index, INSIDE);
    }

    let mut unlisted_wall = prefixed(Prefix::Marked, Some(INSIDE), None);
    unlisted_wall.table = vec![GROUP, MEMBER, 95];
    assert_eq!(unlisted_wall.decode(), None);

    let mut unlisted_group = prefixed(Prefix::Marked, Some(INSIDE), None);
    unlisted_group.table = vec![95, MEMBER, INSIDE];
    assert_eq!(unlisted_group.decode(), None);

    let mut two_references = prefixed(Prefix::Marked, Some(INSIDE), None);
    two_references.table = vec![GROUP, INSIDE];
    assert_eq!(two_references.decode(), None);

    let mut wall_is_group = prefixed(Prefix::Marked, Some(INSIDE), None);
    wall_is_group.group_reference = INSIDE;
    assert_eq!(wall_is_group.decode(), None);
}

#[test]
fn a_prefix_without_the_cornered_flags_stores_one_wall() {
    for prefix in [Prefix::Compact, Prefix::Marked, Prefix::Counted(Vec::new())] {
        let both = prefixed(prefix.clone(), Some(INSIDE), Some(OUTSIDE));
        assert_eq!(both.decode(), None);
        let mut none = prefixed(prefix, None, None);
        none.table = vec![GROUP, MEMBER, INSIDE];
        assert_eq!(none.decode(), None);
    }
}

#[test]
fn the_marked_prefix_constants_admit_the_form() {
    for class_tag in [*b"369", *b"396", *b"430"] {
        let mut fixture = prefixed(Prefix::Marked, Some(INSIDE), None);
        fixture.class_tag = class_tag;
        assert_eq!(fixture.decode().unwrap().thickness_record_index, INSIDE);
    }
    for (offset, value) in [(11, 1), (20, 0), (22, 1), (25, 2), (37, 1)] {
        let mut fixture = prefixed(Prefix::Marked, Some(INSIDE), None);
        fixture.corrupt = Some((offset, value));
        assert_eq!(fixture.decode(), None, "offset {offset}");
    }
    let mut marked_zero = prefixed(Prefix::Marked, Some(INSIDE), None);
    marked_zero.corrupt = Some((25, 0));
    assert_eq!(marked_zero.decode().unwrap().thickness_record_index, INSIDE);

    let mut counted_separator = prefixed(Prefix::Counted(Vec::new()), Some(INSIDE), None);
    counted_separator.corrupt = Some((26, 2));
    assert_eq!(counted_separator.decode(), None);
}

#[test]
fn the_option_bytes_are_reported_and_state_no_option() {
    for (prefix, offsets) in [
        (Prefix::Marked, &[25][..]),
        (Prefix::Counted(Vec::new()), &[25, 26][..]),
    ] {
        let mut operations = Vec::new();
        for values in [[0, 0], [0, 1], [1, 0], [1, 1]] {
            let mut fixture = prefixed(prefix.clone(), Some(INSIDE), None);
            fixture.lead = 48_192;
            let mut bytes = fixture.bytes();
            for (offset, value) in offsets.iter().zip(values) {
                bytes[*offset] = value;
            }
            let (operation, losses) = fixture.decode_bytes(bytes);
            let operation = operation.unwrap();
            assert_eq!(operation.wall_slots, None);
            let note = losses
                .iter()
                .find(|loss| loss.code.local_code() == "feature.shell-prefix-flag-assumed")
                .unwrap();
            for (offset, value) in offsets.iter().zip(values) {
                let stored = format!(
                    "byte {value} at byte {} (primary-header offset {offset})",
                    48_192 + offset
                );
                assert!(note.message.contains(&stored), "{}", note.message);
            }
            operations.push(operation);
        }
        assert!(operations
            .iter()
            .all(|operation| *operation == operations[0]));
    }

    for (offset, value) in [(11, 1), (20, 0), (22, 1), (24, 1), (25, 2), (26, 2)] {
        let mut fixture = prefixed(Prefix::Counted(Vec::new()), Some(INSIDE), None);
        fixture.corrupt = Some((offset, value));
        assert_eq!(fixture.decode(), None, "offset {offset}");
    }
}

#[test]
fn the_marked_prefix_keeps_its_auxiliary_references() {
    for typed in [false, true] {
        let mut fixture = prefixed(Prefix::Marked, Some(INSIDE), None);
        fixture.auxiliary = vec![95, 96];
        fixture.typed = typed;
        let operation = fixture.decode().unwrap();
        assert_eq!(operation.auxiliary_references, vec![95, 96]);
        assert_eq!(operation.thickness_record_index, INSIDE);
        assert_eq!(operation.outward_offset, 26);
    }

    // The count at 38, its reference at 42 and the zero run at 53.
    for (offset, value) in [(38, 2), (42, 2), (53, 1), (56, 1)] {
        let mut fixture = prefixed(Prefix::Marked, Some(INSIDE), None);
        fixture.auxiliary = vec![95];
        fixture.corrupt = Some((offset, value));
        assert_eq!(fixture.decode(), None, "offset {offset}");
    }
}

#[test]
fn a_reference_count_in_the_cornered_or_compact_prefix_is_not_this_form() {
    for prefix in [Prefix::Cornered, Prefix::Compact, Prefix::CompactTwelveZero] {
        let mut fixture = prefixed(prefix, Some(INSIDE), None);
        assert!(fixture.decode().is_some());
        fixture.auxiliary = vec![95];
        assert_eq!(fixture.decode(), None);
    }
}

#[test]
fn typed_compact_and_marked_scopes_admit_one_zero_byte_before_the_table() {
    for (prefix, admits_one) in [
        (Prefix::Cornered, false),
        (Prefix::Compact, true),
        (Prefix::Marked, true),
        (Prefix::Counted(Vec::new()), false),
    ] {
        for typed in [false, true] {
            for (zeros, admitted) in [(1, typed && admits_one), (2, false), (3, true), (4, false)] {
                let mut fixture = prefixed(prefix.clone(), Some(INSIDE), None);
                fixture.typed = typed;
                fixture.zeros_before_table = zeros;
                let operation = fixture.decode();
                assert_eq!(operation.is_some(), admitted, "{zeros} zero bytes");
                assert!(operation.is_none_or(|shell| shell.thickness_record_index == INSIDE));
                let table_at = fixture.encode().1;
                for offset in table_at - zeros..table_at {
                    fixture.corrupt = Some((offset, 1));
                    assert_eq!(fixture.decode(), None, "offset {offset}");
                }
            }
        }
    }
}

#[test]
fn compact_shell_prefix_admits_twelve_zero_tail() {
    for outside in [None, Some(OUTSIDE)] {
        let inside = outside.is_none().then_some(INSIDE);
        let mut fixture = prefixed(Prefix::CompactTwelveZero, inside, outside);
        fixture.class_tag = *b"511";
        let actual = fixture.decode().expect("compact 12-zero shell");
        assert_eq!(actual.outward, outside.is_some());
        assert_eq!(
            actual.thickness_record_index,
            if outside.is_some() { OUTSIDE } else { INSIDE }
        );
    }
}

#[test]
fn shell_wall_slots_accept_typed_local_references() {
    for prefix in [
        Prefix::Cornered,
        Prefix::Compact,
        Prefix::Marked,
        Prefix::Counted(vec![97]),
    ] {
        let mut fixture = Fixture::new(Some(INSIDE), None);
        fixture.prefix = prefix;
        fixture.typed = true;
        let actual = fixture.decode().expect("typed wall slots");
        assert_eq!(actual.thickness.get(), 0.25);
        assert_eq!(actual.thickness_record_index, INSIDE);
        assert!(!actual.outward);
    }
}

#[test]
fn counted_shell_nonzero_prefix_keeps_inside_first_wall() {
    let mut fixture = Fixture::new(Some(INSIDE), None);
    fixture.prefix = Prefix::Counted(Vec::new());
    fixture.corrupt = Some((26, 1));
    let (operation, losses) = fixture.decode_with_losses();
    let operation = operation.expect("counted Shell with a nonzero prefix byte");
    assert_eq!(operation.thickness.get(), 0.25);
    assert_eq!(operation.thickness_record_index, INSIDE);
    assert!(!operation.outward);
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.shell-slot-order-assumed"));
}
