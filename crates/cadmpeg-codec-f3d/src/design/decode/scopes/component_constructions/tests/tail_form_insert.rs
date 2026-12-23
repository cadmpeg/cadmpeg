// SPDX-License-Identifier: Apache-2.0
//! `Component Insert` frames outside the generation map that the decoder
//! reads as a frame of the map: the entries of `INSERT_TAIL_FORMS`.

use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::component_insert_frames::{
    compact_carrier, exact, fixture, generic_carrier, header_length, identity_carrier,
    push_scope_with, shifted_matrix_carrier, tail_form, typed_fixture, Form, Head, ROLE,
    SHIFTED_MATRIX, TRANSFORM,
};
use crate::test_support::indexed_header;

#[test]
fn other_frames_outside_the_map_stay_unread() {
    let compact = compact_carrier(2, TRANSFORM);
    let identity = Form {
        head: Head::FourteenZero,
        matrix: false,
        tail: 76,
        class_tag: *b"388",
    };
    for (carrier, relation_length, form, frame_length) in [
        // Marked-shifted matrix with the 76-byte tail.
        (
            compact.clone(),
            57,
            Form {
                tail: 76,
                ..SHIFTED_MATRIX
            },
            392,
        ),
        // Fourteen-zero and marked matrix with the 76-byte tail.
        (
            compact.clone(),
            57,
            Form {
                head: Head::FourteenZero,
                tail: 76,
                ..SHIFTED_MATRIX
            },
            388,
        ),
        (
            generic_carrier(),
            57,
            Form {
                head: Head::Marked,
                tail: 76,
                ..SHIFTED_MATRIX
            },
            388,
        ),
        // Fourteen-zero matrix with the 77- and 78-byte tails.
        (
            compact.clone(),
            57,
            Form {
                head: Head::FourteenZero,
                tail: 77,
                ..SHIFTED_MATRIX
            },
            389,
        ),
        (
            shifted_matrix_carrier(),
            58,
            Form {
                head: Head::FourteenZero,
                tail: 78,
                ..SHIFTED_MATRIX
            },
            390,
        ),
        // Identity prologues with other tails.
        (identity_carrier(), 57, identity, 260),
        (
            identity_carrier(),
            58,
            Form {
                tail: 78,
                ..identity
            },
            262,
        ),
        (
            identity_carrier(),
            57,
            Form {
                head: Head::Marked,
                tail: 87,
                ..identity
            },
            271,
        ),
        (
            identity_carrier(),
            57,
            Form {
                head: Head::MarkedShifted,
                ..identity
            },
            264,
        ),
        (
            identity_carrier(),
            57,
            Form {
                head: Head::MarkedShifted,
                tail: 77,
                ..identity
            },
            265,
        ),
    ] {
        let (bytes, scope, _) = fixture(&carrier, relation_length, form);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(tail_form(&bytes, &scope).is_none(), "{frame_length}");
        let (decoded, losses) = charged(&bytes, &scope);
        assert!(!decoded && losses.is_empty(), "{frame_length}");
    }
}

#[test]
fn each_tail_form_charges_a_note_naming_its_stored_length_and_frame() {
    for (carrier, relation_length, form, text) in [
        (
            compact_carrier(2, TRANSFORM),
            57,
            SHIFTED_MATRIX,
            "the 403-byte Component Insert frame is read as the 393-byte frame with the same prologue; its 87-byte scope tail",
        ),
        (
            generic_carrier(),
            57,
            Form {
                head: Head::TenZero,
                tail: 76,
                ..SHIFTED_MATRIX
            },
            "the 384-byte Component Insert frame is read as the 395-byte frame with the same prologue; its 76-byte scope tail",
        ),
    ] {
        let (bytes, scope, _) = fixture(&carrier, relation_length, form);
        let (decoded, losses) = charged(&bytes, &scope);
        assert!(decoded);
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [crate::loss::F3dLossCode::FeatureComponentInsertFrameFormAssumed.kind()]
        );
        assert!(losses[0].message.contains(&scope.id));
        assert!(losses[0].message.contains(text), "{}", losses[0].message);
        assert!(losses[0].message.contains("(DR-4360)."));
    }
    // A mapped frame decodes without the note.
    let (bytes, scope, _) = fixture(
        &compact_carrier(2, TRANSFORM),
        57,
        Form {
            tail: 77,
            ..SHIFTED_MATRIX
        },
    );
    let (decoded, losses) = charged(&bytes, &scope);
    assert!(decoded && losses.is_empty());
    for (marked, matrix, carrier_matrix, text) in [
        (true, true, Some(TRANSFORM), "the 588-byte typed Component Insert frame is read as the 584-byte typed frame; its marked head is assumed"),
        (false, false, None, "the 456-byte typed Component Insert frame is read as the 584-byte typed frame; its identity placement is assumed"),
        (true, false, None, "the 460-byte typed Component Insert frame is read as the 584-byte typed frame; its marked head and identity placement are assumed"),
    ] {
        let (bytes, scope) = typed_fixture(marked, matrix, carrier_matrix, 30);
        let (decoded, losses) = charged(&bytes, &scope);
        assert!(decoded);
        assert!(losses[0].message.contains(text), "{}", losses[0].message);
        assert!(losses[0].message.contains("(DR-4360A)."));
    }
}

