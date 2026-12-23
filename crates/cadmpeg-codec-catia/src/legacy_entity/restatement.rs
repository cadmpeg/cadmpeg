// SPDX-License-Identifier: Apache-2.0
//! A legacy run in the form of an object graph (`docs/formats/catia.md` §7.1).
//!
//! The two stores have one schema: the same classes, fields, and values. This
//! module writes the records of a run as the entity table, the object graph,
//! and the catalog of §7.3 and the value block of §7.4, so one reader gives the
//! design of both.

mod classes;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use super::design_records::object_records::{
    DisplayProperty, Item, Reference, Value, NODE_CHILDREN, NODE_ENTITY,
};
use super::design_records::{
    is_product_definition, DesignRecord, DesignRecords, Field, FieldValue, Name, NodeKey, Scalar,
    Typed, ENUMERATION, PLAIN_INTEGER, PLAIN_REAL, QUANTITY, STRING,
};
use super::{ProxyRecord, StoredRun};
use crate::container::{InnerDir, OuterContainerDeclaration};
use crate::entity_table;
use crate::wire::stored_identity::StoredIdentity;

/// The container of the design of a part.
const PART_CONTAINER: &str = "CATPrtCont";
/// The container of the materials of a document.
const MATERIAL_CONTAINER: &str = "CATMaterialCont";
/// The container of the assembly constraints of a product.
const CONSTRAINT_CONTAINER: &str = "CATMechProdCont";
/// The container of the connector proxies of a product.
const PROXY_CONTAINER: &str = "CATCtorProxyCont";
/// The inline record lead and class names of a connector proxy.
const PROXY_LEAD: u8 = 0x08;
const PROXY_CLASS: &str = "CATAsmCstProxy";
const PROXY_SECOND: &str = "AsmCstProxy";

const CATALOG_OPENING: [&str; 4] = ["CATCatalogManager", "catalogManager", "catalogLinks", ""];
/// The field token of the empty entry of [`CATALOG_OPENING`].
const NO_LAYOUT: u8 = 0x37;
/// The most entries that the count of a catalog can state.
const CATALOG_ENTRIES: usize = 5119;

const ENTITY_TABLE: u8 = 0x05;
const DEFINITION: u8 = 0x06;
const VALUES: u8 = 0x07;
const GRAPH: u8 = 0x08;
const OBJECT: u8 = 0x09;
const PAYLOAD: u8 = 0x0a;
const DISPLAY: u8 = 0x0b;
const CATALOG: u8 = 0x02;

const NULL: u8 = 0xfe;
const ITEMS: u8 = 0x81;
const NO_SELECTOR: u8 = 0x81;
const ONE: u8 = 0xc4;
const LIST: u8 = 0xe4;
const IDENTITY_SLOT: u8 = 0x04;
const OWNER_SLOT: u8 = 0x10;
const IDENTITY_MARKER: u8 = 0x00;

const OCTETS_KIND: u8 = 0x0a;
const LOCAL_IDENTITY: [u8; 3] = [0xe8, 0x01, 0x6f];

/// The class of a location that is one node, and the class that stores a
/// location as a text and a list, with its fields.
const LOCATION_NODE: &str = "BrpLocation";
const LOCATION: &str = "ShortBrpLocation";
const LABEL: &str = "_Label";
const ENTITIES: &str = "_SpecList";
/// The letter of a node whose key has no reading.
const UNREAD: char = 'T';
/// The field that has the key of a [`LOCATION_NODE`].
const NODE_NAME: &str = "_Name";

// resource-cap: MAX_LOCATION_DEPTH = 2
const MAX_LOCATION_DEPTH: usize = 32;
// resource-cap: MAX_LOCATION_NODES = 2
const MAX_LOCATION_NODES: usize = 1024;
// resource-cap: MAX_LOCATION_NODES_PER_RECORD = 4
const MAX_LOCATION_NODES_PER_RECORD: usize = 64;

/// A file, and after its end the runs of its part and its materials as object
/// graphs.
pub(crate) struct DesignSource<'a> {
    bytes: Cow<'a, [u8]>,
    /// The start of each restated stream, and the catalog offset of its run.
    streams: Vec<(u64, u64)>,
}

