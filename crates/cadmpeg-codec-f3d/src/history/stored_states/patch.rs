// SPDX-License-Identifier: Apache-2.0
//! The records of a stored state, patched from those of the state that the
//! walk decoded before it.
//!
//! Consecutive states of a walk share most of the rows of their graphs.
//! [`Patch`] keeps the units of the last decoded record table, which give
//! the rows of the next graph and the row of the last graph that each row
//! is ([`StreamUnits`]). It keeps the retention graph that the rows of the
//! last graph span, and the native-record charges of its kept rows. A row
//! of the next graph that is a row of the last graph keeps that row's edges
//! of the retention graph and its charges. Only the other rows are linked
//! into the retention graph and serialized. Where the caller gives back the
//! records of the last graph, the records of the next graph take the
//! records of the rows they share from them ([`live`]).

use std::rc::Rc;

use cadmpeg_asm::brep::units::{
    ArenaOrigins, DeltaDecoded, Origins, Source, StreamUnits, TailSegment, NEW,
};
use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_core::decode::{id_from_index, index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::ids::{BodyId, CurveId, SurfaceId};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex};
use cadmpeg_ir::unknown::UnknownRecord;

use crate::geometry_admission::{self, Note};

use super::StateRecords;

mod live;

type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type FastSet<T> = std::collections::HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

/// No row, position or node.
const NONE: usize = usize::MAX;

/// Number of entity arenas tracked for uniqueness on [`Graph`].
const ENTITY_ARENAS: usize = 12;

/// Entity arena index of `vertices` inside [`patch!`] (`0..12`).
const VERTEX_ARENA_IDX: u8 = 7;

/// Sentinel in `Graph::key_arena` for an unused node.
const UNUSED_ARENA: u8 = u8::MAX;

/// Sentinel in `Graph::key_arena` when multiple entity arenas share a node.
const MULTI_ARENA: u8 = u8::MAX - 1;

/// The guards under which [`Brep::qualify_ids`] rewrites a row of an
/// [`AsmBrep`] arena.
const ASM_ROW: [&str; 3] = [
    "rewrite F3D BREP typed fields",
    "rewrite ASM graph fields",
    "identity rewrite sequence",
];

/// The guards under which [`Brep::qualify_ids`] rewrites a field of an
/// [`AsmBrep`].
const ASM_FIELD: [&str; 2] = ["rewrite F3D BREP typed fields", "rewrite ASM graph fields"];

/// Runs `work` under the depth guards `operations`, outermost first.
fn within<R>(
    ctx: &DecodeContext<'_>,
    operations: &[&'static str],
    work: impl FnOnce() -> Result<R, CodecError>,
) -> Result<R, CodecError> {
    const INNER_HEADROOM: u64 = 32;
    if ctx.nesting_headroom()
        >= cadmpeg_core::decode::u64_from_index(operations.len()) + INNER_HEADROOM
    {
        return work();
    }
    enter_within(ctx, operations, work)
}

fn enter_within<R>(
    ctx: &DecodeContext<'_>,
    operations: &[&'static str],
    work: impl FnOnce() -> Result<R, CodecError>,
) -> Result<R, CodecError> {
    match operations {
        [] => work(),
        [a] => {
            let _a = ctx.enter_nested(a)?;
            work()
        }
        [a, b] => {
            let _a = ctx.enter_nested(a)?;
            let _b = ctx.enter_nested(b)?;
            work()
        }
        [a, b, c] => {
            let _a = ctx.enter_nested(a)?;
            let _b = ctx.enter_nested(b)?;
            let _c = ctx.enter_nested(c)?;
            work()
        }
        [a, rest @ ..] => {
            let _a = ctx.enter_nested(a)?;
            enter_within(ctx, rest, work)
        }
    }
}

/// An edge of the retention graph: from a node to a node it depends on.
type Link = (u32, u32);

/// The edge from `source` to `target`, nodes of a [`Graph`].
fn edge(source: usize, target: usize) -> Result<Link, CodecError> {
    id_from_index(source)
        .zip(id_from_index(target))
        .ok_or_else(|| CodecError::malformed("an F3D retention graph holds too many ids"))
}

#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct AdjOverflow(Vec<u32>);

/// Compact inline adjacency list storing up to 3 neighbors inline in 24 bytes
/// with boxed overflow only for higher-degree nodes.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct SmallAdj {
    inline: [u32; 3],
    len: u32,
    overflow: Option<Box<AdjOverflow>>,
}

impl SmallAdj {
    #[inline]
    fn push(&mut self, val: u32) {
        let len = index_from_u32(self.len);
        if len < 3 {
            self.inline[len] = val;
        } else {
            self.overflow
                .get_or_insert_with(|| Box::new(AdjOverflow(Vec::new())))
                .0
                .push(val);
        }
        self.len += 1;
    }

    #[inline]
    fn swap_remove_value(&mut self, val: u32) {
        let len = index_from_u32(self.len);
        let inline_len = len.min(3);
        if let Some(pos) = self.inline[..inline_len].iter().position(|&x| x == val) {
            if let Some(overflow) = self.overflow.as_deref_mut() {
                if let Some(last) = overflow.0.pop() {
                    self.inline[pos] = last;
                    self.len -= 1;
                    return;
                }
            }
            let last = inline_len - 1;
            self.inline[pos] = self.inline[last];
            self.len -= 1;
            return;
        }
        if let Some(overflow) = self.overflow.as_deref_mut() {
            if let Some(pos) = overflow.0.iter().position(|&x| x == val) {
                overflow.0.swap_remove(pos);
                self.len -= 1;
            }
        }
    }

    #[inline]
    fn contains(&self, val: u32) -> bool {
        let len = index_from_u32(self.len);
        let inline_len = len.min(3);
        if self.inline[..inline_len].contains(&val) {
            return true;
        }
        self.overflow.as_deref().is_some_and(|v| v.0.contains(&val))
    }

    #[inline]
    fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let inline_len = index_from_u32(self.len).min(3);
        self.inline[..inline_len]
            .iter()
            .copied()
            .chain(self.overflow.iter().flat_map(|v| v.0.iter().copied()))
    }
}

/// Result of [`Graph::reach`]; incremental node lists live in
/// `Graph::gained_scratch` and `Graph::lost_scratch`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum ReachDelta {
    Unchanged,
    Incremental,
    Full,
}

const UNLINKED_TARGET_LIMIT: usize = 2048;
const SUSPECT_NODE_LIMIT: usize = 16_384;

#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
enum SlotNodes {
    #[default]
    Empty,
    One(u32),
    Many(Vec<u32>),
}

impl SlotNodes {
    fn push(&mut self, node: u32) {
        match self {
            Self::Empty => *self = Self::One(node),
            Self::One(first) => {
                let first = *first;
                *self = Self::Many(vec![first, node]);
            }
            Self::Many(nodes) => nodes.push(node),
        }
    }

    fn as_slice(&self) -> &[u32] {
        match self {
            Self::Empty => &[],
            Self::One(node) => std::slice::from_ref(node),
            Self::Many(nodes) => nodes.as_slice(),
        }
    }
}

/// The ids of the graphs of a walk, and, of the last decoded graph, the ids
/// each one depends on, as [`Brep::retain_bodies`] links them.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Graph {
    nodes: FastMap<Box<str>, u32>,
    /// Graph nodes keyed by their `#<slot>` reference for `O(|changed_slots|)`
    /// revision lookup.
    slot_nodes: FastMap<i64, SlotNodes>,
    /// The nodes each node depends on, once for each row that links them.
    out: Vec<SmallAdj>,
    /// Multiset transpose of `out`, maintained alongside `link`/`unlink`.
    in_edges: Vec<SmallAdj>,
    /// Epoch-stamped reachability marks (`visit_marks[node] == visit_epoch`).
    visit_marks: Vec<u32>,
    visit_epoch: u32,
    last_seeds: Vec<usize>,
    has_last_reach: bool,
    force_full_reach: bool,
    unlinked_targets: Vec<u32>,
    linked_from_visited: Vec<Link>,
    pending_scratch: Vec<usize>,
    suspect_scratch: Vec<u32>,
    gained_scratch: Vec<u32>,
    lost_scratch: Vec<u32>,
    /// Per-node entity arena index (`0..12`), `UNUSED_ARENA`, or `MULTI_ARENA`.
    key_arena: Vec<u8>,
    /// Per-node key multiplicity in `key_arena[node]`.
    key_counts: Vec<u32>,
    /// Multiplicity overflow when multiple entity arenas share a node.
    multi_counts: FastMap<(u8, usize), u32>,
    /// Number of nodes with count >= 2 in each entity arena.
    duplicate_keys: [usize; ENTITY_ARENAS],
}

impl Graph {
    fn node(&mut self, id: &str) -> Result<usize, CodecError> {
        if let Some(&node) = self.nodes.get(id) {
            return Ok(index_from_u32(node));
        }
        let node = self.out.len();
        let at = id_from_index(node)
            .ok_or_else(|| CodecError::malformed("an F3D retention graph holds too many ids"))?;
        self.nodes.insert(id.into(), at);
        if let Some(slot) = crate::history::body_closures::stable_ref(id) {
            self.slot_nodes.entry(slot).or_default().push(at);
        }
        self.out.push(SmallAdj::default());
        self.in_edges.push(SmallAdj::default());
        self.visit_marks.push(0);
        self.key_arena.push(UNUSED_ARENA);
        self.key_counts.push(0);
        Ok(node)
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.nodes.get(id).copied().map(index_from_u32)
    }

    fn link(&mut self, edges: &[Link]) {
        for &(source, target) in edges {
            let src = index_from_u32(source);
            let dst = index_from_u32(target);
            self.out[src].push(target);
            self.in_edges[dst].push(source);
            if self.has_last_reach
                && !self.force_full_reach
                && self.visit_marks[src] == self.visit_epoch
                && self.visit_marks[dst] != self.visit_epoch
            {
                self.linked_from_visited.push((source, target));
            }
        }
    }

    fn unlink(&mut self, edges: &[Link]) {
        for &(source, target) in edges {
            let src = index_from_u32(source);
            let dst = index_from_u32(target);
            if self.has_last_reach
                && !self.force_full_reach
                && self.visit_marks[src] == self.visit_epoch
            {
                if self.unlinked_targets.len() >= UNLINKED_TARGET_LIMIT {
                    self.force_full_reach = true;
                } else {
                    self.unlinked_targets.push(target);
                }
            }
            self.out[src].swap_remove_value(target);
            self.in_edges[dst].swap_remove_value(source);
        }
    }

    fn add_entity_key(&mut self, arena: u8, key: usize) {
        if key == NONE {
            return;
        }
        let current = self.key_arena[key];
        if current == UNUSED_ARENA {
            self.key_arena[key] = arena;
            self.key_counts[key] = 1;
        } else if current == arena {
            self.key_counts[key] += 1;
            if self.key_counts[key] == 2 {
                self.duplicate_keys[usize::from(arena)] += 1;
            }
        } else {
            if current != MULTI_ARENA {
                let prev_count = self.key_counts[key];
                self.multi_counts.insert((current, key), prev_count);
                self.key_arena[key] = MULTI_ARENA;
                self.key_counts[key] = 0;
            }
            let entry = self.multi_counts.entry((arena, key)).or_default();
            *entry += 1;
            if *entry == 2 {
                self.duplicate_keys[usize::from(arena)] += 1;
            }
        }
    }

    fn remove_entity_key(&mut self, arena: u8, key: usize) {
        if key == NONE {
            return;
        }
        let current = self.key_arena[key];
        if current == arena {
            if self.key_counts[key] == 2 {
                self.duplicate_keys[usize::from(arena)] -= 1;
            }
            self.key_counts[key] -= 1;
            if self.key_counts[key] == 0 {
                self.key_arena[key] = UNUSED_ARENA;
            }
        } else if current == MULTI_ARENA {
            if let std::collections::hash_map::Entry::Occupied(mut entry) =
                self.multi_counts.entry((arena, key))
            {
                if *entry.get() == 2 {
                    self.duplicate_keys[usize::from(arena)] -= 1;
                }
                if *entry.get() <= 1 {
                    entry.remove();
                } else {
                    *entry.get_mut() -= 1;
                }
            }
        }
    }

    fn all_entities_unique(&self) -> bool {
        self.duplicate_keys.iter().all(|&d| d == 0)
    }

    #[inline]
    fn is_visited(&self, node: usize) -> bool {
        self.has_last_reach && self.visit_marks.get(node).copied() == Some(self.visit_epoch)
    }

