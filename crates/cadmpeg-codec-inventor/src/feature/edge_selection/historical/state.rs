// SPDX-License-Identifier: Apache-2.0
//! Edges of the body state before an edge treatment
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! A treatment's edge ids are matched attributes of the body before the
//! feature, in the state one older than the state that first names the
//! feature. That state holds the named edge in one piece, or in several pieces
//! when an earlier feature cut it. A piece that the treatment's own step
//! removes or changes is an input edge of the treatment.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use cadmpeg_asm::history::SlotVersions;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{u64_from_index, unique_entries, work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::identity_hash::FastBuildHasher;

use super::{EdgeKey, SelectedEdge, StoredSelector};
use crate::feature::history_states::{Closed, Cut, StateReader, Stream};

// resource-cap: MAX_INPUT_STATE_WORK = 4
pub(super) const MAX_INPUT_STATE_WORK: usize = 1 << 22;

const WINDOW_DEPTH: usize = 4;

struct Attribute {
    slot: i64,
    revision: i64,
    pair: (u32, u32),
    owner: i64,
    qualifier: i64,
}

fn windowed(kind: &str) -> bool {
    matches!(
        kind,
        "coedge"
            | "tcoedge"
            | "loop"
            | "face"
            | "vertex"
            | "tvertex"
            | "point"
            | "straight"
            | "ellipse"
            | "intcurve"
    )
}

fn attributes(archive: &HashMap<i64, Record>, schema: u32) -> Vec<Attribute> {
    let mut attributes = Vec::new();
    for (&revision, record) in archive {
        let Some((source, key, owner, qualifier)) = super::super::matched_qualified(record, schema)
        else {
            continue;
        };
        let Ok(slot) = i64::try_from(record.index) else {
            continue;
        };
        attributes.push(Attribute {
            slot,
            revision,
            pair: (source, key),
            owner,
            qualifier,
        });
    }
    attributes.sort_unstable_by_key(|attribute| (attribute.pair, attribute.owner, attribute.slot));
    attributes
}

fn named_slots(attributes: &[Attribute]) -> Vec<i64> {
    let mut slots = BTreeSet::new();
    for attribute in attributes {
        slots.insert(attribute.slot);
        slots.insert(attribute.owner);
    }
    slots.into_iter().collect()
}

fn pieces(
    attributes: &[Attribute],
    pair: (u32, u32),
    archive: &HashMap<i64, Record>,
    before: &SlotVersions,
    after: &HashMap<i64, Option<i64>, FastBuildHasher>,
) -> Vec<(i64, bool)> {
    let mut pieces: Vec<(i64, bool)> = Vec::new();
    for attribute in attributes {
        if attribute.pair != pair || before.get(attribute.slot) != Some(attribute.revision) {
            continue;
        }
        let Some(live) = before.get(attribute.owner) else {
            continue;
        };
        let Some(owner) = archive.get(&live) else {
            continue;
        };
        if !super::super::is_edge(owner) {
            continue;
        }
        if after.get(&attribute.owner).copied().flatten() == Some(live) {
            continue;
        }
        match pieces.iter_mut().find(|(slot, _)| *slot == attribute.owner) {
            Some((_, assumed)) => *assumed |= attribute.qualifier != 0,
            None => pieces.push((attribute.owner, attribute.qualifier != 0)),
        }
    }
    pieces.sort_unstable_by_key(|(slot, _)| *slot);
    pieces
}

fn at<'a>(
    archive: &'a HashMap<i64, Record>,
    versions: &SlotVersions,
    slot: i64,
) -> Option<&'a Record> {
    archive.get(&versions.get(slot)?)
}

fn window<'a>(
    archive: &'a HashMap<i64, Record>,
    versions: &SlotVersions,
    roots: &[i64],
) -> HashMap<i64, &'a Record> {
    let mut records = HashMap::<i64, &'a Record>::new();
    let mut queue = VecDeque::new();
    for &root in roots {
        if let Some(record) = at(archive, versions, root) {
            records.insert(root, record);
            queue.push_back((root, 0_usize));
        }
    }
    while let Some((slot, depth)) = queue.pop_front() {
        if depth >= WINDOW_DEPTH {
            continue;
        }
        let Some(record) = records.get(&slot).copied() else {
            continue;
        };
        for token in record.tokens.iter() {
            let Token::Ref(reference) = token else {
                continue;
            };
            if *reference < 0 || records.contains_key(reference) {
                continue;
            }
            let Some(child) = at(archive, versions, *reference) else {
                continue;
            };
            if !windowed(crate::feature::naming_attribute::record_head(child)) {
                continue;
            }
            records.insert(*reference, child);
            if let Some(next_depth) = depth.checked_add(1) {
                queue.push_back((*reference, next_depth));
            }
        }
    }
    records
}

