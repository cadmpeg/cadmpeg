// SPDX-License-Identifier: Apache-2.0
#![deny(clippy::disallowed_methods)]
//! Fusion ASM construction-history record shapes.

use cadmpeg_asm::history::StateLinks;
use cadmpeg_ir::native::bytes::NativeBytes;

use serde::{Deserialize, Serialize};
use std::sync::Arc;

use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;

/// The sine of the angle whose cosine is `1 - 1e-9`.
const SAME_AXIS_LINE_DIRECTION_SINE: f64 = 4.472_135_953_881_546e-5;
/// Millimetres between two lines that are one axis.
const SAME_AXIS_LINE_DISTANCE: f64 = 1.0e-8;

pub(crate) fn same_axis_line(left: (Point3, UnitVector3), right: (Point3, UnitVector3)) -> bool {
    parallel::lines(left, right, SAME_AXIS_LINE_DIRECTION_SINE)
        .is_some_and(|(_, distance)| distance <= SAME_AXIS_LINE_DISTANCE)
}

/// Stream-size and history-entry-count pair from an ASM history preamble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AsmPreamble {
    pub(crate) stream_size: i64,
    pub(crate) history_entry_count: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AsmHistorySerde", into = "AsmHistorySerde")]
pub(crate) struct AsmHistory {
    pub(crate) id: String,
    pub(crate) byte_offset: u64,
    pub(crate) preamble: Option<AsmPreamble>,
    /// True when historical topology binding was not attempted because its
    /// estimated retained size exceeded the session's remaining retained-byte allowance.
    pub(crate) binding_budget_exceeded: bool,
    states: Vec<AsmDeltaState>,
    pub(crate) topology_scope: AsmTopologyScope,
    pub(crate) materialized: MaterializedTopologies,
    /// Framing errors of the source records, in record order.
    pub(crate) framing_errors: Vec<String>,
    pub(crate) changes: Vec<cadmpeg_asm::history::DeltaStateView<'static>>,
    pub(crate) snapshot_edges: Vec<(u64, u64)>,
}

impl AsmHistory {
    pub(crate) fn new(
        id: String,
        byte_offset: u64,
        preamble: Option<AsmPreamble>,
        binding_budget_exceeded: bool,
        states: Vec<AsmDeltaState>,
    ) -> Self {
        Self {
            id,
            byte_offset,
            preamble,
            binding_budget_exceeded,
            states,
            topology_scope: AsmTopologyScope::Complete,
            materialized: MaterializedTopologies::default(),
            framing_errors: Vec::new(),
            changes: Vec::new(),
            snapshot_edges: Vec::new(),
        }
    }

    pub(crate) fn states(&self) -> &[AsmDeltaState] {
        &self.states
    }

    pub(crate) fn states_mut(&mut self) -> &mut Vec<AsmDeltaState> {
        self.invalidate_all_caches();
        &mut self.states
    }

    pub(crate) fn stream_size(&self) -> Option<i64> {
        self.preamble.map(|preamble| preamble.stream_size)
    }

    pub(crate) fn history_entry_count(&self) -> Option<i64> {
        self.preamble.map(|preamble| preamble.history_entry_count)
    }

    /// The errors of the history records whose framing failed, in record
    /// order, including those of records that were dropped.
    pub(crate) fn framing_errors(&self) -> impl Iterator<Item = &str> {
        self.framing_errors.iter().map(String::as_str).chain(
            self.states
                .iter()
                .flat_map(|state| &state.records)
                .filter_map(AsmHistoryRecord::framing_error),
        )
    }

    /// Drops the bulletin boards and history records of every state and
    /// keeps the framing errors of the records. The source image holds the
    /// bytes of both verbatim.
    #[cfg(test)]
    pub(crate) fn retain_state_headers(&mut self) {
        self.snapshot_edges = self.snapshot_records().collect();
        self.changes = self
            .states
            .iter()
            .map(|state| cadmpeg_asm::history::DeltaStateView {
                state_id: state.state_id,
                node_index: state.node_index,
                previous_ref: state.previous_ref,
                next_ref: state.next_ref,
                changes: state
                    .bulletin_boards
                    .iter()
                    .flat_map(|board| &board.changes)
                    .map(|change| crate::history::entity_change(change.kind))
                    .collect(),
                records: Vec::new(),
            })
            .collect();
        for state in &mut self.states {
            self.framing_errors.extend(
                state
                    .records
                    .iter()
                    .filter_map(AsmHistoryRecord::framing_error)
                    .map(str::to_owned),
            );
            state.bulletin_boards = Vec::new();
            state.records = Vec::new();
        }
    }

    #[cfg(test)]
    pub(crate) fn restore_children(&mut self, children: Vec<AsmDeltaState>) {
        self.framing_errors.clear();
        self.release_selection_inputs();
        for (state, child) in self.states.iter_mut().zip(children) {
            state.records = child.records;
            state.bulletin_boards = child.bulletin_boards;
        }
    }

    pub(crate) fn snapshot_records(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.snapshot_edges.iter().copied().chain(
            self.states
                .iter()
                .flat_map(|state| &state.records)
                .map(|record| {
                    let index = match &record.framing {
                        AsmHistoryRecordFraming::Framed { index, .. } => *index,
                        AsmHistoryRecordFraming::Opaque { .. } => 0,
                    };
                    // Non-edges also disqualify a duplicate index.
                    let revision = record
                        .revision_id
                        .filter(|_| record.name() == "edge")
                        .and_then(|id| u64::try_from(id).ok())
                        .unwrap_or_default();
                    (index, revision)
                }),
        )
    }

    pub(crate) fn release_selection_inputs(&mut self) {
        self.snapshot_edges = Vec::new();
        self.changes = Vec::new();
    }

    /// Whether the states keep no bulletin board and no history record.
    pub(crate) fn holds_state_headers_only(&self) -> bool {
        self.states
            .iter()
            .all(|state| state.bulletin_boards.is_empty() && state.records.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct AsmHistorySerde {
    id: String,
    byte_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_stream_size"
    )]
    stream_size: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_history_entry_count"
    )]
    #[serde(alias = "high_water_mark")]
    history_entry_count: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    binding_budget_exceeded: bool,
    states: Vec<AsmDeltaState>,
    #[serde(default, skip_serializing_if = "is_default")]
    topology_scope: AsmTopologyScope,
}

impl TryFrom<AsmHistorySerde> for AsmHistory {
    type Error = String;

    fn try_from(wire: AsmHistorySerde) -> Result<Self, Self::Error> {
        let preamble = match (wire.stream_size, wire.history_entry_count) {
            (Some(stream_size), Some(history_entry_count)) => Some(AsmPreamble {
                stream_size,
                history_entry_count,
            }),
            (None, None) => None,
            _ => {
                return Err(
                    "asm history stream_size and history_entry_count must be paired".into(),
                );
            }
        };
        Ok(Self {
            id: wire.id,
            byte_offset: wire.byte_offset,
            preamble,
            binding_budget_exceeded: wire.binding_budget_exceeded,
            states: wire.states,
            topology_scope: wire.topology_scope,
            materialized: MaterializedTopologies::default(),
            framing_errors: Vec::new(),
            changes: Vec::new(),
            snapshot_edges: Vec::new(),
        })
    }
}

impl From<AsmHistory> for AsmHistorySerde {
    fn from(history: AsmHistory) -> Self {
        let stream_size = history.stream_size();
        let history_entry_count = history.history_entry_count();
        Self {
            id: history.id,
            byte_offset: history.byte_offset,
            stream_size,
            history_entry_count,
            binding_budget_exceeded: history.binding_budget_exceeded,
            states: history.states,
            topology_scope: history.topology_scope,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AsmDeltaStateWire", into = "AsmDeltaStateWire")]
pub(crate) struct AsmDeltaState {
    pub(crate) id: String,
    pub(crate) parent: String,
    pub(crate) byte_offset: u64,
    pub(crate) state_id: i64,
    pub(crate) version_flag: i64,
    pub(crate) state_flag: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) previous_ref: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) next_ref: Option<i64>,
    pub(crate) node_index: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) partner_ref: Option<i64>,
    pub(crate) owner_ref: i64,
    #[serde(default)]
    pub(crate) bulletin_boards: Vec<AsmBulletinBoard>,
    #[serde(default)]
    pub(crate) records: Vec<AsmHistoryRecord>,
    /// Forward change from the state reached by `next_ref` to this state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) transition: Option<AsmHistoricalTransition>,
}

impl AsmDeltaState {
    /// The node links of the state.
    pub(crate) fn links(&self) -> StateLinks {
        StateLinks {
            node_index: self.node_index,
            previous_ref: self.previous_ref,
            next_ref: self.next_ref,
        }
    }
}

/// Whether a serialized field still holds its default.
pub(crate) fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct AsmDeltaStateWire {
    id: String,
    parent: String,
    byte_offset: u64,
    state_id: i64,
    version_flag: i64,
    state_flag: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_previous_ref"
    )]
    previous_ref: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_next_ref"
    )]
    next_ref: Option<i64>,
    node_index: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_partner_ref"
    )]
    partner_ref: Option<i64>,
    owner_ref: i64,
    #[serde(default)]
    bulletin_boards: Vec<AsmBulletinBoard>,
    #[serde(default)]
    records: Vec<AsmHistoryRecord>,
    /// Forward change from the state reached by `next_ref` to this state.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transition"
    )]
    transition: Option<AsmHistoricalTransition>,
}

impl TryFrom<AsmDeltaStateWire> for AsmDeltaState {
    type Error = String;

    fn try_from(wire: AsmDeltaStateWire) -> Result<Self, Self::Error> {
        Ok(Self {
            id: wire.id,
            parent: wire.parent,
            byte_offset: wire.byte_offset,
            state_id: wire.state_id,
            version_flag: wire.version_flag,
            state_flag: wire.state_flag,
            previous_ref: wire.previous_ref,
            next_ref: wire.next_ref,
            node_index: wire.node_index,
            partner_ref: wire.partner_ref,
            owner_ref: wire.owner_ref,
            bulletin_boards: wire.bulletin_boards,
            records: wire.records,
            transition: wire.transition,
        })
    }
}

impl From<AsmDeltaState> for AsmDeltaStateWire {
    fn from(state: AsmDeltaState) -> Self {
        Self {
            id: state.id,
            parent: state.parent,
            byte_offset: state.byte_offset,
            state_id: state.state_id,
            version_flag: state.version_flag,
            state_flag: state.state_flag,
            previous_ref: state.previous_ref,
            next_ref: state.next_ref,
            node_index: state.node_index,
            partner_ref: state.partner_ref,
            owner_ref: state.owner_ref,
            bulletin_boards: state.bulletin_boards,
            records: state.records,
            transition: state.transition,
        }
    }
}