    /// Computes reachability from `seeds`, returning an incremental delta when
    /// valid and bounded or [`ReachDelta::Full`] after a full-graph BFS.
    fn reach(&mut self, seeds: &[usize]) -> ReachDelta {
        if self.has_last_reach && !self.force_full_reach {
            let seeds_same = self.last_seeds.as_slice() == seeds;
            let mut added_seeds = Vec::new();
            if !seeds_same {
                let use_sets = seeds.len() > 16 || self.last_seeds.len() > 16;
                let old_set =
                    use_sets.then(|| self.last_seeds.iter().copied().collect::<FastSet<_>>());
                let new_set = use_sets.then(|| seeds.iter().copied().collect::<FastSet<_>>());
                for &old_seed in &self.last_seeds {
                    let still_seed = match &new_set {
                        Some(set) => set.contains(&old_seed),
                        None => seeds.contains(&old_seed),
                    };
                    if !still_seed && self.visit_marks[old_seed] == self.visit_epoch {
                        if self.unlinked_targets.len() >= UNLINKED_TARGET_LIMIT {
                            self.force_full_reach = true;
                            break;
                        }
                        if let Some(target) = id_from_index(old_seed) {
                            self.unlinked_targets.push(target);
                        } else {
                            self.force_full_reach = true;
                            break;
                        }
                    }
                }
                if !self.force_full_reach {
                    for &seed in seeds {
                        let was_seed = match &old_set {
                            Some(set) => set.contains(&seed),
                            None => self.last_seeds.contains(&seed),
                        };
                        if !was_seed {
                            added_seeds.push(seed);
                        }
                    }
                }
            }
            if !self.force_full_reach {
                if self.unlinked_targets.is_empty()
                    && self.linked_from_visited.is_empty()
                    && added_seeds.is_empty()
                {
                    if !seeds_same {
                        self.last_seeds.clear();
                        self.last_seeds.extend_from_slice(seeds);
                    }
                    return ReachDelta::Unchanged;
                }
                if self.unlinked_targets.is_empty() {
                    let epoch = self.visit_epoch;
                    let mut pending = std::mem::take(&mut self.pending_scratch);
                    let mut gained = std::mem::take(&mut self.gained_scratch);
                    pending.clear();
                    gained.clear();
                    for seed in added_seeds {
                        if self.visit_marks[seed] != epoch {
                            self.visit_marks[seed] = epoch;
                            pending.push(seed);
                            if let Some(u) = id_from_index(seed) {
                                gained.push(u);
                            }
                        }
                    }
                    for (source, target) in self.linked_from_visited.drain(..) {
                        let src = index_from_u32(source);
                        let dst = index_from_u32(target);
                        if self.visit_marks[src] == epoch
                            && self.out[src].contains(target)
                            && self.visit_marks[dst] != epoch
                        {
                            self.visit_marks[dst] = epoch;
                            pending.push(dst);
                            gained.push(target);
                        }
                    }
                    if !seeds_same {
                        self.last_seeds.clear();
                        self.last_seeds.extend_from_slice(seeds);
                    }
                    if pending.is_empty() {
                        self.pending_scratch = pending;
                        self.gained_scratch = gained;
                        return ReachDelta::Unchanged;
                    }
                    while let Some(node) = pending.pop() {
                        for adj_u32 in self.out[node].iter() {
                            let adjacent = index_from_u32(adj_u32);
                            if self.visit_marks[adjacent] != epoch {
                                self.visit_marks[adjacent] = epoch;
                                pending.push(adjacent);
                                gained.push(adj_u32);
                            }
                        }
                    }
                    self.pending_scratch = pending;
                    self.gained_scratch = gained;
                    self.lost_scratch.clear();
                    return ReachDelta::Incremental;
                }

                if let Some(suspect_epoch) = self.visit_epoch.checked_add(1) {
                    let epoch = self.visit_epoch;
                    let seed_set =
                        (seeds.len() > 16).then(|| seeds.iter().copied().collect::<FastSet<_>>());
                    let is_seed = |node: usize| match &seed_set {
                        Some(set) => set.contains(&node),
                        None => seeds.contains(&node),
                    };
                    let mut pending = std::mem::take(&mut self.pending_scratch);
                    let mut suspects = std::mem::take(&mut self.suspect_scratch);
                    pending.clear();
                    suspects.clear();
                    let mut overflowed = false;
                    for target in self.unlinked_targets.iter().copied() {
                        let node = index_from_u32(target);
                        if self.visit_marks[node] == epoch && !is_seed(node) {
                            self.visit_marks[node] = suspect_epoch;
                            suspects.push(target);
                            pending.push(node);
                            if suspects.len() > SUSPECT_NODE_LIMIT {
                                overflowed = true;
                                break;
                            }
                        }
                    }
                    if !overflowed {
                        'collect: while let Some(node) = pending.pop() {
                            for adj_u32 in self.out[node].iter() {
                                let adjacent = index_from_u32(adj_u32);
                                if self.visit_marks[adjacent] == epoch && !is_seed(adjacent) {
                                    self.visit_marks[adjacent] = suspect_epoch;
                                    suspects.push(adj_u32);
                                    pending.push(adjacent);
                                    if suspects.len() > SUSPECT_NODE_LIMIT {
                                        overflowed = true;
                                        break 'collect;
                                    }
                                }
                            }
                        }
                    }
                    if !overflowed {
                        self.unlinked_targets.clear();
                        let mut gained = std::mem::take(&mut self.gained_scratch);
                        let mut lost = std::mem::take(&mut self.lost_scratch);
                        gained.clear();
                        lost.clear();
                        pending.clear();
                        for seed in added_seeds {
                            let mark = self.visit_marks[seed];
                            if mark == suspect_epoch {
                                self.visit_marks[seed] = epoch;
                                pending.push(seed);
                            } else if mark != epoch {
                                self.visit_marks[seed] = epoch;
                                pending.push(seed);
                                if let Some(u) = id_from_index(seed) {
                                    gained.push(u);
                                }
                            }
                        }
                        for &u_u32 in &suspects {
                            let u = index_from_u32(u_u32);
                            if self.in_edges[u]
                                .iter()
                                .any(|p| self.visit_marks[index_from_u32(p)] == epoch)
                            {
                                self.visit_marks[u] = epoch;
                                pending.push(u);
                            }
                        }
                        for (source, target) in self.linked_from_visited.drain(..) {
                            let src = index_from_u32(source);
                            let dst = index_from_u32(target);
                            if self.visit_marks[src] == epoch && self.out[src].contains(target) {
                                let mark = self.visit_marks[dst];
                                if mark == suspect_epoch {
                                    self.visit_marks[dst] = epoch;
                                    pending.push(dst);
                                } else if mark != epoch {
                                    self.visit_marks[dst] = epoch;
                                    pending.push(dst);
                                    gained.push(target);
                                }
                            }
                        }
                        while let Some(node) = pending.pop() {
                            for adj_u32 in self.out[node].iter() {
                                let adjacent = index_from_u32(adj_u32);
                                let mark = self.visit_marks[adjacent];
                                if mark == suspect_epoch {
                                    self.visit_marks[adjacent] = epoch;
                                    pending.push(adjacent);
                                } else if mark != epoch {
                                    self.visit_marks[adjacent] = epoch;
                                    pending.push(adjacent);
                                    gained.push(adj_u32);
                                }
                            }
                        }
                        for &u_u32 in &suspects {
                            let u = index_from_u32(u_u32);
                            if self.visit_marks[u] == suspect_epoch {
                                self.visit_marks[u] = 0;
                                lost.push(u_u32);
                            }
                        }
                        if !seeds_same {
                            self.last_seeds.clear();
                            self.last_seeds.extend_from_slice(seeds);
                        }
                        self.pending_scratch = pending;
                        self.suspect_scratch = suspects;
                        self.gained_scratch = gained;
                        self.lost_scratch = lost;
                        if self.gained_scratch.is_empty() && self.lost_scratch.is_empty() {
                            return ReachDelta::Unchanged;
                        }
                        return ReachDelta::Incremental;
                    }
                    for &u in &suspects {
                        self.visit_marks[index_from_u32(u)] = 0;
                    }
                    self.pending_scratch = pending;
                    self.suspect_scratch = suspects;
                }
            }
        }

        let epoch = match self.visit_epoch.checked_add(1) {
            Some(next) => next,
            None => {
                self.visit_marks.fill(0);
                1
            }
        };
        self.visit_epoch = epoch;
        self.last_seeds.clear();
        self.last_seeds.extend_from_slice(seeds);
        self.force_full_reach = false;
        self.unlinked_targets.clear();
        self.linked_from_visited.clear();
        self.has_last_reach = true;

        let mut pending = std::mem::take(&mut self.pending_scratch);
        pending.clear();
        pending.reserve(seeds.len());
        for &seed in seeds {
            if self.visit_marks[seed] != epoch {
                self.visit_marks[seed] = epoch;
                pending.push(seed);
            }
        }
        while let Some(node) = pending.pop() {
            for adjacent in self.out[node].iter().map(index_from_u32) {
                if self.visit_marks[adjacent] != epoch {
                    self.visit_marks[adjacent] = epoch;
                    pending.push(adjacent);
                }
            }
        }
        self.pending_scratch = pending;
        ReachDelta::Full
    }
}

/// Adds to `edges` an edge from `source` to each id that `row` refers to
/// other than `owner`, as [`Brep::retain_bodies`] does.
fn depends(
    ctx: &DecodeContext<'_>,
    graph: &mut Graph,
    source: usize,
    owner: &str,
    row: &impl RewriteIdentities,
    edges: &mut Vec<Link>,
) -> Result<(), CodecError> {
    row.visit_identity_references(ctx, &mut |target| {
        if owner != target {
            edges.push(edge(source, graph.node(target)?)?);
        }
        Ok(())
    })
}

/// A row of a graph arena.
trait Row: Clone + RewriteIdentities {
    /// The id whose retention keeps the row. A row with none is kept.
    fn key(&self) -> Option<&str>;

    /// Whether the row is a subset curve, which changes the parameters of
    /// the records on it.
    fn subset(&self) -> bool {
        false
    }

    /// Adds to `edges` the edges of the retention graph that the row adds,
    /// where `key` is the node of its key.
    fn edges(
        &self,
        _ctx: &DecodeContext<'_>,
        _graph: &mut Graph,
        _key: usize,
        _edges: &mut Vec<Link>,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

macro_rules! entity_rows {
    ($($type:ty $(=> $parent:ident)?;)*) => {$(
        impl Row for $type {
            fn key(&self) -> Option<&str> {
                Some(self.id.as_str())
            }

            fn edges(
                &self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                key: usize,
                edges: &mut Vec<Link>,
            ) -> Result<(), CodecError> {
                depends(ctx, graph, key, self.id.as_str(), self, edges)?;
                $(edges.push(edge(graph.node(self.$parent.as_str())?, key)?);)?
                Ok(())
            }
        }
    )*};
}
entity_rows!(
    Body; Region => body; Shell => region; Face => shell; Loop; Coedge; Edge; Vertex; Point;
    Surface; Curve; Pcurve;
);

macro_rules! native_rows {
    ($($type:ident => $owner:ident;)*) => {$(
        impl Row for cadmpeg_asm::brep::records::$type {
            fn key(&self) -> Option<&str> {
                Some(self.$owner.as_str())
            }

            fn edges(
                &self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                key: usize,
                edges: &mut Vec<Link>,
            ) -> Result<(), CodecError> {
                depends(ctx, graph, key, self.$owner.as_str(), self, edges)
            }
        }
    )*};
}
native_rows!(
    BodyNativeKey => body;
);

macro_rules! procedural_rows {
    ($($owner:ty, $procedural:ty $(, $subset:expr)?;)*) => {$(
        impl Row for ($owner, $procedural) {
            fn key(&self) -> Option<&str> {
                Some(self.0.as_str())
            }

            $(fn subset(&self) -> bool {
                ($subset)(&self.1)
            })?

            fn edges(
                &self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                key: usize,
                edges: &mut Vec<Link>,
            ) -> Result<(), CodecError> {
                depends(ctx, graph, key, self.0.as_str(), &self.1, edges)
            }
        }
    )*};
}
procedural_rows!(
    SurfaceId, ProceduralSurface;
    CurveId, ProceduralCurve, |curve: &ProceduralCurve| matches!(
        curve.definition(),
        ProceduralCurveDefinition::Subset(_)
    );
);

impl Row for UnknownRecord {
    fn key(&self) -> Option<&str> {
        Some(self.id().as_str())
    }

    fn edges(
        &self,
        ctx: &DecodeContext<'_>,
        graph: &mut Graph,
        key: usize,
        edges: &mut Vec<Link>,
    ) -> Result<(), CodecError> {
        depends(ctx, graph, key, self.id().as_str(), self, edges)
    }
}

const NO_ROW: u32 = u32::MAX;
const MULTI_ROW: u32 = u32::MAX - 1;

/// Dense reverse index from graph node id to arena row index(es), avoiding
/// hash-map overhead for the common single-row-per-node case.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct DenseRowIndex {
    slots: Vec<u32>,
    overflow: FastMap<usize, Vec<usize>>,
}

impl DenseRowIndex {
    #[inline]
    fn clear(&mut self) {
        self.slots.fill(NO_ROW);
        self.overflow.clear();
    }

    #[inline]
    fn insert(&mut self, key: usize, row: usize) {
        if key == NONE {
            return;
        }
        if key >= self.slots.len() {
            self.slots.resize(key + 1, NO_ROW);
        }
        let compact = u32::try_from(row).ok().filter(|&r| r < MULTI_ROW);
        match self.slots[key] {
            NO_ROW => {
                if let Some(r) = compact {
                    self.slots[key] = r;
                } else {
                    self.slots[key] = MULTI_ROW;
                    self.overflow.insert(key, vec![row]);
                }
            }
            MULTI_ROW => {
                self.overflow.entry(key).or_default().push(row);
            }
            existing => {
                self.slots[key] = MULTI_ROW;
                self.overflow
                    .insert(key, vec![index_from_u32(existing), row]);
            }
        }
    }

