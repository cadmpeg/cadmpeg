// SPDX-License-Identifier: Apache-2.0
//! `Component Insert` frames whose prologue and scope tail form no frame of
//! the generation map.

use cadmpeg_core::decode::u64_from_index;

use super::compact_legacy_insert::{
    compact_carrier, header, legacy_target, NULL_GUID, ROLE, TRANSFORM,
};
use crate::records::feature::scope::DesignParameterScope;

const IDENTITY: u64 = 0x1122_3344_5566_7788;

#[derive(Clone, Copy)]
enum Head {
    TenZero,
    FourteenZero,
    Marked,
    MarkedShifted,
}

#[derive(Clone, Copy)]
struct Form {
    head: Head,
    matrix: bool,
    tail: usize,
    class_tag: [u8; 3],
}

/// A compact legacy typed placement with identity flag `1`.
fn identity_carrier() -> Vec<u8> {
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
fn shifted_matrix_carrier() -> Vec<u8> {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    for value in TRANSFORM.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    bytes.extend_from_slice(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// The carrier, a relation of `relation_length` bytes, and one scope frame
/// of `form`: its prologue, the one-member reference table, the history-state
/// identity, the family name and a scope tail of `form.tail` bytes.
fn fixture(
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
    let scope_at = bytes.len();
    header(&mut bytes, form.class_tag, 30);
    match form.head {
        Head::TenZero => bytes.extend_from_slice(&[0; 10]),
        Head::FourteenZero => bytes.extend_from_slice(&[0; 14]),
        Head::Marked => bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]),
        Head::MarkedShifted => {
            bytes.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0])
        }
    }
    bytes.extend_from_slice(&IDENTITY.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.push(1);
    bytes.extend_from_slice(&20_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    if form.matrix {
        bytes.extend_from_slice(&[1, 0]);
        for value in TRANSFORM.into_iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    } else {
        bytes.extend_from_slice(&[1, 1]);
    }
    bytes.extend(crate::bytes::lp_utf16_bytes(NULL_GUID).unwrap());
    bytes.extend_from_slice(&[0; 3]);
    let reference_count_at = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&20_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&16_u32.to_le_bytes());
    let kind_at = bytes.len();
    bytes.extend("Component Insert".encode_utf16().flat_map(u16::to_le_bytes));
    let ordinal_at = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.resize(ordinal_at + form.tail, 0);
    let frame_length = bytes.len() - scope_at;
    header(&mut bytes, *b"260", 30);
    let scope =
        DesignParameterScope::try_new(crate::records::feature::scope::DesignParameterScopeDraft {
            id: "f3d:Design/BulkStream.dat:design-parameter-scope#30".into(),
            byte_offset: u64_from_index(scope_at),
            class_tag: crate::records::references::DesignClassTag::try_from(
                String::from_utf8(form.class_tag.to_vec()).unwrap(),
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
                vec![20],
                vec![u64_from_index(reference_count_at + 5)],
                "reference_members",
            )
            .unwrap(),
            payload: crate::records::feature::scope::DesignFeatureKind::ComponentInsert
                .try_into()
                .unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "260".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: u64_from_index(scope_at + frame_length),
        })
        .unwrap();
    (bytes, scope, scope_at)
}

fn tail_form(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<(
    crate::records::feature::assembly_features::DesignComponentInsertConstruction,
    u64,
)> {
    super::super::tail_form_component_insert_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
    )
    .unwrap()
}

fn exact(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<crate::records::feature::assembly_features::DesignComponentInsertConstruction> {
    super::super::exact_component_insert_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
    )
    .unwrap()
}

const SHIFTED_MATRIX: Form = Form {
    head: Head::MarkedShifted,
    matrix: true,
    tail: 87,
    class_tag: *b"388",
};

