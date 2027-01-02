// SPDX-License-Identifier: Apache-2.0
//! The seeds of the `Pattern Feature` operations of a feature-history section,
//! and the features that each of their instances has.
//!
//! `siemens_nx.md` §7.1 "**Owned features.**" and "**Pattern members.**" state
//! them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::bytes::take_at;
use std::collections::{BTreeMap, BTreeSet};

use super::edge_picks::only;
use super::model_objects::{read_list_len, read_model_ref, read_state_object_id, ModelRef};
use super::operation_chain::ObjectStarts;
use super::operation_record::OperationPayload;
use super::pattern::PatternInstance;

/// Stands before the lists of the features that an operation owns.
const LISTS_ANCHOR: [u8; 9] = [0xff; 9];
/// Follows the class byte of a payload.
const HEADER: [u8; 4] = [0x00, 0x00, 0x01, 0x00];
const INPUT_MARK: [u8; 4] = [0xff, 0x80, 0x00, 0x00];
/// The length of the state at the end of a row of an owned feature.
const STATE_LEN: usize = 15;
/// Earlier `UGS::CM_FEATURES` revisions store 14-byte row states without the
/// trailing byte.
const LEGACY_STATE_LEN: usize = 14;
const STATE_MAX: u8 = 0x0f;

/// One instance of a pattern. An operation is its position in the list that
/// the caller gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternMember {
    /// The place in the grid of the pattern, from 0 in each direction.
    pub(crate) place: [u32; 2],
    /// The `Instance Feature` operations of the instance.
    pub(crate) instances: BTreeSet<usize>,
    /// The operations that these own.
    pub(crate) copies: BTreeSet<usize>,
}

/// What a `Pattern Feature` operation repeats, and its instances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternMembers {
    /// The seeds, in the order of the pattern.
    pub(crate) seeds: Vec<usize>,
    /// `None` where an instance or a feature that it owns does not read.
    pub(crate) copies: Option<PatternCopies>,
}

/// The operations of the seeds and of the instances of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PatternCopies {
    /// The seeds and the operations that they own.
    pub(crate) originals: BTreeSet<usize>,
    pub(crate) members: Vec<PatternMember>,
}

/// The seeds and members of each of `operations` that is a `Pattern Feature`.
/// An operation is given by the offset of its header in `section` and by its
/// payload. `None` where the seeds do not read.
pub(crate) fn pattern_members(
    section: &[u8],
    operations: &[(usize, OperationPayload<'_>)],
) -> Vec<Option<PatternMembers>> {
    let is_owner = |payload: &OperationPayload<'_>| {
        matches!(payload.name(), "Pattern Feature" | "Mirror Feature")
    };
    let history = operations
        .iter()
        .any(|(_, payload)| is_owner(payload))
        .then(|| History::read(section, operations))
        .flatten();
    let Some(history) = history else {
        return operations.iter().map(|_| None).collect();
    };
    operations
        .iter()
        .enumerate()
        .map(|(at, (_, payload))| match payload.name() {
            "Pattern Feature" => history.members(at),
            "Mirror Feature" => history.mirror_members(at),
            _ => None,
        })
        .collect()
}

pub(super) struct History<'a> {
    operations: &'a [(usize, OperationPayload<'a>)],
    /// The number of the object that holds each operation.
    holders: Vec<Option<usize>>,
    /// The operation that each object holds.
    places: BTreeMap<usize, usize>,
    /// The state length used by owned-feature rows in this section (15, or 14
    /// in earlier `UGS::CM_FEATURES` revisions).
    state_len: usize,
}

