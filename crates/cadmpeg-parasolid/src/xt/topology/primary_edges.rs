// SPDX-License-Identifier: Apache-2.0

use super::{
    candidate_has_valid_family_framing, FixedRecordSelection, Graph, NodeCandidate, NodeKind,
};
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::records::primary::PrimaryRecord;
use crate::records::{EdgeFrame, PrimaryRead, PrimaryRecords};
use crate::xmt::NonNullXmt;
use crate::xt::record::{limit_term_use, FixedLayout, RecordStarts};

/// Primary framing of one stream, which outranks the fixed-record scan.
pub(super) struct PrimaryFrames {
    pub(super) edges: Vec<EdgeFrame>,
    records: Vec<Range<usize>>,
    /// Whether a terminator ends the node sequence, so every node of the
    /// stream is in `records`.
    terminated: bool,
}

impl PrimaryFrames {
    /// The node ranges of a terminated sequence.
    pub(super) fn terminated_records(&self) -> Option<&[Range<usize>]> {
        self.terminated.then_some(self.records.as_slice())
    }

    /// Whether primary framing assigns a candidate's bytes to another node.
    pub(super) fn exclude(&self, candidate: &NodeCandidate) -> bool {
        let index = self
            .records
            .partition_point(|record| record.end <= candidate.pos);
        let inside = self
            .records
            .get(index)
            .is_some_and(|record| record.start < candidate.pos);
        inside || self.overlaps_edge(candidate)
    }

    fn overlaps_edge(&self, candidate: &NodeCandidate) -> bool {
        let index = self
            .edges
            .partition_point(|frame| frame.range.end <= candidate.pos);
        self.edges
            .get(index)
            .is_some_and(|frame| frame.range.start < candidate.end)
    }
}

/// BODY link fields with no projected role.
const UNPROJECTED_BODY_LINKS: [&str; 7] = [
    "lattice",
    "mesh",
    "polyline",
    "boundary_lattice",
    "boundary_mesh",
    "boundary_polyline",
    "mesh_offset_data",
];

/// The fields of each framed BODY node, by XMT, that hold a value the decode
/// does not project: a non-null link of [`UNPROJECTED_BODY_LINKS`], a
/// non-null `child` whose list `parts` does not read, and a nonzero
/// `lowest_node_id`.
fn body_unprojected_fields(
    primary: &PrimaryRecords<'_>,
    parts: &ChildParts,
) -> BTreeMap<u32, Vec<&'static str>> {
    primary
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::BODY)
        .filter_map(|node| {
            let read_child = parts
                .get(&node.index())
                .is_some_and(|list| !list.is_empty());
            let fields: Vec<_> = UNPROJECTED_BODY_LINKS
                .into_iter()
                .chain((!read_child).then_some("child"))
                .filter(|name| {
                    node.pointer(name)
                        .is_some_and(|xmt| NonNullXmt::try_from(xmt).is_ok())
                })
                .chain(
                    node.integer("lowest_node_id")
                        .is_some_and(|id| id != 0)
                        .then_some("lowest_node_id"),
                )
                .collect();
            (!fields.is_empty()).then(|| (node.index(), fields))
        })
        .collect()
}

/// The kind, XMT, and byte range of each supported node of a sequence.
type SupportedNodes = Vec<(NodeKind, u32, std::ops::Range<usize>)>;

/// The child BODY nodes, in list order, of each BODY by XMT.
type ChildParts = BTreeMap<u32, Vec<u32>>;

/// The link fields of a BODY node that its `child` list reads.
#[derive(Default, Clone)]
pub(super) struct BodyLinks {
    pub(super) owner: Option<u32>,
    pub(super) child: Option<u32>,
    pub(super) next: Option<u32>,
    pub(super) previous: Option<u32>,
    pub(super) region: Option<u32>,
    pub(super) shell: Option<u32>,
}

/// The `owner`, `body`, and `shell` of a REGION node.
pub(super) type RegionLinks = [Option<u32>; 3];

