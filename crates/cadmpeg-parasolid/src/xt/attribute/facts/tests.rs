// SPDX-License-Identifier: Apache-2.0

use crate::test_support::emitted_records::field_descriptor;
use crate::test_support::encoded_xmt;
use crate::test_support::transmit::{counted_node, declared_node, transmit_header_of};
use crate::xt::attribute::{
    attribute_facts, AttributeAction, AttributeFactsPath, AttributeField, AttributeFieldName,
    AttributeFieldNames, AttributeFieldValue, AttributeUnresolved,
};

const END: [u8; 4] = [0, 1, 0, 1];
const FLAGS_14: [u8; 14] = [1; 14];

fn header() -> Vec<u8> {
    transmit_header_of(
        b": TRANSMIT FILE (partition) attributes",
        b"SCH_999_13006",
        None,
    )
}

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

/// The encoded form of each index.
fn references(values: &[u32]) -> Vec<u8> {
    values.iter().copied().flat_map(encoded_xmt).collect()
}

/// A type-79 identifier node.
fn key(index: u32, name: &str) -> Vec<u8> {
    counted_node(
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
    counted_node(80, u32::try_from(field_codes.len()).unwrap(), index, &fixed)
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
    counted_node(81, u32::try_from(fields.len()).unwrap(), index, &fixed)
}

fn field_name_list(index: u32, names: &[u32]) -> Vec<u8> {
    let mut payload = Vec::new();
    for name in names {
        payload.extend(encoded_xmt(*name));
    }
    counted_node(99, u32::try_from(names.len()).unwrap(), index, &payload)
}

/// A type-82 integer value node.
fn integers(index: u32, values: &[u32]) -> Vec<u8> {
    let mut payload = Vec::new();
    for value in values {
        payload.extend(value.to_be_bytes());
    }
    counted_node(82, u32::try_from(values.len()).unwrap(), index, &payload)
}

/// A type-83 real value node.
fn reals(index: u32, values: &[f64]) -> Vec<u8> {
    let mut payload = Vec::new();
    for value in values {
        payload.extend(value.to_be_bytes());
    }
    counted_node(83, u32::try_from(values.len()).unwrap(), index, &payload)
}

/// A type-84 character value node.
fn characters(index: u32, text: &str) -> Vec<u8> {
    counted_node(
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
    counted_node(98, u32::try_from(units.len()).unwrap(), index, &payload)
}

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
        Some(AttributeFieldNames {
            offset: fixture.offsets[2],
            names: vec![
                AttributeFieldName {
                    value_offset: fixture.offsets[3],
                    text: "name".to_owned(),
                },
                AttributeFieldName {
                    value_offset: fixture.offsets[4],
                    text: "NX".to_owned(),
                },
            ],
        })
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
    bytes.extend(counted_node(0x52, 2, 101, &integer_payload));
    bytes.extend(counted_node(0x53, 1, 102, &0.25_f64.to_be_bytes()));
    bytes.extend(counted_node(0x54, 5, 103, b"label"));
    bytes.extend(counted_node(0x55, 2, 104, &vector_payload()));
    bytes.extend(counted_node(0x56, 2, 105, &vector_payload()));
    bytes.extend(counted_node(0x59, 2, 106, &vector_payload()));
    bytes.extend(counted_node(0x57, 2, 107, &vector_payload()));
    bytes.extend(counted_node(0x58, 2, 108, &references(&[17, 40_000])));
    bytes.extend(counted_node(0x62, 1, 109, &0x03bc_u16.to_be_bytes()));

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
            AttributeFieldValue::Tag(vec![17, 40_000]),
            AttributeFieldValue::Unicode("\u{3bc}".to_owned()),
        ]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_tag_lane_in_a_node_sequence_keeps_each_index_it_states() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[8, 1]),
        counted_node(0x58, 4, 101, &references(&[60, 1, 40_000, 900])),
        integers(102, &[5]),
        instance(40, 7, 50, 300, &[101, 102]),
    ]);
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Terminated);
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [
            AttributeFieldValue::Tag(vec![60, 1, 40_000, 900]),
            AttributeFieldValue::Integer(vec![5]),
        ]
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
fn a_zero_field_instance_of_a_class_with_fields_is_refused_with_a_fact() {
    let fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        instance(40, 7, 50, 300, &[]),
    ]);
    let records = crate::xt::attribute::entity_51_records(&fixture.bytes);
    assert!(records[0].trailing_references.values().is_empty());
    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert!(facts.instances.is_empty());
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::InstanceRefused {
            offset: fixture.offsets[2],
            xmt: 40,
        }]
    );
}