/// Record revision occupying one stable entity slot at an ASM history state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmEntityVersion {
    pub(crate) entity_ref: i64,
    pub(crate) record_ref: i64,
}

/// Stable entity-slot membership of one re-derived historical B-rep.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalTopology {
    #[serde(skip)]
    pub(crate) face_envelopes: AsmHistoricalEnvelopeCache,
    #[serde(skip)]
    pub(crate) edge_envelopes: AsmHistoricalEnvelopeCache,
    pub(crate) bodies: PagedSlots,
    pub(crate) regions: PagedSlots,
    pub(crate) shells: PagedSlots,
    pub(crate) faces: PagedSlots,
    pub(crate) loops: PagedSlots,
    pub(crate) coedges: PagedSlots,
    pub(crate) edges: PagedSlots,
    pub(crate) vertices: PagedSlots,
    pub(crate) points: PagedSlots,
    pub(crate) surfaces: PagedSlots,
    /// Characteristic radii of analytic or constant-radius blend carriers.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) surface_radii: SharedVec<AsmHistoricalSurfaceRadius>,
    /// Exact right-circular cylinder carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) surface_cylinders: SharedVec<AsmHistoricalCylinder>,
    /// Exact plane carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) surface_planes: SharedVec<AsmHistoricalPlane>,
    /// Exact circular cone carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) surface_cones: SharedVec<AsmHistoricalCone>,
    /// Model-space axes of axis-bearing analytic surface carriers in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) surface_axes: SharedVec<AsmHistoricalSurfaceAxis>,
    pub(crate) curves: PagedSlots,
    /// Model-space axes of axis-bearing curve carriers in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) curve_axes: SharedVec<AsmHistoricalCurveAxis>,
    pub(crate) pcurves: PagedSlots,
    /// Persistent tag groups attached to face and edge revisions in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) persistent_subentity_tags: SharedVec<AsmHistoricalPersistentSubentityTag>,
    /// The last persistent design link of each body in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) body_design_links: SharedVec<AsmHistoricalBodyDesignLink>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) body_regions: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) region_shells: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) shell_faces: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) shell_wire_edges: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) shell_free_vertices: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) face_loops: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) loop_coedges: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) coedge_topology: SharedVec<AsmHistoricalCoedge>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) edge_vertices: SharedVec<AsmHistoricalEdge>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) face_surfaces: SharedVec<AsmHistoricalCarrierBinding>,
    /// Whether each face's normal agrees with its surface carrier's normal.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) face_senses: SharedVec<AsmHistoricalFaceSense>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) edge_curves: SharedVec<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) coedge_pcurves: SharedVec<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) vertex_points: SharedVec<AsmHistoricalCarrierBinding>,
    /// Model-space values of the point carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) point_positions: SharedVec<AsmHistoricalPoint>,
    /// Model-space samples of the bounded curve carriers of edges in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) edge_samples: SharedVec<AsmHistoricalEdgeSample>,
    /// Model-space carrier surfaces of faces in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub(crate) face_samples: SharedVec<AsmHistoricalFaceSample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalEnvelope {
    pub(crate) entity: i64,
    pub(crate) boundary: Vec<i64>,
    pub(crate) low: Point3,
    pub(crate) high: Point3,
}

const SORTED_UNKNOWN: u8 = 0;
const SORTED_NO: u8 = 1;
const SORTED_YES: u8 = 2;

pub(crate) trait PrimaryKey {
    fn primary_key(&self) -> i64;
}

impl PrimaryKey for AsmHistoricalCurveAxis {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.curve
    }
}

impl PrimaryKey for AsmHistoricalCylinder {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.surface
    }
}

impl PrimaryKey for AsmHistoricalPlane {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.surface
    }
}

impl PrimaryKey for AsmHistoricalPoint {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.point
    }
}

impl PrimaryKey for AsmHistoricalEdgeSample {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.edge
    }
}

impl PrimaryKey for AsmHistoricalRelation {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.owner_ref
    }
}

impl PrimaryKey for AsmHistoricalCoedge {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.coedge
    }
}

impl PrimaryKey for AsmHistoricalEdge {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.edge
    }
}

impl PrimaryKey for AsmHistoricalCarrierBinding {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.entity
    }
}

impl PrimaryKey for AsmHistoricalOptionalCarrierBinding {
    #[inline]
    fn primary_key(&self) -> i64 {
        self.entity
    }
}

pub(crate) const PAGE_TARGET: usize = 256;
pub(crate) const PAGE_MAX: usize = 512;
pub(crate) const PAGE_MIN: usize = 64;

/// Sorted slot sequence backed by persistent copy-on-write pages.
pub(crate) type PagedSlots = SharedVec<i64>;

pub(crate) fn chunk_vec_into_pages<T>(mut data: Vec<T>) -> Vec<Arc<Vec<T>>> {
    if data.is_empty() {
        return Vec::new();
    }
    if data.len() <= PAGE_MAX {
        return vec![Arc::new(data)];
    }
    let chunks = data.len().div_ceil(PAGE_TARGET);
    let mut pages = Vec::new();
    drop(pages.try_reserve(chunks));
    let mut remaining_chunks = chunks;
    while remaining_chunks > 1 {
        let size = data.len() / remaining_chunks;
        let at = data.len() - size;
        pages.push(Arc::new(data.split_off(at)));
        remaining_chunks -= 1;
    }
    if !data.is_empty() {
        pages.push(Arc::new(data));
    }
    pages.reverse();
    pages
}

fn rebuild_page_prefix<T>(pages: &[Arc<Vec<T>>]) -> (Vec<usize>, usize) {
    if pages.is_empty() {
        return (Vec::new(), 0);
    }
    let mut prefix = Vec::new();
    drop(prefix.try_reserve(pages.len() + 1));
    let mut total = 0usize;
    prefix.push(0);
    for page in pages {
        total += page.len();
        prefix.push(total);
    }
    (prefix, total)
}

struct SharedVecInner<T> {
    /// Non-empty contiguous pages. Empty sequence has `pages.is_empty() && len == 0`.
    pages: Vec<Arc<Vec<T>>>,
    /// Prefix sum of page lengths (`prefix[0] == 0`, `prefix[pages.len()] == len`)
    /// when non-empty.
    prefix: Vec<usize>,
    len: usize,
    sorted: std::sync::atomic::AtomicU8,
}

impl<T> Clone for SharedVecInner<T> {
    fn clone(&self) -> Self {
        Self {
            pages: self.pages.clone(),
            prefix: self.prefix.clone(),
            len: self.len,
            sorted: std::sync::atomic::AtomicU8::new(
                self.sorted.load(std::sync::atomic::Ordering::Relaxed),
            ),
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for SharedVecInner<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.pages.iter().flat_map(|page| page.iter()))
            .finish()
    }
}

/// Persistent block-chunked copy-on-write list shared across historical snapshots.
#[derive(Debug)]
pub(crate) struct SharedVec<T>(std::sync::Arc<SharedVecInner<T>>);

/// Iterator over elements of a [`SharedVec`].
pub(crate) struct SharedVecIter<'a, T> {
    pages: std::slice::Iter<'a, Arc<Vec<T>>>,
    front: std::slice::Iter<'a, T>,
    back: std::slice::Iter<'a, T>,
    remaining: usize,
}

impl<T> Clone for SharedVecIter<'_, T> {
    fn clone(&self) -> Self {
        Self {
            pages: self.pages.clone(),
            front: self.front.clone(),
            back: self.back.clone(),
            remaining: self.remaining,
        }
    }
}

impl<'a, T> Iterator for SharedVecIter<'a, T> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.front.next() {
                self.remaining -= 1;
                return Some(item);
            }
            if let Some(page) = self.pages.next() {
                self.front = page.iter();
            } else {
                let item = self.back.next()?;
                self.remaining -= 1;
                return Some(item);
            }
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<T> DoubleEndedIterator for SharedVecIter<'_, T> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.back.next_back() {
                self.remaining -= 1;
                return Some(item);
            }
            if let Some(page) = self.pages.next_back() {
                self.back = page.iter();
            } else {
                let item = self.front.next_back()?;
                self.remaining -= 1;
                return Some(item);
            }
        }
    }
}

impl<T> ExactSizeIterator for SharedVecIter<'_, T> {
    #[inline]
    fn len(&self) -> usize {
        self.remaining
    }
}

impl<T> std::iter::FusedIterator for SharedVecIter<'_, T> {}

impl<T> SharedVec<T> {
    #[inline]
    fn empty() -> Self {
        Self(std::sync::Arc::new(SharedVecInner {
            pages: Vec::new(),
            prefix: Vec::new(),
            len: 0,
            sorted: std::sync::atomic::AtomicU8::new(SORTED_YES),
        }))
    }

    #[inline]
    fn from_pages_inner(pages: Vec<Arc<Vec<T>>>, sorted: u8) -> Self {
        let (prefix, len) = rebuild_page_prefix(&pages);
        let sorted = if len == 0 { SORTED_YES } else { sorted };
        Self(std::sync::Arc::new(SharedVecInner {
            pages,
            prefix,
            len,
            sorted: std::sync::atomic::AtomicU8::new(sorted),
        }))
    }

    #[inline]
    fn new_inner(data: Vec<T>) -> Self {
        if data.is_empty() {
            return Self::empty();
        }
        Self::from_pages_inner(chunk_vec_into_pages(data), SORTED_UNKNOWN)
    }
}

impl<T> Clone for SharedVec<T> {
    #[inline]
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<T> Default for SharedVec<T> {
    #[inline]
    fn default() -> Self {
        Self::empty()
    }
}

impl<T: PartialEq> PartialEq for SharedVec<T> {
    fn eq(&self, other: &Self) -> bool {
        if std::sync::Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        if self.0.len != other.0.len {
            return false;
        }
        if self.0.len == 0 {
            return true;
        }
        if self.0.pages.len() == other.0.pages.len()
            && self.0.prefix.iter().eq(other.0.prefix.iter())
        {
            return self
                .0
                .pages
                .iter()
                .zip(&other.0.pages)
                .all(|(a, b)| std::sync::Arc::ptr_eq(a, b) || a.as_slice() == b.as_slice());
        }
        self.iter().eq(other.iter())
    }
}

impl<T: Eq> Eq for SharedVec<T> {}

impl<T: PartialEq> PartialEq<Vec<T>> for SharedVec<T> {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.0.len == other.len() && self.iter().eq(other.iter())
    }
}

impl<T: PartialEq> PartialEq<SharedVec<T>> for Vec<T> {
    fn eq(&self, other: &SharedVec<T>) -> bool {
        self.len() == other.0.len && self.iter().eq(other.iter())
    }
}

impl<T: PartialEq> PartialEq<[T]> for SharedVec<T> {
    fn eq(&self, other: &[T]) -> bool {
        self.0.len == other.len() && self.iter().eq(other.iter())
    }
}

