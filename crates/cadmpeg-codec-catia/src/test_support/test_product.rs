// SPDX-License-Identifier: Apache-2.0
//! Synthetic product object graphs (`docs/formats/catia.md` §3.7).

use crate::test_support::test_feature_tree::{
    display_value, escaped, stream_with_catalog_values_and_heads,
    stream_with_value_block_and_heads, ValuedEntity,
};

pub(crate) const CATALOG: [&str; 63] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "ASMPRODUCT",
    "PRDBAGREP",
    "_Component",
    "_RefProduct",
    "_BagRepsList",
    "_InstanceName",
    "_PartNumber",
    "_Position",
    "Frame",
    "Hinge",
    "Bolt",
    "Pin",
    "Hinge.1",
    "Bolt.1",
    "Bolt.2",
    "Pin.1",
    "Pin.2",
    "_Reps",
    "ASMGEOMETRY",
    "CONNECTION",
    "CONNECTORSFAMILY",
    "CONNECTOR",
    "_RepresentedBy",
    "_hasConnections",
    "_ToConnectorsFamily",
    "_ShapeConnector",
    "_ToConnectors",
    "_Connectors",
    "_ToProxies",
    "_Reference",
    "_Related",
    "_Children",
    "Constraint.1",
    "VPGlobal",
    "VPAsm",
    "_DescriptionRef",
    "_Revision",
    "_DescriptionInst",
    "_AttrForLiterals",
    "ParameterSet",
    "Components",
    "LENGTH",
    "name",
    "RefRefLink",
    "RelationExpFct",
    "Formula",
    "expression",
    "paramin",
    "paramout",
    "body",
    "param",
    "#1_",
    "(#1_ : #In LENGTH) : LENGTH",
    "_ComponentActivationState",
    "_ActivateBOM",
    "_ToPublicNames",
    "Assy_Symmetry_Plane",
    "Bolt.1!Pin.1!Seat",
    "Hinge.1!Pin.1!Seat",
];

/// The document identity that [`external`] states.
pub(crate) const DOCUMENT: [u8; 16] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

/// Twelve stored coefficients of the identity placement.
pub(crate) const IDENTITY: [u8; 12] = [
    0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8, 0xe7, 0xe8, 0xe8, 0xe8,
];

/// One entity record and the head of its object record.
pub(crate) type ProductRecord = (ValuedEntity, Vec<u8>);

/// The compact field token of a [`CATALOG`] entry.
pub(crate) fn tag(name: &str) -> u8 {
    let ordinal = CATALOG
        .iter()
        .position(|entry| *entry == name)
        .expect("fixture catalog entry");
    0x34 + u8::try_from(ordinal).expect("fixture ordinal")
}

/// The compact identity token of an entity.
pub(crate) fn entity(entity_id: u32) -> u8 {
    0x81 + u8::try_from(entity_id).expect("fixture identity")
}

/// `record` with one more list field.
pub(crate) fn with_list(record: ProductRecord, field: &str, members: &[u32]) -> ProductRecord {
    let (mut record, head) = record;
    let end = record.payload.len() - 1;
    record.payload.splice(end..end, list(field, members));
    (record, head)
}

/// `record` with one more field that holds the entity `member` without a list.
pub(crate) fn with_entity(record: ProductRecord, field: &str, member: u32) -> ProductRecord {
    let (mut record, head) = record;
    let end = record.payload.len() - 1;
    record
        .payload
        .splice(end..end, [tag(field), entity(member)]);
    (record, head)
}

fn list(field: &str, members: &[u32]) -> Vec<u8> {
    let count = u32::try_from(members.len()).expect("fixture count");
    let mut bytes = vec![tag(field), entity(count), 0x81];
    for member in members {
        bytes.extend([entity(*member), 0x81]);
    }
    bytes
}

/// `record` with the text property `name` before its other properties.
pub(crate) fn with_text(record: ProductRecord, name: &str, text: &str) -> ProductRecord {
    let (mut record, head) = record;
    let property = [tag(name), 0x81, 0xe8, 0xc1, 0x12, 0x37, tag(text), 0xfe];
    record.value.splice(0..0, property);
    (record, head)
}

/// `record` with the property `name` before its other properties. Its value is
/// the number `value` of the kind `kind`.
pub(crate) fn with_number(
    record: ProductRecord,
    name: &str,
    kind: u8,
    value: u32,
) -> ProductRecord {
    let (mut record, head) = record;
    let property = [tag(name), 0x81, 0xe8, 0xc0, kind, 0x37, entity(value), 0xfe];
    record.value.splice(0..0, property);
    (record, head)
}

