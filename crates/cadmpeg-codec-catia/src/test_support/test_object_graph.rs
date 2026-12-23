// SPDX-License-Identifier: Apache-2.0
//! Object-graph, entity-table, catalog, and value-block CATPart builders.

use crate::native::CatiaObjectRecord;
use crate::object_graph::{ObjectPayload, PayloadField};
use crate::test_support::test_container::{outer_container_catpart, standard_catpart};

/// A record of graph `graph` with no entity, owner or class and one terminator field.
pub(crate) fn bare_object_record(id: &str) -> CatiaObjectRecord {
    CatiaObjectRecord {
        declared_name: None,
        field_keys: Vec::new(),
        id: id.to_string(),
        parent: "graph".to_string(),
        design_object: None,
        entity: None,
        ordinal: 0,
        byte_offset: 0,
        byte_len: 0,
        lead: 0,
        head: Vec::new(),
        inline_body: None,
        owner: None,
        class: None,
        storage: None,
        payload: ObjectPayload {
            size: 1,
            fields: vec![PayloadField::Terminator],
        },
        repeated_reference_schema_selection: None,
        references: Vec::new(),
    }
}

pub(crate) fn outer_container_object_graph_catpart() -> (Vec<u8>, u64) {
    outer_container_catpart(&object_graph_stream())
}

pub(crate) fn object_graph_record(head: &[u8], payload: &[u8]) -> Vec<u8> {
    let child_len = 6 + payload.len();
    let total_len = 6 + head.len() + child_len;
    let mut bytes = vec![0x7c, 0x09];
    bytes.extend_from_slice(
        &(u32::try_from(total_len).expect("fixture value fits u32")).to_le_bytes(),
    );
    bytes.extend_from_slice(head);
    bytes.extend_from_slice(&[0x7c, 0x0a]);
    bytes.extend_from_slice(
        &(u32::try_from(child_len).expect("fixture value fits u32")).to_le_bytes(),
    );
    bytes.extend_from_slice(payload);
    bytes
}

/// First compact definition tag; a tag selects the catalog entry it exceeds this by.
const DEFINITION_TAG_BASE: u32 = 0x34;

/// Bytes of `value` as a compact atom, or as a paged atom above `D0`.
fn atom_bytes(value: u32) -> Vec<u8> {
    match value.checked_sub(1) {
        Some(paged) if value > 0x50 => {
            let page = u8::try_from(paged / 256).expect("fixture atom page");
            assert!(page <= 0xe4 - 0xd1, "fixture atom fits a paged atom");
            vec![0xd1 + page, paged.to_le_bytes()[0]]
        }
        _ => vec![0x80 + u8::try_from(value).expect("compact fixture atom")],
    }
}

/// Bytes of the `7C0A` field that references entity `entity_id`.
pub(crate) fn payload_reference(entity_id: u32) -> Vec<u8> {
    let mut bytes = vec![0x81];
    bytes.extend(atom_bytes(entity_id + 1));
    bytes
}

/// Head `<lead> 01 <kind> <owner> [<storage>]` of a separator field that entity
/// `owner` owns.
pub(crate) fn separator_head(lead: u8, kind: u8, owner: u32, storage: Option<u32>) -> Vec<u8> {
    let mut head = vec![lead, 0x01, kind];
    head.extend(atom_bytes(owner + 1));
    head.extend(
        storage
            .into_iter()
            .flat_map(|storage| atom_bytes(storage + 1)),
    );
    head
}

/// A `7C09` separator record and the `7C05` definition that states its class
/// and its kind.
#[derive(Debug, Clone)]
pub(crate) struct SeparatorField {
    head: Vec<u8>,
    kind: u8,
    definition_prefix: Vec<u8>,
}

impl SeparatorField {
    /// A field whose definition selects catalog entry `class` as its class and
    /// as its declared name.
    pub(crate) fn new(lead: u8, kind: u8, owner: u32, class: u32, storage: Option<u32>) -> Self {
        let tag = definition_tag(class);
        Self {
            head: separator_head(lead, kind, owner, storage),
            kind,
            definition_prefix: vec![0x00, 0x08, tag, tag],
        }
    }

    /// The field with catalog entry `name` as its declared name.
    pub(crate) fn named(mut self, name: u32) -> Self {
        self.definition_prefix[3] = definition_tag(name);
        self
    }

    /// The field with `prefix` as its complete definition prefix.
    pub(crate) fn defined_by(mut self, prefix: &[u8]) -> Self {
        self.definition_prefix = prefix.to_vec();
        self
    }

    pub(crate) fn object_record(&self, payload: &[u8]) -> Vec<u8> {
        object_graph_record(&self.head, payload)
    }

