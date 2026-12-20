// SPDX-License-Identifier: Apache-2.0

use crate::test_support::encoded_xmt;
use crate::xt::attribute::{
    attribute_facts, AttributeAction, AttributeFactsPath, AttributeField, AttributeFieldValue,
    AttributeUnresolved,
};

const END: [u8; 4] = [0, 1, 0, 1];
const FLAGS_14: [u8; 14] = [1; 14];

/// A terminated partition header.
fn header() -> Vec<u8> {
    let mut bytes = b"PS".to_vec();
    for field in [": TRANSMIT FILE (partition) attributes", "SCH_999_13006"] {
        bytes.extend(u32::try_from(field.len()).unwrap().to_be_bytes());
        bytes.extend(field.as_bytes());
    }
    bytes.extend(0u32.to_be_bytes());
    bytes
}

/// A terminated stream and the offset of each supplied node.
struct Fixture {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
}

impl Fixture {
    fn new(nodes: &[Vec<u8>]) -> Self {
        let mut bytes = header();
        let mut offsets = Vec::new();
        for node in nodes {
            offsets.push(bytes.len());
            bytes.extend(node);
        }
        bytes.extend(END);
        Self { bytes, offsets }
    }
}

/// A variable-length node: type, element count, index, then `payload`.
fn counted(kind: u16, count: u32, index: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = kind.to_be_bytes().to_vec();
    bytes.extend(count.to_be_bytes());
    bytes.extend(encoded_xmt(index));
    bytes.extend_from_slice(payload);
    bytes
}

/// A type-79 identifier node.
fn key(index: u32, name: &str) -> Vec<u8> {
    counted(
        79,
        u32::try_from(name.len()).unwrap(),
        index,
        name.as_bytes(),
    )
}

/// A type-80 declaration with the given action bytes, owner flags, and codes.
fn definition(
    index: u32,
    identifier: u32,
    type_id: u32,
    actions: [u8; 8],
    field_names: u32,
    flags: &[u8],
    field_codes: &[u8],
) -> Vec<u8> {
    let mut fixed = encoded_xmt(1);
    fixed.extend(encoded_xmt(identifier));
    fixed.extend(type_id.to_be_bytes());
    fixed.extend(actions);
    fixed.extend(encoded_xmt(field_names));
    fixed.extend_from_slice(flags);
    fixed.extend_from_slice(field_codes);
    counted(80, u32::try_from(field_codes.len()).unwrap(), index, &fixed)
}

/// A type-81 instance owned by `owner`, with `fields` trailing references.
fn instance(index: u32, sequence: u32, definition: u32, owner: u32, fields: &[u32]) -> Vec<u8> {
    let mut fixed = sequence.to_be_bytes().to_vec();
    for pointer in [definition, owner, 1, 1, 1, 1] {
        fixed.extend(encoded_xmt(pointer));
    }
    for pointer in fields {
        fixed.extend(encoded_xmt(*pointer));
    }
    counted(81, u32::try_from(fields.len()).unwrap(), index, &fixed)
}

/// A type-99 field-name list node.
fn field_name_list(index: u32, names: &[u32]) -> Vec<u8> {
    let mut payload = Vec::new();
    for name in names {
        payload.extend(encoded_xmt(*name));
    }
    counted(99, u32::try_from(names.len()).unwrap(), index, &payload)
}

/// A type-82 integer value node.
fn integers(index: u32, values: &[u32]) -> Vec<u8> {
    let mut payload = Vec::new();
    for value in values {
        payload.extend(value.to_be_bytes());
    }
    counted(82, u32::try_from(values.len()).unwrap(), index, &payload)
}

/// A type-83 real value node.
fn reals(index: u32, values: &[f64]) -> Vec<u8> {
    let mut payload = Vec::new();
    for value in values {
        payload.extend(value.to_be_bytes());
    }
    counted(83, u32::try_from(values.len()).unwrap(), index, &payload)
}

/// A type-84 character value node.
fn characters(index: u32, text: &str) -> Vec<u8> {
    counted(
        84,
        u32::try_from(text.len()).unwrap(),
        index,
        text.as_bytes(),
    )
}

/// A type-98 Unicode value node.
fn unicode(index: u32, units: &[u16]) -> Vec<u8> {
    let mut payload = Vec::new();
    for unit in units {
        payload.extend(unit.to_be_bytes());
    }
    counted(98, u32::try_from(units.len()).unwrap(), index, &payload)
}

/// A scanned counted value record: tag, count, index, then `payload`.
fn scan_value(tag: u8, count: u32, index: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, tag];
    bytes.extend(count.to_be_bytes());
    bytes.extend(encoded_xmt(index));
    bytes.extend_from_slice(payload);
    bytes
}