#[test]
fn tail_form_frames_name_the_relation_of_the_frame_they_are_read_as() {
    // The 394-byte frame is read as the 404-byte frame, whose relation is 58
    // bytes; the 403-byte frame is read as the 393-byte frame, whose relation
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
fn typed_prologue_variants_need_the_typed_relation_of_the_scope() {
    // The relation names another scope.
    let (bytes, scope) = typed_fixture(true, true, Some(TRANSFORM), 31);
    assert!(tail_form(&bytes, &scope).is_none());
    // The relation reference of the prologue names another type.
    let (mut bytes, scope) = typed_fixture(true, true, Some(TRANSFORM), 30);
    let scope_at = usize::try_from(scope.byte_offset()).unwrap();
    bytes[scope_at + 50] ^= 2;
    assert!(tail_form(&bytes, &scope).is_none());
}

fn charged(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> (bool, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let mut losses = Vec::new();
    let construction = super::super::component_insert_construction(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
        &mut losses,
    )
    .unwrap();
    (construction.is_some(), losses)
}

#[test]
fn a_typed_identity_scope_whose_carrier_stores_a_matrix_has_no_construction() {
    let identity_matrix = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for marked in [false, true] {
        for carrier_matrix in [identity_matrix, TRANSFORM] {
            let (bytes, scope) = typed_fixture(marked, false, Some(carrier_matrix), 30);
            assert!(exact(&bytes, &scope).is_none());
            assert!(tail_form(&bytes, &scope).is_none());
            let (decoded, losses) = charged(&bytes, &scope);
            assert!(!decoded && losses.is_empty());
        }
    }
}

#[test]
fn only_a_one_reference_component_insert_scope_is_read_as_a_mapped_frame() {
    let carrier = compact_carrier(2, TRANSFORM);
    let (bytes, scope, _) = fixture(&carrier, 57, SHIFTED_MATRIX);
    assert!(tail_form(&bytes, &scope).is_some());
    let prologue = bytes[usize::try_from(scope.byte_offset()).unwrap() + header_length()
        ..usize::try_from(scope.reference_count_offset()).unwrap() - 3]
        .to_vec();
    let mut reference = vec![1];
    reference.extend_from_slice(&20_u32.to_le_bytes());
    reference.extend_from_slice(&[0; 6]);
    // Another family.
    let mut other = carrier.clone();
    let relation = &bytes[carrier.len()..usize::try_from(scope.byte_offset()).unwrap()];
    other.extend_from_slice(relation);
    let (scope, _) = push_scope_with(
        &mut other,
        crate::records::feature::scope::DesignFeatureKind::try_from("Paste Insert".to_owned())
            .unwrap(),
        *b"388",
        &prologue,
        &[(20, reference.clone())],
        87,
    );
    assert!(tail_form(&other, &scope).is_none());
    // Two references.
    let mut second = vec![1];
    second.extend_from_slice(&21_u32.to_le_bytes());
    second.extend_from_slice(&[0; 6]);
    let mut two = carrier.clone();
    two.extend_from_slice(relation);
    let (scope, _) = push_scope_with(
        &mut two,
        crate::records::feature::scope::DesignFeatureKind::ComponentInsert,
        *b"388",
        &prologue,
        &[(20, reference), (21, second)],
        87,
    );
    assert!(tail_form(&two, &scope).is_none());
}

#[test]
fn a_404_byte_reading_with_two_carrier_placements_has_no_construction() {
    let form = Form {
        tail: 78,
        ..SHIFTED_MATRIX
    };
    // Two equal transforms before one role, and one transform before many
    // roles: each gives more than one placement.
    let mut two_transforms = Vec::new();
    indexed_header(&mut two_transforms, *b"298", 10);
    for _ in 0..2 {
        for value in TRANSFORM.into_iter().flatten() {
            two_transforms.extend_from_slice(&value.to_le_bytes());
        }
    }
    two_transforms.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
    two_transforms.extend_from_slice(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut many_roles = shifted_matrix_carrier();
    for _ in 0..64 {
        many_roles.extend(crate::bytes::lp_utf16_bytes(ROLE).unwrap());
        many_roles.extend_from_slice(&[0, 1, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    for carrier in [two_transforms, many_roles] {
        let (bytes, scope, _) = fixture(&carrier, 58, form);
        assert!(tail_form(&bytes, &scope).is_none());
    }
    let (bytes, scope, _) = fixture(&shifted_matrix_carrier(), 58, form);
    assert!(tail_form(&bytes, &scope).is_some());
}

#[test]
fn a_labeled_scope_or_another_tail_length_is_not_read() {
    let carrier = compact_carrier(2, TRANSFORM);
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
    let (bytes, mut scope, _) = fixture(&carrier, 57, SHIFTED_MATRIX);
    scope.label = Some(crate::records::identity::Located {
        value: "Insert".to_owned(),
        offset: 0,
    });
    assert!(tail_form(&bytes, &scope).is_none());
}

/// A class-`334` carrier: the component identity, the direct UTF-16 role
/// with its URN suffix, the ten-byte discriminator tail and a second
/// identity.
fn class_334_carrier() -> Vec<u8> {
    use crate::layout::component_insert_carrier_334_prefix as carrier;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"334", 10);
    bytes.resize(carrier::COMPONENT_IDENTITY, 0);
    bytes.extend(crate::bytes::lp_utf16_bytes("11111111-2222-3333-4444-555555555555").unwrap());
    bytes.resize(carrier::NEUTRON_ROLE, 0);
    bytes.extend(
        format!("{ROLE}_urn:x")
            .encode_utf16()
            .flat_map(u16::to_le_bytes),
    );
    bytes.extend_from_slice(&[0, 1, 0, 0, 0, 0, 1, 0, 0, 0]);
    bytes.extend(crate::bytes::lp_utf16_bytes("66666666-7777-8888-9999-aaaaaaaaaaaa").unwrap());
    bytes
}

#[test]
fn a_393_reading_needs_a_carrier_matrix_before_the_role() {
    // A legacy carrier with identity flag `1` stores no matrix; the scope
    // stores the identity matrix that the carrier implies.
    let (mut bytes, scope, scope_at) = fixture(&identity_carrier(), 57, SHIFTED_MATRIX);
    let translation_z_at = scope_at
        + crate::layout::component_insert_matrix_scope_404_prefix::TRANSFORM
        + (2 * 4 + 3) * 8;
    bytes[translation_z_at..translation_z_at + 8].copy_from_slice(&0.0_f64.to_le_bytes());
    assert_eq!(scope.canonical_name_frame_length(), Some(403));
    assert!(tail_form(&bytes, &scope).is_none());
    let (decoded, losses) = charged(&bytes, &scope);
    assert!(!decoded && losses.is_empty());
}

#[test]
fn a_395_reading_needs_a_carrier_matrix_after_the_role() {
    // Under the class pair `283` / `262` the carrier is a class-`334`
    // record, which stores no matrix.
    let (bytes, mut scope, _) = fixture(
        &class_334_carrier(),
        57,
        Form {
            head: Head::TenZero,
            matrix: true,
            tail: 76,
            class_tag: *b"283",
        },
    );
    scope.paired_class_tag = "262".to_owned().try_into().unwrap();
    assert_eq!(scope.canonical_name_frame_length(), Some(384));
    assert!(tail_form(&bytes, &scope).is_none());
    let (decoded, losses) = charged(&bytes, &scope);
    assert!(!decoded && losses.is_empty());
}

#[test]
fn typed_frames_with_the_fourteen_zero_head_are_not_read() {
    for (matrix, carrier_matrix, frame_length) in [(true, Some(TRANSFORM), 588), (false, None, 460)]
    {
        let (mut bytes, scope) = typed_fixture(true, matrix, carrier_matrix, 30);
        assert!(tail_form(&bytes, &scope).is_some());
        // The `01` of the marked head becomes zero: fourteen zero bytes with
        // the same stored lengths.
        let marker_at = usize::try_from(scope.byte_offset()).unwrap()
            + crate::layout::component_insert_typed_matrix_scope_584_prefix::ZERO_PREFIX
            + 9;
        assert_eq!(bytes[marker_at], 1);
        bytes[marker_at] = 0;
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(tail_form(&bytes, &scope).is_none());
        let (decoded, losses) = charged(&bytes, &scope);
        assert!(!decoded && losses.is_empty());
    }
}