#[test]
fn equal_copies_of_one_attribute_record_stay_one_record() {
    let class = [
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
    ];
    let mut repeated_instance = class.to_vec();
    repeated_instance.extend([
        integers(101, &[5]),
        instance(40, 7, 50, 300, &[101]),
        instance(40, 7, 50, 300, &[101]),
    ]);
    let mut repeated_definition = class.to_vec();
    repeated_definition.push(definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]));
    repeated_definition.extend([integers(101, &[5]), instance(40, 7, 50, 300, &[101])]);
    let mut repeated_identifier = vec![key(60, "CLASS")];
    repeated_identifier.extend(class.clone());
    repeated_identifier.extend([integers(101, &[5]), instance(40, 7, 50, 300, &[101])]);
    let names = field_name_list(70, &[102, 103]);
    let framed_names = {
        let mut bytes = header();
        bytes.extend(names.clone());
        bytes.extend(names);
        bytes.extend(END);
        crate::xt::attribute::field_names_records(&bytes)
            .len()
            .to_string()
    };
    let got = [
        record_shape(&stream_of(&repeated_instance, true)),
        record_shape(&stream_of(&repeated_instance, false)),
        record_shape(&stream_of(&repeated_definition, true)),
        record_shape(&stream_of(&repeated_definition, false)),
        record_shape(&stream_of(&repeated_identifier, true)),
        record_shape(&stream_of(&repeated_identifier, false)),
        format!("field-name lists {framed_names}"),
    ];
    assert_eq!(
        got,
        [
            "terminated classes 1 instances 1 unresolved 0".to_owned(),
            "scanned classes 1 instances 1 unresolved 0".to_owned(),
            "terminated classes 1 instances 1 unresolved 0".to_owned(),
            "scanned classes 1 instances 1 unresolved 0".to_owned(),
            "terminated classes 1 instances 1 unresolved 0".to_owned(),
            "scanned classes 1 instances 1 unresolved 0".to_owned(),
            "field-name lists 1".to_owned(),
        ],
        "equal fields are one record (parasolid.md §7)"
    );
}

fn stream_of(nodes: &[Vec<u8>], terminated: bool) -> Vec<u8> {
    let mut bytes = header();
    for node in nodes {
        bytes.extend(node);
    }
    if terminated {
        bytes.extend(END);
    }
    bytes
}

fn record_shape(bytes: &[u8]) -> String {
    let facts = attribute_facts(bytes).unwrap();
    let path = match facts.path {
        AttributeFactsPath::Terminated => "terminated",
        AttributeFactsPath::Scanned => "scanned",
    };
    format!(
        "{path} classes {} instances {} unresolved {}",
        facts.classes.len(),
        facts.instances.len(),
        facts.unresolved.len()
    )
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
            xmt: 50,
        }]
    );
}

/// Scanned declarations with one unreadable field each: a null type id, an
/// action code outside its domain, and a field-name reference whose remainder
/// word -32768 has no magnitude (`parasolid.md` §1).
fn declarations_with_an_unreadable_field() -> [Vec<u8>; 3] {
    let mut names = definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]);
    let field_names = 24;
    names.splice(field_names..field_names + 2, [0x80, 0x00, 0, 1]);
    [
        definition(50, 60, 0, [0; 8], 1, &FLAGS_14, &[1]),
        definition(50, 60, 8000, [7, 0, 0, 0, 0, 0, 0, 0], 1, &FLAGS_14, &[1]),
        names,
    ]
}

