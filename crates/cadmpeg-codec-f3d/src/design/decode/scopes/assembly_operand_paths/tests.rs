// SPDX-License-Identifier: Apache-2.0

use super::{exact_assembly_operand_path, exact_assembly_operand_path_envelope};
use crate::records::feature::assembly::DesignAssemblyOperandPathLink;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_core::serde_erase::json;

const GUID: &str = "11111111-1111-1111-1111-111111111111";

fn path_link() -> DesignAssemblyOperandPathLink {
    DesignAssemblyOperandPathLink {
        locator_reference_offset: 0,
        locator_record_index: 64,
        locator_class_tag: "304".to_owned().try_into().unwrap(),
        locator_byte_offset: 0,
        locator_scope_reference_offset: 0,
        wrapper_record_index: 66,
        wrapper_reference_offset: 0,
        wrapper_class_tag: "382".to_owned().try_into().unwrap(),
        wrapper_byte_offset: 0,
        path_reference_offset: 0,
    }
}

fn path_bytes() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"329");
    bytes.extend_from_slice(&65_u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    for unit in GUID.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

#[test]
fn assembly_path_keeps_one_occurrence() {
    let bytes = path_bytes();
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), None)
        .unwrap()
        .unwrap();
    assert_eq!(path.occurrence_guids().len(), 1);
}

fn write_reference(bytes: &mut [u8], at: usize, index: u32) {
    bytes[at] = 1;
    bytes[at + 1..at + 5].copy_from_slice(&index.to_le_bytes());
}

fn envelope_bytes(scope_record_index: u32) -> Vec<u8> {
    let mut locator = vec![0; 190];
    locator[0..4].copy_from_slice(&3_u32.to_le_bytes());
    locator[4..7].copy_from_slice(b"304");
    locator[7..11].copy_from_slice(&64_u32.to_le_bytes());
    write_reference(&mut locator, 21, 164);
    for ordinal in 0..16 {
        let value = if ordinal % 5 == 0 { 1.0_f64 } else { 0.0 };
        locator[33 + ordinal * 8..41 + ordinal * 8].copy_from_slice(&value.to_le_bytes());
    }
    write_reference(&mut locator, 162, scope_record_index);
    write_reference(&mut locator, 173, 66);
    locator[184..188].copy_from_slice(&2_u32.to_le_bytes());
    locator.extend_from_slice(&path_bytes());

    let mut wrapper = vec![0; 37];
    wrapper[0..4].copy_from_slice(&3_u32.to_le_bytes());
    wrapper[4..7].copy_from_slice(b"382");
    wrapper[7..11].copy_from_slice(&66_u32.to_le_bytes());
    wrapper[21] = 1;
    wrapper[22..26].copy_from_slice(&1_u32.to_le_bytes());
    write_reference(&mut wrapper, 26, 65);
    locator.extend_from_slice(&wrapper);
    locator.extend_from_slice(&3_u32.to_le_bytes());
    locator.extend_from_slice(b"396");
    locator.extend_from_slice(&67_u32.to_le_bytes());
    locator
}

#[test]
fn assembly_path_span_keeps_its_record_index() {
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Assemble,
        10,
    );
    let bytes = envelope_bytes(scope.record_index);
    let path = exact_assembly_operand_path_envelope(
        &bytes,
        &scope,
        &std::collections::HashMap::new(),
        64,
        0,
        0,
        |_| Ok(()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(path.record_index, 65);
}

fn push_guid(bytes: &mut Vec<u8>, guid: &str) {
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    for unit in guid.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
}

/// An identity-qualified counted path record whose dynamic class tag is
/// `class_tag`: one occurrence GUID, then the four identity GUIDs.
fn identity_qualified_path_bytes(class_tag: [u8; 3], identities: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&class_tag);
    bytes.extend_from_slice(&65_u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_guid(&mut bytes, GUID);
    if identities {
        push_guid(&mut bytes, "22222222-2222-2222-2222-222222222222");
        push_guid(&mut bytes, "33333333-3333-3333-3333-333333333333");
        bytes.extend_from_slice(&2_u64.to_le_bytes());
        push_guid(&mut bytes, "44444444-4444-4444-4444-444444444444");
        push_guid(&mut bytes, "55555555-5555-5555-5555-555555555555");
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
    }
    bytes
}

#[test]
fn typed_path_record_reads_whatever_its_class_tag() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let bytes = identity_qualified_path_bytes(*b"384", true);
    let read = |type_guid| {
        exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), type_guid).unwrap()
    };
    assert!(
        read(None).is_none(),
        "class 384 is not an admitted path class"
    );
    let path = read(Some(TYPED)).expect("typed path");
    assert!(path.admitted_by_type());
    assert_eq!(path.occurrence_guids().len(), 1);
    assert_eq!(path.identity_guids().len(), 4);

    // A typed path stores its identity suffix.
    let bare = identity_qualified_path_bytes(*b"384", false);
    assert!(
        exact_assembly_operand_path(&bare, 0, 65, bare.len(), path_link(), Some(TYPED))
            .unwrap()
            .is_none()
    );

    // An admitted class keeps its own reading and is not marked typed.
    let listed = identity_qualified_path_bytes(*b"390", true);
    let path = exact_assembly_operand_path(&listed, 0, 65, listed.len(), path_link(), None)
        .unwrap()
        .expect("class 390 path");
    assert!(!path.admitted_by_type());
}

