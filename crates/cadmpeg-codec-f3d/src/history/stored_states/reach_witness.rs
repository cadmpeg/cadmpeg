// SPDX-License-Identifier: Apache-2.0
//! `O(1)`-unlink witness-rooted incremental reachability engine for F3D stored-state
//! retention graphs.
//!
//! Design highlights:
//! - Indexed reciprocal edge-handle table (`out_slot[e]`, `in_slot[e]`) preserving
//!   edge multiplicity for parallel identical arcs so `remove_edge(EdgeId)` is strictly
//!   `O(1)` with zero linear neighbor scans.
//! - Per-node `witness_child_pos: u32` inside its parent's `witness_children` Vec so
//!   witness-child swap-removal is strictly `O(1)`.
//! - Virtual `SUPER_ROOT` edges for seed nodes (`selected_bodies ∪ unkeyed live_bodies`)
//!   unifying seed updates with regular edge mutations.
//! - Two-pass cut-then-rescue reachability:
//!   - Pass 1 detaches and marks entire cut witness subtrees `Suspect` **before** checking
//!     incoming replacement edges, eliminating cycle self-anchoring (`Body -> Region <-> Shell`).
//!   - Pass 2 rescues suspects strictly from live anchors outside the suspect set, expands
//!     newly added seeds and newly inserted edges from live nodes (even when the suspect set
//!     is empty), and reports `gained` and `lost` separately.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::VecDeque;
use std::hash::{BuildHasher, Hasher};

use cadmpeg_core::decode::{id_from_index, index_from_u32};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::identity_hash::FastBuildHasher;

const NONE_POS: u32 = u32::MAX;
// resource-cap: MAX_NODE_INDEX = N
const MAX_NODE_INDEX: u32 = u32::MAX - 1;
// resource-cap: MAX_EDGE_INDEX = N
const MAX_EDGE_INDEX: u32 = u32::MAX - 1;

/// Dense identifier for a node inside [`WitnessReachGraph`].
///
/// `NodeId(0)` is reserved for the internal virtual `SUPER_ROOT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NodeId(u32);

impl NodeId {
    const SUPER_ROOT: Self = Self(0);

    #[inline]
    pub(crate) fn index(self) -> usize {
        index_from_u32(self.0)
    }
}

/// Opaque handle for one directed arc inside [`WitnessReachGraph`].
///
/// Parallel arcs between the same `(src, dst)` pair receive distinct `EdgeId`s
/// so multiplicity is preserved exactly and unlinking is strictly `O(1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct EdgeId(u32);

impl EdgeId {
    #[inline]
    pub(crate) fn index(self) -> usize {
        index_from_u32(self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReachState {
    Unreachable,
    Live,
    Suspect,
}

#[derive(Clone, Copy, Debug)]
struct EdgeRecord {
    src: NodeId,
    dst: NodeId,
    out_slot: u32,
    in_slot: u32,
}

/// Instrumentation counters exported for complexity verification (`T16`, `T23`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReachCounters {
    /// Nodes visited during Pass 1 cut walks and Pass 2 rescue/expansion BFS.
    pub(crate) bfs_visits: u64,
    /// `O(1)` edge unlink operations performed (one per removed edge, zero linear scans).
    pub(crate) unlink_steps: u64,
    /// `O(1)` witness-child attach/detach/drain operations performed.
    pub(crate) witness_child_steps: u64,
    /// Incoming edges inspected on suspect nodes during Pass 2 anchor search.
    pub(crate) in_edge_scans: u64,
    /// Full-graph rebuilds (always `0` for this incremental engine).
    pub(crate) full_rebuilds: u64,
}

/// Incremental reachability delta returned by [`WitnessReachGraph::reach`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReachUpdate<'a> {
    pub(crate) gained: &'a [NodeId],
    pub(crate) lost: &'a [NodeId],
}

#[cfg(test)]
impl ReachUpdate<'_> {
    #[inline]
    pub(crate) fn is_unchanged(&self) -> bool {
        self.gained.is_empty() && self.lost.is_empty()
    }
}

/// Compact inline-first vector storing up to `4` `u32`-sized handles inline
/// with zero heap allocation, spilling to `Vec<T>` only for higher fan-out.
#[derive(Clone, Debug)]
enum SmallU32Vec<T: Copy> {
    Inline { len: u8, buf: [T; 4] },
    Many(Vec<T>),
}

impl<T: Copy> SmallU32Vec<T> {
    #[inline]
    const fn new(dummy: T) -> Self {
        Self::Inline {
            len: 0,
            buf: [dummy; 4],
        }
    }

    #[inline]
    fn as_slice(&self) -> &[T] {
        match self {
            Self::Inline { len, buf } => &buf[..usize::from(*len)],
            Self::Many(v) => v.as_slice(),
        }
    }

    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Inline { len, .. } => usize::from(*len),
            Self::Many(v) => v.len(),
        }
    }

    #[cfg(test)]
    #[inline]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn get(&self, idx: usize) -> Option<&T> {
        self.as_slice().get(idx)
    }

    #[inline]
    fn push(&mut self, val: T) {
        match self {
            Self::Inline { len, buf } => {
                let n = usize::from(*len);
                if n < 4 {
                    buf[n] = val;
                    if let Some(next) = len.checked_add(1_u8) {
                        *len = next;
                    }
                } else {
                    let mut v = Vec::with_capacity(8);
                    v.extend_from_slice(buf);
                    v.push(val);
                    *self = Self::Many(v);
                }
            }
            Self::Many(v) => v.push(val),
        }
    }

    #[inline]
    fn pop(&mut self) -> Option<T> {
        match self {
            Self::Inline { len, buf } => {
                let next = len.checked_sub(1_u8)?;
                *len = next;
                Some(buf[usize::from(next)])
            }
            Self::Many(v) => v.pop(),
        }
    }

    #[inline]
    fn swap_remove(&mut self, idx: usize) -> T {
        match self {
            Self::Inline { len, buf } => {
                let next_len = len.checked_sub(1_u8);
                assert!(next_len.is_some(), "SmallU32Vec::swap_remove on empty vec");
                let removed = buf[idx];
                if let Some(next) = next_len {
                    let last = usize::from(next);
                    buf[idx] = buf[last];
                    *len = next;
                }
                removed
            }
            Self::Many(v) => v.swap_remove(idx),
        }
    }
}