    #[inline]
    fn remove(&mut self, key: usize, row: usize) {
        if key == NONE {
            return;
        }
        let Some(slot) = self.slots.get_mut(key) else {
            return;
        };
        match *slot {
            NO_ROW => {}
            MULTI_ROW => {
                if let std::collections::hash_map::Entry::Occupied(mut entry) =
                    self.overflow.entry(key)
                {
                    let rows = entry.get_mut();
                    if let Some(pos) = rows.iter().position(|&r| r == row) {
                        rows.swap_remove(pos);
                    }
                    if rows.is_empty() {
                        entry.remove();
                        *slot = NO_ROW;
                    } else if rows.len() == 1 {
                        if let Some(compact) =
                            u32::try_from(rows[0]).ok().filter(|&r| r < MULTI_ROW)
                        {
                            *slot = compact;
                            entry.remove();
                        }
                    }
                }
            }
            existing if index_from_u32(existing) == row => {
                *slot = NO_ROW;
            }
            _ => {}
        }
    }

    #[inline]
    fn push_rows_below(&self, key: usize, limit: usize, out: &mut Vec<usize>) {
        let Some(&slot) = self.slots.get(key) else {
            return;
        };
        match slot {
            NO_ROW => {}
            MULTI_ROW => {
                if let Some(rows) = self.overflow.get(&key) {
                    for &row in rows {
                        if row < limit {
                            out.push(row);
                        }
                    }
                }
            }
            single => {
                let row = index_from_u32(single);
                if row < limit {
                    out.push(row);
                }
            }
        }
    }
}

/// One arena of the last decoded graph.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Arena {
    /// The node of the key of each row; [`NONE`] where the row has no key.
    keys: Vec<usize>,
    /// Reverse map from graph node id to arena row index(es) in `self.keys`.
    rows_by_key: DenseRowIndex,
    /// The edges of the retention graph that the rows add, row by row.
    edges: Vec<Link>,
    /// The end in `edges` of the edges of each row.
    ends: Vec<u32>,
    /// The position of each row among the kept rows; [`NONE`] for a row
    /// that retention drops.
    kept: Vec<usize>,
    /// The arena row index of each kept row (`0..kept_count`).
    kept_rows: Vec<usize>,
    /// The graph node of each kept row (`0..kept_count`).
    kept_nodes: Vec<usize>,
    /// Whether each row is a subset curve.
    subsets: Vec<bool>,
}

impl Arena {
    #[inline]
    fn push_kept_positions(&self, key: usize, out: &mut Vec<usize>) {
        let Some(&slot) = self.rows_by_key.slots.get(key) else {
            return;
        };
        match slot {
            NO_ROW => {}
            MULTI_ROW => {
                if let Some(rows) = self.rows_by_key.overflow.get(&key) {
                    for &row in rows {
                        let kept = self.kept[row];
                        if kept != NONE {
                            out.push(kept);
                        }
                    }
                }
            }
            single => {
                let row = index_from_u32(single);
                let kept = self.kept[row];
                if kept != NONE {
                    out.push(kept);
                }
            }
        }
    }
}

/// Cached topological node references for an `edges` row (`u32::MAX` = absent).
#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(PartialEq, Eq))]
struct EdgeRefs {
    curve: u32,
    start: u32,
    end: u32,
}

impl Default for EdgeRefs {
    fn default() -> Self {
        Self {
            curve: u32::MAX,
            start: u32::MAX,
            end: u32::MAX,
        }
    }
}

/// Sentinel for an absent node id stored as `u32`.
const NONE_U32: u32 = u32::MAX;

/// Synchronizes a compact per-row metadata array with a just-applied [`MatchOrigins`].
fn sync_meta<T: Copy>(
    meta: &mut Vec<T>,
    matches: &MatchOrigins,
    new_len: usize,
    mut from_new: impl FnMut(usize) -> Result<T, CodecError>,
) -> Result<(), CodecError> {
    let mismatch = || CodecError::malformed("an F3D metadata array is out of sync with its arena");
    match matches {
        MatchOrigins::Identity => Ok(()),
        MatchOrigins::Prefix {
            prefix_len,
            segments,
            ..
        } => {
            let old_tail = meta.split_off(*prefix_len);
            let mut new_cursor = 0_usize;
            for seg in segments {
                match seg {
                    PrefixSpan::Copy { old_start, len, .. } => {
                        let rel = old_start.checked_sub(*prefix_len).ok_or_else(mismatch)?;
                        let slice = old_tail.get(rel..rel + *len).ok_or_else(mismatch)?;
                        meta.extend_from_slice(slice);
                    }
                    PrefixSpan::Rows { origins, .. } => {
                        for &origin in origins {
                            if origin == NEW {
                                meta.push(from_new(new_cursor)?);
                                new_cursor += 1;
                            } else {
                                let rel = index_from_u32(origin)
                                    .checked_sub(*prefix_len)
                                    .ok_or_else(mismatch)?;
                                meta.push(*old_tail.get(rel).ok_or_else(mismatch)?);
                            }
                        }
                    }
                }
            }
            if new_cursor != new_len {
                return Err(mismatch());
            }
            Ok(())
        }
        MatchOrigins::Full { origins, .. } => {
            let old = std::mem::take(meta);
            meta.reserve(origins.len());
            let mut new_cursor = 0_usize;
            for &origin in origins {
                if origin == NEW {
                    meta.push(from_new(new_cursor)?);
                    new_cursor += 1;
                } else {
                    let before = index_from_u32(origin);
                    meta.push(*old.get(before).ok_or_else(mismatch)?);
                }
            }
            if new_cursor != new_len {
                return Err(mismatch());
            }
            Ok(())
        }
    }
}

/// How the rows of an arena match those of the last state, plus displaced old
/// metadata for `changed()` when `Arena` was patched in place.
enum PrefixSpan {
    Copy {
        new_start: usize,
        old_start: usize,
        len: usize,
    },
    Rows {
        new_start: usize,
        new_base: usize,
        origins: Vec<u32>,
    },
}

impl PrefixSpan {
    #[inline]
    fn new_start(&self) -> usize {
        match self {
            Self::Copy { new_start, .. } | Self::Rows { new_start, .. } => *new_start,
        }
    }
}

enum MatchOrigins {
    Identity,
    Prefix {
        prefix_len: usize,
        segments: Vec<PrefixSpan>,
        old_tail_keys: Vec<usize>,
        old_tail_subsets: Vec<bool>,
    },
    Full {
        origins: Vec<u32>,
        all_new: bool,
        old_keys: Vec<usize>,
        old_subsets: Vec<bool>,
    },
}

impl MatchOrigins {
    /// Index into the sparse `new_rows` arena if logical row `row` has origin [`NEW`].
    #[inline]
    fn sparse_index(&self, row: usize) -> Option<usize> {
        match self {
            Self::Identity => None,
            Self::Prefix {
                prefix_len,
                segments,
                ..
            } => {
                if row < *prefix_len || segments.is_empty() {
                    return None;
                }
                let span_idx = if segments.len() <= 4 {
                    let mut found = 0_usize;
                    for (i, seg) in segments.iter().enumerate() {
                        if seg.new_start() <= row {
                            found = i;
                        } else {
                            break;
                        }
                    }
                    found
                } else {
                    segments[1..].partition_point(|seg| seg.new_start() <= row)
                };
                match &segments[span_idx] {
                    PrefixSpan::Copy { .. } => None,
                    PrefixSpan::Rows {
                        new_start,
                        new_base,
                        origins,
                    } => {
                        let rel = row - *new_start;
                        if *origins.get(rel)? != NEW {
                            return None;
                        }
                        let before = origins[..rel].iter().filter(|&&o| o == NEW).count();
                        Some(*new_base + before)
                    }
                }
            }
            Self::Full {
                origins, all_new, ..
            } => {
                if *all_new {
                    return (row < origins.len()).then_some(row);
                }
                if *origins.get(row)? != NEW {
                    return None;
                }
                Some(origins[..row].iter().filter(|&&o| o == NEW).count())
            }
        }
    }

    #[inline]
    fn equal_at(&self, row: usize) -> usize {
        match self {
            Self::Identity => row,
            Self::Prefix {
                prefix_len,
                segments,
                ..
            } => {
                if row < *prefix_len {
                    row
                } else if segments.is_empty() {
                    NONE
                } else {
                    let span_idx = if segments.len() <= 4 {
                        let mut found = 0_usize;
                        for (i, seg) in segments.iter().enumerate() {
                            if seg.new_start() <= row {
                                found = i;
                            } else {
                                break;
                            }
                        }
                        found
                    } else {
                        segments[1..].partition_point(|seg| seg.new_start() <= row)
                    };
                    match &segments[span_idx] {
                        PrefixSpan::Copy {
                            new_start,
                            old_start,
                            ..
                        } => *old_start + (row - *new_start),
                        PrefixSpan::Rows {
                            new_start, origins, ..
                        } => {
                            let origin = origins[row - *new_start];
                            if origin == NEW {
                                NONE
                            } else {
                                index_from_u32(origin)
                            }
                        }
                    }
                }
            }
            Self::Full { origins, .. } => {
                let origin = origins[row];
                if origin == NEW {
                    NONE
                } else {
                    index_from_u32(origin)
                }
            }
        }
    }

    #[inline]
    fn old_key(&self, arena: &Arena, before: usize) -> usize {
        match self {
            Self::Identity => arena.keys[before],
            Self::Prefix {
                prefix_len,
                old_tail_keys,
                ..
            } => {
                if before < *prefix_len {
                    arena.keys[before]
                } else {
                    old_tail_keys[before - *prefix_len]
                }
            }
            Self::Full { old_keys, .. } => old_keys[before],
        }
    }

    #[inline]
    fn old_subset(&self, arena: &Arena, before: usize) -> bool {
        match self {
            Self::Identity => arena.subsets[before],
            Self::Prefix {
                prefix_len,
                old_tail_subsets,
                ..
            } => {
                if before < *prefix_len {
                    arena.subsets[before]
                } else {
                    old_tail_subsets[before - *prefix_len]
                }
            }
            Self::Full { old_subsets, .. } => old_subsets[before],
        }
    }
}

/// The rows of an arena of a graph that retention keeps.
struct Kept {
    /// Leading arena rows `0..prefix_len` whose kept status is unchanged.
    prefix_len: usize,
    /// Leading kept positions `0..identity_prefix` that reuse `0..identity_prefix`
    /// identically.
    identity_prefix: usize,
    /// Kept position (or [`NONE`]) for arena rows `prefix_len..total_rows`.
    tail_at: Vec<usize>,
    /// Arena row indices for kept positions `identity_prefix..count`.
    tail_rows: Vec<usize>,
    /// Prior kept position (or [`NONE`]) for kept positions `identity_prefix..count`.
    tail_reused: Vec<usize>,
    count: usize,
    unchanged: bool,
}

impl Kept {
    #[inline]
    fn row(&self, arena: &Arena, pos: usize) -> usize {
        if pos < self.identity_prefix {
            arena.kept_rows[pos]
        } else {
            self.tail_rows[pos - self.identity_prefix]
        }
    }

    #[inline]
    fn row_opt(&self, arena: &Arena, pos: usize) -> Option<usize> {
        if pos < self.identity_prefix {
            arena.kept_rows.get(pos).copied()
        } else {
            self.tail_rows.get(pos - self.identity_prefix).copied()
        }
    }

    #[inline]
    fn reused(&self, pos: usize) -> usize {
        if pos < self.identity_prefix {
            pos
        } else {
            self.tail_reused[pos - self.identity_prefix]
        }
    }

    fn iter_rows<'a>(&'a self, arena: &'a Arena) -> impl Iterator<Item = usize> + 'a {
        arena.kept_rows[..self.identity_prefix]
            .iter()
            .copied()
            .chain(self.tail_rows.iter().copied())
    }
}

