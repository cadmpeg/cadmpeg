// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::direct_face::exact_direct_face_operation;
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::records::feature::direct_face::{DesignDirectFaceOperation, DesignShellOperation};
use crate::records::references::DesignClassTag;
use crate::test_support::{indexed_header, lp_utf16};

const SHELL_TYPE_GUID: &str = "E8063467-BC05-4688-8196-AECB90F0EFEE";
const GROUP: u32 = 91;
const MEMBER: u32 = 92;
const INSIDE: u32 = 93;
const OUTSIDE: u32 = 94;

#[derive(Clone)]
struct Fixture {
    /// The presence byte and the block that it states.
    property_block: Vec<u8>,
    class_tag: [u8; 3],
    tangent_chain: u8,
    /// The corner Boolean of a version-3 scope.
    rounded_corners: Option<u8>,
    /// Zero bytes between the slots and the auxiliary-reference count.
    zeros_after_slots: usize,
    inside: Option<u32>,
    outside: Option<u32>,
    table: Vec<u32>,
    group_reference: u32,
    zeros_before_table: usize,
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
            property_block: vec![0],
            class_tag: *b"412",
            tangent_chain: 0,
            rounded_corners: Some(0),
            zeros_after_slots: 4,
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
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&self.property_block);
        bytes.push(self.tangent_chain);
        bytes.extend(self.rounded_corners);
        for slot in [self.inside, self.outside] {
            match slot {
                Some(record) => marked(&mut bytes, record),
                None => bytes.push(0),
            }
        }
        bytes.resize(bytes.len() + self.zeros_after_slots, 0);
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

    /// A version-2 scope, which stores one option.
    fn version_two(inside: Option<u32>, outside: Option<u32>) -> Self {
        let mut fixture = Self::new(inside, outside);
        fixture.rounded_corners = None;
        fixture.zeros_after_slots = 0;
        fixture
    }

    fn with_empty_property_block(mut self) -> Self {
        self.property_block = vec![1, 0, 0, 0, 0];
        self
    }

    fn decode(&self) -> Option<DesignShellOperation> {
        let frame = self.bytes();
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
        match exact_direct_face_operation(&bytes, &records, &scope) {
            Some(DesignDirectFaceOperation::Shell(operation)) => Some(operation),
            Some(_) => panic!("expected a Shell operation"),
            None => None,
        }
    }
}

#[test]
fn typed_references_read_as_the_plain_slots_group_and_table() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let decode = |typed: bool| {
        let mut fixture = Fixture::version_two(Some(INSIDE), None);
        fixture.tangent_chain = 1;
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
        crate::design::decode::scopes::thicken_shell::exact_shell_wall_slots(
            &bytes, &records, &scope,
        )
    };
    let plain = decode(false);
    let typed = decode(true);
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
    assert!(typed.tangent_chain && plain.tangent_chain);
}

#[test]
fn each_wall_slot_selects_its_direction_and_scalar() {
    let inside = Fixture::new(Some(INSIDE), None).decode().unwrap();
    assert_eq!(inside.thickness.get(), 0.25);
    assert_eq!(inside.thickness_record_index, INSIDE);
    assert!(!inside.outward);
    assert_eq!(inside.outward_offset, 23);
    assert_eq!(inside.group_record_index, Some(GROUP));
    assert_eq!(inside.outside, None);

    let outside = Fixture::new(None, Some(OUTSIDE)).decode().unwrap();
    assert_eq!(outside.thickness.get(), 0.5);
    assert_eq!(outside.thickness_record_index, OUTSIDE);
    assert!(outside.outward);
    assert_eq!(outside.outward_offset, 24);
    assert_eq!(outside.outside, None);

    let both = Fixture::new(Some(INSIDE), Some(OUTSIDE)).decode().unwrap();
    assert_eq!(both.thickness.get(), 0.25);
    assert_eq!(both.thickness_record_index, INSIDE);
    assert!(!both.outward);
    let wall = both.outside.unwrap();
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
    assert!(fixture.decode().unwrap().outside.is_some());
}