/// A wide locator (record 64) with or without its transform, then the path
/// (65), its wrapper (66) and the next header.
fn wide_envelope_bytes(scope_record_index: u32, transform: bool) -> Vec<u8> {
    let mut locator = vec![0; 68];
    locator[0..4].copy_from_slice(&3_u32.to_le_bytes());
    locator[4..7].copy_from_slice(b"337");
    locator[7..11].copy_from_slice(&64_u32.to_le_bytes());
    locator[39..43].copy_from_slice(&3_u32.to_le_bytes());
    write_reference(&mut locator, 56, 164);
    if transform {
        for ordinal in 0..16 {
            let value = if ordinal % 5 == 0 { 1.0_f64 } else { 0.0 };
            locator.extend_from_slice(&value.to_le_bytes());
        }
    } else {
        locator[67] = 1;
    }
    let backlink = locator.len() + 1;
    locator.resize(backlink + 28, 0);
    write_reference(&mut locator, backlink, scope_record_index);
    write_reference(&mut locator, backlink + 11, 66);
    locator[backlink + 22..backlink + 26].copy_from_slice(&2_u32.to_le_bytes());
    locator.extend_from_slice(&path_bytes());

    let mut wrapper = vec![0; 37];
    wrapper[0..4].copy_from_slice(&3_u32.to_le_bytes());
    wrapper[4..7].copy_from_slice(b"341");
    wrapper[7..11].copy_from_slice(&66_u32.to_le_bytes());
    wrapper[21] = 1;
    wrapper[22..26].copy_from_slice(&1_u32.to_le_bytes());
    write_reference(&mut wrapper, 26, 65);
    locator.extend_from_slice(&wrapper);
    locator.extend_from_slice(&3_u32.to_le_bytes());
    locator.extend_from_slice(b"396");
    locator.extend_from_slice(&67_u32.to_le_bytes());
    locator
}

#[test]
fn wide_scope_locator_is_admitted_by_its_record_type() {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Assemble,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 945;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let typed = std::collections::HashMap::from([(64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, 5))]);
    for transform in [true, false] {
        let bytes = wide_envelope_bytes(scope.record_index, transform);
        let locator_length = if transform { 225 } else { 97 };
        assert_eq!(bytes.len(), locator_length + path_bytes().len() + 37 + 11);
        let path =
            exact_assembly_operand_path_envelope(&bytes, &scope, &typed, 64, 0, 0, |_| Ok(()))
                .unwrap()
                .expect("wide locator");
        assert_eq!(path.record_index, 65);
        let untyped = std::collections::HashMap::new();
        assert!(
            exact_assembly_operand_path_envelope(&bytes, &scope, &untyped, 64, 0, 0, |_| Ok(()))
                .unwrap()
                .is_none()
        );
    }
}

/// A typed path names a local occurrence by its decimal occurrence key.
#[test]
fn typed_path_reads_a_decimal_occurrence_key() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let guid_path = identity_qualified_path_bytes(*b"366", true);
    // Replace the 36-unit occurrence GUID at offset 25 with the key "34".
    let mut bytes = guid_path[..25].to_vec();
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for unit in "34".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&guid_path[25 + 4 + 72..]);
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
        .unwrap()
        .expect("typed path with a decimal key");
    assert_eq!(path.occurrence_guids()[0].value.as_str(), "34");
    assert_eq!(path.identity_guids().len(), 4);
}

/// A typed path's identity GUIDs can be followed by a zero word, a list count
/// and that many counted lists of occurrence identities.
#[test]
fn typed_path_reads_a_list_of_four_occurrence_identities() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let plain = identity_qualified_path_bytes(*b"366", true);
    let mut bytes = plain[..plain.len() - 8].to_vec();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&4_u32.to_le_bytes());
    let keys = [
        "11111111-1111-1111-1111-111111111111",
        "22222222-2222-2222-2222-222222222222",
        "33333333-3333-3333-3333-333333333333",
        "44444444-4444-4444-4444-444444444444",
    ];
    for key in keys {
        push_guid(&mut bytes, key);
    }
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
        .unwrap()
        .expect("typed path with a list of four keys");
    let [list] = path.occurrence_lists() else {
        panic!("one list");
    };
    assert_eq!(
        list.iter()
            .map(|key| key.value.as_str())
            .collect::<Vec<_>>(),
        keys
    );

    // A count that does not cover the stored keys is refused.
    let count_at = bytes.len() - 4 * 76 - 4;
    for count in [0_u32, 1, 5, 65] {
        let mut changed = bytes.clone();
        changed[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
        assert!(
            exact_assembly_operand_path(&changed, 0, 65, changed.len(), path_link(), Some(TYPED))
                .unwrap()
                .is_none(),
            "key count {count} accepted"
        );
    }
}

