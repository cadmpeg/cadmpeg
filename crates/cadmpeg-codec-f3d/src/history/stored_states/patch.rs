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

use crate::history_records::fast_map::{FastMap, FastSet};
use std::rc::Rc;

use cadmpeg_asm::brep::units::{
    ArenaOrigins, FullShadowUpdate, LiveShadowUpdate, Origins, ShadowArena, ShadowGraph,
    StreamUnits, TailSegment, NEW,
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
use crate::history::rows::Rows;

use super::StateRecords;

mod live;

const NONE: usize = usize::MAX;
const NONE_U32: u32 = u32::MAX;
const NO_ROW: u32 = u32::MAX;
const MULTI_ROW: u32 = u32::MAX - 1;

#[inline]
fn key_to_index(raw: u32) -> usize {
    if raw == NONE_U32 {
        NONE
    } else {
        index_from_u32(raw)
    }
}

#[inline]
fn pack_pos(pos: usize) -> u32 {
    if pos == NONE {
        NONE_U32
    } else {
        debug_assert!(pos < index_from_u32(MULTI_ROW));
        id_from_index(pos).unwrap_or(NONE_U32)
    }
}

const ENTITY_ARENAS: usize = 12;

const VERTEX_ARENA_IDX: u8 = 7;

const UNUSED_ARENA: u8 = u8::MAX;

const MULTI_ARENA: u8 = u8::MAX - 1;

const ASM_ROW: [&str; 3] = [
    "rewrite F3D BREP typed fields",
    "rewrite ASM graph fields",
    "identity rewrite sequence",
];

const ASM_FIELD: [&str; 2] = ["rewrite F3D BREP typed fields", "rewrite ASM graph fields"];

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

type Link = (u32, u32);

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
struct Graph {
    nodes: FastMap<Box<str>, u32>,
    slot_nodes: FastMap<i64, Rows<u32>>,
    out: Vec<SmallAdj>,
    in_edges: Vec<SmallAdj>,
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
    key_arena: Vec<u8>,
    key_counts: Vec<u32>,
    /// Multiplicity overflow when multiple entity arenas share a node.
    multi_counts: FastMap<(u8, usize), u32>,
    duplicate_keys: [usize; ENTITY_ARENAS],
    row_slots: Vec<[u32; 2]>,
    row_arenas: Vec<[u8; 2]>,
    row_overflow: FastMap<u32, Vec<(u8, u32)>>,
}

impl Graph {
    fn node(&mut self, id: &str) -> Result<usize, CodecError> {
        if let Some(&node) = self.nodes.get(id) {
            return Ok(index_from_u32(node));
        }
        let node = self.out.len();
        let at = id_from_index(node)
            .filter(|&n| n < MULTI_ROW)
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
        self.row_slots.push([NO_ROW, NO_ROW]);
        self.row_arenas.push([UNUSED_ARENA, UNUSED_ARENA]);
        Ok(node)
    }

    #[inline]
    fn insert_row(&mut self, arena: u8, key: u32, row: u32) {
        if key == NONE_U32 {
            return;
        }
        let key_idx = index_from_u32(key);
        let slots = &mut self.row_slots[key_idx];
        match slots[0] {
            NO_ROW => {
                slots[0] = row;
                self.row_arenas[key_idx][0] = arena;
            }
            MULTI_ROW => {
                self.row_overflow.entry(key).or_default().push((arena, row));
            }
            first => {
                if slots[1] == NO_ROW {
                    slots[1] = row;
                    self.row_arenas[key_idx][1] = arena;
                } else {
                    let second = slots[1];
                    let arenas = &mut self.row_arenas[key_idx];
                    let first_arena = arenas[0];
                    let second_arena = arenas[1];
                    slots[0] = MULTI_ROW;
                    slots[1] = NO_ROW;
                    arenas[0] = MULTI_ARENA;
                    arenas[1] = UNUSED_ARENA;
                    self.row_overflow.insert(
                        key,
                        vec![(first_arena, first), (second_arena, second), (arena, row)],
                    );
                }
            }
        }
    }

    #[inline]
    fn remove_row(&mut self, arena: u8, key: u32, row: u32) {
        if key == NONE_U32 {
            return;
        }
        let key_idx = index_from_u32(key);
        let slots = &mut self.row_slots[key_idx];
        let arenas = &mut self.row_arenas[key_idx];
        match slots[0] {
            NO_ROW => {}
            MULTI_ROW => {
                if let std::collections::hash_map::Entry::Occupied(mut entry) =
                    self.row_overflow.entry(key)
                {
                    let rows = entry.get_mut();
                    if let Some(pos) = rows.iter().position(|&pair| pair == (arena, row)) {
                        rows.swap_remove(pos);
                    }
                    match rows.len() {
                        0 => {
                            entry.remove();
                            *slots = [NO_ROW, NO_ROW];
                            *arenas = [UNUSED_ARENA, UNUSED_ARENA];
                        }
                        1 => {
                            let (a0, r0) = rows[0];
                            *slots = [r0, NO_ROW];
                            *arenas = [a0, UNUSED_ARENA];
                            entry.remove();
                        }
                        2 => {
                            let (a0, r0) = rows[0];
                            let (a1, r1) = rows[1];
                            *slots = [r0, r1];
                            *arenas = [a0, a1];
                            entry.remove();
                        }
                        _ => {}
                    }
                }
            }
            first if first == row && arenas[0] == arena => {
                slots[0] = slots[1];
                slots[1] = NO_ROW;
                arenas[0] = arenas[1];
                arenas[1] = UNUSED_ARENA;
            }
            _ if slots[1] == row && arenas[1] == arena => {
                slots[1] = NO_ROW;
                arenas[1] = UNUSED_ARENA;
            }
            _ => {}
        }
    }

    #[inline]
    fn push_rows_below(&self, arena: u8, key: u32, limit: u32, out: &mut Vec<usize>) {
        let key_idx = index_from_u32(key);
        let Some(&slots) = self.row_slots.get(key_idx) else {
            return;
        };
        match slots[0] {
            NO_ROW => {}
            MULTI_ROW => {
                if let Some(rows) = self.row_overflow.get(&key) {
                    for &(a, r) in rows {
                        if a == arena && r < limit {
                            out.push(index_from_u32(r));
                        }
                    }
                }
            }
            first => {
                let arenas = self.row_arenas[key_idx];
                if arenas[0] == arena && first < limit {
                    out.push(index_from_u32(first));
                }
                if slots[1] != NO_ROW && arenas[1] == arena && slots[1] < limit {
                    out.push(index_from_u32(slots[1]));
                }
            }
        }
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

    /// Cached interned node id for `edge.curve()` or `vertex.point`, populated
    /// only after `edges` has inserted referenced ids into `graph`.
    fn aux_node(&self, _graph: &Graph) -> u32 {
        NONE_U32
    }

    /// Cached interned node ids for `[edge.ends.start, edge.ends.end]`.
    fn end_nodes(&self, _graph: &Graph) -> [u32; 2] {
        [NONE_U32, NONE_U32]
    }
}

fn find_packed(graph: &Graph, id: &str) -> u32 {
    graph.find(id).map_or(NONE_U32, pack_pos)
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
    Body; Region => body; Shell => region; Face => shell; Loop; Coedge; Point;
    Surface; Curve; Pcurve;
);

impl Row for Edge {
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
        depends(ctx, graph, key, self.id.as_str(), self, edges)
    }

    fn aux_node(&self, graph: &Graph) -> u32 {
        self.curve()
            .map_or(NONE_U32, |id| find_packed(graph, id.as_str()))
    }

    fn end_nodes(&self, graph: &Graph) -> [u32; 2] {
        self.ends.as_ref().map_or([NONE_U32, NONE_U32], |ends| {
            [
                find_packed(graph, ends.start.as_str()),
                find_packed(graph, ends.end.as_str()),
            ]
        })
    }
}

impl Row for Vertex {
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
        depends(ctx, graph, key, self.id.as_str(), self, edges)
    }

    fn aux_node(&self, graph: &Graph) -> u32 {
        find_packed(graph, self.point.as_str())
    }
}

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

