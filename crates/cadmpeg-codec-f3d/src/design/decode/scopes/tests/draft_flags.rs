// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::draft::exact_draft_operation_with_owners;
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::design::DesignFeatureFamily;
use crate::records::feature::direct_face::{
    DesignDraftFlags, DesignDraftOperation, DesignDraftTwoSided,
};
use crate::records::references::DesignClassTag;
use crate::test_support::{indexed_header, lp_utf16};

const DRAFT_TYPE_GUID: &str = "F4163A07-9E71-4C46-BD92-ACE5B5B40BED";
const SCOPE: u32 = 90;
const ANGLE: u32 = 95;
const OPPOSITE: u32 = 96;

#[derive(Clone)]
struct Fixture {
    form: u32,
    constant: u32,
    flipped: u8,
    tangent_chain: u8,
    mode: u32,
    angle_reference: u32,
    opposite_reference: u32,
    zero_at_11: u8,
    /// The property-block presence byte and the block that follows it.
    property_block: Vec<u8>,
    opposite_value: f64,
    tail: Vec<u8>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            form: 3,
            constant: 1,
            flipped: 0,
            tangent_chain: 0,
            mode: 1,
            angle_reference: ANGLE,
            opposite_reference: OPPOSITE,
            zero_at_11: 0,
            property_block: vec![0],
            opposite_value: 0.0,
            tail: vec![0; 20],
        }
    }

    fn bytes(&self) -> Vec<u8> {
        fn marked(bytes: &mut Vec<u8>, record: u32) {
            bytes.push(1);
            bytes.extend_from_slice(&record.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
        }
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"331", SCOPE);
        bytes.push(self.zero_at_11);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&self.property_block);
        bytes.extend_from_slice(&self.form.to_le_bytes());
        bytes.extend_from_slice(&self.constant.to_le_bytes());
        bytes.push(self.flipped);
        bytes.push(self.tangent_chain);
        bytes.extend_from_slice(&self.mode.to_le_bytes());
        marked(&mut bytes, self.angle_reference);
        marked(&mut bytes, self.opposite_reference);
        bytes.extend_from_slice(&self.tail);
        let table = [91_u32, 92, 93, 94, ANGLE, OPPOSITE];
        bytes.extend_from_slice(&u32::try_from(table.len()).unwrap().to_le_bytes());
        for record in table {
            marked(&mut bytes, record);
        }
        bytes.extend_from_slice(&17_u32.to_le_bytes());
        lp_utf16(&mut bytes, "Dépouille");
        let mut tail = [0; 78];
        tail[0..4].copy_from_slice(&2_u32.to_le_bytes());
        tail[31..35].copy_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&tail);
        indexed_header(&mut bytes, *b"258", SCOPE);
        for (record, ordinal, value) in [(ANGLE, 0_u8, 0.25), (OPPOSITE, 1, self.opposite_value)] {
            let mut scalar = vec![0; 104];
            scalar[0..4].copy_from_slice(&3_u32.to_le_bytes());
            scalar[4..7].copy_from_slice(b"277");
            scalar[7..11].copy_from_slice(&record.to_le_bytes());
            scalar[24] = 1;
            scalar[25..29].copy_from_slice(&SCOPE.to_le_bytes());
            scalar[35] = ordinal;
            scalar[40..48].copy_from_slice(&f64::to_le_bytes(value));
            bytes.extend_from_slice(&scalar);
            indexed_header(&mut bytes, *b"261", record);
        }
        bytes
    }

    fn decode(&self) -> Option<DesignDraftOperation> {
        let bytes = self.bytes();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let class_tag = DesignClassTag::try_from("331".to_owned()).unwrap();
        let scope = parse_parameter_scope_with_type_guid(
            &bytes,
            &records,
            SCOPE,
            &class_tag,
            0,
            Some(DRAFT_TYPE_GUID),
        )
        .unwrap()
        .expect("Draft scope");
        assert_eq!(
            crate::design::design_feature_family(&scope.kind()),
            Some(DesignFeatureFamily::Draft)
        );
        assert_eq!(scope.source_kind_name(), "Dépouille");
        exact_draft_operation_with_owners(&bytes, &records, &scope, &[])
    }
}

#[test]
fn the_type_guid_selects_draft_for_a_localized_name() {
    let operation = Fixture::new().decode().unwrap();
    assert_eq!(operation.angle.get(), 0.25);
    assert_eq!(operation.angle_record_index, ANGLE);
    assert_eq!(operation.opposite_angle_record_index, OPPOSITE);
}

#[test]
fn an_empty_property_block_moves_the_prologue_four_bytes_on() {
    let mut fixture = Fixture::new();
    fixture.flipped = 1;
    fixture.mode = 2;
    fixture.opposite_value = 0.5;
    let expected = fixture.decode().unwrap().flags;
    assert!(expected.is_some());
    fixture.property_block = vec![1, 0, 0, 0, 0];
    assert_eq!(fixture.decode().unwrap().flags, expected);

    fixture.opposite_value = 0.0;
    for block in [vec![1, 1, 0, 0, 0], vec![2, 0, 0, 0, 0]] {
        fixture.property_block = block;
        assert_eq!(fixture.decode().unwrap().flags, None);
    }
}