fn resolve(
    ctx: &DecodeContext<'_>,
    stream: Stream<'_>,
    attributes: &[Attribute],
    selectors: &HashMap<EdgeKey, &StoredSelector>,
    keys: &[EdgeKey],
    before: &SlotVersions,
    after: &HashMap<i64, Option<i64>, FastBuildHasher>,
) -> Result<HashMap<EdgeKey, SelectedEdge>, CodecError> {
    let mut windows = Vec::new();
    for key in keys {
        let Some(selector) = selectors.get(key) else {
            continue;
        };
        let pieces = pieces(
            attributes,
            (selector.source, selector.key),
            stream.archive,
            before,
            after,
        );
        if pieces.is_empty() {
            continue;
        }
        let records = window(
            stream.archive,
            before,
            &pieces.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
        );
        windows.push((*key, pieces, records));
    }
    let mut edges = HashMap::new();
    for (key, pieces, records) in windows {
        let Some((owner, _)) = pieces.first().copied() else {
            continue;
        };
        let Some(edge) = records.get(&owner).copied() else {
            continue;
        };
        let Some((geometry, fitted)) =
            super::super::geometry::revision(ctx, edge, &records, stream.subtypes)?
        else {
            continue;
        };
        edges.insert(
            key,
            SelectedEdge {
                owner,
                owners: pieces.len(),
                faces: if pieces.len() == 1 {
                    super::super::adjacency::faces(owner, &records)
                } else {
                    None
                },
                geometry,
                fitted,
                qualifier_assumed: pieces.iter().any(|(_, assumed)| *assumed),
            },
        );
    }
    Ok(edges)
}

pub(super) fn selected(
    ctx: &DecodeContext<'_>,
    closed: &Closed<'_>,
    schema: u32,
    selectors: &[StoredSelector],
    wanted: &[(u32, Vec<EdgeKey>)],
    limit: usize,
) -> Result<HashMap<EdgeKey, SelectedEdge>, CodecError> {
    let selectors: HashMap<_, _> = unique_entries(
        selectors
            .iter()
            .filter_map(|selector| Some((selector.key()?, selector))),
    );
    if wanted.is_empty() || selectors.is_empty() {
        return Ok(HashMap::new());
    }
    let mut before = std::collections::BTreeMap::<u32, (usize, Vec<EdgeKey>)>::new();
    let mut after = HashSet::new();
    for (feature, keys) in wanted {
        let Some(ordinal) = closed.index.first.get(feature).copied() else {
            continue;
        };
        let Some(older) = ordinal.checked_sub(1) else {
            continue;
        };
        let (features, wanted) = before.entry(older).or_default();
        *features = features
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor input-state feature count overflow"))?;
        wanted.extend(keys.iter().copied());
        after.insert(ordinal);
    }
    let Some((&oldest, _)) = before.first_key_value() else {
        return Ok(HashMap::new());
    };
    let Some(stream) = closed.stream() else {
        return Ok(HashMap::new());
    };
    let attributes = attributes(stream.archive, schema);
    let named = named_slots(&attributes);
    let work = WorkBudget::new(limit);
    let mut newer = HashMap::<u32, HashMap<i64, Option<i64>, FastBuildHasher>>::new();
    let mut edges = HashMap::new();
    closed.walk_back_to(oldest, |state| {
        if after.contains(&state.ordinal) {
            if !work.charge_by(work_units(named.len())) {
                return Err(Cut::Bounded);
            }
            newer.insert(
                state.ordinal,
                named
                    .iter()
                    .map(|slot| (*slot, state.versions.get(*slot)))
                    .collect(),
            );
        }
        let Some((_, keys)) = before.get(&state.ordinal) else {
            return Ok(());
        };
        if !work.charge_by(work_units(state.versions.len())) {
            return Err(Cut::Bounded);
        }
        let later = state
            .ordinal
            .checked_add(1)
            .and_then(|later| newer.remove(&later))
            .unwrap_or_default();
        edges.extend(resolve(
            ctx,
            stream,
            &attributes,
            &selectors,
            keys,
            state.versions,
            &later,
        )?);
        before.remove(&state.ordinal);
        Ok(())
    })?;
    closed.note_cut(
        StateReader::TreatmentEdges,
        before.values().map(|(features, _)| features).sum(),
    );
    ctx.charge_entities(
        u64_from_index(edges.len()),
        "join Inventor treatment edges to their input state",
    )?;
    Ok(edges)
}

#[cfg(test)]
mod tests;