impl Arena {
    /// Patches this arena in place from sparse `new_rows` and `origins`,
    /// linking new rows into `graph` and unlinking removed rows.
    fn matches_sparse<T: Row>(
        &mut self,
        ctx: &DecodeContext<'_>,
        graph: &mut Graph,
        new_rows: &[T],
        origins: &ArenaOrigins,
        added: &mut Vec<Link>,
        entity_arena: Option<u8>,
    ) -> Result<MatchOrigins, CodecError> {
        let mismatch = || CodecError::malformed("an F3D state row names no row of the last state");
        let too_many = || CodecError::malformed("an F3D retention graph holds too many edges");
        match origins {
            ArenaOrigins::Identity(len) => {
                if usize::try_from(*len).ok() != Some(self.keys.len()) || !new_rows.is_empty() {
                    return Err(mismatch());
                }
                Ok(MatchOrigins::Identity)
            }
            ArenaOrigins::PrefixIdentity {
                prefix_len,
                segments,
                removed_tail,
            } => {
                let prefix_len = index_from_u32(*prefix_len);
                let old_len = self.keys.len();
                let seg_rows: usize = segments.iter().map(TailSegment::len).sum();
                if prefix_len > old_len {
                    return Err(mismatch());
                }

                let mut copy_spans: Vec<(usize, usize)> = Vec::new();
                let mut min_copy_old = prefix_len;
                let mut has_row_reuse = false;
                for seg in segments {
                    match seg {
                        TailSegment::Copy { old_start, len } => {
                            let s = index_from_u32(*old_start);
                            let l = index_from_u32(*len);
                            let e = s.checked_add(l).ok_or_else(mismatch)?;
                            if l == 0 || s < min_copy_old || e > old_len {
                                return Err(mismatch());
                            }
                            copy_spans.push((s, e));
                            min_copy_old = e;
                        }
                        TailSegment::Rows(origins) => {
                            for &origin in origins {
                                if origin != NEW {
                                    has_row_reuse = true;
                                }
                            }
                        }
                    }
                }
                if has_row_reuse {
                    let mut seen_reused: Vec<usize> = Vec::new();
                    for seg in segments {
                        if let TailSegment::Rows(origins) = seg {
                            for &origin in origins {
                                if origin == NEW {
                                    continue;
                                }
                                let idx = index_from_u32(origin);
                                if idx < prefix_len || idx >= old_len {
                                    return Err(mismatch());
                                }
                                let in_copy = if copy_spans.len() <= 4 {
                                    copy_spans.iter().any(|&(s, e)| idx >= s && idx < e)
                                } else {
                                    let cp = copy_spans.partition_point(|&(s, _)| s <= idx);
                                    cp > 0 && idx < copy_spans[cp - 1].1
                                };
                                if in_copy {
                                    return Err(mismatch());
                                }
                                seen_reused.push(idx);
                            }
                        }
                    }
                    if seen_reused.len() > 1 {
                        seen_reused.sort_unstable();
                        if seen_reused.windows(2).any(|w| w[0] == w[1]) {
                            return Err(mismatch());
                        }
                    }
                }

                for &old_idx_u32 in removed_tail {
                    let old_idx = index_from_u32(old_idx_u32);
                    if old_idx < prefix_len || old_idx >= old_len {
                        return Err(mismatch());
                    }
                    let start = old_idx
                        .checked_sub(1)
                        .map_or(0, |b| index_from_u32(self.ends[b]));
                    let end = index_from_u32(self.ends[old_idx]);
                    graph.unlink(&self.edges[start..end]);
                    if let Some(a) = entity_arena {
                        graph.remove_entity_key(a, self.keys[old_idx]);
                    }
                }

                let prefix_edges = prefix_len
                    .checked_sub(1)
                    .map_or(0, |before| index_from_u32(self.ends[before]));
                let old_tail_keys = self.keys.split_off(prefix_len);
                for (rel, &old_key) in old_tail_keys.iter().enumerate() {
                    self.rows_by_key.remove(old_key, prefix_len + rel);
                }
                let old_tail_ends = self.ends.split_off(prefix_len);
                let old_tail_edges = self.edges.split_off(prefix_edges);
                let old_tail_subsets = self.subsets.split_off(prefix_len);

                self.keys.reserve(seg_rows);
                self.subsets.reserve(seg_rows);
                self.ends.reserve(seg_rows);

                let mut matched_segments = Vec::with_capacity(segments.len());
                let mut cursor = prefix_len;
                let mut new_cursor = 0_usize;
                for seg in segments {
                    match seg {
                        TailSegment::Copy { old_start, len } => {
                            let s = index_from_u32(*old_start);
                            let l = index_from_u32(*len);
                            let rel = s - prefix_len;
                            self.keys.extend_from_slice(&old_tail_keys[rel..rel + l]);
                            self.subsets
                                .extend_from_slice(&old_tail_subsets[rel..rel + l]);
                            let old_e_start = rel
                                .checked_sub(1)
                                .map_or(0, |b| index_from_u32(old_tail_ends[b]) - prefix_edges);
                            let old_e_end =
                                index_from_u32(old_tail_ends[rel + l - 1]) - prefix_edges;
                            let new_e_base = self.edges.len();
                            self.edges
                                .extend_from_slice(&old_tail_edges[old_e_start..old_e_end]);
                            let old_e_base = prefix_edges + old_e_start;
                            if new_e_base == old_e_base {
                                self.ends.extend_from_slice(&old_tail_ends[rel..rel + l]);
                            } else {
                                for &end in &old_tail_ends[rel..rel + l] {
                                    let rel_e = index_from_u32(end) - old_e_base;
                                    self.ends.push(
                                        id_from_index(new_e_base + rel_e).ok_or_else(too_many)?,
                                    );
                                }
                            }
                            matched_segments.push(PrefixSpan::Copy {
                                new_start: cursor,
                                old_start: s,
                                len: l,
                            });
                            cursor += l;
                        }
                        TailSegment::Rows(origins) => {
                            let new_start = cursor;
                            let new_base = new_cursor;
                            for &origin in origins {
                                cursor += 1;
                                if origin == NEW {
                                    let row = new_rows.get(new_cursor).ok_or_else(mismatch)?;
                                    new_cursor += 1;
                                    let key = match row.key() {
                                        Some(id) => graph.node(id)?,
                                        None => NONE,
                                    };
                                    added.clear();
                                    row.edges(ctx, graph, key, added)?;
                                    graph.link(added);
                                    if let Some(a) = entity_arena {
                                        graph.add_entity_key(a, key);
                                    }
                                    self.keys.push(key);
                                    self.edges.extend_from_slice(added);
                                    self.subsets.push(row.subset());
                                } else {
                                    let old_idx = index_from_u32(origin);
                                    let rel = old_idx - prefix_len;
                                    self.keys.push(old_tail_keys[rel]);
                                    let start = rel.checked_sub(1).map_or(0, |b| {
                                        index_from_u32(old_tail_ends[b]) - prefix_edges
                                    });
                                    let end = index_from_u32(old_tail_ends[rel]) - prefix_edges;
                                    self.edges.extend_from_slice(&old_tail_edges[start..end]);
                                    self.subsets.push(old_tail_subsets[rel]);
                                }
                                self.ends
                                    .push(id_from_index(self.edges.len()).ok_or_else(too_many)?);
                            }
                            matched_segments.push(PrefixSpan::Rows {
                                new_start,
                                new_base,
                                origins: origins.clone(),
                            });
                        }
                    }
                }
                if new_cursor != new_rows.len() {
                    return Err(mismatch());
                }

                for (rel, &key) in self.keys[prefix_len..].iter().enumerate() {
                    self.rows_by_key.insert(key, prefix_len + rel);
                }
                Ok(MatchOrigins::Prefix {
                    prefix_len,
                    segments: matched_segments,
                    old_tail_keys,
                    old_tail_subsets,
                })
            }
            ArenaOrigins::Full(origins_vec) => {
                let old_keys = std::mem::take(&mut self.keys);
                let old_edges = std::mem::take(&mut self.edges);
                let old_ends = std::mem::take(&mut self.ends);
                let old_subsets = std::mem::take(&mut self.subsets);

                let mut reused = Vec::new();
                reused.resize(old_keys.len(), false);

                self.keys.reserve(origins_vec.len());
                self.edges.reserve(old_edges.len());
                self.ends.reserve(origins_vec.len());
                self.subsets.reserve(origins_vec.len());

                let mut new_cursor = 0_usize;
                let mut all_new = true;
                for &origin in origins_vec {
                    if origin == NEW {
                        let row = new_rows.get(new_cursor).ok_or_else(mismatch)?;
                        new_cursor += 1;
                        let key = match row.key() {
                            Some(id) => graph.node(id)?,
                            None => NONE,
                        };
                        added.clear();
                        row.edges(ctx, graph, key, added)?;
                        graph.link(added);
                        if let Some(a) = entity_arena {
                            graph.add_entity_key(a, key);
                        }
                        self.keys.push(key);
                        self.edges.extend_from_slice(added);
                        self.subsets.push(row.subset());
                    } else {
                        all_new = false;
                        let before = index_from_u32(origin);
                        if reused.get(before).is_none_or(|&used| used) {
                            return Err(mismatch());
                        }
                        reused[before] = true;
                        self.keys.push(old_keys[before]);
                        let start = before
                            .checked_sub(1)
                            .map_or(0, |b| index_from_u32(old_ends[b]));
                        let end = index_from_u32(old_ends[before]);
                        self.edges.extend_from_slice(&old_edges[start..end]);
                        self.subsets.push(old_subsets[before]);
                    }
                    self.ends
                        .push(id_from_index(self.edges.len()).ok_or_else(too_many)?);
                }
                if new_cursor != new_rows.len() {
                    return Err(mismatch());
                }
                for (before, &used) in reused.iter().enumerate() {
                    if !used {
                        let start = before
                            .checked_sub(1)
                            .map_or(0, |b| index_from_u32(old_ends[b]));
                        let end = index_from_u32(old_ends[before]);
                        graph.unlink(&old_edges[start..end]);
                        if let Some(a) = entity_arena {
                            graph.remove_entity_key(a, old_keys[before]);
                        }
                    }
                }
                self.rows_by_key.clear();
                for (row, &key) in self.keys.iter().enumerate() {
                    self.rows_by_key.insert(key, row);
                }
                Ok(MatchOrigins::Full {
                    origins: origins_vec.clone(),
                    all_new,
                    old_keys,
                    old_subsets,
                })
            }
        }
    }

    fn kept_prefix_runs(
        &self,
        start: usize,
        end: usize,
        flipped: &[usize],
        tail_at: &mut Vec<usize>,
        tail_rows: &mut Vec<usize>,
        tail_reused: &mut Vec<usize>,
    ) -> usize {
        let identity_prefix = self.kept_rows.partition_point(|&r| r < start);
        let mut old_k = identity_prefix;
        let mut cur = start;
        for &flip in flipped {
            if cur < flip {
                let run_end = old_k + self.kept_rows[old_k..].partition_point(|&r| r < flip);
                let out_k = identity_prefix + tail_rows.len();
                tail_at.resize(tail_at.len() + (flip - cur), NONE);
                for (offset, &row) in self.kept_rows[old_k..run_end].iter().enumerate() {
                    tail_at[row - start] = out_k + offset;
                }
                tail_rows.extend_from_slice(&self.kept_rows[old_k..run_end]);
                tail_reused.extend(old_k..run_end);
                old_k = run_end;
            }
            if self.kept[flip] == NONE {
                tail_at.push(identity_prefix + tail_rows.len());
                tail_rows.push(flip);
                tail_reused.push(NONE);
            } else {
                tail_at.push(NONE);
                old_k += 1;
            }
            cur = flip + 1;
        }
        if cur < end {
            let run_end = old_k + self.kept_rows[old_k..].partition_point(|&r| r < end);
            let out_k = identity_prefix + tail_rows.len();
            tail_at.resize(tail_at.len() + (end - cur), NONE);
            for (offset, &row) in self.kept_rows[old_k..run_end].iter().enumerate() {
                tail_at[row - start] = out_k + offset;
            }
            tail_rows.extend_from_slice(&self.kept_rows[old_k..run_end]);
            tail_reused.extend(old_k..run_end);
        }
        identity_prefix
    }

