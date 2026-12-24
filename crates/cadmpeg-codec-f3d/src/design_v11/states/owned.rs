// SPDX-License-Identifier: Apache-2.0
//! The states that a timeline item with no scope tail takes from the scopes
//! it owns, each in the history of the component of its scope.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;

use super::{before, scope_history, History, Kind, Part, Tail};
use crate::design_v11::records::Records;
use crate::ids::{native_stream, DEFAULT_STREAM};
use crate::records::feature::component_item::can_change_bodies;
use crate::records::feature::derived_base::{
    derived_base_groups, is_derived_base, named_owner, timeline_items,
};
use crate::records::feature::scope::DesignParameterScope;

/// The most readings of the stored states of one scope with owned states.
/// Each reading after the first leaves out the histories that an earlier one
/// did not read.
// resource-cap: MAX_OWNED_READINGS = 4
const MAX_OWNED_READINGS: usize = 4;

/// The states of the scopes of one component that an item owns.
#[derive(Clone, Copy)]
pub(super) struct Owned<'a> {
    /// The last of the states, and the state before the scope that stores it.
    pub(super) tail: Tail<'a>,
    /// The item creates the component: its history holds no body before the
    /// item.
    pub(super) created: bool,
    /// The item can own a component whose record does not read; the other
    /// fields then say nothing.
    pub(super) unread: bool,
}

impl Owned<'_> {
    /// A component that an item can own and that is not read.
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

/// The states that timeline items own, by stream and record index of the
/// item, or of the scope that takes the position of the item.
#[derive(Default)]
pub(super) struct Items<'a> {
    owned: HashMap<(&'a str, u64), Vec<Owned<'a>>>,
    /// The items that create the component of a scope, by stream and record
    /// index.
    creating: HashSet<(&'a str, u64)>,
    /// The scopes, by stream and record index, that an item would own if the
    /// document did not link them to another item.
    left: HashSet<(&'a str, u64)>,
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
    /// The items of `records`, which take no state of the scopes they own.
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
        // The scopes that the document links to a timeline item, which holds
        // their states.
        let linked = scopes
            .iter()
            .filter(|scope| items.contains(&(stream_of(scope), u64::from(scope.record_index))))
            .flat_map(|scope| {
                let stream = stream_of(scope);
                scope
                    .linked_scopes
                    .iter()
                    .map(move |linked| (stream, u64::from(*linked)))
            })
            .collect::<HashSet<_>>();
        let mut components =
            BTreeMap::<(&str, u64), BTreeMap<Component, Vec<&DesignParameterScope>>>::new();
        // The streams with a component that no item is known to own, and
        // whether a component-mirror item can own it.
        let mut unread = HashSet::<(&'a str, bool)>::new();
        let mut left = HashSet::new();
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
                // Either kind of item can own a derived base scope that names
                // no timeline item.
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
            ..Self::stateless(records)
        }
    }

    /// These states for the timeline items `items` alone.
    pub(super) fn within(mut self, items: &BTreeMap<FeatureId, (String, u64)>) -> Self {
        let members = items
            .values()
            .map(|(stream, record)| (stream.as_str(), *record))
            .collect::<HashSet<_>>();
        self.owned.retain(|key, _| members.contains(key));
        self
    }

    /// What `read` gives with these states, once it reads each history that
    /// they lie in and that no earlier reading left unread. `read` returns
    /// also why a history that owned states bind is not read. `None`
    /// where [`MAX_OWNED_READINGS`] readings do not suffice.
    pub(super) fn settle<T>(
        mut self,
        mut read: impl FnMut(&Self) -> Result<(BTreeMap<usize, String>, T), CodecError>,
    ) -> Result<Option<T>, CodecError> {
        for _ in 0..MAX_OWNED_READINGS {
            let (unread, found) = read(&self)?;
            let known = self.unread.len();
            self.unread.extend(unread);
            if self.unread.len() == known {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Whether the item `record` creates the component of a scope.
    pub(super) fn creates(&self, stream: &str, record: u64) -> bool {
        self.creating.contains(&(stream, record))
    }

    /// Whether an item leaves the scope `record` to the item that links it.
    pub(super) fn leaves(&self, stream: &str, record: u64) -> bool {
        self.left.contains(&(stream, record))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.owned.is_empty()
    }

    pub(super) fn get<'b>(&'b self, stream: &'b str, record: u64) -> Option<&'b [Owned<'a>]> {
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
        let (parts, open) = self.parts(&kind, owned, histories, body_states);
        if parts.is_empty() || parts.iter().copied().eq(kind.parts()) && open.is_empty() {
            return kind;
        }
        Kind::Owned {
            parts,
            open: (!open.is_empty()).then(|| joined(open)),
        }
    }

    /// Why no state of `owned` is placed, for an item with no state of its
    /// own.
    pub(super) fn unplaced(
        &self,
        owned: &[Owned<'_>],
        histories: &[History<'_>],
        body_states: &BTreeSet<String>,
    ) -> Option<String> {
        let (parts, open) = self.parts(&Kind::Tailless, owned, histories, body_states);
        (parts.is_empty() && !open.is_empty()).then(|| joined(open))
    }

    /// The states of `kind` and `owned`, one for each history, and why others
    /// are not placed.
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

fn joined(reasons: BTreeSet<String>) -> String {
    reasons.into_iter().collect::<Vec<_>>().join("; ")
}

/// The states that `scopes`, the scopes of `component`, store. The last of
/// them is not known where one of `scopes` stores none.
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

/// Where the state after the item lies among `histories` for the component
/// of `owned`, or why it is not placed.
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
