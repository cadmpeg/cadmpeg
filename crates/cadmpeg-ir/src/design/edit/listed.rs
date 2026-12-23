// SPDX-License-Identifier: Apache-2.0
//! The bodies that the representations of a definition list (§8.1), and the
//! definition a stored state gives each of them to (§5.4).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::states::record_ref_id;
use crate::design::evaluation::{StateBase, StateContent};
use crate::design::ids::EvaluationId;
use crate::design::refs::Position;
use crate::ids::{BodyId, ProductDefinitionId};
use crate::products::{ListedContent, ProductDefinition, RepresentationContent};
use crate::CadIr;

/// A definition and a body that a representation of it lists.
pub(crate) type ListedBodies = BTreeSet<(ProductDefinitionId, BodyId)>;

/// The `Listed` contents of a definition's representations.
pub(crate) fn listed_contents(
    definition: &ProductDefinition,
) -> impl Iterator<Item = &ListedContent> {
    definition
        .representations
        .iter()
        .flatten()
        .filter_map(|representation| match &representation.content {
            Some(RepresentationContent::Listed(listed)) => Some(listed),
            _ => None,
        })
}

/// What a stored state's delta states of the listed bodies.
struct Layer<'a> {
    content: &'a StateContent,
    /// The layer of the state it is based on.
    base: Option<usize>,
    /// The listed bodies whose records it holds.
    records: HashSet<&'a str>,
    /// The listed bodies it takes out of its base.
    removed: HashSet<&'a str>,
}

/// How a stored state holds one body.
#[derive(Clone, Copy)]
enum Held<'a> {
    No,
    Yes,
    /// As the current state at the position in the scope of the evaluation
    /// whose chain starts from it.
    Current(&'a Position),
}

/// What a stored state states of one body: how it holds it, and the nearest
/// owner entry of its chain.
#[derive(Clone, Copy)]
struct Holding<'a> {
    held: Held<'a>,
    entry: Option<&'a Option<ProductDefinitionId>>,
}

const UNHELD: Holding<'static> = Holding {
    held: Held::No,
    entry: None,
};

/// The stored states with content, each once, with the order in which a pass
/// reaches each of them after its base.
struct Layers<'a> {
    layers: Vec<Layer<'a>>,
    /// A chain that is a cycle comes twice, so that each state of it reads the
    /// entries of all the others.
    order: Vec<usize>,
}

impl<'a> Layers<'a> {
    fn new(layers: Vec<Layer<'a>>) -> Self {
        let mut ordered = vec![false; layers.len()];
        let mut order = Vec::with_capacity(layers.len());
        for start in 0..layers.len() {
            let mut chain = Vec::new();
            let mut next = Some(start);
            while let Some(at) = next.filter(|at| !ordered[*at]) {
                ordered[at] = true;
                chain.push(at);
                next = layers[at].base;
            }
            if let Some(first) = next.and_then(|at| chain.iter().position(|seen| *seen == at)) {
                order.extend(chain[first..].iter().rev());
            }
            order.extend(chain.into_iter().rev());
        }
        Self { layers, order }
    }

    /// What each layer states of `body`: the record and the owner entry are
    /// those of the nearest layer of its chain that states one.
    fn holdings(&self, body: &BodyId) -> Vec<Holding<'a>> {
        let mut holdings = vec![UNHELD; self.layers.len()];
        for &at in &self.order {
            let layer = &self.layers[at];
            let base = layer.base.map_or(UNHELD, |base| holdings[base]);
            let held = if layer.records.contains(body.as_str()) {
                Held::Yes
            } else if layer.removed.contains(body.as_str()) {
                Held::No
            } else if let StateBase::Current(position) = &layer.content.base {
                Held::Current(position)
            } else {
                base.held
            };
            holdings[at] = Holding {
                held,
                entry: layer.content.delta.owners.get(body).or(base.entry),
            };
        }
        holdings
    }
}

impl CadIr {
    /// Whether a representation of a definition lists a body.
    pub(crate) fn lists_bodies(&self) -> bool {
        self.model
            .product_definitions
            .iter()
            .flat_map(listed_contents)
            .any(|listed| !listed.bodies.is_empty())
    }