#[test]
fn typed_path_retains_a_single_key_occurrence_list() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let plain = identity_qualified_path_bytes(*b"366", true);
    let mut bytes = plain[..plain.len() - 8].to_vec();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    let key = "66666666-6666-6666-6666-666666666666";
    push_guid(&mut bytes, key);
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
        .unwrap()
        .expect("one stored key");
    assert_eq!(path.occurrence_lists().len(), 1);
    assert_eq!(path.occurrence_lists()[0].len(), 1);
    assert_eq!(path.occurrence_lists()[0][0].value.as_str(), key);
    let wire = json::to_value(&path).unwrap();
    assert_eq!(wire["occurrence_list_lengths"], cadmpeg_core::json!([1]));
    let read: crate::records::feature::assembly::DesignAssemblyOperandPath =
        json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(read).unwrap(), wire);
    let mut empty = wire;
    empty["occurrence_list_lengths"] = cadmpeg_core::json!([0, 1]);
    assert!(
        json::from_value::<crate::records::feature::assembly::DesignAssemblyOperandPath>(empty)
            .is_err()
    );
}

#[test]
fn occurrence_lists_keep_their_lengths_through_the_wire_form() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let plain = identity_qualified_path_bytes(*b"366", true);
    let mut bytes = plain[..plain.len() - 8].to_vec();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for count in [2_u32, 3] {
        bytes.extend_from_slice(&count.to_le_bytes());
        for _ in 0..count {
            push_guid(&mut bytes, "66666666-6666-6666-6666-666666666666");
        }
    }
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
        .unwrap()
        .expect("typed path with two lists");
    let wire = json::to_value(&path).unwrap();
    assert_eq!(wire["occurrence_list_lengths"], cadmpeg_core::json!([2, 3]));
    let mut overflowing = wire.clone();
    overflowing["occurrence_list_lengths"] = cadmpeg_core::json!([usize::MAX, 2]);
    assert!(
        json::from_value::<crate::records::feature::assembly::DesignAssemblyOperandPath>(
            overflowing
        )
        .is_err()
    );
    let read: crate::records::feature::assembly::DesignAssemblyOperandPath =
        json::from_value(wire).unwrap();
    assert_eq!(read, path);
}

#[test]
fn typed_path_reads_its_occurrence_identity_pairs() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let plain = identity_qualified_path_bytes(*b"366", true);
    let mut bytes = plain[..plain.len() - 8].to_vec();
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    for unit in "43".encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    push_guid(&mut bytes, "66666666-6666-6666-6666-666666666666");
    let path = exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
        .unwrap()
        .expect("typed path with an identity pair");
    let [pairs] = path.occurrence_lists() else {
        panic!("one list");
    };
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0].value.as_str(), "43");
    assert_eq!(
        pairs[1].value.as_str(),
        "66666666-6666-6666-6666-666666666666"
    );
    assert_eq!(path.identity_guids().len(), 4);

    // The plain zero tail has no lists; a key count past the stored keys is
    // refused.
    let plain = exact_assembly_operand_path(&plain, 0, 65, plain.len(), path_link(), Some(TYPED))
        .unwrap()
        .expect("typed path without pairs");
    assert!(plain.occurrence_lists().is_empty());
    // A path its class admits, not its type, has no pairs.
    let mut untyped = bytes.clone();
    untyped[4..7].copy_from_slice(b"390");
    assert!(
        exact_assembly_operand_path(&untyped, 0, 65, untyped.len(), path_link(), None)
            .unwrap()
            .is_none()
    );
    let marker = bytes.len() - 4 - 72 - 8 - 4;
    bytes[marker] = 3;
    assert!(
        exact_assembly_operand_path(&bytes, 0, 65, bytes.len(), path_link(), Some(TYPED))
            .unwrap()
            .is_none()
    );
}

/// A wide locator's typed path can continue over a second typed path record;
/// the wrapper then counts and names both records.
#[test]
fn wide_locator_path_continues_over_typed_records() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#0",
        DesignFeatureKind::Assemble,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 945;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let envelope = |continued: bool| {
        let mut bytes = wide_envelope_bytes(scope.record_index, false);
        bytes.truncate(97);
        write_reference(&mut bytes, 97 - 17, if continued { 67 } else { 66 });
        // The first record ends in one occurrence identity list.
        let first = identity_qualified_path_bytes(*b"366", true);
        bytes.extend_from_slice(&first[..first.len() - 8]);
        for word in [0_u32, 1, 2, 2] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for unit in "43".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        push_guid(&mut bytes, "66666666-6666-6666-6666-666666666666");
        let mut continuation = identity_qualified_path_bytes(*b"366", true);
        continuation[7..15].copy_from_slice(&66_u64.to_le_bytes());
        let guid = "77777777-7777-7777-7777-777777777777".encode_utf16();
        for (ordinal, unit) in guid.enumerate() {
            continuation[25 + 4 + 2 * ordinal..25 + 6 + 2 * ordinal]
                .copy_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&continuation);
        let mut wrapper = vec![0; 48];
        wrapper[0..4].copy_from_slice(&3_u32.to_le_bytes());
        wrapper[4..7].copy_from_slice(b"341");
        wrapper[7..11].copy_from_slice(&67_u32.to_le_bytes());
        wrapper[21] = 1;
        wrapper[22..26].copy_from_slice(&2_u32.to_le_bytes());
        write_reference(&mut wrapper, 26, 65);
        write_reference(&mut wrapper, 37, 66);
        bytes.extend_from_slice(&wrapper);
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(b"396");
        bytes.extend_from_slice(&68_u32.to_le_bytes());
        bytes
    };
    let types = std::collections::HashMap::from([
        (64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, 5)),
        (65, (TYPED, 4)),
        (66, (TYPED, 4)),
    ]);
    let bytes = envelope(true);
    let path = exact_assembly_operand_path_envelope(&bytes, &scope, &types, 64, 0, 0, |_| Ok(()))
        .unwrap()
        .expect("continued wide path");
    let occurrences = path
        .occurrence_guids()
        .iter()
        .map(|guid| guid.value.as_str())
        .collect::<Vec<_>>();
    assert_eq!(occurrences, [GUID, "77777777-7777-7777-7777-777777777777"]);
    assert_eq!(path.identity_guids().len(), 8);
    assert_eq!(path.link().wrapper_record_index, 67);
    // The joined path keeps the first record's pair and its type.
    assert!(path.admitted_by_type());
    let pairs = path
        .occurrence_lists()
        .iter()
        .flatten()
        .map(|key| key.value.as_str())
        .collect::<Vec<_>>();
    assert_eq!(pairs, ["43", "66666666-6666-6666-6666-666666666666"]);

    // A continuation record that its type does not admit does not continue.
    let untyped = std::collections::HashMap::from([
        (64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, 5)),
        (65, (TYPED, 4)),
    ]);
    assert!(
        exact_assembly_operand_path_envelope(&bytes, &scope, &untyped, 64, 0, 0, |_| Ok(()))
            .unwrap()
            .is_none()
    );
}

