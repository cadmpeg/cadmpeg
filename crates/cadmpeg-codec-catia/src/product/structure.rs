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

/// The records of one document that state its product structure.
pub(super) trait Store {
    /// The root definition.
    fn root(&self) -> Option<u32>;

    /// The definition that `entity_id` stores.
    fn definition(&self, entity_id: u32) -> Result<Option<StoredDefinition>, CodecError>;

    /// The instance that `entity_id` stores. An embedded component of it is a
    /// definition of this store.
    fn instance(&self, entity_id: u32) -> Result<Option<Instance>, CodecError>;
}

/// One definition and the identities that it lists as its components.
pub(super) struct StoredDefinition {
    pub(super) name: Option<String>,
    pub(super) part_number: Option<String>,
    pub(super) texts: Texts,
    pub(super) user_values: Vec<UserValue>,
    /// `None` for a member that is not an entity of the document.
    pub(super) components: Vec<Option<u32>>,
}

/// The descriptive texts of a definition.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Texts {
    pub(super) description: Option<String>,
    /// The other texts by the name of their property.
    pub(super) others: Vec<(&'static str, String)>,
}

impl Texts {
    /// The texts among those that `text` gives for the property names.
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

/// A value record that the user added to a definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UserValue {
    pub(crate) entity_id: u32,
    pub(crate) name: String,
    /// The value repeats a parameter of another document.
    pub(crate) external: bool,
}

/// The product definitions that a path of instances from the root reaches.
/// No definition is placed inside itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Structure {
    /// The root definition first.
    pub(super) definitions: Vec<Definition>,
    /// At least one listed instance is not in `definitions`.
    pub(super) unread_instances: bool,
    pub(super) constraints: Constraints,
    /// The object graph that stores the product. `None` for a legacy run.
    pub(super) graph: Option<String>,
    /// The instances inside a component that the graph states for one place of
    /// the component.
    pub(super) contextual: Vec<Contextual>,
    /// The instances inside a component that state something for one place of
    /// it which `contextual` does not hold.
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

    /// The user's values of the definitions.
    pub(crate) fn user_values(&self) -> impl Iterator<Item = &UserValue> {
        self.definitions
            .iter()
            .flat_map(|definition| &definition.user_values)
    }

    /// The number of values of the instances that repeat a parameter of another
    /// document.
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

    /// Drop every definition on or behind a placement cycle, and the
    /// instances that place one.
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

/// One product definition stored in the document.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Definition {
    pub(super) entity_id: u32,
    pub(super) name: Option<String>,
    pub(super) part_number: Option<String>,
    pub(super) texts: Texts,
    pub(super) user_values: Vec<UserValue>,
    pub(super) instances: Vec<Instance>,
}

/// One component instance of a definition.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Instance {
    /// Later insertions have higher identities.
    pub(super) entity_id: u32,
    pub(super) name: Option<String>,
    pub(super) component: Component,
    /// The component's part number when the instance was inserted.
    pub(super) recorded_part_number: Option<String>,
    /// The kind of a component of another document.
    pub(super) document_kind: Option<ProductDefinitionKind>,
    pub(super) placement: Placement,
    /// The explicit show state.
    pub(super) visible: Option<bool>,
    pub(super) activation: Activation,
    /// The description and the user's values, by name.
    pub(super) attributes: Vec<(String, Option<AttributeValue>)>,
    /// The attributes that repeat a parameter of another document.
    pub(super) external_values: usize,
}

/// Whether an instance states that it is part of the product and of the bill
/// of materials.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Activation {
    pub(super) component: Option<bool>,
    pub(super) bill_of_materials: Option<bool>,
}

impl Activation {
    pub(super) fn is_inactive(self) -> bool {
        [self.component, self.bill_of_materials].contains(&Some(false))
    }

    /// Whether the instance is left out of the product, where it states that.
    pub(super) fn suppressed(self) -> Option<bool> {
        self.component.map(|active| !active)
    }
}

/// An instance inside the component of another instance.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Contextual {
    pub(super) entity_id: u32,
    /// The instances from a definition of the document to this one.
    pub(super) path: Vec<Step>,
    pub(super) state: ContextualState,
}

/// What the graph states for one place of an instance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ContextualState {
    pub(super) transform: Option<Transform>,
    /// The explicit show state.
    pub(super) visible: Option<bool>,
    pub(super) activation: Activation,
}

impl ContextualState {
    /// Whether an override of the instance holds a part of the state.
    pub(super) fn overrides(self) -> bool {
        self.transform.is_some() || self.visible.is_some() || self.activation.component.is_some()
    }

    /// Whether the instance states that it is not in the bill of materials. No
    /// override holds this state.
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

/// Where an instance places its component.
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

/// What an instance places.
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

/// A component link that names no definition.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum UnreadLink {
    /// An entity of the document that is not a definition.
    Entity(u32),
    /// A stored identity that is not a [`DocumentLink`].
    Identity(Vec<u8>),
}

/// The identity of a definition in another document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct DocumentLink {
    pub(super) document: [u8; 16],
    pub(super) time: u32,
    pub(super) entity_id: u32,
}

impl DocumentLink {
    /// The link that a stored identity states.
    pub(super) fn from_identity(identity: &[u8]) -> Option<Self> {
        let identity = StoredIdentity::read(identity)?;
        Some(Self {
            document: identity.document,
            time: identity.time?,
            entity_id: identity.entity()?,
        })
    }
}

/// A stored text that is not blank.
pub(super) fn stated(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_owned())
}

/// The property of an instance that describes it.
pub(super) const DESCRIPTION: &str = "_DescriptionInst";

/// The attribute that a stored [`DESCRIPTION`] gives its instance.
pub(super) fn description(text: Option<String>) -> Option<(String, Option<AttributeValue>)> {
    Some((DESCRIPTION.to_owned(), Some(AttributeValue::String(text?))))
}