/// Two finite vectors in serialized xyz order.
fn vector_payload() -> Vec<u8> {
    let mut payload = Vec::new();
    for vector in [[1.0_f64, 2.0, 3.0], [4.0, 5.0, 6.0]] {
        for component in vector {
            payload.extend(component.to_be_bytes());
        }
    }
    payload
}

#[test]
fn a_terminated_declaration_keeps_its_name_type_actions_flags_and_codes() {
    let fixture = Fixture::new(&[
        key(60, "SDL/TYSA_DENSITY"),
        definition(
            50,
            60,
            9000,
            [0, 1, 2, 3, 4, 5, 6, 0],
            1,
            &FLAGS_14,
            &[1, 10],
        ),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Terminated);
    assert_eq!(facts.classes.len(), 1);
    let class = &facts.classes[0];
    assert_eq!(class.name, "SDL/TYSA_DENSITY");
    assert_eq!(class.type_id.get(), 9000);
    assert_eq!(
        class.actions.map(AttributeAction::code),
        [0, 1, 2, 3, 4, 5, 6, 0]
    );
    assert_eq!(class.legal_owner_flags, [true; 14]);
    assert_eq!(
        class.field_codes,
        [AttributeField::Integer, AttributeField::Unicode]
    );
    assert_eq!(class.field_names, None);
    assert!(facts.instances.is_empty());
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_terminated_declaration_joins_its_field_names() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 70, &FLAGS_14, &[3, 10]),
        field_name_list(70, &[101, 102]),
        characters(101, "name"),
        unicode(102, &[u16::from(b'N'), u16::from(b'X')]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(
        facts.classes[0].field_names,
        Some(vec!["name".to_owned(), "NX".to_owned()])
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_field_name_list_without_its_values_is_recorded() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 70, &FLAGS_14, &[3]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.classes[0].field_names, None);
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::FieldNamesUnresolved {
            definition_offset: fixture.offsets[1],
            field_names_xmt: 70,
        }]
    );
}

#[test]
fn every_value_family_resolves_through_its_declared_field_code() {
    let mut bytes = key(60, "FAMILY");
    bytes.extend(definition(
        50,
        60,
        8000,
        [0; 8],
        1,
        &FLAGS_14,
        &[1, 2, 3, 4, 5, 6, 7, 8, 10],
    ));
    bytes.extend(instance(
        40,
        7,
        50,
        100,
        &[101, 102, 103, 104, 105, 106, 107, 108, 109],
    ));
    let mut integer_payload = Vec::new();
    for value in [7, u32::MAX] {
        integer_payload.extend(value.to_be_bytes());
    }
    bytes.extend(scan_value(0x52, 2, 101, &integer_payload));
    bytes.extend(scan_value(0x53, 1, 102, &0.25_f64.to_be_bytes()));
    bytes.extend(scan_value(0x54, 5, 103, b"label"));
    bytes.extend(scan_value(0x55, 2, 104, &vector_payload()));
    bytes.extend(scan_value(0x56, 2, 105, &vector_payload()));
    bytes.extend(scan_value(0x59, 2, 106, &vector_payload()));
    bytes.extend(scan_value(0x57, 2, 107, &vector_payload()));
    bytes.extend(scan_value(0x58, 1, 108, &17_u32.to_be_bytes()));
    bytes.extend(scan_value(0x62, 1, 109, &0x03bc_u16.to_be_bytes()));

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [
            AttributeFieldValue::Integer(vec![7, u32::MAX]),
            AttributeFieldValue::Real(vec![0.25]),
            AttributeFieldValue::Text("label".to_owned()),
            AttributeFieldValue::Point(vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]),
            AttributeFieldValue::Vector(vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]),
            AttributeFieldValue::Direction(vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]),
            AttributeFieldValue::Axis(vec![[[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]]),
            AttributeFieldValue::Tag(vec![17]),
            AttributeFieldValue::Unicode("\u{3bc}".to_owned()),
        ]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn several_instances_can_share_one_owner() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        integers(101, &[5]),
        instance(40, 7, 50, 300, &[101]),
        instance(41, 8, 50, 300, &[101]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.instances.len(), 2);
    assert_eq!(
        facts
            .instances
            .iter()
            .map(|instance| instance.owner_xmt)
            .collect::<Vec<_>>(),
        [300, 300]
    );
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Integer(vec![5])]
    );
    assert_eq!(
        facts.instances[1].fields,
        [AttributeFieldValue::Integer(vec![5])]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_null_reference_is_absent_and_a_missing_record_is_unresolved() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1, 2]),
        instance(40, 7, 50, 300, &[1, 500]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Absent, AttributeFieldValue::Unresolved]
    );
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::ValueUnresolved {
            instance_offset: fixture.offsets[2],
            field_ordinal: 1,
            reference: 500,
        }]
    );
}

