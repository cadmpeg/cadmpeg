// SPDX-License-Identifier: Apache-2.0
//! The states that a timeline item with no scope tail takes from the scopes
//! it owns, each in the history of the component of its scope.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{before, scope_history, History, Kind, Part, Tail};
use crate::design_v11::records::Records;
use crate::ids::{native_stream, DEFAULT_STREAM};
use crate::records::feature::derived_base::{
    derived_base_groups, derived_base_owner, is_derived_base, timeline_items,
};
use crate::records::feature::scope::DesignParameterScope;

/// The states of the scopes of one component that an item owns.
#[derive(Clone, Copy)]
pub(super) struct Owned<'a> {
    /// The last of the states, and the state before the scope that stores it.
    pub(super) tail: Tail<'a>,
    /// The item creates the component: its history holds no body before the
    /// item.
    pub(super) created: bool,
}

/// The states that timeline items own, by stream and record index of the
/// item, or of the scope that takes the position of the item.
#[derive(Default)]
pub(super) struct Items<'a> {
    owned: HashMap<(&'a str, u64), Vec<Owned<'a>>>,
    /// Why no owned state of a history is taken, by history index.
    pub(super) unread: BTreeMap<usize, String>,
}

/// One component of an item: the record of its scope, or its owner
/// collection where the item creates it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Component {
    Derived(u32),
    Created(u32),
}