/// A record without fields and properties, whose definition prefix names
/// `class` and `name`.
pub(crate) fn plain(entity_id: u32, class: &str, name: &str) -> ProductRecord {
    let record = ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x00, tag(class), tag(name)],
        payload: vec![0xfe],
        value: vec![0xfe],
        suffix: Vec::new(),
    };
    (record, vec![0x12, 0x86, 0x83])
}

/// A value of type `LENGTH` with the record name `name`.
pub(crate) fn length(entity_id: u32, name: &str, millimetres: f64) -> ProductRecord {
    let (mut record, head) = plain(entity_id, "LENGTH", name);
    record.suffix = vec![0x85, 0x96, 0x82, tag("LENGTH"), 0xe6];
    record.suffix.extend(millimetres.to_le_bytes());
    record.suffix.extend([0x81, 0x52]);
    (record, head)
}

/// A definition with part number `name` and the instances `components`.
pub(crate) fn definition(entity_id: u32, name: &str, components: &[u32]) -> ProductRecord {
    let mut payload = Vec::new();
    if !components.is_empty() {
        payload.extend(list("_Component", components));
    }
    payload.extend([tag("_RefProduct"), entity(entity_id), 0xfe]);
    let value = vec![
        tag("_PartNumber"),
        0x81,
        0xe8,
        0xc1,
        0x12,
        0x37,
        tag(name),
        0xfe,
        0xfe,
    ];
    let record = ValuedEntity {
        entity_id,
        prefix: vec![0x08, 0x08, tag("ASMPRODUCT"), tag(name)],
        payload,
        value,
        suffix: Vec::new(),
    };
    (record, vec![0x04, 0x01, 0x85])
}

/// An instance `name` that recorded `part_number` and lists the
/// representation record after it.
pub(crate) fn instance(
    entity_id: u32,
    name: &str,
    part_number: &str,
    head: Vec<u8>,
) -> ProductRecord {
    let mut payload = list("_BagRepsList", &[entity_id + 1]);
    payload.push(0xfe);
    let value = vec![
        tag("_InstanceName"),
        0x81,
        0xe8,
        0xc0,
        0x12,
        0x37,
        tag(name),
        0xfe,
        0xfe,
    ];
    let record = ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x08, tag("ASMPRODUCT"), tag(part_number)],
        payload,
        value,
        suffix: Vec::new(),
    };
    (record, head)
}

/// The representation record of an instance, with its stored position.
pub(crate) fn representation(entity_id: u32, coefficients: Option<&[u8]>) -> ProductRecord {
    let value = coefficients.map_or_else(
        || vec![0xfe],
        |coefficients| {
            let mut value = vec![tag("_Position"), 0x81, 0xe8, 0xf4, 0x07, 0x37, 0x8d, 0x81];
            value.extend_from_slice(coefficients);
            value.extend([0xfe, 0xfe]);
            value
        },
    );
    let record = ValuedEntity {
        entity_id,
        prefix: vec![0x00, 0x00, tag("PRDBAGREP"), tag("PRDBAGREP")],
        payload: vec![0xfe],
        value,
        suffix: Vec::new(),
    };
    (record, vec![0x12, 0x86, entity(entity_id - 1)])
}

/// [`representation`] of a part: `_Reps` names the shape record `shape`.
pub(crate) fn part_representation(entity_id: u32, shape: u32) -> ProductRecord {
    let (mut record, head) = representation(entity_id, Some(&IDENTITY));
    record.payload = list("_Reps", &[shape]);
    record.payload.push(0xfe);
    (record, head)
}

/// The head of an instance of the definition `prototype`.
pub(crate) fn embedded(prototype: u32, owner: u32) -> Vec<u8> {
    vec![0x16, 0x85, entity(prototype), entity(owner)]
}

/// The persistent identity of entity 2 of [`DOCUMENT`] at `time`.
pub(crate) fn external_identity(time: u32) -> Vec<u8> {
    linked_identity(DOCUMENT, 2, time)
}

/// The persistent identity of `entity_id` of `document` at `time`.
pub(crate) fn linked_identity(document: [u8; 16], entity_id: u32, time: u32) -> Vec<u8> {
    let mut name = vec![0x09];
    name.extend(entity_id.to_le_bytes());
    identity_token(document, &name, b"", time)
}

/// The persistent identity of a prefixed name of `document` at `time`.
pub(crate) fn prefixed_identity(
    document: [u8; 16],
    prefix: [u8; 12],
    number: u32,
    time: u32,
) -> Vec<u8> {
    let mut name = vec![0x02, 0x10];
    name.extend(prefix);
    name.extend(number.to_be_bytes());
    identity_token(document, &name, b"", time)
}