#[test]
fn tail_form_frames_read_as_the_mapped_frame_with_their_prologue() {
    // The shifted matrix prologue with the 87-byte tail is the 393-byte frame
    // with its 77-byte tail; the fourteen-zero matrix prologue with the
    // 77-byte tail is the 399-byte frame with its 87-byte tail.
    let carrier = compact_carrier(2, TRANSFORM);
    for (form, frame_length, mapped, transform_at) in [
        (SHIFTED_MATRIX, 403, 393, 54),
        (
            Form {
                head: Head::FourteenZero,
                tail: 77,
                ..SHIFTED_MATRIX
            },
            389,
            399,
            50,
        ),
    ] {
        let (bytes, scope, scope_at) = fixture(&carrier, 57, form);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(exact(&bytes, &scope).is_none());
        let (construction, form) = tail_form(&bytes, &scope).expect("tail-form insert");
        assert_eq!(form, mapped);
        assert_eq!(construction.relation_record_index, 20);
        assert_eq!(construction.carrier_record_index, 10);
        assert_eq!(construction.occurrence_identity, Some(IDENTITY));
        assert_eq!(construction.neutron_role, ROLE);
        assert_eq!(*construction.transform(), TRANSFORM.try_into().unwrap());
        assert_eq!(
            construction.transform_offset(),
            Some(u64_from_index(scope_at + transform_at))
        );
        assert_eq!(construction.carrier_transform_offset(), Some(307));
    }
    // The shifted matrix prologue with the 78-byte tail is the 404-byte frame
    // with its 88-byte tail and the 58-byte relation.
    let form = Form {
        tail: 78,
        ..SHIFTED_MATRIX
    };
    let (bytes, scope, scope_at) = fixture(&shifted_matrix_carrier(), 58, form);
    assert_eq!(scope.canonical_name_frame_length(), Some(394));
    assert!(exact(&bytes, &scope).is_none());
    let (construction, form) = tail_form(&bytes, &scope).expect("tail-form insert");
    assert_eq!(form, 404);
    assert_eq!(construction.carrier_record_index, 10);
    assert_eq!(construction.neutron_role, ROLE);
    assert_eq!(
        construction.transform_offset(),
        Some(u64_from_index(scope_at + 54))
    );
    assert_eq!(construction.carrier_transform_offset(), Some(11));
}

#[test]
fn tail_form_frames_name_the_relation_of_their_tail_generation() {
    // The 78-byte tail maps only to the 404-byte frame, whose relation is 58
    // bytes; the 87-byte tail maps only to the 393-byte frame, whose relation
    // is 57 bytes.
    let (bytes, scope, _) = fixture(
        &compact_carrier(2, TRANSFORM),
        57,
        Form {
            tail: 78,
            ..SHIFTED_MATRIX
        },
    );
    assert!(tail_form(&bytes, &scope).is_none());
    let (bytes, scope, _) = fixture(&shifted_matrix_carrier(), 58, SHIFTED_MATRIX);
    assert!(tail_form(&bytes, &scope).is_none());
}

#[test]
fn mapped_and_unframed_tails_have_no_tail_form_reading() {
    let carrier = compact_carrier(2, TRANSFORM);
    // The 393-byte frame is in the map: its exact reading alone applies.
    let mapped = Form {
        tail: 77,
        ..SHIFTED_MATRIX
    };
    let (bytes, scope, _) = fixture(&carrier, 57, mapped);
    assert!(exact(&bytes, &scope).is_some());
    assert!(tail_form(&bytes, &scope).is_none());
    // A tail length that no fixed scope tail has.
    for tail in [72, 80, 86, 90] {
        let (bytes, scope, _) = fixture(
            &carrier,
            57,
            Form {
                tail,
                ..SHIFTED_MATRIX
            },
        );
        assert!(tail_form(&bytes, &scope).is_none(), "tail {tail}");
    }
    // A labeled scope.
    let (bytes, mut scope, _) = fixture(&carrier, 57, SHIFTED_MATRIX);
    scope.label = Some(crate::records::identity::Located {
        value: "Insert".to_owned(),
        offset: 0,
    });
    assert!(tail_form(&bytes, &scope).is_none());
}