impl<T: Copy> std::ops::Index<usize> for SmallU32Vec<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: usize) -> &Self::Output {
        &self.as_slice()[index]
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct InternBucket {
    hash: u64,
    node: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct NameSpan {
    start: u32,
    len: u16,
}

/// Flat contiguous string interner avoiding per-node `Box<str>` heap allocations.
#[derive(Clone, Debug, Default)]
struct StringInterner {
    buf: Vec<u8>,
    spans: Vec<NameSpan>,
    buckets: Vec<InternBucket>,
    len: usize,
    overflow: Option<Box<FastMap<Box<str>, NodeId>>>,
}

fn bump_counter(counter: &mut u64) {
    if let Some(next) = counter.checked_add(1_u64) {
        *counter = next;
    }
}

fn intern_bucket_capacity(len: usize, additional: usize) -> Option<usize> {
    let needed_entries = len.checked_add(additional)?;
    let scaled = needed_entries.checked_mul(10_usize)?;
    scaled
        .checked_div(7_usize)
        .map(|v| v.max(64_usize))
        .and_then(usize::checked_next_power_of_two)
}

impl StringInterner {
    fn new() -> Self {
        Self {
            buf: Vec::new(),
            spans: vec![NameSpan::default()], // slot 0 = SUPER_ROOT
            buckets: Vec::new(),
            len: 0,
            overflow: None,
        }
    }

    fn reserve(&mut self, additional: usize) {
        let Some(min_buckets) = intern_bucket_capacity(self.len, additional) else {
            return;
        };
        if self.spans.try_reserve(additional).is_err() {
            return;
        }
        if let Some(extra_bytes) = additional.checked_mul(28_usize) {
            if self.buf.try_reserve(extra_bytes).is_err() {
                return;
            }
        }
        if min_buckets > self.buckets.len() {
            self.rehash_if_valid(min_buckets);
        }
    }

    #[inline]
    fn hash_bytes(bytes: &[u8]) -> u64 {
        let mut hasher = FastBuildHasher::default().build_hasher();
        hasher.write(bytes);
        hasher.finish()
    }

    #[inline]
    fn bucket_index(hash: u64, mask: usize) -> usize {
        usize::try_from(hash & u64::from(u32::MAX)).unwrap_or(0) & mask
    }

    #[cfg(test)]
    #[inline]
    fn push_anonymous(&mut self) {
        self.spans.push(NameSpan::default());
    }

    #[inline]
    fn eq_name_bytes(&self, node_raw: u32, bytes: &[u8]) -> bool {
        let span = self.spans[index_from_u32(node_raw)];
        if usize::from(span.len) != bytes.len() {
            return false;
        }
        let start = index_from_u32(span.start);
        start
            .checked_add(bytes.len())
            .and_then(|end| self.buf.get(start..end))
            == Some(bytes)
    }

    #[inline]
    fn name_matches(&self, node: NodeId, id: &str) -> bool {
        let idx = node.index();
        if node == NodeId::SUPER_ROOT || idx >= self.spans.len() {
            return false;
        }
        let span = self.spans[idx];
        if span.len != 0 {
            return self.eq_name_bytes(node.0, id.as_bytes());
        }
        if id.is_empty() {
            if self.buckets.is_empty() {
                return false;
            }
            let hash = Self::hash_bytes(&[]);
            let mask = self.buckets.len().abs_diff(1);
            let mut bidx = Self::bucket_index(hash, mask);
            loop {
                let b = self.buckets[bidx];
                if b.node == 0 {
                    return false;
                }
                if b.hash == hash && b.node == node.0 && self.spans[index_from_u32(b.node)].len == 0
                {
                    return true;
                }
                bidx = bidx.checked_add(1).map_or(0, |n| n & mask);
            }
        }
        self.overflow
            .as_deref()
            .and_then(|ov| ov.get(id))
            .is_some_and(|&mapped| mapped == node)
    }

    fn get_or_insert_with(
        &mut self,
        id: &str,
        alloc_node: impl FnOnce() -> Result<NodeId, CodecError>,
    ) -> Result<NodeId, CodecError> {
        let bytes = id.as_bytes();
        if let Some(ov) = self.overflow.as_deref() {
            if let Some(&node) = ov.get(id) {
                return Ok(node);
            }
        }
        let hash = Self::hash_bytes(bytes);
        let empty_slot = if self.buckets.is_empty() {
            None
        } else {
            let mask = self.buckets.len().checked_sub(1_usize).ok_or_else(|| {
                CodecError::malformed("an F3D interner bucket table is unexpectedly empty")
            })?;
            let mut idx = Self::bucket_index(hash, mask);
            loop {
                let b = self.buckets[idx];
                if b.node == 0 {
                    break Some(idx);
                }
                if b.hash == hash && self.eq_name_bytes(b.node, bytes) {
                    return Ok(NodeId(b.node));
                }
                idx = idx.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("an F3D interner probe index overflows usize")
                })? & mask;
            }
        };

        let node = alloc_node()?;
        let node_idx = node.index();
        if node_idx >= self.spans.len() {
            let new_len = node_idx.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("an F3D interner span table length overflows usize")
            })?;
            self.spans.resize(new_len, NameSpan::default());
        }
        let inline_span = u16::try_from(bytes.len()).ok().and_then(|len| {
            let start = u32::try_from(self.buf.len()).ok()?;
            let end = self.buf.len().checked_add(bytes.len())?;
            u32::try_from(end).ok()?;
            Some((start, len))
        });
        let Some((start, len)) = inline_span else {
            self.overflow
                .get_or_insert_with(|| Box::new(FastMap::default()))
                .insert(id.into(), node);
            return Ok(node);
        };
        self.buf.extend_from_slice(bytes);
        self.spans[node_idx] = NameSpan { start, len };

        let next_len = self
            .len
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("an F3D interner entry count overflows usize"))?;
        let has_load_headroom = next_len
            .checked_mul(10_usize)
            .zip(self.buckets.len().checked_mul(7_usize))
            .is_some_and(|(lhs, rhs)| lhs < rhs);
        match empty_slot {
            Some(idx) if has_load_headroom => {
                self.buckets[idx] = InternBucket { hash, node: node.0 };
            }
            _ => {
                let next_cap = if self.buckets.is_empty() {
                    64_usize
                } else {
                    self.buckets.len().checked_mul(2_usize).ok_or_else(|| {
                        CodecError::malformed("an F3D interner bucket capacity overflows usize")
                    })?
                };
                self.rehash(next_cap)?;
                let mask = self.buckets.len().checked_sub(1_usize).ok_or_else(|| {
                    CodecError::malformed("an F3D interner bucket table is unexpectedly empty")
                })?;
                let mut idx = Self::bucket_index(hash, mask);
                while self.buckets[idx].node != 0 {
                    idx = idx.checked_add(1_usize).ok_or_else(|| {
                        CodecError::malformed("an F3D interner probe index overflows usize")
                    })? & mask;
                }
                self.buckets[idx] = InternBucket { hash, node: node.0 };
            }
        }
        self.len = next_len;
        Ok(node)
    }

    fn rehash_if_valid(&mut self, new_cap: usize) {
        if let Some(mask) = new_cap.checked_sub(1_usize) {
            let mut next = Vec::with_capacity(new_cap);
            next.resize(new_cap, InternBucket::default());
            for b in &self.buckets {
                if b.node == 0 {
                    continue;
                }
                let mut idx = Self::bucket_index(b.hash, mask);
                while next[idx].node != 0 {
                    let Some(step) = idx.checked_add(1_usize) else {
                        return;
                    };
                    idx = step & mask;
                }
                next[idx] = *b;
            }
            self.buckets = next;
        }
    }

    fn rehash(&mut self, new_cap: usize) -> Result<(), CodecError> {
        let mask = new_cap.checked_sub(1_usize).ok_or_else(|| {
            CodecError::malformed("an F3D interner rehash capacity must be nonzero")
        })?;
        let mut next = Vec::with_capacity(new_cap);
        next.resize(new_cap, InternBucket::default());
        for b in &self.buckets {
            if b.node == 0 {
                continue;
            }
            let mut idx = Self::bucket_index(b.hash, mask);
            while next[idx].node != 0 {
                idx = idx.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("an F3D interner probe index overflows usize")
                })? & mask;
            }
            next[idx] = *b;
        }
        self.buckets = next;
        Ok(())
    }
}

