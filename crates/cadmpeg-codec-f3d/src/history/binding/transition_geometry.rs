// SPDX-License-Identifier: Apache-2.0
use super::{Record, Token};
use cadmpeg_asm::history::content::{changes_attributes_only, same_content};
use cadmpeg_f3d_native::history_records::archive::HistoricalRecordArchive;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::AsmHistoricalTransition;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) trait SlotVersions {
    fn revision_of(&self, slot: i64) -> Option<i64>;
}

impl SlotVersions for BTreeMap<i64, i64> {
    #[inline]
    fn revision_of(&self, slot: i64) -> Option<i64> {
        self.get(&slot).copied()
    }
}

impl SlotVersions for FastMap<i64, i64> {
    #[inline]
    fn revision_of(&self, slot: i64) -> Option<i64> {
        self.get(&slot).copied()
    }
}

const EDGE_START_VERTEX: usize = 3;
const EDGE_END_VERTEX: usize = 5;
const EDGE_COEDGE: usize = 7;
const EDGE_CURVE: usize = 8;

pub(crate) fn unchanged<V: SlotVersions>(
    transition: &AsmHistoricalTransition,
    older: &V,
    newer: &V,
    archive: &HistoricalRecordArchive,
) -> bool {
    let topology = &transition.topology;
    let families = [
        &topology.bodies,
        &topology.regions,
        &topology.shells,
        &topology.faces,
        &topology.loops,
        &topology.coedges,
        &topology.edges,
        &topology.vertices,
        &topology.surfaces,
        &topology.curves,
        &topology.pcurves,
        &topology.points,
    ];
    let record = |versions: &V, slot: &i64| {
        versions
            .revision_of(*slot)
            .and_then(|revision| archive.get(revision))
    };
    let same = |slot: &i64| {
        record(older, slot)
            .zip(record(newer, slot))
            .is_some_and(|(before, after)| same_content(before, after))
    };
    let Some(free_edges) = inserted_saved_free_edges(transition, newer, archive) else {
        return false;
    };
    transition.previous_state_id.is_some()
        && families.iter().all(|family| {
            family.inserted.iter().all(|slot| free_edges.contains(slot))
                && family.deleted.is_empty()
                && family.updated.iter().all(same)
        })
        && transition.records.inserted.iter().all(|slot| {
            free_edges.contains(slot) || record(newer, slot).is_some_and(Record::is_attribute)
        })
        && transition
            .records
            .deleted
            .iter()
            .all(|slot| record(older, slot).is_some_and(Record::is_attribute))
        && transition.records.updated.iter().all(|slot| {
            record(older, slot)
                .zip(record(newer, slot))
                .is_some_and(|(before, after)| changes_attributes_only(Some(before), Some(after)))
        })
}

fn inserted_saved_free_edges<V: SlotVersions>(
    transition: &AsmHistoricalTransition,
    newer: &V,
    archive: &HistoricalRecordArchive,
) -> Option<BTreeSet<i64>> {
    let topology = &transition.topology;
    let edges = &topology.edges.inserted;
    if topology.bodies.inserted != *edges
        || topology.regions.inserted != *edges
        || topology.shells.inserted != *edges
    {
        return None;
    }
    let record = |slot: i64| {
        newer
            .revision_of(slot)
            .and_then(|revision| archive.get(revision))
    };
    let mut vertices = BTreeSet::new();
    let mut curves = BTreeSet::new();
    for &slot in edges {
        let edge = record(slot)?;
        if !matches!(edge.head(), "edge" | "tedge")
            || !matches!(edge.chunk(EDGE_COEDGE), Some(Token::Ref(-1)))
        {
            return None;
        }
        vertices.extend([
            edge.ref_at(EDGE_START_VERTEX)?,
            edge.ref_at(EDGE_END_VERTEX)?,
        ]);
        curves.insert(edge.ref_at(EDGE_CURVE)?);
    }
    let mut points = BTreeSet::new();
    for &slot in &vertices {
        let vertex = record(slot)?;
        if !matches!(vertex.head(), "vertex" | "tvertex") {
            return None;
        }
        points.extend(vertex.chunks().filter_map(|token| match token {
            Token::Ref(reference) if *reference >= 0 => Some(*reference),
            _ => None,
        }));
    }
    let within =
        |inserted: &[i64], used: &BTreeSet<i64>| inserted.iter().all(|slot| used.contains(slot));
    (within(&topology.vertices.inserted, &vertices)
        && within(&topology.curves.inserted, &curves)
        && within(&topology.points.inserted, &points))
    .then(|| {
        edges
            .iter()
            .chain(&topology.vertices.inserted)
            .chain(&topology.curves.inserted)
            .chain(&topology.points.inserted)
            .copied()
            .collect()
    })
}