#[test]
fn an_ignored_or_pointer_field_assigns_no_value() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[0, 9, 1]),
        integers(101, &[5]),
        instance(40, 7, 50, 300, &[101, 101, 101]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(
        facts.instances[0].fields,
        [
            AttributeFieldValue::Absent,
            AttributeFieldValue::Absent,
            AttributeFieldValue::Integer(vec![5]),
        ]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_value_family_mismatch_is_unresolved() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        reals(101, &[0.25]),
        instance(40, 7, 50, 300, &[101]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.instances[0].fields, [AttributeFieldValue::Unresolved]);
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::ValueUnresolved {
            instance_offset: fixture.offsets[3],
            field_ordinal: 0,
            reference: 101,
        }]
    );
}

#[test]
fn an_instance_without_a_unique_declaration_keeps_no_class() {
    let fixture = Fixture::new(&[instance(40, 7, 999, 300, &[1])]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.classes.len(), 0);
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(facts.instances[0].class_index, None);
    assert_eq!(facts.instances[0].fields, [AttributeFieldValue::Absent]);
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::ClassUnresolved {
            instance_offset: fixture.offsets[0],
            definition_xmt: 999,
        }]
    );
}

#[test]
fn an_instance_without_a_class_does_not_guess_a_value_family() {
    let fixture = Fixture::new(&[instance(40, 7, 999, 300, &[101])]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.instances[0].fields, [AttributeFieldValue::Unresolved]);
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::ClassUnresolved {
            instance_offset: fixture.offsets[0],
            definition_xmt: 999,
        }]
    );
}

#[test]
fn a_zero_field_instance_is_refused_with_a_fact() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        instance(40, 7, 50, 300, &[]),
    ]);
    assert!(crate::xt::attribute::entity_51_records(&fixture.bytes).is_empty());
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert!(facts.instances.is_empty());
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::InstanceRefused {
            offset: fixture.offsets[2],
            xmt: Some(40),
        }]
    );
}

#[test]
fn a_duplicate_instance_identity_is_refused_with_a_fact() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        integers(101, &[5]),
        instance(40, 7, 50, 300, &[101]),
        instance(40, 8, 50, 300, &[101]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert!(facts.instances.is_empty());
    assert_eq!(facts.unresolved.len(), 2);
    assert!(facts
        .unresolved
        .iter()
        .all(|fact| matches!(fact, AttributeUnresolved::InstanceRefused { .. })));
}

#[test]
fn a_duplicate_declaration_identity_is_refused_with_a_fact() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        definition(50, 60, 8001, [0; 8], 1, &FLAGS_14, &[2]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert!(facts.classes.is_empty());
    assert_eq!(facts.unresolved.len(), 2);
    assert!(facts
        .unresolved
        .iter()
        .all(|fact| matches!(fact, AttributeUnresolved::DefinitionRefused { .. })));
}

#[test]
fn a_definition_without_a_unique_identifier_is_refused_with_a_fact() {
    let fixture = Fixture::new(&[definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1])]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert!(facts.classes.is_empty());
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::DefinitionRefused {
            offset: fixture.offsets[0],
        }]
    );
}

#[test]
fn a_scanned_sixteen_flag_definition_uses_the_instance_value_families() {
    let mut bytes = key(60, "CLASS");
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &[1; 16], &[2]));
    bytes.extend(instance(40, 7, 50, 100, &[101]));
    bytes.extend(scan_value(0x53, 1, 101, &0.25_f64.to_be_bytes()));

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert_eq!(facts.classes.len(), 1);
    let class = &facts.classes[0];
    assert_eq!(class.legal_owner_flags, [true; 16]);
    assert_eq!(class.field_codes, [AttributeField::Real]);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Real(vec![0.25])]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_scanned_definition_followed_by_a_non_attribute_node_is_kept() {
    let mut bytes = key(60, "CLASS");
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[2, 3]));
    bytes.extend([0x00, 0x0c, 0x00, 0x00, 0x00, 0x18, 0x00, 0x01]);

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.classes[0].legal_owner_flags, [true; 14]);
    assert_eq!(
        facts.classes[0].field_codes,
        [AttributeField::Real, AttributeField::Character]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_scanned_declaration_with_contradicting_extents_is_recorded() {
    let mut bytes = key(60, "CLASS");
    let definition_offset = bytes.len();
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &[1; 16], &[2]));
    bytes.extend(instance(40, 7, 50, 100, &[101]));
    bytes.extend(scan_value(0x54, 3, 101, b"tag"));
    bytes.push(0);

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.classes[0].field_codes, [AttributeField::Real]);
    assert_eq!(facts.classes[0].legal_owner_flags, [true; 16]);
    assert_eq!(facts.instances[0].fields, [AttributeFieldValue::Unresolved]);
    assert!(facts
        .unresolved
        .contains(&AttributeUnresolved::OwnerFlagExtentUnresolved {
            offset: definition_offset,
        }));
}