    pub(crate) fn entity_record(&self, entity_id: u32, value: &[u8]) -> Vec<u8> {
        entity_table_record_with_complete_definition(
            entity_id,
            &self.definition_prefix,
            &[0x03, self.kind],
            value,
        )
    }

    pub(crate) fn with_payload(self, payload: &[u8]) -> GraphRecord {
        GraphRecord {
            object: self.object_record(payload),
            definition: Some(self),
        }
    }
}

fn definition_tag(ordinal: u32) -> u8 {
    u8::try_from(DEFINITION_TAG_BASE + ordinal).expect("fixture ordinal fits a compact tag")
}

/// A `7C09` record and, for a separator record, the definition of its entity.
#[derive(Debug, Clone)]
pub(crate) struct GraphRecord {
    object: Vec<u8>,
    definition: Option<SeparatorField>,
}

impl GraphRecord {
    pub(crate) fn object_record(&self) -> Vec<u8> {
        self.object.clone()
    }

    pub(crate) fn entity_record(&self, entity_id: u32, value: &[u8]) -> Vec<u8> {
        match &self.definition {
            Some(field) => field.entity_record(entity_id, value),
            None => entity_table_record_with_value(entity_id, value),
        }
    }
}

impl From<Vec<u8>> for GraphRecord {
    fn from(object: Vec<u8>) -> Self {
        Self {
            object,
            definition: None,
        }
    }
}

/// A `7C05` run, its separator byte, and the `7C08` graph it pairs with.
pub(crate) fn paired_object_graph(
    entities: impl IntoIterator<Item = Vec<u8>>,
    objects: &[Vec<u8>],
) -> Vec<u8> {
    let mut bytes = entities.into_iter().flatten().collect::<Vec<_>>();
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(objects));
    bytes
}