fn is_null(xmt: u32) -> bool {
    NonNullXmt::try_from(xmt).is_err()
}

/// The child BODY nodes of each BODY that a SHELL names, in list order, when
/// its whole `child` list reads as the parts of its regions. The parent, each
/// member, and the REGION of each member are `selected` nodes, and no member
/// is the parent or a BODY that a SHELL names. The list runs from `child`
/// through `next` to null with no repeat. Each member names the parent as
/// `owner` and the member before it, or null, as `previous`, and its
/// `region` names a REGION whose `owner` is the member, whose `body` is the
/// parent, and whose non-null `shell` is the member's `shell`.
pub(super) fn child_parts(
    bodies: &BTreeMap<u32, BodyLinks>,
    regions: &BTreeMap<u32, RegionLinks>,
    named: &BTreeSet<u32>,
    selected: &BTreeSet<u32>,
) -> ChildParts {
    named
        .iter()
        .filter(|parent| selected.contains(parent))
        .filter_map(|parent| {
            let mut at = bodies.get(parent)?.child.filter(|xmt| !is_null(*xmt))?;
            let mut members: Vec<u32> = Vec::new();
            loop {
                if members.len() >= bodies.len()
                    || members.contains(&at)
                    || at == *parent
                    || named.contains(&at)
                    || !selected.contains(&at)
                {
                    return None;
                }
                let member = bodies.get(&at)?;
                let region = member.region.filter(|region| selected.contains(region))?;
                let [owner, body, shell] = *regions.get(&region)?;
                let previous = match members.last() {
                    Some(before) => member.previous == Some(*before),
                    None => member.previous.is_some_and(is_null),
                };
                let part = member.owner == Some(*parent)
                    && previous
                    && owner == Some(at)
                    && body == Some(*parent)
                    && shell.is_some_and(|xmt| !is_null(xmt))
                    && member.shell == shell;
                if !part {
                    return None;
                }
                members.push(at);
                match member.next? {
                    next if is_null(next) => break,
                    next => at = next,
                }
            }
            Some((*parent, members))
        })
        .collect()
}

/// The stored `res_linear` (metres) and `body_type` of each BODY node, by
/// XMT: framed nodes, and graph BODY nodes past the stop offset that read as
/// primary records.
fn body_records(
    primary: &PrimaryRecords<'_>,
    graph: &Graph,
    stream: &[u8],
) -> (BTreeMap<u32, f64>, BTreeMap<u32, u8>) {
    let mut resolutions = BTreeMap::new();
    let mut types = BTreeMap::new();
    let mut read = |node: &crate::records::primary::Node<'_>| {
        let res_linear = node.real("res_linear");
        if let Some(res_linear) = res_linear {
            resolutions.insert(node.index(), res_linear);
        }
        // A record whose fields the schema does not frame reads no
        // plausible resolution pair, and its body type byte is not read.
        let framed = node
            .real("res_size")
            .zip(res_linear)
            .is_some_and(|(size, linear)| {
                (1.0..=1.0e6).contains(&size) && linear > 0.0 && linear <= 1.0e-2
            });
        if let Some(body_type) = node.byte("body_type").filter(|_| framed) {
            types.insert(node.index(), body_type);
        }
    };
    let mut framed = BTreeSet::new();
    for node in primary
        .nodes()
        .filter(|node| node.kind() == crate::records::node_type::BODY)
    {
        framed.insert(node.index());
        read(&node);
    }
    if let Some(stop) = primary.stop_offset() {
        for body in graph.of_kind(NodeKind::Body) {
            if body.pos() < stop || framed.contains(&body.xmt()) {
                continue;
            }
            let Some(record) = primary.read_at(body.pos()) else {
                continue;
            };
            let node = primary.node(&record);
            if node.kind() != crate::records::node_type::BODY || node.index() != body.xmt() {
                continue;
            }
            read(&node);
        }
    }
    read_fixed_bodies(graph, stream, &mut resolutions, &mut types);
    (resolutions, types)
}

