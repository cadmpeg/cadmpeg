// SPDX-License-Identifier: Apache-2.0
//! Synthetic products with one connection between their components
//! (`docs/formats/catia.md` §3.7.6 to §3.7.8).

use std::collections::BTreeMap;

use crate::test_support::test_feature_tree::{stream_with_catalog_values_and_heads, ValuedEntity};
use crate::test_support::test_object_graph::{
    catalog_stream, object_graph_from_records, object_graph_record,
};
use crate::test_support::test_product::{
    embedded, entity, external, frame, instance, linked_identity, own_identity, plain,
    representation, stream, tag, with_entity, with_list, DOCUMENT,
};

const CATALOG: [&str; 14] = [
    "CATCatalogManager",
    "catalogManager",
    "catalogLinks",
    "",
    "ConstraintASM",
    "AsmBloc",
    "ftype",
    "values",
    "CstAttr_Orientation",
    "CstAttr_Reference",
    "Activity",
    "mode",
    "Integer",
    "LENGTH",
];

/// The document of the constraint types.
const TYPES: [u8; 16] = [
    0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x0b, 0x35, 0xdc, 0x49, 0xea, 0x00, 0x00, 0x00, 0x01,
];

/// The instance of `Bolt.1` in a component of `Hinge.1`, whose original is
/// `Pin.1`.
pub(crate) const NESTED_PIN: u32 = 12;
/// An instance inside `Bolt.1`, whose original is entity 2 of [`DOCUMENT`].
pub(crate) const NESTED_LINK: u32 = 14;

/// The proxies of the first and the second family of a [`product`].
pub(crate) const PROXIES: (u32, u32) = (50, 51);

