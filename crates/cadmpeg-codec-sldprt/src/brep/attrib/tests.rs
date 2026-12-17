// SPDX-License-Identifier: Apache-2.0
//! Host attribute binding tests: `SolidWorks` family selection, feature identity, and payload bindings.

use super::{Records, FACE_ID, LAST_BODY_MODIFIER};
use crate::test_support::parasolid::{
    attribute_definition, attribute_name, int_attribute, int_value,
};

fn definition_table(buf: &[u8]) -> super::DefinitionTable {
    super::definition_table(&Records::scan(buf))
}

fn definitions(buf: &[u8]) -> std::collections::HashMap<u32, &'static str> {
    super::supported_definitions(&Records::scan(buf))
}

fn scan(buf: &[u8]) -> Vec<super::RawFaceAtom> {
    super::face_atoms(&Records::scan(buf))
}

fn scan_body_modifiers(buf: &[u8]) -> Vec<super::BodyModifier> {
    super::body_modifiers(&Records::scan(buf))
}

fn scan_face_payloads(buf: &[u8]) -> Vec<(u32, Vec<u32>)> {
    super::face_payloads(&Records::scan(buf))
}

fn scan_face_keys(buf: &[u8]) -> Vec<(u32, Vec<u32>)> {
    super::face_keys(&Records::scan(buf))
}

fn append_definition(out: &mut Vec<u8>, family: &str, name_node: u16, definition: u16) {
    out.extend([0x00, 0x4f]);
    out.extend(
        u32::try_from(family.len())
            .expect("family length fits u32")
            .to_be_bytes(),
    );
    out.extend(name_node.to_be_bytes());
    out.extend(family.as_bytes());
    out.extend([0x00, 0x50]);
    let fields: &[u8] = if family == FACE_ID {
        &[9, 9, 1, 1]
    } else {
        &[9, 1]
    };
    out.extend(
        u32::try_from(fields.len())
            .expect("field count")
            .to_be_bytes(),
    );
    out.extend(definition.to_be_bytes());
    out.extend(1_u16.to_be_bytes());
    out.extend(name_node.to_be_bytes());
    out.extend(9000_u32.to_be_bytes());
    out.extend([0; 8]);
    out.extend(1_u16.to_be_bytes());
    out.extend([0; 14]);
    out.extend(fields);
}

/// Serialize one attribute family, one payload list, and one instance.
fn stream(payload: &[u32], face_attr: u16) -> Vec<u8> {
    stream_with_list_node(payload, face_attr, 300)
}

fn stream_with_list_node(payload: &[u32], face_attr: u16, list_node: u16) -> Vec<u8> {
    let mut out = Vec::new();
    append_definition(&mut out, FACE_ID, 15, 16);
    append_list_instance(&mut out, payload, face_attr, list_node);
    out
}

/// Serialize one payload list at `list_node` and its instance on `face_attr`
/// at the node after it.
fn append_list_instance(out: &mut Vec<u8>, payload: &[u32], face_attr: u16, list_node: u16) {
    out.extend([0x00, 0x52]);
    out.extend(
        u32::try_from(payload.len())
            .expect("payload length fits u32")
            .to_be_bytes(),
    );
    out.extend(list_node.to_be_bytes());
    for value in payload {
        out.extend(value.to_be_bytes());
    }
    out.extend([0x00, 0x51]);
    out.extend(4_u32.to_be_bytes());
    out.extend((list_node + 1).to_be_bytes());
    out.extend(0_u16.to_be_bytes());
    out.extend((list_node + 2).to_be_bytes());
    out.extend(16_u16.to_be_bytes());
    out.extend(face_attr.to_be_bytes());
    for value in [1_u16, 1, 1, 1, 1, 1, list_node, 1] {
        out.extend(value.to_be_bytes());
    }
}

#[test]
fn four_word_face_payload_keeps_every_feature_scoped_owner_without_a_local_selector() {
    let payload = [36, 47, 0x6523_4178, 0];
    for owner in [13, 29, 53] {
        let bytes = stream(&payload, owner);
        assert!(scan(&bytes).is_empty());
        assert_eq!(
            scan_face_payloads(&bytes),
            vec![(u32::from(owner), payload.to_vec())]
        );
    }
}

