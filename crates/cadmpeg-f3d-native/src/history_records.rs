// SPDX-License-Identifier: Apache-2.0
#![deny(clippy::disallowed_methods)]
//! Fusion ASM construction-history record shapes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::history::StateLinks;
use cadmpeg_ir::native::bytes::NativeBytes;

use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::records::feature::scope_layout::sole;
use crate::records::topology::body_recipe::DesignBodyLink;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

const SAME_AXIS_LINE_DIRECTION_SINE: f64 = 4.472_135_953_881_546e-5;
const SAME_AXIS_LINE_DISTANCE: f64 = 1.0e-8;

pub fn same_axis_line(left: (Point3, UnitVector3), right: (Point3, UnitVector3)) -> bool {
    same_axis_line_within(left, right, SAME_AXIS_LINE_DISTANCE)
}

pub fn same_axis_line_within(
    left: (Point3, UnitVector3),
    right: (Point3, UnitVector3),
    linear: f64,
) -> bool {
    parallel::lines(left, right, SAME_AXIS_LINE_DIRECTION_SINE)
        .is_some_and(|(_, distance)| distance <= linear)
}

/// The first of `axes` where all of them are [`same_axis_line`] with it.
pub fn one_axis_line(
    axes: impl IntoIterator<Item = (Point3, UnitVector3)>,
) -> Option<(Point3, UnitVector3)> {
    parallel::one_line(axes, SAME_AXIS_LINE_DIRECTION_SINE, SAME_AXIS_LINE_DISTANCE)
        .map(|(first, _)| first)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AsmPreamble {
    pub stream_size: i64,
    /// The second stored stream size, where it is larger than the first.
    pub larger_duplicate: Option<i64>,
    pub history_entry_count: i64,
}

impl AsmPreamble {
    /// The four integers that open the body of the stored preamble.
    pub fn words(self) -> [i64; 4] {
        [
            self.stream_size,
            self.larger_duplicate.unwrap_or(self.stream_size),
            0,
            self.history_entry_count,
        ]
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "AsmHistorySerde", into = "AsmHistorySerde")]
pub struct AsmHistory {
    pub id: String,
    pub byte_offset: u64,
    pub preamble: Option<AsmPreamble>,
    /// True when historical topology binding was not attempted because its
    /// estimated retained size exceeded the session's remaining retained-byte allowance.
    pub binding_budget_exceeded: bool,
    states: Vec<AsmDeltaState>,
    pub topology_scope: AsmTopologyScope,
    pub materialized: MaterializedTopologies,
    /// Framing errors of the source records, in record order.
    pub framing_errors: Vec<String>,
    pub changes: Vec<cadmpeg_asm::history::DeltaStateView<'static>>,
    pub snapshot_edges: Vec<(u64, u64)>,
}

impl AsmHistory {
    pub fn new(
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

    pub fn states(&self) -> &[AsmDeltaState] {
        &self.states
    }

    pub fn states_mut(&mut self) -> &mut Vec<AsmDeltaState> {
        self.invalidate_all_caches();
        &mut self.states
    }

    pub fn stream_size(&self) -> Option<i64> {
        self.preamble.map(|preamble| preamble.stream_size)
    }

    pub fn larger_stream_size(&self) -> Option<i64> {
        self.preamble?.larger_duplicate
    }

    pub fn history_entry_count(&self) -> Option<i64> {
        self.preamble.map(|preamble| preamble.history_entry_count)
    }

    pub fn framing_errors(&self) -> impl Iterator<Item = &str> {
        self.framing_errors.iter().map(String::as_str).chain(
            self.states
                .iter()
                .flat_map(|state| &state.records)
                .filter_map(AsmHistoryRecord::framing_error),
        )
    }

    pub fn retain_state_headers(
        &mut self,
        map_change: impl Fn(AsmEntityChangeKind) -> cadmpeg_asm::history::EntityChange,
    ) {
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
                    .map(|change| map_change(change.kind))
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

    pub fn restore_children(&mut self, children: Vec<AsmDeltaState>) {
        self.framing_errors.clear();
        self.release_selection_inputs();
        for (state, child) in self.states.iter_mut().zip(children) {
            state.records = child.records;
            state.bulletin_boards = child.bulletin_boards;
        }
    }

    pub fn snapshot_records(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.snapshot_edges.iter().copied().chain(
            self.states
                .iter()
                .flat_map(|state| &state.records)
                .map(|record| {
                    let index = match &record.framing {
                        AsmHistoryRecordFraming::Framed { index, .. } => *index,
                        AsmHistoryRecordFraming::Opaque { .. } => 0,
                    };
                    let revision = record
                        .revision_id
                        .filter(|_| record.name() == "edge")
                        .and_then(|id| u64::try_from(id).ok())
                        .unwrap_or_default();
                    (index, revision)
                }),
        )
    }

    pub fn release_selection_inputs(&mut self) {
        self.snapshot_edges = Vec::new();
        self.changes = Vec::new();
    }

    pub fn holds_state_headers_only(&self) -> bool {
        self.states
            .iter()
            .all(|state| state.bulletin_boards.is_empty() && state.records.is_empty())
    }
}

crate::wire_forms::wire_forms! {
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct AsmHistorySerde;
#[derive(Serialize)]
pub(crate) struct AsmHistoryRow<'a>;
{
id: String => &'a str,
byte_offset: u64,
#[serde(default, deserialize_with = "deserialize_stream_size", skip_serializing_if = "Option::is_none")]
stream_size: Option<i64>,
#[serde(default, deserialize_with = "deserialize_larger_stream_size", skip_serializing_if = "Option::is_none")]
larger_stream_size: Option<i64>,
#[serde(default, deserialize_with = "deserialize_history_entry_count", alias = "high_water_mark", skip_serializing_if = "Option::is_none")]
history_entry_count: Option<i64>,
#[serde(default, skip_serializing_if = "std::ops::Not::not")]
binding_budget_exceeded: bool,
states: Vec<AsmDeltaState> => [(); 0],
#[serde(default, skip_serializing_if = "crate::history_records::is_default")]
topology_scope: AsmTopologyScope,
}
}

impl<'a> From<&'a AsmHistory> for AsmHistoryRow<'a> {
    fn from(history: &'a AsmHistory) -> Self {
        Self {
            id: &history.id,
            byte_offset: history.byte_offset,
            stream_size: history.stream_size(),
            larger_stream_size: history.larger_stream_size(),
            history_entry_count: history.history_entry_count(),
            binding_budget_exceeded: history.binding_budget_exceeded,
            topology_scope: history.topology_scope,
            states: [],
        }
    }
}

impl TryFrom<AsmHistorySerde> for AsmHistory {
    type Error = String;

    fn try_from(wire: AsmHistorySerde) -> Result<Self, Self::Error> {
        let sizes = (wire.stream_size, wire.larger_stream_size);
        let preamble = match (sizes, wire.history_entry_count) {
            ((Some(stream_size), Some(larger)), Some(_)) if larger <= stream_size => {
                return Err("asm history larger_stream_size must exceed stream_size".into());
            }
            ((Some(stream_size), larger_duplicate), Some(history_entry_count)) => {
                Some(AsmPreamble {
                    stream_size,
                    larger_duplicate,
                    history_entry_count,
                })
            }
            ((None, None), None) => None,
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
        let larger_stream_size = history.larger_stream_size();
        let history_entry_count = history.history_entry_count();
        Self {
            id: history.id,
            byte_offset: history.byte_offset,
            stream_size,
            larger_stream_size,
            history_entry_count,
            binding_budget_exceeded: history.binding_budget_exceeded,
            states: history.states,
            topology_scope: history.topology_scope,
        }
    }
}

crate::wire_forms::wire_forms! {
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmDeltaState;
#[derive(Serialize)]
pub(crate) struct AsmDeltaStateRow<'a>;
{
pub id: String => &'a str,
pub parent: String => &'a str,
pub byte_offset: u64,
pub state_id: i64,
pub version_flag: i64,
pub state_flag: i64,
#[serde(default, deserialize_with = "deserialize_previous_ref", skip_serializing_if = "Option::is_none")]
pub previous_ref: Option<i64>,
#[serde(default, deserialize_with = "deserialize_next_ref", skip_serializing_if = "Option::is_none")]
pub next_ref: Option<i64>,
pub node_index: i64,
#[serde(default, deserialize_with = "deserialize_partner_ref", skip_serializing_if = "Option::is_none")]
pub partner_ref: Option<i64>,
pub owner_ref: i64,
#[serde(default)]
pub bulletin_boards: Vec<AsmBulletinBoard> => [(); 0],
#[serde(default)]
pub records: Vec<AsmHistoryRecord> => [(); 0],
/// Forward change from the state reached by `next_ref` to this state.
#[serde(default, deserialize_with = "deserialize_transition", skip_serializing_if = "Option::is_none")]
pub transition: Option<AsmHistoricalTransition> => Option<&'a AsmHistoricalTransition>,
}
}

impl<'a> From<&'a AsmDeltaState> for AsmDeltaStateRow<'a> {
    fn from(state: &'a AsmDeltaState) -> Self {
        Self {
            id: &state.id,
            parent: &state.parent,
            byte_offset: state.byte_offset,
            state_id: state.state_id,
            version_flag: state.version_flag,
            state_flag: state.state_flag,
            previous_ref: state.previous_ref,
            next_ref: state.next_ref,
            node_index: state.node_index,
            partner_ref: state.partner_ref,
            owner_ref: state.owner_ref,
            bulletin_boards: [],
            records: [],
            transition: state.transition.as_ref(),
        }
    }
}

impl<'a> AsmDeltaStateRow<'a> {
    /// The row of a state without the record of its transition.
    pub(crate) fn header_only(state: &'a AsmDeltaState) -> Self {
        Self {
            transition: None,
            ..Self::from(state)
        }
    }
}

impl AsmDeltaState {
    pub fn links(&self) -> StateLinks {
        StateLinks {
            node_index: self.node_index,
            previous_ref: self.previous_ref,
            next_ref: self.next_ref,
        }
    }
}

pub fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Record revision occupying one stable entity slot at an ASM history state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmEntityVersion {
    pub entity_ref: i64,
    pub record_ref: i64,
}

/// Stable entity-slot membership of one re-derived historical B-rep.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalTopology {
    #[serde(skip)]
    pub face_envelopes: AsmHistoricalEnvelopeCache,
    #[serde(skip)]
    pub edge_envelopes: AsmHistoricalEnvelopeCache,
    pub bodies: PagedSlots,
    pub regions: PagedSlots,
    pub shells: PagedSlots,
    pub faces: PagedSlots,
    pub loops: PagedSlots,
    pub coedges: PagedSlots,
    pub edges: PagedSlots,
    pub vertices: PagedSlots,
    pub points: PagedSlots,
    pub surfaces: PagedSlots,
    /// Characteristic radii of analytic or constant-radius blend carriers.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub surface_radii: SharedVec<AsmHistoricalSurfaceRadius>,
    /// Exact right-circular cylinder carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub surface_cylinders: SharedVec<AsmHistoricalCylinder>,
    /// Exact plane carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub surface_planes: SharedVec<AsmHistoricalPlane>,
    /// Exact circular cone carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub surface_cones: SharedVec<AsmHistoricalCone>,
    /// Model-space axes of axis-bearing analytic surface carriers in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub surface_axes: SharedVec<AsmHistoricalSurfaceAxis>,
    pub curves: PagedSlots,
    /// Model-space axes of axis-bearing curve carriers in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub curve_axes: SharedVec<AsmHistoricalCurveAxis>,
    pub pcurves: PagedSlots,
    /// Persistent tag groups attached to face and edge revisions in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub persistent_subentity_tags: SharedVec<AsmHistoricalPersistentSubentityTag>,
    /// The picks that the faces and edges of this state are tagged with.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub pick_tags: SharedVec<AsmHistoricalPickTags>,
    /// The last persistent design link of each body in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub body_design_links: SharedVec<AsmHistoricalBodyDesignLink>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub body_regions: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub region_shells: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub shell_faces: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub shell_wire_edges: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub shell_free_vertices: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub face_loops: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub loop_coedges: SharedVec<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub coedge_topology: SharedVec<AsmHistoricalCoedge>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub edge_vertices: SharedVec<AsmHistoricalEdge>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub face_surfaces: SharedVec<AsmHistoricalCarrierBinding>,
    /// Whether each face's normal agrees with its surface carrier's normal.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub face_senses: SharedVec<AsmHistoricalFaceSense>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub edge_curves: SharedVec<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub coedge_pcurves: SharedVec<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub vertex_points: SharedVec<AsmHistoricalCarrierBinding>,
    /// Model-space values of the point carriers in this historical state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub point_positions: SharedVec<AsmHistoricalPoint>,
    /// Model-space samples of the bounded curve carriers of edges in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub edge_samples: SharedVec<AsmHistoricalEdgeSample>,
    /// Model-space carrier surfaces of faces in this state.
    #[serde(default, skip_serializing_if = "SharedVec::is_empty")]
    pub face_samples: SharedVec<AsmHistoricalFaceSample>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalEnvelope {
    pub entity: i64,
    pub boundary: Vec<i64>,
    pub low: Point3,
    pub high: Point3,
}

const SORTED_UNKNOWN: u8 = 0;
const SORTED_NO: u8 = 1;
const SORTED_YES: u8 = 2;

pub const PAGE_TARGET: usize = 256;
pub const PAGE_MAX: usize = 512;
pub const PAGE_MIN: usize = 64;

pub(crate) const fn checked_div_ceil(value: usize, divisor: usize) -> Option<usize> {
    if divisor == 0 {
        return None;
    }
    if value == 0 {
        return Some(0);
    }
    match value.checked_sub(1) {
        Some(prev) => match prev.checked_div(divisor) {
            Some(q) => q.checked_add(1),
            None => None,
        },
        None => None,
    }
}

pub type PagedSlots = SharedVec<i64>;

pub fn chunk_vec_into_pages<T>(mut data: Vec<T>) -> Vec<Arc<Vec<T>>> {
    if data.is_empty() {
        return Vec::new();
    }
    if data.len() <= PAGE_MAX {
        return vec![Arc::new(data)];
    }
    let Some(chunks) = checked_div_ceil(data.len(), PAGE_TARGET) else {
        return vec![Arc::new(data)];
    };
    let mut pages = Vec::new();
    drop(pages.try_reserve(chunks));
    let mut remaining_chunks = chunks;
    while remaining_chunks > 1 {
        let Some(size) = data.len().checked_div(remaining_chunks) else {
            break;
        };
        let Some(at) = data.len().checked_sub(size) else {
            break;
        };
        pages.push(Arc::new(data.split_off(at)));
        let Some(next) = remaining_chunks.checked_sub(1) else {
            break;
        };
        remaining_chunks = next;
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
    if let Some(cap) = pages.len().checked_add(1) {
        drop(prefix.try_reserve(cap));
    }
    let mut total = 0_usize;
    prefix.push(0);
    for page in pages {
        if let Some(next) = total.checked_add(page.len()) {
            total = next;
        }
        prefix.push(total);
    }
    (prefix, total)
}
struct SharedVecInner<T> {
    pages: Vec<Arc<Vec<T>>>,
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

#[derive(Debug)]
pub struct SharedVec<T>(std::sync::Arc<SharedVecInner<T>>);

type SharedVecFlatten<'a, T> = std::iter::FlatMap<
    std::slice::Iter<'a, Arc<Vec<T>>>,
    std::slice::Iter<'a, T>,
    fn(&'a Arc<Vec<T>>) -> std::slice::Iter<'a, T>,
>;

pub struct SharedVecIter<'a, T> {
    inner: SharedVecFlatten<'a, T>,
    remaining: usize,
}

impl<T> Clone for SharedVecIter<'_, T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            remaining: self.remaining,
        }
    }
}

impl<'a, T> Iterator for SharedVecIter<'a, T> {
    type Item = &'a T;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let item = self.inner.next()?;
        self.remaining = self.remaining.checked_sub(1)?;
        Some(item)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<T> DoubleEndedIterator for SharedVecIter<'_, T> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let item = self.inner.next_back()?;
        self.remaining = self.remaining.checked_sub(1)?;
        Some(item)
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
    pub fn len(&self) -> usize {
        self.0.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    #[inline]
    pub fn is_unique(&self) -> bool {
        std::sync::Arc::strong_count(&self.0) == 1
    }

    #[inline]
    pub fn pages(&self) -> &[Arc<Vec<T>>] {
        &self.0.pages
    }

    #[inline]
    pub fn page_prefix(&self) -> &[usize] {
        &self.0.prefix
    }

    #[inline]
    pub fn first(&self) -> Option<&T> {
        self.0.pages.first()?.first()
    }

    #[inline]
    pub fn get(&self, index: usize) -> Option<&T> {
        if index >= self.0.len {
            return None;
        }
        let pages = &self.0.pages;
        if pages.len() == 1 {
            return pages[0].get(index);
        }
        let page_idx = self
            .0
            .prefix
            .partition_point(|&end| end <= index)
            .checked_sub(1)?;
        let offset = index.checked_sub(*self.0.prefix.get(page_idx)?)?;
        pages.get(page_idx)?.get(offset)
    }

    #[inline]
    pub fn iter(&self) -> SharedVecIter<'_, T> {
        let page_iter: fn(&Arc<Vec<T>>) -> std::slice::Iter<'_, T> = |page| page.iter();
        SharedVecIter {
            inner: self.0.pages.iter().flat_map(page_iter),
            remaining: self.0.len,
        }
    }

    #[inline]
    pub fn contains(&self, value: &T) -> bool
    where
        T: PartialEq,
    {
        self.iter().any(|item| item == value)
    }

    #[inline]
    pub fn is_sorted_by_key<K: Ord>(&self, mut key: impl FnMut(&T) -> K) -> bool {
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
    pub fn partition_point(&self, mut pred: impl FnMut(&T) -> bool) -> usize {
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
        self.0.prefix[page_idx]
            .checked_add(pages[page_idx].partition_point(pred))
            .unwrap_or(self.0.len)
    }

    #[inline]
    pub fn binary_search(&self, target: &T) -> Result<usize, usize>
    where
        T: Ord,
    {
        self.binary_search_by(|item| item.cmp(target))
    }

    #[inline]
    pub fn binary_search_by_key<K: Ord>(
        &self,
        key: &K,
        mut f: impl FnMut(&T) -> K,
    ) -> Result<usize, usize> {
        self.binary_search_by(|item| f(item).cmp(key))
    }

    #[inline]
    fn binary_search_by(
        &self,
        mut compare: impl FnMut(&T) -> std::cmp::Ordering,
    ) -> Result<usize, usize> {
        let pages = &self.0.pages;
        if pages.is_empty() {
            return Err(0);
        }
        if pages.len() == 1 {
            return pages[0].binary_search_by(compare);
        }
        let page_idx =
            pages.partition_point(|page| page.last().is_some_and(|last| compare(last).is_lt()));
        if page_idx == pages.len() {
            return Err(self.0.len);
        }
        let base = self.0.prefix[page_idx];
        match pages[page_idx].binary_search_by(compare) {
            Ok(offset) => Ok(base.checked_add(offset).unwrap_or(self.0.len)),
            Err(offset) => Err(base.checked_add(offset).unwrap_or(self.0.len)),
        }
    }

    #[inline]
    pub fn take_pages_for_edit(&mut self) -> Vec<Arc<Vec<T>>> {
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

    #[inline]
    pub fn commit_pages(&mut self, pages: Vec<Arc<Vec<T>>>) {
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

    pub fn last_mut(&mut self) -> Option<&mut T>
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

    pub fn dedup(&mut self)
    where
        T: PartialEq + Clone,
    {
        self.edit_vec(Vec::dedup);
    }

    pub fn append(&mut self, other: &mut Self)
    where
        T: Clone,
    {
        if other.is_empty() {
            return;
        }
        self.edit_vec(|data| data.extend(other.iter().cloned()));
        other.clear();
    }

    pub fn sort_unstable_by_key<K: Ord>(&mut self, f: impl FnMut(&T) -> K)
    where
        T: Clone,
    {
        self.sort_with(|rows| rows.sort_unstable_by_key(f));
    }

    #[inline]
    pub fn clear(&mut self) {
        *self = Self::empty();
    }

    #[inline]
    pub fn push(&mut self, value: T)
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

    pub fn extend_from_slice(&mut self, rows: &[T])
    where
        T: Clone,
    {
        if rows.is_empty() {
            return;
        }
        let mut pages = self.take_pages_for_edit();
        let mut rest = rows;
        if let Some(last) = pages.last_mut() {
            if let Some(room) = PAGE_TARGET.checked_sub(last.len()).filter(|&r| r > 0) {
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

    pub fn extend(&mut self, iter: impl IntoIterator<Item = T>)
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

    fn edit_vec<R>(&mut self, edit: impl FnOnce(&mut Vec<T>) -> R) -> R
    where
        T: Clone,
    {
        let mut data = self.to_vec();
        let result = edit(&mut data);
        self.commit_pages(chunk_vec_into_pages(data));
        result
    }

    pub fn insert(&mut self, index: usize, value: T)
    where
        T: Clone,
    {
        self.edit_vec(|data| data.insert(index, value));
    }

    pub fn remove(&mut self, index: usize) -> T
    where
        T: Clone,
    {
        self.edit_vec(|data| data.remove(index))
    }

    pub fn pop(&mut self) -> Option<T>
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

    pub fn retain(&mut self, mut f: impl FnMut(&T) -> bool)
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

    pub fn iter_mut(&mut self) -> SharedVecIterMut<'_, T>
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

    pub fn reverse(&mut self)
    where
        T: Clone,
    {
        self.edit_vec(|data| data.reverse());
    }

    #[inline]
    pub fn to_vec(&self) -> Vec<T>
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

    pub fn sort_unstable(&mut self)
    where
        T: Ord + Clone,
    {
        self.sort_with(<[T]>::sort_unstable);
    }

    pub fn sort_by_key<K: Ord>(&mut self, f: impl FnMut(&T) -> K)
    where
        T: Clone,
    {
        self.sort_with(|rows| rows.sort_by_key(f));
    }

    fn sort_with(&mut self, sort: impl FnOnce(&mut [T]))
    where
        T: Clone,
    {
        if self.0.len <= 1 {
            return;
        }
        self.edit_vec(|data| sort(data));
    }

    pub fn reserve_total(&mut self, total: usize) {
        if total > PAGE_MAX || self.0.pages.len() > 1 {
            return;
        }
        if let Some(inner) = std::sync::Arc::get_mut(&mut self.0) {
            if let Some(page) = inner.pages.first_mut() {
                if let Some(vec) = std::sync::Arc::get_mut(page) {
                    if let Some(missing) = total.checked_sub(vec.len()) {
                        drop(vec.try_reserve(missing));
                    }
                }
            }
        }
    }
}

impl SharedVec<i64> {
    #[inline]
    pub fn has_adjacent_equal(&self) -> bool {
        self.any_adjacent(|before, value| before == value)
    }

    #[inline]
    pub fn is_strictly_sorted(&self) -> bool {
        !self.any_adjacent(|before, value| before >= value)
    }

    #[inline]
    pub fn has_descending_adjacent(&self) -> bool {
        self.any_adjacent(|before, value| before > value)
    }

    #[inline]
    fn any_adjacent(&self, holds: impl Fn(i64, i64) -> bool) -> bool {
        let mut before: Option<i64> = None;
        for page in &self.0.pages {
            for &value in page.iter() {
                if before.is_some_and(|before| holds(before, value)) {
                    return true;
                }
                before = Some(value);
            }
        }
        false
    }
}

impl<T: AsmHistoricalRow> SharedVec<T> {
    #[inline]
    pub fn in_key_order(&self) -> bool {
        match self.0.sorted.load(std::sync::atomic::Ordering::Relaxed) {
            SORTED_YES => true,
            SORTED_NO => false,
            _ => {
                let sorted = self.is_sorted_by_key(T::key);
                self.0.sorted.store(
                    if sorted { SORTED_YES } else { SORTED_NO },
                    std::sync::atomic::Ordering::Relaxed,
                );
                sorted
            }
        }
    }
}

impl AsmHistoricalRow for i64 {
    #[inline]
    fn key(&self) -> i64 {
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
            self.0.prefix[1..].partition_point(|&end| end <= index)
        };
        let base = self.0.prefix[page_idx];
        assert!(index >= base, "SharedVec index precedes page start");
        &pages[page_idx][index.abs_diff(base)]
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
            inner.prefix[1..].partition_point(|&end| end <= index)
        };
        let base = inner.prefix[page_idx];
        assert!(index >= base, "SharedVec index precedes page start");
        let offset = index.abs_diff(base);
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

pub struct SharedVecIterMut<'a, T: Clone> {
    pages: std::slice::IterMut<'a, Arc<Vec<T>>>,
    front: std::slice::IterMut<'a, T>,
}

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
pub struct AsmHistoricalEnvelopeCache<T = SharedVec<AsmHistoricalEnvelope>>(T);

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

pub trait AsmHistoricalEnvelopeDeltaMarker {}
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedStr(Arc<str>);

impl SharedStr {
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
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
pub struct AsmHistoricalPersistentSubentityTag {
    pub entity_kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind,
    pub entity_ref: i64,
    pub selector: i64,
    pub token: SharedStr,
    #[serde(default, skip_serializing_if = "is_default")]
    pub token_integer: u32,
    /// The word after the Design references, which separates groups with one
    /// token and the same references. Envelope version 2 stores none.
    #[serde(default, skip_serializing_if = "is_default")]
    pub discriminator: u32,
    #[serde(with = "arc_i64_slice_serde")]
    pub design_references: Arc<[i64]>,
    pub ordinal: u32,
}

/// The Design picks whose record indices the tracking attributes of one
/// historical face or edge store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalPickTags {
    pub entity_ref: i64,
    pub entity_kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind,
    /// Distinct Design record indices in ascending order.
    pub picks: Vec<u32>,
}

impl AsmHistoricalRow for AsmHistoricalPickTags {
    fn key(&self) -> i64 {
        self.entity_ref
    }
}

/// The last persistent design link attached to one historical body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalBodyDesignLink {
    pub body: i64,
    pub design_id: String,
    pub design_reference: i64,
    /// The group of the link states a length other than that of its Design id.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub length_assumed: bool,
    /// The links of the body before this one, in the order of their ordinals.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<DesignBodyLink>,
}

/// Stable axis-bearing curve carrier value in one historical B-rep state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalCurveAxis {
    pub curve: i64,
    pub origin: Point3,
    pub direction: Vector3,
}

/// Stable axis line of one cylinder, cone, or torus carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalSurfaceAxis {
    pub surface: i64,
    pub origin: Point3,
    pub direction: Vector3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalSurfaceRadius {
    pub surface: i64,
    pub radius: f64,
}

/// Stable geometry of one right-circular cylinder carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalCylinder {
    pub surface: i64,
    pub origin: Point3,
    pub axis: Vector3,
    pub radius: f64,
}

impl AsmHistoricalCylinder {
    pub fn axis_line(&self) -> Option<(Point3, UnitVector3)> {
        Some((self.origin, UnitVector3::normalized(self.axis)?))
    }
}

/// Stable geometry of one circular cone carrier with a nonzero half angle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalCone {
    pub surface: i64,
    /// The apex, which a motion of the surface carries with it.
    pub apex: Point3,
    /// The unit axis along which the signed half angle opens the cone.
    pub axis: Vector3,
    /// The signed half angle in radians.
    pub half_angle: f64,
}

/// Stable geometry of one plane carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalPlane {
    pub surface: i64,
    pub origin: Point3,
    pub normal: Vector3,
}

impl AsmHistoricalPlane {
    pub fn point_normal(&self) -> Option<(Point3, UnitVector3)> {
        Some((self.origin, UnitVector3::normalized(self.normal)?))
    }
}

/// Stable point-carrier value in one historical B-rep state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalPoint {
    pub point: i64,
    pub position: Point3,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AsmHistoricalEdgeSampleExtra {
    pub bounds: Option<[Point3; 2]>,
    pub carrier: Option<HistoricalEdgeCarrier>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AsmHistoricalEdgeSample {
    pub edge: i64,
    pub interior: Point3,
    pub tangent: Option<Vector3>,
    extra: Option<Box<AsmHistoricalEdgeSampleExtra>>,
}

impl AsmHistoricalEdgeSample {
    pub fn new(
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

    pub fn compact(edge: i64, interior: Point3, tangent: Option<Vector3>) -> Self {
        Self {
            edge,
            interior,
            tangent,
            extra: None,
        }
    }

    #[inline]
    pub fn bounds(&self) -> Option<&[Point3; 2]> {
        self.extra.as_ref().and_then(|extra| extra.bounds.as_ref())
    }

    #[inline]
    pub fn carrier(&self) -> Option<&HistoricalEdgeCarrier> {
        self.extra.as_ref().and_then(|extra| extra.carrier.as_ref())
    }
}

impl Serialize for AsmHistoricalEdgeSample {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AsmHistoricalEdgeSampleWireRef {
            edge: self.edge,
            interior: self.interior,
            tangent: self.tangent,
            bounds: self.extra.as_ref().and_then(|extra| extra.bounds.as_ref()),
            carrier: self.carrier(),
        }
        .serialize(serializer)
    }
}

crate::wire_forms::wire_forms! {
    #[derive(Deserialize)]
    struct AsmHistoricalEdgeSampleWire;
    #[derive(Serialize)]
    struct AsmHistoricalEdgeSampleWireRef<'a>;
    {
        edge: i64,
        interior: Point3,
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_edge_sample_tangent")]
        tangent: Option<Vector3>,
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_edge_sample_bounds")]
        bounds: Option<[Point3; 2]> => Option<&'a [Point3; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "deserialize_edge_sample_carrier")]
        carrier: Option<HistoricalEdgeCarrier> => Option<&'a HistoricalEdgeCarrier>,
    }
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
pub struct HistoricalEdgeCarrier {
    pub curve: HistoricalEdgeCurve,
    /// Parameter interval of the edge on `curve`, lower endpoint first.
    pub range: cadmpeg_ir::scalar::ParameterInterval,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SharedHistoricalNurbsCurve(pub std::sync::Arc<cadmpeg_ir::geometry::nurbs::NurbsCurve>);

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
pub enum HistoricalEdgeCurve {
    Line(cadmpeg_ir::geometry::analytic::LineCurve),
    Circle(cadmpeg_ir::geometry::analytic::CircleCurve),
    Ellipse(cadmpeg_ir::geometry::analytic::EllipseCurve),
    Parabola(cadmpeg_ir::geometry::analytic::ParabolaCurve),
    Hyperbola(cadmpeg_ir::geometry::analytic::HyperbolaCurve),
    Nurbs(SharedHistoricalNurbsCurve),
}

impl HistoricalEdgeCurve {
    pub fn from_solved(geometry: &cadmpeg_ir::geometry::SolvedCurveGeometry) -> Option<Self> {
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

#[derive(Debug, Clone, PartialEq)]
pub struct SharedHistoricalNurbsSurface(
    pub std::sync::Arc<cadmpeg_ir::geometry::nurbs::NurbsSurface>,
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
pub enum HistoricalFaceSurface {
    Plane(cadmpeg_ir::geometry::analytic::PlaneSurface),
    Cylinder(cadmpeg_ir::geometry::analytic::CylinderSurface),
    Cone(cadmpeg_ir::geometry::analytic::ConeSurface),
    Sphere(cadmpeg_ir::geometry::analytic::SphereSurface),
    Torus(cadmpeg_ir::geometry::analytic::TorusSurface),
    Nurbs(SharedHistoricalNurbsSurface),
}

macro_rules! map_face_surface {
    ($surface:expr, $target:ident) => {
        match $surface {
            Self::Plane(surface) => $target::Plane(*surface),
            Self::Cylinder(surface) => $target::Cylinder(*surface),
            Self::Cone(surface) => $target::Cone(*surface),
            Self::Sphere(surface) => $target::Sphere(*surface),
            Self::Torus(surface) => $target::Torus(*surface),
            Self::Nurbs(surface) => $target::Nurbs(surface.0.as_ref().clone()),
        }
    };
}

impl HistoricalFaceSurface {
    pub fn inline(&self) -> cadmpeg_ir::geometry::InlineSurface {
        use cadmpeg_ir::geometry::InlineSurface;
        map_face_surface!(self, InlineSurface)
    }

    pub fn from_solved(geometry: &cadmpeg_ir::geometry::SolvedSurfaceGeometry) -> Option<Self> {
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

    pub fn to_solved(&self) -> cadmpeg_ir::geometry::SolvedSurfaceGeometry {
        use cadmpeg_ir::geometry::SolvedSurfaceGeometry as Solved;
        map_face_surface!(self, Solved)
    }
}

/// Carrier surface of one face and the face's sense on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalFaceSample {
    pub face: i64,
    pub surface: HistoricalFaceSurface,
    pub reversed: bool,
}

/// Ordered stable entity-slot relation in a historical B-rep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalRelation {
    pub owner_ref: i64,
    pub member_refs: Vec<i64>,
}

impl AsmHistoricalTopology {
    pub fn outward_normal(&self, slot: i64) -> Option<Vector3> {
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

    /// Walk upward from a historical entity slot to its owning face slot(s).
    ///
    /// Coedge-to-loop membership checks `loop_coedges` first and falls back to
    /// `coedge_topology.owner_loop` when a coedge is absent from `loop_coedges`.
    pub fn entity_faces(
        &self,
        kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind,
        entity_ref: i64,
        include_boundary: bool,
        require_live_face: bool,
    ) -> fast_map::FastSet<i64> {
        use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

        let mut faces = fast_map::FastSet::default();
        let mut loop_slots = fast_map::FastSet::default();
        let add_coedge_loops = |coedge_ref: i64, out: &mut fast_map::FastSet<i64>| {
            let mut found = false;
            for relation in self
                .loop_coedges
                .iter()
                .filter(|relation| relation.member_refs.contains(&coedge_ref))
            {
                out.insert(relation.owner_ref);
                found = true;
            }
            if !found {
                for coedge in self
                    .coedge_topology
                    .iter()
                    .filter(|coedge| coedge.coedge == coedge_ref)
                {
                    out.insert(coedge.owner_loop);
                }
            }
        };
        let add_edge_loops = |edge_ref: i64, out: &mut fast_map::FastSet<i64>| {
            for coedge in self
                .coedge_topology
                .iter()
                .filter(|coedge| coedge.edge == edge_ref)
            {
                add_coedge_loops(coedge.coedge, out);
            }
        };
        match kind {
            AsmHistoricalEntityKind::Face => {
                if !require_live_face || self.faces.contains(&entity_ref) {
                    faces.insert(entity_ref);
                }
                return faces;
            }
            AsmHistoricalEntityKind::Loop => {
                loop_slots.insert(entity_ref);
            }
            AsmHistoricalEntityKind::Coedge => {
                add_coedge_loops(entity_ref, &mut loop_slots);
            }
            AsmHistoricalEntityKind::Pcurve => {
                for binding in self
                    .coedge_pcurves
                    .iter()
                    .filter(|binding| binding.carrier == Some(entity_ref))
                {
                    add_coedge_loops(binding.entity, &mut loop_slots);
                }
            }
            AsmHistoricalEntityKind::Surface => {
                for binding in self
                    .face_surfaces
                    .iter()
                    .filter(|binding| binding.carrier == entity_ref)
                {
                    faces.insert(binding.entity);
                }
                return faces;
            }
            AsmHistoricalEntityKind::Edge if include_boundary => {
                add_edge_loops(entity_ref, &mut loop_slots);
            }
            AsmHistoricalEntityKind::Curve if include_boundary => {
                for binding in self
                    .edge_curves
                    .iter()
                    .filter(|binding| binding.carrier == Some(entity_ref))
                {
                    add_edge_loops(binding.entity, &mut loop_slots);
                }
            }
            AsmHistoricalEntityKind::Vertex if include_boundary => {
                for edge in self
                    .edge_vertices
                    .iter()
                    .filter(|edge| edge.start_vertex == entity_ref || edge.end_vertex == entity_ref)
                {
                    add_edge_loops(edge.edge, &mut loop_slots);
                }
            }
            AsmHistoricalEntityKind::Point if include_boundary => {
                let mut vertices = fast_map::FastSet::default();
                for binding in self
                    .vertex_points
                    .iter()
                    .filter(|binding| binding.carrier == entity_ref)
                {
                    vertices.insert(binding.entity);
                }
                for edge in self.edge_vertices.iter().filter(|edge| {
                    vertices.contains(&edge.start_vertex) || vertices.contains(&edge.end_vertex)
                }) {
                    add_edge_loops(edge.edge, &mut loop_slots);
                }
            }
            _ => return faces,
        }
        for face in self
            .face_loops
            .iter()
            .filter(|relation| {
                relation
                    .member_refs
                    .iter()
                    .any(|loop_slot| loop_slots.contains(loop_slot))
            })
            .map(|relation| relation.owner_ref)
        {
            faces.insert(face);
        }
        faces
    }
}

/// Stable topology links of one historical coedge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalCoedge {
    pub coedge: i64,
    pub owner_loop: i64,
    pub edge: i64,
    pub next: i64,
    pub previous: i64,
    pub radial_next: i64,
}

/// Ordered endpoint links of one historical edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalEdge {
    pub edge: i64,
    pub start_vertex: i64,
    pub end_vertex: i64,
}

/// Stable binding from a topology entity to its required geometry carrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalCarrierBinding {
    pub entity: i64,
    pub carrier: i64,
}

/// Orientation of one face relative to its surface carrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalFaceSense {
    pub face: i64,
    /// The face normal agrees with the carrier normal.
    pub forward: bool,
}

/// Stable binding from a topology entity to its optional geometry carrier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalOptionalCarrierBinding {
    pub entity: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier"
    )]
    pub carrier: Option<i64>,
}