/// Witness-rooted incremental reachability graph with `O(1)` edge unlinking and
/// `O(1)` witness-child maintenance.
#[derive(Clone, Debug)]
pub(crate) struct WitnessReachGraph {
    names: StringInterner,
    out_edges: Vec<SmallU32Vec<EdgeId>>,
    in_edges: Vec<SmallU32Vec<EdgeId>>,
    edges: Vec<Option<EdgeRecord>>,
    edge_generations: Vec<u32>,
    free_edges: Vec<EdgeId>,

    state: Vec<ReachState>,
    witness_parent: Vec<Option<NodeId>>,
    witness_edge: Vec<Option<EdgeId>>,
    witness_children: Vec<SmallU32Vec<NodeId>>,
    witness_child_pos: Vec<u32>,

    seed_edges: FastMap<NodeId, EdgeId>,
    last_seeds: Vec<NodeId>,

    pending_cuts: Vec<NodeId>,
    pending_adds: Vec<(EdgeId, u32)>,

    suspects: Vec<NodeId>,
    cut_stack: Vec<NodeId>,
    rescue_queue: VecDeque<NodeId>,
    gained: Vec<NodeId>,
    lost: Vec<NodeId>,

    counters: ReachCounters,
}

impl Default for WitnessReachGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl WitnessReachGraph {
    /// Creates an empty reachability graph initialized with its virtual `SUPER_ROOT`.
    pub(crate) fn new() -> Self {
        Self {
            names: StringInterner::new(),
            out_edges: vec![SmallU32Vec::new(EdgeId(0))],
            in_edges: vec![SmallU32Vec::new(EdgeId(0))],
            edges: Vec::new(),
            edge_generations: Vec::new(),
            free_edges: Vec::new(),
            state: vec![ReachState::Live],
            witness_parent: vec![None],
            witness_edge: vec![None],
            witness_children: vec![SmallU32Vec::new(NodeId::SUPER_ROOT)],
            witness_child_pos: vec![NONE_POS],
            seed_edges: FastMap::default(),
            last_seeds: Vec::new(),
            pending_cuts: Vec::new(),
            pending_adds: Vec::new(),
            suspects: Vec::new(),
            cut_stack: Vec::new(),
            rescue_queue: VecDeque::new(),
            gained: Vec::new(),
            lost: Vec::new(),
            counters: ReachCounters::default(),
        }
    }

    /// Pre-reserves node and edge storage before bulk initial seeding.
    pub(crate) fn reserve_nodes(&mut self, additional_nodes: usize) {
        self.names.reserve(additional_nodes);
        self.out_edges.reserve(additional_nodes);
        self.in_edges.reserve(additional_nodes);
        self.state.reserve(additional_nodes);
        self.witness_parent.reserve(additional_nodes);
        self.witness_edge.reserve(additional_nodes);
        self.witness_children.reserve(additional_nodes);
        self.witness_child_pos.reserve(additional_nodes);
        if let Some(edge_est) = additional_nodes.checked_mul(2) {
            self.edges.reserve(edge_est);
            self.edge_generations.reserve(edge_est);
        }
    }

    /// Current total number of allocated nodes (including `SUPER_ROOT`).
    #[inline]
    pub(crate) fn node_count(&self) -> usize {
        self.state.len()
    }

    /// Allocates an anonymous node and returns its [`NodeId`].
    #[cfg(test)]
    pub(crate) fn add_node(&mut self) -> Result<NodeId, CodecError> {
        let idx = self.state.len();
        let raw = id_from_index(idx)
            .filter(|&n| n < MAX_NODE_INDEX)
            .ok_or_else(|| CodecError::malformed("an F3D retention graph holds too many nodes"))?;
        self.names.push_anonymous();
        self.out_edges.push(SmallU32Vec::new(EdgeId(0)));
        self.in_edges.push(SmallU32Vec::new(EdgeId(0)));
        self.state.push(ReachState::Unreachable);
        self.witness_parent.push(None);
        self.witness_edge.push(None);
        self.witness_children
            .push(SmallU32Vec::new(NodeId::SUPER_ROOT));
        self.witness_child_pos.push(NONE_POS);
        Ok(NodeId(raw))
    }

    /// Interns a string identity into a [`NodeId`].
    #[inline]
    pub(crate) fn intern(&mut self, id: &str) -> Result<NodeId, CodecError> {
        let out_edges = &mut self.out_edges;
        let in_edges = &mut self.in_edges;
        let state = &mut self.state;
        let witness_parent = &mut self.witness_parent;
        let witness_edge = &mut self.witness_edge;
        let witness_children = &mut self.witness_children;
        let witness_child_pos = &mut self.witness_child_pos;
        self.names.get_or_insert_with(id, || {
            let idx = state.len();
            let raw = id_from_index(idx)
                .filter(|&n| n < MAX_NODE_INDEX)
                .ok_or_else(|| {
                    CodecError::malformed("an F3D retention graph holds too many nodes")
                })?;
            out_edges.push(SmallU32Vec::new(EdgeId(0)));
            in_edges.push(SmallU32Vec::new(EdgeId(0)));
            state.push(ReachState::Unreachable);
            witness_parent.push(None);
            witness_edge.push(None);
            witness_children.push(SmallU32Vec::new(NodeId::SUPER_ROOT));
            witness_child_pos.push(NONE_POS);
            Ok(NodeId(raw))
        })
    }

