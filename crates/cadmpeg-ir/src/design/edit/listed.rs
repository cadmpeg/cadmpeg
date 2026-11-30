// SPDX-License-Identifier: Apache-2.0
//! The bodies that the representations of a definition list (§8.1), and the
//! definition a stored state gives each of them to (§5.4).

use std::collections::{BTreeSet, HashMap};

use super::states::record_ref_id;
use crate::design::evaluation::{Evaluation, StateBase, StateContent};
use crate::design::ids::EvaluationId;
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
    /// The listed bodies whose records it holds.
    records: BTreeSet<&'a str>,
    /// The listed bodies it takes out of its base.
    removed: BTreeSet<&'a str>,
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
        let layers: HashMap<&EvaluationId, Layer<'_>> = self
            .design
            .evaluations
            .iter()
            .filter_map(|evaluation| {
                let content = evaluation.content.as_ref()?;
                let records = content.delta.records.bodies.iter();
                let removed = content.delta.removed.iter();
                let layer = Layer {
                    content,
                    records: records
                        .map(|body| body.id.as_str())
                        .filter(|body| bodies.contains(body))
                        .collect(),
                    removed: removed
                        .map(record_ref_id)
                        .filter(|body| bodies.contains(body))
                        .collect(),
                };
                Some((&evaluation.id, layer))
            })
            .collect();
        let mut found = ListedBodies::new();
        for evaluation in &self.design.evaluations {
            for (definition, body) in &listed {
                let listing = current.get(body).copied();
                let owner = self.stored_owner(&layers, evaluation, body, listing);
                if owner == Some(*definition) {
                    found.insert(((*definition).clone(), (*body).clone()));
                }
            }
        }
        found
    }

    /// The owner of `body` in the stored state `evaluation`, where `listing` is
    /// the definition that lists the body, or `None` where the state does not
    /// hold the body. The owner entry and the record are those of the nearest
    /// layer of the state's chain that states one.
    fn stored_owner<'a>(
        &'a self,
        layers: &HashMap<&'a EvaluationId, Layer<'a>>,
        evaluation: &'a Evaluation,
        body: &BodyId,
        listing: Option<&'a ProductDefinitionId>,
    ) -> Option<&'a ProductDefinitionId> {
        let mut held = None;
        let mut entry = None;
        let mut at = layers.get(&evaluation.id)?;
        for _ in 0..=layers.len() {
            entry = entry.or_else(|| at.content.delta.owners.get(body));
            if held.is_none() {
                if at.records.contains(body.as_str()) {
                    held = Some(true);
                } else if at.removed.contains(body.as_str()) {
                    return None;
                }
            }
            match &at.content.base {
                StateBase::Evaluation(base) if held.is_none() || entry.is_none() => {
                    let Some(base) = layers.get(base) else { break };
                    at = base;
                }
                StateBase::Current(position) if held.is_none() => {
                    let current = self.current_state(&evaluation.scope, position)?;
                    held = Some(current.bodies.contains(body));
                    break;
                }
                _ => break,
            }
        }
        (held == Some(true)).then(|| {
            entry
                .and_then(Option::as_ref)
                .or(listing)
                .unwrap_or(&evaluation.scope)
        })
    }
}
