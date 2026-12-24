// SPDX-License-Identifier: Apache-2.0
//! The product structure of a `7C08` object graph (`docs/formats/catia.md`
//! §3.7).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::transform::Transform;

use super::constraints;
use super::paths::{Instances, Way};
use super::placement::transform_from_stored;
use super::structure::{
    description, stated, Activation, Component, Contextual, ContextualState, DocumentLink,
    Instance, Placement, Store, StoredDefinition, Structure, Texts, UnreadLink, UserValue,
    DESCRIPTION,
};
use crate::native::display::BlockDisplay;
use crate::native::feature_tree::{compact_entries, field_at};
use crate::native::named_records::{NamedGraph, NamedRecord, NamedRecords};
use crate::native::named_value::{named_value, StoredValue};
use crate::object_graph::{has_owner_slot, persistent_identity};

pub(super) const COMPONENTS: &str = "_Component";
const REPRESENTATIONS: &str = "_BagRepsList";
const POSITION: &str = "_Position";
/// The field of a definition or an instance that lists its value records.
const VALUES: &str = "_AttrForLiterals";
/// The class of a record that lists the user's value records.
const USER_VALUES: &str = "ParameterSet";

/// The structure of the first graph that stores a product definition, with the
/// constraints between its components and the show states in `displays`.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    named: &NamedRecords<'_>,
    displays: &[BlockDisplay<'_>],
) -> Result<Option<Structure>, CodecError> {
    let mut found = None;
    for graph in named.graphs().iter().filter(|it| it.names(COMPONENTS)) {
        let graph = Graph { named, graph };
        if let Some(structure) = Structure::of(&GraphStore { ctx, graph })? {
            found = Some((graph, structure));
            break;
        }
    }
    let Some((product, mut structure)) = found else {
        return Ok(None);
    };
    let visible = |entity_id| BlockDisplay::in_graph(displays, product.graph.id, entity_id)?.shown;
    for definition in &mut structure.definitions {
        for instance in &mut definition.instances {
            instance.visible = visible(instance.entity_id);
        }
    }
    let instances = Instances::new(ctx, product, &structure)?;
    structure.constraints = constraints::read(data, &instances, &structure)?;
    let mut flexible = structure.constraints.nested_flexible();
    let mut stated = HashMap::new();
    for record in instances.nested() {
        let entity_id = record.entity.entity_id;
        let state = ContextualState {
            transform: product.position(record),
            visible: visible(entity_id),
            activation: activation(record),
        };
        let path = match instances.path(entity_id)? {
            Way::From(_, path) => path,
            Way::Unread => {
                let lost = state.overrides() || state.leaves_bill_of_materials();
                structure.unread_contextual += usize::from(lost);
                continue;
            }
            Way::Outside => continue,
        };
        let mut lost = flexible.remove(&path);
        lost |= match stated.entry(path.clone()) {
            Entry::Occupied(first) => *first.get() != state,
            Entry::Vacant(first) => {
                first.insert(state);
                structure.contextual.push(Contextual {
                    entity_id,
                    path,
                    state,
                });
                state.leaves_bill_of_materials()
            }
        };
        structure.unread_contextual += usize::from(lost);
    }
    structure
        .contextual
        .sort_by(|first, second| first.path.cmp(&second.path));
    structure.graph = Some(product.graph.id.to_owned());
    Ok(Some(structure))
}

/// One object graph and the records of all graphs.
#[derive(Clone, Copy)]
pub(super) struct Graph<'r, 'a> {
    pub(super) named: &'r NamedRecords<'a>,
    pub(super) graph: &'r NamedGraph<'a>,
}