#[test]
fn native_face_scope_rejects_unknown_four_word_forms_and_invalid_producer_identity() {
    for payload in [
        [37, 47, 0x6523_4178, 0],
        [36, 0, 0x6523_4178, 0],
        [36, 47, 0, 0],
        [36, 47, u32::MAX, 0],
        [36, 47, 0x6523_4178, 1],
    ] {
        assert!(scan_face_payloads(&stream(&payload, 13)).is_empty());
    }
}

#[test]
fn both_readers_keep_each_list_of_a_face_of_merged_faces_in_stream_order() {
    let side = [74, 20, 0x4f3e_4201, 0, 29];
    let pattern_side = [83, 225, 0x5507_93fb, 0, 10, u32::MAX, 0];
    let mut bytes = stream_with_list_node(&side, 13, 300);
    append_list_instance(&mut bytes, &pattern_side, 13, 310);
    append_list_instance(&mut bytes, &side, 29, 320);
    assert_eq!(
        scan_face_payloads(&bytes),
        vec![
            (13, side.to_vec()),
            (13, pattern_side.to_vec()),
            (29, side.to_vec())
        ]
    );
    let atoms = scan(&bytes)
        .into_iter()
        .map(|atom| {
            (
                atom.face_attr,
                atom.identity.map(|identity| identity.local_id),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(atoms, [(13, Some(29)), (13, Some(10)), (29, Some(29))]);
}

#[test]
fn distinct_payloads_keep_each_list_of_an_owner_once() {
    let first = vec![36, 47, 0x6523_4178, 0];
    let second = vec![72, 53, 0x6523_4180, 0, 9];
    assert_eq!(
        super::distinct_payloads(vec![
            (29, first.clone()),
            (13, second.clone()),
            (13, first.clone()),
            (13, second.clone()),
        ]),
        vec![(13, second), (13, first.clone()), (29, first)]
    );
}

fn body_modifier_stream(payloads: &[&[u32]], body_attr: u16) -> Vec<u8> {
    let mut out = Vec::new();
    append_definition(&mut out, LAST_BODY_MODIFIER, 15, 16);
    for (index, payload) in payloads.iter().enumerate() {
        out.extend([0x00, 0x52]);
        out.extend(
            u32::try_from(payload.len())
                .expect("payload length fits u32")
                .to_be_bytes(),
        );
        out.extend((300 + u16::try_from(index).expect("index fits u16")).to_be_bytes());
        for value in *payload {
            out.extend(value.to_be_bytes());
        }
    }
    for index in 0..payloads.len() {
        out.extend([0x00, 0x51]);
        out.extend(2_u32.to_be_bytes());
        out.extend((400 + u16::try_from(index).expect("index")).to_be_bytes());
        out.extend(302_u32.to_be_bytes());
        out.extend(16_u16.to_be_bytes());
        let list = 300 + u16::try_from(index).expect("index");
        for value in [body_attr, 1, 1, 1, 1, 1, list] {
            out.extend(value.to_be_bytes());
        }
    }
    out
}

#[test]
fn parasolid_supported_definitions_admit_the_face_family() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 15, 16);
    assert_eq!(definitions(&bytes).get(&16), Some(&FACE_ID));
}

#[test]
fn wide_key_and_definition_indices_name_their_family() {
    // parasolid.md §1: 0x8000 = 1 * 32767 + 1, 36 225 = 1 * 32767 + 3458.
    let definition = [0xff, 0xff, 0x00, 0x01];
    let name = [0xf2, 0x7e, 0x00, 0x01];
    let mut bytes = vec![0x00, 0x4f];
    bytes.extend(
        u32::try_from(FACE_ID.len())
            .expect("family length fits u32")
            .to_be_bytes(),
    );
    bytes.extend(name);
    bytes.extend(FACE_ID.as_bytes());
    bytes.extend([0x00, 0x50]);
    bytes.extend(4_u32.to_be_bytes());
    bytes.extend(definition);
    bytes.extend(1_u16.to_be_bytes());
    bytes.extend(name);
    bytes.extend(9000_u32.to_be_bytes());
    bytes.extend([0; 8]);
    bytes.extend(1_u16.to_be_bytes());
    bytes.extend([0; 14]);
    bytes.extend([9, 9, 1, 1]);
    assert_eq!(definitions(&bytes).get(&0x8000), Some(&FACE_ID));
}

#[test]
fn definition_names_follow_identifier_pointers_across_record_order() {
    let mut first = Vec::new();
    append_definition(&mut first, FACE_ID, 41, 91);
    let mut second = Vec::new();
    append_definition(&mut second, "OTHER_FAMILY", 43, 93);
    let first_end = 8 + FACE_ID.len();
    let second_end = 8 + "OTHER_FAMILY".len();
    let mut bytes = first[..first_end].to_vec();
    bytes.extend(&second[..second_end]);
    bytes.extend(&first[first_end..]);
    bytes.extend(&second[second_end..]);
    let names = definition_table(&bytes);
    assert_eq!(names.get(&91).and_then(Option::as_deref), Some(FACE_ID));
    assert_eq!(
        names.get(&93).and_then(Option::as_deref),
        Some("OTHER_FAMILY")
    );
}

#[test]
fn an_adjacent_name_does_not_replace_a_missing_identifier() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 41, 91);
    let identifier = 8 + FACE_ID.len() + 10;
    bytes[identifier..identifier + 2].copy_from_slice(&1234_u16.to_be_bytes());
    assert!(definition_table(&bytes)
        .get(&91)
        .is_some_and(Option::is_none));
}

