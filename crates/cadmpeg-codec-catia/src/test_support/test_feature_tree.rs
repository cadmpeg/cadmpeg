// SPDX-License-Identifier: Apache-2.0
//! Synthetic object graphs of compact feature-tree records: a part root, its
//! sets, and their features.

use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, inline_object_graph_record,
    object_graph_from_records, object_graph_record, value_block_stream,
};
use crate::test_support::test_product::linked_identity;

/// Zero-based catalog ordinals, so each compact tag is `ordinal + 0x34`.
pub(crate) const CATALOG: [&str; 15] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "MechanicalPart",
    "Part1",
    "_FtrList",
    "CurrentFeature",
    "ShowNoShowStamp",
    "MainTool",
    "MechanicalTool",
    "HybridBody",
    "Pad",
    "GSMPlane",
    "_ReferencePlanes",
];
pub(crate) const MECHANICAL_PART: u8 = 0x38;
pub(crate) const FTR_LIST: u8 = 0x3a;
pub(crate) const CURRENT_FEATURE: u8 = 0x3b;
pub(crate) const MAIN_TOOL: u8 = 0x3d;
pub(crate) const MECHANICAL_TOOL: u8 = 0x3e;
pub(crate) const HYBRID_BODY: u8 = 0x3f;
pub(crate) const PAD: u8 = 0x40;
pub(crate) const GSM_PLANE: u8 = 0x41;
pub(crate) const REFERENCE_PLANES: u8 = 0x42;
pub(crate) const SKETCH: u8 = 0x43;

pub(crate) fn escaped(value: u32) -> Vec<u8> {
    let mut bytes = vec![0x80];
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes
}

