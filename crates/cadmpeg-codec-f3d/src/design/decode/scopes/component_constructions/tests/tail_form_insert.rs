// SPDX-License-Identifier: Apache-2.0
//! `Component Insert` frames outside the generation map that the decoder
//! reads as a frame of the map: the entries of `INSERT_TAIL_FORMS`.

use cadmpeg_core::decode::u64_from_index;

use super::{compact_carrier, header, legacy_target, NULL_GUID, ROLE, TRANSFORM};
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

/// A carrier that stores the occurrence-role GUID, two zero bytes and the
/// equal transform.
fn generic_carrier() -> Vec<u8> {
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
fn push_scope(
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
fn push_scope_with(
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

fn tail_form(
    bytes: &[u8],
    scope: &DesignParameterScope,
) -> Option<(
    crate::records::feature::assembly_features::DesignComponentInsertConstruction,
    &'static crate::records::feature::assembly_features::InsertTailForm,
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

/// The byte length of an indexed record header.
fn header_length() -> usize {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"298", 10);
    bytes.len()
}

/// The byte length of the LP-UTF16 occurrence role.
const LP_ROLE_LENGTH: usize = 4 + 2 * ROLE.len();

/// The offset of the matrix in a compact legacy carrier: it ends at the zero
/// u32, the LP-UTF16 role and the twelve closing bytes.
fn compact_carrier_matrix_at(carrier: &[u8]) -> usize {
    carrier.len() - 12 - LP_ROLE_LENGTH - 4 - 128
}

const SHIFTED_MATRIX: Form = Form {
    head: Head::MarkedShifted,
    matrix: true,
    tail: 87,
    class_tag: *b"388",
};

#[test]
fn each_tail_form_decodes_and_validates_as_its_frame() {
    let shifted_transform = crate::layout::component_insert_matrix_scope_404_prefix::TRANSFORM;
    let ten_zero_transform = crate::layout::component_insert_scope_283_262_385::TRANSFORM;
    for (carrier, relation_length, form, frame_length, read_as, transform_at) in [
        (
            compact_carrier(2, TRANSFORM),
            57,
            SHIFTED_MATRIX,
            403,
            393,
            Some(shifted_transform),
        ),
        (
            shifted_matrix_carrier(),
            58,
            Form {
                tail: 78,
                ..SHIFTED_MATRIX
            },
            394,
            404,
            Some(shifted_transform),
        ),
        (
            generic_carrier(),
            57,
            Form {
                head: Head::TenZero,
                tail: 76,
                ..SHIFTED_MATRIX
            },
            384,
            395,
            Some(ten_zero_transform),
        ),
        (
            crate::test_support::component_insert_fixture::identity_insert_carrier(ROLE, 10),
            58,
            Form {
                matrix: false,
                tail: 78,
                ..SHIFTED_MATRIX
            },
            266,
            276,
            None,
        ),
    ] {
        let relation_at = u64_from_index(carrier.len());
        let (bytes, scope, scope_at) = fixture(&carrier, relation_length, form);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(exact(&bytes, &scope).is_none());
        let (construction, entry) = tail_form(&bytes, &scope).expect("tail form");
        assert_eq!((entry.frame_length, entry.read_as), (frame_length, read_as));
        assert_eq!(construction.relation_record_index, 20);
        assert_eq!(construction.carrier_record_index, 10);
        assert_eq!(construction.occurrence_identity, Some(IDENTITY));
        assert_eq!(construction.neutron_role, ROLE);
        assert_eq!(
            construction.transform_offset(),
            transform_at.map(|at| u64_from_index(scope_at + at))
        );
        if frame_length == 403 {
            assert_eq!(
                construction.carrier_transform_offset(),
                Some(u64_from_index(compact_carrier_matrix_at(&carrier)))
            );
        }
        assert!(!paired_frame_rejected(scope, construction, relation_at));
    }
    for (marked, matrix, carrier_matrix, frame_length) in [
        (true, true, Some(TRANSFORM), 588),
        (false, false, None, 456),
        (true, false, None, 460),
    ] {
        let (bytes, scope) = typed_fixture(marked, matrix, carrier_matrix, 30);
        assert_eq!(scope.canonical_name_frame_length(), Some(frame_length));
        assert!(exact(&bytes, &scope).is_none());
        let (construction, entry) = tail_form(&bytes, &scope).expect("typed tail form");
        assert_eq!(
            (entry.frame_length, entry.read_as),
            (
                frame_length,
                crate::records::feature::assembly_features::TYPED_COMPONENT_INSERT_FRAME_LENGTH
            )
        );
        assert_eq!(construction.neutron_role, ROLE);
        assert_eq!(construction.occurrence_identity, Some(IDENTITY));
        assert_eq!(construction.transform_offset().is_some(), matrix);
        let relation_at = usize::try_from(scope.byte_offset()).unwrap() - 177 - 11;
        assert!(!paired_frame_rejected(
            scope,
            construction,
            u64_from_index(relation_at)
        ));
    }
}

#[test]
fn each_tail_form_refuses_another_head_and_another_placement() {
    let untyped = [
        (compact_carrier(2, TRANSFORM), 57, SHIFTED_MATRIX),
        (
            shifted_matrix_carrier(),
            58,
            Form {
                tail: 78,
                ..SHIFTED_MATRIX
            },
        ),
        (
            generic_carrier(),
            57,
            Form {
                head: Head::TenZero,
                tail: 76,
                ..SHIFTED_MATRIX
            },
        ),
        (
            crate::test_support::component_insert_fixture::identity_insert_carrier(ROLE, 10),
            58,
            Form {
                matrix: false,
                tail: 78,
                ..SHIFTED_MATRIX
            },
        ),
    ];
    for (carrier, relation_length, form) in untyped {
        let relation_at = u64_from_index(carrier.len());
        let (bytes, scope, scope_at) = fixture(&carrier, relation_length, form);
        // Another head with the same stored lengths.
        let mut other_head = bytes.clone();
        other_head[scope_at + 20] ^= 1;
        assert!(tail_form(&other_head, &scope).is_none());
        // A construction whose scope matrix stands elsewhere, or that states
        // a placement the frame does not have, fails validation.
        let (mut construction, _) = tail_form(&bytes, &scope).unwrap();
        match construction.placement.as_mut() {
            Some(placement) => placement.scope.offset += 1,
            None => {
                construction.placement = Some(
                    crate::records::feature::assembly_features::DesignComponentInsertMatrix {
                        scope: crate::records::identity::Located {
                            value: TRANSFORM.try_into().unwrap(),
                            offset: scope.byte_offset() + 50,
                        },
                        carrier_offset: None,
                    },
                );
            }
        }
        assert!(paired_frame_rejected(scope, construction, relation_at));
    }
    for (marked, matrix, carrier_matrix) in [
        (true, true, Some(TRANSFORM)),
        (false, false, None),
        (true, false, None),
    ] {
        let (bytes, scope) = typed_fixture(marked, matrix, carrier_matrix, 30);
        let relation_at = u64_from_index(usize::try_from(scope.byte_offset()).unwrap() - 177 - 11);
        let (mut construction, _) = tail_form(&bytes, &scope).unwrap();
        if matrix {
            construction.placement = None;
        } else {
            construction.placement = Some(
                crate::records::feature::assembly_features::DesignComponentInsertMatrix {
                    scope: crate::records::identity::Located {
                        value: TRANSFORM.try_into().unwrap(),
                        offset: scope.byte_offset() + 90,
                    },
                    carrier_offset: None,
                },
            );
        }
        assert!(paired_frame_rejected(scope, construction, relation_at));
    }
}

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

/// A repeated-target carrier that stores `carrier_matrix`, the typed 177-byte
/// relation whose last reference names `relation_scope`, and one typed scope
/// frame with the marked or ten-zero head, the matrix or identity placement,
/// a typed reference table and the 196-byte typed tail.
fn typed_fixture(
    marked: bool,
    matrix: bool,
    carrier_matrix: Option<[[f64; 4]; 4]>,
    relation_scope: u32,
) -> (Vec<u8>, DesignParameterScope) {
    use super::{typed_reference, typed_relation, COMPONENT_INSERT_TYPE_GUID};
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

/// Whether the native validator rejects `scope` with `construction` as an
/// invalid paired frame; the relation record is at `relation_at`.
fn paired_frame_rejected(
    mut scope: DesignParameterScope,
    construction: crate::records::feature::assembly_features::DesignComponentInsertConstruction,
    relation_at: u64,
) -> bool {
    use crate::records::decal::DesignRecordHeader;
    if let crate::records::feature::scope::DesignScopePayloadMut::ComponentInsert(slot) =
        scope.payload_mut()
    {
        slot.construction = Some(construction);
    }
    let stream = "f3d:Design/BulkStream.dat";
    let scope_id = scope.id.clone();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    {
        let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
        native.design_record_headers.extend([
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#20"),
                record_index: 20,
                class_tag: "304".to_owned().try_into().unwrap(),
                byte_offset: relation_at,
            },
            DesignRecordHeader {
                id: format!("{stream}:design-record-header#30"),
                record_index: 30,
                class_tag: scope.class_tag.clone(),
                byte_offset: scope.byte_offset(),
            },
        ]);
        native.design_parameter_scopes.push(scope);
    }
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).unwrap()
    });
    findings.iter().any(|finding| {
        finding.entity.as_deref() == Some(scope_id.as_str())
            && finding.message == "Fusion Design parameter scope has an invalid paired frame"
    })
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
    header(&mut two_transforms, *b"298", 10);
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