fn versioned_rigid_group_envelope(version: u32, matrix: bool, construction: bool) -> Vec<u8> {
    fn reference(bytes: &mut Vec<u8>, target: u32, typed: bool) {
        if typed {
            bytes.push(1);
            bytes.extend_from_slice(&u64::from(target).to_le_bytes());
            bytes.extend_from_slice(&36_u32.to_le_bytes());
            bytes.extend_from_slice(b"11111111-2222-3333-4444-555555555555");
            bytes.extend_from_slice(&[0; 2]);
        } else {
            let start = bytes.len();
            bytes.resize(start + 11, 0);
            write_reference(bytes, start, target);
        }
    }
    let typed = version == 2;
    let mut bytes = envelope_bytes(10)[..11].to_vec();
    if version == 5 {
        bytes.extend_from_slice(&[0; 28]);
        bytes.extend_from_slice(&3_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 13]);
    } else {
        bytes.extend_from_slice(&[0; 10]);
    }
    if construction {
        reference(&mut bytes, 164, typed);
    } else {
        bytes.push(0);
    }
    bytes.push(u8::from(!matrix));
    if matrix {
        for ordinal in 0..16 {
            let value: f64 = if ordinal % 5 == 0 {
                1.0
            } else if ordinal == 3 {
                2.5
            } else {
                0.0
            };
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    if !typed {
        bytes.push(0);
    }
    reference(&mut bytes, 10, typed);
    reference(&mut bytes, 66, typed);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&path_bytes());
    let start = bytes.len();
    bytes.extend_from_slice(&envelope_bytes(10)[..11]);
    bytes[start + 7..start + 11].copy_from_slice(&66_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    reference(&mut bytes, 65, typed);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(b"396");
    bytes.extend_from_slice(&67_u32.to_le_bytes());
    bytes
}

#[test]
fn as_built_reads_one_typed_path_before_a_wrapper_with_an_index_gap() {
    use crate::layout::assembly_ordinary_rigid_group_identity_locator as identity;
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;

    let mut scope = DesignParameterScope::empty("generated:scope", DesignFeatureKind::AsBuilt, 10);
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 257);
            draft.reference_count_offset = 153;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            draft.feature_ordinal_offset = 181;
        })
        .unwrap();
    scope.class_tag = "283".to_owned().try_into().unwrap();
    scope.paired_class_tag = "264".to_owned().try_into().unwrap();

    let template = versioned_rigid_group_envelope(3, false, true);
    let mut bytes = template[..identity::LEN].to_vec();
    write_reference(&mut bytes, identity::WRAPPER_REFERENCE, 67);
    let count = bytes.len() + 21;
    let first_key_end = bytes.len() + path_bytes().len();
    bytes.extend_from_slice(&identity_qualified_path_bytes(*b"304", true));
    let second_key = "66666666-6666-6666-6666-666666666666";
    let mut key_bytes = Vec::new();
    push_guid(&mut key_bytes, second_key);
    let second_key_end = first_key_end + key_bytes.len();
    bytes.splice(first_key_end..first_key_end, key_bytes);
    bytes[count..count + 4].copy_from_slice(&2_u32.to_le_bytes());
    let wrapper = bytes.len();
    bytes.extend_from_slice(&template[identity::LEN + path_bytes().len()..]);
    bytes[wrapper + 7..wrapper + 11].copy_from_slice(&67_u32.to_le_bytes());
    let next_record = wrapper + super::path_wrapper::LEN;
    bytes[next_record + 7..next_record + 11].copy_from_slice(&68_u32.to_le_bytes());

    let types = std::collections::HashMap::from([
        (64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, 3)),
        (65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
        (67, ("FF415D89-A1DB-44AC-B824-E9A772B86ED4", 1)),
    ]);
    let read = |bytes: &[u8], types: &super::StreamTypes<'_>| {
        exact_assembly_operand_path_envelope(bytes, &scope, types, 64, 1, 0, |_| Ok(())).unwrap()
    };
    let path = read(&bytes, &types).unwrap();
    assert_eq!(path.link().wrapper_record_index, 67);
    assert_eq!(
        path.occurrence_guids()
            .iter()
            .map(|key| key.value.as_str())
            .collect::<Vec<_>>(),
        [GUID, second_key],
    );
    assert!(path.two_keys_in_one_typed_record());

    let mut one_key = bytes.clone();
    drop(one_key.drain(first_key_end..second_key_end));
    one_key[count..count + 4].copy_from_slice(&1_u32.to_le_bytes());
    assert!(read(&one_key, &types).is_none());

    for (at, value) in [
        (wrapper + super::path_wrapper::CONSTANT_ONE_WORD, 2),
        (wrapper + super::path_wrapper::PATH_REFERENCE + 1, 66),
    ] {
        let mut wrong = bytes.clone();
        wrong[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
        assert!(read(&wrong, &types).is_none());
    }

    let mut unregistered = types.clone();
    unregistered.remove(&67);
    assert!(read(&bytes, &unregistered).is_none());
    unregistered.insert(67, types[&67]);
    unregistered.insert(65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 3));
    assert!(read(&bytes, &unregistered).is_none());
}