pub(crate) fn stream(records: &[(u32, Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    stream_with_catalog(records, &CATALOG)
}

pub(crate) fn stream_with_sketches(records: &[(u32, Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut catalog = CATALOG.to_vec();
    catalog.push("PRTSketch");
    stream_with_catalog(records, &catalog)
}

pub(crate) struct ValuedEntity {
    pub(crate) entity_id: u32,
    pub(crate) prefix: Vec<u8>,
    pub(crate) payload: Vec<u8>,
    pub(crate) value: Vec<u8>,
    pub(crate) suffix: Vec<u8>,
}

pub(crate) fn stream_with_catalog(
    records: &[(u32, Vec<u8>, Vec<u8>)],
    catalog: &[&str],
) -> Vec<u8> {
    stream_with_catalog_values(
        &records
            .iter()
            .map(|(entity_id, prefix, payload)| ValuedEntity {
                entity_id: *entity_id,
                prefix: prefix.clone(),
                payload: payload.clone(),
                value: Vec::new(),
                suffix: Vec::new(),
            })
            .collect::<Vec<_>>(),
        catalog,
    )
}

pub(crate) fn stream_with_catalog_values(records: &[ValuedEntity], catalog: &[&str]) -> Vec<u8> {
    let heads = records
        .iter()
        .map(|_| vec![0x12, 0x85, 0x83])
        .collect::<Vec<_>>();
    stream_with_catalog_values_and_heads(records, &heads, catalog)
}

pub(crate) fn stream_with_catalog_values_and_heads(
    records: &[ValuedEntity],
    heads: &[Vec<u8>],
    catalog: &[&str],
) -> Vec<u8> {
    let mut bytes = graph_stream(records, heads);
    bytes.extend(catalog_stream(catalog));
    bytes
}

pub(crate) fn stream_with_value_block(
    records: &[ValuedEntity],
    groups: &[u8],
    catalog: &[&str],
) -> Vec<u8> {
    let heads = vec![vec![0x12, 0x85, 0x83]; records.len()];
    stream_with_value_block_and_heads(records, &heads, groups, catalog)
}

pub(crate) fn stream_with_value_block_and_heads(
    records: &[ValuedEntity],
    heads: &[Vec<u8>],
    groups: &[u8],
    catalog: &[&str],
) -> Vec<u8> {
    let mut bytes = graph_stream(records, heads);
    bytes.extend(value_block_stream(groups));
    bytes.extend(catalog_stream(catalog));
    bytes
}

fn graph_stream(records: &[ValuedEntity], heads: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for record in records {
        let start = bytes.len();
        bytes.extend(entity_table_record_with_definition_and_value(
            record.entity_id,
            &record.prefix,
            &record.value,
        ));
        bytes.extend_from_slice(&record.suffix);
        if !record.suffix.is_empty() {
            bytes[start + 6] = 0x02;
        }
        let length = u32::try_from(bytes.len() - start).expect("generated 7C05 length");
        bytes[start + 2..start + 6].copy_from_slice(&length.to_le_bytes());
    }
    bytes.push(0xde);
    let objects = records
        .iter()
        .zip(heads)
        .map(|(record, head)| object_graph_record(head, &record.payload))
        .collect::<Vec<_>>();
    bytes.extend(object_graph_from_records(&objects));
    bytes
}

pub(crate) fn compact(flags: u8, tag: u8) -> Vec<u8> {
    vec![0x00, flags, tag, tag]
}

pub(crate) fn wide(flags: u8, ordinal: u32) -> Vec<u8> {
    let mut prefix = vec![0x00, flags, 0x32];
    prefix.extend_from_slice(&ordinal.to_le_bytes());
    prefix.push(0x32);
    prefix.extend_from_slice(&ordinal.to_le_bytes());
    prefix
}

pub(crate) fn part() -> Vec<(u32, Vec<u8>, Vec<u8>)> {
    let mut root = vec![FTR_LIST, 0x84, 0x81, 0x85];
    root.extend(escaped(0x1000));
    root.push(0x84);
    root.extend(escaped(0x1001));
    root.extend([0x88, 0xd1, 0x7f, CURRENT_FEATURE, 0x86, MAIN_TOOL, 0x84]);
    root.extend([REFERENCE_PLANES, 0x82, 0x81, 0x85, 0x81, 0xfe]);
    let mut body = vec![FTR_LIST, 0x83, 0x81, 0x86];
    body.extend(escaped(0x2000));
    body.push(0x87);
    body.extend(escaped(0x2001));
    body.push(0xfe);
    vec![
        (2, vec![0x00, 0x00, MECHANICAL_PART, 0x39], root),
        (3, compact(0x08, HYBRID_BODY), body),
        (4, compact(0x0c, GSM_PLANE), vec![0xfe]),
        (5, compact(0x08, PAD), vec![0xfe]),
        (6, wide(0x08, 13), vec![0xfe]),
        (7, compact(0x08, MECHANICAL_TOOL), vec![0xfe]),
    ]
}

pub(crate) const ANNOTATION_SET: u8 = 0x43;

pub(crate) fn part_with_inline_member(body: &[u8]) -> Vec<u8> {
    let mut records = part();
    let root = &mut records[0].2;
    root[1] += 1;
    let listed = root
        .iter()
        .position(|byte| *byte == CURRENT_FEATURE)
        .expect("the field after the list");
    root.splice(listed..listed, [0x89].into_iter().chain(escaped(0x1002)));
    let mut bytes = Vec::new();
    let mut objects = Vec::new();
    for (entity_id, prefix, payload) in &records {
        bytes.extend(entity_table_record_with_definition_and_value(
            *entity_id,
            prefix,
            &[],
        ));
        objects.push(object_graph_record(&[0x12, 0x85, 0x83], payload));
    }
    bytes.extend([0x7c, 0x05]);
    let length = u32::try_from(6 + body.len()).expect("generated 7C05 length");
    bytes.extend(length.to_le_bytes());
    bytes.extend(body);
    bytes.push(0xde);
    objects.push(inline_object_graph_record(&[
        0x10,
        0xfe,
        0x83,
        0x82,
        ANNOTATION_SET,
        ANNOTATION_SET,
        0x81,
        0x81,
        0x06,
    ]));
    bytes.extend(object_graph_from_records(&objects));
    let mut catalog = CATALOG.to_vec();
    catalog.push("CATTPSSet");
    bytes.extend(catalog_stream(&catalog));
    bytes
}

#[derive(Clone, Copy)]
pub(crate) enum Stored {
    Real(f64),
    Integer(u8),
    Boolean(bool),
    Text(&'static str),
}

#[derive(Clone)]
pub(crate) enum Property {
    Integer(u8),
    MinusOne,
    Integers(Vec<u8>),
    SignedIntegers(Vec<i32>),
    Reals(Vec<f64>),
    Octets(Vec<u8>),
    Text(&'static str),
    Texts(Vec<&'static str>),
    NoFields,
}

#[derive(Clone)]
pub(crate) struct NamedEntity {
    pub(crate) entity_id: u8,
    pub(crate) owner: u8,
    pub(crate) flags: u8,
    pub(crate) class: &'static str,
    pub(crate) second: &'static str,
    pub(crate) fields: Vec<(&'static str, Named)>,
    pub(crate) properties: Vec<(&'static str, Property)>,
    pub(crate) stored: Option<Stored>,
    pub(crate) copy_of: Option<u8>,
}

#[derive(Clone)]
pub(crate) enum Named {
    One(u8),
    List(Vec<u8>),
    Roster(Vec<u8>),
    Member(u8, u32),
    FieldOf(u8, &'static str),
    /// The persistent identity of an entity of another document.
    Linked(u32),
}

impl NamedEntity {
    pub(crate) fn new(entity_id: u8, class: &'static str) -> Self {
        Self {
            entity_id,
            owner: 2,
            flags: 0x08,
            class,
            second: class,
            fields: Vec::new(),
            properties: Vec::new(),
            stored: None,
            copy_of: None,
        }
    }

    pub(crate) fn named(mut self, second: &'static str) -> Self {
        self.second = second;
        self
    }

    pub(crate) fn owned_by(mut self, owner: u8) -> Self {
        self.owner = owner;
        self
    }

    pub(crate) fn flags(mut self, flags: u8) -> Self {
        self.flags = flags;
        self
    }

    pub(crate) fn one(mut self, field: &'static str, entity_id: u8) -> Self {
        self.fields.push((field, Named::One(entity_id)));
        self
    }

    pub(crate) fn list(mut self, field: &'static str, entities: &[u8]) -> Self {
        self.fields.push((field, Named::List(entities.to_vec())));
        self
    }

    pub(crate) fn member(mut self, field: &'static str, member: u8, identity: u32) -> Self {
        self.fields.push((field, Named::Member(member, identity)));
        self
    }

    pub(crate) fn field_of(mut self, field: &'static str, entity_id: u8, of: &'static str) -> Self {
        self.fields.push((field, Named::FieldOf(entity_id, of)));
        self
    }

    pub(crate) fn linked(mut self, field: &'static str, entity_id: u32) -> Self {
        self.fields.push((field, Named::Linked(entity_id)));
        self
    }

    pub(crate) fn roster(mut self, field: &'static str, entities: &[u8]) -> Self {
        self.fields.push((field, Named::Roster(entities.to_vec())));
        self
    }

    pub(crate) fn property(mut self, name: &'static str, value: Property) -> Self {
        self.properties.push((name, value));
        self
    }

    pub(crate) fn stores(mut self, stored: Stored) -> Self {
        self.stored = Some(stored);
        self
    }

    pub(crate) fn copy_of(mut self, seed: u8) -> Self {
        self.copy_of = Some(seed);
        self
    }
}

#[derive(Default)]
struct Names(Vec<&'static str>);

impl Names {
    fn token(&mut self, name: &'static str) -> u8 {
        let ordinal = self
            .0
            .iter()
            .position(|entry| *entry == name)
            .unwrap_or_else(|| {
                self.0.push(name);
                self.0.len() - 1
            });
        let token = 0x34 + u8::try_from(ordinal).expect("catalog ordinal");
        assert!(token < 0x80, "a fixture names at most 76 entries");
        token
    }
}

pub(crate) fn named_stream(records: &[NamedEntity]) -> Vec<u8> {
    named_stream_after(&CATALOG[..4], records)
}

pub(crate) fn early_named_stream(records: &[NamedEntity]) -> Vec<u8> {
    named_stream_after(&CATALOG[1..4], records)
}

fn named_stream_after(opening: &[&'static str], records: &[NamedEntity]) -> Vec<u8> {
    let mut names = Names(opening.to_vec());
    let empty = names.token("");
    let mut heads = Vec::new();
    let mut entities = Vec::new();
    let mut records = records.iter().collect::<Vec<_>>();
    records.sort_by_key(|record| record.entity_id);
    for record in records {
        let mut payload = Vec::new();
        for (field, value) in &record.fields {
            payload.push(names.token(field));
            match value {
                Named::One(entity_id) => payload.push(0x81 + entity_id),
                Named::List(members) => {
                    payload.push(0x81 + u8::try_from(members.len()).expect("member count"));
                    payload.push(0x81);
                    for member in members {
                        payload.push(0x81 + member);
                        payload.extend(escaped(0x1000 + u32::from(*member)));
                    }
                }
                Named::Member(member, identity) => {
                    payload.extend([0x82, 0x81, 0x81 + member]);
                    payload.extend(escaped(*identity));
                }
                Named::FieldOf(entity_id, of) => {
                    payload.extend([0xfd, 0x81 + entity_id, names.token(of)]);
                }
                Named::Linked(entity_id) => {
                    payload.extend(linked_identity([7; 16], *entity_id, 0));
                }
                Named::Roster(members) => {
                    payload.push(0x81 + u8::try_from(members.len()).expect("member count"));
                    for member in members {
                        payload.extend([0x81, 0x81 + member]);
                    }
                    payload.push(0x81);
                }
            }
        }
        payload.push(0xfe);
        let mut value = Vec::new();
        for (name, property) in &record.properties {
            value.extend([names.token(name), 0x81, 0xe8]);
            match property {
                Property::Integer(stored) => value.extend([0x00, 0x1c, empty, 0x81 + stored]),
                Property::MinusOne => {
                    value.extend([0x00, 0x1c, empty]);
                    value.extend(escaped(u32::MAX));
                }
                Property::Integers(stored) => {
                    let count = 0x81 + u8::try_from(stored.len()).expect("integer count");
                    value.extend([0x20, 0x1c, empty, count, 0x81]);
                    value.extend(stored.iter().map(|integer| 0x81 + integer));
                }
                Property::SignedIntegers(stored) => {
                    let count = 0x81 + u8::try_from(stored.len()).expect("integer count");
                    value.extend([0x20, 0x1c, empty, count, 0x81]);
                    for &integer in stored {
                        value.extend(escaped(integer.cast_unsigned()));
                    }
                }
                Property::Reals(stored) => {
                    let count = 0x81 + u8::try_from(stored.len()).expect("real count");
                    value.extend([0xe4, 0x07, empty, count, 0x81]);
                    for real in stored {
                        value.push(0xe6);
                        value.extend(real.to_le_bytes());
                    }
                }
                Property::Text(stored) => {
                    value.extend([0x00, 0x12, empty, names.token(stored)]);
                }
                Property::Texts(stored) => {
                    let count = 0x81 + u8::try_from(stored.len()).expect("text count");
                    value.extend([0x20, 0x12, empty, count, 0x81]);
                    value.extend(stored.iter().map(|text| names.token(text)));
                }
                Property::NoFields => value.extend([0xe0, 0x17, 0x08, empty]),
                Property::Octets(stored) => {
                    let count = 0x81 + u8::try_from(stored.len()).expect("octet count");
                    value.extend([0x20, 0x0a, empty, count, 0x81]);
                    value.extend(stored);
                }
            }
            value.push(0xfe);
        }
        if value.is_empty() {
            value.push(0xfe);
        }
        let class = names.token(record.class);
        let suffix = match record.stored {
            None => Vec::new(),
            Some(Stored::Real(real)) => {
                let mut suffix = vec![0x84, 0x96, 0x82, class, 0xe6];
                suffix.extend(real.to_le_bytes());
                suffix.extend([0x81, 0xdb]);
                suffix
            }
            Some(Stored::Integer(integer)) => {
                vec![0x84, 0x9d, 0x82, class, 0x81 + integer, 0x81, 0xdb]
            }
            Some(Stored::Boolean(value)) => {
                let token = if value { 0x83 } else { 0x82 };
                vec![0x84, 0x92, 0x82, class, token, 0x81, 0xdb]
            }
            Some(Stored::Text(text)) => {
                vec![0x84, 0x93, 0x82, class, names.token(text), 0x81, 0xdb]
            }
        };
        entities.push(ValuedEntity {
            entity_id: u32::from(record.entity_id),
            prefix: vec![0x00, record.flags, class, names.token(record.second)],
            payload,
            value,
            suffix,
        });
        heads.push(match record.copy_of {
            Some(seed) => vec![0x14, 0x00, 0x81 + seed, 0x81 + record.owner],
            None => vec![0x12, 0x85, 0x81 + record.owner],
        });
    }
    stream_with_catalog_values_and_heads(&entities, &heads, &names.0)
}

pub(crate) fn named_part(members: &[u8], records: Vec<NamedEntity>) -> Vec<u8> {
    named_stream(&part_records(members, records))
}

pub(crate) fn part_records(members: &[u8], records: Vec<NamedEntity>) -> Vec<NamedEntity> {
    let mut all = vec![
        NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &[4, 3])
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[4]),
        NamedEntity::new(3, "HybridBody").list("_FtrList", members),
        NamedEntity::new(4, "GSMPlane").named("zx-plane"),
    ];
    all.extend(records);
    all
}

pub(crate) const DISPLAY_CATALOG: [&str; 30] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "MechanicalPart",
    "Part1",
    "_FtrList",
    "CurrentFeature",
    "ShowNoShowStamp",
    "MainTool",
    "MechanicalTool",
    "HybridBody",
    "Pad",
    "GSMPlane",
    "_ReferencePlanes",
    "GSMTool",
    "Solid",
    "MMAlias",
    "VPGlobal",
    "VPMesh",
    "VPLine",
    "MaterialLiteral",
    "String",
    "Material",
    "Rotor",
    "Wall",
    "Steel",
    "Import1",
    "VPAsm",
    "VPEdge",
];
const GSM_TOOL: u8 = 0x43;
const SOLID: u8 = 0x44;
const MM_ALIAS: u8 = 0x45;
pub(crate) const VP_GLOBAL: u8 = 0x46;
pub(crate) const VP_MESH: u8 = 0x47;
pub(crate) const VP_LINE: u8 = 0x48;
pub(crate) const VP_EDGE: u8 = 0x51;
const MATERIAL_LITERAL: u8 = 0x49;
const STRING: u8 = 0x4a;
const MATERIAL: u8 = 0x4b;
const ROTOR: u8 = 0x4c;
const WALL: u8 = 0x4d;
const STEEL: u8 = 0x4e;
const IMPORT: u8 = 0x4f;

pub(crate) const DISPLAYED: [u32; 8] = [2, 3, 5, 6, 7, 8, 9, 11];

/// The value `<type byte 84> <bytes>` of the property `key`.
pub(crate) fn display_value(key: u8, bytes: &[u8]) -> Vec<u8> {
    let code = 0xe7 + u8::try_from(bytes.len()).expect("inline value");
    [&[key, 0x8e, code, 0x84], bytes].concat()
}

pub(crate) fn displayed_part(
    material_owner: Option<u32>,
    properties: &[(u32, &[Vec<u8>])],
) -> Vec<u8> {
    let list = |members: &[u8]| {
        let count = 0x81 + u8::try_from(members.len()).expect("bounded list");
        let mut bytes = vec![FTR_LIST, count, 0x81];
        for member in members {
            bytes.extend([0x81 + member, 0x81 + member]);
        }
        bytes
    };
    let records = DISPLAYED.map(|entity_id| {
        let (prefix, mut payload) = match entity_id {
            2 => (
                vec![0x00, 0x00, MECHANICAL_PART, 0x39],
                [list(&[3, 7, 8]), vec![MAIN_TOOL, 0x84]].concat(),
            ),
            3 => (compact(0x08, HYBRID_BODY), list(&[5])),
            5 | 6 => (vec![0x00, 0x08, SOLID, IMPORT], Vec::new()),
            7 => (vec![0x00, 0x08, GSM_TOOL, WALL], list(&[9])),
            8 => (compact(0x08, HYBRID_BODY), list(&[6])),
            9 => (compact(0x08, GSM_TOOL), Vec::new()),
            _ => (vec![0x00, 0x08, STRING, MATERIAL], Vec::new()),
        };
        if material_owner == Some(entity_id) {
            payload.extend([MATERIAL_LITERAL, 0x81 + 11]);
        }
        payload.push(0xfe);
        let value = if entity_id == 3 {
            vec![MM_ALIAS, 0x81, 0xe8, 0xc0, 0x12, 0x37, ROTOR, 0xfe, 0xfe]
        } else {
            vec![0xfe]
        };
        let suffix = if entity_id == 11 {
            vec![0x85, 0x93, 0x82, STRING, STEEL]
        } else {
            Vec::new()
        };
        ValuedEntity {
            entity_id,
            prefix,
            payload,
            value,
            suffix,
        }
    });
    let groups = DISPLAYED
        .iter()
        .flat_map(|entity| {
            let values = properties
                .iter()
                .find(|(owner, _)| owner == entity)
                .map_or(&[][..], |(_, values)| *values);
            let count = 0x81 + u8::try_from(values.len()).expect("bounded group");
            std::iter::once(count).chain(values.concat())
        })
        .collect::<Vec<_>>();
    stream_with_value_block(&records, &groups, &DISPLAY_CATALOG)
}