impl<'a> DesignSource<'a> {
    pub(crate) fn new(
        ctx: &DecodeContext<'_>,
        data: &'a [u8],
        runs: &[StoredRun<'_>],
        outer: Option<(&InnerDir, &[OuterContainerDeclaration])>,
    ) -> Result<Self, CodecError> {
        let mut source = Self {
            bytes: Cow::Borrowed(data),
            streams: Vec::new(),
        };
        for run in designs(ctx, data, runs, outer)? {
            let restated = run
                .proxy_records()
                .filter(|proxies| !proxies.is_empty())
                .and_then(restate_proxies)
                .or_else(|| run.records().and_then(restate))
                .zip(run.catalog_offset());
            let Some((stream, run)) = restated else {
                continue;
            };
            let copied = if source.streams.is_empty() {
                data.len()
            } else {
                0
            };
            ctx.retain_bytes(
                u64_from_index(copied) + u64_from_index(stream.len()),
                "restate a CATIA legacy design run",
            )?;
            source
                .streams
                .push((u64_from_index(source.bytes.len()), u64_from_index(run)));
            source.bytes.to_mut().extend(stream);
        }
        Ok(source)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The catalog offset of the run that the object graph at `offset`
    /// restates. `None` for a graph that the file stores.
    pub(crate) fn run_of(&self, offset: u64) -> Option<u64> {
        let next = self.streams.partition_point(|(start, _)| *start <= offset);
        Some(self.streams.get(next.checked_sub(1)?)?.1)
    }
}

/// The runs restated as object graphs: the part run, the materials, and when
/// the document has no part run, the product structure run, the assembly
/// constraints, and the connector proxies.
fn designs<'r, 'a>(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    runs: &'r [StoredRun<'a>],
    outer: Option<(&InnerDir, &[OuterContainerDeclaration])>,
) -> Result<Vec<&'r StoredRun<'a>>, CodecError> {
    let container_of = |run: &StoredRun<'a>| {
        outer
            .and_then(|(directory, declared)| run.container(directory, declared))
            .map(|container| container.class_name.as_str())
    };
    let held = |class: &str| {
        runs.iter()
            .filter(|run| container_of(run) == Some(class))
            .collect::<Vec<_>>()
    };
    let has_entity_table =
        || -> Result<bool, CodecError> { Ok(!entity_table::parse_runs(ctx, data)?.is_empty()) };
    let mut selected = held(PART_CONTAINER);
    if selected.is_empty() {
        selected = runs
            .iter()
            .filter(|run| run.records().is_some_and(DesignRecords::hold_a_part_root))
            .collect();
        if !selected.is_empty() && has_entity_table()? {
            selected.clear();
        }
    }
    if selected.len() != 1 {
        selected.clear();
    }
    let has_part = !selected.is_empty();
    selected.extend(held(MATERIAL_CONTAINER));
    if !has_part {
        let product = runs.iter().find(|run| {
            run.records()
                .is_some_and(DesignRecords::holds_product_definition)
        });
        let push_unique = |out: &mut Vec<&'r StoredRun<'a>>, run: &'r StoredRun<'a>| {
            if !out.iter().any(|existing| std::ptr::eq(*existing, run)) {
                out.push(run);
            }
        };
        if let Some(product) = product {
            push_unique(&mut selected, product);
        }
        for run in runs {
            let class = container_of(run);
            if matches!(class, Some(CONSTRAINT_CONTAINER | PROXY_CONTAINER))
                || run
                    .records()
                    .is_some_and(DesignRecords::holds_constraint_records)
                || run.proxy_records().is_some()
            {
                push_unique(&mut selected, run);
            }
        }
    }
    Ok(selected)
}

