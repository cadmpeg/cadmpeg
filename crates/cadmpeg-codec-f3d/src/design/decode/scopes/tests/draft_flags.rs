// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::draft::{
    earlier_draft_control_loss, exact_draft_operation_with_owners,
};
use crate::design::decode::scopes::parameter_scope::parse_parameter_scope_with_type_guid;
use crate::design::DesignFeatureFamily;
use crate::loss::F3dLossCode;
use crate::test_support::{indexed_header, lp_utf16, typed_local_reference};
use cadmpeg_f3d_native::records::feature::direct_face::{
    DesignDraftFlags, DesignDraftOperation, DesignDraftTwoSided,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::references::DesignClassTag;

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
    type_version: Option<u32>,
    /// The bytes after the property block of an earlier type version, in place
    /// of the later prologue.
    earlier: Option<Vec<u8>>,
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
            type_version: None,
            earlier: None,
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
        if let Some(earlier) = &self.earlier {
            bytes.extend_from_slice(earlier);
        } else {
            bytes.extend_from_slice(&self.form.to_le_bytes());
            bytes.extend_from_slice(&self.constant.to_le_bytes());
            bytes.push(self.flipped);
            bytes.push(self.tangent_chain);
            bytes.extend_from_slice(&self.mode.to_le_bytes());
            marked(&mut bytes, self.angle_reference);
            marked(&mut bytes, self.opposite_reference);
            bytes.extend_from_slice(&self.tail);
        }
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
        self.decode_scope().1
    }

    fn decode_scope(&self) -> (DesignParameterScope, Option<DesignDraftOperation>) {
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
        let operation =
            exact_draft_operation_with_owners(&bytes, &records, &scope, self.type_version, &[]);
        (scope, operation)
    }
}

const GROUP_TYPE_GUID: &str = "1B2C3D4E-0000-4000-8000-0123456789AB";
const ANCHOR_GROUP: u32 = 93;
const FACE_GROUP: u32 = 91;

/// The head of a version-2 prologue: flipped, tangent chain and mode.
fn version_2_head(flipped: u8, tangent_chain: u8, mode: u32) -> Vec<u8> {
    let mut head = vec![flipped, tangent_chain];
    head.extend_from_slice(&mode.to_le_bytes());
    head
}

/// The head of a version-4 prologue: a zero byte, u32 one, two zero bytes,
/// tangent chain and mode.
fn version_4_head(tangent_chain: u8, mode: u32) -> Vec<u8> {
    let mut head = vec![0, 1, 0, 0, 0, 0, 0, tangent_chain];
    head.extend_from_slice(&mode.to_le_bytes());
    head
}

/// A `Draft` of type version 2 or 4 with `head` and one spelling of its
/// references.
fn earlier_fixture(version: u32, head: Vec<u8>, typed: bool) -> Fixture {
    let mut bytes = head;
    let reference = |bytes: &mut Vec<u8>, record: u32| {
        if typed {
            typed_local_reference(bytes, u64::from(record), GROUP_TYPE_GUID);
        } else {
            bytes.push(1);
            bytes.extend_from_slice(&u64::from(record).to_le_bytes());
            bytes.extend_from_slice(&[0; 2]);
        }
    };
    reference(&mut bytes, ANGLE);
    reference(&mut bytes, OPPOSITE);
    for scalar in [0.75_f64, 1.25] {
        bytes.extend_from_slice(&scalar.to_le_bytes());
    }
    bytes.extend_from_slice(if version == 4 { &[0; 2] } else { &[0; 1] });
    reference(&mut bytes, ANCHOR_GROUP);
    if version == 4 {
        bytes.push(0);
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    reference(&mut bytes, FACE_GROUP);
    let mut fixture = Fixture::new();
    fixture.type_version = Some(version);
    fixture.earlier = Some(bytes);
    fixture
}

fn flags(flipped: bool, tangent_chain: bool) -> DesignDraftFlags {
    DesignDraftFlags {
        flipped,
        tangent_chain,
        ..Default::default()
    }
}

#[test]
fn a_version_2_prologue_reads_its_flip_and_tangent_chain() {
    for typed in [false, true] {
        for (flipped, tangent_chain) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let head = version_2_head(flipped, tangent_chain, 1);
            let mut fixture = earlier_fixture(2, head, typed);
            for block in [vec![0], vec![1, 0, 0, 0, 0]] {
                fixture.property_block = block;
                assert_eq!(
                    fixture.decode().unwrap().flags,
                    Some(flags(flipped == 1, tangent_chain == 1)),
                    "typed {typed}"
                );
            }
        }
    }
}