#[test]
fn assemble_reads_one_path_record_before_a_wrapper_that_skips_an_index() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;

    const KEYS: [&str; 4] = [
        GUID,
        "66666666-6666-6666-6666-666666666666",
        "77777777-7777-7777-7777-777777777777",
        "88888888-8888-8888-8888-888888888888",
    ];
    let scope = DesignParameterScope::empty("generated:scope", DesignFeatureKind::Assemble, 10);
    // The envelope with its wrapper at `wrapper`, the wrapper's path count and
    // the path record that it names.
    let envelope = |locator_version: u32, keys: usize, wrapper: u32, count: u32, named: u32| {
        let template = versioned_rigid_group_envelope(locator_version, false, true);
        let stride = if locator_version == 2 { 51 } else { 11 };
        let wrapper_length = super::path_wrapper::PATH_REFERENCE + stride;
        let locator_length = template.len() - 11 - wrapper_length - path_bytes().len();
        let mut bytes = template[..locator_length].to_vec();
        let wrapper_reference = locator_length - 6 - stride;
        bytes[wrapper_reference + 1..wrapper_reference + 5].copy_from_slice(&wrapper.to_le_bytes());
        bytes.extend_from_slice(&identity_qualified_path_bytes(*b"304", true));
        let mut further = Vec::new();
        for key in &KEYS[1..keys] {
            push_guid(&mut further, key);
        }
        let first_key_end = locator_length + path_bytes().len();
        bytes.splice(first_key_end..first_key_end, further);
        bytes[locator_length + 21..locator_length + 25]
            .copy_from_slice(&u32::try_from(keys).unwrap().to_le_bytes());
        let wrapper_at = bytes.len();
        bytes.extend_from_slice(&template[locator_length + path_bytes().len()..]);
        for (at, value) in [
            (wrapper_at + 7, wrapper),
            (wrapper_at + super::path_wrapper::CONSTANT_ONE_WORD, count),
            (wrapper_at + super::path_wrapper::PATH_REFERENCE + 1, named),
            (wrapper_at + wrapper_length + 7, wrapper + 1),
        ] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes
    };
    let types = |scope_version: u32, locator_version: u32, wrapper: u64| {
        std::collections::HashMap::from([
            (10, ("8DFDD543-F823-43AA-BDAF-C638E023F0A0", scope_version)),
            (64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, locator_version)),
            (65, (TYPED_OCCURRENCE_PATH_TYPE_GUID, 4)),
            (wrapper, ("FF415D89-A1DB-44AC-B824-E9A772B86ED4", 1)),
        ])
    };
    let read = |bytes: &[u8], types: &super::StreamTypes<'_>| {
        exact_assembly_operand_path_envelope(bytes, &scope, types, 64, 1, 0, |_| Ok(())).unwrap()
    };
    for version in [2, 3] {
        let registered = types(3, version, 67);
        for keys in 2..=4 {
            let path = read(&envelope(version, keys, 67, 1, 65), &registered).unwrap();
            assert_eq!(path.link().wrapper_record_index, 67);
            assert!(path
                .occurrence_guids()
                .iter()
                .map(|key| key.value.as_str())
                .eq(KEYS[..keys].iter().copied()));
        }
        // One key.
        assert!(read(&envelope(version, 1, 67, 1, 65), &registered).is_none());
        assert!(read(&envelope(version, 1, 66, 1, 65), &types(3, version, 66)).is_some());
        // Another path count, and another path record.
        assert!(read(&envelope(version, 3, 67, 2, 65), &registered).is_none());
        assert!(read(&envelope(version, 3, 67, 1, 66), &registered).is_none());
        // Two skipped indexes.
        assert!(read(&envelope(version, 3, 68, 1, 65), &types(3, version, 68)).is_none());
        // A registered record at the skipped index.
        let mut occupied = registered.clone();
        occupied.insert(66, ("11111111-1111-1111-1111-111111111111", 0));
        assert!(read(&envelope(version, 3, 67, 1, 65), &occupied).is_none());
        // Another wrapper type.
        let mut untyped = registered.clone();
        untyped.remove(&67);
        assert!(read(&envelope(version, 3, 67, 1, 65), &untyped).is_none());
        // Later scope versions.
        for scope_version in [4, 5] {
            assert!(read(
                &envelope(version, 3, 67, 1, 65),
                &types(scope_version, version, 67)
            )
            .is_none());
        }
    }
}