#[test]
fn a_scanned_declaration_with_an_unreadable_field_is_refused_with_a_fact() {
    for declaration in declarations_with_an_unreadable_field() {
        let mut bytes = key(60, "CLASS");
        let offset = bytes.len();
        bytes.extend(declaration);

        let facts = attribute_facts(&bytes).unwrap();
        assert_eq!(facts.path, AttributeFactsPath::Scanned);
        assert!(facts.classes.is_empty());
        assert_eq!(
            facts.unresolved,
            [AttributeUnresolved::DefinitionRefused { offset, xmt: 50 }]
        );
        assert!(facts.refused_definitions().eq([50]));
    }
}

#[test]
fn a_scanned_tag_value_without_a_known_identifier_states_no_declaration() {
    for declaration in declarations_with_an_unreadable_field() {
        let mut bytes = key(61, "CLASS");
        bytes.extend(declaration);

        let facts = attribute_facts(&bytes).unwrap();
        assert!(facts.classes.is_empty());
        assert!(facts.unresolved.is_empty());
    }
}

#[test]
fn a_scanned_sixteen_flag_definition_uses_the_instance_value_families() {
    let mut bytes = key(60, "CLASS");
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &[1; 16], &[2]));
    bytes.extend(instance(40, 7, 50, 100, &[101]));
    bytes.extend(counted_node(0x53, 1, 101, &0.25_f64.to_be_bytes()));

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
fn a_scanned_declaration_with_contradicting_extents_is_recorded() {
    let mut bytes = key(60, "CLASS");
    let definition_offset = bytes.len();
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &[1; 16], &[2]));
    bytes.extend(instance(40, 7, 50, 100, &[101]));
    bytes.extend(counted_node(0x54, 3, 101, b"tag"));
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
            xmt: 50,
        }));
}

#[test]
fn scanned_copies_of_one_record_are_one_record() {
    let mut bytes = Vec::new();
    for _ in 0..2 {
        bytes.extend(key(60, "CLASS"));
        bytes.extend(definition(50, 60, 8000, [0; 8], 1, &[1; 16], &[1]));
        bytes.extend(instance(40, 7, 50, 100, &[101]));
        bytes.extend(integers(101, &[5]));
    }

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Integer(vec![5])]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_scanned_value_identity_that_states_two_values_is_unresolved() {
    let mut bytes = key(60, "CLASS");
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &[1; 16], &[1]));
    let instance_offset = bytes.len();
    bytes.extend(instance(40, 7, 50, 100, &[101]));
    bytes.extend(integers(101, &[5]));
    bytes.extend(integers(101, &[6]));

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.instances[0].fields, [AttributeFieldValue::Unresolved]);
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::ValueUnresolved {
            instance_offset,
            field_ordinal: 0,
            reference: 101,
        }]
    );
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
            xmt: 50,
        }]
    );
}

fn embedded_header() -> Vec<u8> {
    transmit_header_of(
        b": TRANSMIT FILE (partition) attributes",
        b"SCH_999_999_13006",
        Some(250),
    )
}

#[test]
fn a_terminated_declaration_keeps_a_seventeen_flag_extent_and_its_names() {
    let mut program = vec![7, b'C', b'C', b'C', b'C', b'C', b'D', b'I'];
    program.extend(field_descriptor("legal_owners", 17, b'l'));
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
    bytes.extend(declared_node(79, &[255], 4, 60, b"NAME"));
    bytes.extend(declared_node(80, &program, 2, 50, &fixed));
    bytes.extend(declared_node(99, &[255], 2, 70, &names));
    bytes.extend(declared_node(84, &[255], 3, 101, b"row"));
    bytes.extend(declared_node(98, &[255], 2, 102, &units));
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
    let names = facts.classes[0].field_names.as_ref().unwrap();
    assert_eq!(
        names
            .names
            .iter()
            .map(|name| name.text.as_str())
            .collect::<Vec<_>>(),
        ["row", "NX"]
    );
    assert!(facts.unresolved.is_empty());
}

#[test]
fn a_string_field_name_resolves_when_an_integer_value_shares_its_identity() {
    let bytes = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 1, [0; 8], 70, &FLAGS_14, &[1]),
        field_name_list(70, &[101]),
        counted_node(84, 4, 101, b"size"),
        integers(101, &[42]),
    ])
    .bytes;

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.classes.len(), 1);
    let names = facts.classes[0]
        .field_names
        .as_ref()
        .expect("field names should resolve from the unique string value");
    assert_eq!(names.names[0].text, "size");
}

