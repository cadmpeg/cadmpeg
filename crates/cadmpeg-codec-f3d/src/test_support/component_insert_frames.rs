// SPDX-License-Identifier: Apache-2.0
//! Synthetic `Component Insert` carriers, relations and scope frames, and the
//! decoder readings that the component-construction unit tests and the
//! Component Insert integration tests share.

use cadmpeg_core::decode::u64_from_index;

use crate::records::feature::scope::DesignParameterScope;

pub(crate) const ROLE: &str = "b2231f72-46dc-40fa-b8e8-10cd208d7df8";
pub(crate) const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";
pub(crate) const TRANSFORM: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 2.5],
    [0.0, 0.0, 0.0, 1.0],
];

pub(crate) fn header(bytes: &mut Vec<u8>, class_tag: [u8; 3], record_index: u32) {
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&class_tag);
    bytes.extend_from_slice(&record_index.to_le_bytes());
}

pub(crate) fn legacy_target(bytes: &mut Vec<u8>) {
    bytes.push(1);
    bytes.extend_from_slice(&159_u64.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&0x0102_0304_0506_0708_u64.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    bytes.extend_from_slice(b"E03784ED-5E19-4E14-B9F2-3B07017018CD");
    bytes.push(0);
}

/// A compact legacy typed placement with identity flag `0`.
pub(crate) fn compact_carrier(ordinal: u32, matrix: [[f64; 4]; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    legacy_target(&mut bytes);
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    for guid in [
        "11111111-2222-3333-4444-555555555555",
        "66666666-7777-8888-9999-aaaaaaaaaaaa",
    ] {
        bytes.extend(crate::bytes::lp_utf16_bytes(guid).unwrap());
    }
    bytes.push(0);
    legacy_target(&mut bytes);
    bytes.push(0);
    for value in matrix.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    bytes.extend_from_slice(&[0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

pub(crate) const COMPONENT_INSERT_TYPE_GUID: &str = "428B5C6E-8F2C-42D7-83B7-2C09BD91F83E";
pub(crate) const COMPANION_TYPE_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";

pub(crate) fn typed_reference(bytes: &mut Vec<u8>, target: u32, type_guid: &str) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(target).to_le_bytes());
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    bytes.extend_from_slice(type_guid.as_bytes());
    bytes.extend_from_slice(&[0, 0]);
}

/// A typed 177-byte relation, its paired header, and the scope header.
pub(crate) fn typed_relation(carrier_type: &str, scope_type: &str, scope: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"351", 20);
    bytes.extend_from_slice(&[0; 10]);
    typed_reference(&mut bytes, 10, carrier_type);
    bytes.extend_from_slice(&[0, 0]);
    typed_reference(&mut bytes, 21, COMPANION_TYPE_GUID);
    bytes.push(0);
    typed_reference(&mut bytes, scope, scope_type);
    header(&mut bytes, *b"266", 20);
    bytes
}

pub(crate) const IDENTITY: u64 = 0x1122_3344_5566_7788;

#[derive(Clone, Copy)]
pub(crate) enum Head {
    TenZero,
    FourteenZero,
    Marked,
    MarkedShifted,
}

#[derive(Clone, Copy)]
pub(crate) struct Form {
    pub(crate) head: Head,
    pub(crate) matrix: bool,
    pub(crate) tail: usize,
    pub(crate) class_tag: [u8; 3],
}

/// A compact legacy typed placement with identity flag `1`.
pub(crate) fn identity_carrier() -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    legacy_target(&mut bytes);
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for guid in [
        "11111111-2222-3333-4444-555555555555",
        "66666666-7777-8888-9999-aaaaaaaaaaaa",
    ] {
        bytes.extend(crate::bytes::lp_utf16_bytes(guid).unwrap());
    }
    bytes.push(0);
    legacy_target(&mut bytes);
    bytes.push(1);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    bytes.extend_from_slice(&[0, 1, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// The placement that the 404-byte frame names: the equal transform before
/// the occurrence-role GUID and the placement marker.
pub(crate) fn shifted_matrix_carrier() -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    for value in TRANSFORM.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    bytes.extend_from_slice(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// A carrier that stores the occurrence-role GUID, two zero bytes and the
/// equal transform.
pub(crate) fn generic_carrier() -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    bytes.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    bytes.extend_from_slice(&[0, 0]);
    for value in TRANSFORM.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// The carrier, a relation of `relation_length` bytes, and one scope frame
/// of `form`: its prologue, the one-member reference table, the history-state
/// identity, the family name and a scope tail of `form.tail` bytes.
pub(crate) fn fixture(
    carrier: &[u8],
    relation_length: usize,
    form: Form,
) -> (Vec<u8>, DesignParameterScope, usize) {
    let mut bytes = carrier.to_vec();
    let relation_at = bytes.len();
    header(&mut bytes, *b"304", 20);
    bytes.extend_from_slice(&[0; 10]);
    let (middle_prefix, scope_marker): (&[u8], usize) = if relation_length == 58 {
        (&[0, 0, 0, 0, 0, 0, 1, 0, 0], 47)
    } else {
        (&[0; 8], 46)
    };
    bytes.push(1);
    bytes.extend_from_slice(&10_u32.to_le_bytes());
    bytes.extend_from_slice(middle_prefix);
    bytes.push(1);
    bytes.extend_from_slice(&11_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 7]);
    assert_eq!(bytes.len(), relation_at + scope_marker);
    bytes.push(1);
    bytes.extend_from_slice(&30_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    assert_eq!(bytes.len(), relation_at + relation_length);
    header(&mut bytes, *b"260", 20);
    let mut prologue = Vec::new();
    let head: &[u8] = match form.head {
        Head::TenZero => &[0; 10],
        Head::FourteenZero => &[0; 14],
        Head::Marked => &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0],
        Head::MarkedShifted => &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    };
    prologue.extend_from_slice(head);
    prologue.extend_from_slice(&IDENTITY.to_le_bytes());
    prologue.extend_from_slice(&[0; 4]);
    prologue.push(1);
    prologue.extend_from_slice(&20_u32.to_le_bytes());
    prologue.extend_from_slice(&[0; 6]);
    if form.matrix {
        prologue.extend_from_slice(&[1, 0]);
        for value in TRANSFORM.into_iter().flatten() {
            prologue.extend_from_slice(&value.to_le_bytes());
        }
    } else {
        prologue.extend_from_slice(&[1, 1]);
    }
    prologue.extend(crate::bytes::lp_utf16_bytes(NULL_GUID).unwrap());
    let mut reference = Vec::new();
    reference.push(1);
    reference.extend_from_slice(&20_u32.to_le_bytes());
    reference.extend_from_slice(&[0; 6]);
    let (scope, scope_at) =
        push_scope(&mut bytes, form.class_tag, &prologue, &reference, form.tail);
    (bytes, scope, scope_at)
}

/// Appends one `Component Insert` scope frame: the primary header,
/// `prologue`, three zero bytes, a one-member reference table holding
/// `reference`, the history-state identity, the family name, a scope tail of
/// `tail` bytes, and the paired header.
pub(crate) fn push_scope(
    bytes: &mut Vec<u8>,
    class_tag: [u8; 3],
    prologue: &[u8],
    reference: &[u8],
    tail: usize,
) -> (DesignParameterScope, usize) {
    push_scope_with(
        bytes,
        crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
        class_tag,
        prologue,
        &[(20, reference.to_vec())],
        tail,
    )
}

/// [`push_scope`] with the family `kind` and the reference table `references`
/// (record index and stored reference bytes).
pub(crate) fn push_scope_with(
    bytes: &mut Vec<u8>,
    kind: crate::records::feature::scope::DesignFeatureKind,
    class_tag: [u8; 3],
    prologue: &[u8],
    references: &[(u32, Vec<u8>)],
    tail: usize,
) -> (DesignParameterScope, usize) {
    let scope_at = bytes.len();
    header(bytes, class_tag, 30);
    bytes.extend_from_slice(prologue);
    bytes.extend_from_slice(&[0; 3]);
    let reference_count_at = bytes.len();
    bytes.extend_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
    let mut reference_offsets = Vec::new();
    for (_, reference) in references {
        reference_offsets.push(u64_from_index(bytes.len() + 1));
        bytes.extend_from_slice(reference);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    let kind_at = bytes.len();
    bytes.extend("Component Insert".encode_utf16().flat_map(u16::to_le_bytes));
    let ordinal_at = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.resize(ordinal_at + tail, 0);
    let frame_length = bytes.len() - scope_at;
    header(bytes, *b"260", 30);
    let scope =
        DesignParameterScope::try_new(crate::records::feature::scope::DesignParameterScopeDraft {
            id: "f3d:Design/BulkStream.dat:design-parameter-scope#30".into(),
            byte_offset: u64_from_index(scope_at),
            class_tag: crate::records::references::DesignClassTag::try_from(
                String::from_utf8(class_tag.to_vec()).unwrap(),
            )
            .unwrap(),
            record_index: 30,
            frame_length: u64_from_index(frame_length),
            kind_offset: u64_from_index(kind_at),
            feature_ordinal: std::num::NonZeroU32::MIN,
            feature_ordinal_offset: u64_from_index(ordinal_at),
            label: None,
            history_state_id: None,
            previous_history_state_id: None,
            previous_history_state_id_offset: None,
            reference_count_offset: u64_from_index(reference_count_at),
            reference_members: crate::records::identity::ReferenceRun::from_columns(
                references.iter().map(|(target, _)| *target).collect(),
                reference_offsets,
                "reference_members",
            )
            .unwrap(),
            payload: kind.try_into().unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "260".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: u64_from_index(scope_at + frame_length),
        })
        .unwrap();
    (scope, scope_at)
}

pub(crate) fn tail_form(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<(
    crate::records::feature::assembly_features::DesignComponentInsertConstruction,
    &'static crate::records::feature::assembly_features::InsertTailForm,
)> {
    crate::design::decode::scopes::component_constructions::tail_form_component_insert_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
    )
    .unwrap()
}

pub(crate) fn exact(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<crate::records::feature::assembly_features::DesignComponentInsertConstruction> {
    crate::design::decode::scopes::component_constructions::exact_component_insert_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
    )
    .unwrap()
}

/// The byte length of an indexed record header.
pub(crate) fn header_length() -> usize {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    bytes.len()
}

/// The byte length of the LP-UTF16 occurrence role.
pub(crate) const LP_ROLE_LENGTH: usize = 4 + 2 * ROLE.len();

/// The offset of the matrix in a compact legacy carrier: it ends at the zero
/// u32, the LP-UTF16 role and the twelve closing bytes.
pub(crate) fn compact_carrier_matrix_at(carrier: &[u8]) -> usize {
    carrier.len() - 12 - LP_ROLE_LENGTH - 4 - 128
}

pub(crate) const SHIFTED_MATRIX: Form = Form {
    head: Head::MarkedShifted,
    matrix: true,
    tail: 87,
    class_tag: *b"388",
};

/// A repeated-target carrier that stores `carrier_matrix`, the typed 177-byte
/// relation whose last reference names `relation_scope`, and one typed scope
/// frame with the marked or ten-zero head, the matrix or identity placement,
/// a typed reference table and the 196-byte typed tail.
pub(crate) fn typed_fixture(
    marked: bool,
    matrix: bool,
    carrier_matrix: Option<[[f64; 4]; 4]>,
    relation_scope: u32,
) -> (Vec<u8>, DesignParameterScope) {
    use crate::records::feature::assembly_features::{
        DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
    };
    let mut bytes =
        crate::test_support::repeated_target_placement::repeated_target_occurrence_record(
            ROLE,
            10,
            6,
            carrier_matrix,
        );
    bytes.extend(typed_relation(
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        COMPONENT_INSERT_TYPE_GUID,
        relation_scope,
    ));
    let mut prologue = if marked {
        vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]
    } else {
        vec![0; 10]
    };
    prologue.extend_from_slice(&IDENTITY.to_le_bytes());
    prologue.extend_from_slice(&[0; 4]);
    typed_reference(&mut prologue, 20, DERIVED_INSTANCE_RELATION_TYPE_GUID);
    if matrix {
        prologue.extend_from_slice(&[1, 0]);
        for value in TRANSFORM.into_iter().flatten() {
            prologue.extend_from_slice(&value.to_le_bytes());
        }
    } else {
        prologue.extend_from_slice(&[1, 1]);
    }
    prologue.extend(crate::bytes::lp_utf16_bytes(NULL_GUID).unwrap());
    let mut reference = Vec::new();
    typed_reference(&mut reference, 20, DERIVED_INSTANCE_RELATION_TYPE_GUID);
    let (scope, _) = push_scope(&mut bytes, *b"289", &prologue, &reference, 196);
    (bytes, scope)
}