    /// The listed bodies that the definition that lists them holds: in its
    /// current geometry, or in a stored state that gives it the body (§5.4).
    pub(crate) fn held_listed_bodies(&self) -> ListedBodies {
        let mut held = self.stored_listed_bodies();
        for definition in &self.model.product_definitions {
            let bodies: BTreeSet<&BodyId> = definition.bodies.iter().collect();
            held.extend(
                listed_contents(definition)
                    .flat_map(|listed| &listed.bodies)
                    .filter(|body| bodies.contains(body))
                    .map(|body| (definition.id.clone(), body.clone())),
            );
        }
        held
    }

    /// The listed bodies that a stored state holds and gives to the definition
    /// that lists them: by the state's owner entry, else to the definition
    /// that lists the body in its `bodies`, else to the scope's (§5.4).
    pub(crate) fn stored_listed_bodies(&self) -> ListedBodies {
        let definitions = &self.model.product_definitions;
        let listed: BTreeSet<(&ProductDefinitionId, &BodyId)> = definitions
            .iter()
            .flat_map(|definition| {
                listed_contents(definition)
                    .flat_map(|listed| &listed.bodies)
                    .map(move |body| (&definition.id, body))
            })
            .collect();
        if listed.is_empty() || self.design.evaluations.is_empty() {
            return ListedBodies::new();
        }
        let bodies: BTreeSet<&str> = listed.iter().map(|(_, body)| body.as_str()).collect();
        let current: HashMap<&BodyId, &ProductDefinitionId> = definitions
            .iter()
            .rev()
            .flat_map(|definition| definition.bodies.iter().map(|body| (body, &definition.id)))
            .collect();
        let at: HashMap<&EvaluationId, usize> = self
            .design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.content.is_some())
            .enumerate()
            .map(|(at, evaluation)| (&evaluation.id, at))
            .collect();
        let layers = Layers::new(
            self.design
                .evaluations
                .iter()
                .filter_map(|evaluation| {
                    let content = evaluation.content.as_ref()?;
                    let records = content.delta.records.bodies.iter();
                    let removed = content.delta.removed.iter();
                    Some(Layer {
                        content,
                        base: match &content.base {
                            StateBase::Evaluation(base) => at.get(base).copied(),
                            StateBase::Empty | StateBase::Current(_) => None,
                        },
                        records: records
                            .map(|body| body.id.as_str())
                            .filter(|body| bodies.contains(body))
                            .collect(),
                        removed: removed
                            .map(record_ref_id)
                            .filter(|body| bodies.contains(body))
                            .collect(),
                    })
                })
                .collect(),
        );
        let mut listing_definitions: BTreeMap<&BodyId, Vec<&ProductDefinitionId>> = BTreeMap::new();
        for (definition, body) in listed {
            listing_definitions
                .entry(body)
                .or_default()
                .push(definition);
        }
        let mut current_bodies: HashMap<(&ProductDefinitionId, &Position), HashSet<&BodyId>> =
            HashMap::new();
        let mut found = ListedBodies::new();
        for (body, definitions) in listing_definitions {
            let listing = current.get(body).copied();
            let holdings = layers.holdings(body);
            for evaluation in &self.design.evaluations {
                let Some(&at) = at.get(&evaluation.id) else {
                    continue;
                };
                let Holding { held, entry } = holdings[at];
                let owner = entry
                    .and_then(Option::as_ref)
                    .or(listing)
                    .unwrap_or(&evaluation.scope);
                if !definitions.contains(&owner) {
                    continue;
                }
                let held = match held {
                    Held::No => false,
                    Held::Yes => true,
                    Held::Current(position) => current_bodies
                        .entry((&evaluation.scope, position))
                        .or_insert_with(|| {
                            self.current_state(&evaluation.scope, position)
                                .into_iter()
                                .flat_map(|current| &current.bodies)
                                .collect()
                        })
                        .contains(body),
                };
                if held {
                    found.insert((owner.clone(), body.clone()));
                }
            }
        }
        found
    }
}
