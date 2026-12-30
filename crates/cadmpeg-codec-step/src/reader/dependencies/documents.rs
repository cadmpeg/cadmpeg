// SPDX-License-Identifier: Apache-2.0
//! The documents that product data refers to, by the CAx-IF Recommended
//! Practices for External References 3.1. The file that gives the shape of a
//! part becomes the storage of its product definition; each other document is
//! a source attribute of the definition.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::ids::{self, key_word, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::super::claims::Claims;
use super::super::management::product_targets;
use super::super::product::{
    definition_representations, document_definition_id, product_definition_parameters, ProductData,
    PRODUCT_DEFINITION_FORMATION_TYPES,
};
use super::super::user_attributes::record_name;
use super::super::{named_parameter, representation, RecordExt, StageOutcome, ValueExt};
use super::source_text;

const DOCUMENTS: [&str; 2] = ["DOCUMENT", "DOCUMENT_FILE"];
const REFERENCES: [&str; 2] = ["DOCUMENT_REFERENCE", "APPLIED_DOCUMENT_REFERENCE"];
const IDENTIFICATIONS: [&str; 2] = [
    "IDENTIFICATION_ASSIGNMENT",
    "APPLIED_IDENTIFICATION_ASSIGNMENT",
];
const EXTERNAL_IDENTIFICATIONS: [&str; 3] = [
    "IDENTIFICATION_ASSIGNMENT",
    "EXTERNAL_IDENTIFICATION_ASSIGNMENT",
    "APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT",
];
const EQUIVALENCES: [&str; 2] = [
    "DOCUMENT_PRODUCT_ASSOCIATION",
    "DOCUMENT_PRODUCT_EQUIVALENCE",
];
const ASSOCIATED_DOCUMENTS: [&str; 2] = [
    "PRODUCT_DEFINITION",
    "PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS",
];
const EXTERNAL_DEFINITION: &str = "external definition";
const EQUIVALENCE_NAME: &str = "equivalence";
/// The start of each type name of a document that stands for a product.
const CONTROLLED_DOCUMENT: &str = "configuration controlled document";
const LOCATION_ROLE: &str = "external document id and location";
const SEPARATORS: [char; 2] = ['/', '\\'];

/// The way a file gives the shape of a part, in order of preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ShapeRoute {
    ExternalDefinition,
    Reference,
    Equivalence,
}

/// Records whose facts a document states, once every item they apply to is
/// carried.
struct Support {
    records: Vec<u64>,
    items: Vec<u64>,
}

#[derive(Default)]
struct Document {
    is_file: bool,
    id: Option<String>,
    name: Option<String>,
    description: Option<String>,
    kind: Option<String>,
    kind_record: Option<u64>,
    representation: Option<String>,
    location: Option<String>,
    version: Option<String>,
    supports: Vec<Support>,
}

impl Document {
    fn path(&self) -> Option<&str> {
        self.location.as_deref().or(self.id.as_deref())
    }

    /// The practice repeats the file name as the identifier of a file that
    /// has no identifier of its own.
    fn own_id(&self) -> Option<&str> {
        let path = self.path()?;
        self.id
            .as_deref()
            .filter(|id| *id != path && *id != file_name(path))
    }

    fn may_hold_a_shape(&self) -> bool {
        let is = |value: &Option<String>, word: &str| {
            value
                .as_deref()
                .is_some_and(|value| value.to_ascii_lowercase().contains(word))
        };
        self.is_file
            && self.path().is_some()
            && !is(&self.representation, "physical")
            && !is(&self.kind, "drawing")
            && !is(&self.kind, "specification")
    }
}

/// The document product that a `DOCUMENT` stands for.
struct Equivalence {
    /// The record, where it states only the equivalence.
    record: Option<u64>,
    file: u64,
    version: Option<String>,
}

struct Link {
    source_record: u64,
    step: u64,
    definition: ProductDefinitionId,
    document: u64,
    shape: Option<ShapeRoute>,
    source: Option<String>,
    role: Option<String>,
    version: Option<String>,
    records: Vec<u64>,
}

impl Link {
    fn version<'a>(&'a self, document: &'a Document) -> Option<&'a str> {
        document.version.as_deref().or(self.version.as_deref())
    }

    fn storage(&self, document: &Document) -> ExternalDocument {
        ExternalDocument {
            path: document.path().and_then(NonBlankString::new),
            document_id: document.own_id().and_then(NonBlankString::new),
            version: self.version(document).and_then(NonBlankString::new),
            ..ExternalDocument::default()
        }
    }

