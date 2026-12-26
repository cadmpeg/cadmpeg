// SPDX-License-Identifier: Apache-2.0
use super::{Record, Token};
use cadmpeg_asm::history::content::{changes_attributes_only, same_content};
use cadmpeg_asm::history::{
    ArchiveLease, ArchiveRecordKey, ChunkRef, ChunkSummary, RevisionMeta, TokenCursor,
};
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

/// Advance a [`TokenCursor`] past any embedded `End-of-ASM-History-Section`
/// name-chain prefix, matching `cadmpeg_asm::history::content::payload`.
pub(crate) fn payload_cursor<'a>(
    lease: &ArchiveLease<'a>,
    key: ArchiveRecordKey,
    name: &str,
) -> Option<TokenCursor<'a>> {
    let base = lease.cursor(key)?;
    let mut probe = base.clone();
    let mut rest = name;
    while let Some(Ok(token)) = probe.next() {
        match token {
            Token::SubIdent(part) => {
                let Some(tail) = rest
                    .strip_prefix(part.as_str())
                    .and_then(|suffix| suffix.strip_prefix('-'))
                else {
                    break;
                };
                rest = tail;
            }
            Token::Ident(part) if rest == part.as_str() => return Some(probe),
            _ => break,
        }
    }
    Some(base)
}

/// Compare two archived revisions by non-attribute payload content, streaming
/// through [`TokenCursor`] with zero `TokenSlice` allocation.
pub(crate) fn same_content_lease(
    lease: &ArchiveLease<'_>,
    before: ArchiveRecordKey,
    after: ArchiveRecordKey,
) -> bool {
    let archive = lease.archive();
    let (Some(before_name), Some(after_name)) =
        (archive.record_name(before), archive.record_name(after))
    else {
        return false;
    };
    if before_name != after_name {
        return false;
    }
    let (Some(mut left), Some(mut right)) = (
        payload_cursor(lease, before, before_name),
        payload_cursor(lease, after, after_name),
    ) else {
        return false;
    };
    let (first_left, first_right) = (left.next(), right.next());
    match (first_left, first_right) {
        (Some(Ok(Token::Ref(_))), Some(Ok(Token::Ref(_)))) => {}
        (Some(Ok(a)), Some(Ok(b))) if a == b => {}
        (None, None) => return true,
        _ => return false,
    }
    loop {
        match (left.next(), right.next()) {
            (Some(Ok(a)), Some(Ok(b))) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Compare two archived revisions by full payload equality (matching
/// `before.name == after.name && payload(before) == payload(after)`).
pub(crate) fn same_payload_lease(
    lease: &ArchiveLease<'_>,
    before: ArchiveRecordKey,
    after: ArchiveRecordKey,
) -> bool {
    let archive = lease.archive();
    let (Some(before_name), Some(after_name)) =
        (archive.record_name(before), archive.record_name(after))
    else {
        return false;
    };
    if before_name != after_name {
        return false;
    }
    let (Some(mut left), Some(mut right)) = (
        payload_cursor(lease, before, before_name),
        payload_cursor(lease, after, after_name),
    ) else {
        return false;
    };
    loop {
        match (left.next(), right.next()) {
            (Some(Ok(a)), Some(Ok(b))) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Whether the change between optional archived revisions touches attributes alone.
pub(crate) fn changes_attributes_only_lease(
    lease: &ArchiveLease<'_>,
    before: Option<ArchiveRecordKey>,
    after: Option<ArchiveRecordKey>,
) -> bool {
    let is_attr = |key: ArchiveRecordKey| {
        lease
            .archive()
            .meta(key)
            .is_some_and(|meta| meta.has(RevisionMeta::IS_ATTRIBUTE))
    };
    match (before, after) {
        (Some(before), Some(after)) => {
            (is_attr(before) && is_attr(after)) || same_content_lease(lease, before, after)
        }
        (before, after) => before.or(after).is_none_or(is_attr),
    }
}

pub(crate) fn unchanged_lease<V: SlotVersions>(
    transition: &AsmHistoricalTransition,
    older: &V,
    newer: &V,
    lease: &ArchiveLease<'_>,
) -> bool {
    let archive = lease.archive();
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
    let key_of = |versions: &V, slot: &i64| {
        versions
            .revision_of(*slot)
            .and_then(|revision| archive.record_key(revision))
    };
    let is_attr = |key: ArchiveRecordKey| {
        archive
            .meta(key)
            .is_some_and(|meta| meta.has(RevisionMeta::IS_ATTRIBUTE))
    };
    let same = |slot: &i64| {
        key_of(older, slot)
            .zip(key_of(newer, slot))
            .is_some_and(|(before, after)| same_content_lease(lease, before, after))
    };
    let Some(free_edges) = inserted_saved_free_edges_lease(transition, newer, lease) else {
        return false;
    };
    transition.previous_state_id.is_some()
        && families.iter().all(|family| {
            family.inserted.iter().all(|slot| free_edges.contains(slot))
                && family.deleted.is_empty()
                && family.updated.iter().all(same)
        })
        && transition
            .records
            .inserted
            .iter()
            .all(|slot| free_edges.contains(slot) || key_of(newer, slot).is_some_and(is_attr))
        && transition
            .records
            .deleted
            .iter()
            .all(|slot| key_of(older, slot).is_some_and(is_attr))
        && transition.records.updated.iter().all(|slot| {
            key_of(older, slot)
                .zip(key_of(newer, slot))
                .is_some_and(|(before, after)| {
                    changes_attributes_only_lease(lease, Some(before), Some(after))
                })
        })
}

fn inserted_saved_free_edges_lease<V: SlotVersions>(
    transition: &AsmHistoricalTransition,
    newer: &V,
    lease: &ArchiveLease<'_>,
) -> Option<BTreeSet<i64>> {
    let archive = lease.archive();
    let topology = &transition.topology;
    let edges = &topology.edges.inserted;
    if topology.bodies.inserted != *edges
        || topology.regions.inserted != *edges
        || topology.shells.inserted != *edges
    {
        return None;
    }
    let key_of = |slot: i64| {
        newer
            .revision_of(slot)
            .and_then(|revision| archive.record_key(revision))
    };
    let head_of = |key: ArchiveRecordKey| {
        archive
            .record_name(key)
            .and_then(|name| name.split('-').next())
            .unwrap_or("")
    };
    let mut vertices = BTreeSet::new();
    let mut curves = BTreeSet::new();
    for &slot in edges {
        let edge = key_of(slot)?;
        if !matches!(head_of(edge), "edge" | "tedge")
            || !matches!(
                lease.chunk(edge, EDGE_COEDGE).ok().flatten(),
                Some(ChunkSummary::Ref(ChunkRef::Negative(-1)))
            )
        {
            return None;
        }
        let start = lease
            .chunk(edge, EDGE_START_VERTEX)
            .ok()
            .flatten()
            .and_then(ChunkSummary::as_slot)?;
        let end = lease
            .chunk(edge, EDGE_END_VERTEX)
            .ok()
            .flatten()
            .and_then(ChunkSummary::as_slot)?;
        let curve = lease
            .chunk(edge, EDGE_CURVE)
            .ok()
            .flatten()
            .and_then(ChunkSummary::as_slot)?;
        vertices.extend([start.get(), end.get()]);
        curves.insert(curve.get());
    }
    let mut points = BTreeSet::new();
    for &slot in &vertices {
        let vertex = key_of(slot)?;
        if !matches!(head_of(vertex), "vertex" | "tvertex") {
            return None;
        }
        points.extend(archive.nonneg_refs(vertex).iter().map(|slot| slot.get()));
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