#[test]
fn conflicting_key_names_withhold_every_dependent_definition() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 41, 91);
    append_definition(&mut bytes, "OTHER_FAMILY", 41, 93);
    let names = definition_table(&bytes);
    assert!(names.get(&91).is_some_and(Option::is_none));
    assert!(names.get(&93).is_some_and(Option::is_none));
}

#[test]
fn conflicting_definition_payloads_are_not_a_named_family() {
    let mut first = Vec::new();
    append_definition(&mut first, FACE_ID, 41, 91);
    let mut second = first.clone();
    let type_id = 8 + FACE_ID.len() + 12;
    second[type_id..type_id + 4].copy_from_slice(&8001_u32.to_be_bytes());
    first.extend(second);
    assert!(definition_table(&first)
        .get(&91)
        .is_some_and(Option::is_none));
}

#[test]
fn incomplete_or_invalid_definition_schemas_do_not_bind_names() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 41, 91);
    let mut truncated = bytes.clone();
    truncated.pop();
    assert!(!definition_table(&truncated).values().any(Option::is_some));
    let mut bad_owner = bytes.clone();
    let legal_owners = 8 + FACE_ID.len() + 26;
    bad_owner[legal_owners] = 2;
    assert!(!definition_table(&bad_owner).values().any(Option::is_some));
    let mut bad_field = bytes;
    *bad_field.last_mut().expect("field type") = 11;
    assert!(!definition_table(&bad_field).values().any(Option::is_some));
}

#[test]
fn unframed_definition_tag_in_character_values_does_not_replace_a_name() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 41, 91);
    bytes.extend([0, 0x54]);
    bytes.extend(8_u32.to_be_bytes());
    bytes.extend(99_u16.to_be_bytes());
    bytes.extend([0, 0x50, 0, 0, 0, 1, 0, 91]);
    assert_eq!(
        definition_table(&bytes).get(&91).and_then(Option::as_deref),
        Some(FACE_ID)
    );
}

#[test]
fn a_wide_field_names_pointer_moves_the_owner_and_field_type_bytes() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 41, 91);
    let field_names = 8 + FACE_ID.len() + 24;
    bytes.splice(field_names..field_names + 2, [0xff, 0xff, 0, 1]);
    assert_eq!(definitions(&bytes).get(&91), Some(&FACE_ID));
}

