// SPDX-License-Identifier: Apache-2.0
//! Edges of the body state before an edge treatment
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! A treatment's edge ids are matched attributes of the body before the
//! feature, in the state one older than the state that first names the
//! feature. That state holds the named edge in one piece, or in several pieces
//! when an earlier feature cut it. A piece that the treatment's own step
//! removes or changes is an input edge of the treatment.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use cadmpeg_asm::nurbs::toks::SubtypeTable;
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{u64_from_index, unique_index, work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;

use super::{SelectedEdge, StoredSelector};
use crate::feature::history_states::{Closed, Cut, Walked};

// resource-cap: MAX_INPUT_STATES = 4
const MAX_INPUT_STATES: usize = 8;

// resource-cap: MAX_INPUT_STATE_WORK = 4
const MAX_INPUT_STATE_WORK: usize = 1 << 22;

const WINDOW_DEPTH: usize = 4;

struct Attribute {
    /// Entity slot of the attribute record.
    slot: i64,
    /// Revision identifier of the attribute record.
    revision: i64,
    /// Selector source index and key that the attribute names.
    pair: (u32, u32),
    /// Entity slot of the edge record that the attribute names.
    owner: i64,
    /// The stored qualifier of the attribute.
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
    before: &BTreeMap<i64, i64>,
    after: &BTreeMap<i64, Option<i64>>,
) -> Vec<(i64, bool)> {
    let mut pieces: Vec<(i64, bool)> = Vec::new();
    for attribute in attributes {
        if attribute.pair != pair || before.get(&attribute.slot) != Some(&attribute.revision) {
            continue;
        }
        let Some(live) = before.get(&attribute.owner).copied() else {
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
    versions: &BTreeMap<i64, i64>,
    slot: i64,
) -> Option<&'a Record> {
    archive.get(versions.get(&slot)?)
}

fn window<'a>(
    archive: &'a HashMap<i64, Record>,
    versions: &BTreeMap<i64, i64>,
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
            if !windowed(child.head()) {
                continue;
            }
            records.insert(*reference, child);
            queue.push_back((*reference, depth + 1));
        }
    }
    records
}

fn resolve(
    ctx: &DecodeContext<'_>,
    archive: &HashMap<i64, Record>,
    attributes: &[Attribute],
    selectors: &HashMap<u32, &StoredSelector>,
    sources: &[u32],
    before: &BTreeMap<i64, i64>,
    after: &BTreeMap<i64, Option<i64>>,
) -> Result<HashMap<u32, SelectedEdge>, CodecError> {
    let mut windows = Vec::new();
    for &source in sources {
        let Some(selector) = selectors.get(&source) else {
            continue;
        };
        let pieces = pieces(
            attributes,
            (selector.source, selector.key),
            archive,
            before,
            after,
        );
        if pieces.is_empty() {
            continue;
        }
        let records = window(
            archive,
            before,
            &pieces.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(),
        );
        windows.push((source, pieces, records));
    }
    if windows.is_empty() {
        return Ok(HashMap::new());
    }
    // A subtype reference numbers the definitions of the state's live record
    // table in entity-slot order, so the table spans every live record, not
    // only the windows of the resolved pieces.
    let live = before
        .values()
        .filter_map(|revision| archive.get(revision))
        .collect::<Vec<_>>();
    let subtypes = SubtypeTable::from_record_refs(&live);
    let mut edges = HashMap::new();
    for (source, pieces, records) in windows {
        let Some((owner, _)) = pieces.first().copied() else {
            continue;
        };
        let Some(edge) = records.get(&owner).copied() else {
            continue;
        };
        let Some((geometry, fitted)) =
            super::super::geometry::revision(ctx, edge, &records, &subtypes)?
        else {
            continue;
        };
        let Some(selector) = selectors.get(&source) else {
            continue;
        };
        let Some(item) = selector.item.record_ordinal() else {
            continue;
        };
        edges.insert(
            source,
            SelectedEdge {
                owner,
                owners: pieces.len(),
                item,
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
    wanted: &[(u32, Vec<u32>)],
) -> Result<HashMap<u32, SelectedEdge>, CodecError> {
    let selectors = unique_index(selectors.iter().map(|selector| (selector.source, selector)))
        .into_iter()
        .filter_map(|(source, selector)| Some((source, selector?)))
        .collect::<HashMap<_, _>>();
    if wanted.is_empty() || selectors.is_empty() {
        return Ok(HashMap::new());
    }
    let mut before = BTreeMap::<u32, Vec<u32>>::new();
    let mut after = BTreeSet::new();
    for (feature, sources) in wanted {
        let Some(ordinal) = closed.index.first.get(feature).copied() else {
            continue;
        };
        let Some(older) = ordinal.checked_sub(1) else {
            continue;
        };
        before
            .entry(older)
            .or_default()
            .extend(sources.iter().copied());
        after.insert(ordinal);
    }
    while before.len() > MAX_INPUT_STATES {
        let Some((ordinal, _)) = before.pop_last() else {
            break;
        };
        after.remove(&(ordinal + 1));
    }
    let Some((&oldest, _)) = before.first_key_value() else {
        return Ok(HashMap::new());
    };
    let Some(archive) = closed.archive() else {
        return Ok(HashMap::new());
    };
    let attributes = attributes(archive, schema);
    let named = named_slots(&attributes);
    let work = WorkBudget::new(MAX_INPUT_STATE_WORK);
    let mut newer = HashMap::<u32, BTreeMap<i64, Option<i64>>>::new();
    let mut edges = HashMap::new();
    let walked = closed.walk_back_to(oldest, |state| {
        if after.contains(&state.ordinal) {
            if !work.charge_by(work_units(named.len())) {
                return Err(Cut::Bounded);
            }
            newer.insert(
                state.ordinal,
                named
                    .iter()
                    .map(|slot| (*slot, state.versions.get(slot).copied()))
                    .collect(),
            );
        }
        let Some(sources) = before.get(&state.ordinal) else {
            return Ok(());
        };
        if !work.charge_by(work_units(state.versions.len())) {
            return Err(Cut::Bounded);
        }
        let later = state
            .ordinal
            .checked_add(1)
            .and_then(|later| newer.get(&later))
            .cloned()
            .unwrap_or_default();
        edges.extend(resolve(
            ctx,
            archive,
            &attributes,
            &selectors,
            sources,
            state.versions,
            &later,
        )?);
        Ok(())
    })?;
    if walked == Walked::Bounded {
        return Ok(HashMap::new());
    }
    ctx.charge_entities(
        u64_from_index(edges.len()),
        "join Inventor treatment edges to their input state",
    )?;
    Ok(edges)
}

#[cfg(test)]
mod tests;
