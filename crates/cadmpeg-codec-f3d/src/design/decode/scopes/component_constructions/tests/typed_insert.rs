// SPDX-License-Identifier: Apache-2.0
use super::{
    indexed_header, typed_reference, typed_relation, COMPANION_TYPE_GUID,
    COMPONENT_INSERT_TYPE_GUID, NULL_GUID,
};
use crate::records::feature::assembly_features::{
    DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};

/// The 290-byte typed scope prefix through its null GUID.
fn typed_scope_prefix(relation: u32, identity: u64, matrix: [[f64; 4]; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"289", 30);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&identity.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    typed_reference(&mut bytes, relation, DERIVED_INSTANCE_RELATION_TYPE_GUID);
    bytes.extend_from_slice(&[1, 0]);
    for value in matrix.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(crate::bytes::lp_utf16_bytes(NULL_GUID).unwrap());
    bytes
}

#[test]
fn typed_insert_scope_reads_identity_relation_and_transform() {
    let matrix = [
        [0.0, 0.0, 1.0, 2.5],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, -3.5],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let bytes = typed_scope_prefix(20, 17, matrix);
    assert_eq!(bytes.len(), 290);
    assert_eq!(
        super::super::exact_typed_insert_scope(&bytes, 0, 20, false),
        Some((matrix.try_into().unwrap(), Some(86), 17))
    );
    assert!(super::super::exact_typed_insert_scope(&bytes, 0, 21, false).is_none());
    for offset in [11, 29, 33, 42, 82, 84, 85, 214] {
        let mut changed = bytes.clone();
        changed[offset] ^= 2;
        assert!(
            super::super::exact_typed_insert_scope(&changed, 0, 20, false).is_none(),
            "byte {offset}"
        );
    }
    let mut other_type = bytes.clone();
    other_type[46..82].copy_from_slice(COMPANION_TYPE_GUID.as_bytes());
    assert!(super::super::exact_typed_insert_scope(&other_type, 0, 20, false).is_none());
    for end in 0..bytes.len() {
        assert!(super::super::exact_typed_insert_scope(&bytes[..end], 0, 20, false).is_none());
    }
}

#[test]
fn typed_insert_relation_names_the_carrier_and_the_scope() {
    let relation = typed_relation(
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        COMPONENT_INSERT_TYPE_GUID,
        30,
    );
    let scope_at = 177 + 11;
    assert_eq!(relation.len(), scope_at);
    let mut bytes = relation.clone();
    indexed_header(&mut bytes, *b"289", 30);
    assert_eq!(
        super::super::typed_component_insert_relation(&bytes, 0, scope_at, 30),
        Some(10)
    );
    assert!(super::super::typed_component_insert_relation(&bytes, 0, scope_at, 31).is_none());
    assert!(super::super::typed_component_insert_relation(&bytes, scope_at, 0, 30).is_none());
    // The state flags of a suppressed or rolled-back insert.
    for flags in [[1, 0], [0, 1], [1, 1]] {
        let mut changed = bytes.clone();
        changed[72..74].copy_from_slice(&flags);
        assert_eq!(
            super::super::typed_component_insert_relation(&changed, 0, scope_at, 30),
            Some(10),
            "{flags:?}"
        );
    }
    for (offset, value) in [(11, 1), (72, 2), (73, 2), (125, 1)] {
        let mut changed = bytes.clone();
        changed[offset] = value;
        assert!(
            super::super::typed_component_insert_relation(&changed, 0, scope_at, 30).is_none(),
            "byte {offset}"
        );
    }
    for (carrier_type, scope_type) in [
        (COMPANION_TYPE_GUID, COMPONENT_INSERT_TYPE_GUID),
        (OCCURRENCE_PLACEMENT_TYPE_GUID, COMPANION_TYPE_GUID),
    ] {
        let mut other = typed_relation(carrier_type, scope_type, 30);
        indexed_header(&mut other, *b"289", 30);
        assert!(super::super::typed_component_insert_relation(&other, 0, scope_at, 30).is_none());
    }
}

#[test]
fn typed_insert_scope_variants_read_only_as_variants() {
    let matrix = [
        [1.0, 0.0, 0.0, 2.5],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let documented = typed_scope_prefix(20, 17, matrix);
    // Nine zero bytes and `01 00 00 00 00` before the identity move every
    // later field four bytes later.
    let mut marked = documented[..20].to_vec();
    marked.extend_from_slice(&[1, 0, 0, 0, 0]);
    marked.extend_from_slice(&documented[21..]);
    assert_eq!(marked.len(), 294);
    // `01 01` stores no transform: the null GUID starts at offset 86.
    let mut identity = documented[..84].to_vec();
    identity.extend_from_slice(&[1, 1]);
    identity.extend_from_slice(&documented[214..]);
    assert_eq!(identity.len(), 162);
    let read =
        |bytes: &[u8], variants| super::super::exact_typed_insert_scope(bytes, 0, 20, variants);
    assert_eq!(
        read(&marked, true),
        Some((matrix.try_into().unwrap(), Some(90), 17))
    );
    assert_eq!(
        read(&identity, true),
        Some((
            crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            None,
            17
        ))
    );
    assert_eq!(read(&documented, true), read(&documented, false));
    assert!(read(&marked, false).is_none());
    assert!(read(&identity, false).is_none());
    // Fourteen zero bytes, or the marker without its zero word, are no head.
    let mut fourteen = marked.clone();
    fourteen[20] = 0;
    assert!(read(&fourteen, true).is_none());
    let mut other_marker = marked.clone();
    other_marker[21] = 1;
    assert!(read(&other_marker, true).is_none());
    for end in 0..identity.len() {
        assert!(read(&identity[..end], true).is_none());
    }
}