#[test]
fn rigid_group_locator_version_selects_its_exact_frame_and_reference_width() {
    use crate::design::decode::scopes::assembly_operand_frames::exact_as_built_operand_frame;
    let mut scope = DesignParameterScope::empty("generated:scope", DesignFeatureKind::AsBuilt, 10);
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 257);
            draft.reference_count_offset = 153;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            draft.feature_ordinal_offset = 181;
        })
        .unwrap();
    scope.class_tag = "283".to_owned().try_into().unwrap();
    scope.paired_class_tag = "264".to_owned().try_into().unwrap();
    for (version, matrix, construction, length) in [
        (3, true, false, 180),
        (3, false, false, 52),
        (3, true, true, 190),
        (3, false, true, 62),
        (2, true, true, 309),
        (2, false, true, 181),
        (2, true, false, 259),
        (2, false, false, 131),
    ] {
        let bytes = versioned_rigid_group_envelope(version, matrix, construction);
        let read = |bytes: &[u8], version| {
            let types = std::collections::HashMap::from([(
                64,
                (super::WIDE_PATH_LOCATOR_TYPE_GUID, version),
            )]);
            exact_assembly_operand_path_envelope(bytes, &scope, &types, 64, 1, 0, |_| Ok(()))
                .unwrap()
        };
        assert!(exact_assembly_operand_path_envelope(
            &bytes,
            &scope,
            &std::collections::HashMap::new(),
            64,
            1,
            0,
            |_| Ok(()),
        )
        .unwrap()
        .is_none());
        let path = read(&bytes, version).unwrap();
        let discriminator = usize::try_from(length).unwrap() - 6;
        let mut pathless = bytes.clone();
        pathless[discriminator..discriminator + 4].copy_from_slice(&0_u32.to_le_bytes());
        assert!(read(&pathless, version).is_none());
        assert_eq!(path.byte_offset(), length);
        let frame = exact_as_built_operand_frame(
            &bytes,
            &path,
            &scope,
            &std::collections::HashMap::from([(64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, version))]),
        )
        .unwrap();
        assert_eq!(
            frame.reference_record_index,
            if construction { 164 } else { 64 }
        );
        assert_eq!(frame.reference_offset, if construction { 22 } else { 7 });
        let flag = if construction {
            if version == 2 {
                72
            } else {
                32
            }
        } else {
            22
        };
        assert_eq!(frame.transform_offset, flag + u64::from(matrix));
        let mut bad_flag = bytes.clone();
        bad_flag[usize::try_from(flag).unwrap()] = 2;
        assert!(read(&bad_flag, version).is_none());
        assert_eq!(frame.transform.rows()[0][3], if matrix { 2.5 } else { 0.0 });
        for other_version in [1, 2, 3, 4, 5, 6] {
            if other_version != version {
                assert!(read(&bytes, other_version).is_none());
            }
        }
        for discriminator in [0_u32, 3] {
            let mut pathless = bytes.clone();
            let at = usize::try_from(length - 6).unwrap();
            pathless[at..at + 4].copy_from_slice(&discriminator.to_le_bytes());
            assert!(read(&pathless, version).is_none());
        }
        for at in [
            length - 1,
            length + u64::try_from(path_bytes().len()).unwrap() + 26,
        ] {
            let mut bad = bytes.clone();
            bad[usize::try_from(at).unwrap()] ^= 1;
            assert!(read(&bad, version).is_none(), "mutation at {at}");
        }
        let mut padded = bytes.clone();
        padded.insert(usize::try_from(length).unwrap(), 0);
        assert!(read(&padded, version).is_none());
        let mut wrapper_padded = bytes.clone();
        let end = wrapper_padded.len() - 11;
        wrapper_padded.insert(end, 0);
        assert!(read(&wrapper_padded, version).is_none());
    }
}

