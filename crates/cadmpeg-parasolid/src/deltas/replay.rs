// SPDX-License-Identifier: Apache-2.0
//! Main-line replay of a partition's transmitted deltas.
//!
//! A main-line delta is backward: it turns the state at its mark into the
//! state at the mark's preceding mark. The partition and its deltas share one
//! node-index space, so one step removes the nodes the delta's map lists, adds
//! the images it restores, and overwrites shared nodes with their older
//! images.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use super::pmark_state::PmarkState;
use super::section::{MapEntry, SectionKind};
use crate::records::deltas::node::DeltasNode;
use crate::records::deltas::{DeltasEnd, DeltasRecords, EventContent, Metadata};
#[cfg(any(test, feature = "test-support"))]
use crate::records::node_type::{BODY, EDGE, FACE, GROUP, VERTEX};
use crate::records::primary::Node;
use crate::records::{PrimaryRecords, SchemaPlan};

/// Why a Deltas stream yields no main line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainLineError {
    /// The stream has no partition and current-mark prefix.
    MissingPrefix,
    /// Two marks in the stream share one node index.
    DuplicateMark {
        /// Node index of the mark.
        xmt: u32,
    },
    /// A mark on the main line names a preceding mark absent from the stream.
    MissingMark {
        /// Node index of the absent mark.
        xmt: u32,
    },
    /// The `preceding` links from the current mark return to a visited mark.
    Cycle {
        /// Node index of the revisited mark.
        xmt: u32,
    },
    /// The stream stopped before the sections of a main-line delta closed,
    /// or ended after a PMARK section whose last mark is not the initial
    /// mark.
    IncompleteDelta {
        /// Identifier of the mark whose delta is incomplete.
        identifier: u32,
    },
    /// The initial mark carries delta content.
    InitialDelta {
        /// Identifier of the initial mark.
        identifier: u32,
    },
    /// A main-line mark other than the initial mark has a forward delta.
    ForwardDelta {
        /// Identifier of the mark.
        identifier: u32,
    },
}

impl std::fmt::Display for MainLineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingPrefix => formatter.write_str("the deltas stream has no partition prefix"),
            Self::DuplicateMark { xmt } => write!(formatter, "two marks share node index {xmt}"),
            Self::MissingMark { xmt } => {
                write!(
                    formatter,
                    "the preceding mark {xmt} is absent from the stream"
                )
            }
            Self::Cycle { xmt } => write!(formatter, "the preceding links revisit mark {xmt}"),
            Self::IncompleteDelta { identifier } => {
                write!(formatter, "the delta of mark {identifier} is incomplete")
            }
            Self::InitialDelta { identifier } => {
                write!(
                    formatter,
                    "the initial mark {identifier} carries delta content"
                )
            }
            Self::ForwardDelta { identifier } => {
                write!(
                    formatter,
                    "the main-line mark {identifier} has a forward delta"
                )
            }
        }
    }
}

impl std::error::Error for MainLineError {}

/// Why a replay step was refused. The state stays at the mark before the step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayError {
    /// The partition's node sequence did not reach its terminator.
    PartitionIncomplete,
    /// Two partition nodes share one node index.
    DuplicateNode {
        /// Node index.
        xmt: u32,
    },
    /// A map entry names a node absent from the state.
    RemovedAbsent {
        /// Identifier of the mark whose delta was applied.
        mark: u32,
        /// Node index.
        xmt: u32,
    },
    /// A map entry names a node of another type.
    RemovedKind {
        /// Identifier of the mark whose delta was applied.
        mark: u32,
        /// Node index.
        xmt: u32,
        /// Node type the map entry names.
        expected: u16,
        /// Node type in the state.
        found: u16,
    },
    /// A restored image names a node present in the state.
    RestoredPresent {
        /// Identifier of the mark whose delta was applied.
        mark: u32,
        /// Node index.
        xmt: u32,
    },
    /// An older image names a node absent from the state.
    OlderAbsent {
        /// Identifier of the mark whose delta was applied.
        mark: u32,
        /// Node index.
        xmt: u32,
    },
    /// Two older images of one delta name one node.
    OlderRepeated {
        /// Identifier of the mark whose delta was applied.
        mark: u32,
        /// Node index.
        xmt: u32,
    },
    /// An older image has another type than the node it overwrites.
    OlderKind {
        /// Identifier of the mark whose delta was applied.
        mark: u32,
        /// Node index.
        xmt: u32,
        /// Node type of the older image.
        expected: u16,
        /// Node type in the state.
        found: u16,
    },
}