pub(crate) fn inline_object_graph_record(body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x7c, 0x09];
    bytes.extend_from_slice(
        &(6_u32 + u32::try_from(body.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    bytes.extend_from_slice(body);
    bytes
}

pub(crate) fn object_graph_from_records(records: &[Vec<u8>]) -> Vec<u8> {
    let total_len = 6 + records.iter().map(Vec::len).sum::<usize>();
    let mut bytes = vec![0x7c, 0x08];
    bytes.extend_from_slice(
        &(u32::try_from(total_len).expect("fixture value fits u32")).to_le_bytes(),
    );
    for record in records {
        bytes.extend_from_slice(record);
    }
    bytes
}

pub(crate) fn entity_table_record(entity_id: u32) -> Vec<u8> {
    entity_table_record_with_value(entity_id, &[])
}

pub(crate) fn entity_table_record_with_value(entity_id: u32, value: &[u8]) -> Vec<u8> {
    entity_table_record_with_definition_and_value(entity_id, &[0x01], value)
}

pub(crate) fn entity_table_record_with_definition_and_value(
    entity_id: u32,
    definition_prefix: &[u8],
    value: &[u8],
) -> Vec<u8> {
    entity_table_record_with_complete_definition(entity_id, definition_prefix, &[], value)
}

fn entity_table_record_with_complete_definition(
    entity_id: u32,
    definition_prefix: &[u8],
    definition_suffix: &[u8],
    value: &[u8],
) -> Vec<u8> {
    let mut bytes = vec![0x7c, 0x05, 0, 0, 0, 0, 0x00, 0x7c, 0x06];
    bytes.extend_from_slice(
        &u32::try_from(definition_prefix.len() + definition_suffix.len() + 11)
            .expect("generated 7C06 length")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(definition_prefix);
    bytes.push(0xea);
    bytes.extend_from_slice(&entity_id.to_le_bytes());
    bytes.extend_from_slice(definition_suffix);
    bytes.extend_from_slice(&[0x7c, 0x07]);
    bytes.extend_from_slice(
        &u32::try_from(value.len() + 6)
            .expect("generated 7C07 length")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(value);
    let total_len = u32::try_from(bytes.len()).expect("generated 7C05 length");
    bytes[2..6].copy_from_slice(&total_len.to_le_bytes());
    bytes
}

pub(crate) fn entity_backed_object_graph<R>(records: &[R], entity_ids: &[u32]) -> Vec<u8>
where
    R: Clone + Into<GraphRecord>,
{
    assert_eq!(records.len(), entity_ids.len());
    let records = records.iter().cloned().map(Into::<GraphRecord>::into);
    let (entities, objects): (Vec<_>, Vec<_>) = records
        .zip(entity_ids)
        .map(|(record, &entity_id)| (record.entity_record(entity_id, &[]), record.object))
        .unzip();
    paired_object_graph(entities, &objects)
}

pub(crate) fn sequential_entity_backed_object_graph<R>(records: &[R]) -> Vec<u8>
where
    R: Clone + Into<GraphRecord>,
{
    let entity_ids = (1..=u32::try_from(records.len()).expect("bounded generated entity count"))
        .collect::<Vec<_>>();
    entity_backed_object_graph(records, &entity_ids)
}

/// Two fields that entity 2 owns; the first also names storage 4.
pub(crate) fn owned_separator_fields() -> [GraphRecord; 2] {
    [
        SeparatorField::new(0x04, 0xa3, 2, 3, Some(4))
            .with_payload(&[0x81, 0x86, 0x3a, 0x87, 0xfe]),
        SeparatorField::new(0x14, 0xa4, 2, 4, None)
            .with_payload(&[0xe5, 0x02, 0, 0, 0, 0xaa, 0xbb, 0xfe]),
    ]
}

pub(crate) fn object_graph_stream() -> Vec<u8> {
    object_graph_from_records(&owned_separator_fields().map(|record| record.object))
}

pub(crate) fn object_graph_vm_stream() -> Vec<u8> {
    object_graph_from_records(&[
        object_graph_record(
            &[0x1c, 0x01, 0x82, 0x80, 0xff, 0xff, 0xff, 0xff, 0x83],
            &[
                0x3b, 0x84, 0x81, 0x86, 0x80, 0x78, 0x56, 0x34, 0x12, 0xd1, 0x09, 0x81, 0x87, 0x81,
                0xfe,
            ],
        ),
        object_graph_record(&separator_head(0x04, 0xa3, 2, None), &[0xfe]),
    ])
}

pub(crate) fn object_graph_ambiguous_3c_stream() -> Vec<u8> {
    object_graph_from_records(&[object_graph_record(
        &[0x1c, 0x01, 0x82, 0x80, 0xff, 0xff, 0xff, 0xff, 0x83],
        &[
            0x3c, 0x80, 0x01, 0x00, 0x00, 0x00, 0x81, 0x80, 0x80, 0x00, 0x00, 0x00, 0x80, 0x2f,
            0x69, 0x00, 0x00, 0xfe,
        ],
    )])
}

pub(crate) fn object_graph_bulk_table_stream() -> Vec<u8> {
    object_graph_from_records(&[object_graph_record(
        &[0x1c, 0x01, 0x82, 0x80, 0xff, 0xff, 0xff, 0xff, 0x83],
        &[
            0x3c, 0x80, 0x03, 0x00, 0x00, 0x00, 0x81, 0x91, 0x80, 0x2f, 0x69, 0x00, 0x00, 0x81,
            0xd2, 0x00, 0x80, 0x31, 0x69, 0x00, 0x00, 0x81, 0x80, 0x01, 0x14, 0x00, 0x00, 0x80,
            0x33, 0x69, 0x00, 0x00, 0x3a, 0x85, 0xfe,
        ],
    )])
}

pub(crate) fn catalog_stream(entries: &[&str]) -> Vec<u8> {
    let mut bytes = vec![0x7c, 0x02, 0, 0, 0, 0];
    bytes.push(0x80 + u8::try_from(entries.len() + 1).unwrap());
    for entry in entries {
        bytes.push(u8::try_from(entry.len() + 1).unwrap());
        bytes.extend_from_slice(entry.as_bytes());
    }
    let total_len = u32::try_from(bytes.len()).unwrap();
    bytes[2..6].copy_from_slice(&total_len.to_le_bytes());
    bytes
}

pub(crate) fn value_block_stream(payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x7c, 0x0b, 0, 0, 0, 0];
    bytes.extend_from_slice(payload);
    let declared_len = u32::try_from(bytes.len()).expect("generated 7C0B length");
    bytes[2..6].copy_from_slice(&declared_len.to_le_bytes());
    bytes.push(0xfe);
    bytes
}

pub(crate) fn standard_catpart_with_object_graph() -> Vec<u8> {
    let graph = entity_backed_object_graph(&owned_separator_fields(), &[1, 2]);
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, graph);
    file
}

pub(crate) fn standard_catpart_with_nested_design_objects() -> Vec<u8> {
    let records = [
        object_graph_record(&[0x12, 0x82, 0x84], &[0xfe]),
        object_graph_record(&[0x12, 0x83, 0x84], &[0xfe]),
        object_graph_record(&[0x12, 0x83, 0x84], &[0xfe]),
    ];
    let graph = entity_backed_object_graph(&records, &[1, 2, 3]);
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, graph);
    file
}

pub(crate) fn standard_catpart_with_catalog() -> Vec<u8> {
    let catalog = catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Sketch",
        "Pad",
        "GSMLoft",
        "GSMPointBetweenValues",
        "GSMPlaneAngle",
    ]);
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, catalog);
    file
}