#[test]
fn typed_root_operand_path_keeps_two_identities_and_exact_closure() {
    use crate::records::feature::assembly::{
        DesignAssemblyOperandPath, TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED,
    };
    let mut bytes = path_bytes()[..21].to_vec();
    bytes[4..7].copy_from_slice(b"294");
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    push_guid(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&1_u64.to_le_bytes());
    push_guid(&mut bytes, "22222222-2222-2222-2222-222222222222");
    push_guid(&mut bytes, "33333333-3333-3333-3333-333333333333");
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    assert_eq!(bytes.len(), 277);
    let read = |bytes: &[u8], typed| {
        exact_assembly_operand_path(bytes, 0, 65, bytes.len(), path_link(), typed).unwrap()
    };
    let path = read(&bytes, Some(TYPED)).unwrap();
    assert_eq!(
        path.occurrence_guids()[0].value.as_str(),
        "00000000-0000-0000-0000-000000000000"
    );
    assert_eq!(path.identity_guids().len(), 2);
    let round_trip: DesignAssemblyOperandPath =
        json::from_value(json::to_value(&path).unwrap()).unwrap();
    assert_eq!(path, round_trip);
    assert!(read(&bytes, None).is_none());
    for at in [21, 29, 101, 105, 265, 276] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(read(&bad, Some(TYPED)).is_none(), "mutation at {at}");
    }
    let mut padded = bytes.clone();
    padded.push(0);
    assert!(read(&padded, Some(TYPED)).is_none());
}

#[test]
fn rigid_group_nullable_locators_keep_counted_path_order_and_reference_width() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID as TYPED;
    let mut scope = DesignParameterScope::empty("generated:scope", DesignFeatureKind::AsBuilt, 10);
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 257);
            draft.reference_count_offset = 153;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            draft.feature_ordinal_offset = 181;
        })
        .unwrap();
    for (version, matrix, length) in [
        (3, false, 52),
        (3, true, 180),
        (2, false, 131),
        (2, true, 259),
    ] {
        let original = versioned_rigid_group_envelope(version, matrix, false);
        let stride = if version == 2 { 51 } else { 11 };
        let mut bytes = original[..length].to_vec();
        write_reference(&mut bytes, length - 6 - stride, 67);
        let first = identity_qualified_path_bytes(*b"384", true);
        let mut second = first.clone();
        second[7..15].copy_from_slice(&66_u64.to_le_bytes());
        bytes.extend_from_slice(&first);
        bytes.extend_from_slice(&second);
        let wrapper_at = bytes.len();
        let original_wrapper = length + path_bytes().len();
        let mut wrapper = original[original_wrapper..original.len() - 11].to_vec();
        wrapper[7..11].copy_from_slice(&67_u32.to_le_bytes());
        wrapper[22..26].copy_from_slice(&2_u32.to_le_bytes());
        let mut reference = wrapper[26..].to_vec();
        reference[1..5].copy_from_slice(&66_u32.to_le_bytes());
        wrapper.extend_from_slice(&reference);
        bytes.extend_from_slice(&wrapper);
        bytes.extend_from_slice(&original[original.len() - 11..]);
        let end = bytes.len();
        bytes[end - 4..].copy_from_slice(&68_u32.to_le_bytes());
        let types = std::collections::HashMap::from([
            (64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, version)),
            (65, (TYPED, 4)),
            (66, (TYPED, 4)),
        ]);
        let read = |bytes: &[u8]| {
            exact_assembly_operand_path_envelope(bytes, &scope, &types, 64, 1, 0, |_| Ok(()))
                .unwrap()
        };
        let path = read(&bytes).unwrap();
        assert_eq!(path.occurrence_guids().len(), 2);
        assert_eq!(path.identity_guids().len(), 8);
        assert_eq!(path.link().wrapper_record_index, 67);
        for at in [wrapper_at + 22, wrapper_at + 27, wrapper_at + 27 + stride] {
            let mut bad = bytes.clone();
            bad[at] ^= 1;
            assert!(read(&bad).is_none());
        }
        let mut invalid_tail = bytes.clone();
        invalid_tail.insert(wrapper_at, 0xff);
        assert!(read(&invalid_tail).is_none());
    }
}

#[test]
fn rigid_group_locator_refuses_cross_version_lengths() {
    use crate::design::decode::scopes::assembly_operand_frames::exact_as_built_operand_frame;
    let mut scope = DesignParameterScope::empty("generated:scope", DesignFeatureKind::AsBuilt, 10);
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 257);
            draft.reference_count_offset = 153;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            draft.feature_ordinal_offset = 181;
        })
        .unwrap();
    for (frame_version, matrix, construction) in [
        (2, true, true),
        (2, false, true),
        (2, true, false),
        (2, false, false),
        (3, true, false),
        (3, false, false),
        (3, true, true),
        (3, false, true),
        (5, true, true),
        (5, false, true),
    ] {
        let bytes = versioned_rigid_group_envelope(frame_version, matrix, construction);
        let types = std::collections::HashMap::from([(
            64,
            (super::WIDE_PATH_LOCATOR_TYPE_GUID, frame_version),
        )]);
        let path =
            exact_assembly_operand_path_envelope(&bytes, &scope, &types, 64, 1, 0, |_| Ok(()))
                .unwrap()
                .unwrap();
        assert!(exact_as_built_operand_frame(&bytes, &path, &scope, &types).is_some());
        for version in [1, 2, 3, 4, 5, 6] {
            let types = std::collections::HashMap::from([(
                64,
                (super::WIDE_PATH_LOCATOR_TYPE_GUID, version),
            )]);
            let decoded =
                exact_assembly_operand_path_envelope(&bytes, &scope, &types, 64, 1, 0, |_| Ok(()))
                    .unwrap();
            assert_eq!(decoded.is_some(), version == frame_version);
            assert_eq!(
                exact_as_built_operand_frame(&bytes, &path, &scope, &types).is_some(),
                version == frame_version
            );
        }
    }
}