impl<'r, 'a> Graph<'r, 'a> {
    pub(super) fn records(self) -> &'r [NamedRecord<'a>] {
        self.named.records(self.graph)
    }

    pub(super) fn record(self, entity_id: u32) -> Option<&'r NamedRecord<'a>> {
        self.named.record(self.graph.id, entity_id)
    }

    /// The representations that the instance lists. `None` for one that the
    /// graph does not store.
    fn representations(
        self,
        instance: &'r NamedRecord<'a>,
    ) -> impl Iterator<Item = Option<&'r NamedRecord<'a>>> {
        let members = instance.fields().members(REPRESENTATIONS);
        members.into_iter().map(move |member| self.record(member?))
    }

    /// The representation of a part names its shapes in `_Reps`. The
    /// representation of an assembly has no such field, or in a legacy run
    /// declares the role without storing shapes.
    fn document_kind(self, instance: &'r NamedRecord<'a>) -> Option<ProductDefinitionKind> {
        let mut kind = None;
        for representation in self.representations(instance).flatten() {
            if representation.fields().contains("_Reps") {
                return Some(ProductDefinitionKind::Part);
            }
            if self.graph.legacy {
                if representation.properties().states("_Reps") {
                    kind = Some(ProductDefinitionKind::Assembly);
                }
                continue;
            }
            representation.fields().is_complete().then_some(())?;
            kind = Some(ProductDefinitionKind::Assembly);
        }
        kind
    }

    /// The transform of the only rigid `_Position` among the representations
    /// that the instance lists.
    fn position(self, instance: &'r NamedRecord<'a>) -> Option<Transform> {
        let mut transforms = self.representations(instance).filter_map(|record| {
            let position = record?.properties().reals(POSITION)?;
            transform_from_stored(position.as_slice().try_into().ok()?)
        });
        let transform = transforms.next()?;
        transforms.next().is_none().then_some(transform)
    }

    /// An instance stands at the frame of its assembly where every listed
    /// representation is stored and states that it has no position. A legacy
    /// instance without a stored position charges the assumption.
    fn placement(self, instance: &'r NamedRecord<'a>) -> Placement {
        if self.graph.legacy {
            let mut positions = Vec::new();
            for record in self.representations(instance) {
                let Some(record) = record else {
                    return Placement::Unread;
                };
                let properties = record.properties();
                if let Some(reals) = properties.reals(POSITION) {
                    positions.push(reals);
                } else if !properties.is_unset(POSITION) {
                    return Placement::Unread;
                }
            }
            return match positions.as_slice() {
                [] => Placement::AssumedFrame,
                [position] => position
                    .as_slice()
                    .try_into()
                    .ok()
                    .and_then(transform_from_stored)
                    .map_or(Placement::Unread, Placement::Stored),
                _ => Placement::Unread,
            };
        }
        if let Some(transform) = self.position(instance) {
            return Placement::Stored(transform);
        }
        let mut listed = self.representations(instance).peekable();
        let unstated = |record: Option<&NamedRecord<'_>>| {
            record.is_some_and(|record| record.properties().lacks(POSITION))
        };
        if listed.peek().is_some() && listed.all(unstated) {
            Placement::AssemblyFrame
        } else {
            Placement::Unread
        }
    }

    fn component(self, instance: &NamedRecord<'a>, part_number: Option<&String>) -> Component {
        match persistent_identity(&instance.object.head) {
            None => Component::Unlinked {
                class: stated(instance.class()),
                part_number: part_number.cloned(),
            },
            Some((Some(identity), _)) => DocumentLink::from_identity(identity).map_or_else(
                || Component::Unread(UnreadLink::Identity(identity.to_vec())),
                Component::Document,
            ),
            Some((None, entity_id))
                if self.record(entity_id).is_some_and(|record| {
                    is_definition(record)
                        || (self.graph.legacy && !has_owner_slot(&record.object.head))
                }) =>
            {
                Component::Embedded(entity_id)
            }
            Some((None, entity_id)) => Component::Unread(UnreadLink::Entity(entity_id)),
        }
    }
}

/// Whether the record is a product definition: it names itself as its
/// reference product, or it has no owner and has a component field.
fn is_definition(record: &NamedRecord<'_>) -> bool {
    record.fields().entity("_RefProduct") == Some(record.entity.entity_id)
        || (!has_owner_slot(&record.object.head) && record.fields().contains(COMPONENTS))
}

/// The part number that a definition prefix names. A prefix outside the
/// compact form names it by its first field.
fn part_number(record: &NamedRecord<'_>) -> Option<String> {
    let prefix = record.entity.definition_prefix();
    let entry = compact_entries(prefix, record.catalog)
        .map(|(_, name)| name)
        .or_else(|| field_at(prefix, 0, record.catalog).map(|(name, _)| name))?;
    stated(&entry.value)
}

/// A value that the user added to a definition or an instance.
struct ListedValue<'r, 'a> {
    record: &'r NamedRecord<'a>,
    /// The name that the user gave the value, or else the name of its record.
    name: String,
    value: StoredValue<'a>,
}

impl ListedValue<'_, '_> {
    /// Whether the value repeats a parameter of another document.
    fn is_external(&self) -> bool {
        self.record.repeats_parameter()
    }
}

/// The product structure that one object graph stores.
struct GraphStore<'c, 'r, 'a> {
    ctx: &'c DecodeContext<'c>,
    graph: Graph<'r, 'a>,
}