/// The records of `design` as one entity table, one object graph, one value
/// block, and one catalog. `None` for a run whose names are more than one catalog can have.
fn restate(design: &DesignRecords<'_>) -> Option<Vec<u8>> {
    (!design.records.is_empty()).then_some(())?;
    let mut names = Names::new();
    let mut locations = Locations::new(&design.records);
    let product_catalog = product_catalog(&design.records);
    let mut entities = Vec::new();
    let mut objects = Vec::new();
    for record in &design.records {
        let location = locations.of(record);
        entities.extend(entity(record, location.as_ref(), &mut names)?);
        objects.extend(object(
            record,
            location.as_ref(),
            product_catalog,
            &mut names,
        )?);
    }
    let mut stream = entities;
    stream.push(0xde);
    stream.extend(framed(GRAPH, &objects)?);
    if design
        .records
        .iter()
        .any(|record| !record.display.is_empty())
    {
        let mut groups = Vec::new();
        for record in &design.records {
            groups.extend(display(&record.display, &mut names)?);
        }
        stream.extend(framed(DISPLAY, &groups)?);
        stream.push(NULL);
    }
    stream.extend(names.catalog()?);
    Some(stream)
}

/// The inline connector proxies of a legacy `CATCtorProxyCont` run as one
/// entity table, one object graph, and one catalog.
fn restate_proxies(proxies: &[ProxyRecord<'_>]) -> Option<Vec<u8>> {
    (!proxies.is_empty()).then_some(())?;
    let mut names = Names::new();
    let class = names.token(PROXY_CLASS);
    let second = names.token(PROXY_SECOND);
    let mut entities = Vec::new();
    let mut objects = Vec::new();
    for proxy in proxies {
        let mut body = Vec::new();
        body.push(PROXY_LEAD);
        body.extend(class);
        body.extend(second);
        body.extend([NO_SELECTOR, NO_SELECTOR, 0xea]);
        body.extend(proxy.entity_id.to_le_bytes());
        match proxy.element {
            Some(bytes) => {
                body.extend([NO_SELECTOR, 0xe5]);
                body.extend(length(bytes.len())?);
                body.extend_from_slice(bytes);
            }
            None => body.push(NULL),
        }
        body.push(NO_SELECTOR);
        body.extend_from_slice(proxy.point);
        entities.extend(framed(ENTITY_TABLE, &body)?);
        let mut obj = vec![0];
        obj.extend(framed(PAYLOAD, &[NULL])?);
        objects.extend(framed(OBJECT, &obj)?);
    }
    let mut stream = entities;
    stream.push(0xde);
    stream.extend(framed(GRAPH, &objects)?);
    stream.extend(names.catalog()?);
    Some(stream)
}

/// The catalog document of a product run, when the run holds a product
/// definition.
#[derive(Clone, Copy)]
enum ProductCatalog {
    Known([u8; 16]),
    Unknown,
}

/// The document that defines the catalog classes of a product run, when the
/// run holds a product definition.
fn product_catalog(records: &[DesignRecord<'_>]) -> Option<ProductCatalog> {
    let root = records
        .iter()
        .find(|record| is_product_definition(record))?;
    let catalog = match root.object.as_ref()?.class {
        Some(Reference::Document(link)) => StoredIdentity::read(link)
            .map_or(ProductCatalog::Unknown, |identity| {
                ProductCatalog::Known(identity.document)
            }),
        _ => ProductCatalog::Unknown,
    };
    Some(catalog)
}

/// `7C <kind> <length:u32le> <body>`, with the length of the whole frame.
fn framed(kind: u8, body: &[u8]) -> Option<Vec<u8>> {
    const HEADER: usize = 6;
    let mut frame = vec![0x7c, kind];
    frame.extend(length(HEADER.checked_add(body.len())?)?);
    frame.extend_from_slice(body);
    Some(frame)
}

fn length(length: usize) -> Option<[u8; 4]> {
    Some(u32::try_from(length).ok()?.to_le_bytes())
}

/// The shortest entity-identity token of `value`.
fn identity(value: u32) -> Vec<u8> {
    let [low, page, ..] = value.to_le_bytes();
    match value {
        0..=79 => vec![0x81 + low],
        80..=5119 => vec![0xd1 + page, low],
        _ => {
            let mut token = vec![0x80];
            token.extend(value.to_le_bytes());
            token
        }
    }
}

fn count(items: usize) -> Option<Vec<u8>> {
    let mut token = identity(u32::try_from(items).ok()?);
    token.push(ITEMS);
    Some(token)
}

/// The entries of the catalog.
struct Names {
    entries: Vec<String>,
    places: HashMap<String, u32>,
    /// The one-based ordinal of the last entry.
    last: u32,
}

impl Names {
    fn new() -> Self {
        let mut names = Self {
            entries: Vec::new(),
            places: HashMap::new(),
            last: 0,
        };
        for name in CATALOG_OPENING {
            names.place(name);
        }
        names
    }

    /// The one-based ordinal of the entry `name`.
    fn place(&mut self, name: &str) -> u32 {
        if let Some(place) = self.places.get(name) {
            return *place;
        }
        self.entries.push(name.to_owned());
        self.last += 1;
        self.places.insert(name.to_owned(), self.last);
        self.last
    }

    /// The wide field token of `name`.
    fn token(&mut self, name: &str) -> [u8; 5] {
        let [a, b, c, d] = self.place(name).to_le_bytes();
        [0x32, a, b, c, d]
    }

    fn catalog(&self) -> Option<Vec<u8>> {
        (self.entries.len() <= CATALOG_ENTRIES).then_some(())?;
        // The count is one more than the entries, in a token whose value is one
        // less than the same token of an identity.
        let mut body = identity(self.last);
        for entry in &self.entries {
            match u8::try_from(entry.len() + 1) {
                Ok(length) => body.push(length),
                Err(_) => {
                    body.push(0);
                    body.extend(length(entry.len())?);
                }
            }
            body.extend_from_slice(entry.as_bytes());
        }
        framed(CATALOG, &body)
    }
}

fn text(name: Name<'_>) -> Option<Cow<'_, str>> {
    name.bytes().map(String::from_utf8_lossy)
}

/// `7C05 <length> <lead> 7C06 <length> <definition> 7C07 <length> <properties>
/// <value>`. The lead is `02` for a value record and `00` for another.
fn entity(
    record: &DesignRecord<'_>,
    location: Option<&Location>,
    names: &mut Names,
) -> Option<Vec<u8>> {
    let (class, second) = match (&record.class, record.value_name) {
        (_, Some(name)) => (
            record.typed().map_or(name, |typed| value_class(&typed)),
            record.text("name").unwrap_or(name),
        ),
        (Some(head), None) => (class_of(record, &head.name), head.name.as_str()),
        (None, None) => ("", ""),
    };
    let class = if location.is_some() { LOCATION } else { class };
    let mut definition = Vec::new();
    if class.is_empty() {
        definition.push(0x01);
    } else {
        let flags = if record.value_name.is_some() { 0 } else { 0x08 };
        definition.extend([0x00, flags]);
        definition.extend(names.token(class));
        definition.extend(names.token(if second.is_empty() { class } else { second }));
    }
    definition.push(0xea);
    definition.extend(record.entity_id.to_le_bytes());
    let mut properties = Vec::new();
    for field in &record.fields {
        properties.extend(property(field, names)?);
    }
    if let Some(location) = location {
        properties.extend(names.token(LABEL));
        properties.extend([NO_SELECTOR, 0xe8, LIST, OCTETS_KIND, NO_LAYOUT]);
        properties.extend(count(location.label.len())?);
        properties.extend_from_slice(location.label.as_bytes());
        properties.push(NULL);
    }
    let mut body = vec![if record.value_name.is_some() { 2 } else { 0 }];
    body.extend(framed(DEFINITION, &definition)?);
    body.extend(framed(VALUES, &properties)?);
    if let Some(typed) = record.value_name.and(record.typed()) {
        body.extend([NO_SELECTOR, typed.kind, 0x81]);
        body.extend(names.token(class));
        if let Some(value) = typed.value {
            body.extend(scalar(value, names));
        }
    }
    framed(ENTITY_TABLE, &body)
}

/// The class of a record: the one that its type states, or else its name.
fn class_of<'r>(record: &'r DesignRecord<'_>, name: &'r str) -> &'r str {
    match record.object.as_ref().and_then(|object| object.class) {
        Some(Reference::Document(link)) => classes::named(link).unwrap_or(name),
        _ => name,
    }
}

/// The class of a value record: the name of its type, or the one of its kind.
fn value_class<'r>(typed: &Typed<'r>) -> &'r str {
    match (typed.kind, typed.name()) {
        (PLAIN_REAL, _) | (QUANTITY, None) => "Real",
        (PLAIN_INTEGER, _) | (ENUMERATION, None) => "Integer",
        (STRING, _) => "String",
        (_, Some(name)) => name,
        (_, None) => "Unread",
    }
}

