// SPDX-License-Identifier: Apache-2.0
//! The bodies that the representations of a definition list (§8.1), and the
//! definition a stored state gives each of them to (§5.4).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::design::evaluation::{StateBase, StateDelta};
use crate::design::ids::{EvaluationId, ProcessStateId};
use crate::design::refs::{Position, RecordRef};
use crate::ids::{BodyId, ProductDefinitionId};
use crate::process::state::ProcessBase;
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

/// The definition that lists each body among its bodies.
fn listings(definitions: &[ProductDefinition]) -> HashMap<&BodyId, &ProductDefinitionId> {
    definitions
        .iter()
        .rev()
        .flat_map(|definition| definition.bodies.iter().map(|body| (body, &definition.id)))
        .collect()
}

/// What a stored state's delta states of some bodies.
struct Layer<'a> {
    delta: &'a StateDelta,
    /// The layer of the state it is based on.
    base: Option<usize>,
    /// The position of the current state it is based on.
    current: Option<&'a Position>,
    /// The bodies whose records it holds.
    records: HashSet<&'a str>,
    /// The bodies it takes out of its base.
    removed: HashSet<&'a str>,
}

impl<'a> Layer<'a> {
    /// What `delta`, over the layer `base`, states of `bodies`.
    fn over_layer(delta: &'a StateDelta, base: Option<usize>, bodies: &BTreeSet<&str>) -> Self {
        let records = delta.records.bodies.iter();
        Self {
            delta,
            base,
            current: None,
            records: records
                .map(|body| body.id.as_str())
                .filter(|body| bodies.contains(body))
                .collect(),
            removed: delta
                .removed
                .iter()
                .map(RecordRef::id)
                .filter(|body| bodies.contains(body))
                .collect(),
        }
    }

    /// What `delta`, over the design state `base`, states of `bodies`. `at`
    /// gives the layer of an evaluation.
    fn over_design(
        delta: &'a StateDelta,
        base: &'a StateBase,
        at: &HashMap<&EvaluationId, usize>,
        bodies: &BTreeSet<&str>,
    ) -> Self {
        let (layer, current) = match base {
            StateBase::Empty => (None, None),
            StateBase::Current(position) => (None, Some(position)),
            StateBase::Evaluation(base) => (at.get(base).copied(), None),
        };
        Self {
            current,
            ..Self::over_layer(delta, layer, bodies)
        }
    }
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
            } else {
                layer.current.map_or(base.held, Held::Current)
            };
            holdings[at] = Holding {
                held,
                entry: layer.delta.owners.get(body).or(base.entry),
            };
        }
        holdings
    }
}

impl CadIr {
    /// The place of each evaluation with content among them.
    fn evaluation_places(&self) -> HashMap<&EvaluationId, usize> {
        self.design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.content.is_some())
            .enumerate()
            .map(|(at, evaluation)| (&evaluation.id, at))
            .collect()
    }

    /// The layer of each evaluation with content, at its place in `at`.
    fn evaluation_layers(
        &self,
        at: &HashMap<&EvaluationId, usize>,
        bodies: &BTreeSet<&str>,
    ) -> Vec<Layer<'_>> {
        self.design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .map(|content| Layer::over_design(&content.delta, &content.base, at, bodies))
            .collect()
    }

    /// The definition that lists each of `bodies`.
    pub(super) fn listings_of<'b>(
        &self,
        bodies: impl IntoIterator<Item = &'b BodyId>,
    ) -> BTreeMap<BodyId, Option<ProductDefinitionId>> {
        let listings = listings(&self.model.product_definitions);
        bodies
            .into_iter()
            .map(|body| (body.clone(), listings.get(body).copied().cloned()))
            .collect()
    }

    /// Gives an owner entry to each stored state that gave a body by default
    /// to the definition that listed it (§5.4), where the document lists the
    /// body elsewhere now. `before` holds the listings that the stored states
    /// were read with. A state without the body takes no entry from its base.
    /// `scope` is the scope of the process states.
    pub(super) fn keep_stored_owners(
        &mut self,
        scope: &ProductDefinitionId,
        before: &BTreeMap<BodyId, Option<ProductDefinitionId>>,
    ) {
        let listings = listings(&self.model.product_definitions);
        let moved: Vec<_> = before
            .iter()
            .map(|(body, before)| (body, before.as_ref(), listings.get(body).copied()))
            .filter(|(_, before, after)| before != after)
            .collect();
        if moved.is_empty() {
            return;
        }
        let bodies: BTreeSet<&str> = moved.iter().map(|(body, ..)| body.as_str()).collect();
        let at = self.evaluation_places();
        let mut layers = self.evaluation_layers(&at, &bodies);
        let scopes: Vec<&ProductDefinitionId> = self
            .design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.content.is_some())
            .map(|evaluation| &evaluation.scope)
            .collect();
        let stored = || {
            let states = self.process.states.iter();
            states.filter_map(|state| Some((&state.id, state.content.as_ref()?)))
        };
        let states: HashMap<&ProcessStateId, usize> =
            stored().map(|(id, _)| id).zip(layers.len()..).collect();
        layers.extend(stored().map(|(_, content)| match &content.base {
            ProcessBase::Design(base) => Layer::over_design(&content.delta, base, &at, &bodies),
            ProcessBase::State(base) => {
                Layer::over_layer(&content.delta, states.get(base).copied(), &bodies)
            }
        }));
        let layers = Layers::new(layers);
        let mut entries = vec![BTreeMap::new(); layers.layers.len()];
        for (body, before, after) in moved {
            let holdings = layers.holdings(body);
            let mut kept: Vec<Option<&ProductDefinitionId>> = vec![None; holdings.len()];
            for &at in &layers.order {
                let layer = &layers.layers[at];
                let Holding { held, entry } = holdings[at];
                let scope = scopes.get(at).copied().unwrap_or(scope);
                let owner = entry.and_then(Option::as_ref).or_else(|| {
                    let (before, after) = (before.unwrap_or(scope), after.unwrap_or(scope));
                    (matches!(held, Held::Yes) && before != after).then_some(before)
                });
                let stated = match layer.delta.owners.get(body) {
                    Some(own) => own.as_ref(),
                    None => layer.base.and_then(|base| kept[base]),
                };
                if stated != owner {
                    entries[at].insert(body.clone(), owner.cloned());
                }
                kept[at] = owner;
            }
        }
        let evaluations = self.design.evaluations.iter_mut();
        let deltas = evaluations
            .filter_map(|evaluation| evaluation.content.as_mut())
            .map(|content| &mut content.delta)
            .chain(
                self.process
                    .states
                    .iter_mut()
                    .filter_map(|state| state.content.as_mut())
                    .map(|content| &mut content.delta),
            );
        for (delta, entries) in deltas.zip(entries) {
            delta.owners.extend(entries);
        }
    }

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
        let current = listings(definitions);
        let at = self.evaluation_places();
        let layers = Layers::new(self.evaluation_layers(&at, &bodies));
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