#[test]
fn unchanged_first_type_markers_preserve_definition_identifiers() {
    let mut bytes = Vec::new();
    append_definition(&mut bytes, FACE_ID, 41, 91);
    bytes.insert(8 + FACE_ID.len() + 2, 0xff);
    bytes.insert(2, 0xff);
    assert_eq!(
        definition_table(&bytes).get(&91).and_then(Option::as_deref),
        Some(FACE_ID)
    );
}

#[test]
fn face_source_sentinels_have_no_identity() {
    for source in [0, u32::MAX] {
        let atoms = scan(&stream(&[74, source, 1_390_698_820, 0, 3], 333));
        assert_eq!(atoms.len(), 1);
        assert_eq!(atoms[0].face_attr, 333);
        assert!(atoms[0].identity.is_none());
    }
}

#[test]
fn instance_binds_face_to_producing_feature() {
    let atoms = scan(&stream(&[74, 75, 1_390_698_820, 0, 3], 333));
    assert_eq!(atoms.len(), 1);
    assert_eq!(atoms[0].face_attr, 333);
    assert_eq!(
        atoms[0]
            .identity
            .as_ref()
            .unwrap()
            .feature_source_id
            .value(),
        75
    );
    assert_eq!(atoms[0].identity.as_ref().unwrap().local_id, 3);
}

#[test]
fn instance_preserves_optional_persistent_tail() {
    let atoms = scan(&stream(&[49, 266, 1_704_609_508, 0, 2, 10, 8], 333));
    assert_eq!(atoms.len(), 1);
    assert_eq!(
        atoms[0].identity.as_ref().unwrap().trailing_fields,
        vec![10, 8]
    );
}

#[test]
fn payload_with_a_nonzero_guard_position_is_not_a_face_identity() {
    assert!(scan(&stream(&[74, 75, 1_390_698_820, 9, 3], 333)).is_empty());
}

#[test]
fn stream_without_the_family_declaration_yields_nothing() {
    let mut body = stream(&[74, 75, 1_390_698_820, 0, 3], 333);
    body[8] = b'X';
    assert!(scan(&body).is_empty());
}

#[test]
fn conflicting_definition_identity_is_withheld() {
    let mut body = Vec::new();
    append_definition(&mut body, FACE_ID, 15, 16);
    append_definition(&mut body, LAST_BODY_MODIFIER, 17, 16);
    assert!(!definitions(&body).contains_key(&16));
    let table = definition_table(&body);
    assert!(table.contains_key(&16));
    assert!(table.get(&16).is_some_and(Option::is_none));
}

#[test]
fn definition_table_retains_unsupported_families() {
    let mut body = Vec::new();
    append_definition(&mut body, "SDL/TYSA_COLOUR", 15, 16);

    assert_eq!(
        definition_table(&body).get(&16).and_then(Option::as_deref),
        Some("SDL/TYSA_COLOUR")
    );
    assert!(!definitions(&body).contains_key(&16));
}

#[test]
fn a_face_keeps_each_distinct_identity_and_tail() {
    for [first, second] in [
        [
            &[74, 75, 1_390_698_820, 0, 3][..],
            &[74, 76, 1_390_698_820, 0, 4],
        ],
        [
            &[74, 75, 1_390_698_820, 0, 3, 10],
            &[74, 75, 1_390_698_820, 0, 3, 11],
        ],
    ] {
        let mut body = stream(first, 333);
        body.extend(stream_with_list_node(second, 333, 310));
        let atoms = scan(&body);
        assert_eq!(atoms.len(), 2);
        assert!(atoms.iter().all(|atom| atom.face_attr == 333));
    }
}

#[test]
fn a_different_native_family_does_not_supply_a_face_identity() {
    let mut bytes = stream(&[74, 75, 1_390_698_820, 0, 3], 333);
    bytes[8..8 + FACE_ID.len()].copy_from_slice(b"ATOM_ID_2001");
    assert!(scan(&bytes).is_empty());
}

#[test]
fn a_named_face_definition_requires_its_field_schema() {
    let mut bytes = stream(&[74, 75, 1_390_698_820, 0, 3], 333);
    let fields = 8 + FACE_ID.len() + 2 + crate::layout::attribute_definition_short_refs::LEN;
    bytes[fields] = 1;
    assert_eq!(
        definition_table(&bytes).get(&16).and_then(Option::as_deref),
        Some(FACE_ID)
    );
    assert!(scan(&bytes).is_empty());
}