#[test]
fn a_scanned_declaration_with_a_damaged_next_pointer_is_refused() {
    let mut bytes = key(60, "CLASS");
    let offset = bytes.len();
    let mut decl = definition(50, 60, 1, [0; 8], 1, &FLAGS_14, &[1]);
    // Replace compact next pointer (encoded_xmt(1) = [0, 1], 2 bytes) with a
    // 4-byte extended index whose quotient is zero: [0x80, 0x01, 0x00, 0x00].
    // node header: tag(2) + count(4) + xmt(2) = 8 bytes.
    decl.splice(8..10, [0x80, 0x01, 0x00, 0x00]);
    bytes.extend(decl);

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert!(facts.classes.is_empty());
    assert_eq!(
        facts.unresolved,
        [AttributeUnresolved::DefinitionRefused { offset, xmt: 50 }]
    );
}

#[test]
fn non_utf8_char_values_resolve_with_replacement_and_record_offset() {
    let mut bytes = key(60, "CLASS");
    bytes.extend(definition(50, 60, 1, [0; 8], 1, &FLAGS_14, &[3]));
    let raw_offset = bytes.len();
    bytes.extend_from_slice(&[0x00, 0x54]);
    bytes.extend_from_slice(&3u32.to_be_bytes());
    bytes.extend_from_slice(&70u16.to_be_bytes());
    bytes.extend_from_slice(b"A\xf6B\0");
    bytes.extend(instance(80, 1, 50, 7, &[70]));

    let facts = attribute_facts(&bytes).unwrap();
    assert!(facts.unresolved.is_empty());
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Text("A\u{fffd}B".to_owned())]
    );
    assert_eq!(facts.non_utf8_string_offsets(), [raw_offset]);
}

#[test]
fn valid_utf8_non_ascii_char_values_resolve_without_replacement_offset() {
    let mut bytes = key(60, "CLASS");
    bytes.extend(definition(50, 60, 1, [0; 8], 1, &FLAGS_14, &[3]));
    let value = "L\u{00f6}t".as_bytes();
    bytes.extend_from_slice(&[0x00, 0x54]);
    bytes.extend_from_slice(&(u32::try_from(value.len()).unwrap()).to_be_bytes());
    bytes.extend_from_slice(&70u16.to_be_bytes());
    bytes.extend_from_slice(value);
    bytes.push(0);
    bytes.extend(instance(80, 1, 50, 7, &[70]));

    let facts = attribute_facts(&bytes).unwrap();
    assert!(facts.unresolved.is_empty());
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Text("L\u{00f6}t".to_owned())]
    );
    assert!(facts.non_utf8_string_offsets().is_empty());
}

#[test]
fn unterminated_transmit_keeps_complete_attribute_and_topology_nodes() {
    let mut fixture = Fixture::new(&[
        key(60, "CLASS"),
        definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]),
        instance(40, 7, 50, 300, &[101]),
        integers(101, &[5]),
    ]);
    // Replace the 4-byte terminator with a truncated trailing node header.
    fixture.bytes.truncate(fixture.bytes.len() - END.len());
    fixture.bytes.extend_from_slice(&[0, 29]);

    let sequence = crate::xt::emitted::topology::nodes::sequence(&fixture.bytes)
        .expect("complete nodes before the stop stay readable");
    assert!(!sequence.is_terminated());
    assert!(!sequence.records().is_empty());

    let facts = attribute_facts(&fixture.bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Integer(vec![5])]
    );
}

#[test]
fn unterminated_stream_keeps_framed_nodes_and_scans_behind_stop() {
    let mut bytes = header();
    bytes.extend(key(60, "CLASS"));
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]));
    // Insert an unknown node type so PrimaryRecords::read stops before the instance.
    bytes.extend_from_slice(&[0x00, 0xfb, 0x00, 0x00]);
    bytes.extend(instance(40, 7, 50, 300, &[101]));
    bytes.extend(integers(101, &[5]));

    let sequence = crate::xt::emitted::topology::nodes::sequence(&bytes)
        .expect("framed nodes before the unknown node stay readable");
    assert!(sequence.stop_offset().is_some());

    let facts = attribute_facts(&bytes).unwrap();
    assert_eq!(facts.path, AttributeFactsPath::Scanned);
    assert_eq!(facts.classes.len(), 1);
    assert_eq!(facts.instances.len(), 1);
    assert_eq!(
        facts.instances[0].fields,
        [AttributeFieldValue::Integer(vec![5])]
    );
}