impl<'a> History<'a> {
    pub(super) fn read(
        section: &[u8],
        operations: &'a [(usize, OperationPayload<'a>)],
    ) -> Option<Self> {
        let objects = ObjectStarts::read(section)?;
        let holders = operations
            .iter()
            .map(|(header, _)| objects.containing(*header))
            .collect::<Vec<_>>();
        let places = holders
            .iter()
            .enumerate()
            .filter_map(|(place, holder)| Some(((*holder)?, place)))
            .collect();
        let state_len = detect_state_len(operations, &holders);
        Some(Self {
            operations,
            holders,
            places,
            state_len,
        })
    }

    fn members(&self, pattern: usize) -> Option<PatternMembers> {
        let payload = self.operations.get(pattern)?.1.payload();
        let holder = (*self.holders.get(pattern)?)?;
        let seeds = self.resolve_seed_ops(pattern_seeds(payload, holder)?)?;
        let copies = self.copies(pattern, payload, &seeds);
        Some(PatternMembers { seeds, copies })
    }

    fn mirror_members(&self, mirror: usize) -> Option<PatternMembers> {
        let payload = self.operations.get(mirror)?.1.payload();
        let holder = (*self.holders.get(mirror)?)?;
        let seeds = self.resolve_seed_ops(mirror_seeds(payload, holder)?)?;
        let copies = self.mirror_copies(mirror, &seeds);
        Some(PatternMembers { seeds, copies })
    }

    fn resolve_seed_ops(&self, objects: Vec<usize>) -> Option<Vec<usize>> {
        objects
            .into_iter()
            .map(|seed| self.places.get(&seed).copied())
            .collect()
    }

    fn mirror_copies(&self, mirror: usize, seeds: &[usize]) -> Option<PatternCopies> {
        let mut originals = BTreeSet::new();
        for seed in seeds {
            self.add_group(*seed, &mut originals)?;
        }
        let owned = self.owned(mirror)?;
        let [instance] = owned.results.as_slice() else {
            return None;
        };
        if self.operations.get(*instance)?.1.name() != "Instance Feature" {
            return None;
        }
        let mut copies = BTreeSet::new();
        for copy in self.owned(*instance)?.results {
            self.add_group(copy, &mut copies)?;
        }
        Some(PatternCopies {
            originals,
            members: vec![PatternMember {
                place: [1, 0],
                instances: BTreeSet::from([*instance]),
                copies,
            }],
        })
    }

    fn copies(&self, pattern: usize, payload: &[u8], seeds: &[usize]) -> Option<PatternCopies> {
        let mut originals = BTreeSet::new();
        for seed in seeds {
            self.add_group(*seed, &mut originals)?;
        }
        let places = instance_places(payload)?;
        let mut members = BTreeMap::<u32, PatternMember>::new();
        for instance in self.owned(pattern)?.results {
            if self.operations.get(instance)?.1.name() != "Instance Feature" {
                return None;
            }
            let number = instance_number(
                self.operations.get(instance)?.1.payload(),
                (*self.holders.get(instance)?)?,
            )?;
            let member = members.entry(number).or_insert(PatternMember {
                place: *places.get(&number.checked_sub(1)?)?,
                instances: BTreeSet::new(),
                copies: BTreeSet::new(),
            });
            member.instances.insert(instance);
            for copy in self.owned(instance)?.results {
                self.add_group(copy, &mut member.copies)?;
            }
        }
        (members.len() == places.len()).then(|| PatternCopies {
            originals,
            members: members.into_values().collect(),
        })
    }

    /// Adds `operation` and all that it owns to `group`.
    fn add_group(&self, operation: usize, group: &mut BTreeSet<usize>) -> Option<()> {
        let mut open = vec![operation];
        while let Some(next) = open.pop() {
            if group.insert(next) {
                let owned = self.owned(next)?;
                open.extend(owned.inputs);
                open.extend(owned.results);
            }
        }
        Some(())
    }

    /// The operations that `operation` owns.
    pub(super) fn owned(&self, operation: usize) -> Option<Owned> {
        let payload = self.operations.get(operation)?.1.payload();
        let owned =
            owned_objects_with_len(payload, (*self.holders.get(operation)?)?, self.state_len)?;
        let places = |objects: Vec<usize>| {
            objects
                .iter()
                .map(|object| self.places.get(object).copied())
                .collect::<Option<Vec<_>>>()
        };
        Some(Owned {
            inputs: places(owned.inputs)?,
            results: places(owned.results)?,
        })
    }
}

/// The features that a feature owns: those that it is made from, and those
/// that it makes.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Owned {
    pub(super) inputs: Vec<usize>,
    pub(super) results: Vec<usize>,
}

pub(super) fn literal(bytes: &[u8], at: &mut usize, expected: &[u8]) -> Option<()> {
    bytes.get(*at..)?.starts_with(expected).then_some(())?;
    *at = at.checked_add(expected.len())?;
    Some(())
}

pub(super) fn object(bytes: &[u8], at: &mut usize, holder: usize) -> Option<usize> {
    match read_model_ref(bytes, at, holder)? {
        ModelRef::Index(object) => Some(object),
        ModelRef::Null => None,
    }
}

/// The length of a list that can be empty: `00`, or `01` and the length.
pub(super) fn optional_len(bytes: &[u8], at: &mut usize) -> Option<usize> {
    if literal(bytes, at, &[0x00]).is_some() {
        return Some(0);
    }
    literal(bytes, at, &[0x01])?;
    read_list_len(bytes, at)
}

/// A list of nullable references, which the caller does not need.
fn skip_objects(bytes: &[u8], at: &mut usize, holder: usize) -> Option<()> {
    for _ in 0..optional_len(bytes, at)? {
        read_model_ref(bytes, at, holder)?;
    }
    Some(())
}