impl std::fmt::Display for ReplayError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PartitionIncomplete => {
                formatter.write_str("the partition node sequence is incomplete")
            }
            Self::DuplicateNode { xmt } => write!(formatter, "two partition nodes share index {xmt}"),
            Self::RemovedAbsent { mark, xmt } => {
                write!(formatter, "delta of mark {mark} removes absent node {xmt}")
            }
            Self::RemovedKind {
                mark,
                xmt,
                expected,
                found,
            } => write!(
                formatter,
                "delta of mark {mark} removes node {xmt} as type {expected}, the state holds type {found}"
            ),
            Self::RestoredPresent { mark, xmt } => {
                write!(formatter, "delta of mark {mark} restores present node {xmt}")
            }
            Self::OlderAbsent { mark, xmt } => {
                write!(formatter, "delta of mark {mark} overwrites absent node {xmt}")
            }
            Self::OlderRepeated { mark, xmt } => {
                write!(formatter, "delta of mark {mark} overwrites node {xmt} twice")
            }
            Self::OlderKind {
                mark,
                xmt,
                expected,
                found,
            } => write!(
                formatter,
                "delta of mark {mark} overwrites node {xmt} with type {expected}, the state holds type {found}"
            ),
        }
    }
}

impl std::error::Error for ReplayError {}

/// Why a state does not write as a partition transmit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransmitError {
    /// A node's field list differs from the field list its type was written
    /// with.
    SchemaMismatch {
        /// Node type.
        kind: u16,
    },
    /// The written stream does not frame back to the state's node types and
    /// indices.
    Reframe,
}

impl std::fmt::Display for TransmitError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SchemaMismatch { kind } => write!(
                formatter,
                "a type {kind} node has another field list than the type was written with"
            ),
            Self::Reframe => {
                formatter.write_str("the written partition does not frame back to the state")
            }
        }
    }
}

impl std::error::Error for TransmitError {}

/// The content of one delta.
#[derive(Debug, Clone, Default)]
struct Content<'r> {
    restored: Vec<DeltasNode<'r>>,
    removed: Vec<MapEntry>,
    older: Vec<DeltasNode<'r>>,
}

impl Content<'_> {
    fn is_empty(&self) -> bool {
        self.restored.is_empty() && self.removed.is_empty() && self.older.is_empty()
    }
}

/// One main-line delta: the change from the state at `Delta::mark` to the
/// state at [`Delta::target`].
#[derive(Debug, Clone)]
pub struct Delta<'r> {
    mark: PmarkState,
    target: PmarkState,
    content: Content<'r>,
}

#[cfg(any(test, feature = "test-support"))]
impl<'r> Delta<'r> {
    /// The mark the delta belongs to; the step starts at its state.
    #[must_use]
    pub const fn mark(&self) -> PmarkState {
        self.mark
    }

    /// Images of the nodes absent at the mark and present at the target.
    #[must_use]
    pub fn restored(&self) -> &[DeltasNode<'r>] {
        &self.content.restored
    }

    /// Images, at the target, of nodes present at both marks.
    #[must_use]
    pub fn older(&self) -> &[DeltasNode<'r>] {
        &self.content.older
    }

    /// The nodes present at the mark and absent at the target: the nodes the
    /// change from the target to the mark creates.
    #[must_use]
    pub fn created(&self) -> &[MapEntry] {
        &self.content.removed
    }

    /// Node indices of the GROUP nodes the change from the target to the mark
    /// creates.
    pub fn created_groups(&self) -> impl Iterator<Item = u32> + '_ {
        self.content
            .removed
            .iter()
            .filter(|entry| entry.kind() == GROUP)
            .map(|entry| entry.index())
    }
}