/// Read each BODY of `graph` that the schema-framed records do not read, as
/// in a stream whose schema the decoder does not hold, from its fixed fields.
fn read_fixed_bodies(
    graph: &Graph,
    stream: &[u8],
    resolutions: &mut BTreeMap<u32, f64>,
    types: &mut BTreeMap<u32, u8>,
) {
    for body in graph.of_kind(NodeKind::Body) {
        if resolutions.contains_key(&body.xmt()) {
            continue;
        }
        if let Some((linear, body_type)) = body.fixed_body_resolution(stream) {
            resolutions.insert(body.xmt(), linear);
            types.entry(body.xmt()).or_insert(body_type);
        }
    }
}

impl Graph {
    /// [`Graph::parse`] with the stored resolution and type of each BODY that
    /// its fixed fields state.
    fn parse_with_fixed_bodies(stream: &[u8], layout: &dyn FixedLayout) -> Self {
        let mut graph = Self::parse(stream, layout);
        let (mut resolutions, mut types) = (BTreeMap::new(), BTreeMap::new());
        read_fixed_bodies(&graph, stream, &mut resolutions, &mut types);
        graph.body_linear_resolutions = resolutions;
        graph.body_types = types;
        graph
    }
}

impl Graph {
    /// Use primary record ownership when the header is supported.
    ///
    /// `layout` supplies the fixed-record lengths and payload shifts.
    pub fn parse_source(stream: &[u8], layout: &dyn FixedLayout) -> Result<Self, CodecError> {
        Self::parse_with_primary(stream, layout).map(|(graph, _)| graph)
    }