impl<'a> Items<'a> {
    /// The items of `records` that own scopes, which bind `histories`.
    pub(super) fn new(records: &'a Records, histories: &'a HashMap<String, String>) -> Self {
        let scopes = &records.design_parameter_scopes;
        let items = timeline_items(&records.design_feature_timelines);
        let stream_of =
            |scope: &'a DesignParameterScope| native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
        let recorded = scopes
            .iter()
            .map(|scope| (stream_of(scope), u64::from(scope.record_index)))
            .collect::<HashSet<_>>();
        let mut components =
            BTreeMap::<(&str, u64), BTreeMap<Component, Vec<&DesignParameterScope>>>::new();
        for scope in scopes {
            let stream = stream_of(scope);
            if items.contains(&(stream, u64::from(scope.record_index))) {
                continue;
            }
            let (item, component) = if is_derived_base(scope) {
                let Some(owner) = derived_base_owner(scope) else {
                    continue;
                };
                (owner, Component::Derived(scope.record_index))
            } else if let Some(created) = scope.component_item {
                (
                    created.item.value,
                    Component::Created(created.collection.value),
                )
            } else {
                continue;
            };
            let key = (stream, u64::from(item));
            let changes = scope.history_state_id().is_some()
                && scope.history_state_id() != scope.previous_history_state_id();
            if changes && items.contains(&key) && !recorded.contains(&key) {
                components
                    .entry(key)
                    .or_default()
                    .entry(component)
                    .or_default()
                    .push(scope);
            }
        }
        let mut owned = HashMap::new();
        if !components.is_empty() {
            for ((stream, owner), group) in derived_base_groups(scopes) {
                let Some((first, parts)) = group
                    .first()
                    .zip(components.get(&(stream, u64::from(owner))))
                else {
                    continue;
                };
                let others = parts
                    .iter()
                    .filter(|(component, _)| {
                        !group
                            .iter()
                            .any(|scope| **component == Component::Derived(scope.record_index))
                    })
                    .map(|(component, scopes)| state(*component, scopes, histories))
                    .collect::<Vec<_>>();
                if !others.is_empty() {
                    owned.insert((stream, u64::from(first.record_index)), others);
                }
            }
        }
        owned.extend(components.into_iter().map(|(key, parts)| {
            let parts = parts
                .into_iter()
                .map(|(component, scopes)| state(component, &scopes, histories))
                .collect();
            (key, parts)
        }));
        Self {
            owned,
            unread: BTreeMap::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.owned.is_empty()
    }

    pub(super) fn get(&self, stream: &str, record: u64) -> Option<&[Owned<'a>]> {
        self.owned.get(&(stream, record)).map(Vec::as_slice)
    }

    /// `kind`, the state of an item by its own scope tail, with the states
    /// `owned` of the scopes that the item owns. An item whose tail is read
    /// and binds no state keeps `kind`, and so does an item none of whose
    /// owned states lies in one of `histories`. `body_states` are the native
    /// ids of the states that hold a body.
    pub(super) fn kind(
        &self,
        kind: Kind,
        owned: &[Owned<'_>],
        histories: &[History<'_>],
        body_states: &BTreeSet<String>,
    ) -> Kind {
        if !matches!(kind, Kind::Tailless | Kind::Bound { .. }) {
            return kind;
        }
        let mut found = BTreeMap::<usize, Vec<Part>>::new();
        for part in kind.parts() {
            found.entry(part.history).or_default().push(part);
        }
        let mut open = BTreeSet::new();
        for owned in owned {
            match place(owned, histories, body_states) {
                Ok(part) => match self.unread.get(&part.history) {
                    Some(reason) => {
                        open.insert(format!(
                            "the states of {} are not read ({reason})",
                            histories[part.history].blob.stream
                        ));
                    }
                    None => found.entry(part.history).or_default().push(part),
                },
                Err(reason) => {
                    open.insert(reason);
                }
            }
        }
        let mut parts = Vec::new();
        for (history, found) in found {
            match found.as_slice() {
                [one] => parts.push(*one),
                _ => {
                    open.insert(format!(
                        "several components store states of {}",
                        histories[history].blob.stream
                    ));
                }
            }
        }
        if parts.is_empty() || parts.iter().copied().eq(kind.parts()) && open.is_empty() {
            return kind;
        }
        Kind::Owned {
            parts,
            open: (!open.is_empty()).then(|| open.into_iter().collect::<Vec<_>>().join("; ")),
        }
    }
}

/// The states that `scopes`, the scopes of `component`, store.
fn state<'a>(
    component: Component,
    scopes: &[&'a DesignParameterScope],
    histories: &'a HashMap<String, String>,
) -> Owned<'a> {
    let last = scopes.iter().max_by_key(|scope| scope.history_state_id());
    let mut bound = scopes
        .iter()
        .filter_map(|scope| histories.get(&scope.id))
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter();
    let history = bound.next().filter(|_| bound.next().is_none());
    let unheld = scopes.iter().find_map(|scope| {
        scope
            .tail_flags
            .filter(|flags| flags.no_result || flags.rolled_back)
    });
    Owned {
        tail: Tail {
            state: last.and_then(|scope| scope.history_state_id()),
            previous: last.and_then(|scope| scope.previous_history_state_id()),
            flags: unheld,
            history,
        },
        created: matches!(component, Component::Created(_)),
    }
}

/// Where the state after the item lies among `histories` for the component
/// of `owned`, or why it is not placed.
fn place(
    owned: &Owned<'_>,
    histories: &[History<'_>],
    body_states: &BTreeSet<String>,
) -> Result<Part, String> {
    let state = owned
        .tail
        .state
        .ok_or("a scope that it owns stores no history state")?;
    if owned.tail.flags.is_some() {
        return Err(format!(
            "the scope tail that stores state {state} flags it as rolled back or as holding no current result"
        ));
    }
    let storing = (0..histories.len()).filter(|at| histories[*at].states.contains_key(&state));
    let history = scope_history(histories, &owned.tail, storing).ok_or_else(|| {
        format!("the history that stores state {state} of a scope that it owns is not known")
    })?;
    let states = &histories[history].states;
    let previous = if owned.created {
        let root = states
            .first_key_value()
            .filter(|(root, id)| **root < state && !body_states.contains(*id))
            .map(|(root, _)| *root);
        if root.is_none() {
            return Err(format!(
                "{} stores no state without a body before state {state}",
                histories[history].blob.stream
            ));
        }
        root
    } else {
        before(states, state, owned.tail.previous)
    };
    Ok(Part {
        history,
        state,
        previous,
    })
}