impl Delta<'_> {
    /// Node indices whose presence or image changes on this step.
    pub fn touched_xmt(&self) -> impl Iterator<Item = u32> + '_ {
        self.content
            .restored
            .iter()
            .map(DeltasNode::index)
            .chain(self.content.removed.iter().map(|entry| entry.index()))
            .chain(self.content.older.iter().map(DeltasNode::index))
    }

    /// The preceding mark; the step ends at its state.
    #[must_use]
    pub const fn target(&self) -> PmarkState {
        self.target
    }

    /// Whether the states at the mark and at the target are equal.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }
}

/// One closed section of a Deltas stream.
struct Section<'r> {
    kind: SectionKind,
    marks: Vec<PmarkState>,
    map: Vec<MapEntry>,
    nodes: Vec<DeltasNode<'r>>,
}

impl Section<'_> {
    const fn open() -> Self {
        Self {
            kind: SectionKind::Leading,
            marks: Vec::new(),
            map: Vec::new(),
            nodes: Vec::new(),
        }
    }
}

/// The closed sections of `records` and the prefix's current mark.
fn sections<'r>(
    records: &'r DeltasRecords<'_>,
) -> Result<(PmarkState, Vec<Section<'r>>), MainLineError> {
    let mut current = None;
    let mut out = Vec::new();
    let mut open = Section::open();
    for event in records.events() {
        match event.content() {
            EventContent::PartitionPrefix(prefix) => current = Some(prefix.current_pmark()),
            EventContent::Instance(_) => {
                open.nodes
                    .extend(DeltasNode::of_event(records.source(), event));
            }
            EventContent::Metadata(Metadata::Map { entries, .. }) => {
                open.map.extend_from_slice(entries);
            }
            EventContent::Metadata(Metadata::Pmark(mark)) => open.marks.push(*mark),
            EventContent::Metadata(Metadata::Terminator { closes, .. }) => {
                open.kind = *closes;
                out.push(std::mem::replace(&mut open, Section::open()));
            }
            EventContent::Header(_) | EventContent::Metadata(Metadata::FinalTerminator) => {}
        }
    }
    Ok((current.ok_or(MainLineError::MissingPrefix)?, out))
}

/// The marks from the one at node index `current` to the initial mark, or the
/// `preceding` link that leads to none.
fn preceding_marks(
    current: u32,
    marks: &BTreeMap<u32, PmarkState>,
) -> impl Iterator<Item = Result<PmarkState, MainLineError>> + '_ {
    let mut visited = BTreeSet::new();
    let mut next = Some(current);
    std::iter::from_fn(move || {
        let xmt = next.take()?;
        if !visited.insert(xmt) {
            return Some(Err(MainLineError::Cycle { xmt }));
        }
        let Some(mark) = marks.get(&xmt) else {
            return Some(Err(MainLineError::MissingMark { xmt }));
        };
        next = mark.preceding();
        Some(Ok(*mark))
    })
}

/// The marks of a Deltas stream that `preceding` links join to its current
/// mark, without the deltas between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkLine {
    /// The current mark, then each preceding mark that the stream holds.
    pub marks: Vec<PmarkState>,
    /// Why `marks` can lack a main-line mark. `None` when it ends at the
    /// initial mark.
    pub broken: Option<MainLineError>,
}

impl MarkLine {
    /// Follow `preceding` from the current mark, whatever deltas the stream
    /// holds. `None` when the stream has no partition and current-mark prefix.
    #[must_use]
    pub fn read(records: &DeltasRecords<'_>) -> Option<Self> {
        let mut current = None;
        let mut by_xmt = BTreeMap::new();
        let mut broken = None;
        for event in records.events() {
            let mark = match event.content() {
                EventContent::PartitionPrefix(prefix) => {
                    current = Some(prefix.current_pmark());
                    prefix.current_pmark()
                }
                EventContent::Metadata(Metadata::Pmark(mark)) => *mark,
                _ => continue,
            };
            if by_xmt.insert(mark.xmt(), mark).is_some() {
                broken = Some(MainLineError::DuplicateMark { xmt: mark.xmt() });
            }
        }
        let mut marks = Vec::new();
        for mark in preceding_marks(current?.xmt(), &by_xmt) {
            match mark {
                Ok(mark) => marks.push(mark),
                Err(error) => broken = Some(error),
            }
        }
        Some(Self { marks, broken })
    }
}