    /// Keep the source records for the geometry and ownership readers.
    pub(crate) fn parse_with_primary<'a>(
        stream: &'a [u8],
        layout: &dyn FixedLayout,
    ) -> Result<(Self, Option<PrimaryRecords<'a>>), CodecError> {
        let primary = match PrimaryRecords::read_source(stream)? {
            PrimaryRead::Framed(primary) => primary,
            PrimaryRead::UnestablishedBase {
                base,
                body_offset,
                embedded,
            } => {
                let mut graph = Self::parse_with_fixed_bodies(stream, layout);
                graph.unestablished_base = Some(crate::records::UnestablishedBase {
                    base,
                    offset: body_offset,
                    embedded,
                });
                return Ok((graph, None));
            }
            PrimaryRead::NotPrimary => {
                let mut graph = Self::parse_with_fixed_bodies(stream, layout);
                graph.primary_header_unread = true;
                return Ok((graph, None));
            }
        };
        let graph = Self::from_primary(&primary, layout)?;
        Ok((graph, Some(primary)))
    }

    pub(crate) fn from_primary(
        primary: &PrimaryRecords<'_>,
        layout: &dyn FixedLayout,
    ) -> Result<Self, CodecError> {
        let stream = primary.source();
        let assumed_schema = primary.assumed_schema();
        let (frames, stop, limit_term_use, selection) = {
            let limit_term_use = limit_term_use(primary);
            let frames = PrimaryFrames {
                edges: primary.edge_frames(),
                records: primary.records().iter().map(PrimaryRecord::range).collect(),
                terminated: primary.stop_offset().is_none(),
            };
            let selection = frames.terminated.then(|| node_selection(stream, primary));
            (frames, primary.stop_offset(), limit_term_use, selection)
        };
        let child_parts = selection
            .as_ref()
            .map(|(_, _, parts)| parts.clone())
            .unwrap_or_default();
        let family_counts = unread_family_counts(primary)?;
        let mut graph = match selection {
            Some((selection, supported, _)) => {
                let mut graph = selection.materialize(stream);
                graph.primary_node_refusals = supported
                    .into_iter()
                    .filter(|(kind, _, range)| {
                        graph
                            .by_pos
                            .get(&range.start)
                            .is_none_or(|(selected, _)| selected != kind)
                    })
                    .collect();
                let refusals = frames
                    .edges
                    .iter()
                    .map(|frame| (u32::from(frame.xmt), frame.range.clone()))
                    .filter(|(_, range)| {
                        graph
                            .by_pos
                            .get(&range.start)
                            .is_none_or(|(kind, _)| *kind != NodeKind::Edge)
                    })
                    .collect();
                graph.primary_edge_refusals = refusals;
                graph
            }
            None => {
                let mut graph = Self::parse_fixed(stream, Some(&frames), layout);
                graph.primary_edge_refusals = frames
                    .edges
                    .iter()
                    .filter(|frame| Self::primary_edge_candidate(stream, frame).is_none())
                    .map(|frame| (u32::from(frame.xmt), frame.range.clone()))
                    .collect();
                graph
            }
        };
        graph.primary_unread_from = stop.filter(|offset| *offset < stream.len());
        graph.primary_records = frames.terminated.then_some(frames.records);
        graph.primary_family_counts = family_counts;
        graph.primary_limit_term_use = limit_term_use;
        graph.assumed_schema = assumed_schema;
        (graph.body_linear_resolutions, graph.body_types) = body_records(primary, &graph, stream);
        graph.body_unprojected_fields = body_unprojected_fields(primary, &child_parts);
        graph.body_child_parts = child_parts;
        Ok(graph)
    }

    /// Where the stream's auxiliary records start: the node starts of a
    /// terminated primary sequence, else every tag offset.
    pub(crate) fn record_starts(&self) -> RecordStarts<'_> {
        self.primary_records
            .as_deref()
            .map_or(RecordStarts::Scan, |records| RecordStarts::Nodes {
                records,
                limit_term_use: self.primary_limit_term_use,
            })
    }

    /// The XMT and byte range of each primary EDGE frame with no typed
    /// projection.
    pub fn primary_edge_refusals(&self) -> &[(u32, std::ops::Range<usize>)] {
        &self.primary_edge_refusals
    }

    /// Supported non-EDGE primary nodes with no typed projection, by kind,
    /// XMT, and byte range.
    pub fn primary_node_refusals(&self) -> &[(NodeKind, u32, std::ops::Range<usize>)] {
        &self.primary_node_refusals
    }

    /// The stored `res_linear` (metres) of each BODY node the primary
    /// records read, by XMT.
    pub fn body_linear_resolutions(&self) -> &BTreeMap<u32, f64> {
        &self.body_linear_resolutions
    }

    /// The fields of a framed BODY node that hold a value the decode does
    /// not project.
    pub fn body_unprojected_fields(&self, xmt: u32) -> &[&'static str] {
        self.body_unprojected_fields
            .get(&xmt)
            .map_or(&[], Vec::as_slice)
    }

    /// The child BODY nodes, in list order, that a BODY lists as the parts
    /// of its regions.
    pub fn body_child_parts(&self, xmt: u32) -> &[u32] {
        self.body_child_parts.get(&xmt).map_or(&[], Vec::as_slice)
    }

    /// The stored `body_type` byte of each BODY node the primary records
    /// read, by XMT.
    pub(crate) fn body_types(&self) -> &BTreeMap<u32, u8> {
        &self.body_types
    }

    /// Framed primary node families that state model content no consumer
    /// reads, by node type.
    pub(crate) fn primary_family_counts(&self) -> &BTreeMap<u16, u32> {
        &self.primary_family_counts
    }

    /// Each span past the stop of the primary framing that no node of the
    /// graph and no span of `held` covers.
    pub(crate) fn unread_spans(
        &self,
        stream_len: usize,
        held: impl IntoIterator<Item = std::ops::Range<usize>>,
    ) -> Vec<std::ops::Range<usize>> {
        let Some(stop) = self.primary_unread_from else {
            return Vec::new();
        };
        let mut covered = self
            .nodes
            .values()
            .map(|node| node.pos()..node.end())
            .chain(held)
            .filter(|span| span.end > stop && span.start < stream_len)
            .collect::<Vec<_>>();
        covered.sort_unstable_by_key(|span| span.start);
        let mut gaps = Vec::new();
        let mut at = stop;
        for span in covered {
            if span.start > at {
                gaps.push(at..span.start);
            }
            at = at.max(span.end);
        }
        if at < stream_len {
            gaps.push(at..stream_len);
        }
        gaps
    }

    /// Offset where primary framing stops before the stream end.
    pub fn primary_unread_from(&self) -> Option<usize> {
        self.primary_unread_from
    }

    /// Whether the stream opens with no transmit header that primary framing
    /// reads.
    pub fn primary_header_unread(&self) -> bool {
        self.primary_header_unread
    }

    /// Numeric schema base without established field lists, when the stream
    /// declares one.
    pub(crate) fn unestablished_base(&self) -> Option<crate::records::UnestablishedBase> {
        self.unestablished_base
    }

    /// The direct schema whose node sequence frames with an assumed
    /// field-list set.
    pub(crate) fn assumed_schema(&self) -> Option<crate::records::AssumedSchema> {
        self.assumed_schema
    }

    /// Sets the numeric schema base of a stream with no framed record owner.
    pub(crate) fn with_unestablished_base(
        mut self,
        unestablished: crate::records::UnestablishedBase,
    ) -> Self {
        self.unestablished_base = Some(unestablished);
        self
    }

    pub(super) fn primary_edge_candidate(
        stream: &[u8],
        frame: &EdgeFrame,
    ) -> Option<NodeCandidate> {
        let shift = frame
            .fixed_fields_at?
            .checked_sub(frame.range.start.checked_add(4)?)?;
        candidate_has_valid_family_framing(
            stream,
            frame.range.start,
            (NodeKind::Edge, u32::from(frame.xmt)),
            shift,
            frame.range.end,
            true,
            true,
        )?;
        Some(NodeCandidate {
            kind: NodeKind::Edge,
            xmt: frame.xmt,
            pos: frame.range.start,
            shift,
            end: frame.range.end,
        })
    }
}

