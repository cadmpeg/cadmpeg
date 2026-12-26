// SPDX-License-Identifier: Apache-2.0
//! The results of features that a design states.

use std::collections::HashSet;

use super::feature::FeatureOperation;
use super::ids::FeatureId;
use super::names::TopoName;
use super::refs::{EntityRef, Evaluated, Member, Position};
use crate::document::Design;
use crate::ids::BodyId;

impl Design {
    /// Each body that the design states as a result of a feature, with the
    /// feature. Four statements do so: the feature stores the body, the name
    /// of the body has the feature as its producer, a stored state after the
    /// feature inserts the body, and a current state after it holds the body.
    /// A body that a stored state takes from its base is not among them.
    #[must_use]
    pub fn stated_outputs(&self) -> HashSet<(&BodyId, &FeatureId)> {
        let stored = self.features.iter().flat_map(|feature| {
            let bodies = match &feature.definition.operation {
                FeatureOperation::Stored { bodies, .. } => bodies.as_deref().unwrap_or_default(),
                _ => &[],
            };
            bodies.iter().map(|body| (body, &feature.id))
        });
        let named =
            self.names
                .entries()
                .iter()
                .filter_map(|(entity, entry)| match (entity, &entry.name) {
                    (EntityRef::Body(body), Some(TopoName::Generated { feature, .. })) => {
                        Some((body, feature))
                    }
                    _ => None,
                });
        let evaluated = self
            .evaluations
            .iter()
            .filter_map(|evaluation| match (&evaluation.of, &evaluation.content) {
                (Evaluated::State(Position::After(Member::Feature(feature))), Some(content)) => {
                    Some((&content.delta.records.bodies, feature))
                }
                _ => None,
            })
            .flat_map(|(bodies, feature)| bodies.iter().map(move |body| (&body.id, feature)));
        let current = self
            .scopes
            .iter()
            .flat_map(|scope| &scope.current)
            .filter_map(|state| match &state.at {
                Position::After(Member::Feature(feature)) => Some((&state.bodies, feature)),
                _ => None,
            })
            .flat_map(|(bodies, feature)| bodies.iter().map(move |body| (body, feature)));
        stored
            .chain(named)
            .chain(evaluated)
            .chain(current)
            .collect()
    }
}

/// The loss text for the `bodies` that the source lists as results of
/// `feature` and that the design does not state. `None` without such a body.
pub fn unstated_outputs<'b>(
    feature: &FeatureId,
    bodies: impl IntoIterator<Item = &'b BodyId>,
) -> Option<String> {
    let names = bodies.into_iter().map(BodyId::as_str).collect::<Vec<_>>();
    (!names.is_empty()).then(|| {
        format!(
            "Feature {feature} names output bodies {} that no design state identifies as its results.",
            names.join(", ")
        )
    })
}

#[cfg(test)]
mod tests;