/// The main line of one partition's Deltas stream: the marks from the current
/// mark to the initial mark, and the delta between each adjacent pair.
#[derive(Debug, Clone)]
pub struct MainLine<'r> {
    source: &'r [u8],
    marks: Vec<PmarkState>,
    deltas: Vec<Delta<'r>>,
    #[cfg(any(test, feature = "test-support"))]
    off_line: usize,
}

impl<'r> MainLine<'r> {
    /// The main-line marks from the current mark to the initial mark.
    #[must_use]
    pub fn marks(&self) -> &[PmarkState] {
        &self.marks
    }

    #[cfg(any(test, feature = "test-support"))]
    /// The number of marks in the stream that are not on the main line.
    #[must_use]
    pub const fn off_line(&self) -> usize {
        self.off_line
    }

    #[cfg(any(test, feature = "test-support"))]
    /// The deltas whose change creates the node at `xmt`.
    pub fn deltas_creating(&self, xmt: u32) -> impl Iterator<Item = &Delta<'r>> + '_ {
        self.deltas
            .iter()
            .filter(move |delta| delta.created().iter().any(|entry| entry.index() == xmt))
    }

    /// Assign the stream's sections to its marks and follow `preceding` from
    /// the current mark to the initial mark.
    ///
    /// The leading section and the first map section hold the current mark's
    /// delta. Each PMARK section's nodes and the map section after it hold
    /// the delta of the section's last mark; its other marks have empty
    /// deltas. A PMARK section that ends the stream holds the initial mark
    /// last.
    ///
    /// # Errors
    ///
    /// Returns [`MainLineError`] when the stream has no prefix, a mark is
    /// repeated or absent, the links cycle, a main-line delta is incomplete
    /// or forward, or the initial mark carries content.
    pub fn read(records: &'r DeltasRecords<'_>) -> Result<Self, MainLineError> {
        let complete = *records.end() == DeltasEnd::Complete;
        let (current, sections) = sections(records)?;
        let mut sections = sections.into_iter().peekable();
        let mut by_xmt = BTreeMap::new();
        let mut contents = BTreeMap::<u32, Content<'r>>::new();
        let mut insert = |mark: PmarkState, content: Option<Content<'r>>| {
            contents.extend(content.map(|content| (mark.xmt(), content)));
            by_xmt.insert(mark.xmt(), mark).map_or(Ok(()), |_| {
                Err(MainLineError::DuplicateMark { xmt: mark.xmt() })
            })
        };
        let leading = sections
            .next_if(|section| section.kind == SectionKind::Leading)
            .map_or_else(Vec::new, |section| section.nodes);
        let first = sections.next_if(|section| section.kind == SectionKind::Map);
        let content = first.map(|map| Content {
            restored: leading,
            removed: map.map,
            older: map.nodes,
        });
        insert(current, content)?;
        while let Some(section) = sections.next() {
            if section.kind != SectionKind::Pmark {
                continue;
            }
            let map = sections.next_if(|next| next.kind == SectionKind::Map);
            let Some((last, earlier)) = section.marks.split_last() else {
                continue;
            };
            for mark in earlier {
                insert(*mark, Some(Content::default()))?;
            }
            let content = match map {
                Some(map) => Some(Content {
                    restored: section.nodes,
                    removed: map.map,
                    older: map.nodes,
                }),
                None if complete && last.preceding().is_none() => Some(Content {
                    restored: section.nodes,
                    ..Content::default()
                }),
                None => None,
            };
            insert(*last, content)?;
        }
        let mut marks = Vec::new();
        let mut line = Vec::new();
        for mark in preceding_marks(current.xmt(), &by_xmt) {
            let mark = mark?;
            let identifier = mark.identifier();
            let content = contents.remove(&mark.xmt());
            marks.push(mark);
            if mark.preceding().is_none() {
                if content.is_some_and(|content| !content.is_empty()) {
                    return Err(MainLineError::InitialDelta { identifier });
                }
            } else if mark.delta_is_forward() {
                return Err(MainLineError::ForwardDelta { identifier });
            } else {
                line.push(content.ok_or(MainLineError::IncompleteDelta { identifier })?);
            }
        }
        let deltas = line
            .into_iter()
            .zip(marks.windows(2))
            .map(|(content, pair)| Delta {
                mark: pair[0],
                target: pair[1],
                content,
            })
            .collect();
        Ok(Self {
            source: records.source(),
            #[cfg(any(test, feature = "test-support"))]
            off_line: by_xmt.len() - marks.len(),
            marks,
            deltas,
        })
    }

    /// The bytes of the Deltas stream this main line reads.
    #[must_use]
    pub const fn source(&self) -> &'r [u8] {
        self.source
    }

    /// The deltas in application order; delta `k` runs from mark `k` to
    /// mark `k + 1`.
    #[must_use]
    pub fn deltas(&self) -> &[Delta<'r>] {
        &self.deltas
    }

    /// Start a replay at the current mark from the partition's node sequence.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError::PartitionIncomplete`] when the partition's node
    /// sequence did not reach its terminator, and
    /// [`ReplayError::DuplicateNode`] when two of its nodes share an index.
    pub fn replay<'a>(
        &'a self,
        partition: &'r PrimaryRecords<'_>,
    ) -> Result<Replay<'a, 'r>, ReplayError> {
        let (header, end) = partition.frame().ok_or(ReplayError::PartitionIncomplete)?;
        let mut nodes = BTreeMap::new();
        let mut declarations = BTreeMap::new();
        for node in partition.nodes() {
            let xmt = node.index();
            declarations
                .entry(node.kind())
                .or_insert_with(|| node.declaration());
            if nodes.insert(xmt, StateNode::Partition(node)).is_some() {
                return Err(ReplayError::DuplicateNode { xmt });
            }
        }
        Ok(Replay {
            line: self,
            state: State {
                nodes,
                order: OnceCell::new(),
            },
            applied: 0,
            frame: Frame {
                header,
                end,
                declarations,
            },
            last_written_len: Cell::new(0),
            cached_plans: RefCell::new(None),
        })
    }
}

