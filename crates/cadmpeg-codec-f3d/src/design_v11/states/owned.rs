// SPDX-License-Identifier: Apache-2.0
//! The states that a timeline item with no scope tail takes from the scopes
//! it owns, each in the history of the component of its scope.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;

use super::{before, scope_history, Entry, History, Kind, Moves, Part, Role, Tail};
use crate::design_v11::records::Records;
use cadmpeg_f3d_native::ids::{native_stream, DEFAULT_STREAM};
use cadmpeg_f3d_native::records::feature::component_item::can_change_bodies;
use cadmpeg_f3d_native::records::feature::derived_base::{
    derived_base_groups, is_derived_base, linked_scopes, named_owner, owner_is_assumed,
    timeline_items,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

// resource-cap: MAX_OWNED_READINGS = 4
const MAX_OWNED_READINGS: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct Owned<'a> {
    pub(super) tail: Tail<'a>,
    pub(super) created: bool,
    pub(super) unread: bool,
}

impl Owned<'_> {
    const UNREAD: Self = Self {
        tail: Tail {
            state: None,
            previous: None,
            flags: None,
            history: None,
            linked: &[],
        },
        created: false,
        unread: true,
    };
}

#[derive(Default)]
pub(super) struct Items<'a> {
    owned: HashMap<(&'a str, u64), Vec<Owned<'a>>>,
    creating: HashSet<(&'a str, u64)>,
    left: HashSet<(&'a str, u64)>,
    /// The scopes that each item is only assumed to own (DR-122).
    assumed: HashMap<(&'a str, u64), Vec<Owned<'a>>>,
    /// The histories in which no assumed scope gives a state.
    refused: BTreeSet<usize>,
    pub(super) unread: BTreeMap<usize, String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Component {
    Derived(u32),
    Created(u32),
}

impl<'a> Items<'a> {
    pub(super) fn stateless(records: &'a Records) -> Self {
        Self {
            creating: records
                .design_parameter_scopes
                .iter()
                .filter_map(|scope| {
                    let stream = native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
                    Some((stream, u64::from(scope.component_item?.item.value)))
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(super) fn new(records: &'a Records, histories: &'a HashMap<String, String>) -> Self {
        let scopes = &records.design_parameter_scopes;
        let items = timeline_items(&records.design_feature_timelines);
        let stream_of =
            |scope: &'a DesignParameterScope| native_stream(&scope.id).unwrap_or(DEFAULT_STREAM);
        let recorded = scopes
            .iter()
            .map(|scope| (stream_of(scope), u64::from(scope.record_index)))
            .collect::<HashSet<_>>();
        let linked = linked_scopes(scopes, &items);
        let mut components =
            BTreeMap::<(&str, u64), BTreeMap<Component, Vec<&DesignParameterScope>>>::new();
        let mut unread = HashSet::<(&'a str, bool)>::new();
        let mut left = HashSet::new();
        let mut assumed = HashMap::<_, Vec<_>>::new();
        for scope in scopes {
            let stream = stream_of(scope);
            let own = (stream, u64::from(scope.record_index));
            if items.contains(&own) {
                continue;
            }
            let is_linked = linked.contains(&own);
            let derived = is_derived_base(scope);
            let named = named_owner(scope)
                .filter(|owner| derived && items.contains(&(stream, u64::from(*owner))));
            if scope.component_unread && named.is_none() && !is_linked {
                unread.insert((stream, false));
                if derived {
                    unread.insert((stream, true));
                }
            }
            let (item, component) = if let Some(owner) = named {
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
            if can_change_bodies(scope) && items.contains(&key) && !recorded.contains(&key) {
                if owner_is_assumed(scope) {
                    let owned = state(component, &[scope], histories);
                    assumed.entry(key).or_default().push(owned);
                    continue;
                }
                if is_linked {
                    left.insert(own);
                    continue;
                }
                components
                    .entry(key)
                    .or_default()
                    .entry(component)
                    .or_default()
                    .push(scope);
            }
        }
        let is_open =
            |stream: &'a str, parts: &BTreeMap<Component, Vec<&'a DesignParameterScope>>| {
                parts
                    .keys()
                    .any(|part| unread.contains(&(stream, matches!(part, Component::Derived(_)))))
            };
        let mut owned = HashMap::new();
        if !components.is_empty() {
            for ((stream, owner), group) in derived_base_groups(scopes) {
                let Some((first, parts)) = group
                    .first()
                    .zip(components.get(&(stream, u64::from(owner))))
                else {
                    continue;
                };
                let mut others = parts
                    .iter()
                    .filter(|(component, _)| {
                        !group
                            .iter()
                            .any(|scope| **component == Component::Derived(scope.record_index))
                    })
                    .map(|(component, scopes)| state(*component, scopes, histories))
                    .collect::<Vec<_>>();
                if is_open(stream, parts) {
                    others.push(Owned::UNREAD);
                }
                if !others.is_empty() {
                    owned.insert((stream, u64::from(first.record_index)), others);
                }
            }
        }
        owned.extend(components.into_iter().map(|(key, parts)| {
            let open = is_open(key.0, &parts);
            let mut parts = parts
                .into_iter()
                .map(|(component, scopes)| state(component, &scopes, histories))
                .collect::<Vec<_>>();
            if open {
                parts.push(Owned::UNREAD);
            }
            (key, parts)
        }));
        Self {
            owned,
            left,
            assumed,
            ..Self::stateless(records)
        }
    }

    pub(super) fn within(mut self, items: &BTreeMap<FeatureId, (String, u64)>) -> Self {
        let members = items
            .values()
            .map(|(stream, record)| (stream.as_str(), *record))
            .collect::<HashSet<_>>();
        self.owned.retain(|key, _| members.contains(key));
        self.assumed.retain(|key, _| members.contains(key));
        self
    }

    /// The readings of the owned scopes, the first that holds first: with the
    /// scopes that an item is only assumed to own, then without them.
    pub(super) fn readings(self) -> impl Iterator<Item = Self> {
        let stated = (!self.assumed.is_empty()).then(|| Self {
            owned: self.owned.clone(),
            creating: self.creating.clone(),
            left: self.left.clone(),
            ..Self::default()
        });
        [Some(self), stated]
            .into_iter()
            .flatten()
            .filter(|items| !items.is_empty())
    }

    pub(super) fn settle<T>(
        mut self,
        mut read: impl FnMut(&Self) -> Result<(BTreeMap<usize, String>, T), CodecError>,
    ) -> Result<Option<T>, CodecError> {
        let mut readings = 0;
        while readings < MAX_OWNED_READINGS {
            let (unread, found) = read(&self)?;
            let known = |history: &usize| self.unread.contains_key(history);
            if unread.keys().all(known) {
                return Ok(Some(found));
            }
            if !self.assumed.is_empty() {
                let refused = |history: &usize| known(history) || self.refused.contains(history);
                if !unread.keys().all(refused) {
                    if self.refused.is_empty() {
                        self.refused.extend(unread.into_keys());
                    } else {
                        self.assumed.clear();
                    }
                    continue;
                }
            }
            self.unread.extend(unread);
            readings += 1;
        }
        Ok(None)
    }

    pub(super) fn creates(&self, stream: &str, record: u64) -> bool {
        self.creating.contains(&(stream, record))
    }

    pub(super) fn leaves(&self, stream: &str, record: u64) -> bool {
        self.left.contains(&(stream, record))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.owned.is_empty() && self.assumed.is_empty()
    }

    pub(super) fn get<'b>(&'b self, stream: &'b str, record: u64) -> Option<&'b [Owned<'a>]> {
        self.owned.get(&(stream, record)).map(Vec::as_slice)
    }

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
        let (parts, open) = self.parts(&kind, owned, histories, body_states);
        if parts.is_empty() || parts.iter().copied().eq(kind.parts()) && open.is_empty() {
            return kind;
        }
        Kind::Owned {
            parts,
            open: (!open.is_empty()).then(|| joined(open)),
            assumed: false,
        }
    }

    /// Gives each item without a state those of the scopes that it is only assumed
    /// to own, in each history where they meet the states of the other items.
    pub(super) fn supplement(
        &self,
        entries: &mut [Entry<'_>],
        histories: &[History<'_>],
        body_states: &BTreeSet<String>,
    ) {
        let mut after = vec![Vec::<Option<i64>>::new(); histories.len()];
        for part in entries.iter().rev().flat_map(|entry| entry.kind.parts()) {
            after[part.history].push(part.previous);
        }
        let mut before = vec![None::<i64>; histories.len()];
        for entry in entries {
            for part in entry.kind.parts() {
                after[part.history].pop();
                before[part.history] = Some(part.state);
            }
            let without_state = entry.kind == Kind::Tailless
                || entry.kind == Kind::NoState && entry.role == Role::Outside;
            if entry.stateless || !without_state || entry.open.is_some() {
                continue;
            }
            let Some(owned) = self.assumed.get(&(entry.stream, entry.record)) else {
                continue;
            };
            let (parts, mut open) = self.parts(&entry.kind, owned, histories, body_states);
            let (parts, apart) = parts
                .into_iter()
                .filter(|part| part.previous != Some(part.state))
                .partition::<Vec<_>, _>(|part| {
                    !self.refused.contains(&part.history)
                        && joins(before[part.history], *part, after[part.history].last())
                });
            if parts.is_empty() {
                continue;
            }
            open.extend(apart.iter().map(|part| {
                format!(
                    "the other states of {} do not hold with state {}",
                    histories[part.history].blob.stream, part.state
                )
            }));
            for part in &parts {
                before[part.history] = Some(part.state);
            }
            entry.kind = Kind::Owned {
                parts,
                open: (!open.is_empty()).then(|| joined(open)),
                assumed: true,
            };
            entry.moves = Moves::of(entry.role, &entry.kind, !histories.is_empty());
        }
    }

    pub(super) fn unplaced(
        &self,
        owned: &[Owned<'_>],
        histories: &[History<'_>],
        body_states: &BTreeSet<String>,
    ) -> Option<String> {
        let (parts, open) = self.parts(&Kind::Tailless, owned, histories, body_states);
        (parts.is_empty() && !open.is_empty()).then(|| joined(open))
    }

    fn parts(
        &self,
        kind: &Kind,
        owned: &[Owned<'_>],
        histories: &[History<'_>],
        body_states: &BTreeSet<String>,
    ) -> (Vec<Part>, BTreeSet<String>) {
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
        (parts, open)
    }
}

/// Whether the state `before` of the last earlier item in the history of `part`
/// and the state before the next item in it, `after`, do not contradict `part`.
fn joins(before: Option<i64>, part: Part, after: Option<&Option<i64>>) -> bool {
    part.previous.is_some()
        && part.previous >= before
        && after.is_none_or(|after| *after >= Some(part.state))
}

fn joined(reasons: BTreeSet<String>) -> String {
    reasons.into_iter().collect::<Vec<_>>().join("; ")
}

fn state<'a>(
    component: Component,
    scopes: &[&'a DesignParameterScope],
    histories: &'a HashMap<String, String>,
) -> Owned<'a> {
    let last = scopes
        .iter()
        .max_by_key(|scope| scope.history_state_id())
        .filter(|_| {
            scopes
                .iter()
                .all(|scope| scope.history_state_id().is_some())
        });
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
            linked: &[],
        },
        created: matches!(component, Component::Created(_)),
        unread: false,
    }
}

fn place(
    owned: &Owned<'_>,
    histories: &[History<'_>],
    body_states: &BTreeSet<String>,
) -> Result<Part, String> {
    if owned.unread {
        return Err("the record of a component that it can own is not read".to_owned());
    }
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