#[test]
fn early_stop_reports_refused_type_81_header_behind_stop() {
    let mut bytes = header();
    bytes.extend(key(60, "CLASS"));
    bytes.extend(definition(50, 60, 8000, [0; 8], 1, &FLAGS_14, &[1]));
    bytes.extend_from_slice(&[0x00, 0xfb, 0x00, 0x00]);
    let bad_offset = bytes.len();
    // Truncated type-81 header: valid tag, count, identity, sequence, and definition,
    // missing the reference lane so entity_51_frame refuses it.
    bytes.extend_from_slice(&[0x00, 0x51, 0x00, 0x00, 0x00, 0x01]);
    bytes.extend(encoded_xmt(77));
    bytes.extend_from_slice(&1_u32.to_be_bytes());
    bytes.extend(encoded_xmt(50));

    let facts = attribute_facts(&bytes).unwrap();
    assert!(
        facts
            .unresolved
            .contains(&AttributeUnresolved::InstanceRefused {
                offset: bad_offset,
                xmt: 77,
            }),
        "unresolved: {:?}",
        facts.unresolved
    );
}

#[test]
fn a_record_behind_the_stop_does_not_revive_an_identity_that_the_nodes_contradict() {
    let mut bytes = header();
    bytes.extend(instance(40, 7, 50, 300, &[101]));
    bytes.extend(instance(40, 8, 50, 300, &[101]));
    bytes.extend(field_name_list(70, &[102]));
    bytes.extend(field_name_list(70, &[103]));
    bytes.extend_from_slice(&[0x00, 0xfb, 0x00, 0x00]);
    bytes.extend(instance(40, 7, 50, 300, &[101]));
    bytes.extend(field_name_list(70, &[102]));

    let primary = crate::records::PrimaryRecords::read(&bytes)
        .unwrap()
        .expect("framed nodes before stop");
    assert!(primary.stop_offset().is_some());

    let entities = crate::xt::attribute::readers::entity_51_records_in(&bytes, Some(&primary));
    assert!(entities.is_empty(), "entities: {entities:?}");
    let names = crate::xt::attribute::readers::field_names_records_in(&bytes, Some(&primary));
    assert!(names.is_empty(), "names: {names:?}");
    assert!(attribute_facts(&bytes).unwrap().instances.is_empty());
}

#[test]
fn early_stop_readers_find_records_behind_stop() {
    let mut bytes = header();
    bytes.extend(key(60, "CLASS"));
    bytes.extend(definition(50, 60, 8000, [0; 8], 70, &FLAGS_14, &[1]));
    bytes.extend_from_slice(&[0x00, 0xfb, 0x00, 0x00]);
    bytes.extend(field_name_list(70, &[102]));
    bytes.extend(characters(102, "val"));
    bytes.extend(instance(40, 7, 50, 300, &[101]));
    bytes.extend(integers(101, &[5]));

    let primary = crate::records::PrimaryRecords::read(&bytes)
        .unwrap()
        .expect("framed nodes before stop");
    assert!(primary.stop_offset().is_some());

    let entities = crate::xt::attribute::readers::entity_51_records_in(&bytes, Some(&primary));
    assert!(entities.iter().any(|record| u32::from(record.xmt) == 40));

    let xmts = crate::xt::attribute::readers::referenced_value_xmts(&bytes, Some(&primary));
    assert!(xmts.contains(&101) && xmts.contains(&102), "xmts: {xmts:?}");

    let values =
        crate::xt::attribute::readers::referenced_value_records_in(&bytes, Some(&primary)).unwrap();
    assert!(values.integers.iter().any(|r| u32::from(r.xmt) == 101));
    assert!(values.strings.iter().any(|r| u32::from(r.xmt) == 102));
}