#[test]
fn typed_path_keeps_its_identity_pair_words() {
    use crate::records::feature::assembly::TYPED_OCCURRENCE_PATH_TYPE_GUID;

    let bytes = identity_qualified_path_bytes(*b"340", true);
    let identity_word = bytes.len() - (8 + 2 * 76 + 4 + 8);
    let tail_word = bytes.len() - 8;
    let read = |bytes: &[u8], type_guid| {
        exact_assembly_operand_path(bytes, 0, 65, bytes.len(), path_link(), type_guid).unwrap()
    };
    let with_words = |first: u32, second: u32| {
        let mut changed = bytes.clone();
        changed[identity_word + 4..identity_word + 8].copy_from_slice(&first.to_le_bytes());
        changed[tail_word..tail_word + 4].copy_from_slice(&second.to_le_bytes());
        changed
    };
    for (first, second) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let path = read(
            &with_words(first, second),
            Some(TYPED_OCCURRENCE_PATH_TYPE_GUID),
        )
        .expect("typed path");
        assert_eq!(
            path.identity_pair_words()
                .iter()
                .map(|word| (word.value, word.offset))
                .collect::<Vec<_>>(),
            [
                (first, u64::try_from(identity_word + 4).unwrap()),
                (second, u64::try_from(tail_word).unwrap()),
            ]
        );
    }
    let path = read(&with_words(1, 0), Some(TYPED_OCCURRENCE_PATH_TYPE_GUID)).unwrap();
    let wire = json::to_value(&path).unwrap();
    assert_eq!(wire["identity_pair_words"], cadmpeg_core::json!([1, 0]));
    let round: crate::records::feature::assembly::DesignAssemblyOperandPath =
        json::from_value(wire.clone()).unwrap();
    assert_eq!(round, path);
    for (field, value) in [
        ("identity_pair_words", cadmpeg_core::json!([2, 0])),
        ("identity_pair_word_offsets", cadmpeg_core::json!([1])),
    ] {
        let mut invalid = wire.clone();
        invalid[field] = value;
        assert!(
            json::from_value::<crate::records::feature::assembly::DesignAssemblyOperandPath>(
                invalid
            )
            .is_err()
        );
    }
    for (first, second) in [(2, 0), (0, 2)] {
        assert!(read(
            &with_words(first, second),
            Some(TYPED_OCCURRENCE_PATH_TYPE_GUID)
        )
        .is_none());
    }

    let listed = identity_qualified_path_bytes(*b"390", true);
    let mut changed = listed.clone();
    changed[identity_word + 4..identity_word + 8].copy_from_slice(&1_u32.to_le_bytes());
    assert!(read(&listed, None).is_some_and(|path| path.identity_pair_words().is_empty()));
    assert!(read(&changed, None).is_none());
}

#[test]
fn version_four_wide_locator_keeps_frame_with_assumed_prefix() {
    check_version_four_wide_locator(0, [1, 2, 3], true);
}

#[test]
fn version_four_wide_locator_clean_prefix_has_no_assumption() {
    check_version_four_wide_locator(3, [0; 3], false);
}

fn check_version_four_wide_locator(prefix: u32, middle: [u8; 3], assumed: bool) {
    let mut bytes = vec![0; 215];
    bytes[..4].copy_from_slice(&3_u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"337");
    bytes[7..11].copy_from_slice(&64_u32.to_le_bytes());
    bytes[39..43].copy_from_slice(&prefix.to_le_bytes());
    bytes[46..49].copy_from_slice(&middle);
    for ordinal in 0..16 {
        let value = if ordinal % 5 == 0 { 1.0_f64 } else { 0.0 };
        bytes[58 + ordinal * 8..66 + ordinal * 8].copy_from_slice(&value.to_le_bytes());
    }
    write_reference(&mut bytes, 187, 10);
    write_reference(&mut bytes, 198, 66);
    bytes[209..213].copy_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&envelope_bytes(10)[190..]);
    let types = std::collections::HashMap::from([(64, (super::WIDE_PATH_LOCATOR_TYPE_GUID, 4))]);
    let mut scope = DesignParameterScope::empty("generated:scope", DesignFeatureKind::AsBuilt, 10);
    scope
        .try_edit(|draft| {
            crate::design::test_support::lengthen_scope_frame(draft, 257);
            draft.reference_count_offset = 153;
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(Vec::new());
            draft.layout_fixture_references();
            draft.feature_ordinal_offset = 181;
        })
        .unwrap();
    let path = exact_assembly_operand_path_envelope(&bytes, &scope, &types, 64, 1, 0, |_| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(path.byte_offset(), 215);
    let frame = super::super::assembly_operand_frames::exact_as_built_operand_frame(
        &bytes, &path, &scope, &types,
    )
    .unwrap();
    assert_eq!(frame.transform_offset, 58);
    let loss = super::version_four_wide_prefix_loss(&bytes, &path, &types);
    assert_eq!(loss.is_some(), assumed);
    if let Some(loss) = loss {
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::AssemblyLocatorPrefixFrameAssumed.kind()
        );
    }
}
