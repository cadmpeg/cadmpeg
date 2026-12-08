// SPDX-License-Identifier: Apache-2.0

use super::{
    candidate_has_valid_family_framing, FixedRecordSelection, Graph, NodeCandidate, NodeKind,
};
use cadmpeg_core::CodecError;
use cadmpeg_parasolid::records::primary::PrimaryRecord;
use cadmpeg_parasolid::records::{node_type, EdgeFrame, PrimaryRecords};
use cadmpeg_parasolid::xmt::NonNullXmt;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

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
/// does not project: a non-null `child` or link of [`UNPROJECTED_BODY_LINKS`],
/// and a nonzero `lowest_node_id`.
fn body_unprojected_fields(primary: &PrimaryRecords<'_>) -> BTreeMap<u32, Vec<&'static str>> {
    primary
        .nodes()
        .filter(|node| node.kind() == node_type::BODY)
        .filter_map(|node| {
            let fields: Vec<_> = UNPROJECTED_BODY_LINKS
                .into_iter()
                .chain(["child"])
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

/// The stored `res_linear` (metres) of each BODY node, by XMT: framed nodes,
/// and graph BODY nodes past the stop offset that read as primary records.
fn body_linear_resolutions(primary: &PrimaryRecords<'_>, graph: &Graph) -> BTreeMap<u32, f64> {
    let mut resolutions = primary
        .nodes()
        .filter(|node| node.kind() == node_type::BODY)
        .filter_map(|node| Some((node.index(), node.real("res_linear")?)))
        .collect::<BTreeMap<_, _>>();
    let Some(stop) = primary.stop_offset() else {
        return resolutions;
    };
    for body in graph.of_kind(NodeKind::Body) {
        if body.pos() < stop || resolutions.contains_key(&body.xmt()) {
            continue;
        }
        let Some(record) = primary.read_at(body.pos()) else {
            continue;
        };
        let node = primary.node(&record);
        if node.kind() != node_type::BODY || node.index() != body.xmt() {
            continue;
        }
        if let Some(res_linear) = node.real("res_linear") {
            resolutions.insert(body.xmt(), res_linear);
        }
    }
    resolutions
}

impl Graph {
    /// Use primary record ownership when the header is supported.
    pub(crate) fn parse_source(stream: &[u8]) -> Result<Self, CodecError> {
        Self::parse_source_with_primary(stream).map(|(graph, _)| graph)
    }

    /// Use primary record ownership when the header is supported, also returning
    /// the parsed [`PrimaryRecords`] so downstream stream consumers avoid re-framing.
    pub(crate) fn parse_source_with_primary(
        stream: &[u8],
    ) -> Result<(Self, Option<PrimaryRecords<'_>>), CodecError> {
        let Some(primary) = PrimaryRecords::read(stream)? else {
            return Ok((Self::parse(stream), None));
        };
        let limit_term_use = crate::intersection::limit_term_use(&primary);
        let frames = PrimaryFrames {
            edges: primary.edge_frames(),
            records: primary.records().iter().map(PrimaryRecord::range).collect(),
            terminated: primary.stop_offset().is_none(),
        };
        let selection = frames.terminated.then(|| node_selection(stream, &primary));
        let child_parts = selection
            .as_ref()
            .map(|(_, _, parts)| parts.clone())
            .unwrap_or_default();
        let stop = primary.stop_offset();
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
                let mut graph = Self::parse_fixed(stream, Some(&frames));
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
        graph.primary_records = frames.terminated_records().map(<[_]>::to_vec);
        graph.primary_limit_term_use = limit_term_use;
        graph.body_linear_resolutions = body_linear_resolutions(&primary, &graph);
        graph.body_unprojected_fields = body_unprojected_fields(&primary);
        graph.body_child_parts = child_parts;
        Ok((graph, Some(primary)))
    }

    /// The stored `res_linear` (metres) of each BODY node the primary
    /// records read, by XMT.
    pub(crate) fn body_linear_resolutions(&self) -> &BTreeMap<u32, f64> {
        &self.body_linear_resolutions
    }

    /// The fields of a framed BODY node that hold a value the decode does
    /// not project.
    pub(crate) fn body_unprojected_fields(&self, xmt: u32) -> &[&'static str] {
        self.body_unprojected_fields
            .get(&xmt)
            .map_or(&[], Vec::as_slice)
    }

    /// The child BODY nodes, in list order, that a BODY lists as the parts
    /// of its regions.
    pub(crate) fn body_child_parts(&self, xmt: u32) -> &[u32] {
        self.body_child_parts.get(&xmt).map_or(&[], Vec::as_slice)
    }

    /// Where the stream's auxiliary records start: the node starts of a
    /// terminated primary sequence, else every tag offset.
    pub(crate) fn record_starts(&self) -> crate::intersection::RecordStarts<'_> {
        self.primary_records
            .as_deref()
            .map_or(crate::intersection::RecordStarts::Scan, |records| {
                crate::intersection::RecordStarts::Nodes {
                    records,
                    limit_term_use: self.primary_limit_term_use,
                }
            })
    }

    /// The XMT index and range of each framed EDGE record the graph leaves
    /// out.
    pub(crate) fn primary_edge_refusals(&self) -> &[(u32, Range<usize>)] {
        &self.primary_edge_refusals
    }

    /// The kind, XMT index, and range of each supported non-EDGE node of a
    /// terminated sequence that the graph leaves out.
    pub(crate) fn primary_node_refusals(&self) -> &[(NodeKind, u32, Range<usize>)] {
        &self.primary_node_refusals
    }

    /// Each span past the stop of the primary framing that no node of the
    /// graph and no span of `held` covers.
    pub(crate) fn unread_spans(
        &self,
        stream_len: usize,
        held: impl IntoIterator<Item = Range<usize>>,
    ) -> Vec<Range<usize>> {
        let Some(stop) = self.primary_unread_from else {
            return Vec::new();
        };
        let mut covered = self
            .nodes
            .values()
            .map(|node| node.pos..node.end)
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

    pub(crate) fn primary_unread_from(&self) -> Option<usize> {
        self.primary_unread_from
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
            NodeKind::Edge,
            frame.xmt,
            shift,
            frame.range.end,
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

/// The fixed records of a terminated node sequence: one candidate per
/// supported node with the base field layout, and per BODY with the 34-, 35-,
/// or 36-field list that a selected SHELL names or that [`child_parts`] reads
/// as a part of such a BODY, with an identity that two nodes share left out
/// before the family checks. The kind and start of every supported non-EDGE
/// node follow the selection, and the child parts of each BODY that a SHELL
/// names follow them.
fn node_selection(
    stream: &[u8],
    primary: &PrimaryRecords<'_>,
) -> (FixedRecordSelection, SupportedNodes, ChildParts) {
    let mut typed = Vec::new();
    let mut ownership = Vec::new();
    let mut supported = Vec::new();
    let mut mesh_bodies = BTreeSet::new();
    let mut bodies = BTreeMap::new();
    let mut regions = BTreeMap::new();
    for node in primary.nodes() {
        match node.kind() {
            node_type::BODY => {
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
            node_type::REGION => {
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
        if !node.has_base_layout() {
            if !node.has_mesh_body_layout() {
                continue;
            }
            mesh_bodies.insert(range.start);
        }
        let Some(shift) = node
            .fields_start()
            .zip(range.start.checked_add(4))
            .and_then(|(first, fields)| first.checked_sub(fields))
        else {
            continue;
        };
        let Ok(xmt) = NonNullXmt::try_from(node.index()) else {
            continue;
        };
        let candidate = NodeCandidate {
            kind,
            xmt,
            pos: range.start,
            shift,
            end: range.end,
        };
        if matches!(kind, NodeKind::Body | NodeKind::Region) {
            ownership.push(candidate);
        } else {
            typed.push(candidate);
        }
    }
    let valid = |candidates: Vec<NodeCandidate>| {
        Graph::select_unique_candidates(candidates)
            .into_iter()
            .filter(|candidate| {
                candidate_has_valid_family_framing(
                    stream,
                    candidate.pos,
                    candidate.kind,
                    candidate.xmt,
                    candidate.shift,
                    candidate.end,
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
    let ownership: Vec<NodeCandidate> = valid(ownership);
    let selected: BTreeSet<u32> = ownership
        .iter()
        .map(|candidate| u32::from(candidate.xmt))
        .collect();
    let parts = child_parts(&bodies, &regions, &named_bodies, &selected);
    let ownership: Vec<NodeCandidate> = ownership
        .into_iter()
        .filter(|candidate| {
            let xmt = u32::from(candidate.xmt);
            !mesh_bodies.contains(&candidate.pos)
                || named_bodies.contains(&xmt)
                || parts.values().any(|members| members.contains(&xmt))
        })
        .collect();
    let selection = FixedRecordSelection { typed, ownership };
    (selection, supported, parts)
}