    /// Whether the link states a fact that `Storage::External` does not mean:
    /// the needed digital file with the geometry of the part.
    fn says_more_than_storage(&self, document: &Document) -> bool {
        let beyond = |value: &Option<String>, implied: &str| {
            value
                .as_deref()
                .is_some_and(|value| !value.eq_ignore_ascii_case(implied))
        };
        document.name.is_some()
            || document.description.is_some()
            || self.source.is_some()
            || beyond(&self.role, "mandatory")
            || beyond(&document.representation, "digital")
            || beyond(&document.kind, "geometry")
    }

    fn values(&self, document: &Document) -> Vec<Option<AttributeValue>> {
        [
            document.id.as_deref(),
            document.name.as_deref(),
            document.description.as_deref(),
            document.kind.as_deref(),
            document.representation.as_deref(),
            document.location.as_deref(),
            self.version(document),
            self.source.as_deref(),
            self.role.as_deref(),
        ]
        .into_iter()
        .map(|value| value.map(|value| AttributeValue::String(value.to_owned())))
        .collect()
    }
}

struct Reader<'a> {
    exchange: &'a Exchange,
    losses: Vec<LossNote>,
}

pub(super) fn decode(
    exchange: &Exchange,
    product: &ProductData,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    admitted_ir_entities: &mut u64,
) -> Result<StageOutcome<()>, CodecError> {
    let mut reader = Reader {
        exchange,
        losses: Vec::new(),
    };
    let mut notes = BTreeSet::new();
    let documents = reader.documents();
    let mut links = Vec::new();
    if !documents.is_empty() {
        reader.references(product, &documents, &mut links, &mut notes);
        reader.external_definitions(product, &documents, &mut links);
        reader.constituents(product, &documents, &mut links);
    }
    let mut losses = reader.losses;
    let stored = store(&links, &documents, ir, &mut losses);
    losses.extend(
        product
            .without_body
            .iter()
            .filter(|(definition, _)| !stored.contains_key(definition))
            .map(|(_, loss)| loss.clone()),
    );

    let mut claims = Claims::default();
    let mut carried = BTreeSet::new();
    for link in &links {
        let document = &documents[&link.document];
        carried.insert(link.document);
        claims.extend(link.records.iter().copied());
        if stored.get(&link.step) == Some(&link.document) && !link.says_more_than_storage(document)
        {
            continue;
        }
        ctx.charge_entities(1, "step_document_reference_decode")?;
        *admitted_ir_entities = admitted_ir_entities
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("admitted IR entity count overflow"))?;
        ir.model.attributes.push(SourceAttribute {
            values: link.values(document),
            ..SourceAttribute::new(
                AttributeId::from(ids::data(
                    kind!("document_reference"),
                    IdentityKey::from(link.source_record)
                        .dash(key_word!("definition"))
                        .dash(link.step),
                )),
                AttributeTarget::ProductDefinition(link.definition.clone()).into(),
                "document_reference".to_owned(),
            )
        });
    }
    for id in &carried {
        claims.insert(*id);
        for support in &documents[id].supports {
            if support.items.iter().all(|item| carried.contains(item)) {
                claims.extend(support.records.iter().copied());
            }
        }
    }
    Ok(StageOutcome {
        value: (),
        claims,
        notes: notes.into_iter().collect(),
        losses,
    })
}