fn scalar(value: Scalar<'_>, names: &mut Names) -> Vec<u8> {
    match value {
        Scalar::Real(value) => real(value),
        Scalar::Integer(value) => identity(value.cast_unsigned()),
        Scalar::Text(name) => {
            text(name).map_or_else(|| vec![NULL], |name| names.token(&name).to_vec())
        }
    }
}

fn real(value: f64) -> Vec<u8> {
    if !value.is_finite() {
        return vec![NULL];
    }
    let mut token = vec![0xe6];
    token.extend(value.to_le_bytes());
    token
}

/// `<name> 81 E8 <flags> <kind> <layout> <value> FE`. A field without a value
/// has a null in its place. A field without a name is left out.
fn property(field: &Field<'_>, names: &mut Names) -> Option<Vec<u8>> {
    let Some(role) = text(field.role) else {
        return Some(Vec::new());
    };
    let mut items = Vec::new();
    let (list, length) = match &field.value {
        FieldValue::Integers(values) => {
            for value in values {
                items.extend(identity(value.cast_unsigned()));
            }
            (true, values.len())
        }
        FieldValue::Integer(value) => {
            items.extend(identity(value.cast_unsigned()));
            (false, 1)
        }
        FieldValue::Reals(values) => {
            for value in values {
                items.extend(real(*value));
            }
            (field.is_list(), values.len())
        }
        FieldValue::Texts(texts) => {
            for text in texts {
                items.extend(scalar(Scalar::Text(*text), names));
            }
            (field.is_list(), texts.len())
        }
        FieldValue::Octets(octets) => {
            items.extend_from_slice(octets);
            (true, octets.len())
        }
        FieldValue::Identity(bytes) => {
            items.extend(identity_item(Some(*bytes))?);
            (false, 1)
        }
        FieldValue::Identities(values) => {
            for value in values {
                items.extend(identity_item(*value)?);
                items.push(NO_SELECTOR);
            }
            (true, values.len())
        }
        FieldValue::Other => (false, 0),
    };
    let mut property = names.token(&role).to_vec();
    let flags = if list { LIST } else { ONE };
    property.extend([NO_SELECTOR, 0xe8, flags, field.kind, NO_LAYOUT]);
    if list {
        property.extend(count(length)?);
    } else if length == 0 {
        property.push(NULL);
    }
    property.extend(items);
    property.push(NULL);
    Some(property)
}