impl<T: PartialEq> PartialEq<SharedVec<T>> for [T] {
    fn eq(&self, other: &SharedVec<T>) -> bool {
        self.len() == other.0.len && self.iter().eq(other.iter())
    }
}

impl<T: PartialEq, const N: usize> PartialEq<[T; N]> for SharedVec<T> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.len() == N && self.iter().eq(other.iter())
    }
}

impl<T: PartialEq> PartialEq<&[T]> for SharedVec<T> {
    fn eq(&self, other: &&[T]) -> bool {
        self.0.len == other.len() && self.iter().eq(other.iter())
    }
}

impl<T> SharedVec<T> {
    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.0.len
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    #[inline]
    pub(crate) fn is_unique(&self) -> bool {
        std::sync::Arc::strong_count(&self.0) == 1
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn arc_ptr_eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn as_ptr(&self) -> *const T {
        self.0
            .pages
            .first()
            .map_or(std::ptr::null(), |p| p.as_ptr())
    }

    #[inline]
    pub(crate) fn pages(&self) -> &[Arc<Vec<T>>] {
        &self.0.pages
    }

    #[inline]
    pub(crate) fn page_prefix(&self) -> &[usize] {
        &self.0.prefix
    }

    #[inline]
    pub(crate) fn first(&self) -> Option<&T> {
        self.0.pages.first()?.first()
    }

    #[inline]
    pub(crate) fn get(&self, index: usize) -> Option<&T> {
        if index >= self.0.len {
            return None;
        }
        let pages = &self.0.pages;
        if pages.len() == 1 {
            return pages[0].get(index);
        }
        let page_idx = self.0.prefix.partition_point(|&end| end <= index) - 1;
        pages[page_idx].get(index - self.0.prefix[page_idx])
    }

    #[inline]
    pub(crate) fn iter(&self) -> SharedVecIter<'_, T> {
        SharedVecIter {
            pages: self.0.pages.iter(),
            front: [].iter(),
            back: [].iter(),
            remaining: self.0.len,
        }
    }

    #[inline]
    pub(crate) fn contains(&self, value: &T) -> bool
    where
        T: PartialEq,
    {
        self.iter().any(|item| item == value)
    }

    #[inline]
    pub(crate) fn is_sorted_by_key<K: Ord>(&self, mut key: impl FnMut(&T) -> K) -> bool {
        let mut previous: Option<K> = None;
        for page in &self.0.pages {
            for item in page.iter() {
                let current = key(item);
                if previous.as_ref().is_some_and(|prev| *prev > current) {
                    return false;
                }
                previous = Some(current);
            }
        }
        true
    }

    #[inline]
    pub(crate) fn partition_point(&self, mut pred: impl FnMut(&T) -> bool) -> usize {
        let pages = &self.0.pages;
        if pages.is_empty() {
            return 0;
        }
        if pages.len() == 1 {
            return pages[0].partition_point(pred);
        }
        let page_idx = pages.partition_point(|page| page.last().is_some_and(&mut pred));
        if page_idx == pages.len() {
            return self.0.len;
        }
        self.0.prefix[page_idx] + pages[page_idx].partition_point(pred)
    }

    #[inline]
    pub(crate) fn binary_search(&self, target: &T) -> Result<usize, usize>
    where
        T: Ord,
    {
        let pages = &self.0.pages;
        if pages.is_empty() {
            return Err(0);
        }
        if pages.len() == 1 {
            return pages[0].binary_search(target);
        }
        let page_idx = pages.partition_point(|page| page.last().is_some_and(|last| last < target));
        if page_idx == pages.len() {
            return Err(self.0.len);
        }
        let base = self.0.prefix[page_idx];
        match pages[page_idx].binary_search(target) {
            Ok(offset) => Ok(base + offset),
            Err(offset) => Err(base + offset),
        }
    }

    #[inline]
    pub(crate) fn binary_search_by_key<K: Ord>(
        &self,
        key: &K,
        mut f: impl FnMut(&T) -> K,
    ) -> Result<usize, usize> {
        let pages = &self.0.pages;
        if pages.is_empty() {
            return Err(0);
        }
        if pages.len() == 1 {
            return pages[0].binary_search_by_key(key, f);
        }
        let page_idx = pages.partition_point(|page| page.last().is_some_and(|last| f(last) < *key));
        if page_idx == pages.len() {
            return Err(self.0.len);
        }
        let base = self.0.prefix[page_idx];
        match pages[page_idx].binary_search_by_key(key, f) {
            Ok(offset) => Ok(base + offset),
            Err(offset) => Err(base + offset),
        }
    }

    /// Take ownership of the page vector when uniquely owned, or clone the
    /// outer `Vec<Arc<Vec<T>>>` (cheap refcount bumps, zero element copies).
    #[inline]
    pub(crate) fn take_pages_for_edit(&mut self) -> Vec<Arc<Vec<T>>> {
        if let Some(inner) = std::sync::Arc::get_mut(&mut self.0) {
            inner.len = 0;
            inner.prefix.clear();
            inner
                .sorted
                .store(SORTED_UNKNOWN, std::sync::atomic::Ordering::Relaxed);
            std::mem::take(&mut inner.pages)
        } else {
            self.0.pages.clone()
        }
    }