    /// Returns whether `node` was interned with the exact identity string `id`.
    #[inline]
    pub(crate) fn name_matches(&self, node: NodeId, id: &str) -> bool {
        self.names.name_matches(node, id)
    }

    /// Whether `node` is currently reachable from the active seed set.
    #[inline]
    pub(crate) fn is_reached(&self, node: NodeId) -> bool {
        node != NodeId::SUPER_ROOT && self.state.get(node.index()) == Some(&ReachState::Live)
    }

    /// Current instrumentation counters.
    #[cfg(test)]
    #[inline]
    pub(crate) const fn counters(&self) -> ReachCounters {
        self.counters
    }

    /// Resets instrumentation counters to zero.
    #[cfg(test)]
    #[inline]
    pub(crate) fn reset_counters(&mut self) {
        self.counters = ReachCounters::default();
    }

    /// Inserts a directed arc `src -> dst` in `O(1)` time, preserving multiplicity for
    /// parallel identical arcs, and returns its unique [`EdgeId`].
    pub(crate) fn add_edge(&mut self, src: NodeId, dst: NodeId) -> Result<EdgeId, CodecError> {
        let src_idx = src.index();
        let dst_idx = dst.index();
        if src_idx >= self.state.len() || dst_idx >= self.state.len() {
            return Err(CodecError::malformed(
                "an F3D retention graph edge references an unknown node",
            ));
        }

        let (edge_id, gen) = if let Some(reused) = self.free_edges.pop() {
            let idx = reused.index();
            let gen = self.edge_generations[idx]
                .checked_add(1_u32)
                .ok_or_else(|| {
                    CodecError::malformed("an F3D retention graph edge generation overflows u32")
                })?;
            self.edge_generations[idx] = gen;
            (reused, gen)
        } else {
            let idx = self.edges.len();
            let raw = id_from_index(idx)
                .filter(|&e| e < MAX_EDGE_INDEX)
                .ok_or_else(|| {
                    CodecError::malformed("an F3D retention graph holds too many edges")
                })?;
            self.edges.push(None);
            self.edge_generations.push(1);
            (EdgeId(raw), 1)
        };

        let out_slot = id_from_index(self.out_edges[src_idx].len()).ok_or_else(|| {
            CodecError::malformed("an F3D retention graph node out-degree overflows u32")
        })?;
        let in_slot = id_from_index(self.in_edges[dst_idx].len()).ok_or_else(|| {
            CodecError::malformed("an F3D retention graph node in-degree overflows u32")
        })?;

        self.out_edges[src_idx].push(edge_id);
        self.in_edges[dst_idx].push(edge_id);
        self.edges[edge_id.index()] = Some(EdgeRecord {
            src,
            dst,
            out_slot,
            in_slot,
        });

        if self.state[src_idx] == ReachState::Live && self.state[dst_idx] != ReachState::Live {
            self.pending_adds.push((edge_id, gen));
        }
        Ok(edge_id)
    }

    /// Removes the directed arc identified by `edge` in strictly `O(1)` time using its
    /// reciprocal `out_slot` and `in_slot` indices and `witness_child_pos`.
    ///
    /// Returns `false` if `edge` was already removed or out of range.
    pub(crate) fn remove_edge(&mut self, edge: EdgeId) -> bool {
        let e_idx = edge.index();
        let Some(slot) = self.edges.get_mut(e_idx) else {
            return false;
        };
        let Some(record) = slot.take() else {
            return false;
        };

        let src_idx = record.src.index();
        let dst_idx = record.dst.index();

        // O(1) swap-remove from out_edges[src] with reciprocal slot update.
        let out_pos = index_from_u32(record.out_slot);
        self.out_edges[src_idx].swap_remove(out_pos);
        if let Some(&moved_edge) = self.out_edges[src_idx].get(out_pos) {
            if let Some(moved_rec) = self.edges[moved_edge.index()].as_mut() {
                moved_rec.out_slot = record.out_slot;
            }
        }

        // O(1) swap-remove from in_edges[dst] with reciprocal slot update.
        let in_pos = index_from_u32(record.in_slot);
        self.in_edges[dst_idx].swap_remove(in_pos);
        if let Some(&moved_edge) = self.in_edges[dst_idx].get(in_pos) {
            if let Some(moved_rec) = self.edges[moved_edge.index()].as_mut() {
                moved_rec.in_slot = record.in_slot;
            }
        }

        bump_counter(&mut self.counters.unlink_steps);

        if self.witness_edge[dst_idx] == Some(edge) {
            self.detach_witness(record.dst);
            self.pending_cuts.push(record.dst);
        }

        self.free_edges.push(edge);
        true
    }