pub(crate) fn standard_catpart_with_value_block() -> Vec<u8> {
    standard_catpart_with_value_block_after(object_graph_stream())
}

/// The value-block part with an entity table, so that its records have classes.
pub(crate) fn standard_catpart_with_classed_value_block() -> Vec<u8> {
    standard_catpart_with_value_block_after(entity_backed_object_graph(
        &owned_separator_fields(),
        &[1, 2],
    ))
}

fn standard_catpart_with_value_block_after(mut stream: Vec<u8>) -> Vec<u8> {
    stream.extend(value_block_stream(&[
        0x81, 0x83, 0x32, 4, 0, 0, 0, 0x83, 0x82,
    ]));
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "VPGlobal",
    ]));
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn standard_catpart_with_repeated_reference_schema_selection() -> Vec<u8> {
    let mut payload = vec![0xac, 0xe5];
    payload.extend_from_slice(&59_u32.to_le_bytes());
    payload.extend_from_slice(&[0; 59]);
    payload.extend_from_slice(&[
        0x85, 0xae, 0x84, 0xb0, 0x82, 0x81, 0x82, 0x81, 0x83, 0x82, 0x81, 0x82, 0xd1, 0x80, 0xfe,
    ]);
    let mut stream = object_graph_from_records(&[object_graph_record(
        &separator_head(0x04, 0xa4, 1, None),
        &payload,
    )]);
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "TargetSchema",
    ]));
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn standard_catpart_with_entity_value_schema_selection() -> Vec<u8> {
    let mut value = vec![0x32, 5, 0, 0, 0, 0x87, 0xe6];
    value.extend_from_slice(&12.5_f64.to_bits().to_le_bytes());
    value.extend_from_slice(&[0xe8, 0xe0, 0x0a, 0x37, 0xfe, 0xfe]);
    let field = SeparatorField::new(0x04, 0xa4, 1, 4, None);
    let mut stream = paired_object_graph(
        [field.entity_record(1, &value)],
        &[field.object_record(&[0xfe])],
    );
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "TargetValue",
    ]));
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn standard_catpart_with_crossing_entity_value_packet() -> Vec<u8> {
    let value = [
        0x32, 5, 0, 0, 0, 0x81, 0x82, 0xe8, 0xf4, 0x1a, 0x37, 0x83, 0x84, 0xe6, 0x32, 5, 0, 0, 0,
        0, 0, 0, 0xfe,
    ];
    let field = SeparatorField::new(0x04, 0xa4, 1, 4, None);
    let mut stream = paired_object_graph(
        [field.entity_record(1, &value)],
        &[field.object_record(&[0xfe])],
    );
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "TargetValue",
    ]));
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn standard_catpart_with_numeric_entity_value_pair() -> Vec<u8> {
    let value = [
        0x91, 0x84, 0xe8, 0xe4, 0x07, 0x37, 0x83, 0x81, 0xe6, 0, 0, 0, 0, 0, 0, 0x12, 0x40, 0xe8,
        0xfe, 0xfe,
    ];
    let field = SeparatorField::new(0x04, 0xa1, 1, 1, None);
    let stream = paired_object_graph(
        [field.entity_record(1, &value)],
        &[field.object_record(&[0xfe])],
    );
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn standard_catpart_with_visualization_values_only() -> Vec<u8> {
    let mut stream = value_block_stream(&[0x32, 4, 0, 0, 0, 0x83]);
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "VPGlobal",
    ]));
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn standard_catpart_with_design_class(class: &str) -> Vec<u8> {
    let mut stream = object_graph_from_records(&[
        object_graph_record(&[0x12, 0x82, 0x84], &[0xfe]),
        object_graph_record(&[0x12, 0x82, 0x85], &[0xfe]),
    ]);
    stream.extend(value_block_stream(&[0x81]));
    stream.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "CurrentFeature",
        class,
    ]));
    let mut file = standard_catpart();
    crate::test_support::test_container::splice_outer_body(&mut file, stream);
    file
}

pub(crate) fn design_object(
    id: &str,
    owner_design_object: Option<&str>,
) -> crate::native::CatiaDesignObject {
    crate::native::CatiaDesignObject {
        id: id.to_string(),
        parent: "graph".to_string(),
        ordinal: 0,
        first_field_byte_offset: 0,
        owner_entity_id: 0,
        owner_record: None,
        owner_design_object: owner_design_object.map(str::to_string),
        owner_class: None,
        owner_storage_ref: None,
        fields: Vec::new(),
        field_classes: Vec::new(),
        definition_values: Vec::new(),
        definition_chain_values: Vec::new(),
        relations: Vec::new(),
        parallel_reference_table: None,
        sketch_membership: None,
        local_point_pairs: Vec::new(),
    }
}
