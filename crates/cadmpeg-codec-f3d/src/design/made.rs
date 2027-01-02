// SPDX-License-Identifier: Apache-2.0
//! The bodies that each feature makes or changes, with the evidence that gives
//! them.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::BodyKind;

use super::stored_results::StoredResults;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Made {
    /// The record names the bodies, and the Design body map binds each of them.
    Named(Vec<BodyId>),
    /// The record names the bodies, and the Design body map binds one or more
    /// of them only in a stored history.
    NamedInHistory(Vec<BodyId>),
    /// The body history changes them.
    Changed {
        bodies: Vec<BodyId>,
        /// The changed bodies that no active body has.
        unbound: Vec<BodyId>,
        /// Whether slots change and no active body has any of them.
        inactive: bool,
    },
    #[default]
    Unread,
}

impl Made {
    /// The bodies, or `None` where no evidence gives them.
    pub(crate) fn bodies(&self) -> Option<&[BodyId]> {
        match self {
            Self::Named(bodies) | Self::NamedInHistory(bodies) | Self::Changed { bodies, .. } => {
                Some(bodies)
            }
            Self::Unread => None,
        }
    }

    pub(crate) fn makes_a_body(&self) -> bool {
        self.bodies().is_some_and(|bodies| !bodies.is_empty())
    }

    /// The `output_bodies` and `unbound_outputs` of the native scope. The scope
    /// itself names the bodies of `Named`.
    pub(crate) fn published(&self) -> (Vec<BodyId>, Vec<BodyId>) {
        match self {
            Self::Named(_) | Self::Unread => (Vec::new(), Vec::new()),
            Self::NamedInHistory(bodies) => (bodies.clone(), Vec::new()),
            Self::Changed {
                bodies, unbound, ..
            } => (bodies.clone(), unbound.clone()),
        }
    }
}

/// What each scope makes, by scope id.
#[derive(Debug, Default)]
pub(crate) struct MadeBodies(HashMap<String, Made>);

impl MadeBodies {
    /// What the records name, for a decode that reads no body history.
    pub(crate) fn named(stored: StoredResults<'_>) -> Self {
        let StoredResults { producers, named } = stored;
        let made = producers.into_iter().map(|producer| {
            let made = producer.results.map_or(Made::Unread, Made::Named);
            (producer.scope.id.clone(), made)
        });
        Self::settled(&named, made)
    }

    /// What each feature makes, and what the record of each other scope names.
    pub(crate) fn settled(
        named: &HashMap<&str, Vec<BodyId>>,
        features: impl IntoIterator<Item = (String, Made)>,
    ) -> Self {
        named
            .iter()
            .map(|(scope, bodies)| ((*scope).to_owned(), Made::Named(bodies.clone())))
            .chain(features)
            .collect()
    }

    pub(crate) fn of(&self, scope: &str) -> &Made {
        self.0.get(scope).unwrap_or(&Made::Unread)
    }
}

impl FromIterator<(String, Made)> for MadeBodies {
    fn from_iter<T: IntoIterator<Item = (String, Made)>>(made: T) -> Self {
        Self(made.into_iter().collect())
    }
}

/// What the decode of a design decides about what its scopes make, before the
/// scopes state it.
#[derive(Debug, Default)]
pub(crate) struct ScopeOutputs {
    pub(crate) made: MadeBodies,
    /// The scopes whose body history no stored data names.
    pub(crate) inferred: HashSet<String>,
    /// The kind of the bodies that a scope inserts, where its record does not
    /// state their form.
    pub(crate) inserted_kinds: HashMap<String, BodyKind>,
}