#[test]
fn chain_pointer_and_second_integer_slots_do_not_supply_the_first_integer_field() {
    for slot in [14, 22, 28] {
        let mut bytes = stream(&[74, 75, 1_390_698_820, 0, 3], 333);
        let p = bytes.len() - 30;
        bytes[p + 26..p + 28].copy_from_slice(&1_u16.to_be_bytes());
        bytes[p + slot..p + slot + 2].copy_from_slice(&300_u16.to_be_bytes());
        assert!(scan(&bytes).is_empty());
    }
}

#[test]
fn truncated_and_extended_attribute_references_do_not_use_short_slots() {
    let bytes = stream(&[74, 75, 1_390_698_820, 0, 3], 333);
    let mut truncated = bytes.clone();
    truncated.pop();
    assert!(scan(&truncated).is_empty());
    let p = bytes.len() - 30;
    let mut extended = bytes;
    extended.splice(p + 14..p + 16, [0xff, 0xff, 0, 1]);
    assert!(scan(&extended).is_empty());
}

#[test]
fn a_body_pointer_field_does_not_supply_its_integer_value() {
    let mut bytes = body_modifier_stream(&[&[75]], 333);
    let p = bytes.len() - 26;
    bytes[p + 22..p + 24].copy_from_slice(&300_u16.to_be_bytes());
    bytes[p + 24..p + 26].copy_from_slice(&1_u16.to_be_bytes());
    assert!(scan_body_modifiers(&bytes).is_empty());
}

#[test]
fn body_modifier_binds_one_native_feature_source_id() {
    let modifiers = scan_body_modifiers(&body_modifier_stream(&[&[2]], 333));
    assert_eq!(modifiers.len(), 1);
    assert_eq!(modifiers[0].body_attr, 333);
    assert_eq!(modifiers[0].feature_source_id.value(), 2);
}

#[test]
fn body_modifier_rejects_non_scalar_and_conflicting_payloads() {
    assert!(scan_body_modifiers(&body_modifier_stream(&[&[0]], 333)).is_empty());
    assert!(scan_body_modifiers(&body_modifier_stream(&[&[u32::MAX]], 333)).is_empty());
    assert!(scan_body_modifiers(&body_modifier_stream(&[&[2, 3]], 333)).is_empty());
    assert!(scan_body_modifiers(&body_modifier_stream(&[&[2], &[3]], 333)).is_empty());
}

/// The KEY and definition order of a native dictionary: a KEY is followed
/// by the definition of another family.
fn face_key_dictionary(key_fields: &[u8], key: u32) -> Vec<u8> {
    let mut bytes = attribute_name(25, "SDL/TYSA_DENSITY");
    bytes.extend(attribute_definition(26, 29, key_fields));
    bytes.extend(attribute_name(29, "SWEntUnchanged"));
    bytes.extend(attribute_definition(22, 25, &[2, 3]));
    bytes.extend(int_value(300, key));
    bytes.extend(int_attribute(301, 26, 13, 300));
    bytes
}

#[test]
fn face_key_family_is_named_by_identifier_not_by_the_next_definition() {
    assert_eq!(
        scan_face_keys(&face_key_dictionary(&[1], 0x4173_00a6)),
        vec![(13, vec![0x4173_00a6])]
    );
    assert!(scan_face_keys(&face_key_dictionary(&[1], 0)).is_empty());
    assert!(scan_face_keys(&face_key_dictionary(&[9, 1], 0x4173_00a6)).is_empty());
}