    /// Commit updated non-empty pages back into `self`, reusing the outer
    /// allocation when uniquely owned.
    #[inline]
    pub(crate) fn commit_pages(&mut self, pages: Vec<Arc<Vec<T>>>) {
        let (prefix, len) = rebuild_page_prefix(&pages);
        let sorted = if len == 0 { SORTED_YES } else { SORTED_UNKNOWN };
        if let Some(inner) = std::sync::Arc::get_mut(&mut self.0) {
            inner.pages = pages;
            inner.prefix = prefix;
            inner.len = len;
            inner
                .sorted
                .store(sorted, std::sync::atomic::Ordering::Relaxed);
        } else {
            self.0 = std::sync::Arc::new(SharedVecInner {
                pages,
                prefix,
                len,
                sorted: std::sync::atomic::AtomicU8::new(sorted),
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn last_mut(&mut self) -> Option<&mut T>
    where
        T: Clone,
    {
        if self.0.len == 0 {
            return None;
        }
        let inner = std::sync::Arc::make_mut(&mut self.0);
        inner
            .sorted
            .store(SORTED_UNKNOWN, std::sync::atomic::Ordering::Relaxed);
        inner
            .pages
            .last_mut()
            .and_then(|page| std::sync::Arc::make_mut(page).last_mut())
    }

    #[cfg(test)]
    pub(crate) fn truncate(&mut self, len: usize)
    where
        T: Clone,
    {
        if len >= self.0.len {
            return;
        }
        let mut data = self.to_vec();
        data.truncate(len);
        self.commit_pages(chunk_vec_into_pages(data));
    }

    #[cfg(test)]
    pub(crate) fn dedup(&mut self)
    where
        T: PartialEq + Clone,
    {
        let mut data = self.to_vec();
        data.dedup();
        self.commit_pages(chunk_vec_into_pages(data));
    }

    #[cfg(test)]
    pub(crate) fn append(&mut self, other: &mut Self)
    where
        T: Clone,
    {
        if other.is_empty() {
            return;
        }
        let mut data = self.to_vec();
        data.extend(other.iter().cloned());
        other.clear();
        self.commit_pages(chunk_vec_into_pages(data));
    }

    #[cfg(test)]
    pub(crate) fn sort_unstable_by_key<K: Ord>(&mut self, f: impl FnMut(&T) -> K)
    where
        T: Clone,
    {
        if self.0.len <= 1 {
            return;
        }
        let mut data = self.to_vec();
        data.sort_unstable_by_key(f);
        self.commit_pages(chunk_vec_into_pages(data));
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn clear(&mut self) {
        *self = Self::empty();
    }

    #[inline]
    pub(crate) fn push(&mut self, value: T)
    where
        T: Clone,
    {
        if self.0.len == 0 {
            self.commit_pages(vec![Arc::new(vec![value])]);
            return;
        }
        let mut pages = self.take_pages_for_edit();
        if let Some(last) = pages.last_mut() {
            if last.len() < PAGE_MAX {
                std::sync::Arc::make_mut(last).push(value);
            } else {
                pages.push(Arc::new(vec![value]));
            }
        } else {
            pages.push(Arc::new(vec![value]));
        }
        self.commit_pages(pages);
    }

    pub(crate) fn extend_from_slice(&mut self, rows: &[T])
    where
        T: Clone,
    {
        if rows.is_empty() {
            return;
        }
        let mut pages = self.take_pages_for_edit();
        let mut rest = rows;
        if let Some(last) = pages.last_mut() {
            if last.len() < PAGE_TARGET {
                let room = PAGE_TARGET - last.len();
                let take = room.min(rest.len());
                std::sync::Arc::make_mut(last).extend_from_slice(&rest[..take]);
                rest = &rest[take..];
            }
        }
        while !rest.is_empty() {
            let take = PAGE_TARGET.min(rest.len());
            pages.push(Arc::new(rest[..take].to_vec()));
            rest = &rest[take..];
        }
        self.commit_pages(pages);
    }

    pub(crate) fn extend(&mut self, iter: impl IntoIterator<Item = T>)
    where
        T: Clone,
    {
        let mut pages = self.take_pages_for_edit();
        let mut changed = false;
        let mut current = Vec::new();
        for item in iter {
            changed = true;
            if let Some(last) = pages.last_mut() {
                if current.is_empty() && last.len() < PAGE_TARGET {
                    std::sync::Arc::make_mut(last).push(item);
                    continue;
                }
            }
            current.push(item);
            if current.len() == PAGE_TARGET {
                pages.push(Arc::new(std::mem::take(&mut current)));
            }
        }
        if !current.is_empty() {
            pages.push(Arc::new(current));
        }
        if changed || self.0.len == 0 {
            self.commit_pages(pages);
        }
    }

    #[cfg(test)]
    pub(crate) fn insert(&mut self, index: usize, value: T)
    where
        T: Clone,
    {
        let mut data = self.to_vec();
        data.insert(index, value);
        self.commit_pages(chunk_vec_into_pages(data));
    }

    #[cfg(test)]
    pub(crate) fn remove(&mut self, index: usize) -> T
    where
        T: Clone,
    {
        let mut data = self.to_vec();
        let removed = data.remove(index);
        self.commit_pages(chunk_vec_into_pages(data));
        removed
    }

    #[cfg(test)]
    pub(crate) fn pop(&mut self) -> Option<T>
    where
        T: Clone,
    {
        if self.0.len == 0 {
            return None;
        }
        let mut pages = self.take_pages_for_edit();
        let value = pages
            .last_mut()
            .and_then(|page| std::sync::Arc::make_mut(page).pop());
        if pages.last().is_some_and(|page| page.is_empty()) {
            pages.pop();
        }
        self.commit_pages(pages);
        value
    }

    #[cfg(test)]
    pub(crate) fn retain(&mut self, mut f: impl FnMut(&T) -> bool)
    where
        T: Clone,
    {
        if self.0.len == 0 {
            return;
        }
        let mut data = self.to_vec();
        let old_len = data.len();
        data.retain(|item| f(item));
        if data.len() != old_len {
            self.commit_pages(chunk_vec_into_pages(data));
        }
    }

    #[cfg(test)]
    pub(crate) fn iter_mut(&mut self) -> SharedVecIterMut<'_, T>
    where
        T: Clone,
    {
        let inner = std::sync::Arc::make_mut(&mut self.0);
        inner
            .sorted
            .store(SORTED_UNKNOWN, std::sync::atomic::Ordering::Relaxed);
        SharedVecIterMut {
            pages: inner.pages.iter_mut(),
            front: [].iter_mut(),
        }
    }

    #[cfg(test)]
    pub(crate) fn reverse(&mut self)
    where
        T: Clone,
    {
        let mut data = self.to_vec();
        data.reverse();
        self.commit_pages(chunk_vec_into_pages(data));
    }

    #[inline]
    pub(crate) fn to_vec(&self) -> Vec<T>
    where
        T: Clone,
    {
        let mut out = Vec::new();
        drop(out.try_reserve(self.0.len));
        for page in &self.0.pages {
            out.extend_from_slice(page);
        }
        out
    }

    pub(crate) fn sort_unstable(&mut self)
    where
        T: Ord + Clone,
    {
        if self.0.len <= 1 {
            return;
        }
        let mut data = self.to_vec();
        data.sort_unstable();
        self.commit_pages(chunk_vec_into_pages(data));
    }

    pub(crate) fn sort_by_key<K: Ord>(&mut self, f: impl FnMut(&T) -> K)
    where
        T: Clone,
    {
        if self.0.len <= 1 {
            return;
        }
        let mut data = self.to_vec();
        data.sort_by_key(f);
        self.commit_pages(chunk_vec_into_pages(data));
    }

    /// Holds the rows alone when the sequence is a single page, avoiding
    /// whole-table flattening on multi-page sequences.
    pub(crate) fn reserve_total(&mut self, total: usize) {
        if total > PAGE_MAX || self.0.pages.len() > 1 {
            return;
        }
        if let Some(inner) = std::sync::Arc::get_mut(&mut self.0) {
            if let Some(page) = inner.pages.first_mut() {
                if let Some(vec) = std::sync::Arc::get_mut(page) {
                    let missing = total.max(vec.len()) - vec.len();
                    drop(vec.try_reserve(missing));
                }
            }
        }
    }
}

impl SharedVec<i64> {
    #[inline]
    pub(crate) fn has_adjacent_equal(&self) -> bool {
        let mut prev: Option<i64> = None;
        for page in &self.0.pages {
            for &value in page.iter() {
                if prev == Some(value) {
                    return true;
                }
                prev = Some(value);
            }
        }
        false
    }

    #[inline]
    pub(crate) fn is_strictly_sorted(&self) -> bool {
        let mut prev: Option<i64> = None;
        for page in &self.0.pages {
            for &value in page.iter() {
                if prev.is_some_and(|p| p >= value) {
                    return false;
                }
                prev = Some(value);
            }
        }
        true
    }

    #[inline]
    pub(crate) fn has_descending_adjacent(&self) -> bool {
        let mut prev: Option<i64> = None;
        for page in &self.0.pages {
            for &value in page.iter() {
                if prev.is_some_and(|p| p > value) {
                    return true;
                }
                prev = Some(value);
            }
        }
        false
    }
}

impl<T: PrimaryKey> SharedVec<T> {
    #[inline]
    pub(crate) fn is_sorted_by_primary_key(&self) -> bool {
        match self.0.sorted.load(std::sync::atomic::Ordering::Relaxed) {
            SORTED_YES => true,
            SORTED_NO => false,
            _ => {
                let sorted = self.is_sorted_by_key(PrimaryKey::primary_key);
                self.0.sorted.store(
                    if sorted { SORTED_YES } else { SORTED_NO },
                    std::sync::atomic::Ordering::Relaxed,
                );
                sorted
            }
        }
    }
}

impl PrimaryKey for i64 {
    #[inline]
    fn primary_key(&self) -> i64 {
        *self
    }
}

impl<T> std::ops::Index<usize> for SharedVec<T> {
    type Output = T;

    #[inline]
    fn index(&self, index: usize) -> &Self::Output {
        assert!(index < self.0.len, "SharedVec index out of bounds");
        let pages = &self.0.pages;
        let page_idx = if pages.len() == 1 {
            0
        } else {
            self.0.prefix.partition_point(|&end| end <= index) - 1
        };
        &pages[page_idx][index - self.0.prefix[page_idx]]
    }
}

impl<T: Clone> std::ops::IndexMut<usize> for SharedVec<T> {
    #[inline]
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        let inner = std::sync::Arc::make_mut(&mut self.0);
        assert!(index < inner.len, "SharedVec index out of bounds");
        inner
            .sorted
            .store(SORTED_UNKNOWN, std::sync::atomic::Ordering::Relaxed);
        let page_idx = if inner.pages.len() == 1 {
            0
        } else {
            inner.prefix.partition_point(|&end| end <= index) - 1
        };
        let offset = index - inner.prefix[page_idx];
        &mut std::sync::Arc::make_mut(&mut inner.pages[page_idx])[offset]
    }
}

impl<T> From<Vec<T>> for SharedVec<T> {
    #[inline]
    fn from(rows: Vec<T>) -> Self {
        Self::new_inner(rows)
    }
}

impl<T: Clone> IntoIterator for SharedVec<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        let inner = std::sync::Arc::unwrap_or_clone(self.0);
        let mut out = Vec::new();
        drop(out.try_reserve(inner.len));
        for page in inner.pages {
            match std::sync::Arc::try_unwrap(page) {
                Ok(mut vec) => out.append(&mut vec),
                Err(shared) => out.extend_from_slice(&shared),
            }
        }
        out.into_iter()
    }
}

#[cfg(test)]
pub(crate) struct SharedVecIterMut<'a, T: Clone> {
    pages: std::slice::IterMut<'a, Arc<Vec<T>>>,
    front: std::slice::IterMut<'a, T>,
}

#[cfg(test)]
impl<'a, T: Clone> Iterator for SharedVecIterMut<'a, T> {
    type Item = &'a mut T;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.front.next() {
                return Some(item);
            }
            let page = self.pages.next()?;
            self.front = std::sync::Arc::make_mut(page).iter_mut();
        }
    }
}

#[cfg(test)]
impl<'a, T: Clone> IntoIterator for &'a mut SharedVec<T> {
    type Item = &'a mut T;
    type IntoIter = SharedVecIterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<T: Clone> Extend<T> for SharedVec<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        SharedVec::extend(self, iter);
    }
}

impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = SharedVecIter<'a, T>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T> FromIterator<T> for SharedVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(rows: I) -> Self {
        let mut pages = Vec::new();
        let mut current = Vec::new();
        for item in rows {
            current.push(item);
            if current.len() == PAGE_TARGET {
                pages.push(Arc::new(std::mem::take(&mut current)));
            }
        }
        if !current.is_empty() {
            pages.push(Arc::new(current));
        }
        Self::from_pages_inner(pages, SORTED_UNKNOWN)
    }
}

impl<T: Serialize> Serialize for SharedVec<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for SharedVec<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<T>::deserialize(deserializer).map(Self::new_inner)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct AsmHistoricalEnvelopeCache<T = SharedVec<AsmHistoricalEnvelope>>(T);

impl<T> PartialEq for AsmHistoricalEnvelopeCache<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T> std::ops::Deref for AsmHistoricalEnvelopeCache<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> std::ops::DerefMut for AsmHistoricalEnvelopeCache<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl From<Vec<AsmHistoricalEnvelope>> for AsmHistoricalEnvelopeCache {
    fn from(rows: Vec<AsmHistoricalEnvelope>) -> Self {
        Self(rows.into())
    }
}

impl<T> From<T> for AsmHistoricalEnvelopeCache<T>
where
    T: AsmHistoricalEnvelopeDeltaMarker,
{
    fn from(rows: T) -> Self {
        Self(rows)
    }
}

pub(crate) trait AsmHistoricalEnvelopeDeltaMarker {}
impl AsmHistoricalEnvelopeDeltaMarker for AsmHistoricalRowDelta<AsmHistoricalEnvelope> {}

