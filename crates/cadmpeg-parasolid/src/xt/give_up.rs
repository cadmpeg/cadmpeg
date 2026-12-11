// SPDX-License-Identifier: Apache-2.0
//! The parts of the XT streams that a decode gives up.
//!
//! A decode gives up a record of a stream, or a span of bytes that no record
//! it reads holds, as a part of that stream. The retained record of the stream
//! keeps the inflated bytes, so each part keeps only their length and digest.
//! The host states the codec name of the parts and the loss text of each
//! [`XtLoss`] reason.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part};
use cadmpeg_ir::{SourceProvenance, StreamName};

use super::graph::ParsedStreams;
use super::issue::XtLoss;
use super::node_kind::NodeKind;
use super::record::FixedLayout;
use super::topology::Node;
use super::{XtKind, XtStream};

/// One stream as its given-up parts name it.
#[derive(Debug, Clone)]
pub struct PartStream {
    /// Index of the stream in the caller's stream list.
    pub index: usize,
    /// Ordinal of the stream in the decoded document, which the loss text
    /// names.
    pub ordinal: usize,
    /// Name of the stream that the decoded records' provenance names.
    pub name: StreamName,
    /// Name of the stream that the given-up parts of the XT stream name. It
    /// names this XT stream and no other stream of the document.
    pub part_name: StreamName,
    /// Retained record that holds the stream bytes.
    pub holder: Identity,
}

/// The error of a give-up for `cause` with the text `why`: a malformed input
/// for [`Cause::Unreadable`], and a form without a reading for
/// [`Cause::Undecoded`].
fn give_up_error(cause: Cause, why: String) -> CodecError {
    match cause {
        Cause::Unreadable => CodecError::Malformed(why),
        Cause::Undecoded => CodecError::NotImplemented(why),
    }
}

/// The part of `kind` over `bytes` at `pos` of `stream`, under the parts of
/// `codec`.
fn stream_part<'a>(
    codec: &'static str,
    stream: &PartStream,
    kind: &'static str,
    pos: usize,
    bytes: &'a [u8],
) -> Part<'a> {
    Part::at(codec, kind, u64_from_index(pos), bytes, [ArenaClass::Model])
        .in_stream(stream.part_name.clone())
        .contained_in(stream.holder.clone())
        .digest_only()
}

/// Gives up the record `node` of `stream` for `cause` as `why` states, as a
/// `parasolid-record` part of `codec`.
///
/// # Errors
///
/// Returns the refusal of the decode context, which a pinned decode states.
pub(crate) fn give_up_record(
    ctx: &DecodeContext<'_>,
    codec: &'static str,
    stream: &PartStream,
    node: &Node,
    (cause, why): (Cause, String),
) -> Result<GivenUpPart, CodecError> {
    ctx.give_up_part(
        stream_part(codec, stream, "parasolid-record", node.pos(), node.bytes()),
        cause,
        give_up_error(cause, why),
    )
}

/// A part of a stream that the decode gives up once it knows the faces that
/// the part's records leave partial.
#[derive(Debug)]
struct PendingPart {
    stream: PartStream,
    kind: &'static str,
    range: Range<usize>,
    cause: Cause,
    reason: XtLoss,
    id: Identity,
    /// The kind and XMT index of the record that the part holds, for a record
    /// of the stream that needs it.
    record: Option<(NodeKind, u32)>,
    /// Whether `id` is the id of the record itself, which is given up without
    /// a part.
    named: bool,
}

/// The parts of the streams that the decode gives up, with the records that
/// each part marks and the records dropped with them.
#[derive(Debug)]
pub struct PendingParts {
    codec: &'static str,
    parts: Vec<PendingPart>,
    marks: BTreeMap<Identity, BTreeSet<Identity>>,
    charges: Vec<LossNote>,
}

impl PendingParts {
    /// No parts, under the parts of `codec`.
    #[must_use]
    pub fn new(codec: &'static str) -> Self {
        Self {
            codec,
            parts: Vec::new(),
            marks: BTreeMap::new(),
            charges: Vec::new(),
        }
    }

    /// Enters the part of `kind` over `bytes` at `pos` of `stream`, given up
    /// for `cause` as `reason` states, and returns its stub id. `record` is
    /// the kind and XMT index of the record that the part holds.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the stub id leaves the identity
    /// grammar.
    pub(crate) fn push(
        &mut self,
        stream: &PartStream,
        kind: &'static str,
        (pos, bytes): (usize, &[u8]),
        (cause, reason): (Cause, XtLoss),
        record: Option<(NodeKind, u32)>,
    ) -> Result<Identity, CodecError> {
        let id = Identity::from(stream_part(self.codec, stream, kind, pos, bytes).id()?);
        self.parts.push(PendingPart {
            stream: stream.clone(),
            kind,
            range: pos..pos + bytes.len(),
            cause,
            reason,
            id: id.clone(),
            record,
            named: false,
        });
        Ok(id)
    }

