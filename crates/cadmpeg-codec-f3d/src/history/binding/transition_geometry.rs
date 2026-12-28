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

fn same_tokens_lease(
    lease: &ArchiveLease<'_>,
    before: ArchiveRecordKey,
    after: ArchiveRecordKey,
    ignore_first_ref: bool,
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
    if ignore_first_ref {
        match (left.next(), right.next()) {
            (Some(Ok(Token::Ref(_))), Some(Ok(Token::Ref(_)))) => {}
            (Some(Ok(a)), Some(Ok(b))) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
    loop {
        match (left.next(), right.next()) {
            (Some(Ok(a)), Some(Ok(b))) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Compare two archived revisions by non-attribute payload content, streaming
/// through [`TokenCursor`] with zero `TokenSlice` allocation.
pub(crate) fn same_content_lease(
    lease: &ArchiveLease<'_>,
    before: ArchiveRecordKey,
    after: ArchiveRecordKey,
) -> bool {
    same_tokens_lease(lease, before, after, true)
}

/// Compare two archived revisions by full payload equality (matching
/// `before.name == after.name && payload(before) == payload(after)`).
pub(crate) fn same_payload_lease(
    lease: &ArchiveLease<'_>,
    before: ArchiveRecordKey,
    after: ArchiveRecordKey,
) -> bool {
    same_tokens_lease(lease, before, after, false)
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

trait TransitionArchive {
    type Key: Copy;

    fn get(&self, revision: i64) -> Option<Self::Key>;
    fn head(&self, key: Self::Key) -> &str;
    fn is_attribute(&self, key: Self::Key) -> bool;
    fn same_content(&self, before: Self::Key, after: Self::Key) -> bool;
    fn changes_attributes_only(&self, before: Self::Key, after: Self::Key) -> bool;
    fn has_neg_one_coedge(&self, key: Self::Key) -> bool;
    fn ref_at(&self, key: Self::Key, index: usize) -> Option<i64>;
    fn extend_nonneg_refs(&self, key: Self::Key, out: &mut BTreeSet<i64>);
}

impl TransitionArchive for &ArchiveLease<'_> {
    type Key = ArchiveRecordKey;

    fn get(&self, revision: i64) -> Option<Self::Key> {
        self.archive().record_key(revision)
    }

    fn head(&self, key: Self::Key) -> &str {
        self.archive()
            .record_name(key)
            .and_then(|name| name.split('-').next())
            .unwrap_or("")
    }

    fn is_attribute(&self, key: Self::Key) -> bool {
        self.archive()
            .meta(key)
            .is_some_and(|meta| meta.has(RevisionMeta::IS_ATTRIBUTE))
    }

    fn same_content(&self, before: Self::Key, after: Self::Key) -> bool {
        same_content_lease(self, before, after)
    }

    fn changes_attributes_only(&self, before: Self::Key, after: Self::Key) -> bool {
        changes_attributes_only_lease(self, Some(before), Some(after))
    }

    fn has_neg_one_coedge(&self, key: Self::Key) -> bool {
        matches!(
            self.chunk(key, EDGE_COEDGE).ok().flatten(),
            Some(ChunkSummary::Ref(ChunkRef::Negative(-1)))
        )
    }

    fn ref_at(&self, key: Self::Key, index: usize) -> Option<i64> {
        self.chunk(key, index)
            .ok()
            .flatten()
            .and_then(ChunkSummary::as_slot)
            .map(cadmpeg_asm::history::SlotId::get)
    }

    fn extend_nonneg_refs(&self, key: Self::Key, out: &mut BTreeSet<i64>) {
        out.extend(
            self.archive()
                .nonneg_refs(key)
                .iter()
                .map(cadmpeg_asm::history::SlotId::get),
        );
    }
}

impl<'a> TransitionArchive for &'a HistoricalRecordArchive {
    type Key = &'a Record;

    fn get(&self, revision: i64) -> Option<Self::Key> {
        HistoricalRecordArchive::get(self, revision)
    }

    fn head(&self, key: Self::Key) -> &str {
        key.head()
    }

    fn is_attribute(&self, key: Self::Key) -> bool {
        key.is_attribute()
    }

    fn same_content(&self, before: Self::Key, after: Self::Key) -> bool {
        same_content(before, after)
    }

    fn changes_attributes_only(&self, before: Self::Key, after: Self::Key) -> bool {
        changes_attributes_only(Some(before), Some(after))
    }

    fn has_neg_one_coedge(&self, key: Self::Key) -> bool {
        matches!(key.chunk(EDGE_COEDGE), Some(Token::Ref(-1)))
    }

    fn ref_at(&self, key: Self::Key, index: usize) -> Option<i64> {
        key.ref_at(index)
    }

    fn extend_nonneg_refs(&self, key: Self::Key, out: &mut BTreeSet<i64>) {
        out.extend(key.chunks().filter_map(|token| match token {
            Token::Ref(reference) if *reference >= 0 => Some(*reference),
            _ => None,
        }));
    }
}

fn unchanged_with<V: SlotVersions, A: TransitionArchive>(
    transition: &AsmHistoricalTransition,
    older: &V,
    newer: &V,
    archive: &A,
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
    let key_of = |versions: &V, slot: &i64| {
        versions
            .revision_of(*slot)
            .and_then(|revision| archive.get(revision))
    };
    let same = |slot: &i64| {
        key_of(older, slot)
            .zip(key_of(newer, slot))
            .is_some_and(|(before, after)| archive.same_content(before, after))
    };
    let Some(free_edges) = inserted_saved_free_edges_with(transition, newer, archive) else {
        return false;
    };
    transition.previous_state_id.is_some()
        && families.iter().all(|family| {
            family.inserted.iter().all(|slot| free_edges.contains(slot))
                && family.deleted.is_empty()
                && family.updated.iter().all(same)
        })
        && transition.records.inserted.iter().all(|slot| {
            free_edges.contains(slot)
                || key_of(newer, slot).is_some_and(|k| archive.is_attribute(k))
        })
        && transition
            .records
            .deleted
            .iter()
            .all(|slot| key_of(older, slot).is_some_and(|k| archive.is_attribute(k)))
        && transition.records.updated.iter().all(|slot| {
            key_of(older, slot)
                .zip(key_of(newer, slot))
                .is_some_and(|(before, after)| archive.changes_attributes_only(before, after))
        })
}

fn inserted_saved_free_edges_with<V: SlotVersions, A: TransitionArchive>(
    transition: &AsmHistoricalTransition,
    newer: &V,
    archive: &A,
) -> Option<BTreeSet<i64>> {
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
            .and_then(|revision| archive.get(revision))
    };
    let mut vertices = BTreeSet::new();
    let mut curves = BTreeSet::new();
    for &slot in edges {
        let edge = key_of(slot)?;
        if !matches!(archive.head(edge), "edge" | "tedge") || !archive.has_neg_one_coedge(edge) {
            return None;
        }
        vertices.extend([
            archive.ref_at(edge, EDGE_START_VERTEX)?,
            archive.ref_at(edge, EDGE_END_VERTEX)?,
        ]);
        curves.insert(archive.ref_at(edge, EDGE_CURVE)?);
    }
    let mut points = BTreeSet::new();
    for &slot in &vertices {
        let vertex = key_of(slot)?;
        if !matches!(archive.head(vertex), "vertex" | "tvertex") {
            return None;
        }
        archive.extend_nonneg_refs(vertex, &mut points);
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

pub(crate) fn unchanged_lease<V: SlotVersions>(
    transition: &AsmHistoricalTransition,
    older: &V,
    newer: &V,
    lease: &ArchiveLease<'_>,
) -> bool {
    unchanged_with(transition, older, newer, &lease)
}

pub(crate) fn unchanged<V: SlotVersions>(
    transition: &AsmHistoricalTransition,
    older: &V,
    newer: &V,
    archive: &HistoricalRecordArchive,
) -> bool {
    unchanged_with(transition, older, newer, &archive)
}