#[test]
fn the_prologue_reads_flip_and_tangent_chain_apart() {
    for (flipped, tangent_chain) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let mut fixture = Fixture::new();
        fixture.flipped = flipped;
        fixture.tangent_chain = tangent_chain;
        assert_eq!(
            fixture.decode().unwrap().flags,
            Some(DesignDraftFlags {
                flipped: flipped == 1,
                tangent_chain: tangent_chain == 1,
                two_sided: None,
                ..Default::default()
            })
        );
    }
    let mut invalid = Fixture::new();
    invalid.flipped = 2;
    assert!(invalid.decode().is_none());
    let mut invalid = Fixture::new();
    invalid.tangent_chain = 2;
    assert!(invalid.decode().is_none());
}

#[test]
fn the_mode_selects_a_single_angle_two_angles_or_a_symmetric_draft() {
    let single = Fixture::new().decode().unwrap();
    assert_eq!(single.flags.unwrap().two_sided, None);
    assert_eq!(single.opposite_angle, None);

    for second in [0.1, 0.0] {
        let mut fixture = Fixture::new();
        fixture.mode = 2;
        fixture.opposite_value = second;
        let two = fixture.decode().unwrap();
        assert_eq!(
            two.flags.unwrap().two_sided,
            Some(DesignDraftTwoSided::TwoAngles)
        );
        assert_eq!(
            two.opposite_angle.map(cadmpeg_ir::scalar::Angle::get),
            Some(second)
        );
    }

    let mut fixture = Fixture::new();
    fixture.mode = 3;
    fixture.opposite_value = 0.25;
    let symmetric = fixture.decode().unwrap();
    assert_eq!(
        symmetric.flags.unwrap().two_sided,
        Some(DesignDraftTwoSided::Symmetric)
    );
    assert_eq!(
        symmetric.opposite_angle.map(cadmpeg_ir::scalar::Angle::get),
        Some(0.25)
    );
}

#[test]
fn lanes_that_contradict_the_mode_have_no_operation() {
    for mode in [0, 4] {
        let mut fixture = Fixture::new();
        fixture.mode = mode;
        assert!(fixture.decode().is_none(), "mode {mode}");
    }
    let mut single_with_second_angle = Fixture::new();
    single_with_second_angle.opposite_value = 0.1;
    assert!(single_with_second_angle.decode().is_none());
    for second in [0.1, 0.0] {
        let mut symmetric = Fixture::new();
        symmetric.mode = 3;
        symmetric.opposite_value = second;
        assert!(symmetric.decode().is_none(), "second lane {second}");
    }
}

#[test]
fn a_frame_without_this_prologue_states_no_flags() {
    let mut other_form = Fixture::new();
    other_form.form = 4;
    other_form.mode = 2;
    let mut other_constant = Fixture::new();
    other_constant.constant = 4;
    other_constant.mode = 2;
    let mut nonzero = Fixture::new();
    nonzero.zero_at_11 = 1;
    nonzero.mode = 2;
    let mut other_angle = Fixture::new();
    other_angle.angle_reference = 91;
    other_angle.mode = 2;
    let mut other_opposite = Fixture::new();
    other_opposite.opposite_reference = 91;
    other_opposite.mode = 2;
    for fixture in [
        other_form,
        other_constant,
        nonzero,
        other_angle,
        other_opposite,
    ] {
        assert_eq!(fixture.decode().unwrap().flags, None);
    }
}