/// The persistent identity of `entity_id` in another container of the same
/// document.
pub(crate) fn own_identity(entity_id: u32) -> Vec<u8> {
    let mut name = vec![0x09];
    name.extend(entity_id.to_le_bytes());
    identity_token(DOCUMENT, &name, b"XYZAB", 0)
}

fn identity_token(document: [u8; 16], name: &[u8], application: &[u8], time: u32) -> Vec<u8> {
    let name_len = u16::try_from(name.len()).expect("fixture name length");
    let names_len = u32::from(name_len) + 2;
    let mut identity = vec![0x11, 0x03];
    identity.extend(document);
    identity.extend(names_len.to_le_bytes());
    identity.extend(name_len.to_le_bytes());
    identity.extend(name);
    identity.push(u8::try_from(application.len()).expect("fixture application"));
    identity.extend(application);
    identity.push(0x0c);
    identity.extend([0; 10]);
    identity.push(0x04);
    identity.extend(time.to_le_bytes());
    let mut bytes = vec![0xe5];
    bytes.extend(
        u32::try_from(identity.len())
            .expect("fixture identity length")
            .to_le_bytes(),
    );
    bytes.extend(identity);
    bytes.push(0x86);
    bytes
}

/// The head of an instance of entity 2 of [`DOCUMENT`] at `time`.
pub(crate) fn external(time: u32, owner: u32) -> Vec<u8> {
    let mut head = vec![0x16, 0x85];
    head.extend(external_identity(time));
    head.extend(escaped(owner));
    head
}

pub(crate) fn stream(records: Vec<ProductRecord>) -> Vec<u8> {
    let (entities, heads): (Vec<_>, Vec<_>) = records.into_iter().unzip();
    stream_with_catalog_values_and_heads(&entities, &heads, &CATALOG)
}

/// [`stream`] with a value block: the display values by property name of each
/// entity in `displays`.
pub(crate) fn displayed_stream(
    records: Vec<ProductRecord>,
    displays: &[(u32, &str, &[u8])],
) -> Vec<u8> {
    let (entities, heads): (Vec<_>, Vec<_>) = records.into_iter().unzip();
    let groups = entities
        .iter()
        .flat_map(|record| {
            let values = displays
                .iter()
                .filter(|(owner, _, _)| *owner == record.entity_id)
                .map(|(_, key, bytes)| display_value(tag(key), bytes))
                .collect::<Vec<_>>();
            let count = entity(u32::try_from(values.len()).expect("fixture count"));
            std::iter::once(count).chain(values.concat())
        })
        .collect::<Vec<_>>();
    stream_with_value_block_and_heads(&entities, &heads, &groups, &CATALOG)
}

/// The frame of [`frame`] with the instances that its instances list for the
/// inside of their components: instance 12 of the hinge stands for the pin 10
/// and has a position, and instance 14 of the first bolt stands for entity 2 of
/// [`DOCUMENT`].
pub(crate) fn nested_frame() -> Vec<ProductRecord> {
    let mut raised = IDENTITY[..11].to_vec();
    raised.push(0xe7);
    let mut records = frame()
        .into_iter()
        .map(|record| match record.0.entity_id {
            3 => with_list(record, "_Component", &[14]),
            7 => with_list(record, "_Component", &[12]),
            _ => record,
        })
        .collect::<Vec<_>>();
    records.extend([
        instance(12, "Pin.1", "Pin", embedded(10, 7)),
        representation(13, Some(&raised)),
        instance(14, "Pin.2", "Pin", external(9, 3)),
        representation(15, None),
    ]);
    records
}

/// A frame that places two bolts of one document, the second one 5 mm along
/// Z, and a hinge stored in the frame's document. The hinge places one pin
/// that states no position.
pub(crate) fn frame() -> Vec<ProductRecord> {
    let mut raised = IDENTITY[..11].to_vec();
    raised.push(0xe6);
    raised.extend(5.0f64.to_le_bytes());
    vec![
        definition(2, "Frame", &[3, 5, 7]),
        instance(3, "Bolt.1", "Bolt", external(9, 2)),
        representation(4, Some(&IDENTITY)),
        instance(5, "Bolt.2", "Bolt", external(9, 2)),
        representation(6, Some(&raised)),
        instance(7, "Hinge.1", "Hinge", embedded(9, 2)),
        representation(8, Some(&IDENTITY)),
        definition(9, "Hinge", &[10]),
        instance(10, "Pin.1", "Pin", external(12, 9)),
        representation(11, None),
    ]
}