    /// The rows that `graph` reachability keeps.
    fn kept(&self, matches: &MatchOrigins, graph: &Graph, reach: ReachDelta) -> Kept {
        let prefix_len_opt = match matches {
            MatchOrigins::Identity => Some(self.keys.len()),
            MatchOrigins::Prefix { prefix_len, .. } => Some(*prefix_len),
            MatchOrigins::Full { .. } => None,
        };
        let mut flipped = Vec::new();
        let dirty_start = match (reach, prefix_len_opt) {
            (ReachDelta::Unchanged, Some(prefix_len)) => Some(prefix_len),
            (ReachDelta::Incremental, Some(prefix_len)) => {
                for &node_u32 in graph.gained_scratch.iter().chain(graph.lost_scratch.iter()) {
                    self.rows_by_key.push_rows_below(
                        index_from_u32(node_u32),
                        prefix_len,
                        &mut flipped,
                    );
                }
                if flipped.len() > 1 {
                    flipped.sort_unstable();
                    flipped.dedup();
                }
                flipped.retain(|&row| {
                    let was_kept = self.kept[row] != NONE;
                    let key = self.keys[row];
                    let now_kept = key == NONE || graph.is_visited(key);
                    was_kept != now_kept
                });
                Some(flipped.first().copied().unwrap_or(prefix_len))
            }
            _ => None,
        };
        if let Some(start) = dirty_start {
            match matches {
                MatchOrigins::Identity if start == self.keys.len() => {
                    return Kept {
                        prefix_len: self.keys.len(),
                        identity_prefix: self.kept_rows.len(),
                        tail_at: Vec::new(),
                        tail_rows: Vec::new(),
                        tail_reused: Vec::new(),
                        count: self.kept_rows.len(),
                        unchanged: true,
                    };
                }
                MatchOrigins::Prefix { prefix_len, .. } if start == *prefix_len => {
                    let prefix_len = *prefix_len;
                    let identity_prefix = self.kept_rows.partition_point(|&r| r < prefix_len);
                    let mut tail_at = Vec::with_capacity(self.keys.len() - prefix_len);
                    let mut tail_rows = Vec::new();
                    let mut tail_reused = Vec::new();
                    for row in prefix_len..self.keys.len() {
                        let key = self.keys[row];
                        if key != NONE && !graph.is_visited(key) {
                            tail_at.push(NONE);
                            continue;
                        }
                        tail_at.push(identity_prefix + tail_rows.len());
                        tail_rows.push(row);
                        let eq = matches.equal_at(row);
                        tail_reused.push(if eq == NONE { NONE } else { self.kept[eq] });
                    }
                    let count = identity_prefix + tail_rows.len();
                    return Kept {
                        prefix_len,
                        identity_prefix,
                        tail_at,
                        tail_rows,
                        tail_reused,
                        count,
                        unchanged: false,
                    };
                }
                MatchOrigins::Identity => {
                    let mut tail_at = Vec::with_capacity(self.keys.len() - start);
                    let mut tail_rows = Vec::new();
                    let mut tail_reused = Vec::new();
                    let identity_prefix = self.kept_prefix_runs(
                        start,
                        self.keys.len(),
                        &flipped,
                        &mut tail_at,
                        &mut tail_rows,
                        &mut tail_reused,
                    );
                    let count = identity_prefix + tail_rows.len();
                    return Kept {
                        prefix_len: start,
                        identity_prefix,
                        tail_at,
                        tail_rows,
                        tail_reused,
                        count,
                        unchanged: false,
                    };
                }
                MatchOrigins::Prefix {
                    prefix_len,
                    segments,
                    ..
                } => {
                    let mut tail_at = Vec::with_capacity(self.keys.len() - start);
                    let mut tail_rows = Vec::new();
                    let mut tail_reused = Vec::new();
                    let identity_prefix = self.kept_prefix_runs(
                        start,
                        *prefix_len,
                        &flipped,
                        &mut tail_at,
                        &mut tail_rows,
                        &mut tail_reused,
                    );
                    for seg in segments {
                        match seg {
                            PrefixSpan::Copy {
                                new_start,
                                old_start,
                                len,
                            } => {
                                for (rel, &key) in
                                    self.keys[*new_start..*new_start + *len].iter().enumerate()
                                {
                                    if key != NONE && !graph.is_visited(key) {
                                        tail_at.push(NONE);
                                        continue;
                                    }
                                    tail_at.push(identity_prefix + tail_rows.len());
                                    tail_rows.push(*new_start + rel);
                                    tail_reused.push(self.kept[*old_start + rel]);
                                }
                            }
                            PrefixSpan::Rows {
                                new_start, origins, ..
                            } => {
                                for (rel, (&key, &origin)) in self.keys
                                    [*new_start..*new_start + origins.len()]
                                    .iter()
                                    .zip(origins)
                                    .enumerate()
                                {
                                    if key != NONE && !graph.is_visited(key) {
                                        tail_at.push(NONE);
                                        continue;
                                    }
                                    tail_at.push(identity_prefix + tail_rows.len());
                                    tail_rows.push(*new_start + rel);
                                    tail_reused.push(if origin == NEW {
                                        NONE
                                    } else {
                                        self.kept[index_from_u32(origin)]
                                    });
                                }
                            }
                        }
                    }
                    let count = identity_prefix + tail_rows.len();
                    return Kept {
                        prefix_len: start,
                        identity_prefix,
                        tail_at,
                        tail_rows,
                        tail_reused,
                        count,
                        unchanged: false,
                    };
                }
                MatchOrigins::Full { .. } => {}
            }
        }

        let mut at = Vec::with_capacity(self.keys.len());
        let mut tail_rows = Vec::new();
        let mut tail_reused = Vec::new();
        let mut identity_prefix = 0_usize;
        let mut in_prefix = true;
        if let MatchOrigins::Prefix {
            prefix_len,
            segments,
            ..
        } = matches
        {
            for (row, &key) in self.keys[..*prefix_len].iter().enumerate() {
                if key != NONE && !graph.is_visited(key) {
                    at.push(NONE);
                    continue;
                }
                let pos = identity_prefix + tail_rows.len();
                at.push(pos);
                let reused = self.kept[row];
                if in_prefix
                    && self.kept_rows.get(identity_prefix) == Some(&row)
                    && reused == identity_prefix
                {
                    identity_prefix += 1;
                } else {
                    in_prefix = false;
                    tail_rows.push(row);
                    tail_reused.push(reused);
                }
            }
            for seg in segments {
                match seg {
                    PrefixSpan::Copy {
                        new_start,
                        old_start,
                        len,
                    } => {
                        for (rel, &key) in
                            self.keys[*new_start..*new_start + *len].iter().enumerate()
                        {
                            if key != NONE && !graph.is_visited(key) {
                                at.push(NONE);
                                continue;
                            }
                            let row = *new_start + rel;
                            let pos = identity_prefix + tail_rows.len();
                            at.push(pos);
                            let reused = self.kept[*old_start + rel];
                            if in_prefix
                                && self.kept_rows.get(identity_prefix) == Some(&row)
                                && reused == identity_prefix
                            {
                                identity_prefix += 1;
                            } else {
                                in_prefix = false;
                                tail_rows.push(row);
                                tail_reused.push(reused);
                            }
                        }
                    }
                    PrefixSpan::Rows {
                        new_start, origins, ..
                    } => {
                        for (rel, (&key, &origin)) in self.keys
                            [*new_start..*new_start + origins.len()]
                            .iter()
                            .zip(origins)
                            .enumerate()
                        {
                            if key != NONE && !graph.is_visited(key) {
                                at.push(NONE);
                                continue;
                            }
                            let row = *new_start + rel;
                            let pos = identity_prefix + tail_rows.len();
                            at.push(pos);
                            let reused = if origin == NEW {
                                NONE
                            } else {
                                self.kept[index_from_u32(origin)]
                            };
                            if in_prefix
                                && self.kept_rows.get(identity_prefix) == Some(&row)
                                && reused == identity_prefix
                            {
                                identity_prefix += 1;
                            } else {
                                in_prefix = false;
                                tail_rows.push(row);
                                tail_reused.push(reused);
                            }
                        }
                    }
                }
            }
        } else {
            for (row, &key) in self.keys.iter().enumerate() {
                if key != NONE && !graph.is_visited(key) {
                    at.push(NONE);
                    continue;
                }
                let pos = identity_prefix + tail_rows.len();
                at.push(pos);
                let eq = matches.equal_at(row);
                let reused = if eq == NONE { NONE } else { self.kept[eq] };
                if in_prefix
                    && self.kept_rows.get(identity_prefix) == Some(&row)
                    && reused == identity_prefix
                {
                    identity_prefix += 1;
                } else {
                    in_prefix = false;
                    tail_rows.push(row);
                    tail_reused.push(reused);
                }
            }
        }
        let count = identity_prefix + tail_rows.len();
        Kept {
            prefix_len: 0,
            identity_prefix,
            tail_at: at,
            tail_rows,
            tail_reused,
            count,
            unchanged: false,
        }
    }

    /// Commits `kept` into `self` after `Patch::records` succeeds.
    fn commit(&mut self, kept: Kept) {
        if kept.unchanged {
            return;
        }
        self.kept.truncate(kept.prefix_len);
        self.kept.extend(kept.tail_at);
        self.kept_rows.truncate(kept.identity_prefix);
        self.kept_nodes.truncate(kept.identity_prefix);
        for &row in &kept.tail_rows {
            self.kept_rows.push(row);
            self.kept_nodes.push(self.keys[row]);
        }
    }
}

/// The rows whose qualification the records of a graph depend on: the
/// rows of the kept rows that equal no kept row of the last graph, as
/// [`Brep::qualify_ids`] qualifies them.
struct Qualify<'q> {
    map: Option<IdentityMap<'q>>,
    /// Whether a source id lacks the format prefix of the qualifier.
    foreign: Rc<std::cell::Cell<bool>>,
}

impl<'q> Qualify<'q> {
    fn new(namespace: Option<&'q str>) -> Result<Self, ()> {
        let foreign = Rc::new(std::cell::Cell::new(false));
        let Some(namespace) = namespace else {
            return Ok(Self { map: None, foreign });
        };
        let qualifier = crate::brep::graph_ops::Qualifier::new(crate::ids::ID_FORMAT, namespace);
        if BodyId::mint(qualifier.id("f3d:brep:body#0")).is_err() {
            return Err(());
        }
        let format_prefix = format!("{}:", crate::ids::ID_FORMAT);
        let inserted = format!("brep/{namespace}/");
        let map = {
            let fallback_prefix = format_prefix.clone();
            let fallback_flag = Rc::clone(&foreign);
            let fallback_qualifier =
                crate::brep::graph_ops::Qualifier::new(crate::ids::ID_FORMAT, namespace);
            IdentityMap::bijective_prefix(&format_prefix, &inserted, move |source: &str| {
                if !source.starts_with(&fallback_prefix) {
                    fallback_flag.set(true);
                }
                Ok(fallback_qualifier.id(source))
            })
        }
        .unwrap_or_else(|| {
            let flag = Rc::clone(&foreign);
            IdentityMap::new(move |source: &str| {
                if !source.starts_with(&format_prefix) {
                    flag.set(true);
                }
                Ok(qualifier.id(source))
            })
        });
        Ok(Self {
            map: Some(map),
            foreign,
        })
    }

    /// `row` qualified.
    fn row<T: RewriteIdentities>(
        &mut self,
        ctx: &DecodeContext<'_>,
        row: T,
    ) -> Result<T, CodecError> {
        match &mut self.map {
            None => Ok(row),
            Some(map) => row.rewrite_identities(ctx, map),
        }
    }

    /// Qualifies the ids of `row` and drops them.
    fn check<T: RewriteIdentities>(
        &mut self,
        ctx: &DecodeContext<'_>,
        row: &T,
    ) -> Result<(), CodecError> {
        match &mut self.map {
            None => Ok(()),
            Some(map) => row.visit_identity_references(ctx, &mut |id| map.identity(id).map(drop)),
        }
    }

    /// Fails where a qualification failed or met an id that the qualifier
    /// would give the id of another.
    fn finish(&self) -> Result<(), CodecError> {
        if let Some(map) = &self.map {
            map.finish()?;
        }
        if self.foreign.get() {
            return Err(CodecError::malformed(
                "an F3D stored-state id lacks the format prefix",
            ));
        }
        Ok(())
    }
}

/// Of each arena of a [`Topology`], the positions of the records of a
/// state and of the records of the state decoded before it that may differ:
/// each other record of either state has an equal record with its id in the
/// other state.
#[derive(Default, Debug)]
pub(crate) struct Dirty {
    /// The sequence number of the state decoded before.
    pub(crate) prior: u64,
    pub(crate) arenas: DirtyArenas,
    /// True once every live kept position matching `changed` slots has been
    /// merged into `arenas.*.here`.
    pub(crate) revised_included: bool,
}

/// The positions in one arena of the records of a state, `here`, and of the
/// state decoded before it, `there`, that may differ, in order.
#[derive(Default, Debug)]
pub(crate) struct Candidates {
    pub(crate) here: Vec<usize>,
    pub(crate) there: Vec<usize>,
}

macro_rules! dirty_arenas {
    ($($field:ident),*) => {
        /// The candidates of each arena of a [`Topology`].
        #[derive(Default, Debug)]
        pub(crate) struct DirtyArenas {
            $(pub(crate) $field: Candidates,)*
        }
    };
}
dirty_arenas!(
    bodies,
    regions,
    shells,
    faces,
    loops,
    coedges,
    edges,
    vertices,
    points,
    surfaces,
    curves,
    subds,
    pcurves,
    procedural_surfaces,
    procedural_curves
);

/// The candidates of one entity arena, from the kept rows of a graph and
/// those of `arena`, the last graph: a kept row is one where it reuses no
/// kept row or where `forced` names it; a kept row of the last graph is one
/// where no other kept row reuses it.
/// `forced` must be sorted in ascending kept-position order.
fn candidates(arena: &Arena, kept: &Kept, forced: &[usize]) -> Candidates {
    let old_kept_len = arena.kept_rows.len();
    let old_tail_len = old_kept_len - kept.identity_prefix;
    if kept.identity_prefix == kept.count && old_tail_len == 0 && forced.is_empty() {
        return Candidates::default();
    }
    let mut matched = Vec::new();
    matched.resize(old_tail_len, false);
    let mut here = Vec::new();
    let mut there = Vec::new();
    let mut f_idx = 0_usize;
    while f_idx < forced.len() && forced[f_idx] < kept.identity_prefix {
        let pos = forced[f_idx];
        here.push(pos);
        there.push(pos);
        f_idx += 1;
    }
    for pos in kept.identity_prefix..kept.count {
        while f_idx < forced.len() && forced[f_idx] < pos {
            f_idx += 1;
        }
        let is_forced = f_idx < forced.len() && forced[f_idx] == pos;
        let reused = kept.reused(pos);
        if reused == NONE || is_forced {
            here.push(pos);
        } else if let Some(rel) = reused.checked_sub(kept.identity_prefix) {
            matched[rel] = true;
        }
    }
    for (rel, &was_matched) in matched.iter().enumerate() {
        if !was_matched {
            there.push(kept.identity_prefix + rel);
        }
    }
    Candidates { here, there }
}

/// Every position of an arena of `here` records and of `there`.
fn all(here: usize, there: usize) -> Candidates {
    Candidates {
        here: (0..here).collect(),
        there: (0..there).collect(),
    }
}

