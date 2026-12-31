// SPDX-License-Identifier: Apache-2.0
//! The ASM history that each feature scope reads, before and after it is
//! settled.

use std::collections::{HashMap, HashSet};

use crate::design::stored_results::Producer;

/// The histories of the states of the scopes, while evidence can still add to
/// them.
#[derive(Debug, Default)]
pub(crate) struct HistoryDraft {
    bound: HashMap<String, String>,
    inferred: HashSet<String>,
}

/// The history that each scope reads, once no evidence is left to add.
#[derive(Clone, Debug)]
pub(crate) struct ScopeHistories {
    bound: HashMap<String, String>,
    inferred: HashSet<String>,
}

impl HistoryDraft {
    pub(crate) fn of(&self, scope: &str) -> Option<&str> {
        self.bound.get(scope).map(String::as_str)
    }

    /// Binds a scope to the history that its stored data names.
    pub(crate) fn bind(&mut self, scope: &str, history: &str) {
        self.bound.insert(scope.to_owned(), history.to_owned());
    }

    pub(crate) fn is_inferred(&self, scope: &str) -> bool {
        self.inferred.contains(scope)
    }

    /// Binds a scope to a history that its stored data does not name.
    pub(crate) fn infer(&mut self, scope: String, history: String) {
        self.inferred.insert(scope.clone());
        self.bound.insert(scope, history);
    }

    /// Unbinds a scope whose selectors name different histories.
    pub(crate) fn release(&mut self, scope: &str) {
        self.bound.remove(scope);
    }

    /// Takes the bindings of the scopes that `held` accepts from `other` alone.
    pub(crate) fn replace(&mut self, other: Self, held: impl Fn(&str) -> bool) {
        self.bound.retain(|scope, _| !held(scope));
        self.inferred.retain(|scope| !held(scope));
        self.bound
            .extend(other.bound.into_iter().filter(|(scope, _)| held(scope)));
        self.inferred
            .extend(other.inferred.into_iter().filter(|scope| held(scope)));
    }

    /// A derived base group is one feature: an inference in one of its scopes
    /// is an inference of the scope that produces its bodies.
    pub(crate) fn settle(self, producers: &[Producer<'_>]) -> ScopeHistories {
        let Self {
            bound,
            mut inferred,
        } = self;
        for producer in producers {
            let mut group = producer.group.iter().flatten();
            if group.any(|scope| inferred.contains(&scope.id)) {
                inferred.insert(producer.scope.id.clone());
            }
        }
        ScopeHistories { bound, inferred }
    }
}

impl Default for ScopeHistories {
    fn default() -> Self {
        HistoryDraft::default().settle(&[])
    }
}

impl ScopeHistories {
    pub(crate) fn of(&self, scope: &str) -> Option<&str> {
        self.bound.get(scope).map(String::as_str)
    }

    pub(crate) fn is_inferred(&self, scope: &str) -> bool {
        self.inferred.contains(scope)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bound.is_empty()
    }

    /// The ids that the histories hold.
    pub(crate) fn texts(&self) -> impl Iterator<Item = &str> {
        self.bound
            .iter()
            .flat_map(|(scope, history)| [scope, history])
            .chain(&self.inferred)
            .map(String::as_str)
    }

    /// The histories of an archive member, under the ids of the archive.
    pub(crate) fn mapped(&self, map: impl Fn(&str) -> String) -> Self {
        Self {
            bound: self
                .bound
                .iter()
                .map(|(scope, history)| (map(scope), map(history)))
                .collect(),
            inferred: self.inferred.iter().map(|scope| map(scope)).collect(),
        }
    }

    /// The histories of the documents of one archive.
    pub(crate) fn joined(mut self, member: Self) -> Self {
        self.bound.extend(member.bound);
        self.inferred.extend(member.inferred);
        self
    }
}