#[test]
fn tail_form_prologue_reads_from_its_bytes() {
    let carrier = compact_carrier(2, TRANSFORM);
    let (bytes, scope, scope_at) = fixture(&carrier, 57, SHIFTED_MATRIX);
    assert!(tail_form(&bytes, &scope).is_some());
    // Prologue offsets of the shifted matrix head: the head bytes, the zero
    // bytes after the identity, the relation marker and target, its zero
    // tail, the matrix markers, the null GUID, and the three zero bytes
    // before the reference table.
    for (offset, value) in [
        (11, 1),
        (20, 0),
        (26, 1),
        (37, 1),
        (41, 0),
        (42, 21),
        (46, 1),
        (53, 1),
        (182, 35),
        (190, 0x41),
        (258, 1),
        (260, 1),
    ] {
        let mut changed = bytes.clone();
        changed[scope_at + offset] = value;
        assert!(tail_form(&changed, &scope).is_none(), "byte {offset}");
    }
    // A matrix that is not a rigid transform.
    let mut changed = bytes.clone();
    changed[scope_at + 54..scope_at + 62].copy_from_slice(&2.0_f64.to_le_bytes());
    assert!(tail_form(&changed, &scope).is_none());
    // A truncated frame.
    for end in [scope_at + 30, scope_at + 100, scope_at + 250] {
        assert!(tail_form(&bytes[..end], &scope).is_none(), "end {end}");
    }
}

#[test]
fn tail_form_reading_takes_only_one_decoding_frame() {
    // The fourteen-zero identity prologue with the 76-byte tail maps to the
    // 261- and 271-byte frames; under a legacy identity class both decode the
    // same legacy carrier, so neither is taken.
    let identity = Form {
        head: Head::FourteenZero,
        matrix: false,
        tail: 76,
        class_tag: *b"388",
    };
    let (bytes, scope, _) = fixture(&identity_carrier(), 57, identity);
    assert_eq!(scope.canonical_name_frame_length(), Some(260));
    assert!(tail_form(&bytes, &scope).is_none());
    // Class `296` keeps the 261-byte frame for its compact generation, so
    // only the 271-byte frame decodes.
    let (bytes, scope, _) = fixture(
        &identity_carrier(),
        57,
        Form {
            class_tag: *b"296",
            ..identity
        },
    );
    let (construction, form) = tail_form(&bytes, &scope).expect("tail-form insert");
    assert_eq!(form, 271);
    assert_eq!(construction.neutron_role, ROLE);
    assert_eq!(construction.transform_offset(), None);
    assert_eq!(construction.carrier_transform_offset(), None);
}

#[test]
fn marked_and_ten_zero_prologues_select_their_own_mapped_frames() {
    // The marked identity prologue with the 87-byte tail is not the 271-byte
    // frame of the fourteen-zero prologue: it maps to the 261-byte frame, which
    // this class and carrier do not close. The ten-zero matrix prologue with
    // the 76-byte tail maps to the 385- and 395-byte frames; only the 395-byte
    // frame closes outside the class-`283` generation.
    let (bytes, scope, _) = fixture(
        &identity_carrier(),
        57,
        Form {
            head: Head::Marked,
            matrix: false,
            tail: 87,
            class_tag: *b"388",
        },
    );
    assert_eq!(scope.canonical_name_frame_length(), Some(271));
    assert!(exact(&bytes, &scope).is_none());
    assert!(tail_form(&bytes, &scope).is_none());
    let mut carrier = Vec::new();
    header(&mut carrier, *b"298", 10);
    carrier.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    carrier.extend_from_slice(&[0, 0]);
    for value in TRANSFORM.into_iter().flatten() {
        carrier.extend_from_slice(&value.to_le_bytes());
    }
    let (bytes, scope, scope_at) = fixture(
        &carrier,
        57,
        Form {
            head: Head::TenZero,
            matrix: true,
            tail: 76,
            class_tag: *b"388",
        },
    );
    assert_eq!(scope.canonical_name_frame_length(), Some(384));
    assert!(exact(&bytes, &scope).is_none());
    let (construction, form) = tail_form(&bytes, &scope).expect("tail-form insert");
    assert_eq!(form, 395);
    assert_eq!(construction.neutron_role, ROLE);
    assert_eq!(construction.neutron_role_offset, 15);
    assert_eq!(
        construction.transform_offset(),
        Some(u64_from_index(scope_at + 46))
    );
    assert_eq!(construction.carrier_transform_offset(), Some(89));
}
