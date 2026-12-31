// SPDX-License-Identifier: Apache-2.0
//! The bodies that the representations of a definition list (§8.1), and the
//! definition a stored state gives each of them to (§5.4).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::design::evaluation::{Evaluation, StateBase, StateDelta};
use crate::design::refs::Position;
use crate::design::state_chain::ArenaChains;
use crate::ids::{BodyId, ProductDefinitionId};
use crate::process::state::{ProcessBase, ProcessState};
use crate::products::{first_listing, ListedContent, ProductDefinition, RepresentationContent};
use crate::CadIr;

pub type ListedBodies = BTreeSet<(ProductDefinitionId, BodyId)>;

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

fn listings(definitions: &[ProductDefinition]) -> HashMap<&BodyId, &ProductDefinitionId> {
    let owners: HashMap<_, _> = first_listing(definitions, |definition| &definition.bodies);
    owners
        .into_iter()
        .map(|(body, definition)| (body, &definition.id))
        .collect()
}

struct Layer<'a> {
    delta: &'a StateDelta,
    base: Option<usize>,
    current: Option<&'a Position>,
    records: HashSet<&'a str>,
    removed: HashSet<&'a str>,
}

impl<'a> Layer<'a> {
    fn new(
        delta: &'a StateDelta,
        base: Option<usize>,
        design: Option<&'a StateBase>,
        bodies: &BTreeSet<&str>,
    ) -> Self {
        let records = delta.records.bodies.iter();
        Self {
            delta,
            base,
            current: match design {
                Some(StateBase::Current(position)) => Some(position),
                _ => None,
            },
            records: records
                .map(|body| body.id.as_str())
                .filter(|body| bodies.contains(body))
                .collect(),
            removed: delta
                .removed_bodies()
                .map(BodyId::as_str)
                .filter(|body| bodies.contains(body))
                .collect(),
        }
    }
}

#[derive(Clone, Copy)]
enum Held<'a> {
    No,
    Yes,
    Current(&'a Position),
}

#[derive(Clone, Copy)]
struct Holding<'a> {
    held: Held<'a>,
    entry: Option<&'a Option<ProductDefinitionId>>,
}

const UNHELD: Holding<'static> = Holding {
    held: Held::No,
    entry: None,
};

/// The evaluations, then the process states. A state without content has no
/// layer.
struct Layers<'a> {
    layers: Vec<Option<Layer<'a>>>,
    order: Vec<usize>,
}

impl<'a> Layers<'a> {
    fn new(
        evaluations: &'a [Evaluation],
        states: &'a [ProcessState],
        bodies: &BTreeSet<&str>,
    ) -> Self {
        let chains = ArenaChains::of_evaluations(evaluations);
        let state_chains = ArenaChains::of_process_states(states, &chains);
        let offset = evaluations.len();
        let of_evaluations = evaluations.iter().enumerate().map(|(at, evaluation)| {
            let content = evaluation.content.as_ref()?;
            Some(Layer::new(
                &content.delta,
                chains.base(at),
                Some(&content.base),
                bodies,
            ))
        });
        let of_states = states.iter().enumerate().map(|(at, state)| {
            let content = state.content.as_ref()?;
            let (base, design) = match &content.base {
                ProcessBase::State(_) => (state_chains.base(at).map(|base| offset + base), None),
                ProcessBase::Design(design) => (
                    match design {
                        StateBase::Evaluation(base) => chains.place(base.as_str()),
                        StateBase::Empty | StateBase::Current(_) => None,
                    },
                    Some(design),
                ),
            };
            Some(Layer::new(&content.delta, base, design, bodies))
        });
        let state_order = state_chains.bases_first().into_iter();
        Self {
            layers: of_evaluations.chain(of_states).collect(),
            order: chains
                .bases_first()
                .into_iter()
                .chain(state_order.map(|at| offset + at))
                .collect(),
        }
    }

    fn bases_first(&self) -> impl Iterator<Item = (usize, &Layer<'a>)> {
        self.order
            .iter()
            .filter_map(|&at| Some((at, self.layers[at].as_ref()?)))
    }

    fn holdings(&self, body: &BodyId) -> Vec<Holding<'a>> {
        let mut holdings = vec![UNHELD; self.layers.len()];
        for (at, layer) in self.bases_first() {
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
    pub(crate) fn listings_of<'b>(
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
    pub(crate) fn keep_stored_owners(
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
        let evaluations = &self.design.evaluations;
        let layers = Layers::new(evaluations, &self.process.states, &bodies);
        let mut entries = vec![BTreeMap::new(); layers.layers.len()];
        for (body, before, after) in moved {
            let holdings = layers.holdings(body);
            let mut kept: Vec<Option<&ProductDefinitionId>> = vec![None; holdings.len()];
            for (at, layer) in layers.bases_first() {
                let Holding { held, entry } = holdings[at];
                let scope = evaluations.get(at).map_or(scope, |record| &record.scope);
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
        let states = self.process.states.iter_mut();
        let deltas = evaluations
            .map(|evaluation| Some(&mut evaluation.content.as_mut()?.delta))
            .chain(states.map(|state| Some(&mut state.content.as_mut()?.delta)));
        for (delta, entries) in deltas.zip(entries) {
            let Some(delta) = delta else { continue };
            delta.owners.extend(entries);
        }
    }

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
    #[doc(hidden)]
    pub fn stored_listed_bodies(&self) -> ListedBodies {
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
        let layers = Layers::new(&self.design.evaluations, &[], &bodies);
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
            for (evaluation, Holding { held, entry }) in
                self.design.evaluations.iter().zip(holdings)
            {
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