/// `7C09 <length> <head> 7C0A <length> (<field> <value>)* FE`, whose head has
/// the persistent identity (when the record states a prototype or a product
/// component class) and the owner.
fn object(
    record: &DesignRecord<'_>,
    location: Option<&Location>,
    product_catalog: Option<ProductCatalog>,
    names: &mut Names,
) -> Option<Vec<u8>> {
    let object = record.object.as_ref();
    let mut body = Vec::new();
    let persistent = object.and_then(|object| {
        if let Some(prototype) = object.prototype {
            return Some(prototype);
        }
        let catalog = product_catalog?;
        object.owner?;
        match object.class? {
            entity @ Reference::Entity(_) => Some(entity),
            doc @ Reference::Document(link) => {
                let stored = StoredIdentity::read(link)?;
                matches!(catalog, ProductCatalog::Known(doc) if doc != stored.document)
                    .then_some(doc)
            }
            Reference::Identifier(_) => None,
        }
    });
    let mut lead = 0_u8;
    let mut head = Vec::new();
    if let Some(persistent) = persistent {
        lead |= IDENTITY_SLOT;
        head.push(IDENTITY_MARKER);
        head.extend(head_reference(persistent)?);
    }
    if let Some(Reference::Entity(owner)) = object.and_then(|object| object.owner) {
        lead |= OWNER_SLOT;
        head.extend(identity(owner));
    }
    body.push(lead);
    body.extend(head);
    let mut payload = Vec::new();
    if let Some(location) = location {
        payload.extend(names.token(ENTITIES));
        payload.extend(count(location.entities.len())?);
        for entity in &location.entities {
            payload.extend(identity(*entity));
            payload.push(NO_SELECTOR);
        }
    } else {
        for (name, value) in object.map_or(&[][..], |object| &object.fields) {
            payload.extend(names.token(&String::from_utf8_lossy(name)));
            payload.extend(self::value(value, names)?);
        }
    }
    payload.push(NULL);
    body.extend(framed(PAYLOAD, &payload)?);
    framed(OBJECT, &body)
}