/// One node of a replayed state: a partition node, or a delta's image.
#[derive(Debug, Clone)]
pub enum StateNode<'r> {
    /// A node of the partition's node sequence.
    Partition(Node<'r>),
    /// A restored or older image from the Deltas stream.
    Delta(DeltasNode<'r>),
}

#[cfg(any(test, feature = "test-support"))]
impl<'r> StateNode<'r> {
    /// The partition node, when the node is one.
    #[must_use]
    pub const fn as_partition(&self) -> Option<&Node<'r>> {
        match self {
            Self::Partition(node) => Some(node),
            Self::Delta(_) => None,
        }
    }

    /// The delta image, when the node is one.
    #[must_use]
    pub const fn as_delta(&self) -> Option<&DeltasNode<'r>> {
        match self {
            Self::Partition(_) => None,
            Self::Delta(node) => Some(node),
        }
    }
}

impl StateNode<'_> {
    /// The encoded index of every transmitted pointer element, in field
    /// order; the null index is `1`.
    #[must_use]
    pub fn pointer_targets(&self) -> Option<Vec<u32>> {
        match self {
            Self::Partition(node) => node.pointer_targets(),
            Self::Delta(node) => node.pointer_targets(),
        }
    }

    /// The node type.
    #[must_use]
    pub(crate) fn kind(&self) -> u16 {
        match self {
            Self::Partition(node) => node.kind(),
            Self::Delta(node) => node.kind(),
        }
    }
}

/// The node set at one mark, keyed by node index.
#[derive(Debug, Clone)]
pub struct State<'r> {
    nodes: BTreeMap<u32, StateNode<'r>>,
    order: OnceCell<TransmitOrder<'r>>,
}

/// Partition records keep stream order. Replacements and restored images
/// follow them in XMT order. Only a replay that writes needs this index.
#[derive(Debug, Clone, Default)]
struct TransmitOrder<'r> {
    partition: BTreeMap<usize, (Node<'r>, Arc<OnceLock<FieldLayout>>)>,
    images: BTreeMap<u32, EncodedImage<'r>>,
}

#[derive(Debug, Clone)]
struct EncodedImage<'r> {
    node: DeltasNode<'r>,
    bytes: OnceCell<Option<Vec<u8>>>,
    layout: Arc<OnceLock<FieldLayout>>,
}