/// The carrier of the element of one connector family.
#[derive(Clone, Copy)]
pub(crate) enum Carrier {
    /// The normal is Z.
    Plane { origin: [f64; 3], side: i32 },
    Line {
        origin: [f64; 3],
        direction: [f64; 3],
    },
    /// The proxy has a row that names no carrier record.
    Missing,
    /// The row of a proxy that is not stored names a plane with the normal Z.
    Row { origin: [f64; 3] },
    /// The family links no proxy.
    Unlinked,
    /// The family links no proxy. Its connector repeats a connector of the same
    /// document, whose family links the proxy of a plane with the normal Z.
    Copied { origin: [f64; 3] },
    /// The family links an entity of another document. A row names the
    /// identity of that entity.
    Foreign,
    /// The family links no proxy and names a published element.
    Published(&'static str),
    /// The family links no proxy, and its list of published names has one unset
    /// item.
    Unnamed,
}

/// The constraint record of a [`product`].
pub(crate) struct Stored {
    pub(crate) class: &'static str,
    /// The constraint type, with its persistent identity token.
    pub(crate) kind: Vec<u8>,
    /// Integer fields by name.
    pub(crate) integers: Vec<(&'static str, u32)>,
    pub(crate) value: Option<f64>,
    /// Fields that select a record that the graph does not store.
    pub(crate) missing: Vec<&'static str>,
}

impl Stored {
    pub(crate) fn of_type(number: u32, integers: &[(&'static str, u32)]) -> Self {
        Self {
            class: "ConstraintASM",
            kind: linked_identity(TYPES, number, 0),
            integers: integers.to_vec(),
            value: None,
            missing: Vec::new(),
        }
    }

    /// The same record with the 59-byte type identity.
    pub(crate) fn with_wide_type(mut self, number: [u8; 2]) -> Self {
        let mut identity = vec![0x11, 0x03];
        identity.extend(TYPES);
        identity.extend([
            0x14, 0, 0, 0, 0x12, 0, 0x02, 0x10, 0x80, 0x94, 0x19, 0xd2, 0, 0, 0x42, 0x8a, 0x37,
            0x80, 0xbb, 0x56, 0, 0x04,
        ]);
        identity.extend(number);
        identity.extend([0, 0x0c]);
        identity.extend([0; 10]);
        identity.push(0x04);
        identity.extend([0; 4]);
        self.kind = vec![0xe5, 59, 0, 0, 0];
        self.kind.extend(identity);
        self.kind.push(0x86);
        self
    }

    fn graph(&self) -> Vec<u8> {
        let tag = |name: &str| {
            let ordinal = CATALOG.iter().position(|entry| *entry == name);
            0x34 + u8::try_from(ordinal.expect("fixture entry")).expect("fixture ordinal")
        };
        let mut payload = Vec::new();
        if self.class == "ConstraintASM" {
            payload.push(tag("ftype"));
            payload.extend(&self.kind);
        }
        let mut records = Vec::new();
        let mut value_record = |suffix: Vec<u8>| {
            let entity_id = 3 + u32::try_from(records.len()).expect("fixture count");
            records.push(ValuedEntity {
                entity_id,
                prefix: vec![0x00, 0x00, tag("Integer"), tag("Integer")],
                payload: vec![0xfe],
                value: vec![0xfe],
                suffix,
            });
            entity(entity_id)
        };
        for (field, value) in &self.integers {
            let suffix = vec![0x81, 0x92, 0x81, tag("Integer"), entity(*value)];
            payload.extend([tag(field), value_record(suffix)]);
        }
        if let Some(value) = self.value {
            let mut suffix = vec![0x84, 0x96, 0x81, tag("LENGTH"), 0xe6];
            suffix.extend(value.to_le_bytes());
            payload.extend([tag("values"), 0x82, 0x81, value_record(suffix), 0x81]);
        }
        for field in &self.missing {
            payload.extend([tag(field), entity(60)]);
        }
        payload.push(0xfe);
        records.insert(
            0,
            ValuedEntity {
                entity_id: 2,
                prefix: vec![0x00, 0x00, tag(self.class), tag(self.class)],
                payload,
                value: vec![0xfe],
                suffix: Vec::new(),
            },
        );
        let heads = vec![vec![0x12, 0x85, 0x83]; records.len()];
        stream_with_catalog_values_and_heads(&records, &heads, &CATALOG)
    }
}

/// One connector family: its name, the instances that its connectors are on,
/// and the carrier of its element.
pub(crate) type Family = (&'static str, Vec<u32>, Carrier);

/// The frame of [`frame`] with one connection. `owner` is the record whose
/// geometry lists it. The component field of instance 7 holds one entity, and
/// that of instance 3 holds a list. A connection with a family whose name has
/// no `_` names no constraint record.
pub(crate) fn product(owner: u32, stored: &Stored, families: &[Family]) -> Vec<u8> {
    const GEOMETRY: u32 = 20;
    const CONNECTION: u32 = 21;
    const FAMILY: u32 = 22;
    const CONNECTOR: u32 = 30;
    const ORIGINAL: u32 = 40;
    const ORIGINAL_FAMILY: u32 = 45;
    const PROXY: u32 = PROXIES.0;
    let mut records = frame();
    records.extend([
        instance(
            NESTED_PIN,
            "Pin.1",
            "Pin",
            vec![0x16, 0x85, entity(10), entity(7)],
        ),
        representation(NESTED_PIN + 1, None),
        instance(NESTED_LINK, "Pin.2", "Pin", external(9, 3)),
        representation(NESTED_LINK + 1, None),
    ]);
    let mut listed = vec![
        (owner, "_RepresentedBy", GEOMETRY),
        (3, "_Component", NESTED_LINK),
    ];
    let mut connectors = Vec::new();
    let mut family_records = Vec::new();
    let mut originals = Vec::new();
    let mut proxies = Vec::new();
    let mut geometry = b"FINJPL  ".to_vec();
    let mut rows = Vec::new();
    for (index, (name, instances, carrier)) in families.iter().enumerate() {
        let index = u32::try_from(index).expect("fixture family");
        let first = CONNECTOR + u32::try_from(connectors.len()).expect("fixture connector");
        for (connector, instance) in (first..).zip(instances) {
            listed.push((*instance, "_Connectors", connector));
            let (record, mut head) = plain(connector, "CONNECTOR", "CONNECTOR");
            if matches!(carrier, Carrier::Copied { .. }) {
                head = embedded(ORIGINAL + index, FAMILY);
            }
            connectors.push((record, head));
        }
        let members = (first..).take(instances.len()).collect::<Vec<_>>();
        let (mut family, head) = with_list(
            plain(FAMILY + index, "CONNECTORSFAMILY", name),
            "_ToConnectors",
            &members,
        );
        if matches!(carrier, Carrier::Copied { .. }) {
            let (mut original, head) = with_list(
                plain(ORIGINAL_FAMILY + index, "CONNECTORSFAMILY", name),
                "_ToConnectors",
                &[ORIGINAL + index],
            );
            original.value = proxy_property(index, own_identity(PROXY + index));
            original.value.push(0xfe);
            originals.extend([
                plain(ORIGINAL + index, "CONNECTOR", "CONNECTOR"),
                (original, head),
            ]);
        }
        let link = match carrier {
            Carrier::Unlinked
            | Carrier::Copied { .. }
            | Carrier::Published(_)
            | Carrier::Unnamed => None,
            Carrier::Foreign => Some(linked_identity(DOCUMENT, PROXY + index, 0)),
            _ => Some(own_identity(PROXY + index)),
        };
        family.value = Vec::new();
        if let Some(link) = link {
            family.value = proxy_property(index, link);
        }
        let published = match carrier {
            Carrier::Published(name) => Some(tag(name)),
            Carrier::Unnamed => Some(0xfe),
            _ => None,
        };
        if let Some(name) = published {
            let list = [0x81, 0xe8, 0xf4, 0x12, 0x37, 0x82, 0x81, name, 0xfe];
            family.value.push(tag("_ToPublicNames"));
            family.value.extend(list);
        }
        family.value.push(0xfe);
        family_records.push((family, head));
        if !matches!(carrier, Carrier::Row { .. } | Carrier::Foreign) {
            proxies.push(proxy(PROXY + index, *carrier));
        }
        geometry.extend(carrier_record(100 + index, *carrier));
        rows.extend(row(PROXY + index, 100 + index));
    }
    records.push(with_list(
        plain(GEOMETRY, "ASMGEOMETRY", "ASMGEOMETRY"),
        "_hasConnections",
        &[CONNECTION],
    ));
    let members = (FAMILY..).take(families.len()).collect::<Vec<_>>();
    let (mut connection, head) = with_list(
        plain(CONNECTION, "CONNECTION", "Constraint.1"),
        "_ToConnectorsFamily",
        &members,
    );
    connection.payload.pop();
    if families.iter().all(|(name, _, _)| name.starts_with('_')) {
        connection.payload.push(tag("_ShapeConnector"));
        connection.payload.extend(linked_identity(DOCUMENT, 2, 0));
    }
    connection.payload.push(0xfe);
    records.push((connection, head));
    records.extend(family_records);
    records.extend(connectors);
    originals.sort_by_key(|(record, _)| record.entity_id);
    records.extend(originals);
    let records = records
        .into_iter()
        .map(|record| {
            let entity_id = record.0.entity_id;
            let record = if entity_id == 7 {
                with_entity(record, "_Component", NESTED_PIN)
            } else {
                record
            };
            let mut fields = BTreeMap::<&str, Vec<u32>>::new();
            for (_, field, member) in listed.iter().filter(|(owner, _, _)| *owner == entity_id) {
                fields.entry(field).or_default().push(*member);
            }
            fields.into_iter().fold(record, |record, (field, members)| {
                with_list(record, field, &members)
            })
        })
        .collect();
    let mut bytes = stream(records);
    bytes.extend(stored.graph());
    bytes.extend(proxies.concat());
    bytes.push(0xde);
    let objects = vec![object_graph_record(&[0x12, 0x85, 0x83], &[0xfe]); proxies.len()];
    bytes.extend(object_graph_from_records(&objects));
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "CATAsmCstProxy",
        "Proxy",
    ]));
    bytes.extend(geometry);
    bytes.extend(
        u32::try_from(families.len())
            .expect("fixture rows")
            .to_le_bytes(),
    );
    bytes.extend(rows);
    bytes
}

/// The property of a family that links one proxy.
fn proxy_property(index: u32, link: Vec<u8>) -> Vec<u8> {
    let list = [0x81, 0xe8, 0xf4, 0x18, 0x37, 0x82, 0x81, entity(index)];
    let mut property = vec![tag("_ToProxies")];
    property.extend(list);
    property.extend(link);
    property.push(0xfe);
    property
}

/// The identity of the boundary cell label `(F1)` of entity 6.
pub(crate) fn element_identity() -> Vec<u8> {
    let mut element = vec![0x11, 0x03];
    element.extend(DOCUMENT);
    element.extend([0x0a, 0, 0, 0, 0x08, 0, 0x06, 0, 0, 0]);
    element.extend(b"(F1)");
    element
}

/// The stored point on each picked element.
pub(crate) const PICKED_POINT: [f64; 3] = [4.0, 5.0, 6.0];

/// A proxy of the element [`element_identity`].
fn proxy(entity_id: u32, carrier: Carrier) -> Vec<u8> {
    let mut body = vec![0x08, 0x38, 0x39, 0x85, 0x86, 0xea];
    body.extend(entity_id.to_le_bytes());
    let element = element_identity();
    body.extend([0x86, 0xe5]);
    body.extend(
        u32::try_from(element.len())
            .expect("fixture length")
            .to_le_bytes(),
    );
    body.extend(element);
    body.extend([0x82, 0x3a, 0x82, 0xa5, 0x0d, 0, 0, 0]);
    let side = match carrier {
        Carrier::Plane { side, .. } => side,
        Carrier::Copied { .. } => 1,
        _ => 0,
    };
    body.extend(side.to_le_bytes());
    for value in PICKED_POINT {
        body.extend(value.to_le_bytes());
    }
    body.extend(9u32.to_le_bytes());
    body.push(0xfe);
    let mut bytes = vec![0x7c, 0x05];
    bytes.extend(
        u32::try_from(body.len() + 6)
            .expect("fixture length")
            .to_le_bytes(),
    );
    bytes.extend(body);
    bytes
}

/// A plane is an E5 record and a line is a B5 record.
fn carrier_record(name: u32, carrier: Carrier) -> Vec<u8> {
    let reals = |values: &[f64]| {
        let mut bytes = vec![0x80];
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    };
    match carrier {
        Carrier::Row { origin: [x, y, z] }
        | Carrier::Copied { origin: [x, y, z] }
        | Carrier::Plane {
            origin: [x, y, z], ..
        } => {
            let mut bytes = vec![0xe5, 0x0d, 0x13, 0xc8, 0x00, 121, 0, 0, 0];
            bytes.extend(name.to_le_bytes());
            bytes.extend(reals(&[
                x, y, z, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0,
            ]));
            bytes
        }
        Carrier::Line { origin, direction } => {
            let mut bytes = vec![0xb5, 0x13, 0x0e, 73];
            bytes.extend(name.to_le_bytes());
            let limits = [1.0, 0.0, 1.0];
            bytes.extend(reals(&[origin, direction, limits].concat()));
            bytes
        }
        Carrier::Foreign => carrier_record(name, Carrier::Row { origin: [0.0; 3] }),
        Carrier::Missing | Carrier::Unlinked | Carrier::Published(_) | Carrier::Unnamed => {
            Vec::new()
        }
    }
}

fn row(proxy: u32, name: u32) -> Vec<u8> {
    let mut bytes = vec![0x02, 0x00, 1, 0, 0, 0, 32, 0, 0, 0, 0];
    bytes.extend([0; 8]);
    bytes.extend([0x04, 0x00]);
    bytes.extend(proxy.to_le_bytes());
    bytes.extend([0x01, 0x01, 0x00, 7, 0, 0, 0, 0, 0, 1, 0, 4, 0]);
    bytes.extend(name.to_le_bytes());
    bytes
}