macro_rules! patch {
    (
        entities { $($entity_idx:literal => $entity:ident,)* }
        procedurals { $($procedural:ident,)* }
        natives { $($native:ident,)* }
    ) => {
        /// What each arena of the last decoded graph leaves for the next.
        #[derive(Default)]
        #[cfg_attr(test, derive(Clone))]
        struct Arenas {
            $($entity: Arena,)*
            $($procedural: Arena,)*
            $($native: Arena,)*
            unknowns: Arena,
            edge_refs: Vec<EdgeRefs>,
            vertex_points: Vec<u32>,
            coedge_use_curves: Vec<u32>,
            procedural_curves_cache_first: Vec<bool>,
            procedural_curves_owner_node: Vec<u32>,
            procedural_surfaces_owner_node: Vec<u32>,
        }

        /// The match origins of each arena of a graph.
        struct AllMatches {
            $($entity: MatchOrigins,)*
            $($procedural: MatchOrigins,)*
            $($native: MatchOrigins,)*
            unknowns: MatchOrigins,
        }

        /// The kept rows of each arena of a graph.
        struct AllKept {
            $($entity: Kept,)*
            $($procedural: Kept,)*
            $($native: Kept,)*
            unknowns: Kept,
        }

        impl Arenas {
            fn matches_sparse(
                &mut self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                delta: &DeltaDecoded,
                added: &mut Vec<Link>,
            ) -> Result<AllMatches, CodecError> {
                let new_rows = &delta.new_rows;
                let origins = &delta.origins;
                let matches = AllMatches {
                    $($entity: self.$entity.matches_sparse(ctx, graph, &new_rows.$entity, &origins.$entity, added, Some($entity_idx))?,)*
                    $($procedural: self.$procedural.matches_sparse(ctx, graph, &new_rows.$procedural, &origins.$procedural, added, None)?,)*
                    $($native: self.$native.matches_sparse(ctx, graph, &new_rows.$native, &origins.$native, added, None)?,)*
                    unknowns: self.unknowns.matches_sparse(ctx, graph, &new_rows.unknowns, &origins.unknowns, added, None)?,
                };
                let opt_node = |graph: &mut Graph, id: Option<&str>| -> Result<u32, CodecError> {
                    match id {
                        Some(id) => id_from_index(graph.node(id)?)
                            .ok_or_else(|| CodecError::malformed("an F3D retention graph holds too many ids")),
                        None => Ok(NONE_U32),
                    }
                };
                sync_meta(
                    &mut self.edge_refs,
                    &matches.edges,
                    new_rows.edges.len(),
                    |i| {
                        let edge = &new_rows.edges[i];
                        let curve = opt_node(graph, edge.curve().map(CurveId::as_str))?;
                        let (start, end) = match &edge.ends {
                            Some(ends) => (
                                opt_node(graph, Some(ends.start.as_str()))?,
                                opt_node(graph, Some(ends.end.as_str()))?,
                            ),
                            None => (NONE_U32, NONE_U32),
                        };
                        Ok(EdgeRefs { curve, start, end })
                    },
                )?;
                sync_meta(
                    &mut self.vertex_points,
                    &matches.vertices,
                    new_rows.vertices.len(),
                    |i| opt_node(graph, Some(new_rows.vertices[i].point.as_str())),
                )?;
                sync_meta(
                    &mut self.coedge_use_curves,
                    &matches.coedges,
                    new_rows.coedges.len(),
                    |i| {
                        opt_node(
                            graph,
                            new_rows.coedges[i]
                                .use_curve
                                .as_ref()
                                .map(|uc| uc.curve.as_str()),
                        )
                    },
                )?;
                sync_meta(
                    &mut self.procedural_curves_cache_first,
                    &matches.procedural_curves,
                    new_rows.procedural_curves.len(),
                    |i| Ok(geometry_admission::cache_first(&new_rows.procedural_curves[i].1)),
                )?;
                sync_meta(
                    &mut self.procedural_curves_owner_node,
                    &matches.procedural_curves,
                    new_rows.procedural_curves.len(),
                    |i| opt_node(graph, Some(new_rows.procedural_curves[i].0.as_str())),
                )?;
                sync_meta(
                    &mut self.procedural_surfaces_owner_node,
                    &matches.procedural_surfaces,
                    new_rows.procedural_surfaces.len(),
                    |i| opt_node(graph, Some(new_rows.procedural_surfaces[i].0.as_str())),
                )?;
                Ok(matches)
            }

            fn kept(&self, matches: &AllMatches, graph: &Graph, reach: ReachDelta) -> AllKept {
                AllKept {
                    $($entity: self.$entity.kept(&matches.$entity, graph, reach),)*
                    $($procedural: self.$procedural.kept(&matches.$procedural, graph, reach),)*
                    $($native: self.$native.kept(&matches.$native, graph, reach),)*
                    unknowns: self.unknowns.kept(&matches.unknowns, graph, reach),
                }
            }

            fn commit(&mut self, kept: AllKept) {
                $(self.$entity.commit(kept.$entity);)*
                $(self.$procedural.commit(kept.$procedural);)*
                $(self.$native.commit(kept.$native);)*
                self.unknowns.commit(kept.unknowns);
            }
        }

        type QualifiedProcedurals = (
            Vec<(
                cadmpeg_ir::ids::SurfaceId,
                cadmpeg_ir::geometry::ProceduralSurface,
            )>,
            Vec<(
                cadmpeg_ir::ids::CurveId,
                cadmpeg_ir::geometry::ProceduralCurve,
            )>,
        );

        impl AllKept {
            /// Populates `geometry`, `unknowns`, and returns the qualified
            /// procedural arenas directly without a full intermediate `AsmBrep`.
            fn qualify_into_topology(
                &self,
                ctx: &DecodeContext<'_>,
                qualify: &mut Qualify<'_>,
                asm: &AsmBrep,
                arenas: &Arenas,
                geometry: &mut cadmpeg_ir::document::Topology,
                unknowns: &mut Vec<UnknownRecord>,
            ) -> Result<QualifiedProcedurals, CodecError> {
                within(ctx, &ASM_ROW, || {
                    $(
                        geometry.$entity = self.$entity.iter_rows(&arenas.$entity)
                            .map(|row| qualify.row(ctx, asm.$entity[row].clone()))
                            .collect::<Result<Vec<_>, _>>()?;
                    )*
                    let proc_surfaces = self.procedural_surfaces.iter_rows(&arenas.procedural_surfaces)
                        .map(|row| qualify.row(ctx, asm.procedural_surfaces[row].clone()))
                        .collect::<Result<Vec<_>, _>>()?;
                    let proc_curves = self.procedural_curves.iter_rows(&arenas.procedural_curves)
                        .map(|row| qualify.row(ctx, asm.procedural_curves[row].clone()))
                        .collect::<Result<Vec<_>, _>>()?;
                    *unknowns = self.unknowns.iter_rows(&arenas.unknowns)
                        .map(|row| qualify.row(ctx, asm.unknowns[row].clone()))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok((proc_surfaces, proc_curves))
                })
            }
        }
    };
}
patch!(
    entities {
        0 => bodies,
        1 => regions,
        2 => shells,
        3 => faces,
        4 => loops,
        5 => coedges,
        6 => edges,
        7 => vertices,
        8 => points,
        9 => surfaces,
        10 => curves,
        11 => pcurves,
    }
    procedurals {
        procedural_surfaces, procedural_curves,
    }
    natives {
        body_native_keys,
    }
);

/// What the records of the last decoded graph of a walk leave for the next.
#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Patch {
    /// The units of the last decoded record table, and its graph.
    pub(super) units: StreamUnits,
    graph: Graph,
    arenas: Arenas,
    /// What the admission of the records of the last decoded graph gave.
    admitted: live::Admitted,
    lookup: live::Lookup,
    /// Incremental procedural/carrier attachment tracker.
    admits_tracker: live::AdmitsTracker,
    /// Epoch-stamped node marks used in `projects`.
    project_marks: Vec<u32>,
    project_epoch: u32,
    /// The sequence number of the last decoded graph; none before the
    /// first.
    sequence: Option<u64>,
    /// The number of procedural surface and curve records of its records.
    procedurals: (usize, usize),
    /// Whether no entity arena of it holds two rows with one key.
    unique: bool,
    /// Reused link buffer across arena matches.
    scratch_added: Vec<Link>,
}

/// The records of a graph that a patch gives, and what the patch keeps of
/// the graph once the caller takes them.
pub(super) struct Patched {
    pub(super) records: StateRecords,
    kept: AllKept,
    admitted: live::Admitted,
    procedurals: (usize, usize),
    unique: bool,
    /// What restores the records of the last state, where the records are
    /// built from them.
    undo: Option<live::Undo>,
}

impl Patched {
    /// The records of the last state that the records were built from.
    pub(super) fn restore(self) -> Option<StateRecords> {
        let undo = self.undo?;
        undo.restore(&self.kept, self.records.records, self.records.unknowns)
    }
}

/// The records of a graph decoded from all its kept rows.
struct Full {
    records: Topology,
    unknowns: Vec<UnknownRecord>,
    notes: Vec<Note>,
    projected_ends: usize,
    admitted: live::Admitted,
}

impl Patch {
    /// The records of `asm` that the bodies `selected` reach, as
    /// [`super::StateDecoder::fresh`] of `decoder` gives them, numbered
    /// `sequence`. `origins` names the row of the last graph that each row
    /// of `asm` is; with none, no row is one. Where the sink gave back the
    /// records of the last decoded graph to `decoder`, the records may take
    /// them; the records that they do not take are those of the records'
    /// `prior`. An error leaves the records given back as they are. The
    /// patch is left for [`Patch::commit`] or to be dropped.
    pub(super) fn records(
        &mut self,
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        input: (&DeltaDecoded, &[&cadmpeg_asm::sab::Record], Source<'_, '_>),
        selected: &[BodyId],
        sequence: u64,
    ) -> Result<Patched, CodecError> {
        let (delta, table, source) = input;
        let mut qualify = Qualify::new(decoder.blob.namespace)
            .map_err(|()| CodecError::malformed("an F3D blob namespace does not qualify ids"))?;
        let matches =
            self.arenas
                .matches_sparse(ctx, &mut self.graph, delta, &mut self.scratch_added)?;
        let native = delta
            .body_native_keys
            .iter()
            .map(|native| native.body.as_str())
            .collect::<FastSet<_>>();
        let mut seeds = Vec::new();
        for body in selected.iter().map(BodyId::as_str).chain(
            delta
                .bodies
                .iter()
                .map(BodyId::as_str)
                .filter(|body| !native.contains(body)),
        ) {
            seeds.push(self.graph.node(body)?);
        }
        let reach = self.graph.reach(&seeds);
        let keeps = |id: &str| {
            self.graph
                .find(id)
                .is_some_and(|node| self.graph.is_visited(node))
        };
        let kept = self.arenas.kept(&matches, &self.graph, reach);

        let attributes = 0;
        within(ctx, &ASM_ROW, || {
            for face in &delta.unbounded_faces {
                if keeps(face.face.as_str()) {
                    qualify.check(ctx, face)?;
                }
            }
            for edge in &delta.undecoded_procedural_curve_edges {
                if keeps(edge.edge.as_str()) {
                    qualify.check(ctx, edge)?;
                }
            }
            for edge in &delta.approximated_procedural_curve_edges {
                if keeps(edge.edge.as_str()) {
                    qualify.check(ctx, edge)?;
                }
            }
            Ok(())
        })?;
        within(ctx, &ASM_FIELD, || {
            qualify.check(ctx, &delta.stats)?;
            qualify.check(ctx, &delta.withheld)
        })?;

        let unique = self.graph.all_entities_unique();
        let mut dirty = match self.sequence {
            Some(prior) if unique && self.unique => Some(Dirty {
                prior,
                arenas: self.dirty(&matches, &kept),
                revised_included: false,
            }),
            _ => None,
        };
        let mut prior = decoder.prior.borrow_mut();
        let follows = prior
            .as_ref()
            .is_some_and(|prior| Some(prior.sequence) == self.sequence);
        let is_all_new_full = |origins: &Origins| -> bool {
            let check = |o: &ArenaOrigins| match o {
                ArenaOrigins::Identity(0) => true,
                ArenaOrigins::Full(v) => v.iter().all(|&x| x == NEW),
                _ => false,
            };
            check(&origins.bodies)
                && check(&origins.regions)
                && check(&origins.shells)
                && check(&origins.faces)
                && check(&origins.loops)
                && check(&origins.coedges)
                && check(&origins.edges)
                && check(&origins.vertices)
                && check(&origins.points)
                && check(&origins.surfaces)
                && check(&origins.curves)
                && check(&origins.pcurves)
                && check(&origins.procedural_surfaces)
                && check(&origins.procedural_curves)
                && check(&origins.unknowns)
        };
        let built = match &mut dirty {
            Some(dirty) if follows => {
                #[cfg(test)]
                let expected = if table.is_empty() && !is_all_new_full(&delta.origins) {
                    None
                } else {
                    let arena = cadmpeg_core::decode::DecodeArena::new();
                    let local = ctx.checkpoint().resume(&arena);
                    let materialized = if is_all_new_full(&delta.origins) {
                        None
                    } else {
                        self.units.materialize_all(ctx, table, source).ok()
                    };
                    let full_asm = materialized.as_ref().unwrap_or(&delta.new_rows);
                    Qualify::new(decoder.blob.namespace)
                        .ok()
                        .and_then(|mut qualify| {
                            Self::full(
                                &local,
                                decoder,
                                &mut qualify,
                                full_asm,
                                &self.arenas,
                                &kept,
                                attributes,
                            )
                            .ok()
                        })
                };
                let built = live::build(
                    live::Inputs {
                        ctx,
                        qualify: &mut qualify,
                        prefix: decoder.prefix,
                        tolerances: decoder.tolerances,
                        graph: &self.graph,
                        arenas: &self.arenas,
                        lookup: &mut self.lookup,
                        admits_tracker: &mut self.admits_tracker,
                        units: &self.units,
                        delta,
                        matches: &matches,
                        table,
                        source,
                        kept: &kept,
                        dirty: &mut dirty.arenas,
                        attributes,
                    },
                    &mut prior,
                    &self.admitted,
                )?;
                #[cfg(test)]
                if let (Some(built), Some(expected)) = (&built, &expected) {
                    assert_eq!(
                        (
                            &built.records,
                            &built.unknowns,
                            &built.notes,
                            built.projected_ends,
                            &built.admitted,
                        ),
                        (
                            &expected.records,
                            &expected.unknowns,
                            &expected.notes,
                            expected.projected_ends,
                            &expected.admitted,
                        ),
                        "the records built from the last state differ from those of all kept rows"
                    );
                }
                built
            }
            _ => None,
        };
        let (full, undo) = match built {
            Some(built) => {
                if let Err(error) = qualify.finish() {
                    *prior = built.undo.restore(&kept, built.records, built.unknowns);
                    return Err(error);
                }
                let full = Full {
                    records: built.records,
                    unknowns: built.unknowns,
                    notes: built.notes,
                    projected_ends: built.projected_ends,
                    admitted: built.admitted,
                };
                (full, Some(built.undo))
            }
            None => {
                self.lookup.invalidate();
                self.admits_tracker.invalidate();
                let materialized = if is_all_new_full(&delta.origins) {
                    None
                } else {
                    Some(self.units.materialize_all(ctx, table, source)?)
                };
                let full_asm = materialized.as_ref().unwrap_or(&delta.new_rows);
                (
                    Self::full(
                        ctx,
                        decoder,
                        &mut qualify,
                        full_asm,
                        &self.arenas,
                        &kept,
                        attributes,
                    )?,
                    None,
                )
            }
        };
        let procedurals = (
            full.records.procedural_surfaces.len(),
            full.records.procedural_curves.len(),
        );
        Ok(Patched {
            records: StateRecords {
                projected_ends: full.projected_ends,
                records: full.records,
                unknowns: full.unknowns,
                notes: full.notes,
                helix_axes_assumed: delta.stats.helix_axes_assumed,
                sequence,
                dirty,
                prior: None,
            },
            kept,
            admitted: full.admitted,
            procedurals,
            unique,
            undo,
        })
    }