/// Gives each definition that has no content of its own the storage of the
/// file that holds its shape, and returns the document of each.
fn store(
    links: &[Link],
    documents: &BTreeMap<u64, Document>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, u64> {
    let mut stored = BTreeMap::new();
    let mut chosen = BTreeMap::<u64, &Link>::new();
    for link in links.iter().filter(|link| link.shape.is_some()) {
        let best = chosen.entry(link.step).or_insert(link);
        if (link.shape, link.source_record) < (best.shape, best.source_record) {
            *best = link;
        }
    }
    if chosen.is_empty() {
        return stored;
    }
    let held = ir
        .model
        .tessellations
        .iter()
        .filter_map(|mesh| match &mesh.of {
            Meshed::Display { definition } | Meshed::Definition { definition, .. } => {
                Some(definition.clone())
            }
            _ => None,
        })
        .chain(
            ir.design
                .scopes
                .iter()
                .map(|scope| scope.definition.clone()),
        )
        .collect::<HashSet<_>>();
    let positions = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(position, definition)| (definition.id.clone(), position))
        .collect::<HashMap<_, _>>();
    let mut lone_root = None;
    for (step, link) in chosen {
        let Some(&position) = positions.get(&link.definition) else {
            continue;
        };
        let definition = &mut ir.model.product_definitions[position];
        let document = &documents[&link.document];
        if definition.kind == Some(ProductDefinitionKind::Assembly)
            || !definition.occurrences.is_empty()
        {
            losses.push(StepLossCode::ExternalLinkBesideComponents.note(format!(
                "PRODUCT_DEFINITION #{step} has components in this file and also a link to the \
                     external part file '{}'; the components are kept and the link is a source \
                     attribute",
                document.path().unwrap_or_default()
            )));
            continue;
        }
        if !definition.bodies.is_empty() || held.contains(&definition.id) {
            continue;
        }
        if definition.is_root() {
            lone_root = Some((step, definition.id.clone()));
        }
        definition.storage = Storage::External(link.storage(document));
        stored.insert(step, link.document);
    }
    if let Some((step, prototype)) = lone_root {
        let id = OccurrenceId::from(ids::product(
            kind!("occurrence"),
            key_word!("definition").dash(step),
        ));
        let mut root =
            ProductDefinition::root(document_definition_id(), ExternalDocument::default());
        root.occurrences.push(id.clone());
        ir.model.product_definitions.push(root);
        ir.model
            .occurrences
            .push(Occurrence::new(id, prototype, Some(Transform::identity())));
    }
    stored
}

