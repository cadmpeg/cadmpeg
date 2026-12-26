// SPDX-License-Identifier: Apache-2.0
//! Notes: the `semantic text` properties of parts and shape aspects.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;

use super::super::{
    decode_text, named_parameter, representation, string_text, RecordExt, ValueExt,
};
use super::annotations::{AnnotationDraft, Annotations};
use super::aspects::{unresolved, Aspects};
use super::shape_aspect_parameter;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};
use crate::pmi_words;

/// A property whose representation states the text of a note.
pub(super) struct Property {
    id: u64,
    name: String,
    owner: Option<u64>,
    representations: Vec<(u64, Option<u64>)>,
}

struct Lines {
    representation: u64,
    items: Vec<u64>,
    names: BTreeSet<String>,
    text: String,
}

/// The properties that state notes. The older form of such a property has no
/// name, and is on a `SHAPE_ASPECT` with the description `NOTE`.
pub(super) fn properties(exchange: &Exchange) -> Vec<Property> {
    let mut properties = Vec::new();
    for (id, record) in exchange.entities("PROPERTY_DEFINITION") {
        let Some(partial) = record.partial("PROPERTY_DEFINITION") else {
            continue;
        };
        let name = partial.parameters.first();
        let Some(name) = name.and_then(|name| text(exchange, name, id)) else {
            continue;
        };
        let owner = partial.parameters.get(2).and_then(ValueExt::reference);
        let unnamed = name.trim().is_empty() && owner.is_some_and(|id| is_note(exchange, id));
        if unnamed || pmi_words::is_semantic_text(&name) {
            properties.push(Property {
                id,
                name,
                owner,
                representations: Vec::new(),
            });
        }
    }
    if properties.is_empty() {
        return properties;
    }
    let mut representations = representation::of_properties(exchange);
    for property in &mut properties {
        property.representations = representations.remove(&property.id).unwrap_or_default();
    }
    properties.retain(|property| {
        pmi_words::is_semantic_text(&property.name)
            || property.representations.iter().any(|(_, representation)| {
                let record = representation.and_then(|id| exchange.records().get(id));
                let mut items = record.and_then(representation::items).into_iter().flatten();
                items.any(|item| {
                    let item = exchange.records().get(item);
                    item.is_some_and(|item| item.partial(TEXT_ITEM).is_some())
                })
            })
    });
    properties
}

const TEXT_ITEM: &str = "DESCRIPTIVE_REPRESENTATION_ITEM";

fn text(exchange: &Exchange, value: &Value, id: u64) -> Option<String> {
    string_text(exchange, value, id, "property").ok().flatten()
}

fn is_note(exchange: &Exchange, aspect: u64) -> bool {
    let record = exchange.records().get(aspect);
    let record = record.filter(|record| record.partial("SHAPE_ASPECT").is_some());
    record
        .and_then(|record| shape_aspect_parameter(record, 1))
        .and_then(|description| text(exchange, description, aspect))
        .is_some_and(|description| description.trim().eq_ignore_ascii_case("NOTE"))
}

pub(super) struct Reader<'a, 'x> {
    pub(super) exchange: &'a Exchange,
    pub(super) by_shape: &'a BTreeMap<u64, ProductDefinitionId>,
    pub(super) by_definition: &'a BTreeMap<u64, ProductDefinitionId>,
    pub(super) aspects: &'a mut Aspects<'x>,
    pub(super) typed: &'a mut HashSet<u64>,
    pub(super) losses: &'a mut Vec<LossNote>,
}

impl Reader<'_, '_> {
    pub(super) fn read(
        mut self,
        properties: Vec<Property>,
        ir: &mut CadIr,
        annotations: &mut Annotations,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        let mut read = BTreeMap::new();
        let mut ordered = Vec::new();
        for property in properties {
            let id = property.id;
            let lines = match self.lines(&property, ctx)? {
                Ok(lines) => lines,
                Err(why) => {
                    self.losses.push(
                        StepLossCode::PmiNoteUnread
                            .note(format!("the note of property #{id} is not read: {why}")),
                    );
                    continue;
                }
            };
            let mut names = lines.names.iter();
            let name = names.next().filter(|_| names.next().is_none());
            if let Some(dimension) = name.filter(|name| pmi_words::is_dimension_label(name)) {
                self.losses.push(StepLossCode::PmiDimensionTextUnread.note(format!(
                    "the semantic text of property #{id} is not read: its items are the parts of the dimension '{dimension}' and not the lines of a note"
                )));
                continue;
            }
            if lines.items.len() > 1 {
                ordered.push(format!("#{id}"));
            }
            annotations.push(
                ir,
                id,
                AnnotationDraft {
                    name: name.cloned(),
                    targets: self.targets(&property, ctx)?,
                    visible: None,
                    definition: PmiDefinition::Note { text: lines.text },
                },
            );
            self.typed.extend([id, lines.representation]);
            let relations = property.representations.iter();
            self.typed.extend(relations.map(|(relation, _)| *relation));
            if name.is_some() {
                self.typed.extend(lines.items);
            }
            read.insert(id, property.name);
        }
        if !ordered.is_empty() {
            self.losses.push(StepLossCode::PmiNoteLineOrderAssumed.note(format!(
                "the lines of a note are a set of items, and the notes of these properties take them in the order of the file: {}",
                ordered.join(", ")
            )));
        }
        self.claim_general_properties(&read);
        Ok(())
    }