/// Selects `LEGACY_STATE_LEN` (14) only when no operation in the section has
/// a multi-row owned list reading at `STATE_LEN` (15) and at least one reads
/// strictly at `LEGACY_STATE_LEN` (14).
fn detect_state_len(
    operations: &[(usize, OperationPayload<'_>)],
    holders: &[Option<usize>],
) -> usize {
    let multi_row_hits = |state_len: usize| {
        operations
            .iter()
            .zip(holders.iter())
            .filter(|((_, payload), holder)| {
                let Some(holder) = **holder else {
                    return false;
                };
                owned_objects_with_len(payload.payload(), holder, state_len).is_some_and(|owned| {
                    owned
                        .inputs
                        .len()
                        .checked_add(owned.results.len())
                        .is_some_and(|count| count >= 2)
                })
            })
            .count()
    };
    if multi_row_hits(STATE_LEN) == 0 && multi_row_hits(LEGACY_STATE_LEN) > 0 {
        LEGACY_STATE_LEN
    } else {
        STATE_LEN
    }
}

/// The objects of the features that the operation in the object `holder` owns.
#[cfg(test)]
fn owned_objects(payload: &[u8], holder: usize) -> Option<Owned> {
    owned_objects_with_len(payload, holder, STATE_LEN)
}

/// The objects of the features that the operation in the object `holder` owns,
/// using `state_len` bytes for each row's trailing state.
fn owned_objects_with_len(payload: &[u8], holder: usize, state_len: usize) -> Option<Owned> {
    only(payload, |start| {
        let at = &mut { start };
        literal(payload, at, &LISTS_ANCHOR)?;
        skip_objects(payload, at, holder)?;
        skip_objects(payload, at, holder)?;
        Some(Owned {
            inputs: owned_rows(payload, at, holder, &INPUT_MARK, state_len)?,
            results: owned_rows(payload, at, holder, &[], state_len)?,
        })
    })
}

/// The objects of the rows `class, object, mark, number, state[state_len]`.
fn owned_rows(
    bytes: &[u8],
    at: &mut usize,
    holder: usize,
    mark: &[u8],
    state_len: usize,
) -> Option<Vec<usize>> {
    let len = optional_len(bytes, at)?;
    let class = *bytes.get(*at)?;
    (0..len)
        .map(|_| {
            literal(bytes, at, &[class])?;
            let row = object(bytes, at, holder)?;
            literal(bytes, at, mark)?;
            read_state_object_id(bytes, at)?;
            let state = take_at(bytes, at, state_len)?;
            state.iter().all(|value| *value <= STATE_MAX).then_some(row)
        })
        .collect()
}

fn read_seed_list(payload: &[u8], at: &mut usize, holder: usize) -> Option<Vec<usize>> {
    (0..read_list_len(payload, at)?)
        .map(|_| object(payload, at, holder))
        .collect()
}

/// The seeds at the head of a `Pattern Feature` payload.
fn pattern_seeds(payload: &[u8], holder: usize) -> Option<Vec<usize>> {
    let at = &mut 1;
    literal(payload, at, &HEADER)?;
    literal(payload, at, &[0x00, 0x01])?;
    read_seed_list(payload, at, holder)
}

/// The seeds at the head of a `Mirror Feature` payload. Both consecutive seed
/// lists must match.
fn mirror_seeds(payload: &[u8], holder: usize) -> Option<Vec<usize>> {
    let at = &mut 1;
    literal(payload, at, &HEADER)?;
    literal(payload, at, &[0x00, 0x01])?;
    let first = read_seed_list(payload, at, holder)?;
    literal(payload, at, &[0x01])?;
    let second = read_seed_list(payload, at, holder)?;
    (first == second).then_some(first)
}

/// The place of each instance of a `Pattern Feature` payload, by its key.
fn instance_places(payload: &[u8]) -> Option<BTreeMap<u32, [u32; 2]>> {
    let mut places = BTreeMap::new();
    for start in 0..payload.len() {
        if let Some((instance, _)) = PatternInstance::read_row_end(payload, &mut { start }) {
            places
                .insert(instance.key(), instance.place())
                .is_none()
                .then_some(())?;
        }
    }
    Some(places)
}

/// The number of the instance that an `Instance Feature` payload in the object
/// `holder` makes.
fn instance_number(payload: &[u8], holder: usize) -> Option<u32> {
    let at = &mut 1;
    literal(payload, at, &HEADER)?;
    for _ in 0..5 {
        read_model_ref(payload, at, holder)?;
    }
    if literal(payload, at, &[0x00]).is_none() {
        *at = at.checked_add(1_usize)?;
        for _ in 0..2 {
            read_model_ref(payload, at, holder)?;
        }
    }
    literal(payload, at, &[0x01])?;
    let len = read_list_len(payload, at)?;
    let class = *payload.get(*at)?;
    for _ in 0..len {
        literal(payload, at, &[class])?;
        object(payload, at, holder)?;
        for _ in 0..3 {
            skip_objects(payload, at, holder)?;
        }
        literal(payload, at, &[0x00, 0x00])?;
    }
    let number = read_state_object_id(payload, at)?;
    *at = at.checked_add(2_usize)?;
    literal(payload, at, &LISTS_ANCHOR)?;
    Some(number)
}

#[cfg(test)]
mod tests;