impl<T: IntoIterator> IntoIterator for AsmHistoricalEnvelopeCache<T> {
    type Item = T::Item;
    type IntoIter = T::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl FromIterator<AsmHistoricalEnvelope> for AsmHistoricalEnvelopeCache {
    fn from_iter<T: IntoIterator<Item = AsmHistoricalEnvelope>>(rows: T) -> Self {
        Self(rows.into_iter().collect())
    }
}

impl AsmHistoricalRow for AsmHistoricalEnvelope {
    fn key(&self) -> i64 {
        self.entity
    }
}

/// Shared immutable text payload backed by `Arc<str>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SharedStr(Arc<str>);

impl SharedStr {
    #[inline]
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for SharedStr {
    fn default() -> Self {
        Self(Arc::from(""))
    }
}

impl std::ops::Deref for SharedStr {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for SharedStr {
    #[inline]
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for SharedStr {
    #[inline]
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SharedStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for SharedStr {
    #[inline]
    fn from(value: &str) -> Self {
        Self(Arc::from(value))
    }
}

impl From<String> for SharedStr {
    #[inline]
    fn from(value: String) -> Self {
        Self(Arc::from(value))
    }
}

impl From<Arc<str>> for SharedStr {
    #[inline]
    fn from(value: Arc<str>) -> Self {
        Self(value)
    }
}

impl PartialEq<str> for SharedStr {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for SharedStr {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl PartialEq<String> for SharedStr {
    #[inline]
    fn eq(&self, other: &String) -> bool {
        &*self.0 == other.as_str()
    }
}

impl Serialize for SharedStr {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SharedStr {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

mod arc_i64_slice_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub(super) fn serialize<S: Serializer>(
        value: &Arc<[i64]>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        value.as_ref().serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Arc<[i64]>, D::Error> {
        Vec::<i64>::deserialize(deserializer).map(Arc::from)
    }
}

/// One persistent tag group attached to a historical face or edge revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalPersistentSubentityTag {
    pub(crate) entity_kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind,
    pub(crate) entity_ref: i64,
    pub(crate) selector: i64,
    pub(crate) token: SharedStr,
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) token_integer: u32,
    /// The word after the Design references, which separates groups with one
    /// token and the same references. Envelope version 2 stores none.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) discriminator: u32,
    #[serde(with = "arc_i64_slice_serde")]
    pub(crate) design_references: Arc<[i64]>,
    pub(crate) ordinal: u32,
}

/// The last persistent design link attached to one historical body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalBodyDesignLink {
    pub(crate) body: i64,
    pub(crate) design_id: String,
    pub(crate) design_reference: i64,
    /// The group of the link states a length other than that of its Design id.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) length_assumed: bool,
}

/// Stable axis-bearing curve carrier value in one historical B-rep state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalCurveAxis {
    pub(crate) curve: i64,
    pub(crate) origin: Point3,
    pub(crate) direction: Vector3,
}

/// Stable axis line of one cylinder, cone, or torus carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalSurfaceAxis {
    pub(crate) surface: i64,
    pub(crate) origin: Point3,
    pub(crate) direction: Vector3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalSurfaceRadius {
    pub(crate) surface: i64,
    pub(crate) radius: f64,
}

/// Stable geometry of one right-circular cylinder carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalCylinder {
    pub(crate) surface: i64,
    pub(crate) origin: Point3,
    pub(crate) axis: Vector3,
    pub(crate) radius: f64,
}

impl AsmHistoricalCylinder {
    /// The axis line, or `None` where the stored axis has no length.
    pub(crate) fn axis_line(&self) -> Option<(Point3, UnitVector3)> {
        Some((self.origin, UnitVector3::normalized(self.axis)?))
    }
}

/// Stable geometry of one circular cone carrier with a nonzero half angle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalCone {
    pub(crate) surface: i64,
    /// The apex, which a motion of the surface carries with it.
    pub(crate) apex: Point3,
    /// The unit axis along which the signed half angle opens the cone.
    pub(crate) axis: Vector3,
    /// The signed half angle in radians.
    pub(crate) half_angle: f64,
}

/// Stable geometry of one plane carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalPlane {
    pub(crate) surface: i64,
    pub(crate) origin: Point3,
    pub(crate) normal: Vector3,
}

impl AsmHistoricalPlane {
    /// The point and the normal, or `None` where the stored normal has no
    /// length.
    pub(crate) fn point_normal(&self) -> Option<(Point3, UnitVector3)> {
        Some((self.origin, UnitVector3::normalized(self.normal)?))
    }
}

/// Stable point-carrier value in one historical B-rep state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalPoint {
    pub(crate) point: i64,
    pub(crate) position: Point3,
}

/// Out-of-line interval box and carrier curve for a historical edge sample.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AsmHistoricalEdgeSampleExtra {
    pub(crate) bounds: Option<[Point3; 2]>,
    pub(crate) carrier: Option<HistoricalEdgeCarrier>,
}

/// Carrier midpoint, unit tangent, box of evaluated interval samples, and the
/// carrier curve with the edge's interval on it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AsmHistoricalEdgeSample {
    pub(crate) edge: i64,
    pub(crate) interior: Point3,
    pub(crate) tangent: Option<Vector3>,
    extra: Option<Box<AsmHistoricalEdgeSampleExtra>>,
}

impl AsmHistoricalEdgeSample {
    /// Builds a historical edge sample, storing optional bounds and carrier out of line.
    pub(crate) fn new(
        edge: i64,
        interior: Point3,
        tangent: Option<Vector3>,
        bounds: Option<[Point3; 2]>,
        carrier: Option<HistoricalEdgeCarrier>,
    ) -> Self {
        let extra = if bounds.is_some() || carrier.is_some() {
            Some(Box::new(AsmHistoricalEdgeSampleExtra { bounds, carrier }))
        } else {
            None
        };
        Self {
            edge,
            interior,
            tangent,
            extra,
        }
    }

    /// Builds a compact historical edge sample without bounds or carrier.
    pub(crate) fn compact(edge: i64, interior: Point3, tangent: Option<Vector3>) -> Self {
        Self {
            edge,
            interior,
            tangent,
            extra: None,
        }
    }

    /// Optional interval sample box.
    #[cfg(test)]
    #[inline]
    pub(crate) fn bounds(&self) -> Option<&[Point3; 2]> {
        self.extra.as_ref().and_then(|extra| extra.bounds.as_ref())
    }

    /// Optional carrier curve and parameter interval.
    #[cfg(test)]
    #[inline]
    pub(crate) fn carrier(&self) -> Option<&HistoricalEdgeCarrier> {
        self.extra.as_ref().and_then(|extra| extra.carrier.as_ref())
    }
}

impl Serialize for AsmHistoricalEdgeSample {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let bounds = self.extra.as_ref().and_then(|extra| extra.bounds.as_ref());
        let carrier = self.extra.as_ref().and_then(|extra| extra.carrier.as_ref());
        let count = 2
            + usize::from(self.tangent.is_some())
            + usize::from(bounds.is_some())
            + usize::from(carrier.is_some());
        let mut state = serializer.serialize_struct("AsmHistoricalEdgeSample", count)?;
        state.serialize_field("edge", &self.edge)?;
        state.serialize_field("interior", &self.interior)?;
        if let Some(tangent) = &self.tangent {
            state.serialize_field("tangent", tangent)?;
        }
        if let Some(bounds) = bounds {
            state.serialize_field("bounds", bounds)?;
        }
        if let Some(carrier) = carrier {
            state.serialize_field("carrier", carrier)?;
        }
        state.end()
    }
}

#[derive(Deserialize)]
struct AsmHistoricalEdgeSampleWire {
    edge: i64,
    interior: Point3,
    #[serde(default, deserialize_with = "deserialize_edge_sample_tangent")]
    tangent: Option<Vector3>,
    #[serde(default, deserialize_with = "deserialize_edge_sample_bounds")]
    bounds: Option<[Point3; 2]>,
    #[serde(default, deserialize_with = "deserialize_edge_sample_carrier")]
    carrier: Option<HistoricalEdgeCarrier>,
}

impl<'de> Deserialize<'de> for AsmHistoricalEdgeSample {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = AsmHistoricalEdgeSampleWire::deserialize(deserializer)?;
        Ok(Self::new(
            wire.edge,
            wire.interior,
            wire.tangent,
            wire.bounds,
            wire.carrier,
        ))
    }
}

/// Carrier of one historical edge: a curve that holds no arena references,
/// and the parameter interval of the edge on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoricalEdgeCarrier {
    pub(crate) curve: HistoricalEdgeCurve,
    /// Parameter interval of the edge on `curve`, lower endpoint first.
    pub(crate) range: cadmpeg_ir::topology::ParameterInterval,
}

/// Reference-counted NURBS carrier curve shared across historical snapshots.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SharedHistoricalNurbsCurve(
    pub(crate) std::sync::Arc<cadmpeg_ir::geometry::nurbs::NurbsCurve>,
);

impl std::ops::Deref for SharedHistoricalNurbsCurve {
    type Target = cadmpeg_ir::geometry::nurbs::NurbsCurve;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Serialize for SharedHistoricalNurbsCurve {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SharedHistoricalNurbsCurve {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_ir::geometry::nurbs::NurbsCurve::deserialize(deserializer)
            .map(std::sync::Arc::new)
            .map(Self)
    }
}

/// Shape of a historical edge's carrier curve.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub(crate) enum HistoricalEdgeCurve {
    Line(cadmpeg_ir::geometry::analytic::LineCurve),
    Circle(cadmpeg_ir::geometry::analytic::CircleCurve),
    Ellipse(cadmpeg_ir::geometry::analytic::EllipseCurve),
    Parabola(cadmpeg_ir::geometry::analytic::ParabolaCurve),
    Hyperbola(cadmpeg_ir::geometry::analytic::HyperbolaCurve),
    Nurbs(SharedHistoricalNurbsCurve),
}

impl HistoricalEdgeCurve {
    /// The carrier of `geometry`, absent for a carrier that refers to other
    /// curves or holds no closed-form shape.
    #[cfg(test)]
    pub(crate) fn from_solved(
        geometry: &cadmpeg_ir::geometry::SolvedCurveGeometry,
    ) -> Option<Self> {
        use cadmpeg_ir::geometry::SolvedCurveGeometry as Solved;
        match geometry {
            Solved::Line(curve) => Some(Self::Line(*curve)),
            Solved::Circle(curve) => Some(Self::Circle(*curve)),
            Solved::Ellipse(curve) => Some(Self::Ellipse(*curve)),
            Solved::Parabola(curve) => Some(Self::Parabola(*curve)),
            Solved::Hyperbola(curve) => Some(Self::Hyperbola(*curve)),
            Solved::Nurbs(curve) => Some(Self::Nurbs(SharedHistoricalNurbsCurve(
                std::sync::Arc::new(curve.clone()),
            ))),
            Solved::Degenerate(_)
            | Solved::Composite { .. }
            | Solved::Polyline(_)
            | Solved::Transformed(_)
            | Solved::Unknown { .. } => None,
        }
    }
}

/// Reference-counted NURBS carrier surface shared across historical snapshots.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SharedHistoricalNurbsSurface(
    pub(crate) std::sync::Arc<cadmpeg_ir::geometry::nurbs::NurbsSurface>,
);

impl std::ops::Deref for SharedHistoricalNurbsSurface {
    type Target = cadmpeg_ir::geometry::nurbs::NurbsSurface;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Serialize for SharedHistoricalNurbsSurface {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_ref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SharedHistoricalNurbsSurface {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_ir::geometry::nurbs::NurbsSurface::deserialize(deserializer)
            .map(std::sync::Arc::new)
            .map(Self)
    }
}

/// Shape of a historical face's carrier surface, in millimetres in the frame
/// of the body before the feature applies.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub(crate) enum HistoricalFaceSurface {
    Plane(cadmpeg_ir::geometry::analytic::PlaneSurface),
    Cylinder(cadmpeg_ir::geometry::analytic::CylinderSurface),
    Cone(cadmpeg_ir::geometry::analytic::ConeSurface),
    Sphere(cadmpeg_ir::geometry::analytic::SphereSurface),
    Torus(cadmpeg_ir::geometry::analytic::TorusSurface),
    Nurbs(SharedHistoricalNurbsSurface),
}

impl HistoricalFaceSurface {
    /// The surface as a neutral inline carrier.
    pub(crate) fn inline(&self) -> cadmpeg_ir::geometry::InlineSurface {
        use cadmpeg_ir::geometry::InlineSurface;
        match self {
            Self::Plane(value) => InlineSurface::Plane(*value),
            Self::Cylinder(value) => InlineSurface::Cylinder(*value),
            Self::Cone(value) => InlineSurface::Cone(*value),
            Self::Sphere(value) => InlineSurface::Sphere(*value),
            Self::Torus(value) => InlineSurface::Torus(*value),
            Self::Nurbs(value) => InlineSurface::Nurbs(value.0.as_ref().clone()),
        }
    }