    /// The records of the kept rows of `asm`, each qualified, transferred,
    /// admitted and given the identity prefix of `decoder`, as
    /// [`super::StateDecoder::fresh`] gives them.
    fn full(
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        qualify: &mut Qualify<'_>,
        asm: &AsmBrep,
        arenas: &Arenas,
        kept: &AllKept,
        attributes: usize,
    ) -> Result<Full, CodecError> {
        let mut scratch = CadIr::empty();
        scratch.tolerances = *decoder.tolerances;
        let mut unknowns = Vec::new();
        let (proc_surfaces, proc_curves) = kept.qualify_into_topology(
            ctx,
            qualify,
            asm,
            arenas,
            &mut scratch.geometry,
            &mut unknowns,
        )?;
        qualify.finish()?;
        cadmpeg_asm::brep::transfer::finalize_state_topology(
            ctx,
            &mut scratch.geometry,
            proc_surfaces,
            proc_curves,
            attributes,
        )?;
        let admission = geometry_admission::admit_parts(ctx, &mut scratch)?;
        let mut admitted = live::Admitted {
            edges: admission.edges,
            supports: admission.supports,
        };
        let mut notes = Vec::new();
        notes.extend(admission.replaced.into_iter().map(|slot| {
            Note::SpringPcurve {
                curve: scratch.geometry.procedural_curves[slot]
                    .id
                    .as_str()
                    .to_owned(),
            }
        }));
        let mut records = scratch.geometry;
        super::prefix_records(ctx, decoder.prefix, &mut records, &mut unknowns, &mut notes)?;
        for note in admitted
            .edges
            .iter_mut()
            .flat_map(|projection| &mut projection.notes)
            .chain(admitted.supports.iter_mut().flatten())
        {
            super::prefix_note(decoder.prefix, note);
        }
        let mut projected_ends = 0;
        let mut all = Vec::new();
        for projection in &admitted.edges {
            projected_ends += projection.projected;
            all.extend(projection.notes.iter().cloned());
        }
        all.extend(admitted.supports.iter().flatten().cloned());
        all.append(&mut notes);
        Ok(Full {
            records,
            unknowns,
            notes: all,
            projected_ends,
            admitted,
        })
    }

    /// Commits what `patched` made for the next graph.
    pub(super) fn commit(&mut self, patched: Patched) -> StateRecords {
        self.arenas.commit(patched.kept);
        self.admitted = patched.admitted;
        self.sequence = Some(patched.records.sequence);
        self.procedurals = patched.procedurals;
        self.unique = patched.unique;
        let mut records = patched.records;
        records.prior = patched.undo.map(|undo| undo.removed.records);
        records
    }

    /// Merges every live kept position whose `#<slot>` is in `changed` into
    /// `dirty.arenas.*.here` in O(|changed|) time so `step_with_revisions`
    /// can skip full-arena `revised()` scans.
    pub(super) fn extend_revised(&self, changed: &super::Slots, dirty: &mut Dirty) {
        if dirty.revised_included || changed.is_empty() {
            return;
        }
        let mut touched = [false; ENTITY_ARENAS + 2];
        for slot in changed.iter() {
            let Some(nodes) = self.graph.slot_nodes.get(&slot) else {
                continue;
            };
            for &node_u32 in nodes.as_slice() {
                let node = index_from_u32(node_u32);
                macro_rules! push_one {
                    ($idx:expr, $field:ident) => {{
                        let before = dirty.arenas.$field.here.len();
                        self.arenas
                            .$field
                            .push_kept_positions(node, &mut dirty.arenas.$field.here);
                        if dirty.arenas.$field.here.len() != before {
                            touched[$idx] = true;
                        }
                    }};
                }
                push_one!(12, procedural_surfaces);
                push_one!(13, procedural_curves);
                let Some(&arena_tag) = self.graph.key_arena.get(node) else {
                    continue;
                };
                match arena_tag {
                    UNUSED_ARENA => {}
                    0 => push_one!(0, bodies),
                    1 => push_one!(1, regions),
                    2 => push_one!(2, shells),
                    3 => push_one!(3, faces),
                    4 => push_one!(4, loops),
                    5 => push_one!(5, coedges),
                    6 => push_one!(6, edges),
                    7 => push_one!(7, vertices),
                    8 => push_one!(8, points),
                    9 => push_one!(9, surfaces),
                    10 => push_one!(10, curves),
                    11 => push_one!(11, pcurves),
                    _ => {
                        push_one!(0, bodies);
                        push_one!(1, regions);
                        push_one!(2, shells);
                        push_one!(3, faces);
                        push_one!(4, loops);
                        push_one!(5, coedges);
                        push_one!(6, edges);
                        push_one!(7, vertices);
                        push_one!(8, points);
                        push_one!(9, surfaces);
                        push_one!(10, curves);
                        push_one!(11, pcurves);
                    }
                }
            }
        }
        macro_rules! sort_dedup {
            ($($idx:expr => $field:ident,)*) => {$(
                if touched[$idx] {
                    dirty.arenas.$field.here.sort_unstable();
                    dirty.arenas.$field.here.dedup();
                }
            )*};
        }
        sort_dedup!(
            0 => bodies,
            1 => regions,
            2 => shells,
            3 => faces,
            4 => loops,
            5 => coedges,
            6 => edges,
            7 => vertices,
            8 => points,
            9 => surfaces,
            10 => curves,
            11 => pcurves,
            12 => procedural_surfaces,
            13 => procedural_curves,
        );
        dirty.revised_included = true;
    }

    /// The candidates of the records of a graph against those of the last
    /// graph.
    fn dirty(&mut self, matches: &AllMatches, kept: &AllKept) -> DirtyArenas {
        // A procedural surface or curve changes the record of its owner.
        let proc_surfaces = changed(
            &self.arenas.procedural_surfaces,
            &matches.procedural_surfaces,
            &kept.procedural_surfaces,
        );
        let proc_curves = changed(
            &self.arenas.procedural_curves,
            &matches.procedural_curves,
            &kept.procedural_curves,
        );
        let owners_0 = if proc_surfaces.is_empty() {
            Vec::new()
        } else {
            let keys: FastSet<usize> = proc_surfaces.iter().map(|(key, _, _)| *key).collect();
            owned(&keys, &self.arenas.surfaces, &kept.surfaces)
        };
        let owners_1 = if proc_curves.is_empty() {
            Vec::new()
        } else {
            let keys: FastSet<usize> = proc_curves.iter().map(|(key, _, _)| *key).collect();
            owned(&keys, &self.arenas.curves, &kept.curves)
        };
        // A subset curve changes the parameters of the records on it.
        let mut subsets = FastSet::<usize>::default();
        for (key, row, here) in proc_curves {
            let subset = if here {
                self.arenas.procedural_curves.subsets[row]
            } else {
                matches
                    .procedural_curves
                    .old_subset(&self.arenas.procedural_curves, row)
            };
            if subset {
                subsets.insert(key);
            }
        }
        let (mut forced_edges, forced_coedges) = if subsets.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let on = |node: u32| node != NONE_U32 && subsets.contains(&index_from_u32(node));
            let mut fe = Vec::new();
            for (at, row) in kept.edges.iter_rows(&self.arenas.edges).enumerate() {
                if on(self.arenas.edge_refs[row].curve) {
                    fe.push(at);
                }
            }
            let mut fc = Vec::new();
            for (at, row) in kept.coedges.iter_rows(&self.arenas.coedges).enumerate() {
                if on(self.arenas.coedge_use_curves[row]) {
                    fc.push(at);
                }
            }
            (fe, fc)
        };
        let curves = candidates(&self.arenas.curves, &kept.curves, &owners_1);
        let vertices = candidates(&self.arenas.vertices, &kept.vertices, &[]);
        let points = candidates(&self.arenas.points, &kept.points, &[]);
        // An edge projection reads its curve, its vertices and their points.
        let projected_edges = self.projects(kept, [&curves.here, &vertices.here, &points.here]);
        if !projected_edges.is_empty() {
            if forced_edges.is_empty() {
                forced_edges = projected_edges;
            } else {
                forced_edges.extend(projected_edges);
                forced_edges.sort_unstable();
                forced_edges.dedup();
            }
        }
        DirtyArenas {
            bodies: candidates(&self.arenas.bodies, &kept.bodies, &[]),
            regions: candidates(&self.arenas.regions, &kept.regions, &[]),
            shells: candidates(&self.arenas.shells, &kept.shells, &[]),
            faces: candidates(&self.arenas.faces, &kept.faces, &[]),
            loops: candidates(&self.arenas.loops, &kept.loops, &[]),
            coedges: candidates(&self.arenas.coedges, &kept.coedges, &forced_coedges),
            edges: candidates(&self.arenas.edges, &kept.edges, &forced_edges),
            vertices,
            points,
            surfaces: candidates(&self.arenas.surfaces, &kept.surfaces, &owners_0),
            curves,
            subds: Candidates::default(),
            pcurves: candidates(&self.arenas.pcurves, &kept.pcurves, &[]),
            procedural_surfaces: all(kept.procedural_surfaces.count, self.procedurals.0),
            procedural_curves: all(kept.procedural_curves.count, self.procedurals.1),
        }
    }

    /// Sorted kept edge positions whose projection reads one of the dirty
    /// `curves`, `vertices` or `points`.
    fn projects(
        &mut self,
        kept: &AllKept,
        [curves, vertices, points]: [&[usize]; 3],
    ) -> Vec<usize> {
        if curves.is_empty() && vertices.is_empty() && points.is_empty() {
            return Vec::new();
        }
        self.project_epoch = match self.project_epoch.checked_add(1) {
            Some(next) => next,
            None => {
                self.project_marks.fill(0);
                1
            }
        };
        if self.project_marks.len() < self.graph.out.len() {
            self.project_marks.resize(self.graph.out.len(), 0);
        }
        let epoch = self.project_epoch;
        let mut mark = |arena: &Arena, kept: &Kept, positions: &[usize]| {
            for &pos in positions {
                let row = kept.row(arena, pos);
                if let Some(&key) = arena.keys.get(row) {
                    if let Some(slot) = self.project_marks.get_mut(key) {
                        *slot = epoch;
                    }
                }
            }
        };
        mark(&self.arenas.curves, &kept.curves, curves);
        mark(&self.arenas.vertices, &kept.vertices, vertices);
        mark(&self.arenas.points, &kept.points, points);

        let has_dirty_points = !points.is_empty();
        let mut forced = Vec::new();
        for (pos, row) in kept.edges.iter_rows(&self.arenas.edges).enumerate() {
            let Some(&key) = self.arenas.edges.keys.get(row) else {
                continue;
            };
            let Some(out) = self.graph.out.get(key) else {
                continue;
            };
            let hits = out.iter().any(|target| {
                let node = index_from_u32(target);
                self.project_marks.get(node).copied() == Some(epoch)
                    || (has_dirty_points
                        && self.graph.key_arena.get(node).copied() == Some(VERTEX_ARENA_IDX)
                        && self.graph.out[node].iter().any(|pt| {
                            self.project_marks.get(index_from_u32(pt)).copied() == Some(epoch)
                        }))
            });
            if hits {
                forced.push(pos);
            }
        }
        forced
    }
}