    fn lines(
        &mut self,
        property: &Property,
        ctx: &DecodeContext<'_>,
    ) -> Result<Result<Lines, String>, CodecError> {
        let exchange = self.exchange;
        let records = exchange.records();
        let representations = property.representations.iter();
        let representations = representations
            .map(|(_, representation)| *representation)
            .collect::<BTreeSet<_>>();
        let [Some(representation)] = representations.into_iter().collect::<Vec<_>>()[..] else {
            return Ok(Err(
                "it has no single property definition representation".into()
            ));
        };
        let items = records
            .get(representation)
            .and_then(representation::item_values);
        let items = items.unwrap_or_default();
        ctx.charge_entities(u64_from_index(items.len()), "STEP note lines")?;
        let mut read = Lines {
            representation,
            items: Vec::new(),
            names: BTreeSet::new(),
            text: String::new(),
        };
        for item in items {
            let Some((id, record)) = item
                .reference()
                .and_then(|id| Some((id, records.get(id)?)))
                .filter(|(_, record)| record.partial(TEXT_ITEM).is_some())
            else {
                return Ok(Err("an item of its representation is no text".into()));
            };
            let line = representation::item_value(record, TEXT_ITEM, &[])
                .map_or(Ok(None), |line| {
                    string_text(exchange, line, id, "note text")
                });
            let line = match line {
                Ok(Some(line)) => line,
                Ok(None) => return Ok(Err(format!("its item #{id} states no text"))),
                Err(why) => return Ok(Err(why)),
            };
            let name = self.item_name(record, id);
            ctx.retain_bytes(u64_from_index(line.len() + 1), "STEP note text")?;
            if !read.items.is_empty() {
                read.text.push('\n');
            }
            read.text.push_str(&line);
            read.items.push(id);
            read.names.insert(name);
        }
        if read.text.is_empty() {
            return Ok(Err("it states no text".into()));
        }
        Ok(Ok(read))
    }

    fn item_name(&mut self, record: &RawRecord, id: u64) -> String {
        named_parameter(record, "REPRESENTATION_ITEM", 0)
            .or_else(|| record.simple_name().and_then(|_| record.parameter(0)))
            .and_then(|name| {
                decode_text(
                    self.exchange,
                    name,
                    self.losses,
                    id,
                    "note name",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .unwrap_or_default()
    }

    fn targets(
        &mut self,
        property: &Property,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        let Some(owner) = property.owner else {
            self.losses
                .push(StepLossCode::PmiAspectUnresolved.note(format!(
                    "the note of property #{} names no part and no shape aspect",
                    property.id
                )));
            return Ok(Vec::new());
        };
        if self.aspects.is_aspect(owner) {
            return self.aspects.resolve(owner, ctx);
        }
        let product = self.by_shape.get(&owner);
        let product = product.or_else(|| self.by_definition.get(&owner));
        let target = if let Some(product) = product {
            PmiTarget::Product {
                product: product.clone(),
            }
        } else if let Some(occurrence) = self.aspects.occurrence(owner) {
            PmiTarget::Occurrence { occurrence }
        } else {
            self.losses
                .push(StepLossCode::PmiAspectUnresolved.note(format!(
                    "the note of property #{} names #{owner}, which is no shape aspect and no decoded part or occurrence",
                    property.id
                )));
            unresolved(owner)
        };
        Ok(vec![InstanceTarget::new(target)])
    }

    fn claim_general_properties(&mut self, read: &BTreeMap<u64, String>) {
        let associations = self.exchange.entities("GENERAL_PROPERTY_ASSOCIATION");
        for (association, record) in associations {
            let end = |index| {
                named_parameter(record, "GENERAL_PROPERTY_ASSOCIATION", index)
                    .and_then(ValueExt::reference)
            };
            let (Some(general), Some(name)) = (end(2), end(3).and_then(|id| read.get(&id))) else {
                continue;
            };
            let stated = self
                .exchange
                .records()
                .get(general)
                .and_then(|record| named_parameter(record, "GENERAL_PROPERTY", 1))
                .and_then(|name| text(self.exchange, name, general));
            if stated.as_ref() == Some(name) {
                self.typed.extend([association, general]);
            }
        }
    }
}