impl<'r> TransmitOrder<'r> {
    fn insert(&mut self, node: &StateNode<'r>) {
        match node {
            StateNode::Partition(node) => {
                self.partition.insert(
                    node.range().start,
                    (*node, Arc::new(OnceLock::from(node.field_layout()))),
                );
            }
            StateNode::Delta(node) => {
                self.images.insert(
                    node.index(),
                    EncodedImage {
                        node: node.clone(),
                        bytes: OnceCell::new(),
                        layout: Arc::default(),
                    },
                );
            }
        }
    }

    fn remove(&mut self, node: &StateNode<'r>) {
        match node {
            StateNode::Partition(node) => {
                self.partition.remove(&node.range().start);
            }
            StateNode::Delta(node) => {
                let removed = self.images.remove(&node.index());
                debug_assert_eq!(removed.map(|image| image.node.range()), Some(node.range()));
            }
        }
    }
}

impl<'r> State<'r> {
    #[cfg(any(test, feature = "test-support"))]
    /// The node at `xmt`.
    #[must_use]
    pub fn get(&self, xmt: u32) -> Option<&StateNode<'r>> {
        self.nodes.get(&xmt)
    }

    #[cfg(any(test, feature = "test-support"))]
    /// The number of nodes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[cfg(any(test, feature = "test-support"))]
    /// The number of nodes of type `kind`.
    #[must_use]
    pub fn count(&self, kind: u16) -> usize {
        self.nodes
            .values()
            .filter(|node| node.kind() == kind)
            .count()
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Whether the state holds no BODY, FACE, EDGE, or VERTEX node.
    #[must_use]
    pub fn is_empty_part(&self) -> bool {
        !self
            .nodes
            .values()
            .any(|node| matches!(node.kind(), BODY | FACE | EDGE | VERTEX))
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Each non-null pointer whose target is absent, as the holding node's
    /// index and the target index. A node whose pointer fields do not decode
    /// yields target `0`.
    pub fn dangling(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        let nodes = &self.nodes;
        nodes.iter().flat_map(move |(&xmt, node)| {
            let targets = node.pointer_targets();
            let undecoded = targets.is_none().then_some((xmt, 0));
            targets
                .unwrap_or_default()
                .into_iter()
                .filter(move |target| *target != 1 && !nodes.contains_key(target))
                .map(move |target| (xmt, target))
                .chain(undecoded)
        })
    }

    /// Every node, in node-index order.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = &StateNode<'r>> + '_ {
        self.nodes.values()
    }

    /// Whether the state holds no node.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Apply `delta` when every entry is consistent with the state.
    fn apply(&mut self, delta: &Delta<'r>) -> Result<(), ReplayError> {
        let mark = delta.mark.identifier();
        let mut removed = BTreeMap::new();
        for entry in &delta.content.removed {
            let xmt = entry.index();
            let found = self
                .nodes
                .get(&xmt)
                .filter(|_| !removed.contains_key(&xmt))
                .ok_or(ReplayError::RemovedAbsent { mark, xmt })?
                .kind();
            if found != entry.kind() {
                return Err(ReplayError::RemovedKind {
                    mark,
                    xmt,
                    expected: entry.kind(),
                    found,
                });
            }
            removed.insert(xmt, found);
        }
        let mut restored = BTreeSet::new();
        for node in &delta.content.restored {
            let xmt = node.index();
            if self.nodes.contains_key(&xmt) || !restored.insert(xmt) {
                return Err(ReplayError::RestoredPresent { mark, xmt });
            }
        }
        let mut older = BTreeSet::new();
        for node in &delta.content.older {
            let xmt = node.index();
            if !older.insert(xmt) {
                return Err(ReplayError::OlderRepeated { mark, xmt });
            }
            let found = self
                .nodes
                .get(&xmt)
                .filter(|_| !removed.contains_key(&xmt))
                .ok_or(ReplayError::OlderAbsent { mark, xmt })?
                .kind();
            if found != node.kind() {
                return Err(ReplayError::OlderKind {
                    mark,
                    xmt,
                    expected: node.kind(),
                    found,
                });
            }
        }
        for xmt in removed.keys() {
            let removed = self.nodes.remove(xmt);
            if let (Some(order), Some(node)) = (self.order.get_mut(), removed) {
                order.remove(&node);
            }
        }
        for node in delta.content.restored.iter().chain(&delta.content.older) {
            let image = StateNode::Delta(node.clone());
            if let Some(order) = self.order.get_mut() {
                if let Some(previous) = self.nodes.get(&node.index()) {
                    order.remove(previous);
                }
                order.insert(&image);
            }
            self.nodes.insert(node.index(), image);
        }
        Ok(())
    }
}