/// The key, row and graph of each kept row of an arena of a graph that
/// reuses no kept row of the last graph, `true` for the graph, and of each
/// kept row of the last graph that no kept row reuses, `false`.
fn changed(arena: &Arena, matches: &MatchOrigins, kept: &Kept) -> Vec<(usize, usize, bool)> {
    let old_kept_len = arena.kept_rows.len();
    let old_tail_len = old_kept_len - kept.identity_prefix;
    if kept.identity_prefix == kept.count && old_tail_len == 0 {
        return Vec::new();
    }
    let mut keys = Vec::new();
    let mut reused = Vec::new();
    reused.resize(old_tail_len, false);
    for pos in kept.identity_prefix..kept.count {
        let row = kept.row(arena, pos);
        let at = kept.reused(pos);
        if at == NONE {
            keys.push((arena.keys[row], row, true));
        } else if let Some(rel) = at.checked_sub(kept.identity_prefix) {
            reused[rel] = true;
        }
    }
    for (rel, &was_reused) in reused.iter().enumerate() {
        if !was_reused {
            let before = arena.kept_rows[kept.identity_prefix + rel];
            keys.push((matches.old_key(arena, before), before, false));
        }
    }
    keys
}

/// Sorted kept positions whose key is one of `keys`.
fn owned(keys: &FastSet<usize>, arena: &Arena, kept: &Kept) -> Vec<usize> {
    let mut forced = Vec::new();
    if !keys.is_empty() {
        for (at, row) in kept.iter_rows(arena).enumerate() {
            if keys.contains(&arena.keys[row]) {
                forced.push(at);
            }
        }
    }
    forced
}

/// Asserts that `dirty` names each record of `after` and of `before`, the
/// records decoded before it, that may differ: the other records of each
/// arena of the two are equal by id, and no candidate takes the id of such a
/// record of the other state.
#[cfg(test)]
pub(super) fn verify(
    dirty: &Dirty,
    before: &cadmpeg_ir::document::Topology,
    after: &cadmpeg_ir::document::Topology,
) {
    use cadmpeg_ir::schema::ArenaRecord;
    use std::collections::{HashMap, HashSet};

    fn split<'r, R: ArenaRecord>(
        rows: &'r [R],
        candidates: &[usize],
    ) -> (HashMap<&'r str, &'r R>, HashSet<&'r str>) {
        let mut candidate = Vec::new();
        candidate.resize(rows.len(), false);
        for &at in candidates {
            candidate[at] = true;
        }
        let mut others = HashMap::new();
        let mut ids = HashSet::new();
        for (row, candidate) in rows.iter().zip(candidate) {
            if candidate {
                ids.insert(row.record_identity());
            } else {
                assert!(
                    others.insert(row.record_identity(), row).is_none(),
                    "a record id repeats"
                );
            }
        }
        (others, ids)
    }

    fn arena<R: ArenaRecord + PartialEq + std::fmt::Debug>(
        name: &str,
        before: &[R],
        after: &[R],
        candidates: &Candidates,
    ) {
        let (here, here_ids) = split(after, &candidates.here);
        let (there, there_ids) = split(before, &candidates.there);
        assert_eq!(here, there, "the records of {name} named clean differ");
        assert!(
            here_ids.iter().all(|id| !there.contains_key(id))
                && there_ids.iter().all(|id| !here.contains_key(id)),
            "a candidate of {name} takes the id of a clean record"
        );
    }

    macro_rules! arenas {
        ($($field:ident),*) => {$(
            arena(stringify!($field), &before.$field, &after.$field, &dirty.arenas.$field);
        )*};
    }
    arenas!(
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        subds,
        pcurves,
        procedural_surfaces,
        procedural_curves
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_bfs_marks(graph: &Graph, seeds: &[usize]) -> Vec<bool> {
        let mut seen = vec![false; graph.out.len()];
        let mut stack = Vec::new();
        for &seed in seeds {
            if !seen[seed] {
                seen[seed] = true;
                stack.push(seed);
            }
        }
        while let Some(node) = stack.pop() {
            for adj in graph.out[node].iter().map(index_from_u32) {
                if !seen[adj] {
                    seen[adj] = true;
                    stack.push(adj);
                }
            }
        }
        seen
    }

    #[test]
    fn incremental_reach_matches_full_bfs_across_mutations_and_cycles() {
        let mut graph = Graph::default();
        let n = 48usize;
        for i in 0..n {
            graph.node(&format!("n{i}")).unwrap();
        }
        let mut seed_rng: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next_u64 = || {
            seed_rng ^= seed_rng << 13;
            seed_rng ^= seed_rng >> 7;
            seed_rng ^= seed_rng << 17;
            seed_rng
        };

        let mut live_edges: Vec<Link> = Vec::new();
        let mut seeds = vec![0usize, 5usize];
        for step in 0..250usize {
            let links = usize::try_from(next_u64() % 6).unwrap();
            let mut add_batch = Vec::new();
            for _ in 0..links {
                let s = u32::try_from(usize::try_from(next_u64()).unwrap() % n).unwrap();
                let d = u32::try_from(usize::try_from(next_u64()).unwrap() % n).unwrap();
                add_batch.push((s, d));
                live_edges.push((s, d));
            }
            graph.link(&add_batch);

            let unlinks = usize::try_from(next_u64() % 5).unwrap();
            let mut del_batch = Vec::new();
            for _ in 0..unlinks {
                if live_edges.is_empty() {
                    break;
                }
                let idx = usize::try_from(next_u64()).unwrap() % live_edges.len();
                del_batch.push(live_edges.swap_remove(idx));
            }
            if step % 17 == 0 && !add_batch.is_empty() {
                let e = add_batch[0];
                if let Some(pos) = live_edges.iter().position(|&x| x == e) {
                    live_edges.swap_remove(pos);
                    del_batch.push(e);
                }
            }
            graph.unlink(&del_batch);

            if step % 23 == 0 {
                let a = usize::try_from(next_u64()).unwrap() % n;
                let b = usize::try_from(next_u64()).unwrap() % n;
                seeds = vec![a, b];
            }

            let delta = graph.reach(&seeds);
            let _ = matches!(delta, ReachDelta::Unchanged);
            let expected = full_bfs_marks(&graph, &seeds);
            let actual: Vec<bool> = (0..n).map(|i| graph.is_visited(i)).collect();
            assert_eq!(actual, expected, "mismatch at step {step}");
        }
    }

    #[test]
    fn incremental_arena_kept_matches_full_scan() {
        let mut graph = Graph::default();
        let n = 12usize;
        for i in 0..n {
            graph.node(&format!("k{i}")).unwrap();
        }
        // Build two disconnected chains from seed 0: 0->1->2->3 and 0->4->5.
        graph.link(&[(0, 1), (1, 2), (2, 3), (0, 4), (4, 5)]);
        let mut arena = Arena::default();
        let keys = [0, 1, 2, 3, NONE, 4, 5, 6];
        for (row, &k) in keys.iter().enumerate() {
            arena.keys.push(k);
            arena.rows_by_key.insert(k, row);
            arena.subsets.push(false);
        }
        let reach = graph.reach(&[0]);
        let kept = arena.kept(
            &MatchOrigins::Full {
                origins: vec![NEW; keys.len()],
                all_new: true,
                old_keys: Vec::new(),
                old_subsets: Vec::new(),
            },
            &graph,
            reach,
        );
        arena.commit(kept);
        let expected_initial: Vec<usize> = (0..keys.len())
            .filter(|&r| keys[r] == NONE || graph.is_visited(keys[r]))
            .collect();
        assert_eq!(arena.kept_rows, expected_initial);

        // Unlink 1->2 so 2 and 3 become unreachable while 0, 1, 4, 5 stay kept.
        graph.unlink(&[(1, 2)]);
        let reach = graph.reach(&[0]);
        assert_eq!(reach, ReachDelta::Incremental);
        let kept = arena.kept(&MatchOrigins::Identity, &graph, reach);
        arena.commit(kept);
        let expected_after: Vec<usize> = (0..keys.len())
            .filter(|&r| keys[r] == NONE || graph.is_visited(keys[r]))
            .collect();
        assert_eq!(arena.kept_rows, expected_after);

        // Re-link 4->2 so 2 and 3 return.
        graph.link(&[(4, 2)]);
        let reach = graph.reach(&[0]);
        assert_eq!(reach, ReachDelta::Incremental);
        let kept = arena.kept(&MatchOrigins::Identity, &graph, reach);
        arena.commit(kept);
        let expected_relinked: Vec<usize> = (0..keys.len())
            .filter(|&r| keys[r] == NONE || graph.is_visited(keys[r]))
            .collect();
        assert_eq!(arena.kept_rows, expected_relinked);
    }

    #[test]
    fn dense_row_index_tracks_duplicates_and_early_row_flips() {
        let mut idx = DenseRowIndex::default();
        idx.insert(2, 10);
        idx.insert(2, 3);
        idx.insert(2, 7);
        let mut out = Vec::new();
        idx.push_rows_below(2, 8, &mut out);
        out.sort_unstable();
        assert_eq!(out, vec![3, 7]);
        idx.remove(2, 10);
        idx.remove(2, 7);
        assert_eq!(idx.slots[2], 3);
        assert!(idx.overflow.is_empty());
        idx.remove(2, 3);
        assert_eq!(idx.slots[2], NO_ROW);

        let mut graph = Graph::default();
        for i in 0..8 {
            graph.node(&format!("n{i}")).unwrap();
        }
        // Seed 0 -> 1 -> 2, and 0 -> 3 -> 4; node 5 starts unreachable.
        graph.link(&[(0, 1), (1, 2), (0, 3), (3, 4)]);
        let mut arena = Arena::default();
        let keys = [1, 5, 2, NONE, 3, 4, 1, 6];
        for (row, &k) in keys.iter().enumerate() {
            arena.keys.push(k);
            arena.rows_by_key.insert(k, row);
            arena.subsets.push(false);
        }
        let reach = graph.reach(&[0]);
        let kept = arena.kept(
            &MatchOrigins::Full {
                origins: vec![NEW; keys.len()],
                all_new: true,
                old_keys: Vec::new(),
                old_subsets: Vec::new(),
            },
            &graph,
            reach,
        );
        arena.commit(kept);

        // Simultaneously lose row 2 (node 2) and gain row 1 (node 5) while node 1 stays kept.
        graph.unlink(&[(1, 2)]);
        graph.link(&[(0, 5)]);
        let reach = graph.reach(&[0]);
        assert_eq!(reach, ReachDelta::Incremental);
        let kept = arena.kept(&MatchOrigins::Identity, &graph, reach);
        arena.commit(kept);
        let expected_rows: Vec<usize> = (0..keys.len())
            .filter(|&r| keys[r] == NONE || graph.is_visited(keys[r]))
            .collect();
        assert_eq!(arena.kept_rows, expected_rows);
        for (row, &k) in keys.iter().enumerate() {
            let expected_pos = expected_rows.iter().position(|&r| r == row).unwrap_or(NONE);
            assert_eq!(arena.kept[row], expected_pos, "row {row} key {k}");
        }
    }

    #[test]
    fn overflow_fallback_clears_suspect_epoch_before_full_bfs() {
        let mut graph = Graph::default();
        // Seed 0 -> hub 1 -> chain of SUSPECT_NODE_LIMIT + 16 nodes.
        let count = SUSPECT_NODE_LIMIT + 18;
        for i in 0..count {
            graph.node(&format!("s{i}")).unwrap();
        }
        let mut edges = Vec::with_capacity(count - 1);
        for i in 0..count - 1 {
            let a = u32::try_from(i).unwrap();
            let b = u32::try_from(i + 1).unwrap();
            edges.push((a, b));
        }
        graph.link(&edges);
        assert_eq!(graph.reach(&[0]), ReachDelta::Full);
        assert!(graph.is_visited(count - 1));

        // Sever 0->1 so collecting suspects overflows SUSPECT_NODE_LIMIT.
        graph.unlink(&[(0, 1)]);
        assert_eq!(graph.reach(&[0]), ReachDelta::Full);
        assert!(graph.is_visited(0));
        assert!(!graph.is_visited(1));
        assert!(!graph.is_visited(count - 1));
    }

    #[test]
    fn incremental_reach_handles_added_and_removed_seeds() {
        let mut graph = Graph::default();
        for i in 0..8 {
            graph.node(&format!("n{i}")).unwrap();
        }
        // Component A: 0 -> 1 -> 2, Component B: 3 -> 4 -> 5, shared node 6 reached by 2 and 4.
        graph.link(&[(0, 1), (1, 2), (3, 4), (4, 5), (2, 6), (4, 6), (6, 7)]);
        assert_eq!(graph.reach(&[0]), ReachDelta::Full);
        assert!(graph.is_visited(6) && graph.is_visited(7) && !graph.is_visited(3));

        // Add seed 3 without unlinks.
        assert_eq!(graph.reach(&[0, 3]), ReachDelta::Incremental);
        assert!(graph.is_visited(3) && graph.is_visited(4) && graph.is_visited(5));

        // Remove seed 0; nodes 0,1,2 drop, shared 6,7 survive via seed 3.
        assert_eq!(graph.reach(&[3]), ReachDelta::Incremental);
        assert!(!graph.is_visited(0) && !graph.is_visited(1) && !graph.is_visited(2));
        assert!(graph.is_visited(6) && graph.is_visited(7));

        // Re-add seed 0 and remove seed 3 simultaneously; 0,1,2,6,7 stay/return, 3,4,5 drop.
        assert_eq!(graph.reach(&[0]), ReachDelta::Incremental);
        assert!(
            graph.is_visited(0)
                && graph.is_visited(2)
                && graph.is_visited(6)
                && graph.is_visited(7)
        );
        assert!(!graph.is_visited(3) && !graph.is_visited(4) && !graph.is_visited(5));

        // Same seed set as before with no edits -> Unchanged.
        assert_eq!(graph.reach(&[0]), ReachDelta::Unchanged);
    }
}