const PARTING_TAIL: &[u8] = &[
    0, 0, 0, 0, 0, 0, 248, 63, 0, 0, 0, 0, 0, 0, 224, 63, 0, 0, 1, 93, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    1, 92, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 91, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

fn parting_fixture(form: u32) -> Fixture {
    let mut fixture = Fixture::new();
    fixture.constant = form;
    fixture.mode = if form == 2 { 3 } else { 1 };
    fixture.opposite_value = 0.25;
    fixture.tail = PARTING_TAIL.to_vec();
    if form == 3 {
        fixture
            .tail
            .splice(17..18, [1, 94, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    fixture
}

#[test]
fn parting_prefixes_retain_both_angles_and_explicit_group_roles() {
    for form in [2, 3] {
        let fixture = parting_fixture(form);
        let operation = fixture.decode().unwrap();
        assert!((operation.angle.get() - 0.25).abs() < 1.0e-12);
        assert!((operation.opposite_angle.unwrap().get() - 0.25).abs() < 1.0e-12);
        let parting = operation.flags.unwrap().parting.unwrap();
        assert_eq!((parting.form, parting.mode), (form, fixture.mode));
        assert!((parting.prefix_scalars[0].get() - 1.5).abs() < 1.0e-12);
        assert!((parting.prefix_scalars[1].get() - 0.5).abs() < 1.0e-12);
        assert_eq!(
            parting.fixed_edges.map(|value| value.value),
            (form == 3).then_some(94)
        );
        assert_eq!(
            parting.fixed_edges.map(|value| value.offset),
            (form == 3).then_some(74)
        );
        assert_eq!(
            (parting.pull.value, parting.tool.value, parting.faces.value),
            (93, 92, 91)
        );
        assert_eq!(parting.pull.offset, if form == 2 { 75 } else { 85 });
    }
}

/// A later form stores u32 one before the marker of the fixed edges.
#[test]
fn a_word_before_the_fixed_edge_marker_moves_the_groups() {
    for form in [2, 3] {
        let mut fixture = parting_fixture(form);
        fixture.tail.splice(17..17, 1u32.to_le_bytes());
        let parting = fixture.decode().unwrap().flags.unwrap().parting.unwrap();
        assert_eq!(
            parting.fixed_edges.map(|value| (value.value, value.offset)),
            (form == 3).then_some((94, 78))
        );
        assert_eq!(
            [parting.pull, parting.tool, parting.faces].map(|group| group.value),
            [93, 92, 91]
        );
        assert_eq!(parting.pull.offset, if form == 2 { 79 } else { 89 });
        fixture.tail[17] = 2;
        assert!(fixture.decode().is_none());
    }
}

/// The word at offset 21 is the side of a moving parting line. A neutral plane
/// and a fixed parting line store three.
#[test]
fn the_direction_of_a_moving_parting_line_is_kept() {
    for (form, direction, expected) in [
        (3, 1, Some(Some(1))),
        (3, 2, Some(Some(2))),
        (3, 3, Some(Some(3))),
        (3, 4, None),
        (2, 3, Some(None)),
        (2, 1, None),
        (2, 2, None),
    ] {
        let mut fixture = parting_fixture(form);
        fixture.form = direction;
        fixture.opposite_value = 0.0;
        let parting = fixture
            .decode()
            .unwrap()
            .flags
            .and_then(|flags| flags.parting);
        assert_eq!(
            parting.map(|parting| parting.moving_direction),
            expected,
            "kind {form}, direction {direction}"
        );
    }
    let mut neutral = Fixture::new();
    neutral.form = 1;
    assert_eq!(neutral.decode().unwrap().flags, None);
}

#[test]
fn an_empty_property_block_moves_the_parting_prefix_four_bytes_on() {
    let mut fixture = parting_fixture(3);
    let plain = fixture.decode().unwrap().flags.unwrap().parting.unwrap();
    fixture.property_block = vec![1, 0, 0, 0, 0];
    let moved = fixture.decode().unwrap().flags.unwrap().parting.unwrap();
    for (plain, moved) in [
        (plain.pull, moved.pull),
        (plain.tool, moved.tool),
        (plain.faces, moved.faces),
        (plain.fixed_edges.unwrap(), moved.fixed_edges.unwrap()),
    ] {
        assert_eq!((moved.value, moved.offset), (plain.value, plain.offset + 4));
    }
    assert_eq!(moved.prefix_scalars, plain.prefix_scalars);
}

#[test]
fn rejected_parting_controls_leave_the_single_angle_available() {
    for form in [2, 3] {
        let mut fixture = parting_fixture(form);
        fixture.opposite_value = 0.0;
        fixture.tail[16] = 2;
        let operation = fixture.decode().unwrap();
        assert_eq!(operation.angle.get(), 0.25);
        assert_eq!(operation.flags, None);
        assert_eq!(operation.opposite_angle, None);
    }
}

#[test]
fn parting_prefixes_reject_truncation_invalid_flags_and_foreign_or_duplicate_references() {
    for form in [2, 3] {
        let fixture = parting_fixture(form);
        for end in 0..fixture.tail.len() {
            let mut truncated = fixture.clone();
            truncated.tail.truncate(end);
            assert!(truncated.decode().is_none(), "form {form}, tail {end}");
        }
        for offset in [16, 17] {
            let mut bad = fixture.clone();
            bad.tail[offset] = 2;
            assert!(bad.decode().is_none());
        }
        let group_at = if form == 2 { 18 } else { 28 };
        for (offset, value) in [
            (group_at, 2),
            (group_at + 1, 99),
            (group_at + 12, 93),
            (group_at + 5, 1),
        ] {
            let mut bad = fixture.clone();
            bad.tail[offset] = value;
            assert!(bad.decode().is_none());
        }
        if form == 3 {
            for (offset, value) in [(18, 0), (18, 93), (18, 99), (22, 1)] {
                let mut bad = fixture.clone();
                bad.tail[offset] = value;
                assert!(bad.decode().is_none());
            }
        }
        for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            let mut bad = fixture.clone();
            bad.tail[..8].copy_from_slice(&value.to_le_bytes());
            assert!(bad.decode().is_none());
        }
    }
}