/// A walk down one main line: the state at each mark, from the current mark
/// to the initial mark.
#[derive(Debug, Clone)]
pub struct Replay<'a, 'r> {
    line: &'a MainLine<'r>,
    state: State<'r>,
    applied: usize,
    frame: Frame<'r>,
    last_written_len: Cell<usize>,
    cached_plans: RefCell<Option<Arc<BTreeMap<u16, SchemaPlan>>>>,
}

/// The partition bytes a written state reuses.
#[derive(Debug, Clone)]
struct Frame<'r> {
    /// The bytes before the partition's first node.
    header: &'r [u8],
    /// The partition's terminator and the bytes after it.
    end: &'r [u8],
    /// The declaration of each node type, from its first node in the
    /// partition.
    declarations: BTreeMap<u16, Option<&'r [u8]>>,
}

impl<'r> Replay<'_, 'r> {
    #[cfg(any(test, feature = "test-support"))]
    /// The state at [`Replay::mark`] as a partition transmit: the
    /// partition's header, the state's partition nodes in partition order,
    /// its delta images in node-index order, and the partition's terminator.
    /// Each node type carries its declaration at its first node. A delta
    /// image loses the status byte after each pointer element, and each of
    /// its Hvec values keeps the `(x, y, z)` row that a partition stores.
    /// At the current mark the result is the partition's bytes.
    ///
    /// # Errors
    ///
    /// Returns [`TransmitError`] when two nodes of one type have different
    /// field lists, or when the written stream does not frame back to the
    /// state's node types and indices.
    pub fn transmit(&self) -> Result<Vec<u8>, TransmitError> {
        let written = self.write()?;
        written.records()?;
        Ok(written.bytes)
    }

    /// The mark whose state [`Replay::state`] holds.
    #[must_use]
    pub fn mark(&self) -> PmarkState {
        self.line.marks[self.applied]
    }

    /// The state at [`Replay::mark`].
    #[must_use]
    pub const fn state(&self) -> &State<'r> {
        &self.state
    }

    /// Apply the next delta and return the mark it reaches, or `None` at the
    /// initial mark.
    ///
    /// # Errors
    ///
    /// Returns [`ReplayError`] when the delta is inconsistent with the state;
    /// the state then stays at [`Replay::mark`].
    pub fn step(&mut self) -> Result<Option<PmarkState>, ReplayError> {
        let Some(delta) = self.line.deltas.get(self.applied) else {
            return Ok(None);
        };
        self.state.apply(delta)?;
        self.applied += 1;
        Ok(Some(self.mark()))
    }

    fn transmit_order(&self) -> &TransmitOrder<'r> {
        self.state.order.get_or_init(|| {
            let mut order = TransmitOrder::default();
            for node in self.state.nodes() {
                order.insert(node);
            }
            order
        })
    }

    /// Pre-build the transmit order index for this state so clones share its
    /// pre-populated partition field layouts without rebuilding the index.
    pub fn prepare_order(&self) {
        // discarded-value: pre-populates the OnceLock transmit order before cloning.
        let _ = self.transmit_order();
    }

    /// The state at [`Replay::mark`] written as `Replay::transmit` writes
    /// it, before the check that it frames back to the state.
    ///
    /// # Errors
    ///
    /// Returns [`TransmitError`] when two nodes of one type have different
    /// field lists, or when a node has no bytes to write.
    pub fn write(&self) -> Result<Written, TransmitError> {
        let order = self.transmit_order();
        let mut out = Vec::with_capacity(self.last_written_len.get().max(self.frame.header.len()));
        out.extend_from_slice(self.frame.header);
        let mut written = BTreeMap::<u16, &SchemaPlan>::new();
        let mut seen_kinds: Vec<Option<&SchemaPlan>> = Vec::new();
        let mut expected = Vec::with_capacity(self.state.nodes.len());
        let mut write = |kind: u16,
                         xmt: u32,
                         plan: &'r SchemaPlan,
                         declaration: Option<&[u8]>,
                         encoding: Option<&[u8]>,
                         layout: &Arc<OnceLock<FieldLayout>>|
         -> Result<(), TransmitError> {
            out.extend(kind.to_be_bytes());
            let slot = usize::from(kind);
            if let Some(first) = seen_kinds.get(slot).copied().flatten() {
                if !std::ptr::eq(first, plan) && first != plan {
                    return Err(TransmitError::SchemaMismatch { kind });
                }
            } else {
                written.insert(kind, plan);
                if slot >= seen_kinds.len() {
                    seen_kinds.resize(slot + 1, None);
                }
                seen_kinds[slot] = Some(plan);
                out.extend_from_slice(declaration.ok_or(TransmitError::Reframe)?);
            }
            out.extend_from_slice(encoding.ok_or(TransmitError::Reframe)?);
            expected.push(WrittenNode {
                xmt,
                kind,
                end: out.len(),
                layout: Arc::clone(layout),
            });
            Ok(())
        };
        for (node, layout) in order.partition.values() {
            let declaration = self.frame.declarations.get(&node.kind()).copied().flatten();
            write(
                node.kind(),
                node.index(),
                node.plan(),
                declaration,
                node.encoding(),
                layout,
            )?;
        }
        for image in order.images.values() {
            let node = &image.node;
            write(
                node.kind(),
                node.index(),
                node.plan(),
                node.declaration(),
                image
                    .bytes
                    .get_or_init(|| node.primary_encoding())
                    .as_deref(),
                &image.layout,
            )?;
        }
        out.extend_from_slice(self.frame.end);
        self.last_written_len.set(out.len());
        let plans = self
            .cached_plans
            .borrow()
            .as_ref()
            .filter(|prev| {
                prev.len() == written.len()
                    && prev.iter().zip(written.iter()).all(|((k1, p1), (k2, p2))| {
                        k1 == k2 && (std::ptr::eq(p1, *p2) || p1 == *p2)
                    })
            })
            .map(Arc::clone);
        let plans = plans.unwrap_or_else(|| {
            let built = Arc::new(
                written
                    .into_iter()
                    .map(|(kind, plan)| (kind, plan.clone()))
                    .collect(),
            );
            *self.cached_plans.borrow_mut() = Some(Arc::clone(&built));
            built
        });
        Ok(Written {
            bytes: out,
            plans,
            expected,
        })
    }
}