#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
struct Arena {
    keys: Vec<u32>,
    edges: Vec<Link>,
    ends: Vec<u32>,
    kept: Vec<u32>,
    kept_rows: Vec<u32>,
    kept_nodes: Vec<u32>,
    subsets: Vec<bool>,
    aux_nodes: Vec<u32>,
    end_nodes: Vec<[u32; 2]>,
}

impl Arena {
    #[inline]
    fn push_kept_position(&self, row: u32, out: &mut Vec<usize>) {
        let kept = self.kept[index_from_u32(row)];
        if kept != NONE_U32 {
            out.push(index_from_u32(kept));
        }
    }
}

enum PrefixSpan {
    Copy {
        new_start: usize,
        old_start: usize,
        len: usize,
    },
    Rows {
        new_start: usize,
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
        old_tail_keys: Vec<u32>,
        old_tail_subsets: Vec<bool>,
    },
    Full {
        origins: Vec<u32>,
        old_keys: Vec<u32>,
        old_subsets: Vec<bool>,
    },
}

#[cfg(test)]
mod match_cursor_tests {
    use super::{MatchOrigins, PrefixSpan, NEW};

    #[test]
    fn match_cursor_matches_equal_at_across_spans() {
        let origins = MatchOrigins::Prefix {
            prefix_len: 3,
            segments: vec![
                PrefixSpan::Copy {
                    new_start: 3,
                    old_start: 5,
                    len: 2,
                },
                PrefixSpan::Rows {
                    new_start: 5,
                    origins: vec![7, NEW, 9],
                },
                PrefixSpan::Copy {
                    new_start: 8,
                    old_start: 10,
                    len: 3,
                },
            ],
            old_tail_keys: Vec::new(),
            old_tail_subsets: Vec::new(),
        };
        let mut cursor = origins.cursor();
        for row in 0..11 {
            assert_eq!(cursor.equal_at(row), origins.equal_at(row), "row={row}");
        }
        for row in [10, 2, 6, 0, 9, 4, 8] {
            assert_eq!(
                cursor.equal_at(row),
                origins.equal_at(row),
                "jump row={row}"
            );
        }
    }
}

struct MatchCursor<'a> {
    origins: &'a MatchOrigins,
    span_idx: usize,
}