    /// Enters the record `node` of `stream`, whose document id is `record`,
    /// given up without a part for `cause` as `reason` states, and returns
    /// `record`.
    pub(crate) fn push_named_record(
        &mut self,
        stream: &PartStream,
        node: &Node,
        record: Identity,
        (cause, reason): (Cause, XtLoss),
    ) -> Identity {
        self.parts.push(PendingPart {
            stream: stream.clone(),
            kind: "parasolid-record",
            range: node.pos()..node.pos() + node.bytes().len(),
            cause,
            reason,
            id: record.clone(),
            record: None,
            named: true,
        });
        record
    }

    /// Enters the record `node` of `stream` as a `parasolid-record` part
    /// given up for `cause` as `reason` states, and returns its stub id.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::Malformed`] when the stub id leaves the identity
    /// grammar.
    pub(crate) fn push_record(
        &mut self,
        stream: &PartStream,
        node: &Node,
        why: (Cause, XtLoss),
    ) -> Result<Identity, CodecError> {
        self.push(
            stream,
            "parasolid-record",
            (node.pos(), node.bytes()),
            why,
            None,
        )
    }

    /// The kind, XMT index, and stub id of each part of the stream at `index`
    /// that holds a node record.
    pub(crate) fn records_of(
        &self,
        index: usize,
    ) -> impl Iterator<Item = ((NodeKind, u32), &Identity)> {
        self.parts
            .iter()
            .filter(move |part| part.stream.index == index)
            .filter_map(|part| Some((part.record?, &part.id)))
    }

    /// Names `record` among the records that the part `id` marks.
    pub(crate) fn mark(&mut self, id: Identity, record: Identity) {
        self.marks.entry(id).or_default().insert(record);
    }

    /// Enters the charge of a record dropped with a part.
    pub(crate) fn charge(&mut self, loss: LossNote) {
        self.charges.push(loss);
    }

    /// Gives up each part, and returns the charges of the records dropped
    /// with them. `bytes` returns the inflated bytes of the stream at an
    /// index, `note` states the loss of each reason, and the charge of a
    /// part names each record it marks that `holds` finds in the document.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the decode context, which a pinned decode
    /// states, and [`CodecError::Malformed`] when a part leaves its stream.
    pub fn give_up<'b>(
        self,
        ctx: &DecodeContext<'_>,
        bytes: impl Fn(usize) -> Option<&'b [u8]>,
        note: impl Fn(&XtLoss) -> LossNote,
        holds: impl Fn(&Identity) -> bool,
        given_up: &mut Vec<GivenUpPart>,
    ) -> Result<Vec<LossNote>, CodecError> {
        let Self {
            codec,
            parts,
            mut marks,
            mut charges,
        } = self;
        for part in parts {
            if part.named {
                let marked = marks
                    .remove(&part.id)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|record| holds(record));
                let why = note(&part.reason);
                charges.push(
                    GivenUpRecord::new(
                        part.id,
                        part.cause,
                        format_args!("{}: {}", why.code, why.message),
                    )
                    .at(SourceProvenance::in_stream(
                        codec,
                        part.stream.name.clone(),
                        u64_from_index(part.range.start),
                    ))
                    .marking(marked)
                    .loss(),
                );
                continue;
            }
            let index = part.stream.index;
            let bytes = bytes(index)
                .and_then(|stream| stream.get(part.range.clone()))
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "XT stream #{index} has no bytes at {:?}",
                        part.range
                    ))
                })?;
            let marked = marks
                .remove(&part.id)
                .unwrap_or_default()
                .into_iter()
                .filter(|record| holds(record));
            let why = note(&part.reason);
            given_up.push(
                ctx.give_up_part(
                    stream_part(codec, &part.stream, part.kind, part.range.start, bytes)
                        .marking(marked),
                    part.cause,
                    give_up_error(part.cause, format!("{}: {}", why.code, why.message)),
                )?,
            );
        }
        Ok(charges)
    }
}