impl Reader<'_> {
    /// A text that states a value: the practice writes `/NULL` for none.
    fn text(&mut self, id: u64, value: Option<&Value>, field: &str) -> Option<String> {
        source_text(self.exchange, value?, &mut self.losses, id, field)
            .filter(|text| !text.trim().is_empty() && text != "/NULL")
    }

    /// The name of a role or type record, and the record where it states
    /// nothing else.
    fn named(&mut self, reference: Option<&Value>, entity: &str) -> (Option<String>, Option<u64>) {
        let Some(id) = reference.and_then(ValueExt::reference) else {
            return (None, None);
        };
        let Some(partial) = self
            .exchange
            .records()
            .get(id)
            .and_then(|record| record.partial(entity))
        else {
            return (None, None);
        };
        let name = self.text(id, partial.parameters.first(), "document role");
        let description = self.text(id, partial.parameters.get(1), "document role description");
        (name, description.is_none().then_some(id))
    }

    fn documents(&mut self) -> BTreeMap<u64, Document> {
        let mut documents = BTreeMap::new();
        for (id, record) in self.exchange.entities_any(&DOCUMENTS) {
            let values = attributes(record, &DOCUMENTS);
            let (kind, _) = self.named(values.get(3).copied(), "DOCUMENT_TYPE");
            let kind_record = values.get(3).and_then(|value| value.reference());
            documents.insert(
                id,
                Document {
                    is_file: record.partial("DOCUMENT_FILE").is_some(),
                    id: self.text(id, values.first().copied(), "document identifier"),
                    name: self.text(id, values.get(1).copied(), "document name"),
                    description: self.text(id, values.get(2).copied(), "document description"),
                    kind,
                    kind_record,
                    supports: vec![Support {
                        records: kind_record.into_iter().collect(),
                        items: Vec::new(),
                    }],
                    ..Document::default()
                },
            );
        }
        if documents.is_empty() {
            return documents;
        }
        for (id, record) in self.exchange.entities("DOCUMENT_REPRESENTATION_TYPE") {
            let document = named_parameter(record, "DOCUMENT_REPRESENTATION_TYPE", 1)
                .and_then(ValueExt::reference)
                .and_then(|document| documents.get_mut(&document));
            let Some(document) = document.filter(|document| document.representation.is_none())
            else {
                continue;
            };
            document.representation = self.text(
                id,
                named_parameter(record, "DOCUMENT_REPRESENTATION_TYPE", 0),
                "document representation type",
            );
            document.supports.push(Support {
                records: vec![id],
                items: Vec::new(),
            });
        }
        self.locations(&mut documents);
        self.versions(&mut documents);
        documents
    }

    fn locations(&mut self, documents: &mut BTreeMap<u64, Document>) {
        let mut assignments = Vec::new();
        for (id, record) in self
            .exchange
            .entities("APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT")
        {
            let values = attributes(record, &EXTERNAL_IDENTIFICATIONS);
            let (role, role_record) = self.named(values.get(1).copied(), "IDENTIFICATION_ROLE");
            let locates = role.as_deref() == Some(LOCATION_ROLE);
            assignments.push((!locates, id, values, role_record.filter(|_| locates)));
        }
        assignments.sort_by_key(|(other_role, id, ..)| (*other_role, *id));
        for (_, id, values, role_record) in assignments {
            let items = references(values.get(3).copied());
            if !items
                .iter()
                .any(|item| documents.get(item).is_some_and(|it| it.location.is_none()))
            {
                continue;
            }
            let name = self.text(id, values.first().copied(), "external file name");
            let source_record = values.get(2).and_then(|value| value.reference());
            let source = source_record.and_then(|id| {
                let record = self.exchange.records().get(id)?;
                self.text(
                    id,
                    named_parameter(record, "EXTERNAL_SOURCE", 0),
                    "external source",
                )
            });
            let (location, reads_source) = located(name, source);
            let mut records = vec![id];
            records.extend(role_record);
            records.extend(source_record.filter(|_| reads_source));
            for item in &items {
                let Some(document) = documents.get_mut(item) else {
                    continue;
                };
                if document.location.is_none() {
                    document.location.clone_from(&location);
                    document.supports.push(Support {
                        records: records.clone(),
                        items: items.clone(),
                    });
                }
            }
        }
    }

    fn versions(&mut self, documents: &mut BTreeMap<u64, Document>) {
        for (id, record) in self.exchange.entities("APPLIED_IDENTIFICATION_ASSIGNMENT") {
            let values = attributes(record, &IDENTIFICATIONS);
            let (role, role_record) = self.named(values.get(1).copied(), "IDENTIFICATION_ROLE");
            if !role.is_some_and(|role| role.eq_ignore_ascii_case("version")) {
                continue;
            }
            let items = references(values.get(2).copied());
            let version = self.text(id, values.first().copied(), "document version");
            for item in &items {
                let Some(document) = documents
                    .get_mut(item)
                    .filter(|document| document.version.is_none())
                else {
                    continue;
                };
                document.version.clone_from(&version);
                document.supports.push(Support {
                    records: std::iter::once(id).chain(role_record).collect(),
                    items: items.clone(),
                });
            }
        }
    }

    /// The document product of each `DOCUMENT` that stands for one, with the
    /// first of its files that can hold a shape, or else its first file.
    fn equivalences(&mut self, documents: &BTreeMap<u64, Document>) -> BTreeMap<u64, Equivalence> {
        let mut equivalences = BTreeMap::new();
        for (id, record) in self.exchange.entities("DOCUMENT_PRODUCT_EQUIVALENCE") {
            let values = attributes(record, &EQUIVALENCES);
            let ends = |index: usize| values.get(index).and_then(|value| value.reference());
            let (Some(document), Some(of)) = (ends(2), ends(3)) else {
                continue;
            };
            let mut files = Vec::new();
            let mut version = None;
            for (definition, record) in self.exchange.entities(ASSOCIATED_DOCUMENTS[1]) {
                let formation = product_definition_parameters(record)
                    .and_then(|parameters| parameters.get(2))
                    .and_then(ValueExt::reference);
                let formation_values = formation
                    .and_then(|formation| self.exchange.records().get(formation))
                    .map(|record| attributes(record, PRODUCT_DEFINITION_FORMATION_TYPES))
                    .unwrap_or_default();
                let master = formation_values.get(2).and_then(|value| value.reference());
                if ![Some(definition), formation, master].contains(&Some(of)) {
                    continue;
                }
                if let Some(formation) = formation.filter(|_| version.is_none()) {
                    version = self.text(
                        formation,
                        formation_values.first().copied(),
                        "document version",
                    );
                }
                files.extend(associated_files(record, documents));
            }
            let file = files
                .iter()
                .find(|file| documents[file].may_hold_a_shape())
                .or(files.first());
            if let Some(&file) = file {
                let name = self.text(id, values.first().copied(), "document equivalence name");
                let description = self.text(
                    id,
                    values.get(1).copied(),
                    "document equivalence description",
                );
                let plain =
                    description.is_none() && name.is_none_or(|name| name == EQUIVALENCE_NAME);
                equivalences.entry(document).or_insert(Equivalence {
                    record: plain.then_some(id),
                    file,
                    version,
                });
            }
        }
        equivalences
    }

    fn references(
        &mut self,
        product: &ProductData,
        documents: &BTreeMap<u64, Document>,
        links: &mut Vec<Link>,
        notes: &mut BTreeSet<String>,
    ) {
        let mut roles = BTreeMap::new();
        for (id, record) in self.exchange.entities("ROLE_ASSOCIATION") {
            let item = named_parameter(record, "ROLE_ASSOCIATION", 1).and_then(ValueExt::reference);
            if let Some(item) = item {
                roles.entry(item).or_insert((id, record));
            }
        }
        let equivalences = self.equivalences(documents);
        let targets = product_targets(self.exchange, product);
        for (id, record) in self.exchange.entities_any(&REFERENCES) {
            let values = attributes(record, &REFERENCES);
            let Some(referred) = values.first().and_then(|value| value.reference()) else {
                continue;
            };
            let Some(stated) = documents.get(&referred) else {
                continue;
            };
            let source = self.text(id, values.get(1).copied(), "document reference source");
            notes.insert(document_note(stated, source.as_deref()));
            let mut records = vec![id];
            let mut role = None;
            if let Some(&(association, record)) = roles.get(&id) {
                let (name, role_record) = self.named(
                    named_parameter(record, "ROLE_ASSOCIATION", 0),
                    "OBJECT_ROLE",
                );
                role = name;
                records.push(association);
                records.extend(role_record);
            }
            let equivalence = equivalences.get(&referred);
            let document = equivalence.map_or(referred, |equivalence| equivalence.file);
            if let Some(equivalence) = equivalence {
                records.extend(equivalence.record);
                let kind = stated.kind.as_deref().unwrap_or(CONTROLLED_DOCUMENT);
                records.extend(
                    stated
                        .kind_record
                        .filter(|_| kind.starts_with(CONTROLLED_DOCUMENT)),
                );
                if stated.id.is_none() && stated.name.is_none() && stated.description.is_none() {
                    records.push(referred);
                }
            }
            let shape = (documents[&document].may_hold_a_shape()
                && !role
                    .as_deref()
                    .is_some_and(|role| role.trim().eq_ignore_ascii_case("informative")))
            .then_some(match equivalence {
                Some(_) => ShapeRoute::Equivalence,
                None => ShapeRoute::Reference,
            });

            let mut linked = BTreeMap::new();
            let mut unlinked = Vec::new();
            for item in references(values.last().copied()) {
                let Some(found) = targets.get(&item) else {
                    unlinked.push(record_name(self.exchange, item));
                    continue;
                };
                for target in found {
                    let direct = product.prototypes_by_definition.contains_key(&item);
                    let (_, shape_of) = linked
                        .entry(target.step)
                        .or_insert((target.definition.clone(), false));
                    *shape_of |= direct;
                }
            }
            if linked.is_empty() || !unlinked.is_empty() {
                let items = if unlinked.is_empty() {
                    "it names no item".to_owned()
                } else {
                    format!("no decoded product definition is {}", unlinked.join(", "))
                };
                self.losses
                    .push(StepLossCode::DocumentLinkNotRepresented.note(format!(
                        "document reference #{id} to {} is not represented: {items}",
                        document_name(stated)
                    )));
            }
            links.extend(linked.into_iter().map(|(step, (definition, direct))| Link {
                source_record: id,
                step,
                definition,
                document,
                shape: shape.filter(|_| direct),
                source: source.clone(),
                role: role.clone(),
                version: equivalence.and_then(|equivalence| equivalence.version.clone()),
                records: records.clone(),
            }));
        }
    }

    /// A property named `external definition` states that its document is the
    /// shape representation it relates to.
    fn external_definitions(
        &mut self,
        product: &ProductData,
        documents: &BTreeMap<u64, Document>,
        links: &mut Vec<Link>,
    ) {
        let mut properties = Vec::new();
        for (id, record) in self.exchange.entities("PROPERTY_DEFINITION") {
            let document = named_parameter(record, "PROPERTY_DEFINITION", 2)
                .and_then(ValueExt::reference)
                .filter(|document| documents.contains_key(document));
            let Some(document) = document else {
                continue;
            };
            let name = self.text(
                id,
                named_parameter(record, "PROPERTY_DEFINITION", 0),
                "document property name",
            );
            if name.as_deref() == Some(EXTERNAL_DEFINITION) {
                let description = self.text(
                    id,
                    named_parameter(record, "PROPERTY_DEFINITION", 1),
                    "document property description",
                );
                properties.push((id, document, description.is_none()));
            }
        }
        if properties.is_empty() {
            return;
        }
        let shapes = self
            .exchange
            .entities("PRODUCT_DEFINITION_SHAPE")
            .filter_map(|(id, record)| {
                let definition = named_parameter(record, "PRODUCT_DEFINITION_SHAPE", 2)?;
                Some((id, definition.reference()?))
            })
            .collect();
        let representations = definition_representations(self.exchange, &shapes);
        let relations = representation::of_properties(self.exchange);
        let mut seen = BTreeSet::new();
        for (property, document, plain) in properties {
            for &(relation, representation) in relations.get(&property).into_iter().flatten() {
                let Some(representation) = representation else {
                    continue;
                };
                for (&step, _) in representations
                    .iter()
                    .filter(|(_, shown)| shown.contains(&representation))
                {
                    let Some(definition) = product.prototypes_by_definition.get(&step) else {
                        continue;
                    };
                    if !seen.insert((property, step)) {
                        continue;
                    }
                    links.push(Link {
                        source_record: property,
                        step,
                        definition: definition.clone(),
                        document,
                        shape: documents[&document]
                            .path()
                            .map(|_| ShapeRoute::ExternalDefinition),
                        source: None,
                        role: None,
                        version: None,
                        records: if plain {
                            vec![property, relation]
                        } else {
                            Vec::new()
                        },
                    });
                }
            }
        }
    }

    /// The files that make up a document product.
    fn constituents(
        &self,
        product: &ProductData,
        documents: &BTreeMap<u64, Document>,
        links: &mut Vec<Link>,
    ) {
        for (step, record) in self.exchange.entities(ASSOCIATED_DOCUMENTS[1]) {
            let Some(definition) = product.prototypes_by_definition.get(&step) else {
                continue;
            };
            links.extend(
                associated_files(record, documents)
                    .into_iter()
                    .map(|document| Link {
                        source_record: document,
                        step,
                        definition: definition.clone(),
                        document,
                        shape: None,
                        source: None,
                        role: None,
                        version: None,
                        records: Vec::new(),
                    }),
            );
        }
    }
}