#[test]
fn a_version_4_prologue_reads_its_tangent_chain() {
    for typed in [false, true] {
        for tangent_chain in [0, 1] {
            let mut fixture = earlier_fixture(4, version_4_head(tangent_chain, 1), typed);
            for block in [vec![0], vec![1, 0, 0, 0, 0]] {
                fixture.property_block = block;
                assert_eq!(
                    fixture.decode().unwrap().flags,
                    Some(flags(false, tangent_chain == 1)),
                    "typed {typed}"
                );
            }
        }
    }
}

/// The type version selects the prologue, so bytes that fit another version
/// give no flags.
#[test]
fn an_earlier_prologue_is_read_in_its_own_version_alone() {
    let heads = [(2, version_2_head(1, 1, 1)), (4, version_4_head(1, 1))];
    for (own, head) in heads {
        let mut fixture = earlier_fixture(own, head, false);
        for version in [None, Some(2), Some(3), Some(4), Some(5), Some(6)] {
            fixture.type_version = version;
            assert_eq!(
                fixture.decode().unwrap().flags.is_some(),
                version == Some(own),
                "version {version:?} of a version-{own} prologue"
            );
        }
    }
    let mut later = Fixture::new();
    later.flipped = 1;
    for (version, read) in [(2, false), (4, false), (5, true), (6, true)] {
        later.type_version = Some(version);
        assert_eq!(later.decode().unwrap().flags.is_some(), read);
    }
}

/// With one angle the second angle has no effect in an earlier version. A
/// prologue that is not read does not say that it has none.
#[test]
fn an_earlier_draft_of_one_angle_can_store_a_second_angle() {
    let mut fixture = earlier_fixture(2, version_2_head(0, 0, 1), false);
    fixture.opposite_value = -0.25;
    let operation = fixture.decode().unwrap();
    assert_eq!(operation.flags, Some(flags(false, false)));
    assert_eq!(operation.opposite_angle, None);
    fixture.type_version = Some(3);
    assert!(fixture.decode().is_none());
}

#[test]
fn an_earlier_prologue_with_another_byte_states_no_flags() {
    let broken = |version, head: Vec<u8>, at: usize, value: u8| {
        let mut fixture = earlier_fixture(version, head, false);
        fixture.earlier.as_mut().unwrap()[at] = value;
        assert_eq!(
            fixture.decode().unwrap().flags,
            None,
            "version {version}, byte {at}"
        );
    };
    // Flags, mode, the lane references, the zero byte, the anchor reference,
    // u32 one and the face reference of version 2.
    for (at, value) in [
        (0, 2),
        (1, 2),
        (2, 4),
        (7, 91),
        (18, 91),
        (44, 1),
        (46, 99),
        (46, 91),
        (56, 2),
        (61, 99),
    ] {
        broken(2, version_2_head(0, 1, 1), at, value);
    }
    // The zero bytes and the u32 one of version 4.
    for (at, value) in [(0, 1), (1, 2), (5, 1), (6, 1), (50, 1), (51, 1), (63, 1)] {
        broken(4, version_4_head(1, 1), at, value);
    }
}

#[test]
fn a_set_control_of_an_earlier_version_is_assumed() {
    for (version, head, opposite, two_sided, assumed) in [
        (2, version_2_head(0, 1, 1), 0.0, None, false),
        (2, version_2_head(1, 1, 1), 0.0, None, true),
        (
            2,
            version_2_head(0, 1, 2),
            0.5,
            Some(DesignDraftTwoSided::TwoAngles),
            true,
        ),
        (4, version_4_head(1, 1), 0.0, None, false),
        (
            4,
            version_4_head(1, 3),
            0.25,
            Some(DesignDraftTwoSided::Symmetric),
            true,
        ),
    ] {
        let mut fixture = earlier_fixture(version, head, false);
        fixture.opposite_value = opposite;
        let (mut scope, operation) = fixture.decode_scope();
        let read = operation.as_ref().and_then(|operation| operation.flags);
        assert_eq!(read.unwrap().two_sided, two_sided);
        let DesignScopePayloadMut::Draft(slot) = scope.payload_mut() else {
            panic!("expected a Draft scope")
        };
        *slot = operation;
        assert_eq!(
            earlier_draft_control_loss(&scope, Some(version)).map(|loss| loss.code),
            assumed.then(|| F3dLossCode::DraftEarlierControlAssumed.kind())
        );
        assert!(earlier_draft_control_loss(&scope, Some(5)).is_none());
    }
}