/// Enters the records and spans of each stream that its primary parse frames
/// and leaves out: the nodes and EDGE records the graph does not select, the
/// intersection records that state no construction, the bytes past a stop of
/// the primary framing that no record the decode reads holds, and every
/// intersection construction whose identity another one also carries.
/// `part_streams` names each stream that `parsed` holds, by index.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a part leaves its stream or a stub
/// id leaves the identity grammar.
pub fn give_up_unread(
    parsed: &ParsedStreams<'_>,
    streams: &[XtStream<'_>],
    part_streams: &[PartStream],
    layout: &dyn FixedLayout,
    parts: &mut PendingParts,
) -> Result<(), CodecError> {
    for stream in part_streams {
        let si = stream.index;
        let ordinal = stream.ordinal;
        let Some(source) = streams.get(si) else {
            continue;
        };
        let view = parsed.stream(si);
        let graph = &view.graph;
        let mut give_up = |kind, range: Range<usize>, why: (Cause, XtLoss), record| {
            let Some(bytes) = view.source.get(range.clone()) else {
                return Err(CodecError::malformed(format_args!(
                    "XT stream #{si} has no bytes at {range:?}"
                )));
            };
            parts.push(stream, kind, (range.start, bytes), why, record)?;
            Ok(())
        };
        for (xmt, range) in graph.primary_edge_refusals() {
            give_up(
                "parasolid-record",
                range.clone(),
                (
                    Cause::Undecoded,
                    XtLoss::PrimaryEdgeUnresolved {
                        stream: ordinal,
                        offset: range.start,
                    },
                ),
                Some((NodeKind::Edge, *xmt)),
            )?;
        }
        for (kind, xmt, range) in graph.primary_node_refusals() {
            give_up(
                "parasolid-record",
                range.clone(),
                (
                    Cause::Undecoded,
                    XtLoss::PrimaryNodeUnresolved {
                        stream: ordinal,
                        kind: *kind,
                        offset: range.start,
                    },
                ),
                Some((*kind, *xmt)),
            )?;
        }
        for (xmt, range) in &view.intersections.unread {
            give_up(
                "parasolid-record",
                range.clone(),
                (
                    Cause::Undecoded,
                    XtLoss::IntersectionRecordUnresolved {
                        stream: ordinal,
                        xmt: *xmt,
                        offset: range.start,
                    },
                ),
                None,
            )?;
        }
        if let Some(stop) = graph.primary_unread_from() {
            let read = records_read_past(view, source.kind, layout, stop);
            for gap in graph.unread_spans(view.source.len(), read) {
                give_up(
                    "parasolid-unframed",
                    gap,
                    (
                        Cause::Undecoded,
                        XtLoss::PrimaryFramingStopped {
                            stream: ordinal,
                            offset: stop,
                        },
                    ),
                    None,
                )?;
            }
        }
        let duplicates = &view.intersections.duplicates;
        let xmts = duplicates
            .iter()
            .map(|copy| copy.xmt)
            .collect::<BTreeSet<_>>();
        for xmt in xmts {
            let copies = duplicates.iter().filter(|copy| copy.xmt == xmt);
            let offsets = copies.clone().map(|copy| copy.pos).collect::<Vec<_>>();
            for copy in copies {
                give_up(
                    "parasolid-record",
                    copy.pos..copy.end,
                    (
                        Cause::Unreadable,
                        XtLoss::IntersectionIdentityDuplicated {
                            stream: ordinal,
                            xmt,
                            offsets: offsets.clone(),
                        },
                    ),
                    None,
                )?;
            }
        }
    }
    Ok(())
}

/// The span of each record past `stop` of a stream that the decode reads or
/// gives up as a part of its own outside its node graph: the intersection
/// records, the NURBS arrays, control values and descriptors, the charts, and
/// the LIMIT, blend-bound, and support-UV records that the readers scanning
/// the whole stream read.
fn records_read_past(
    view: &super::graph::StreamView<'_>,
    kind: XtKind,
    layout: &dyn FixedLayout,
    stop: usize,
) -> Vec<Range<usize>> {
    let source = view.source;
    let mut read = view
        .intersections
        .source_constructions
        .iter()
        .chain(&view.intersections.duplicates)
        .map(|construction| construction.pos..construction.end)
        .chain(
            view.intersections
                .unread
                .iter()
                .map(|(_, range)| range.clone()),
        )
        .collect::<Vec<_>>();
    read.extend(super::carrier::nurbs::record_extents(layout, source, stop));
    let point_layout = super::graph::chart_point_layout(kind);
    if let Some(point_layout) = point_layout {
        read.extend((stop..source.len()).filter_map(|tag| {
            super::carrier::intersection::chart_source_record_at(layout, source, tag, point_layout)
                .map(|(_, end)| tag..end)
        }));
    }
    read.extend(super::carrier::intersection::scanned_record_extents(
        source,
        point_layout,
    ));
    read
}