#[test]
fn each_scope_version_reads_its_options_after_the_property_block() {
    for shifted in [false, true] {
        for tangent_chain in [0, 1] {
            for rounded_corners in [None, Some(0), Some(1)] {
                let mut fixture = match rounded_corners {
                    None => Fixture::version_two(Some(INSIDE), None),
                    Some(_) => Fixture::new(Some(INSIDE), None),
                };
                fixture.tangent_chain = tangent_chain;
                fixture.rounded_corners = rounded_corners;
                if shifted {
                    fixture = fixture.with_empty_property_block();
                }
                let operation = fixture.decode().unwrap();
                assert_eq!(operation.tangent_chain, tangent_chain == 1);
                assert_eq!(
                    operation.rounded_corners,
                    rounded_corners.map(|corners| corners == 1)
                );
                assert_eq!(operation.thickness_record_index, INSIDE);
                assert!(!operation.outward);
                assert_eq!(
                    operation.outward_offset,
                    22 + u64::from(rounded_corners.is_some()) + if shifted { 4 } else { 0 }
                );
            }
        }
    }
    for fixture in [
        Fixture::new(Some(INSIDE), None),
        Fixture::version_two(Some(INSIDE), None),
    ] {
        let mut invalid = fixture.clone();
        invalid.tangent_chain = 2;
        assert_eq!(invalid.decode(), None);
        let mut invalid = fixture;
        invalid.rounded_corners = Some(2);
        assert_eq!(invalid.decode(), None);
    }
}

#[test]
fn a_property_block_with_a_property_is_not_this_form() {
    for (offset, value) in [(11, 1), (19, 1), (20, 0), (20, 2), (21, 1), (24, 1)] {
        for fixture in [
            Fixture::new(Some(INSIDE), None),
            Fixture::version_two(Some(INSIDE), None),
        ] {
            let mut fixture = fixture.with_empty_property_block();
            fixture.corrupt = Some((offset, value));
            assert_eq!(fixture.decode(), None, "offset {offset}");
        }
    }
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

#[test]
fn a_scope_keeps_its_auxiliary_references() {
    for typed in [false, true] {
        for fixture in [
            Fixture::new(Some(INSIDE), None),
            Fixture::version_two(Some(INSIDE), None),
        ] {
            let mut fixture = fixture.with_empty_property_block();
            fixture.auxiliary = vec![95, 96];
            fixture.typed = typed;
            let operation = fixture.decode().unwrap();
            assert_eq!(operation.auxiliary_references, vec![95, 96]);
            assert_eq!(operation.thickness_record_index, INSIDE);
        }
    }

    // The count at 38, its reference at 42 and the zero run at 53.
    for (offset, value) in [(38, 2), (42, 2), (53, 1), (56, 1)] {
        let mut fixture = Fixture::version_two(Some(INSIDE), None).with_empty_property_block();
        fixture.auxiliary = vec![95];
        fixture.corrupt = Some((offset, value));
        assert_eq!(fixture.decode(), None, "offset {offset}");
    }
}

#[test]
fn one_wall_scalar_can_be_any_ordered_reference_but_the_group() {
    for table in [
        vec![INSIDE, GROUP, MEMBER],
        vec![GROUP, MEMBER, INSIDE],
        vec![GROUP, MEMBER, 95, INSIDE],
    ] {
        let mut fixture = Fixture::version_two(Some(INSIDE), None);
        fixture.table = table;
        assert_eq!(fixture.decode().unwrap().thickness_record_index, INSIDE);
    }

    for table in [
        vec![GROUP, MEMBER, 95],
        vec![95, MEMBER, INSIDE],
        vec![GROUP, INSIDE],
    ] {
        let mut fixture = Fixture::version_two(Some(INSIDE), None);
        fixture.table = table;
        assert_eq!(fixture.decode(), None);
    }

    let mut wall_is_group = Fixture::version_two(Some(INSIDE), None);
    wall_is_group.group_reference = INSIDE;
    assert_eq!(wall_is_group.decode(), None);
}

#[test]
fn a_typed_version_two_scope_admits_one_zero_byte_before_the_table() {
    for (fixture, admits_one) in [
        (Fixture::new(Some(INSIDE), None), false),
        (Fixture::version_two(Some(INSIDE), None), true),
    ] {
        for typed in [false, true] {
            for (zeros, admitted) in [(1, typed && admits_one), (2, false), (3, true), (4, false)] {
                let mut fixture = fixture.clone();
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
fn a_version_two_scope_admits_four_zero_bytes_after_its_slots() {
    for outside in [None, Some(OUTSIDE)] {
        let inside = outside.is_none().then_some(INSIDE);
        let mut fixture = Fixture::version_two(inside, outside);
        fixture.zeros_after_slots = 4;
        let actual = fixture.decode().expect("Shell with four zero bytes");
        assert_eq!(actual.outward, outside.is_some());
        assert_eq!(actual.rounded_corners, None);
        assert_eq!(
            actual.thickness_record_index,
            if outside.is_some() { OUTSIDE } else { INSIDE }
        );
    }
}