fn value(value: &Value<'_>, names: &mut Names) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    match value {
        Value::One(item) => {
            if item.field.is_some() {
                bytes.push(0xfd);
            }
            bytes.extend(member(*item, names)?);
        }
        Value::List(items) => {
            bytes.extend(count(items.len())?);
            for item in items {
                match item {
                    Some(item) => {
                        if item.field.is_some() {
                            bytes.push(0x09);
                        }
                        bytes.extend(member(*item, names)?);
                    }
                    None => bytes.extend(identity(0)),
                }
                bytes.push(NO_SELECTOR);
            }
        }
    }
    Some(bytes)
}

fn identity_item(bytes: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut item = vec![NO_SELECTOR];
    match bytes {
        Some(bytes) => {
            item.push(0xe5);
            item.extend(length(bytes.len())?);
            item.extend_from_slice(bytes);
        }
        None => item.extend_from_slice(&LOCAL_IDENTITY),
    }
    Some(item)
}

fn head_reference(reference: Reference<'_>) -> Option<Vec<u8>> {
    let mut token = Vec::new();
    match reference {
        Reference::Entity(entity) => token.extend(identity(entity)),
        Reference::Document(link) => {
            token.push(0xe5);
            token.extend(length(link.len())?);
            token.extend_from_slice(link);
            token.extend(identity(0));
        }
        Reference::Identifier(bytes) if bytes.len() == 16 => {
            token.push(0xf6);
            token.extend_from_slice(bytes);
            token.extend(identity(0));
        }
        Reference::Identifier(_) => {
            token.extend([0xe5, 0, 0, 0, 0]);
            token.extend(identity(0));
        }
    }
    Some(token)
}

/// `(E5 <length:u32le> <identity>)? <entity> <field>?`.
fn member(item: Item<'_>, names: &mut Names) -> Option<Vec<u8>> {
    let external = |link: &[u8]| {
        let mut token = vec![0xe5];
        token.extend(length(link.len())?);
        token.extend_from_slice(link);
        token.extend(identity(0));
        Some(token)
    };
    let mut token = match item.reference {
        Reference::Entity(entity) => identity(entity),
        Reference::Document(link) => external(link)?,
        Reference::Identifier(_) => external(&[])?,
    };
    if let Some(field) = item.field {
        token.extend(names.token(&String::from_utf8_lossy(field)));
    }
    Some(token)
}

/// `<count> (<name> <value>){count}`. A value that is not inline has a null in
/// its place.
fn display(properties: &[DisplayProperty<'_>], names: &mut Names) -> Option<Vec<u8>> {
    let mut group = identity(u32::try_from(properties.len()).ok()?);
    for property in properties {
        group.extend(names.token(&String::from_utf8_lossy(property.name)));
        match property.inline {
            Some(bytes) => {
                let code = 0xe7 + u8::try_from(bytes.len()).ok()?;
                group.extend([0x8e, code, 0x84]);
                group.extend_from_slice(bytes);
            }
            None => group.push(NO_SELECTOR),
        }
    }
    Some(group)
}

/// A location as the later store has it: a label `2(E,<key> …)` and the
/// entities of its nodes in the order in which the nodes open.
struct Location {
    label: String,
    entities: Vec<u32>,
}

/// The nodes of the locations of a run.
struct Locations<'r> {
    nodes: HashMap<u32, Node<'r>>,
    /// The nodes that a record which is no node selects.
    selected: HashSet<u32>,
    /// The nodes that further locations can open.
    room: usize,
}

struct Node<'r> {
    /// `None` for faces that merge.
    entity: Option<u32>,
    key: Cow<'r, NodeKey>,
    children: Vec<Option<u32>>,
}