impl MatchCursor<'_> {
    #[inline]
    fn equal_at(&mut self, row: usize) -> usize {
        match self.origins {
            MatchOrigins::Identity => row,
            MatchOrigins::Prefix {
                prefix_len,
                segments,
                ..
            } => {
                if row < *prefix_len {
                    row
                } else if segments.is_empty() {
                    NONE
                } else {
                    while self.span_idx + 1 < segments.len()
                        && segments[self.span_idx + 1].new_start() <= row
                    {
                        self.span_idx += 1;
                    }
                    if row < segments[self.span_idx].new_start() {
                        self.span_idx = segments[1..].partition_point(|seg| seg.new_start() <= row);
                    }
                    match &segments[self.span_idx] {
                        PrefixSpan::Copy {
                            new_start,
                            old_start,
                            ..
                        } => *old_start + (row - *new_start),
                        PrefixSpan::Rows { new_start, origins } => {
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
            MatchOrigins::Full { origins, .. } => {
                let origin = origins[row];
                if origin == NEW {
                    NONE
                } else {
                    index_from_u32(origin)
                }
            }
        }
    }
}

impl MatchOrigins {
    #[inline]
    fn cursor(&self) -> MatchCursor<'_> {
        MatchCursor {
            origins: self,
            span_idx: 0,
        }
    }

    #[cfg(test)]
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
                        PrefixSpan::Rows { new_start, origins } => {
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
        let raw = match self {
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
        };
        key_to_index(raw)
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

struct Kept {
    prefix_len: usize,
    identity_prefix: usize,
    tail_at: Vec<usize>,
    tail_rows: Vec<usize>,
    tail_reused: Vec<usize>,
    count: usize,
    unchanged: bool,
}

impl Kept {
    #[inline]
    fn row(&self, arena: &Arena, pos: usize) -> usize {
        if pos < self.identity_prefix {
            index_from_u32(arena.kept_rows[pos])
        } else {
            self.tail_rows[pos - self.identity_prefix]
        }
    }

    #[inline]
    fn row_opt(&self, arena: &Arena, pos: usize) -> Option<usize> {
        if pos < self.identity_prefix {
            arena.kept_rows.get(pos).copied().map(index_from_u32)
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
            .map(index_from_u32)
            .chain(self.tail_rows.iter().copied())
    }
}

enum RowSource<'a, T> {
    Slice(&'a [T]),
    Shadow(&'a ShadowArena<T>, &'a [T]),
}

impl<T> Clone for RowSource<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for RowSource<'_, T> {}

impl<'a, T> RowSource<'a, T> {
    #[inline]
    fn len(self) -> usize {
        match self {
            Self::Slice(slice) => slice.len(),
            Self::Shadow(shadow, _) => shadow.len(),
        }
    }

    #[inline]
    fn get(self, row: usize) -> Option<&'a T> {
        match self {
            Self::Slice(slice) => slice.get(row),
            Self::Shadow(shadow, prior) => shadow.get(row, prior),
        }
    }
}

impl Arena {
    fn matches<T: Row>(
        &mut self,
        ctx: &DecodeContext<'_>,
        graph: &mut Graph,
        rows: RowSource<'_, T>,
        origins: Option<&ArenaOrigins>,
        added: &mut Vec<Link>,
        arena_id: u8,
    ) -> Result<MatchOrigins, CodecError> {
        let entity_arena = (usize::from(arena_id) < ENTITY_ARENAS).then_some(arena_id);
        let mismatch = || CodecError::malformed("an F3D state row names no row of the last state");
        let too_many = || CodecError::malformed("an F3D retention graph holds too many edges");
        let too_many_rows = || CodecError::malformed("an F3D retention graph holds too many rows");
        if id_from_index(rows.len()).is_none_or(|n| n >= MULTI_ROW) {
            return Err(too_many_rows());
        }
        match origins {
            Some(ArenaOrigins::Identity(len)) => {
                if usize::try_from(*len).ok() != Some(self.keys.len())
                    || rows.len() != self.keys.len()
                {
                    return Err(mismatch());
                }
                Ok(MatchOrigins::Identity)
            }
            Some(ArenaOrigins::PrefixIdentity {
                prefix_len,
                segments,
                removed_tail,
            }) => {
                let prefix_len = index_from_u32(*prefix_len);
                let old_len = self.keys.len();
                let seg_rows: usize = segments.iter().map(TailSegment::len).sum();
                if prefix_len > old_len || prefix_len + seg_rows != rows.len() {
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
                        graph.remove_entity_key(a, key_to_index(self.keys[old_idx]));
                    }
                }

                let track_aux = matches!(arena_id, 6 | 7);
                let track_ends = arena_id == 6;
                let prefix_edges = prefix_len
                    .checked_sub(1)
                    .map_or(0, |before| index_from_u32(self.ends[before]));
                let old_tail_keys = self.keys.split_off(prefix_len);
                for (rel, &old_key) in old_tail_keys.iter().enumerate() {
                    let row_u32 = id_from_index(prefix_len + rel).ok_or_else(too_many_rows)?;
                    graph.remove_row(arena_id, old_key, row_u32);
                }
                let old_tail_ends = self.ends.split_off(prefix_len);
                let old_tail_edges = self.edges.split_off(prefix_edges);
                let old_tail_subsets = self.subsets.split_off(prefix_len);
                let old_tail_aux = if track_aux {
                    self.aux_nodes.split_off(prefix_len)
                } else {
                    Vec::new()
                };
                let old_tail_end_nodes = if track_ends {
                    self.end_nodes.split_off(prefix_len)
                } else {
                    Vec::new()
                };

                self.keys.reserve(seg_rows);
                self.subsets.reserve(seg_rows);
                self.ends.reserve(seg_rows);
                if track_aux {
                    self.aux_nodes.reserve(seg_rows);
                }
                if track_ends {
                    self.end_nodes.reserve(seg_rows);
                }

                let mut matched_segments = Vec::with_capacity(segments.len());
                let mut cursor = prefix_len;
                for seg in segments {
                    match seg {
                        TailSegment::Copy { old_start, len } => {
                            let s = index_from_u32(*old_start);
                            let l = index_from_u32(*len);
                            let rel = s - prefix_len;
                            self.keys.extend_from_slice(&old_tail_keys[rel..rel + l]);
                            self.subsets
                                .extend_from_slice(&old_tail_subsets[rel..rel + l]);
                            if track_aux {
                                self.aux_nodes
                                    .extend_from_slice(&old_tail_aux[rel..rel + l]);
                            }
                            if track_ends {
                                self.end_nodes
                                    .extend_from_slice(&old_tail_end_nodes[rel..rel + l]);
                            }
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
                            for &origin in origins {
                                let row = rows.get(cursor).ok_or_else(mismatch)?;
                                cursor += 1;
                                if origin == NEW {
                                    let (key, key_u32) = match row.key() {
                                        Some(id) => {
                                            let k = graph.node(id)?;
                                            (k, pack_pos(k))
                                        }
                                        None => (NONE, NONE_U32),
                                    };
                                    added.clear();
                                    row.edges(ctx, graph, key, added)?;
                                    graph.link(added);
                                    if let Some(a) = entity_arena {
                                        graph.add_entity_key(a, key);
                                    }
                                    self.keys.push(key_u32);
                                    self.edges.extend_from_slice(added);
                                    self.subsets.push(row.subset());
                                    if track_aux {
                                        self.aux_nodes.push(row.aux_node(graph));
                                    }
                                    if track_ends {
                                        self.end_nodes.push(row.end_nodes(graph));
                                    }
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
                                    if track_aux {
                                        self.aux_nodes.push(old_tail_aux[rel]);
                                    }
                                    if track_ends {
                                        self.end_nodes.push(old_tail_end_nodes[rel]);
                                    }
                                }
                                self.ends
                                    .push(id_from_index(self.edges.len()).ok_or_else(too_many)?);
                            }
                            matched_segments.push(PrefixSpan::Rows {
                                new_start,
                                origins: origins.clone(),
                            });
                        }
                    }
                }

                for (rel, &key) in self.keys[prefix_len..].iter().enumerate() {
                    let row_u32 = id_from_index(prefix_len + rel).ok_or_else(too_many_rows)?;
                    graph.insert_row(arena_id, key, row_u32);
                }
                Ok(MatchOrigins::Prefix {
                    prefix_len,
                    segments: matched_segments,
                    old_tail_keys,
                    old_tail_subsets,
                })
            }
            Some(ArenaOrigins::Full(origins_vec)) => {
                if origins_vec.len() != rows.len() {
                    return Err(mismatch());
                }
                let track_aux = matches!(arena_id, 6 | 7);
                let track_ends = arena_id == 6;
                let old_keys = std::mem::take(&mut self.keys);
                let old_edges = std::mem::take(&mut self.edges);
                let old_ends = std::mem::take(&mut self.ends);
                let old_subsets = std::mem::take(&mut self.subsets);
                let old_aux = std::mem::take(&mut self.aux_nodes);
                let old_end_nodes = std::mem::take(&mut self.end_nodes);

                let mut reused = Vec::new();
                reused.resize(old_keys.len(), false);

                self.keys.reserve(rows.len());
                self.edges.reserve(old_edges.len());
                self.ends.reserve(rows.len());
                self.subsets.reserve(rows.len());
                if track_aux {
                    self.aux_nodes.reserve(rows.len());
                }
                if track_ends {
                    self.end_nodes.reserve(rows.len());
                }

                for (&origin, cursor) in origins_vec.iter().zip(0..rows.len()) {
                    let row = rows.get(cursor).ok_or_else(mismatch)?;
                    if origin == NEW {
                        let (key, key_u32) = match row.key() {
                            Some(id) => {
                                let k = graph.node(id)?;
                                (k, pack_pos(k))
                            }
                            None => (NONE, NONE_U32),
                        };
                        added.clear();
                        row.edges(ctx, graph, key, added)?;
                        graph.link(added);
                        if let Some(a) = entity_arena {
                            graph.add_entity_key(a, key);
                        }
                        self.keys.push(key_u32);
                        self.edges.extend_from_slice(added);
                        self.subsets.push(row.subset());
                        if track_aux {
                            self.aux_nodes.push(row.aux_node(graph));
                        }
                        if track_ends {
                            self.end_nodes.push(row.end_nodes(graph));
                        }
                    } else {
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
                        if track_aux {
                            self.aux_nodes.push(old_aux[before]);
                        }
                        if track_ends {
                            self.end_nodes.push(old_end_nodes[before]);
                        }
                    }
                    self.ends
                        .push(id_from_index(self.edges.len()).ok_or_else(too_many)?);
                }
                for (before, &used) in reused.iter().enumerate() {
                    if !used {
                        let start = before
                            .checked_sub(1)
                            .map_or(0, |b| index_from_u32(old_ends[b]));
                        let end = index_from_u32(old_ends[before]);
                        graph.unlink(&old_edges[start..end]);
                        if let Some(a) = entity_arena {
                            graph.remove_entity_key(a, key_to_index(old_keys[before]));
                        }
                    }
                }
                for (row, &old_key) in old_keys.iter().enumerate() {
                    let row_u32 = id_from_index(row).ok_or_else(too_many_rows)?;
                    graph.remove_row(arena_id, old_key, row_u32);
                }
                for (row, &key) in self.keys.iter().enumerate() {
                    let row_u32 = id_from_index(row).ok_or_else(too_many_rows)?;
                    graph.insert_row(arena_id, key, row_u32);
                }
                Ok(MatchOrigins::Full {
                    origins: origins_vec.clone(),
                    old_keys,
                    old_subsets,
                })
            }
            None => {
                let track_aux = matches!(arena_id, 6 | 7);
                let track_ends = arena_id == 6;
                let old_keys = std::mem::take(&mut self.keys);
                let old_edges = std::mem::take(&mut self.edges);
                let old_ends = std::mem::take(&mut self.ends);
                let old_subsets = std::mem::take(&mut self.subsets);
                self.aux_nodes.clear();
                self.end_nodes.clear();

                self.keys.reserve(rows.len());
                self.edges.reserve(old_edges.len());
                self.ends.reserve(rows.len());
                self.subsets.reserve(rows.len());
                if track_aux {
                    self.aux_nodes.reserve(rows.len());
                }
                if track_ends {
                    self.end_nodes.reserve(rows.len());
                }

                for cursor in 0..rows.len() {
                    let row = rows.get(cursor).ok_or_else(mismatch)?;
                    let (key, key_u32) = match row.key() {
                        Some(id) => {
                            let k = graph.node(id)?;
                            (k, pack_pos(k))
                        }
                        None => (NONE, NONE_U32),
                    };
                    added.clear();
                    row.edges(ctx, graph, key, added)?;
                    graph.link(added);
                    if let Some(a) = entity_arena {
                        graph.add_entity_key(a, key);
                    }
                    self.keys.push(key_u32);
                    self.edges.extend_from_slice(added);
                    self.subsets.push(row.subset());
                    if track_aux {
                        self.aux_nodes.push(row.aux_node(graph));
                    }
                    if track_ends {
                        self.end_nodes.push(row.end_nodes(graph));
                    }
                    self.ends
                        .push(id_from_index(self.edges.len()).ok_or_else(too_many)?);
                }
                for before in 0..old_keys.len() {
                    let start = before
                        .checked_sub(1)
                        .map_or(0, |b| index_from_u32(old_ends[b]));
                    let end = index_from_u32(old_ends[before]);
                    graph.unlink(&old_edges[start..end]);
                    if let Some(a) = entity_arena {
                        graph.remove_entity_key(a, key_to_index(old_keys[before]));
                    }
                }
                let mut origins_vec = Vec::new();
                origins_vec.resize(rows.len(), NEW);
                for (row, &old_key) in old_keys.iter().enumerate() {
                    let row_u32 = id_from_index(row).ok_or_else(too_many_rows)?;
                    graph.remove_row(arena_id, old_key, row_u32);
                }
                for (row, &key) in self.keys.iter().enumerate() {
                    let row_u32 = id_from_index(row).ok_or_else(too_many_rows)?;
                    graph.insert_row(arena_id, key, row_u32);
                }
                Ok(MatchOrigins::Full {
                    origins: origins_vec,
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
        let start_u32 = pack_pos(start);
        let end_u32 = pack_pos(end);
        let identity_prefix = self.kept_rows.partition_point(|&r| r < start_u32);
        let mut old_k = identity_prefix;
        let mut cur = start;
        for &flip in flipped {
            let flip_u32 = pack_pos(flip);
            if cur < flip {
                let run_end = old_k + self.kept_rows[old_k..].partition_point(|&r| r < flip_u32);
                let out_k = identity_prefix + tail_rows.len();
                tail_at.resize(tail_at.len() + (flip - cur), NONE);
                for (offset, &row_u32) in self.kept_rows[old_k..run_end].iter().enumerate() {
                    tail_at[index_from_u32(row_u32) - start] = out_k + offset;
                }
                tail_rows.extend(
                    self.kept_rows[old_k..run_end]
                        .iter()
                        .copied()
                        .map(index_from_u32),
                );
                tail_reused.extend(old_k..run_end);
                old_k = run_end;
            }
            if self.kept[flip] == NONE_U32 {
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
            let run_end = old_k + self.kept_rows[old_k..].partition_point(|&r| r < end_u32);
            let out_k = identity_prefix + tail_rows.len();
            tail_at.resize(tail_at.len() + (end - cur), NONE);
            for (offset, &row_u32) in self.kept_rows[old_k..run_end].iter().enumerate() {
                tail_at[index_from_u32(row_u32) - start] = out_k + offset;
            }
            tail_rows.extend(
                self.kept_rows[old_k..run_end]
                    .iter()
                    .copied()
                    .map(index_from_u32),
            );
            tail_reused.extend(old_k..run_end);
        }
        identity_prefix
    }

    fn kept(&self, arena_id: u8, matches: &MatchOrigins, graph: &Graph, reach: ReachDelta) -> Kept {
        let prefix_len_opt = match matches {
            MatchOrigins::Identity => Some(self.keys.len()),
            MatchOrigins::Prefix { prefix_len, .. } => Some(*prefix_len),
            MatchOrigins::Full { .. } => None,
        };
        let mut flipped = Vec::new();
        let dirty_start = match (reach, prefix_len_opt) {
            (ReachDelta::Unchanged, Some(prefix_len)) => Some(prefix_len),
            (ReachDelta::Incremental, Some(prefix_len)) => {
                let limit_u32 = pack_pos(prefix_len);
                for &node_u32 in graph.gained_scratch.iter().chain(graph.lost_scratch.iter()) {
                    graph.push_rows_below(arena_id, node_u32, limit_u32, &mut flipped);
                }
                if flipped.len() > 1 {
                    flipped.sort_unstable();
                    flipped.dedup();
                }
                flipped.retain(|&row| {
                    let was_kept = self.kept[row] != NONE_U32;
                    let key = self.keys[row];
                    let now_kept = key == NONE_U32 || graph.is_visited(index_from_u32(key));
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
                    let identity_prefix = self
                        .kept_rows
                        .partition_point(|&r| r < pack_pos(prefix_len));
                    let mut tail_at = Vec::with_capacity(self.keys.len() - prefix_len);
                    let mut tail_rows = Vec::new();
                    let mut tail_reused = Vec::new();
                    let mut cursor = matches.cursor();
                    for row in prefix_len..self.keys.len() {
                        let key = self.keys[row];
                        if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                            tail_at.push(NONE);
                            continue;
                        }
                        tail_at.push(identity_prefix + tail_rows.len());
                        tail_rows.push(row);
                        let eq = cursor.equal_at(row);
                        tail_reused.push(if eq == NONE {
                            NONE
                        } else {
                            key_to_index(self.kept[eq])
                        });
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
                                    if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                                        tail_at.push(NONE);
                                        continue;
                                    }
                                    tail_at.push(identity_prefix + tail_rows.len());
                                    tail_rows.push(*new_start + rel);
                                    tail_reused.push(key_to_index(self.kept[*old_start + rel]));
                                }
                            }
                            PrefixSpan::Rows { new_start, origins } => {
                                for (rel, (&key, &origin)) in self.keys
                                    [*new_start..*new_start + origins.len()]
                                    .iter()
                                    .zip(origins)
                                    .enumerate()
                                {
                                    if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                                        tail_at.push(NONE);
                                        continue;
                                    }
                                    tail_at.push(identity_prefix + tail_rows.len());
                                    tail_rows.push(*new_start + rel);
                                    tail_reused.push(if origin == NEW {
                                        NONE
                                    } else {
                                        key_to_index(self.kept[index_from_u32(origin)])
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
                if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                    at.push(NONE);
                    continue;
                }
                let pos = identity_prefix + tail_rows.len();
                at.push(pos);
                let reused = key_to_index(self.kept[row]);
                if in_prefix
                    && self
                        .kept_rows
                        .get(identity_prefix)
                        .copied()
                        .map(index_from_u32)
                        == Some(row)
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
                            if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                                at.push(NONE);
                                continue;
                            }
                            let row = *new_start + rel;
                            let pos = identity_prefix + tail_rows.len();
                            at.push(pos);
                            let reused = key_to_index(self.kept[*old_start + rel]);
                            if in_prefix
                                && self
                                    .kept_rows
                                    .get(identity_prefix)
                                    .copied()
                                    .map(index_from_u32)
                                    == Some(row)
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
                    PrefixSpan::Rows { new_start, origins } => {
                        for (rel, (&key, &origin)) in self.keys
                            [*new_start..*new_start + origins.len()]
                            .iter()
                            .zip(origins)
                            .enumerate()
                        {
                            if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                                at.push(NONE);
                                continue;
                            }
                            let row = *new_start + rel;
                            let pos = identity_prefix + tail_rows.len();
                            at.push(pos);
                            let reused = if origin == NEW {
                                NONE
                            } else {
                                key_to_index(self.kept[index_from_u32(origin)])
                            };
                            if in_prefix
                                && self
                                    .kept_rows
                                    .get(identity_prefix)
                                    .copied()
                                    .map(index_from_u32)
                                    == Some(row)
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
            let mut cursor = matches.cursor();
            for (row, &key) in self.keys.iter().enumerate() {
                if key != NONE_U32 && !graph.is_visited(index_from_u32(key)) {
                    at.push(NONE);
                    continue;
                }
                let pos = identity_prefix + tail_rows.len();
                at.push(pos);
                let eq = cursor.equal_at(row);
                let reused = if eq == NONE {
                    NONE
                } else {
                    key_to_index(self.kept[eq])
                };
                if in_prefix
                    && self
                        .kept_rows
                        .get(identity_prefix)
                        .copied()
                        .map(index_from_u32)
                        == Some(row)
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

    fn commit(&mut self, kept: Kept) {
        if kept.unchanged {
            return;
        }
        self.kept.truncate(kept.prefix_len);
        self.kept.extend(kept.tail_at.into_iter().map(pack_pos));
        self.kept_rows.truncate(kept.identity_prefix);
        self.kept_nodes.truncate(kept.identity_prefix);
        for &row in &kept.tail_rows {
            self.kept_rows.push(pack_pos(row));
            self.kept_nodes.push(self.keys[row]);
        }
    }
}

struct Qualify<'q> {
    map: Option<IdentityMap<'q>>,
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

#[derive(Default, Debug)]
pub(crate) struct Dirty {
    pub(crate) prior: u64,
    pub(crate) arenas: DirtyArenas,
    pub(crate) revised_included: bool,
}

#[derive(Default, Debug)]
pub(crate) struct Candidates {
    pub(crate) here: Vec<usize>,
    pub(crate) there: Vec<usize>,
}

macro_rules! dirty_arenas {
    ($($field:ident),*) => {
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
        #[derive(Default)]
        #[cfg_attr(test, derive(Clone))]
        struct Arenas {
            $($entity: Arena,)*
            $($procedural: Arena,)*
            $($native: Arena,)*
            unknowns: Arena,
        }

        struct AllMatches {
            $($entity: MatchOrigins,)*
            $($procedural: MatchOrigins,)*
            $($native: MatchOrigins,)*
            unknowns: MatchOrigins,
        }

        struct AllKept {
            $($entity: Kept,)*
            $($procedural: Kept,)*
            $($native: Kept,)*
            unknowns: Kept,
        }

        impl Arenas {
            fn matches(
                &mut self,
                ctx: &DecodeContext<'_>,
                graph: &mut Graph,
                (asm, shadow, prior): (&AsmBrep, Option<&ShadowGraph>, Option<&Topology>),
                origins: Option<&Origins>,
                added: &mut Vec<Link>,
            ) -> Result<AllMatches, CodecError> {
                macro_rules! src {
                    (bodies) => { RowSource::Slice(&asm.bodies) };
                    ($name:ident) => {
                        match shadow {
                            Some(sh) => RowSource::Shadow(&sh.$name, prior.map_or(&[][..], |p| &p.$name)),
                            None => RowSource::Slice(&asm.$name),
                        }
                    };
                }
                Ok(AllMatches {
                    $($entity: self.$entity.matches(ctx, graph, src!($entity), origins.map(|o| &o.$entity), added, $entity_idx)?,)*
                    procedural_surfaces: self.procedural_surfaces.matches(ctx, graph, RowSource::Slice(&asm.procedural_surfaces), origins.map(|o| &o.procedural_surfaces), added, 12)?,
                    procedural_curves: self.procedural_curves.matches(ctx, graph, RowSource::Slice(&asm.procedural_curves), origins.map(|o| &o.procedural_curves), added, 13)?,
                    body_native_keys: self.body_native_keys.matches(ctx, graph, RowSource::Slice(&asm.body_native_keys), origins.map(|o| &o.body_native_keys), added, 14)?,
                    unknowns: self.unknowns.matches(ctx, graph, RowSource::Slice(&asm.unknowns), origins.map(|o| &o.unknowns), added, 15)?,
                })
            }

            fn kept(&self, matches: &AllMatches, graph: &Graph, reach: ReachDelta) -> AllKept {
                AllKept {
                    $($entity: self.$entity.kept($entity_idx, &matches.$entity, graph, reach),)*
                    procedural_surfaces: self.procedural_surfaces.kept(12, &matches.procedural_surfaces, graph, reach),
                    procedural_curves: self.procedural_curves.kept(13, &matches.procedural_curves, graph, reach),
                    body_native_keys: self.body_native_keys.kept(14, &matches.body_native_keys, graph, reach),
                    unknowns: self.unknowns.kept(15, &matches.unknowns, graph, reach),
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
            fn qualify_into_topology(
                &self,
                ctx: &DecodeContext<'_>,
                qualify: &mut Qualify<'_>,
                (asm, shadow, prior): (&AsmBrep, Option<&ShadowGraph>, Option<&Topology>),
                arenas: &Arenas,
                geometry: &mut cadmpeg_ir::document::Topology,
                unknowns: &mut Vec<UnknownRecord>,
            ) -> Result<QualifiedProcedurals, CodecError> {
                macro_rules! get_entity {
                    (bodies, $row:expr) => { asm.bodies[$row].clone() };
                    ($name:ident, $row:expr) => {
                        match shadow {
                            Some(sh) => sh.$name.get($row, prior.map_or(&[][..], |p| &p.$name))
                                .cloned()
                                .ok_or_else(|| CodecError::malformed("a shadowed F3D state row is missing"))?,
                            None => asm.$name[$row].clone(),
                        }
                    };
                }
                within(ctx, &ASM_ROW, || {
                    $(
                        geometry.$entity = self.$entity.iter_rows(&arenas.$entity)
                            .map(|row| {
                                let item = get_entity!($entity, row);
                                qualify.row(ctx, item)
                            })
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

#[derive(Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Patch {
    pub(super) units: StreamUnits,
    graph: Graph,
    arenas: Arenas,
    admitted: live::Admitted,
    lookup: live::Lookup,
    admits_tracker: live::AdmitsTracker,
    project_marks: Vec<u32>,
    project_epoch: u32,
    sequence: Option<u64>,
    procedurals: (usize, usize),
    unique: bool,
    scratch_added: Vec<Link>,
}

pub(super) struct Patched {
    pub(super) records: StateRecords,
    kept: AllKept,
    admitted: live::Admitted,
    procedurals: (usize, usize),
    unique: bool,
    undo: Option<live::Undo>,
}

impl Patched {
    pub(super) fn restore(self) -> Option<StateRecords> {
        let undo = self.undo?;
        undo.restore(&self.kept, self.records.records, self.records.unknowns)
    }
}

struct Full {
    records: Topology,
    unknowns: Vec<UnknownRecord>,
    notes: Vec<Note>,
    projected_ends: usize,
    admitted: live::Admitted,
}

impl Patch {
    #[cfg(test)]
    pub(super) fn records(
        &mut self,
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        asm: &AsmBrep,
        origins: Option<&Origins>,
        selected: &[BodyId],
        sequence: u64,
    ) -> Result<Patched, CodecError> {
        self.records_scoped(
            ctx,
            decoder,
            (asm, None, origins),
            selected,
            sequence,
            ((false, false), None),
        )
    }

    pub(super) fn records_scoped(
        &mut self,
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        (asm, shadow, origins): (&AsmBrep, Option<&ShadowGraph>, Option<&Origins>),
        selected: &[BodyId],
        sequence: u64,
        (direct_scope, read_only_prior): ((bool, bool), Option<&Topology>),
    ) -> Result<Patched, CodecError> {
        let (pre_qualified, pre_prefixed) = direct_scope;
        let mut qualify = Qualify::new(if pre_qualified {
            None
        } else {
            decoder.blob.namespace
        })
        .map_err(|()| CodecError::malformed("an F3D blob namespace does not qualify ids"))?;
        let mut prior = decoder.prior.borrow_mut();
        let prior_topo = prior.as_ref().map(|p| &p.records).or(read_only_prior);
        let matches = self.arenas.matches(
            ctx,
            &mut self.graph,
            (asm, shadow, prior_topo),
            origins,
            &mut self.scratch_added,
        )?;
        let native = asm
            .body_native_keys
            .iter()
            .map(|native| native.body.as_str())
            .collect::<FastSet<_>>();
        let mut seeds = Vec::new();
        for body in selected.iter().map(BodyId::as_str).chain(
            asm.bodies
                .iter()
                .map(|body| body.id.as_str())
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
        if !pre_qualified {
            within(ctx, &ASM_ROW, || {
                for record in &asm.annotation_records {
                    if keeps(record.id.as_str()) {
                        qualify.check(ctx, record)?;
                    }
                }
                for face in &asm.unbounded_faces {
                    if keeps(face.face.as_str()) {
                        qualify.check(ctx, face)?;
                    }
                }
                for edge in &asm.undecoded_procedural_curve_edges {
                    if keeps(edge.edge.as_str()) {
                        qualify.check(ctx, edge)?;
                    }
                }
                for edge in &asm.approximated_procedural_curve_edges {
                    if keeps(edge.edge.as_str()) {
                        qualify.check(ctx, edge)?;
                    }
                }
                Ok(())
            })?;
            within(ctx, &ASM_FIELD, || {
                qualify.check(ctx, &asm.stats)?;
                qualify.check(ctx, &asm.withheld)
            })?;
        }

        let unique = self.graph.all_entities_unique();
        let mut dirty = match self.sequence {
            Some(prior_seq) if unique && self.unique => Some(Dirty {
                prior: prior_seq,
                arenas: self.dirty(
                    asm,
                    shadow,
                    prior.as_ref().map(|p| &p.records).or(read_only_prior),
                    &matches,
                    &kept,
                ),
                revised_included: false,
            }),
            _ => None,
        };
        let follows = prior
            .as_ref()
            .is_some_and(|prior| Some(prior.sequence) == self.sequence);
        let built = match &mut dirty {
            Some(dirty) if follows => {
                #[cfg(test)]
                let expected = {
                    let arena = cadmpeg_core::decode::DecodeArena::new();
                    let local = ctx.checkpoint().resume(&arena);
                    Qualify::new(if pre_qualified {
                        None
                    } else {
                        decoder.blob.namespace
                    })
                    .ok()
                    .and_then(|mut qualify| {
                        Self::full(
                            &local,
                            decoder,
                            &mut qualify,
                            (
                                asm,
                                shadow,
                                prior.as_ref().map(|p| &p.records).or(read_only_prior),
                            ),
                            &self.arenas,
                            &kept,
                            (attributes, pre_prefixed),
                        )
                        .ok()
                    })
                };
                let built = live::build(
                    live::Inputs {
                        ctx,
                        qualify: &mut qualify,
                        prefix: if pre_prefixed { "" } else { decoder.prefix },
                        tolerances: decoder.tolerances,
                        graph: &self.graph,
                        arenas: &self.arenas,
                        lookup: &mut self.lookup,
                        admits_tracker: &mut self.admits_tracker,
                        asm,
                        shadow,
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
                (
                    Self::full(
                        ctx,
                        decoder,
                        &mut qualify,
                        (
                            asm,
                            shadow,
                            prior.as_ref().map(|p| &p.records).or(read_only_prior),
                        ),
                        &self.arenas,
                        &kept,
                        (attributes, pre_prefixed),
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
                helix_axes_assumed: asm.stats.helix_axes_assumed,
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

    fn full(
        ctx: &DecodeContext<'_>,
        decoder: &super::StateDecoder<'_>,
        qualify: &mut Qualify<'_>,
        input: (&AsmBrep, Option<&ShadowGraph>, Option<&Topology>),
        arenas: &Arenas,
        kept: &AllKept,
        (attributes, pre_prefixed): (usize, bool),
    ) -> Result<Full, CodecError> {
        let mut scratch = CadIr::empty();
        scratch.tolerances = *decoder.tolerances;
        let mut unknowns = Vec::new();
        let (proc_surfaces, proc_curves) = kept.qualify_into_topology(
            ctx,
            qualify,
            input,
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
        if !pre_prefixed {
            super::prefix_records(ctx, decoder.prefix, &mut records, &mut unknowns, &mut notes)?;
            for note in admitted
                .edges
                .iter_mut()
                .flat_map(|projection| &mut projection.notes)
                .chain(admitted.supports.iter_mut().flatten())
            {
                super::prefix_note(decoder.prefix, note);
            }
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

    #[cfg(test)]
    pub(super) fn commit(&mut self, asm: AsmBrep, patched: Patched) -> StateRecords {
        self.commit_shadow(asm, None, None, false, patched)
    }

    pub(super) fn commit_shadow(
        &mut self,
        asm: AsmBrep,
        shadow: Option<ShadowGraph>,
        prior_for_full: Option<&Topology>,
        can_evict: bool,
        patched: Patched,
    ) -> StateRecords {
        self.admitted = patched.admitted;
        self.sequence = Some(patched.records.sequence);
        self.procedurals = patched.procedurals;
        self.unique = patched.unique;
        let records = patched.records;
        let kept = patched.kept;
        let undo = patched.undo;
        if let Some(mut shadow) = shadow {
            if let Some(undo) = &undo {
                let edges_admitted = &self.admitted.edges;
                macro_rules! update_shadow {
                    ($name:ident, $mutated:expr) => {
                        shadow.$name.update_from_live(
                            &LiveShadowUpdate {
                                old_identity_prefix: kept.$name.identity_prefix,
                                kept_count: kept.$name.count,
                                there: &undo.layouts.$name.there,
                                removed: &undo.removed.records.$name,
                                prior_slice: &records.records.$name,
                            },
                            |pos| kept.$name.row(&self.arenas.$name, pos),
                            $mutated,
                        );
                    };
                }
                if can_evict {
                    update_shadow!(regions, |_, _| false);
                    update_shadow!(shells, |_, _| false);
                    update_shadow!(faces, |_, _| false);
                    update_shadow!(loops, |_, _| false);
                    update_shadow!(coedges, |_, _| false);
                    update_shadow!(edges, |pos, _| edges_admitted
                        .get(pos)
                        .is_some_and(|p| p.projected > 0));
                    update_shadow!(vertices, |_, _| false);
                    update_shadow!(points, |_, _| false);
                    update_shadow!(surfaces, |_, s| matches!(
                        s.geometry,
                        cadmpeg_ir::geometry::SurfaceGeometry::Procedural { .. }
                    ));
                    update_shadow!(curves, |_, c| matches!(
                        c.geometry,
                        cadmpeg_ir::geometry::CurveGeometry::Procedural { .. }
                    ));
                    update_shadow!(pcurves, |_, _| false);
                } else if let Some(prior_topo) = prior_for_full {
                    shadow.materialize(prior_topo);
                }
                self.arenas.commit(kept);
            } else {
                self.arenas.commit(kept);
                if can_evict {
                    let edges_admitted = &self.admitted.edges;
                    if let Some(old_prior) = prior_for_full {
                        macro_rules! update_full_shadow {
                            ($name:ident, $mutated:expr) => {
                                shadow.$name.update_from_full(
                                    &FullShadowUpdate {
                                        kept_rows: &self.arenas.$name.kept_rows,
                                        old_prior_slice: &old_prior.$name,
                                        new_prior_slice: &records.records.$name,
                                    },
                                    $mutated,
                                );
                            };
                        }
                        update_full_shadow!(regions, |_, _| false);
                        update_full_shadow!(shells, |_, _| false);
                        update_full_shadow!(faces, |_, _| false);
                        update_full_shadow!(loops, |_, _| false);
                        update_full_shadow!(coedges, |_, _| false);
                        update_full_shadow!(edges, |pos, _| edges_admitted
                            .get(pos)
                            .is_some_and(|p| p.projected > 0));
                        update_full_shadow!(vertices, |_, _| false);
                        update_full_shadow!(points, |_, _| false);
                        update_full_shadow!(surfaces, |_, s| matches!(
                            s.geometry,
                            cadmpeg_ir::geometry::SurfaceGeometry::Procedural { .. }
                        ));
                        update_full_shadow!(curves, |_, c| matches!(
                            c.geometry,
                            cadmpeg_ir::geometry::CurveGeometry::Procedural { .. }
                        ));
                        update_full_shadow!(pcurves, |_, _| false);
                    } else {
                        shadow.regions.evict_from_full(
                            &self.arenas.regions.kept_rows,
                            &records.records.regions,
                            |_, _| false,
                        );
                        shadow.shells.evict_from_full(
                            &self.arenas.shells.kept_rows,
                            &records.records.shells,
                            |_, _| false,
                        );
                        shadow.faces.evict_from_full(
                            &self.arenas.faces.kept_rows,
                            &records.records.faces,
                            |_, _| false,
                        );
                        shadow.loops.evict_from_full(
                            &self.arenas.loops.kept_rows,
                            &records.records.loops,
                            |_, _| false,
                        );
                        shadow.coedges.evict_from_full(
                            &self.arenas.coedges.kept_rows,
                            &records.records.coedges,
                            |_, _| false,
                        );
                        shadow.edges.evict_from_full(
                            &self.arenas.edges.kept_rows,
                            &records.records.edges,
                            |pos, _| edges_admitted.get(pos).is_some_and(|p| p.projected > 0),
                        );
                        shadow.vertices.evict_from_full(
                            &self.arenas.vertices.kept_rows,
                            &records.records.vertices,
                            |_, _| false,
                        );
                        shadow.points.evict_from_full(
                            &self.arenas.points.kept_rows,
                            &records.records.points,
                            |_, _| false,
                        );
                        shadow.surfaces.evict_from_full(
                            &self.arenas.surfaces.kept_rows,
                            &records.records.surfaces,
                            |_, s| {
                                matches!(
                                    s.geometry,
                                    cadmpeg_ir::geometry::SurfaceGeometry::Procedural { .. }
                                )
                            },
                        );
                        shadow.curves.evict_from_full(
                            &self.arenas.curves.kept_rows,
                            &records.records.curves,
                            |_, c| {
                                matches!(
                                    c.geometry,
                                    cadmpeg_ir::geometry::CurveGeometry::Procedural { .. }
                                )
                            },
                        );
                        shadow.pcurves.evict_from_full(
                            &self.arenas.pcurves.kept_rows,
                            &records.records.pcurves,
                            |_, _| false,
                        );
                    }
                } else if let Some(prior_topo) = prior_for_full {
                    shadow.materialize(prior_topo);
                }
            }
            self.units.keep_shadow(asm, shadow, records.sequence);
        } else {
            self.arenas.commit(kept);
            self.units.keep(asm);
        }
        let mut records = records;
        records.prior = undo.map(|undo| undo.removed.records);
        records
    }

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
                let Some(&slots) = self.graph.row_slots.get(node) else {
                    continue;
                };
                let mut push_pair = |arena_tag: u8, row: u32| {
                    macro_rules! push_one {
                        ($idx:expr, $field:ident) => {{
                            let before = dirty.arenas.$field.here.len();
                            self.arenas
                                .$field
                                .push_kept_position(row, &mut dirty.arenas.$field.here);
                            if dirty.arenas.$field.here.len() != before {
                                touched[$idx] = true;
                            }
                        }};
                    }
                    match arena_tag {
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
                        12 => push_one!(12, procedural_surfaces),
                        13 => push_one!(13, procedural_curves),
                        _ => {}
                    }
                };
                match slots[0] {
                    NO_ROW => {}
                    MULTI_ROW => {
                        if let Some(pairs) = self.graph.row_overflow.get(&node_u32) {
                            for &(arena_tag, row) in pairs {
                                push_pair(arena_tag, row);
                            }
                        }
                    }
                    first => {
                        let arenas = self.graph.row_arenas[node];
                        push_pair(arenas[0], first);
                        if slots[1] != NO_ROW {
                            push_pair(arenas[1], slots[1]);
                        }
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

    fn dirty(
        &mut self,
        asm: &AsmBrep,
        shadow: Option<&ShadowGraph>,
        prior: Option<&Topology>,
        matches: &AllMatches,
        kept: &AllKept,
    ) -> DirtyArenas {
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
            let on = |curve: Option<&CurveId>| {
                curve
                    .and_then(|curve| self.graph.find(curve.as_str()))
                    .is_some_and(|node| subsets.contains(&node))
            };
            let mut fe = Vec::new();
            for (at, row) in kept.edges.iter_rows(&self.arenas.edges).enumerate() {
                let curve = match shadow {
                    Some(sh) => sh
                        .edges
                        .get(row, prior.map_or(&[][..], |p| &p.edges))
                        .and_then(Edge::curve),
                    None => asm.edges[row].curve(),
                };
                if on(curve) {
                    fe.push(at);
                }
            }
            let mut fc = Vec::new();
            for (at, row) in kept.coedges.iter_rows(&self.arenas.coedges).enumerate() {
                let curve = match shadow {
                    Some(sh) => sh
                        .coedges
                        .get(row, prior.map_or(&[][..], |p| &p.coedges))
                        .and_then(|c| c.use_curve.as_ref().map(|use_curve| &use_curve.curve)),
                    None => asm.coedges[row]
                        .use_curve
                        .as_ref()
                        .map(|use_curve| &use_curve.curve),
                };
                if on(curve) {
                    fc.push(at);
                }
            }
            (fe, fc)
        };
        let curves = candidates(&self.arenas.curves, &kept.curves, &owners_1);
        let vertices = candidates(&self.arenas.vertices, &kept.vertices, &[]);
        let points = candidates(&self.arenas.points, &kept.points, &[]);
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
                    if let Some(slot) = self.project_marks.get_mut(index_from_u32(key)) {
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
            let Some(out) = self.graph.out.get(index_from_u32(key)) else {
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
            keys.push((key_to_index(arena.keys[row]), row, true));
        } else if let Some(rel) = at.checked_sub(kept.identity_prefix) {
            reused[rel] = true;
        }
    }
    for (rel, &was_reused) in reused.iter().enumerate() {
        if !was_reused {
            let before = index_from_u32(arena.kept_rows[kept.identity_prefix + rel]);
            keys.push((matches.old_key(arena, before), before, false));
        }
    }
    keys
}

fn owned(keys: &FastSet<usize>, arena: &Arena, kept: &Kept) -> Vec<usize> {
    let mut forced = Vec::new();
    if !keys.is_empty() {
        for (at, row) in kept.iter_rows(arena).enumerate() {
            if keys.contains(&key_to_index(arena.keys[row])) {
                forced.push(at);
            }
        }
    }
    forced
}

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
    fn dense_row_index_tracks_duplicates_and_early_row_flips() {
        let mut graph = Graph::default();
        for i in 0..8 {
            graph.node(&format!("n{i}")).unwrap();
        }
        graph.insert_row(0, 2, 10);
        graph.insert_row(0, 2, 3);
        graph.insert_row(0, 2, 7);
        graph.insert_row(1, 2, 4);
        let mut out = Vec::new();
        graph.push_rows_below(0, 2, 8, &mut out);
        out.sort_unstable();
        assert_eq!(out, vec![3, 7]);
        graph.remove_row(0, 2, 10);
        graph.remove_row(0, 2, 7);
        graph.remove_row(1, 2, 4);
        assert_eq!(graph.row_slots[2], [3, NO_ROW]);
        assert_eq!(graph.row_arenas[2], [0, UNUSED_ARENA]);
        assert!(graph.row_overflow.is_empty());
        graph.remove_row(0, 2, 3);
        assert_eq!(graph.row_slots[2], [NO_ROW, NO_ROW]);

        graph.link(&[(0, 1), (1, 2), (0, 3), (3, 4)]);
        let mut arena = Arena::default();
        let keys = [1_u32, 5, 2, NONE_U32, 3, 4, 1, 6];
        for (row, &k) in keys.iter().enumerate() {
            arena.keys.push(k);
            graph.insert_row(0, k, u32::try_from(row).unwrap());
            arena.subsets.push(false);
        }
        let reach = graph.reach(&[0]);
        let kept = arena.kept(
            0,
            &MatchOrigins::Full {
                origins: vec![NEW; keys.len()],
                old_keys: Vec::new(),
                old_subsets: Vec::new(),
            },
            &graph,
            reach,
        );
        arena.commit(kept);

        graph.unlink(&[(1, 2)]);
        graph.link(&[(0, 5)]);
        let reach = graph.reach(&[0]);
        assert_eq!(reach, ReachDelta::Incremental);
        let kept = arena.kept(0, &MatchOrigins::Identity, &graph, reach);
        arena.commit(kept);
        let expected_rows: Vec<u32> = (0..keys.len())
            .filter(|&r| keys[r] == NONE_U32 || graph.is_visited(index_from_u32(keys[r])))
            .map(|r| u32::try_from(r).unwrap())
            .collect();
        assert_eq!(arena.kept_rows, expected_rows);
        for (row, &k) in keys.iter().enumerate() {
            let row_u32 = u32::try_from(row).unwrap();
            let expected_pos = expected_rows
                .iter()
                .position(|&r| r == row_u32)
                .map_or(NONE_U32, |p| u32::try_from(p).unwrap());
            assert_eq!(arena.kept[row], expected_pos, "row {row} key {k}");
        }
    }

    #[test]
    fn overflow_fallback_clears_suspect_epoch_before_full_bfs() {
        let mut graph = Graph::default();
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

        graph.unlink(&[(0, 1)]);
        assert_eq!(graph.reach(&[0]), ReachDelta::Full);
        assert!(graph.is_visited(0));
        assert!(!graph.is_visited(1));
        assert!(!graph.is_visited(count - 1));
    }

    #[test]
    fn graph_inline_two_slot_and_three_slot_overflow() {
        let mut graph = Graph::default();
        let node = graph.node("n0").unwrap();
        graph.insert_row(0, pack_pos(node), 10);
        assert_eq!(graph.row_slots[node], [10, NO_ROW]);
        assert_eq!(graph.row_arenas[node], [0, UNUSED_ARENA]);
        assert!(graph.row_overflow.is_empty());

        graph.insert_row(1, pack_pos(node), 20);
        assert_eq!(graph.row_slots[node], [10, 20]);
        assert_eq!(graph.row_arenas[node], [0, 1]);
        assert!(graph.row_overflow.is_empty());

        graph.insert_row(2, pack_pos(node), 30);
        assert_eq!(graph.row_slots[node], [MULTI_ROW, NO_ROW]);
        assert_eq!(
            graph.row_overflow.get(&pack_pos(node)).map(Vec::len),
            Some(3)
        );

        graph.remove_row(1, pack_pos(node), 20);
        assert!(graph.row_overflow.is_empty());
        assert_ne!(graph.row_slots[node][0], MULTI_ROW);
        assert_ne!(graph.row_slots[node][1], NO_ROW);

        graph.remove_row(0, pack_pos(node), 10);
        assert_eq!(graph.row_slots[node], [30, NO_ROW]);
        assert_eq!(graph.row_arenas[node], [2, UNUSED_ARENA]);

        graph.remove_row(2, pack_pos(node), 30);
        assert_eq!(graph.row_slots[node], [NO_ROW, NO_ROW]);
        assert_eq!(graph.row_arenas[node], [UNUSED_ARENA, UNUSED_ARENA]);
    }
}