#[test]
fn a_scanned_declaration_without_an_extent_is_recorded() {
    let mut bytes = key(60, "CLASS");
    let definition_offset = bytes.len();
    let mut node = vec![0, 0x50];
    node.extend(0x00ff_ffff_u32.to_be_bytes());
    node.extend(encoded_xmt(50));
    node.extend(encoded_xmt(1));
    node.extend(encoded_xmt(60));
    node.extend(8000u32.to_be_bytes());
    node.extend([0; 8]);
    node.extend(encoded_xmt(1));
    node.extend([0; 16]);
    bytes.extend(node);

    let facts = attribute_facts(&bytes).unwrap();
    assert!(facts.classes.is_empty());
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::OwnerFlagExtentUnresolved {
            offset: definition_offset,
        }]
    );
}

/// A header whose node types declare their schema at first use.
fn embedded_header() -> Vec<u8> {
    let mut bytes = b"PS".to_vec();
    for field in [
        ": TRANSMIT FILE (partition) attributes",
        "SCH_999_999_13006",
    ] {
        bytes.extend(u32::try_from(field.len()).unwrap().to_be_bytes());
        bytes.extend(field.as_bytes());
    }
    bytes.extend(250u16.to_be_bytes());
    bytes.extend(0u32.to_be_bytes());
    bytes
}

/// A first-use node whose schema declaration is `program`.
fn declared(kind: u16, program: &[u8], count: u32, index: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = kind.to_be_bytes().to_vec();
    bytes.extend_from_slice(program);
    bytes.extend(count.to_be_bytes());
    bytes.extend(encoded_xmt(index));
    bytes.extend_from_slice(payload);
    bytes
}

/// A non-pointer descriptor of `n_elements` elements of `data_type`.
fn descriptor(name: &str, n_elements: u16, data_type: u8) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(name.len()).unwrap()];
    bytes.extend(name.as_bytes());
    bytes.extend(0u16.to_be_bytes());
    bytes.extend((n_elements + 1).to_be_bytes());
    bytes.extend([1, data_type]);
    if n_elements == 1 {
        bytes.push(1);
    }
    bytes
}

#[test]
fn a_terminated_declaration_keeps_a_seventeen_flag_extent_and_its_names() {
    let mut program = vec![7, b'C', b'C', b'C', b'C', b'C', b'D', b'I'];
    program.extend(descriptor("legal_owners", 17, b'l'));
    program.push(b'C');
    program.push(b'Z');
    let mut fixed = encoded_xmt(1);
    fixed.extend(encoded_xmt(60));
    fixed.extend(9u32.to_be_bytes());
    fixed.extend([0; 8]);
    fixed.extend(encoded_xmt(70));
    fixed.extend([1; 17]);
    fixed.extend([3, 10]);
    let mut names = encoded_xmt(101);
    names.extend(encoded_xmt(102));
    let mut units = Vec::new();
    for unit in [u16::from(b'N'), u16::from(b'X')] {
        units.extend(unit.to_be_bytes());
    }

    let mut bytes = embedded_header();
    bytes.extend(declared(79, &[255], 4, 60, b"NAME"));
    bytes.extend(declared(80, &program, 2, 50, &fixed));
    bytes.extend(declared(99, &[255], 2, 70, &names));
    bytes.extend(declared(84, &[255], 3, 101, b"row"));
    bytes.extend(declared(98, &[255], 2, 102, &units));
    bytes.extend(END);

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Terminated);
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.classes[0].name, "NAME");
    assert_eq!(facts.classes[0].legal_owner_flags, [true; 17]);
    assert_eq!(
        facts.classes[0].field_codes,
        [AttributeField::Character, AttributeField::Unicode]
    );
    assert_eq!(
        facts.classes[0].field_names,
        Some(vec!["row".to_owned(), "NX".to_owned()])
    );
    assert!(facts.unresolved.is_empty());
}
