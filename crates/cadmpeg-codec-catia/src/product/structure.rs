// SPDX-License-Identifier: Apache-2.0
//! The product structure that both design stores transfer: definitions, the
//! instances they own, and what each instance places (`docs/formats/catia.md`
//! §3.7).

use std::collections::{HashMap, HashSet, VecDeque};

use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::transform::Transform;

use super::constraints::Constraints;
use super::paths::Step;
use crate::wire::stored_identity::StoredIdentity;

pub(super) trait Store {
    /// The root definition.
    fn root(&self) -> Option<u32>;

    /// The definition that `entity_id` stores.
    fn definition(&self, entity_id: u32) -> Result<Option<StoredDefinition>, CodecError>;

    /// The instance that `entity_id` stores. An embedded component of it is a
    /// definition of this store.
    fn instance(&self, entity_id: u32) -> Result<Option<Instance>, CodecError>;
}

pub(super) struct StoredDefinition {
    pub(super) name: Option<String>,
    pub(super) part_number: Option<String>,
    pub(super) texts: Texts,
    pub(super) user_values: Vec<UserValue>,
    pub(super) components: Vec<Option<u32>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Texts {
    pub(super) description: Option<String>,
    pub(super) others: Vec<(&'static str, String)>,
}

impl Texts {
    pub(super) fn of(text: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            description: text("_DescriptionRef"),
            others: ["_Definition", "_Nomenclature", "_Revision", "_Source"]
                .into_iter()
                .filter_map(|name| Some((name, text(name)?)))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserValue {
    pub(crate) entity_id: u32,
    pub(crate) name: String,
    pub(crate) external: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Structure {
    pub(super) definitions: Vec<Definition>,
    pub(super) unread_instances: bool,
    pub(super) constraints: Constraints,
    pub(super) graph: Option<String>,
    pub(super) contextual: Vec<Contextual>,
    pub(super) unread_contextual: usize,
}

impl Structure {
    pub(super) fn of(store: &impl Store) -> Result<Option<Self>, CodecError> {
        let Some(root) = store.root() else {
            return Ok(None);
        };
        let mut structure = Self {
            definitions: Vec::new(),
            unread_instances: false,
            constraints: Constraints::default(),
            graph: None,
            contextual: Vec::new(),
            unread_contextual: 0,
        };
        let mut reached = HashSet::from([root]);
        let mut listed = HashSet::new();
        let mut pending = VecDeque::from([root]);
        while let Some(definition_id) = pending.pop_front() {
            let Some(stored) = store.definition(definition_id)? else {
                if definition_id == root {
                    return Ok(None);
                }
                structure.unread_instances = true;
                continue;
            };
            let mut instances = Vec::new();
            for member in stored.components {
                let instance = match member.filter(|entity_id| listed.insert(*entity_id)) {
                    Some(entity_id) => store.instance(entity_id)?,
                    None => None,
                };
                let Some(instance) = instance else {
                    structure.unread_instances = true;
                    continue;
                };
                pending.extend(instance.embedded().filter(|id| reached.insert(*id)));
                instances.push(instance);
            }
            structure.definitions.push(Definition {
                entity_id: definition_id,
                name: stored.name,
                part_number: stored.part_number,
                texts: stored.texts,
                user_values: stored.user_values,
                instances,
            });
        }
        structure.drop_cycles();
        Ok(Some(structure))
    }

    pub(crate) fn graph(&self) -> Option<&str> {
        self.graph.as_deref()
    }

    pub(crate) fn user_values(&self) -> impl Iterator<Item = &UserValue> {
        self.definitions
            .iter()
            .flat_map(|definition| &definition.user_values)
    }

    pub(crate) fn external_instance_values(&self) -> usize {
        self.instances()
            .map(|instance| instance.external_values)
            .sum()
    }

    pub(super) fn instances(&self) -> impl Iterator<Item = &Instance> {
        self.definitions
            .iter()
            .flat_map(|definition| &definition.instances)
    }

    fn drop_cycles(&mut self) {
        let Some(root) = self.definitions.first().map(|root| root.entity_id) else {
            return;
        };
        let mut placements = HashMap::<u32, usize>::new();
        for component in self.instances().filter_map(Instance::embedded) {
            *placements.entry(component).or_default() += 1;
        }
        let by_entity = self
            .definitions
            .iter()
            .map(|definition| (definition.entity_id, definition))
            .collect::<HashMap<_, _>>();
        let mut kept = HashSet::from([root]);
        let mut ready = vec![root];
        while let Some(entity_id) = ready.pop() {
            let instances = by_entity
                .get(&entity_id)
                .map_or(&[][..], |definition| &definition.instances);
            for component in instances.iter().filter_map(Instance::embedded) {
                if let Some(count) = placements.get_mut(&component) {
                    *count -= 1;
                    if *count == 0 && by_entity.contains_key(&component) && kept.insert(component) {
                        ready.push(component);
                    }
                }
            }
        }
        let mut dropped = false;
        self.definitions
            .retain(|definition| kept.contains(&definition.entity_id));
        for definition in &mut self.definitions {
            definition.instances.retain(|instance| {
                let keep = instance
                    .embedded()
                    .is_none_or(|component| component != root && kept.contains(&component));
                dropped |= !keep;
                keep
            });
        }
        self.unread_instances |= dropped;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Definition {
    pub(super) entity_id: u32,
    pub(super) name: Option<String>,
    pub(super) part_number: Option<String>,
    pub(super) texts: Texts,
    pub(super) user_values: Vec<UserValue>,
    pub(super) instances: Vec<Instance>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Instance {
    pub(super) entity_id: u32,
    pub(super) name: Option<String>,
    pub(super) component: Component,
    pub(super) recorded_part_number: Option<String>,
    pub(super) document_kind: Option<ProductDefinitionKind>,
    pub(super) placement: Placement,
    pub(super) visible: Option<bool>,
    pub(super) activation: Activation,
    pub(super) attributes: Vec<(String, Option<AttributeValue>)>,
    pub(super) external_values: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Activation {
    pub(super) component: Option<bool>,
    pub(super) bill_of_materials: Option<bool>,
}

impl Activation {
    pub(super) fn is_inactive(self) -> bool {
        [self.component, self.bill_of_materials].contains(&Some(false))
    }

    pub(super) fn suppressed(self) -> Option<bool> {
        self.component.map(|active| !active)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Contextual {
    pub(super) entity_id: u32,
    pub(super) path: Vec<Step>,
    pub(super) state: ContextualState,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ContextualState {
    pub(super) transform: Option<Transform>,
    pub(super) visible: Option<bool>,
    pub(super) activation: Activation,
}

impl ContextualState {
    pub(super) fn overrides(self) -> bool {
        self.transform.is_some() || self.visible.is_some() || self.activation.component.is_some()
    }

    pub(super) fn leaves_bill_of_materials(self) -> bool {
        self.activation.bill_of_materials == Some(false)
    }
}

impl Instance {
    fn embedded(&self) -> Option<u32> {
        match self.component {
            Component::Embedded(entity_id) => Some(entity_id),
            Component::Document(_) | Component::Unlinked { .. } | Component::Unread(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Placement {
    /// The transform that the representation stores.
    Stored(Transform),
    /// No representation of the instance states a position. The component
    /// stands at the frame of its assembly.
    AssemblyFrame,
    /// The representation of a legacy instance stores no position. The
    /// component takes the frame of its assembly.
    AssumedFrame,
    /// The instance states no rigid position.
    Unread,
}

impl Placement {
    pub(super) fn transform(self) -> Option<Transform> {
        match self {
            Self::Stored(transform) => Some(transform),
            Self::AssemblyFrame | Self::AssumedFrame => Some(Transform::identity()),
            Self::Unread => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Component {
    /// The definition of this document with this entity identity.
    Embedded(u32),
    /// A definition of another document.
    Document(DocumentLink),
    /// The instance names no definition. Instances of one component class
    /// and recorded part number place one component.
    Unlinked {
        class: Option<String>,
        part_number: Option<String>,
    },
    /// The instance names a component that this decode does not find.
    /// Instances with equal links place one component.
    Unread(UnreadLink),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum UnreadLink {
    /// An entity of the document that is not a definition.
    Entity(u32),
    /// A stored identity that is not a [`DocumentLink`].
    Identity(Vec<u8>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct DocumentLink {
    pub(super) document: [u8; 16],
    pub(super) time: u32,
    pub(super) entity_id: u32,
}

impl DocumentLink {
    pub(super) fn from_identity(identity: &[u8]) -> Option<Self> {
        let identity = StoredIdentity::read(identity)?;
        Some(Self {
            document: identity.document,
            time: identity.time?,
            entity_id: identity.entity()?,
        })
    }
}

pub(super) fn stated(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_owned())
}

pub(super) const DESCRIPTION: &str = "_DescriptionInst";

pub(super) fn description(text: Option<String>) -> Option<(String, Option<AttributeValue>)> {
    Some((DESCRIPTION.to_owned(), Some(AttributeValue::String(text?))))
}