/// A state written as a partition transmit, with the node indices and types
/// in the order the state wrote them.
#[derive(Debug, Clone)]
pub struct Written {
    bytes: Vec<u8>,
    expected: Vec<WrittenNode>,
    plans: Arc<BTreeMap<u16, SchemaPlan>>,
}

/// Widths from the first successful framing of this immutable encoding.
/// A declaration can move between records, so absolute offsets are local
/// to the current transmit.
#[derive(Debug)]
pub(crate) struct FieldLayout {
    pub(crate) count: Option<u32>,
    pub(crate) identity_width: usize,
    pub(crate) widths: Vec<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct WrittenNode {
    pub(crate) xmt: u32,
    pub(crate) kind: u16,
    pub(crate) end: usize,
    pub(crate) layout: Arc<OnceLock<FieldLayout>>,
}

impl Written {
    /// Byte length of the written transmit buffer.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// The node sequence of the written transmit, which reaches its
    /// terminator and holds the state's node indices and types in written
    /// order.
    ///
    /// # Errors
    ///
    /// Returns [`TransmitError::Reframe`] when the transmit does not frame
    /// back to the state's node types and indices.
    pub fn records(&self) -> Result<PrimaryRecords<'_>, TransmitError> {
        if let Some(records) = PrimaryRecords::replay(&self.bytes, &self.expected, &self.plans) {
            return Ok(records);
        }
        PrimaryRecords::read(&self.bytes)
            .ok()
            .flatten()
            .filter(PrimaryRecords::is_terminated)
            .filter(|records| {
                records
                    .nodes()
                    .map(|node| (node.index(), node.kind()))
                    .eq(self.expected.iter().map(|node| (node.xmt, node.kind)))
            })
            .ok_or(TransmitError::Reframe)
    }
}

#[cfg(test)]
pub(crate) mod dependencies;

pub mod history;

#[cfg(test)]
mod tests;