/// Forward change from the older `next_ref` neighbour, or empty on the tail.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalTransition {
    #[serde(skip)]
    pub geometry_unchanged: bool,
    /// Older state identity; absent only at the end of the reverse-history chain.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_previous_state_id"
    )]
    pub previous_state_id: Option<i64>,
    /// Changes across the complete normalized `RecordTable`.
    pub records: AsmHistoricalEntityDelta,
    /// Changes restricted to each normalized topology family.
    pub topology: AsmHistoricalTopologyDelta,
    /// Revisions of inserted and updated record slots, sorted by slot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub record_revisions: Vec<AsmEntityVersion>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub rows: AsmHistoricalRowsDelta,
}

/// Stable entity slots inserted, deleted, or assigned a different record revision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalEntityDelta {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserted: Vec<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated: Vec<i64>,
}

impl AsmHistoricalEntityDelta {
    pub fn is_empty(&self) -> bool {
        self.inserted.is_empty() && self.deleted.is_empty() && self.updated.is_empty()
    }
}

/// Per-family topology changes between two complete historical states.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsmHistoricalTopologyDelta {
    pub bodies: AsmHistoricalEntityDelta,
    pub regions: AsmHistoricalEntityDelta,
    pub shells: AsmHistoricalEntityDelta,
    pub faces: AsmHistoricalEntityDelta,
    pub loops: AsmHistoricalEntityDelta,
    pub coedges: AsmHistoricalEntityDelta,
    pub edges: AsmHistoricalEntityDelta,
    pub vertices: AsmHistoricalEntityDelta,
    pub points: AsmHistoricalEntityDelta,
    pub surfaces: AsmHistoricalEntityDelta,
    pub curves: AsmHistoricalEntityDelta,
    pub pcurves: AsmHistoricalEntityDelta,
}