/// The attributes of a record in EXPRESS order: its own list, or the lists of
/// its partial records from the supertype down.
fn attributes<'a>(record: &'a RawRecord, chain: &[&str]) -> Vec<&'a Value> {
    if record.simple_name().is_some() {
        return record.parameters().iter().collect();
    }
    chain
        .iter()
        .filter_map(|name| record.partial(name))
        .flat_map(|partial| &partial.parameters)
        .collect()
}

fn references(items: Option<&Value>) -> Vec<u64> {
    items
        .and_then(ValueExt::list)
        .unwrap_or_default()
        .iter()
        .filter_map(ValueExt::reference)
        .collect()
}

fn associated_files(record: &RawRecord, documents: &BTreeMap<u64, Document>) -> BTreeSet<u64> {
    references(attributes(record, &ASSOCIATED_DOCUMENTS).get(4).copied())
        .into_iter()
        .filter(|document| documents.contains_key(document))
        .collect()
}

fn file_name(path: &str) -> &str {
    path.rsplit(SEPARATORS).next().unwrap_or(path)
}

fn is_absolute(path: &str) -> bool {
    path.starts_with(SEPARATORS) || path.contains("://") || path.as_bytes().get(1) == Some(&b':')
}

/// The path of a file from its name and from its source, which is the folder
/// of the file or, where the name is blank, the file itself; and whether the
/// path states the source.
fn located(name: Option<String>, source: Option<String>) -> (Option<String>, bool) {
    let (name, source) = match (name, source) {
        (Some(name), Some(source)) => (name, source),
        (name, source) => return (name.or(source), true),
    };
    if file_name(&source) == name {
        return (Some(source), true);
    }
    if is_absolute(&name) {
        return (Some(name), false);
    }
    let separator = if source.ends_with(SEPARATORS) {
        ""
    } else if source.contains('\\') && !source.contains('/') {
        "\\"
    } else {
        "/"
    };
    (Some([&source, separator, &name].concat()), true)
}

fn document_name(document: &Document) -> String {
    match (&document.id, &document.name) {
        (Some(id), Some(name)) => format!("{id} ({name})"),
        (Some(name), None) | (None, Some(name)) => name.clone(),
        (None, None) => "unnamed".to_owned(),
    }
}

fn document_note(document: &Document, source: Option<&str>) -> String {
    let mut note = format!(
        "{}{}",
        super::EXTERNAL_DOCUMENT_NOTE_PREFIX,
        document_name(document)
    );
    if let Some(source) = source {
        note.push_str(" from ");
        note.push_str(source);
    }
    note
}

#[cfg(test)]
mod tests;