/// Framed primary node families that state model content no consumer reads.
///
/// The list follows `docs/formats/parasolid.md` §4.3: the assembly, key,
/// procedural surface, procedural curve, and helix families. The LIST,
/// `POINTER_LIS_BLOCK`, WORLD, and `GEOMETRIC_OWNER` records name nodes that
/// keep their own records and hold no coordinate, no name, and no count of
/// model content, so they report no fact.
const UNREAD_PRIMARY_FAMILIES: [u16; 9] = [10, 11, 102, 120, 121, 122, 130, 163, 184];

/// Counts the framed unread-family nodes of one stream by node type.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when one node type appears more than
/// `u32::MAX` times.
fn unread_family_counts(primary: &PrimaryRecords<'_>) -> Result<BTreeMap<u16, u32>, CodecError> {
    let mut counts = BTreeMap::new();
    for node in primary.nodes() {
        if !UNREAD_PRIMARY_FAMILIES.contains(&node.kind()) {
            continue;
        }
        let count = counts.entry(node.kind()).or_insert(0_u32);
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("XT unread-family node count overflows"))?;
    }
    Ok(counts)
}

/// The fixed records of a terminated node sequence: one candidate per
/// supported node with the base field layout, and per BODY with the 33-, 34-,
/// 35-, or 36-field list that a selected SHELL names or that [`child_parts`]
/// reads as a part of such a BODY, with an identity that two nodes share left
/// out before the family checks. The kind and start of every supported
/// non-EDGE node follow the selection, and the child parts of each BODY that a
/// SHELL names follow them.
fn node_selection(
    stream: &[u8],
    primary: &PrimaryRecords<'_>,
) -> (FixedRecordSelection, SupportedNodes, ChildParts) {
    let mut typed = Vec::new();
    let mut ownership = Vec::new();
    let mut supported = Vec::new();
    let mut mesh_bodies = BTreeSet::new();
    // Every record of one kind uses its first declaration.
    let mut layouts =
        std::collections::HashMap::<_, _, cadmpeg_ir::index::FastBuildHasher>::default();
    let mut bodies = BTreeMap::new();
    let mut regions = BTreeMap::new();
    for node in primary.nodes() {
        match node.kind() {
            crate::records::node_type::BODY => {
                bodies.insert(
                    node.index(),
                    BodyLinks {
                        owner: node.pointer("owner"),
                        child: node.pointer("child"),
                        next: node.pointer("next"),
                        previous: node.pointer("previous"),
                        region: node.pointer("region"),
                        shell: node.pointer("shell"),
                    },
                );
            }
            crate::records::node_type::REGION => {
                regions.insert(
                    node.index(),
                    [
                        node.pointer("owner"),
                        node.pointer("body"),
                        node.pointer("shell"),
                    ],
                );
            }
            _ => {}
        }
        let Some(kind) = u8::try_from(node.kind())
            .ok()
            .and_then(|code| NodeKind::try_from(code).ok())
        else {
            continue;
        };
        let range = node.range();
        if kind != NodeKind::Edge {
            supported.push((kind, node.index(), range.clone()));
        }
        let Ok(xmt) = NonNullXmt::try_from(node.index()) else {
            continue;
        };
        let base = *layouts
            .entry(node.kind())
            .or_insert_with(|| node.has_base_layout());
        if matches!(kind, NodeKind::Body | NodeKind::Region) {
            // Ownership identity needs the span, kind, and XMT. The payload
            // field contract belongs to typed projections.
            if kind == NodeKind::Body && !base {
                if !node.has_mesh_body_layout() {
                    continue;
                }
                mesh_bodies.insert(range.start);
            }
            let shift = node
                .fields_start()
                .zip(range.start.checked_add(4))
                .and_then(|(first, fields)| first.checked_sub(fields))
                .unwrap_or(0);
            ownership.push(NodeCandidate {
                kind,
                xmt,
                pos: range.start,
                shift,
                end: range.end,
            });
            continue;
        }
        if !base {
            continue;
        }
        let Some(shift) = node
            .fields_start()
            .zip(range.start.checked_add(4))
            .and_then(|(first, fields)| first.checked_sub(fields))
        else {
            continue;
        };
        typed.push(NodeCandidate {
            kind,
            xmt,
            pos: range.start,
            shift,
            end: range.end,
        });
    }
    let valid = |candidates: Vec<NodeCandidate>| {
        let unique = Graph::select_unique_candidates(candidates);
        unique
            .into_iter()
            .filter(|candidate| {
                candidate_has_valid_family_framing(
                    stream,
                    candidate.pos,
                    (candidate.kind, candidate.xmt()),
                    candidate.shift,
                    candidate.end,
                    true,
                    true,
                )
                .is_some()
            })
            .collect()
    };
    let typed: Vec<NodeCandidate> = valid(typed);
    let named_bodies: BTreeSet<u32> = typed
        .iter()
        .filter(|candidate| candidate.kind == NodeKind::Shell)
        .filter_map(|candidate| candidate.materialize(stream)?.shell_fields()?.body)
        .map(u32::from)
        .collect();
    let ownership: Vec<NodeCandidate> = Graph::select_unique_candidates(ownership);
    let selected: BTreeSet<u32> = ownership.iter().map(|candidate| candidate.xmt()).collect();
    let parts = child_parts(&bodies, &regions, &named_bodies, &selected);
    let ownership = ownership
        .into_iter()
        .filter(|candidate| {
            let xmt = candidate.xmt();
            !mesh_bodies.contains(&candidate.pos)
                || named_bodies.contains(&xmt)
                || parts.values().any(|members| members.contains(&xmt))
        })
        .collect();
    let selection = FixedRecordSelection { typed, ownership };
    (selection, supported, parts)
}