#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "AsmHistoryRecordWire")]
pub struct AsmHistoryRecord {
    pub id: SharedText,
    pub parent: SharedText,
    pub revision_id: Option<i64>,
    pub byte_offset: u64,
    pub framing: AsmHistoryRecordFraming,
    pub raw_bytes: NativeBytes<Vec<u8>>,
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
pub enum AsmHistoryRecordFraming {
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
    pub fn name(&self) -> &str {
        match &self.framing {
            AsmHistoryRecordFraming::Framed { name, .. } => name,
            AsmHistoryRecordFraming::Opaque { .. } => "opaque_history_payload",
        }
    }

    pub fn framing_error(&self) -> Option<&str> {
        match &self.framing {
            AsmHistoryRecordFraming::Framed { .. } => None,
            AsmHistoryRecordFraming::Opaque { error } => Some(error),
        }
    }
}

crate::wire_forms::wire_forms! {
    #[derive(Debug, Clone, PartialEq, Deserialize)]
    struct AsmHistoryRecordWire;
    #[derive(Serialize)]
    struct AsmHistoryRecordWireRef<'a>;
    {
        id: SharedText => &'a str,
        parent: SharedText => &'a str,
        /// Construction-history revision identity paired from the ordered
        /// old-reference run; absent only for the stream terminator or an opaque
        /// snapshot whose pairing cannot be established.
        #[serde(default, deserialize_with = "deserialize_revision_id", skip_serializing_if = "Option::is_none")]
        revision_id: Option<i64>,
        /// Snapshot-local record ordinal. This is not the revision identity.
        index: u64,
        /// Byte offset of the record in the decompressed ASM stream.
        #[serde(default)]
        byte_offset: u64,
        name: String => &'a str,
        /// Framing failure that forced this span to remain opaque.
        #[serde(default, deserialize_with = "deserialize_framing_error", skip_serializing_if = "Option::is_none")]
        framing_error: Option<String> => Option<&'a str>,
        /// Ordered `0x0c` entity-reference tokens in the history revision namespace.
        #[serde(default, skip_serializing_if = "<[i64]>::is_empty")]
        entity_references: Vec<i64> => &'a [i64],
        raw_bytes: NativeBytes<Vec<u8>> => NativeBytes<&'a [u8]>,
    }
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

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SharedText(Arc<str>);

impl SharedText {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn shared(&self) -> Arc<str> {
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

crate::wire_forms::wire_forms! {
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmBulletinBoard;
#[derive(Serialize)]
pub(crate) struct AsmBulletinBoardRow<'a>;
{
pub id: SharedText => &'a str,
pub parent: SharedText => &'a str,
pub byte_offset: u64,
pub owner_ref: i64,
pub number: i64,
pub changes: Vec<AsmEntityChange> => [(); 0],
}
}

impl<'a> From<&'a AsmBulletinBoard> for AsmBulletinBoardRow<'a> {
    fn from(board: &'a AsmBulletinBoard) -> Self {
        Self {
            id: &board.id,
            parent: &board.parent,
            byte_offset: board.byte_offset,
            owner_ref: board.owner_ref,
            number: board.number,
            changes: [],
        }
    }
}

#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "AsmEntityChangeSerde")]
pub struct AsmEntityChange {
    pub id: SharedText,
    pub parent: SharedText,
    pub byte_offset: u64,
    pub kind: AsmEntityChangeKind,
}

impl Serialize for AsmEntityChange {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let kind = match self.kind {
            AsmEntityChangeKind::Insert { .. } => AsmEntityChangeKindWire::Insert,
            AsmEntityChangeKind::Delete { .. } => AsmEntityChangeKindWire::Delete,
            AsmEntityChangeKind::Update { .. } => AsmEntityChangeKindWire::Update,
        };
        let (old_ref, new_ref) = self.refs();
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
pub enum AsmEntityChangeKind {
    Insert { new: i64 },
    Delete { old: i64 },
    Update { old: i64, new: i64 },
}

impl AsmEntityChange {
    fn refs(&self) -> (Option<i64>, Option<i64>) {
        match self.kind {
            AsmEntityChangeKind::Insert { new } => (None, Some(new)),
            AsmEntityChangeKind::Delete { old } => (Some(old), None),
            AsmEntityChangeKind::Update { old, new } => (Some(old), Some(new)),
        }
    }

    pub fn old_ref(&self) -> Option<i64> {
        self.refs().0
    }

    pub fn new_ref(&self) -> Option<i64> {
        self.refs().1
    }
}

crate::wire_forms::wire_forms! {
    #[derive(Debug, Clone, PartialEq, Deserialize)]
    struct AsmEntityChangeSerde;
    #[derive(Serialize)]
    struct AsmEntityChangeWireRef<'a>;
    {
        id: SharedText => &'a str,
        parent: SharedText => &'a str,
        byte_offset: u64,
        kind: AsmEntityChangeKindWire,
        #[serde(default, deserialize_with = "deserialize_old_ref", skip_serializing_if = "Option::is_none")]
        old_ref: Option<i64>,
        #[serde(default, deserialize_with = "deserialize_new_ref", skip_serializing_if = "Option::is_none")]
        new_ref: Option<i64>,
    }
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
mod tests {
    use super::{AsmDeltaState, AsmHistoricalTopology};
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn transient_envelopes_preserve_topology_identity_and_wire() {
        use super::{AsmHistoricalEnvelope, AsmHistoricalRowDelta, AsmHistoricalRowsDelta};

        let empty = AsmHistoricalTopology::default();
        let mut cached = empty.clone();
        cached.face_envelopes.push(AsmHistoricalEnvelope {
            entity: 1,
            boundary: vec![2, 3, 4],
            low: cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            high: cadmpeg_ir::math::Point3::new(1.0, 1.0, 1.0),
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
    fn a_rows_delta_of_tags_changes_no_shape() {
        use super::{AsmHistoricalEntityTags, AsmHistoricalPickTags, AsmHistoricalRowsDelta};

        let mut rows = AsmHistoricalRowsDelta::default();
        assert!(rows.changes_tags_alone());
        rows.pick_tags.set.push(AsmHistoricalPickTags {
            entity_ref: 7,
            entity_kind: crate::records::topology::body_recipe::AsmHistoricalEntityKind::Edge,
            picks: vec![3],
        });
        rows.persistent_subentity_tags
            .set
            .push(AsmHistoricalEntityTags {
                entity_ref: 7,
                tags: Vec::new(),
            });
        assert!(rows.changes_tags_alone());
        rows.point_positions.removed.push(9);
        assert!(!rows.changes_tags_alone());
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
            crate::bytes::test_support::assert_wire_preserved::<super::AsmHistoryRecord>(&wire(
                fields,
            ));
        }
        for fields in [
            r#""edge","framing_error":"invalid frame""#,
            r#""opaque_history_payload","framing_error":"invalid frame","entity_references":[7]"#,
        ] {
            crate::bytes::test_support::assert_wire_refused::<super::AsmHistoryRecord>(
                &wire(fields),
                &["framing_error"],
            );
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_stream_size, i64, "stream_size");
cadmpeg_core::named_optional_field!(deserialize_larger_stream_size, i64, "larger_stream_size");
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
pub enum AsmTopologyScope {
    #[default]
    Complete,
    Retained,
}

/// Rows inserted or replaced, and keys removed from one keyed family. In a
/// family with shared keys, `set` holds every row of each key it replaces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalRowDelta<R> {
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<R>,
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<i64>,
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
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.removed.is_empty()
    }
}

pub trait AsmHistoricalRow: Clone + PartialEq {
    /// Rows keyed by a surface or curve slot can share their key: a state
    /// names one carrier slot more than once when a blend face's base surface
    /// and its support share it.
    const SHARED_KEYS: bool = false;
    fn key(&self) -> i64;
}

/// Persistent tag groups of one historical face or edge, in decode order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalEntityTags {
    pub entity_ref: i64,
    pub tags: Vec<AsmHistoricalPersistentSubentityTag>,
}

/// A stable slot that a historical surface or curve list names more than once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalSlotRepeat {
    pub slot: i64,
    pub count: u32,
}

impl AsmHistoricalRow for AsmHistoricalSlotRepeat {
    fn key(&self) -> i64 {
        self.slot
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AsmHistoricalRowsDelta {
    #[serde(skip)]
    pub face_envelopes: AsmHistoricalEnvelopeCache<AsmHistoricalRowDelta<AsmHistoricalEnvelope>>,
    #[serde(skip)]
    pub edge_envelopes: AsmHistoricalEnvelopeCache<AsmHistoricalRowDelta<AsmHistoricalEnvelope>>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub surface_repeats: AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub curve_repeats: AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub surface_radii: AsmHistoricalRowDelta<AsmHistoricalSurfaceRadius>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub surface_cylinders: AsmHistoricalRowDelta<AsmHistoricalCylinder>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub surface_planes: AsmHistoricalRowDelta<AsmHistoricalPlane>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub surface_cones: AsmHistoricalRowDelta<AsmHistoricalCone>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub surface_axes: AsmHistoricalRowDelta<AsmHistoricalSurfaceAxis>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub curve_axes: AsmHistoricalRowDelta<AsmHistoricalCurveAxis>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub persistent_subentity_tags: AsmHistoricalRowDelta<AsmHistoricalEntityTags>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub pick_tags: AsmHistoricalRowDelta<AsmHistoricalPickTags>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub body_regions: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub region_shells: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub shell_faces: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub shell_wire_edges: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub shell_free_vertices: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub body_design_links: AsmHistoricalRowDelta<AsmHistoricalBodyDesignLink>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub face_loops: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub loop_coedges: AsmHistoricalRowDelta<AsmHistoricalRelation>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub coedge_topology: AsmHistoricalRowDelta<AsmHistoricalCoedge>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub edge_vertices: AsmHistoricalRowDelta<AsmHistoricalEdge>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub face_surfaces: AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub face_senses: AsmHistoricalRowDelta<AsmHistoricalFaceSense>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub vertex_points: AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub edge_curves: AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub coedge_pcurves: AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub point_positions: AsmHistoricalRowDelta<AsmHistoricalPoint>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub edge_samples: AsmHistoricalRowDelta<AsmHistoricalEdgeSample>,
    #[serde(default, skip_serializing_if = "AsmHistoricalRowDelta::is_empty")]
    pub face_samples: AsmHistoricalRowDelta<AsmHistoricalFaceSample>,
}

impl AsmHistoricalRowsDelta {
    /// Whether no row changes, other than the tags that the attributes of faces
    /// and edges store.
    pub fn changes_tags_alone(&self) -> bool {
        let Self {
            face_envelopes: _,
            edge_envelopes: _,
            persistent_subentity_tags: _,
            pick_tags: _,
            surface_repeats,
            curve_repeats,
            surface_radii,
            surface_cylinders,
            surface_planes,
            surface_cones,
            surface_axes,
            curve_axes,
            body_regions,
            region_shells,
            shell_faces,
            shell_wire_edges,
            shell_free_vertices,
            body_design_links,
            face_loops,
            loop_coedges,
            coedge_topology,
            edge_vertices,
            face_surfaces,
            face_senses,
            vertex_points,
            edge_curves,
            coedge_pcurves,
            point_positions,
            edge_samples,
            face_samples,
        } = self;
        surface_repeats.is_empty()
            && curve_repeats.is_empty()
            && surface_radii.is_empty()
            && surface_cylinders.is_empty()
            && surface_planes.is_empty()
            && surface_cones.is_empty()
            && surface_axes.is_empty()
            && curve_axes.is_empty()
            && body_regions.is_empty()
            && region_shells.is_empty()
            && shell_faces.is_empty()
            && shell_wire_edges.is_empty()
            && shell_free_vertices.is_empty()
            && body_design_links.is_empty()
            && face_loops.is_empty()
            && loop_coedges.is_empty()
            && coedge_topology.is_empty()
            && edge_vertices.is_empty()
            && face_surfaces.is_empty()
            && face_senses.is_empty()
            && vertex_points.is_empty()
            && edge_curves.is_empty()
            && coedge_pcurves.is_empty()
            && point_positions.is_empty()
            && edge_samples.is_empty()
            && face_samples.is_empty()
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AsmTransitionError {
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

pub use chain::AsmStateSnapshot;
pub use chain::{CachedRecordArchive, FamilySlots, HeldTopologies, MaterializedTopologies};
pub mod archive;
pub mod body_index;
pub mod chain;
pub mod face_points;
pub mod fast_map;
pub mod framing;
pub mod keyed_rows;
pub mod states;
pub mod surface_rows;
pub mod tail;
#[cfg(test)]
pub(crate) mod test_support;