#[test]
fn attribute_nodes_give_face_identities_and_definition_names() {
    use crate::test_support::parasolid::sequence::{
        sequence_of,
        F::{Bytes, Ints, Pointers, B, I, L, P},
    };
    use cadmpeg_parasolid::xt::emitted::topology::nodes::sequence;
    let definition = |identifier, fields: &[u8]| {
        let mut out = vec![P(1), P(identifier), I(7)];
        out.extend((0..8).map(|_| B(0)));
        out.push(P(1));
        out.extend((0..14).map(|_| L(false)));
        out.push(Bytes(fields.to_vec()));
        out
    };
    let attribute = |node_id, definition, owner, fields: Vec<u16>| {
        vec![
            I(node_id),
            P(definition),
            P(owner),
            P(1),
            P(1),
            P(1),
            P(1),
            Pointers(fields),
        ]
    };
    let (payload, _) = sequence_of(&[
        (79, 3, vec![Bytes(FACE_ID.as_bytes().to_vec())]),
        (80, 4, definition(3, &[9, 9, 1, 1])),
        (80, 5, definition(30, &[1])),
        (80, 8, definition(3, &[11])),
        (81, 6, attribute(9, 4, 20, vec![1, 1, 7, 1])),
        (81, 9, attribute(0x1_0009, 4, 21, vec![1, 1, 7, 1])),
        (81, 10, attribute(0, 4, 22, vec![1, 1, 7, 1])),
        (82, 7, vec![Ints(vec![36, 1001, 5, 0, 77])]),
    ]);
    let records = sequence(&payload).unwrap();
    let attributes = Records::from_nodes(&records).unwrap();
    let table = super::definition_table(&attributes);
    assert_eq!(table[&4].as_deref(), Some(FACE_ID));
    assert_eq!(table[&5], None);
    assert_eq!(table[&8], None);
    assert_eq!(attributes.instances().len(), 2);
    assert!(attributes.instances()[1].fields.is_none());
    let atoms = super::face_atoms(&attributes);
    assert_eq!(atoms.len(), 1);
    assert_eq!(atoms[0].face_attr, 20);
    let identity = atoms[0].identity.as_ref().unwrap();
    assert_eq!(identity.local_id, 77);
    let (payload, _) = sequence_of(&[(82, 7, vec![Ints(vec![1])]), (82, 7, vec![Ints(vec![2])])]);
    let records = sequence(&payload).unwrap();
    assert!(Records::from_nodes(&records).is_none());
}

#[test]
fn wrapped_face_lists_keep_the_face_lists_longer_than_a_native_list() {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
    use cadmpeg_ir::ids::{AttributeId, FaceId};

    let face = FaceId::mint("sldprt:test:face#1").unwrap();
    let other = FaceId::mint("sldprt:test:face#2").unwrap();
    let attribute =
        |key: usize, name: &str, target: AttributeTarget, values: &[i64]| SourceAttribute {
            id: AttributeId::mint(format!("sldprt:test:attribute#{key}")).unwrap(),
            target: target.into(),
            name: name.into(),
            values: values
                .iter()
                .map(|value| Some(AttributeValue::Integer(*value)))
                .collect(),
        };
    let copy = [52, 30, 200, 0, 1, 74, 8, 100, 0, 1];
    let attributes = [
        attribute(
            0,
            "FACE_ID_2001.field2",
            AttributeTarget::Face(face.clone()),
            &copy,
        ),
        attribute(
            1,
            "FACE_ID_2001.field2",
            AttributeTarget::Face(face.clone()),
            &copy[5..],
        ),
        attribute(
            2,
            "FACE_ID_2001.field3",
            AttributeTarget::Face(face.clone()),
            &[1035, 0, 0],
        ),
        attribute(
            3,
            "OTHER_ID.field2",
            AttributeTarget::Face(face.clone()),
            &copy,
        ),
        attribute(4, "FACE_ID_2001.field2", AttributeTarget::Document, &copy),
        attribute(
            5,
            "FACE_ID_2001.field2",
            AttributeTarget::Face(face.clone()),
            &[-1; 8],
        ),
        attribute(
            6,
            "FACE_ID_2001.field2",
            AttributeTarget::Face(other),
            &copy,
        ),
    ];
    let wrapped = super::wrapped_face_lists(&attributes, &std::iter::once(&face).collect());
    let [identity] = wrapped.as_slice() else {
        panic!("one wrapped list");
    };
    assert_eq!(identity.target, face);
    assert_eq!(
        identity.values,
        copy.map(|value| u32::try_from(value).unwrap())
    );
}