    /// Convenience helper combining `selected_bodies ∪ { b ∈ live_bodies | b ∉ keyed_bodies }`
    /// as virtual `SUPER_ROOT` seeds.
    #[cfg(test)]
    pub(crate) fn reach_bodies(
        &mut self,
        selected_bodies: &[NodeId],
        live_bodies: &[NodeId],
        keyed_bodies: &FastSet<NodeId>,
    ) -> Result<ReachUpdate<'_>, CodecError> {
        let mut seeds = Vec::with_capacity(selected_bodies.len());
        seeds.reserve(live_bodies.len());
        seeds.extend_from_slice(selected_bodies);
        for &body in live_bodies {
            if !keyed_bodies.contains(&body) {
                seeds.push(body);
            }
        }
        self.reach(&seeds)
    }

    /// Updates reachability for `seeds` and returns the exact `gained` and `lost` node sets.
    pub(crate) fn reach(&mut self, seeds: &[NodeId]) -> Result<ReachUpdate<'_>, CodecError> {
        self.sync_seed_edges(seeds)?;
        self.gained.clear();
        self.lost.clear();

        if self.pending_cuts.is_empty() && self.pending_adds.is_empty() {
            return Ok(ReachUpdate {
                gained: &self.gained,
                lost: &self.lost,
            });
        }

        // Pass 1: Cut witness subtrees in full into `Suspect` BEFORE inspecting any incoming
        // replacement edges so disconnected cycles (e.g. Body -> Region <-> Shell) cannot
        // self-anchor.
        self.suspects.clear();
        self.cut_stack.clear();
        while let Some(root) = self.pending_cuts.pop() {
            let r_idx = root.index();
            if root == NodeId::SUPER_ROOT || self.state[r_idx] != ReachState::Live {
                continue;
            }
            self.state[r_idx] = ReachState::Suspect;
            self.suspects.push(root);
            self.cut_stack.push(root);
            bump_counter(&mut self.counters.bfs_visits);

            while let Some(node) = self.cut_stack.pop() {
                let n_idx = node.index();
                while let Some(child) = self.witness_children[n_idx].pop() {
                    let c_idx = child.index();
                    self.witness_parent[c_idx] = None;
                    self.witness_edge[c_idx] = None;
                    self.witness_child_pos[c_idx] = NONE_POS;
                    bump_counter(&mut self.counters.witness_child_steps);
                    if self.state[c_idx] == ReachState::Live {
                        self.state[c_idx] = ReachState::Suspect;
                        self.suspects.push(child);
                        self.cut_stack.push(child);
                        bump_counter(&mut self.counters.bfs_visits);
                    }
                }
            }
        }

        // Pass 2a: Rescue suspects strictly from outside-suspect `Live` anchors.
        self.rescue_queue.clear();
        for idx in 0..self.suspects.len() {
            let suspect = self.suspects[idx];
            let s_idx = suspect.index();
            if self.state[s_idx] != ReachState::Suspect {
                continue;
            }
            let mut anchor: Option<(NodeId, EdgeId)> = None;
            for &edge in self.in_edges[s_idx].as_slice() {
                bump_counter(&mut self.counters.in_edge_scans);
                if let Some(rec) = self.edges[edge.index()] {
                    if self.state[rec.src.index()] == ReachState::Live {
                        anchor = Some((rec.src, edge));
                        break;
                    }
                }
            }
            if let Some((parent, edge)) = anchor {
                self.state[s_idx] = ReachState::Live;
                self.attach_witness(parent, suspect, edge)?;
                self.rescue_queue.push_back(suspect);
            }
        }

        // Pass 2b: Process newly added edges from `Live` nodes (including newly added
        // `SUPER_ROOT -> seed` edges when the suspect set is empty!).
        while let Some((edge, gen)) = self.pending_adds.pop() {
            let e_idx = edge.index();
            if self.edge_generations[e_idx] != gen {
                continue;
            }
            let Some(rec) = self.edges[e_idx] else {
                continue;
            };
            if self.state[rec.src.index()] != ReachState::Live {
                continue;
            }
            let dst_idx = rec.dst.index();
            match self.state[dst_idx] {
                ReachState::Unreachable => {
                    self.state[dst_idx] = ReachState::Live;
                    self.attach_witness(rec.src, rec.dst, edge)?;
                    self.gained.push(rec.dst);
                    self.rescue_queue.push_back(rec.dst);
                    bump_counter(&mut self.counters.bfs_visits);
                }
                ReachState::Suspect => {
                    self.state[dst_idx] = ReachState::Live;
                    self.attach_witness(rec.src, rec.dst, edge)?;
                    self.rescue_queue.push_back(rec.dst);
                }
                ReachState::Live => {}
            }
        }

        // Pass 2c: BFS propagation from all rescued suspects and newly gained nodes.
        while let Some(node) = self.rescue_queue.pop_front() {
            let n_idx = node.index();
            let out_len = self.out_edges[n_idx].len();
            for pos in 0..out_len {
                let edge = self.out_edges[n_idx][pos];
                let Some(rec) = self.edges[edge.index()] else {
                    continue;
                };
                let dst = rec.dst;
                let dst_idx = dst.index();
                match self.state[dst_idx] {
                    ReachState::Suspect => {
                        self.state[dst_idx] = ReachState::Live;
                        self.attach_witness(node, dst, edge)?;
                        self.rescue_queue.push_back(dst);
                        bump_counter(&mut self.counters.bfs_visits);
                    }
                    ReachState::Unreachable => {
                        self.state[dst_idx] = ReachState::Live;
                        self.attach_witness(node, dst, edge)?;
                        self.gained.push(dst);
                        self.rescue_queue.push_back(dst);
                        bump_counter(&mut self.counters.bfs_visits);
                    }
                    ReachState::Live => {}
                }
            }
        }

        // Pass 2d: Any suspect still unrescued becomes `Unreachable` and enters `lost`.
        for suspect in self.suspects.drain(..) {
            let s_idx = suspect.index();
            if self.state[s_idx] == ReachState::Suspect {
                self.state[s_idx] = ReachState::Unreachable;
                self.lost.push(suspect);
            }
        }

        Ok(ReachUpdate {
            gained: &self.gained,
            lost: &self.lost,
        })
    }

    fn sync_seed_edges(&mut self, seeds: &[NodeId]) -> Result<(), CodecError> {
        if self.last_seeds.as_slice() == seeds {
            return Ok(());
        }
        let mut desired: FastSet<NodeId> = FastSet::default();
        desired.reserve(seeds.len());
        for &seed in seeds {
            if seed == NodeId::SUPER_ROOT {
                continue;
            }
            if seed.index() >= self.state.len() {
                return Err(CodecError::malformed(
                    "an F3D retention graph seed references an unknown node",
                ));
            }
            desired.insert(seed);
        }

        let mut removed = Vec::new();
        for (&old_seed, &edge) in &self.seed_edges {
            if !desired.contains(&old_seed) {
                removed.push((old_seed, edge));
            }
        }
        for (old_seed, edge) in removed {
            self.seed_edges.remove(&old_seed);
            self.remove_edge(edge);
        }

        for &new_seed in &desired {
            if !self.seed_edges.contains_key(&new_seed) {
                let edge = self.add_edge(NodeId::SUPER_ROOT, new_seed)?;
                self.seed_edges.insert(new_seed, edge);
            }
        }

        self.last_seeds.clear();
        self.last_seeds.extend_from_slice(seeds);
        Ok(())
    }

    #[inline]
    fn attach_witness(
        &mut self,
        parent: NodeId,
        child: NodeId,
        edge: EdgeId,
    ) -> Result<(), CodecError> {
        let p_idx = parent.index();
        let c_idx = child.index();
        debug_assert!(self.witness_parent[c_idx].is_none());
        debug_assert!(self.witness_edge[c_idx].is_none());
        let pos = id_from_index(self.witness_children[p_idx].len()).ok_or_else(|| {
            CodecError::malformed("an F3D retention graph witness fan-out overflows u32")
        })?;
        self.witness_children[p_idx].push(child);
        self.witness_parent[c_idx] = Some(parent);
        self.witness_edge[c_idx] = Some(edge);
        self.witness_child_pos[c_idx] = pos;
        bump_counter(&mut self.counters.witness_child_steps);
        Ok(())
    }

    #[inline]
    fn detach_witness(&mut self, child: NodeId) {
        let c_idx = child.index();
        let Some(parent) = self.witness_parent[c_idx].take() else {
            return;
        };
        self.witness_edge[c_idx] = None;
        let pos = index_from_u32(self.witness_child_pos[c_idx]);
        self.witness_child_pos[c_idx] = NONE_POS;
        let children = &mut self.witness_children[parent.index()];
        children.swap_remove(pos);
        if let Some(&moved) = children.get(pos) {
            if let Some(moved_pos) = id_from_index(pos) {
                self.witness_child_pos[moved.index()] = moved_pos;
            }
        }
        bump_counter(&mut self.counters.witness_child_steps);
    }

    /// Reference full BFS from the currently active `SUPER_ROOT` seed edges (test-only oracle).
    #[cfg(test)]
    fn reference_bfs(&self) -> Vec<bool> {
        let mut seen = vec![false; self.state.len()];
        let mut stack = vec![NodeId::SUPER_ROOT];
        seen[NodeId::SUPER_ROOT.index()] = true;
        while let Some(u) = stack.pop() {
            for &e in self.out_edges[u.index()].as_slice() {
                let rec = self.edges[e.index()].expect("live edge in out_edges");
                if !seen[rec.dst.index()] {
                    seen[rec.dst.index()] = true;
                    stack.push(rec.dst);
                }
            }
        }
        seen
    }

    /// Exhaustive structural invariant check (reciprocal slots, witness tree acyclicity,
    /// witness-child positions, and zero dangling state).
    #[cfg(test)]
    pub(crate) fn assert_invariants(&self) {
        assert_eq!(self.state[NodeId::SUPER_ROOT.index()], ReachState::Live);
        assert!(self.witness_parent[NodeId::SUPER_ROOT.index()].is_none());
        assert!(self.witness_edge[NodeId::SUPER_ROOT.index()].is_none());

        // 1. Reciprocal edge-slot invariants.
        for (e_idx, slot) in self.edges.iter().enumerate() {
            let Some(rec) = slot else {
                continue;
            };
            let eid = EdgeId(u32::try_from(e_idx).unwrap());
            assert_eq!(
                self.out_edges[rec.src.index()][index_from_u32(rec.out_slot)],
                eid,
                "out_slot mismatch for edge {e_idx}"
            );
            assert_eq!(
                self.in_edges[rec.dst.index()][index_from_u32(rec.in_slot)],
                eid,
                "in_slot mismatch for edge {e_idx}"
            );
        }
        for (u_idx, outs) in self.out_edges.iter().enumerate() {
            for (pos, &eid) in outs.as_slice().iter().enumerate() {
                let rec = self.edges[eid.index()].expect("live edge in out_edges");
                assert_eq!(rec.src.index(), u_idx);
                assert_eq!(index_from_u32(rec.out_slot), pos);
            }
        }
        for (v_idx, ins) in self.in_edges.iter().enumerate() {
            for (pos, &eid) in ins.as_slice().iter().enumerate() {
                let rec = self.edges[eid.index()].expect("live edge in in_edges");
                assert_eq!(rec.dst.index(), v_idx);
                assert_eq!(index_from_u32(rec.in_slot), pos);
            }
        }

        // 2. Witness tree invariants (every live non-root node reaches SUPER_ROOT via
        //    live witness edges with exact witness_child_pos; unreachable nodes have none).
        for idx in 1..self.state.len() {
            let node = NodeId(u32::try_from(idx).unwrap());
            match self.state[idx] {
                ReachState::Live => {
                    let parent = self.witness_parent[idx].expect("live node has witness parent");
                    let edge = self.witness_edge[idx].expect("live node has witness edge");
                    let rec = self.edges[edge.index()].expect("witness edge is live");
                    assert_eq!(rec.src, parent);
                    assert_eq!(rec.dst, node);
                    let pos = index_from_u32(self.witness_child_pos[idx]);
                    assert_eq!(self.witness_children[parent.index()][pos], node);

                    // Walk up to SUPER_ROOT to prove acyclicity.
                    let mut cur = node;
                    let mut steps = 0usize;
                    while cur != NodeId::SUPER_ROOT {
                        cur = self.witness_parent[cur.index()].expect("ancestor has parent");
                        steps += 1;
                        assert!(steps <= self.state.len(), "witness cycle detected");
                    }
                }
                ReachState::Unreachable => {
                    assert!(self.witness_parent[idx].is_none());
                    assert!(self.witness_edge[idx].is_none());
                    assert_eq!(self.witness_child_pos[idx], NONE_POS);
                    assert!(self.witness_children[idx].is_empty());
                }
                ReachState::Suspect => panic!("leftover Suspect state after reach()"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnected_cycle_cut_does_not_self_anchor_while_rows_stay_decoded() {
        // T16: Body -> Region <-> Shell cycle stays in the graph after dropping the Body seed.
        let mut graph = WitnessReachGraph::new();
        let body = graph.intern("f3d:brep:body#1").unwrap();
        let region = graph.intern("f3d:brep:region#1").unwrap();
        let shell = graph.intern("f3d:brep:shell#1").unwrap();
        let face = graph.intern("f3d:brep:face#1").unwrap();

        graph.add_edge(body, region).unwrap();
        graph.add_edge(region, shell).unwrap();
        graph.add_edge(shell, region).unwrap(); // cycle: Region <-> Shell
        graph.add_edge(shell, face).unwrap();

        let first = graph.reach(&[body]).unwrap();
        let mut gained = first.gained.to_vec();
        gained.sort();
        assert_eq!(gained, vec![body, region, shell, face]);
        assert!(first.lost.is_empty());
        graph.assert_invariants();

        // Drop the Body seed while all rows & cycle edges remain decoded in the graph.
        let second = graph.reach(&[]).unwrap();
        assert!(second.gained.is_empty());
        let mut lost = second.lost.to_vec();
        lost.sort();
        assert_eq!(lost, vec![body, region, shell, face]);
        for node in [body, region, shell, face] {
            assert!(!graph.is_reached(node));
        }
        graph.assert_invariants();
    }

    #[test]
    fn shrinking_consumed_exposes_already_decoded_unretained_body_with_empty_suspects() {
        // T16: Body B2 is already decoded in the graph (unretained because it was consumed).
        // When Want.consumed shrinks (suspect set is empty!), B2 becomes newly selected and
        // its entire already-decoded component expands into `gained`.
        let mut graph = WitnessReachGraph::new();
        let b1 = graph.intern("f3d:brep:body#1").unwrap();
        let f1 = graph.intern("f3d:brep:face#1").unwrap();
        let b2 = graph.intern("f3d:brep:body#2").unwrap();
        let r2 = graph.intern("f3d:brep:region#2").unwrap();
        let s2 = graph.intern("f3d:brep:shell#2").unwrap();
        let f2 = graph.intern("f3d:brep:face#2").unwrap();

        graph.add_edge(b1, f1).unwrap();
        graph.add_edge(b2, r2).unwrap();
        graph.add_edge(r2, s2).unwrap();
        graph.add_edge(s2, f2).unwrap();

        // Initially only b1 is selected (b2 is consumed, unretained, already decoded).
        let keyed = FastSet::from_iter([b1, b2]);
        let r_init = graph.reach_bodies(&[b1], &[b1, b2], &keyed).unwrap();
        assert_eq!(r_init.gained.len(), 2);
        assert!(!graph.is_reached(b2));
        graph.assert_invariants();

        // Want.consumed shrinks -> b2 enters selected_bodies with zero cuts / empty suspect set.
        graph.reset_counters();
        let r_expand = graph.reach_bodies(&[b1, b2], &[b1, b2], &keyed).unwrap();
        assert!(r_expand.lost.is_empty());
        let mut gained = r_expand.gained.to_vec();
        gained.sort();
        assert_eq!(gained, vec![b2, r2, s2, f2]);
        assert_eq!(graph.counters().in_edge_scans, 0);
        assert_eq!(graph.counters().full_rebuilds, 0);
        for node in [b1, f1, b2, r2, s2, f2] {
            assert!(graph.is_reached(node));
        }
        graph.assert_invariants();

        // Also test unkeyed live body automatic seed inclusion: b3 not in keyed_bodies.
        let b3 = graph.intern("f3d:brep:body#3").unwrap();
        let e3 = graph.intern("f3d:brep:edge#3").unwrap();
        graph.add_edge(b3, e3).unwrap();
        let r_unkeyed = graph
            .reach_bodies(&[b1, b2], &[b1, b2, b3], &keyed)
            .unwrap();
        let mut gained3 = r_unkeyed.gained.to_vec();
        gained3.sort();
        assert_eq!(gained3, vec![b3, e3]);
        graph.assert_invariants();
    }

    #[test]
    fn parallel_duplicate_arcs_and_simultaneous_cuts_adds_preserve_reachability() {
        let mut graph = WitnessReachGraph::new();
        let a = graph.add_node().unwrap();
        let b = graph.add_node().unwrap();
        let c = graph.add_node().unwrap();
        let d = graph.add_node().unwrap();

        // Two parallel identical arcs a -> b, plus a descendant back-edge c -> b and cross-link.
        let e_ab_1 = graph.add_edge(a, b).unwrap();
        let e_ab_2 = graph.add_edge(a, b).unwrap();
        let e_bc = graph.add_edge(b, c).unwrap();
        let _e_cb = graph.add_edge(c, b).unwrap();
        let _e_cd = graph.add_edge(c, d).unwrap();

        let r0 = graph.reach(&[a]).unwrap();
        assert_eq!(r0.gained.len(), 4);
        graph.assert_invariants();

        // Removing the first parallel arc keeps b, c, d alive via e_ab_2.
        assert!(graph.remove_edge(e_ab_1));
        let r1 = graph.reach(&[a]).unwrap();
        assert!(r1.is_unchanged());
        assert!(graph.is_reached(b) && graph.is_reached(c) && graph.is_reached(d));
        graph.assert_invariants();

        // Removing the second parallel arc while simultaneously adding a cross-link a -> c
        // rescues c, b (via c -> b), and d (via c -> d).
        assert!(graph.remove_edge(e_ab_2));
        let e_ac = graph.add_edge(a, c).unwrap();
        let r2 = graph.reach(&[a]).unwrap();
        assert!(r2.is_unchanged());
        assert!(graph.is_reached(b) && graph.is_reached(c) && graph.is_reached(d));
        graph.assert_invariants();

        // Removing a -> c and b -> c disconnects {b, c, d} even though c -> b remains.
        assert!(graph.remove_edge(e_ac));
        assert!(graph.remove_edge(e_bc));
        let r3 = graph.reach(&[a]).unwrap();
        assert!(r3.gained.is_empty());
        let mut lost = r3.lost.to_vec();
        lost.sort();
        assert_eq!(lost, vec![b, c, d]);
        assert!(graph.is_reached(a));
        graph.assert_invariants();
    }

    #[test]
    fn randomized_differential_bfs_matches_reference_across_cycles_and_parallel_arcs() {
        // T16: Randomized differential test matching baseline patch.rs:3075-3125 plus
        // exact gained/lost tracking and structural invariant assertions at every step.
        let mut graph = WitnessReachGraph::new();
        let n = 48usize;
        let nodes: Vec<NodeId> = (0..n)
            .map(|i| graph.intern(&format!("n{i}")).unwrap())
            .collect();

        let mut rng: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next_u64 = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };

        let mut live_edges: Vec<EdgeId> = Vec::new();
        let mut seeds = vec![nodes[0], nodes[5]];
        let mut prev_reached = vec![false; n];

        for step in 0..400usize {
            let links = usize::try_from(next_u64() % 7).unwrap();
            let mut added_this_step = Vec::new();
            for _ in 0..links {
                let s = nodes[usize::try_from(next_u64()).unwrap() % n];
                let d = nodes[usize::try_from(next_u64()).unwrap() % n];
                let eid = graph.add_edge(s, d).unwrap();
                live_edges.push(eid);
                added_this_step.push(eid);
            }

            let unlinks = usize::try_from(next_u64() % 6).unwrap();
            for _ in 0..unlinks {
                if live_edges.is_empty() {
                    break;
                }
                let idx = usize::try_from(next_u64()).unwrap() % live_edges.len();
                let eid = live_edges.swap_remove(idx);
                assert!(graph.remove_edge(eid));
            }

            // Exercise same-step add-then-remove.
            if step % 17 == 0 && !added_this_step.is_empty() {
                let e = added_this_step[0];
                if let Some(pos) = live_edges.iter().position(|&x| x == e) {
                    live_edges.swap_remove(pos);
                    assert!(graph.remove_edge(e));
                }
            }

            // Mutate seed set periodically (including empty & overlapping seeds).
            if step % 19 == 0 {
                let count = usize::try_from(next_u64() % 4).unwrap();
                seeds = (0..count)
                    .map(|_| nodes[usize::try_from(next_u64()).unwrap() % n])
                    .collect();
            }

            let update = graph.reach(&seeds).unwrap();
            let gained_set: FastSet<NodeId> = update.gained.iter().copied().collect();
            let lost_set: FastSet<NodeId> = update.lost.iter().copied().collect();
            assert_eq!(
                gained_set.len(),
                update.gained.len(),
                "duplicate gained at step {step}"
            );
            assert_eq!(
                lost_set.len(),
                update.lost.len(),
                "duplicate lost at step {step}"
            );
            assert!(
                gained_set.is_disjoint(&lost_set),
                "node both gained and lost at step {step}"
            );

            let expected_all = graph.reference_bfs();
            for (i, &node) in nodes.iter().enumerate() {
                let expected = expected_all[node.index()];
                let actual = graph.is_reached(node);
                assert_eq!(actual, expected, "reach mismatch for n{i} at step {step}");
                assert_eq!(
                    gained_set.contains(&node),
                    !prev_reached[i] && actual,
                    "gained mismatch for n{i} at step {step}"
                );
                assert_eq!(
                    lost_set.contains(&node),
                    prev_reached[i] && !actual,
                    "lost mismatch for n{i} at step {step}"
                );
                prev_reached[i] = actual;
            }
            graph.assert_invariants();
        }
        assert_eq!(graph.counters().full_rebuilds, 0);
    }

    #[test]
    fn twenty_thousand_face_shell_late_reparenting_is_strictly_o1_unlink_and_witness() {
        // T16 / T23: Build a 20,000-face retained shell S1 and a second retained shell S2.
        // Repeatedly reparent a late-position face (index 19,999, then 19,998, ...) between
        // S1 and S2, asserting strictly O(1) unlink_steps, O(1) witness_child_steps,
        // O(1) bfs_visits, and 0 full rebuilds (zero linear scans of S1's 20,000 children!).
        const FACE_COUNT: usize = 20_000;
        const REPARENTS: usize = 64;
        let mut graph = WitnessReachGraph::new();
        let body = graph.add_node().unwrap();
        let shell_1 = graph.add_node().unwrap();
        let shell_2 = graph.add_node().unwrap();
        graph.add_edge(body, shell_1).unwrap();
        graph.add_edge(body, shell_2).unwrap();

        let mut faces = Vec::with_capacity(FACE_COUNT);
        let mut face_edges = Vec::with_capacity(FACE_COUNT);
        for _ in 0..FACE_COUNT {
            let face = graph.add_node().unwrap();
            let edge = graph.add_edge(shell_1, face).unwrap();
            faces.push(face);
            face_edges.push(edge);
        }

        let init = graph.reach(&[body]).unwrap();
        assert_eq!(init.gained.len(), FACE_COUNT + 3);
        graph.assert_invariants();

        // Repeatedly reparent late-position faces between shell_1 and shell_2.
        graph.reset_counters();
        for step in 0..REPARENTS {
            let idx = FACE_COUNT - 1 - step;
            let face = faces[idx];
            let old_edge = face_edges[idx];
            assert!(graph.remove_edge(old_edge));
            let new_edge = graph.add_edge(shell_2, face).unwrap();
            face_edges[idx] = new_edge;

            let update = graph.reach(&[body]).unwrap();
            assert!(
                update.is_unchanged(),
                "reparented face stays reached at step {step}"
            );
            assert!(graph.is_reached(face));
        }

        let c = graph.counters();
        assert_eq!(c.full_rebuilds, 0);
        // Each reparent performs exactly 1 O(1) unlink (not 20,000!).
        assert_eq!(c.unlink_steps, u64::try_from(REPARENTS).unwrap());
        // Each reparent detaches 1 witness child and re-attaches 1 witness child = 2 O(1) ops!
        assert_eq!(c.witness_child_steps, u64::try_from(REPARENTS * 2).unwrap());
        // Each reparent marks only the single reparented face suspect (1 BFS visit)!
        assert_eq!(c.bfs_visits, u64::try_from(REPARENTS).unwrap());
        // Each reparent inspects only the single incoming edge on the reparented face!
        assert_eq!(c.in_edge_scans, u64::try_from(REPARENTS).unwrap());

        graph.assert_invariants();
    }

    #[test]
    fn intern_bucket_capacity_returns_none_on_overflow_instead_of_panicking() {
        assert_eq!(intern_bucket_capacity(0, 0), Some(64));
        assert_eq!(intern_bucket_capacity(0, usize::MAX), None);
        assert_eq!(intern_bucket_capacity(10, usize::MAX - 5), None);
        assert_eq!(intern_bucket_capacity(usize::MAX / 10 + 1, 0), None);
        let mut interner = StringInterner::new();
        interner.reserve(usize::MAX);
        assert!(interner.buckets.is_empty());
    }

    #[test]
    fn add_edge_rejects_generation_overflow_instead_of_wrapping() {
        let mut graph = WitnessReachGraph::new();
        let a = graph.intern("f3d:body:a").unwrap();
        let b = graph.intern("f3d:body:b").unwrap();
        let edge = graph.add_edge(a, b).unwrap();
        assert!(graph.remove_edge(edge));
        graph.edge_generations[edge.index()] = u32::MAX;
        assert!(graph.add_edge(a, b).is_err());
    }

    #[test]
    fn name_matches_distinguishes_overflow_anonymous_and_empty_names() {
        let mut graph = WitnessReachGraph::new();
        let normal = graph.intern("f3d:body:normal").unwrap();
        let empty = graph.intern("").unwrap();
        let long_str = "x".repeat(usize::from(u16::MAX) + 1);
        let overflow = graph.intern(&long_str).unwrap();
        let anon = graph.add_node().unwrap();

        assert!(graph.name_matches(normal, "f3d:body:normal"));
        assert!(!graph.name_matches(normal, ""));
        assert!(graph.name_matches(empty, ""));
        assert!(!graph.name_matches(empty, "f3d:body:normal"));
        assert!(graph.name_matches(overflow, &long_str));
        assert!(!graph.name_matches(overflow, ""));
        assert!(!graph.name_matches(anon, ""));
        assert!(!graph.name_matches(NodeId::SUPER_ROOT, ""));
    }
}