    /// The carrier of `geometry`, absent for a carrier that refers to other
    /// surfaces or holds no closed-form shape.
    pub(crate) fn from_solved(
        geometry: &cadmpeg_ir::geometry::SolvedSurfaceGeometry,
    ) -> Option<Self> {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry as Solved;
        match geometry {
            Solved::Plane(surface) => Some(Self::Plane(*surface)),
            Solved::Cylinder(surface) => Some(Self::Cylinder(*surface)),
            Solved::Cone(surface) => Some(Self::Cone(*surface)),
            Solved::Sphere(surface) => Some(Self::Sphere(*surface)),
            Solved::Torus(surface) => Some(Self::Torus(*surface)),
            Solved::Nurbs(surface) => Some(Self::Nurbs(SharedHistoricalNurbsSurface(
                std::sync::Arc::new(surface.clone()),
            ))),
            Solved::Polygonal(_) | Solved::Transformed(_) | Solved::Unknown { .. } => None,
        }
    }

    /// The carrier as solved surface geometry, for evaluation.
    pub(crate) fn to_solved(&self) -> cadmpeg_ir::geometry::SolvedSurfaceGeometry {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry as Solved;
        match self {
            Self::Plane(surface) => Solved::Plane(*surface),
            Self::Cylinder(surface) => Solved::Cylinder(*surface),
            Self::Cone(surface) => Solved::Cone(*surface),
            Self::Sphere(surface) => Solved::Sphere(*surface),
            Self::Torus(surface) => Solved::Torus(*surface),
            Self::Nurbs(surface) => Solved::Nurbs(surface.0.as_ref().clone()),
        }
    }
}

/// Carrier surface of one face and the face's sense on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalFaceSample {
    pub(crate) face: i64,
    pub(crate) surface: HistoricalFaceSurface,
    pub(crate) reversed: bool,
}

/// Ordered stable entity-slot relation in a historical B-rep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalRelation {
    pub(crate) owner_ref: i64,
    pub(crate) member_refs: Vec<i64>,
}

/// The members of the only row of `rows` that `owner` holds.
pub(crate) fn sole_relation_members(
    rows: &SharedVec<AsmHistoricalRelation>,
    owner: i64,
) -> Option<&[i64]> {
    let mut rows = rows.iter().filter(|row| row.owner_ref == owner);
    let row = rows.next()?;
    rows.next().is_none().then_some(row.member_refs.as_slice())
}

impl AsmHistoricalTopology {
    /// The outward normal of a planar face slot.
    pub(crate) fn outward_normal(&self, slot: i64) -> Option<Vector3> {
        fn sole<T>(mut rows: impl Iterator<Item = T>) -> Option<T> {
            let row = rows.next()?;
            rows.next().is_none().then_some(row)
        }

        if !self.faces.contains(&slot) {
            return None;
        }
        let surface = sole(
            self.face_surfaces
                .iter()
                .filter(|binding| binding.entity == slot)
                .map(|binding| binding.carrier),
        )?;
        let normal = sole(
            self.surface_planes
                .iter()
                .filter(|plane| plane.surface == surface)
                .map(|plane| plane.normal),
        )?;
        let forward = sole(
            self.face_senses
                .iter()
                .filter(|sense| sense.face == slot)
                .map(|sense| sense.forward),
        )?;
        Some(if forward { normal } else { normal.scale(-1.0) })
    }
}

/// Stable topology links of one historical coedge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalCoedge {
    pub(crate) coedge: i64,
    pub(crate) owner_loop: i64,
    pub(crate) edge: i64,
    pub(crate) next: i64,
    pub(crate) previous: i64,
    pub(crate) radial_next: i64,
}

/// Ordered endpoint links of one historical edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalEdge {
    pub(crate) edge: i64,
    pub(crate) start_vertex: i64,
    pub(crate) end_vertex: i64,
}

/// Stable binding from a topology entity to its required geometry carrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalCarrierBinding {
    pub(crate) entity: i64,
    pub(crate) carrier: i64,
}

/// Orientation of one face relative to its surface carrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalFaceSense {
    pub(crate) face: i64,
    /// The face normal agrees with the carrier normal.
    pub(crate) forward: bool,
}

/// Stable binding from a topology entity to its optional geometry carrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalOptionalCarrierBinding {
    pub(crate) entity: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier"
    )]
    pub(crate) carrier: Option<i64>,
}

/// Forward change from the older `next_ref` neighbour, or empty on the tail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalTransition {
    #[serde(skip)]
    pub(crate) geometry_unchanged: bool,
    /// Older state identity; absent only at the end of the reverse-history chain.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_previous_state_id"
    )]
    pub(crate) previous_state_id: Option<i64>,
    /// Changes across the complete normalized `RecordTable`.
    pub(crate) records: AsmHistoricalEntityDelta,
    /// Changes restricted to each normalized topology family.
    pub(crate) topology: AsmHistoricalTopologyDelta,
    /// Revisions of inserted and updated record slots, sorted by slot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) record_revisions: Vec<AsmEntityVersion>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub(crate) rows: AsmHistoricalRowsDelta,
}

/// Stable entity slots inserted, deleted, or assigned a different record revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalEntityDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) inserted: Vec<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) deleted: Vec<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) updated: Vec<i64>,
}

/// Per-family topology changes between two complete historical states.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalTopologyDelta {
    pub(crate) bodies: AsmHistoricalEntityDelta,
    pub(crate) regions: AsmHistoricalEntityDelta,
    pub(crate) shells: AsmHistoricalEntityDelta,
    pub(crate) faces: AsmHistoricalEntityDelta,
    pub(crate) loops: AsmHistoricalEntityDelta,
    pub(crate) coedges: AsmHistoricalEntityDelta,
    pub(crate) edges: AsmHistoricalEntityDelta,
    pub(crate) vertices: AsmHistoricalEntityDelta,
    pub(crate) points: AsmHistoricalEntityDelta,
    pub(crate) surfaces: AsmHistoricalEntityDelta,
    pub(crate) curves: AsmHistoricalEntityDelta,
    pub(crate) pcurves: AsmHistoricalEntityDelta,
}

#[derive(Debug, PartialEq, Deserialize)]
#[cfg_attr(not(test), derive(Clone))]
#[serde(try_from = "AsmHistoryRecordWire")]
pub(crate) struct AsmHistoryRecord {
    pub(crate) id: SharedText,
    pub(crate) parent: SharedText,
    pub(crate) revision_id: Option<i64>,
    pub(crate) byte_offset: u64,
    pub(crate) framing: AsmHistoryRecordFraming,
    pub(crate) raw_bytes: NativeBytes<Vec<u8>>,
}

#[cfg(test)]
std::thread_local! {
    static HISTORY_RECORD_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Clone for AsmHistoryRecord {
    fn clone(&self) -> Self {
        HISTORY_RECORD_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            id: self.id.clone(),
            parent: self.parent.clone(),
            revision_id: self.revision_id,
            byte_offset: self.byte_offset,
            framing: self.framing.clone(),
            raw_bytes: (self.raw_bytes.clone()),
        }
    }
}

#[derive(Serialize)]
struct AsmHistoryRecordWireRef<'a> {
    id: &'a str,
    parent: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision_id: Option<i64>,
    index: u64,
    byte_offset: u64,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    framing_error: Option<&'a str>,
    #[serde(skip_serializing_if = "<[i64]>::is_empty")]
    entity_references: &'a [i64],
    raw_bytes: NativeBytes<&'a [u8]>,
}