impl<'r, 'a> GraphStore<'_, 'r, 'a> {
    /// The user's values of a definition or an instance, in stored order.
    /// Several records can list one set, so each list and each text is charged
    /// again.
    fn user_values(
        &self,
        record: &'r NamedRecord<'a>,
    ) -> Result<Vec<ListedValue<'r, 'a>>, CodecError> {
        let mut values = Vec::new();
        let mut reached = HashSet::new();
        let mut pending = Vec::new();
        self.list(record, VALUES, &mut pending)?;
        while let Some(entity_id) = pending.pop() {
            let member = self.graph.record(entity_id);
            let Some(record) = member.filter(|_| reached.insert(entity_id)) else {
                continue;
            };
            if record.class() == USER_VALUES {
                self.list(record, "Components", &mut pending)?;
            } else if let Some(named) = named_value(record.entity, record.catalog) {
                let name = text(record, "name").unwrap_or_else(|| named.name.to_owned());
                let text = match named.value {
                    StoredValue::Text(text) => text.len(),
                    _ => 0,
                };
                self.ctx.retain_bytes(
                    u64_from_index(name.len() + text),
                    "retain CATIA product user value",
                )?;
                values.push(ListedValue {
                    record,
                    name,
                    value: named.value,
                });
            }
        }
        Ok(values)
    }

    /// Adds the members of `field` of `record` to `pending`, the last one
    /// first.
    fn list(
        &self,
        record: &NamedRecord<'_>,
        field: &str,
        pending: &mut Vec<u32>,
    ) -> Result<(), CodecError> {
        let members = record.fields().members(field);
        self.ctx.charge_entities(
            u64_from_index(members.len()),
            "list CATIA product user values",
        )?;
        pending.extend(members.into_iter().rev().flatten());
        Ok(())
    }
}

/// A length is in millimetres and an angle in degrees.
fn attribute_value(value: StoredValue<'_>) -> Option<AttributeValue> {
    match value {
        StoredValue::Real(value) => AttributeValue::float(value),
        StoredValue::Integer(value) => Some(AttributeValue::Integer(i64::from(value))),
        StoredValue::Boolean(value) => Some(AttributeValue::Boolean(value)),
        StoredValue::Text(value) => Some(AttributeValue::String(value.to_owned())),
        StoredValue::Unread => None,
    }
}

fn activation(instance: &NamedRecord<'_>) -> Activation {
    Activation {
        component: flag(instance, "_ComponentActivationState"),
        bill_of_materials: flag(instance, "_ActivateBOM"),
    }
}

fn flag(record: &NamedRecord<'_>, name: &str) -> Option<bool> {
    match record.properties().integer(name)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn text(record: &NamedRecord<'_>, name: &str) -> Option<String> {
    stated(&record.properties().text(name)?.entry.value)
}

impl Store for GraphStore<'_, '_, '_> {
    fn root(&self) -> Option<u32> {
        let mut records = self.graph.records().iter();
        let root = records.find(|record| is_definition(record))?;
        Some(root.entity.entity_id)
    }

    fn definition(&self, entity_id: u32) -> Result<Option<StoredDefinition>, CodecError> {
        let Some(record) = self.graph.record(entity_id) else {
            return Ok(None);
        };
        let fields = record.fields();
        let mut components = Vec::new();
        if !fields.selects_none(COMPONENTS) {
            components = fields.members(COMPONENTS);
            if components.is_empty() && (fields.contains(COMPONENTS) || !fields.is_complete()) {
                components.push(None);
            }
        }
        Ok(Some(StoredDefinition {
            name: part_number(record),
            part_number: text(record, "_PartNumber"),
            texts: Texts::of(|name| text(record, name)),
            user_values: self
                .user_values(record)?
                .into_iter()
                .map(|value| UserValue {
                    entity_id: value.record.entity.entity_id,
                    external: value.is_external(),
                    name: value.name,
                })
                .collect(),
            components,
        }))
    }

    fn instance(&self, entity_id: u32) -> Result<Option<Instance>, CodecError> {
        let Some(record) = self.graph.record(entity_id) else {
            return Ok(None);
        };
        let recorded_part_number = part_number(record);
        let values = self.user_values(record)?;
        let external_values = values.iter().filter(|value| value.is_external()).count();
        let values = values
            .into_iter()
            .map(|value| (value.name, attribute_value(value.value)));
        Ok(Some(Instance {
            entity_id,
            name: text(record, "_InstanceName"),
            component: self.graph.component(record, recorded_part_number.as_ref()),
            recorded_part_number,
            document_kind: self.graph.document_kind(record),
            placement: self.graph.placement(record),
            visible: None,
            activation: activation(record),
            attributes: description(text(record, DESCRIPTION))
                .into_iter()
                .chain(values)
                .collect(),
            external_values,
        }))
    }
}

#[cfg(test)]
mod tests;