impl<'r> Locations<'r> {
    fn new(records: &'r [DesignRecord<'_>]) -> Self {
        let nodes = records
            .iter()
            .filter_map(|record| Some((record.entity_id, node(record)?)))
            .collect::<HashMap<_, _>>();
        let selected = records
            .iter()
            .filter(|record| !nodes.contains_key(&record.entity_id))
            .filter_map(|record| record.object.as_ref())
            .flat_map(|object| &object.fields)
            .filter_map(|(_, value)| match value {
                Value::One(Item {
                    reference: Reference::Entity(entity),
                    ..
                }) => Some(*entity),
                _ => None,
            })
            .collect();
        Self {
            nodes,
            selected,
            room: records
                .len()
                .checked_mul(MAX_LOCATION_NODES_PER_RECORD)
                .unwrap_or(records.len()),
        }
    }

    /// The location that opens with the node `record`.
    fn of(&mut self, record: &DesignRecord<'_>) -> Option<Location> {
        self.selected.contains(&record.entity_id).then_some(())?;
        let limit = self.room.min(MAX_LOCATION_NODES);
        let mut room = limit;
        let location = self.opened(record.entity_id, &mut room);
        self.room -= limit - room;
        location
    }

    /// The location that opens with the node `root`. Each node that opens takes
    /// one place of `room`.
    fn opened(&self, root: u32, room: &mut usize) -> Option<Location> {
        enum Step {
            Open(u32),
            Close,
        }
        *room = room.checked_sub(1)?;
        let mut label = "2".to_owned();
        let mut entities = Vec::new();
        let mut depth = 0;
        let mut steps = vec![Step::Open(root)];
        while let Some(step) = steps.pop() {
            let Step::Open(id) = step else {
                label.push(')');
                depth -= 1;
                continue;
            };
            let node = self.nodes.get(&id)?;
            *room = room.checked_sub(node.children.len())?;
            depth += 1;
            (depth <= MAX_LOCATION_DEPTH).then_some(())?;
            label.push('(');
            match (node.entity, &*node.key) {
                (Some(entity), key) => {
                    entities.push(entity);
                    match key {
                        NodeKey::None => label.push('E'),
                        NodeKey::Text(key) if !key.contains(['(', ')', '#']) => {
                            label.push_str("E,");
                            label.push_str(key);
                        }
                        NodeKey::Text(_) | NodeKey::Numbers => label.push(UNREAD),
                    }
                }
                (None, NodeKey::None) => label.push('S'),
                (None, _) => label.push(UNREAD),
            }
            steps.push(Step::Close);
            for child in node.children.iter().rev() {
                steps.push(Step::Open((*child)?));
            }
        }
        Some(Location { label, entities })
    }
}

fn node<'r>(record: &'r DesignRecord<'_>) -> Option<Node<'r>> {
    let object = record.object.as_ref()?;
    let listed = |role: &str| {
        let field = object
            .fields
            .iter()
            .find(|(name, _)| *name == role.as_bytes());
        let items = match field {
            Some((_, Value::One(item))) => vec![Some(*item)],
            Some((_, Value::List(items))) => items.clone(),
            None => Vec::new(),
        };
        let entity = |item: Option<Item<'_>>| match item?.reference {
            Reference::Entity(entity) => Some(entity),
            Reference::Document(_) | Reference::Identifier(_) => None,
        };
        items.into_iter().map(entity).collect::<Vec<_>>()
    };
    let key = match &record.key {
        Some(key) => Cow::Borrowed(key),
        None => {
            let class = &record.class.as_ref()?.name;
            (class_of(record, class) == LOCATION_NODE).then_some(())?;
            Cow::Owned(match record.field(NODE_NAME).map(|field| &field.value) {
                Some(FieldValue::Octets(octets)) => NodeKey::read(octets)?,
                _ => NodeKey::None,
            })
        }
    };
    let entity = match listed(NODE_ENTITY).as_slice() {
        [] => None,
        [entity] => *entity,
        _ => return None,
    };
    Some(Node {
        entity,
        key,
        children: listed(NODE_CHILDREN),
    })
}

#[cfg(test)]
mod tests;