impl Serialize for AsmHistoryRecord {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (index, name, framing_error, entity_references) = match &self.framing {
            AsmHistoryRecordFraming::Framed {
                index,
                name,
                entity_references,
            } => (*index, name.as_str(), None, entity_references.as_slice()),
            AsmHistoryRecordFraming::Opaque { error } => {
                (0, "opaque_history_payload", Some(error.as_str()), &[][..])
            }
        };
        AsmHistoryRecordWireRef {
            id: &self.id,
            parent: &self.parent,
            revision_id: self.revision_id,
            index,
            byte_offset: self.byte_offset,
            name,
            framing_error,
            entity_references,
            raw_bytes: (&self.raw_bytes).into(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AsmHistoryRecordFraming {
    Framed {
        index: u64,
        name: String,
        entity_references: Vec<i64>,
    },
    Opaque {
        error: String,
    },
}

impl AsmHistoryRecord {
    pub(crate) fn name(&self) -> &str {
        match &self.framing {
            AsmHistoryRecordFraming::Framed { name, .. } => name,
            AsmHistoryRecordFraming::Opaque { .. } => "opaque_history_payload",
        }
    }

    pub(crate) fn framing_error(&self) -> Option<&str> {
        match &self.framing {
            AsmHistoryRecordFraming::Framed { .. } => None,
            AsmHistoryRecordFraming::Opaque { error } => Some(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct AsmHistoryRecordWire {
    id: SharedText,
    parent: SharedText,
    /// Construction-history revision identity paired from the ordered
    /// old-reference run; absent only for the stream terminator or an opaque
    /// snapshot whose pairing cannot be established.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_revision_id"
    )]
    revision_id: Option<i64>,
    /// Snapshot-local record ordinal. This is not the revision identity.
    index: u64,
    /// Byte offset of the record in the decompressed ASM stream.
    #[serde(default)]
    byte_offset: u64,
    name: String,
    /// Framing failure that forced this span to remain opaque.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_framing_error"
    )]
    framing_error: Option<String>,
    /// Ordered `0x0c` entity-reference tokens in the history revision namespace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    entity_references: Vec<i64>,
    raw_bytes: NativeBytes<Vec<u8>>,
}

impl TryFrom<AsmHistoryRecordWire> for AsmHistoryRecord {
    type Error = String;

    fn try_from(wire: AsmHistoryRecordWire) -> Result<Self, Self::Error> {
        let framing = match wire.framing_error {
            None => AsmHistoryRecordFraming::Framed {
                index: wire.index,
                name: wire.name,
                entity_references: wire.entity_references,
            },
            Some(error) => {
                if wire.index != 0
                    || wire.name != "opaque_history_payload"
                    || !wire.entity_references.is_empty()
                {
                    return Err("framing_error requires index 0, name opaque_history_payload, and empty entity_references".into());
                }
                AsmHistoryRecordFraming::Opaque { error }
            }
        };
        Ok(Self {
            id: wire.id,
            parent: wire.parent,
            revision_id: wire.revision_id,
            byte_offset: wire.byte_offset,
            framing,
            raw_bytes: (wire.raw_bytes),
        })
    }
}

#[cfg(test)]
impl From<AsmHistoryRecord> for AsmHistoryRecordWire {
    fn from(record: AsmHistoryRecord) -> Self {
        let (index, name, framing_error, entity_references) = match record.framing {
            AsmHistoryRecordFraming::Framed {
                index,
                name,
                entity_references,
            } => (index, name, None, entity_references),
            AsmHistoryRecordFraming::Opaque { error } => {
                (0, "opaque_history_payload".into(), Some(error), Vec::new())
            }
        };
        Self {
            id: record.id,
            parent: record.parent,
            revision_id: record.revision_id,
            index,
            byte_offset: record.byte_offset,
            name,
            framing_error,
            entity_references,
            raw_bytes: (record.raw_bytes),
        }
    }
}

/// The text of a native record id or parent reference.
///
/// A clone shares the text: a record's parent shares its owner's id, and the
/// native record and annotation of a record share its id
/// ([`cadmpeg_ir::ids::Identity::from_shared`]). Validation as an identity
/// happens where the native record is built, as for any other record.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct SharedText(Arc<str>);

impl SharedText {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// The shared text, for an identity that keeps the same allocation.
    pub(crate) fn shared(&self) -> Arc<str> {
        Arc::clone(&self.0)
    }
}

impl std::ops::Deref for SharedText {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for SharedText {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SharedText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<&str> for SharedText {
    fn from(text: &str) -> Self {
        Self(Arc::from(text))
    }
}

impl From<String> for SharedText {
    fn from(text: String) -> Self {
        Self(Arc::from(text))
    }
}

impl PartialEq<str> for SharedText {
    fn eq(&self, other: &str) -> bool {
        *self.0 == *other
    }
}

impl PartialEq<&str> for SharedText {
    fn eq(&self, other: &&str) -> bool {
        *self.0 == **other
    }
}

impl PartialEq<String> for SharedText {
    fn eq(&self, other: &String) -> bool {
        *self.0 == **other
    }
}

impl Serialize for SharedText {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SharedText {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmBulletinBoard {
    pub(crate) id: SharedText,
    pub(crate) parent: SharedText,
    pub(crate) byte_offset: u64,
    pub(crate) owner_ref: i64,
    pub(crate) number: i64,
    pub(crate) changes: Vec<AsmEntityChange>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[cfg_attr(not(test), derive(Clone))]
#[serde(try_from = "AsmEntityChangeSerde")]
pub(crate) struct AsmEntityChange {
    pub(crate) id: SharedText,
    pub(crate) parent: SharedText,
    pub(crate) byte_offset: u64,
    pub(crate) kind: AsmEntityChangeKind,
}

#[cfg(test)]
std::thread_local! {
    static ENTITY_CHANGE_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Clone for AsmEntityChange {
    fn clone(&self) -> Self {
        ENTITY_CHANGE_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            id: self.id.clone(),
            parent: self.parent.clone(),
            byte_offset: self.byte_offset,
            kind: self.kind,
        }
    }
}

#[derive(Serialize)]
struct AsmEntityChangeWireRef<'a> {
    id: &'a str,
    parent: &'a str,
    byte_offset: u64,
    kind: AsmEntityChangeKindWire,
    #[serde(skip_serializing_if = "Option::is_none")]
    old_ref: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_ref: Option<i64>,
}

impl Serialize for AsmEntityChange {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (kind, old_ref, new_ref) = match self.kind {
            AsmEntityChangeKind::Insert { new } => {
                (AsmEntityChangeKindWire::Insert, None, Some(new))
            }
            AsmEntityChangeKind::Delete { old } => {
                (AsmEntityChangeKindWire::Delete, Some(old), None)
            }
            AsmEntityChangeKind::Update { old, new } => {
                (AsmEntityChangeKindWire::Update, Some(old), Some(new))
            }
        };
        AsmEntityChangeWireRef {
            id: &self.id,
            parent: &self.parent,
            byte_offset: self.byte_offset,
            kind,
            old_ref,
            new_ref,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsmEntityChangeKind {
    Insert { new: i64 },
    Delete { old: i64 },
    Update { old: i64, new: i64 },
}

impl AsmEntityChange {
    pub(crate) fn old_ref(&self) -> Option<i64> {
        match self.kind {
            AsmEntityChangeKind::Insert { .. } => None,
            AsmEntityChangeKind::Delete { old } | AsmEntityChangeKind::Update { old, .. } => {
                Some(old)
            }
        }
    }

    pub(crate) fn new_ref(&self) -> Option<i64> {
        match self.kind {
            AsmEntityChangeKind::Delete { .. } => None,
            AsmEntityChangeKind::Insert { new } | AsmEntityChangeKind::Update { new, .. } => {
                Some(new)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(test, derive(Serialize))]
struct AsmEntityChangeSerde {
    id: SharedText,
    parent: SharedText,
    byte_offset: u64,
    kind: AsmEntityChangeKindWire,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_old_ref"
    )]
    old_ref: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_new_ref"
    )]
    new_ref: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum AsmEntityChangeKindWire {
    Insert,
    Delete,
    Update,
}

impl TryFrom<AsmEntityChangeSerde> for AsmEntityChange {
    type Error = String;

    fn try_from(wire: AsmEntityChangeSerde) -> Result<Self, Self::Error> {
        let kind = match (wire.kind, wire.old_ref, wire.new_ref) {
            (AsmEntityChangeKindWire::Insert, None, Some(new)) => {
                AsmEntityChangeKind::Insert { new }
            }
            (AsmEntityChangeKindWire::Delete, Some(old), None) => {
                AsmEntityChangeKind::Delete { old }
            }
            (AsmEntityChangeKindWire::Update, Some(old), Some(new)) => {
                AsmEntityChangeKind::Update { old, new }
            }
            _ => {
                return Err("asm entity change kind disagrees with old_ref/new_ref".into());
            }
        };
        Ok(Self {
            id: wire.id,
            parent: wire.parent,
            byte_offset: wire.byte_offset,
            kind,
        })
    }
}

#[cfg(test)]
impl From<AsmEntityChange> for AsmEntityChangeSerde {
    fn from(change: AsmEntityChange) -> Self {
        let (kind, old_ref, new_ref) = match change.kind {
            AsmEntityChangeKind::Insert { new } => {
                (AsmEntityChangeKindWire::Insert, None, Some(new))
            }
            AsmEntityChangeKind::Delete { old } => {
                (AsmEntityChangeKindWire::Delete, Some(old), None)
            }
            AsmEntityChangeKind::Update { old, new } => {
                (AsmEntityChangeKindWire::Update, Some(old), Some(new))
            }
        };
        Self {
            id: change.id,
            parent: change.parent,
            byte_offset: change.byte_offset,
            kind,
            old_ref,
            new_ref,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalFaceSense, AsmHistoricalPlane,
        AsmHistoricalTopology,
    };
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::math::{Point3, Vector3};

    fn plane_face(forward: bool) -> AsmHistoricalTopology {
        AsmHistoricalTopology {
            faces: vec![7].into(),
            surfaces: vec![70].into(),
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 7,
                carrier: 70,
            }]
            .into(),
            surface_planes: vec![AsmHistoricalPlane {
                surface: 70,
                origin: Point3::new(0.0, 0.0, 3.0),
                normal: Vector3::new(0.0, 0.0, 1.0),
            }]
            .into(),
            face_senses: vec![AsmHistoricalFaceSense { face: 7, forward }].into(),
            ..AsmHistoricalTopology::default()
        }
    }

    #[test]
    fn a_historical_face_points_outward_by_its_sense() {
        assert_eq!(
            plane_face(true).outward_normal(7),
            Some(Vector3::new(0.0, 0.0, 1.0))
        );
        assert_eq!(
            plane_face(false).outward_normal(7),
            Some(Vector3::new(0.0, 0.0, -1.0))
        );
        let mut unsensed = plane_face(true);
        unsensed.face_senses.clear();
        assert_eq!(unsensed.outward_normal(7), None);
    }

    #[test]
    fn transient_envelopes_preserve_topology_identity_and_wire() {
        use super::{AsmHistoricalEnvelope, AsmHistoricalRowDelta, AsmHistoricalRowsDelta};

        let empty = AsmHistoricalTopology::default();
        let mut cached = empty.clone();
        cached.face_envelopes.push(AsmHistoricalEnvelope {
            entity: 1,
            boundary: vec![2, 3, 4],
            low: Point3::new(0.0, 0.0, 0.0),
            high: Point3::new(1.0, 1.0, 1.0),
        });
        assert_eq!(empty, cached);
        assert_eq!(
            json::to_vec(&empty).unwrap(),
            json::to_vec(&cached).unwrap()
        );
        let rows = AsmHistoricalRowsDelta {
            face_envelopes: AsmHistoricalRowDelta {
                set: cached.face_envelopes.to_vec(),
                ..AsmHistoricalRowDelta::default()
            }
            .into(),
            ..AsmHistoricalRowsDelta::default()
        };
        let empty_rows = AsmHistoricalRowsDelta::default();
        assert_eq!(rows, empty_rows);
        assert_eq!(
            json::to_vec(&rows).unwrap(),
            json::to_vec(&empty_rows).unwrap()
        );
    }

    #[test]
    fn history_record_borrowed_wire_matches_owned_wire_bytes() {
        use super::{AsmHistoryRecord, AsmHistoryRecordFraming, AsmHistoryRecordWire};

        for framing in [
            AsmHistoryRecordFraming::Framed {
                index: 4,
                name: "edge".into(),
                entity_references: vec![7, -1],
            },
            AsmHistoryRecordFraming::Opaque {
                error: "invalid frame".into(),
            },
        ] {
            let record = AsmHistoryRecord {
                id: "f3d:native:history_record#1".into(),
                parent: "f3d:native:state#1".into(),
                revision_id: Some(7),
                byte_offset: 12,
                framing,
                raw_bytes: (b"history payload".to_vec()).into(),
            };
            let old = AsmHistoryRecordWire::from(record.clone());
            assert_eq!(json::to_vec(&record).unwrap(), json::to_vec(&old).unwrap());
        }
    }

    #[test]
    fn history_record_native_retained_limit_refuses_before_raw_bytes_clone() {
        let record = super::AsmHistoryRecord {
            id: "f3d:native:history_record#1".into(),
            parent: "f3d:native:state#1".into(),
            revision_id: Some(7),
            byte_offset: 12,
            framing: super::AsmHistoryRecordFraming::Framed {
                index: 4,
                name: "edge".into(),
                entity_references: vec![7, -1],
            },
            raw_bytes: ([0xab; 4096].to_vec()).into(),
        };
        let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
            &record,
            "asm_history_records",
            &super::HISTORY_RECORD_CLONE_COUNT,
        );
        assert_eq!(stored, json::to_value(&record).unwrap());
    }

    #[test]
    fn entity_change_borrowed_wire_matches_owned_wire_bytes() {
        use super::{AsmEntityChange, AsmEntityChangeKind, AsmEntityChangeSerde};

        for kind in [
            AsmEntityChangeKind::Insert { new: 7 },
            AsmEntityChangeKind::Delete { old: 8 },
            AsmEntityChangeKind::Update { old: 8, new: 7 },
        ] {
            let change = AsmEntityChange {
                id: "f3d:native:entity_change#1".into(),
                parent: "f3d:native:bulletin#1".into(),
                byte_offset: 12,
                kind,
            };
            let owned = AsmEntityChangeSerde::from(change.clone());
            assert_eq!(
                json::to_vec(&change).unwrap(),
                json::to_vec(&owned).unwrap()
            );
        }
    }

    #[test]
    fn entity_change_native_retained_limit_refuses_before_string_clone() {
        let change = super::AsmEntityChange {
            id: "f3d:native:entity_change#1".into(),
            parent: "f3d:native:bulletin#1".into(),
            byte_offset: 12,
            kind: super::AsmEntityChangeKind::Update { old: 8, new: 7 },
        };
        let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
            &change,
            "asm_entity_changes",
            &super::ENTITY_CHANGE_CLONE_COUNT,
        );
        assert_eq!(stored, json::to_value(&change).unwrap());
    }

    #[test]
    fn delta_state_wire_contains_only_transition_topology() {
        let wire = r#"{"id":"state","parent":"history","byte_offset":0,"state_id":1,"version_flag":1,"state_flag":0,"node_index":1,"owner_ref":0,"bulletin_boards":[],"records":[]}"#;
        let state: AsmDeltaState = serde_json::from_str(wire).unwrap();
        assert!(state.transition.is_none());
        assert_eq!(json::to_string(&state).unwrap(), wire);
    }
    #[test]
    fn history_record_framing_preserves_wire_and_rejects_opaque_metadata() {
        let wire = |fields: &str| {
            format!(
                r#"{{"id":"record","parent":"state","revision_id":7,"index":0,"byte_offset":12,"name":{fields},"raw_bytes":""}}"#
            )
        };
        for fields in [
            r#""edge","entity_references":[7,-1]"#,
            r#""opaque_history_payload","framing_error":"invalid frame""#,
        ] {
            crate::test_support::assert_wire_preserved::<super::AsmHistoryRecord>(&wire(fields));
        }
        for fields in [
            r#""edge","framing_error":"invalid frame""#,
            r#""opaque_history_payload","framing_error":"invalid frame","entity_references":[7]"#,
        ] {
            crate::test_support::assert_wire_refused::<super::AsmHistoryRecord>(
                &wire(fields),
                &["framing_error"],
            );
        }
    }
}

// Each optional key below names itself in whatever it refuses.
cadmpeg_core::named_optional_field!(deserialize_stream_size, i64, "stream_size");
cadmpeg_core::named_optional_field!(deserialize_edge_sample_tangent, Vector3, "tangent");
cadmpeg_core::named_optional_field!(deserialize_edge_sample_bounds, [Point3; 2], "bounds");
cadmpeg_core::named_optional_field!(
    deserialize_edge_sample_carrier,
    HistoricalEdgeCarrier,
    "carrier"
);
cadmpeg_core::named_optional_field!(deserialize_history_entry_count, i64, "history_entry_count");
cadmpeg_core::named_optional_field!(deserialize_previous_ref, i64, "previous_ref");
cadmpeg_core::named_optional_field!(deserialize_next_ref, i64, "next_ref");
cadmpeg_core::named_optional_field!(deserialize_partner_ref, i64, "partner_ref");
cadmpeg_core::named_optional_field!(
    deserialize_transition,
    AsmHistoricalTransition,
    "transition"
);
cadmpeg_core::named_optional_field!(deserialize_carrier, i64, "carrier");
cadmpeg_core::named_optional_field!(deserialize_previous_state_id, i64, "previous_state_id");
cadmpeg_core::named_optional_field!(deserialize_revision_id, i64, "revision_id");
cadmpeg_core::named_optional_field!(deserialize_framing_error, String, "framing_error");
cadmpeg_core::named_optional_field!(deserialize_old_ref, i64, "old_ref");
cadmpeg_core::named_optional_field!(deserialize_new_ref, i64, "new_ref");

/// Topology families carried by a history's transitions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AsmTopologyScope {
    #[default]
    Complete,
    Retained,
}

/// Rows inserted or replaced, and keys removed from one keyed family. In a
/// family with shared keys, `set` holds every row of each key it replaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalRowDelta<R> {
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) set: Vec<R>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub(crate) removed: Vec<i64>,
}

impl<R> Default for AsmHistoricalRowDelta<R> {
    fn default() -> Self {
        Self {
            set: Vec::new(),
            removed: Vec::new(),
        }
    }
}

impl<R> AsmHistoricalRowDelta<R> {
    pub(crate) fn is_empty(&self) -> bool {
        self.set.is_empty() && self.removed.is_empty()
    }
}

/// One row in a keyed family. Keys increase strictly unless the family
/// shares keys, in which case they do not decrease.
pub(crate) trait AsmHistoricalRow: Clone + PartialEq {
    /// Rows keyed by a surface or curve slot can share their key: a state
    /// names one carrier slot more than once when a blend face's base surface
    /// and its support share it.
    const SHARED_KEYS: bool = false;
    fn key(&self) -> i64;
}

/// Persistent tag groups of one historical face or edge, in decode order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalEntityTags {
    pub(crate) entity_ref: i64,
    pub(crate) tags: Vec<AsmHistoricalPersistentSubentityTag>,
}

/// A stable slot that a historical surface or curve list names more than once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalSlotRepeat {
    pub(crate) slot: i64,
    pub(crate) count: u32,
}

impl AsmHistoricalRow for AsmHistoricalSlotRepeat {
    fn key(&self) -> i64 {
        self.slot
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct AsmHistoricalRowsDelta {
    #[serde(skip)]
    pub(crate) face_envelopes:
        AsmHistoricalEnvelopeCache<AsmHistoricalRowDelta<AsmHistoricalEnvelope>>,
    #[serde(skip)]
    pub(crate) edge_envelopes:
        AsmHistoricalEnvelopeCache<AsmHistoricalRowDelta<AsmHistoricalEnvelope>>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) surface_repeats: AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) curve_repeats: AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) surface_radii: AsmHistoricalRowDelta<AsmHistoricalSurfaceRadius>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) surface_cylinders: AsmHistoricalRowDelta<AsmHistoricalCylinder>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) surface_planes: AsmHistoricalRowDelta<AsmHistoricalPlane>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) surface_cones: AsmHistoricalRowDelta<AsmHistoricalCone>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) surface_axes: AsmHistoricalRowDelta<AsmHistoricalSurfaceAxis>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) curve_axes: AsmHistoricalRowDelta<AsmHistoricalCurveAxis>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) persistent_subentity_tags: AsmHistoricalRowDelta<AsmHistoricalEntityTags>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) body_regions: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) region_shells: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) shell_faces: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) shell_wire_edges: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) shell_free_vertices: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) body_design_links: AsmHistoricalRowDelta<AsmHistoricalBodyDesignLink>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) face_loops: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) loop_coedges: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) coedge_topology: AsmHistoricalRowDelta<AsmHistoricalCoedge>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) edge_vertices: AsmHistoricalRowDelta<AsmHistoricalEdge>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) face_surfaces: AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) face_senses: AsmHistoricalRowDelta<AsmHistoricalFaceSense>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) vertex_points: AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) edge_curves: AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) coedge_pcurves: AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) point_positions: AsmHistoricalRowDelta<AsmHistoricalPoint>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) edge_samples: AsmHistoricalRowDelta<AsmHistoricalEdgeSample>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub(crate) face_samples: AsmHistoricalRowDelta<AsmHistoricalFaceSample>,
}

impl AsmHistoricalRow for AsmHistoricalEntityTags {
    fn key(&self) -> i64 {
        self.entity_ref
    }
}

impl AsmHistoricalRow for AsmHistoricalCarrierBinding {
    fn key(&self) -> i64 {
        self.entity
    }
}

impl AsmHistoricalRow for AsmHistoricalFaceSense {
    fn key(&self) -> i64 {
        self.face
    }
}

impl AsmHistoricalRow for AsmHistoricalCoedge {
    fn key(&self) -> i64 {
        self.coedge
    }
}

impl AsmHistoricalRow for AsmHistoricalCurveAxis {
    const SHARED_KEYS: bool = true;
    fn key(&self) -> i64 {
        self.curve
    }
}

impl AsmHistoricalRow for AsmHistoricalCone {
    const SHARED_KEYS: bool = true;
    fn key(&self) -> i64 {
        self.surface
    }
}

impl AsmHistoricalRow for AsmHistoricalCylinder {
    const SHARED_KEYS: bool = true;
    fn key(&self) -> i64 {
        self.surface
    }
}

impl AsmHistoricalRow for AsmHistoricalEdge {
    fn key(&self) -> i64 {
        self.edge
    }
}

impl AsmHistoricalRow for AsmHistoricalEdgeSample {
    fn key(&self) -> i64 {
        self.edge
    }
}

impl AsmHistoricalRow for AsmHistoricalFaceSample {
    fn key(&self) -> i64 {
        self.face
    }
}

impl AsmHistoricalRow for AsmHistoricalOptionalCarrierBinding {
    fn key(&self) -> i64 {
        self.entity
    }
}

impl AsmHistoricalRow for AsmHistoricalPlane {
    const SHARED_KEYS: bool = true;
    fn key(&self) -> i64 {
        self.surface
    }
}

impl AsmHistoricalRow for AsmHistoricalPoint {
    fn key(&self) -> i64 {
        self.point
    }
}

impl AsmHistoricalRow for AsmHistoricalBodyDesignLink {
    fn key(&self) -> i64 {
        self.body
    }
}

impl AsmHistoricalRow for AsmHistoricalRelation {
    fn key(&self) -> i64 {
        self.owner_ref
    }
}

impl AsmHistoricalRow for AsmHistoricalSurfaceAxis {
    const SHARED_KEYS: bool = true;
    fn key(&self) -> i64 {
        self.surface
    }
}

impl AsmHistoricalRow for AsmHistoricalSurfaceRadius {
    const SHARED_KEYS: bool = true;
    fn key(&self) -> i64 {
        self.surface
    }
}

/// A transition invariant that prevents chain reconstruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AsmTransitionError {
    MissingTransition,
    Chain,
    PreviousState,
    InsertedPresent,
    DeletedAbsent,
    InvalidUpdate,
    RevisionCoverage,
    MembershipCoverage,
    RemovedRowAbsent,
    UnsortedFamily,
    Allocation,
}

#[cfg(test)]
pub(crate) use chain::AsmStateSnapshot;
pub(crate) use chain::{CachedRecordArchive, FamilySlots, HeldTopologies, MaterializedTopologies};
pub(crate) mod archive;
pub(crate) mod chain;
pub(crate) mod fast_map;
pub(crate) mod framing;
pub(crate) mod states;
pub(crate) mod tail;
