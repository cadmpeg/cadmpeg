// SPDX-License-Identifier: Apache-2.0
//! Extract and classify Parasolid streams in an NX part payload.
//!
//! [`extract_streams`] scans the canonical `/Root/UG_PART/UG_PART` file span for
//! valid zlib headers. An inflated `PS 00 00` prologue identifies Parasolid
//! neutral-binary data and supplies its subtype and optional `SCH_` schema token.
//! Legacy CFB parts use [`extract_legacy_streams`] to split the same prologue
//! from clear `UG_PART/UG_PART` sections or inflate it from text-wrapped
//! sections. Other inflated payloads are classified
//! as [`StreamKind::Preview`].

#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, HashSet};

use cadmpeg_container::compression::{
    inflate_zlib_exact_owned, inflate_zlib_member_owned, inflate_zlib_member_probe, ExactZlibError,
    ZlibMemberProbe,
};
use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{
    u64_from_index, ByteRange, DecodeContext, ExpandSpec, View, WorkBudget,
};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_parasolid::xt::{file, XtKind};

use crate::container::Container;
use crate::loss::NxLossCode;
use cadmpeg_parasolid::stream::{
    description_kind, mesh_file_after, read as read_transmit_header, DescriptionKind, TransmitForm,
};

/// Work allowed to the blind zlib probe per byte of the outer payload. Each
/// failed zlib candidate charges the input bytes consumed by the decompressor.
pub(crate) const PROBE_WORK_PER_PAYLOAD_BYTE: usize = 16;

pub(crate) fn body_stream_index(body: &cadmpeg_ir::ids::BodyId) -> Option<usize> {
    cadmpeg_parasolid::xt::identity::XtIdScope::of_identity("nx", body.as_str())?.stream_index()
}

/// Classification of an inflated payload in the part stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StreamKind {
    /// A Parasolid `(partition)` body snapshot.
    Partition,
    /// A Parasolid `(deltas)` edit overlay.
    Deltas,
    /// A retained Parasolid body without a recognized partition or deltas label.
    /// This summary kind does not select the CHART or LIMIT row layout.
    Plain,
    /// An inflated non-Parasolid payload, such as preview or metadata data.
    Preview,
}

impl StreamKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            StreamKind::Partition => "partition",
            StreamKind::Deltas => "deltas",
            StreamKind::Plain => "plain",
            StreamKind::Preview => "preview",
        }
    }

    pub(crate) fn is_parasolid(self) -> bool {
        !matches!(self, StreamKind::Preview)
    }
}

impl From<XtKind> for StreamKind {
    fn from(kind: XtKind) -> Self {
        match kind {
            XtKind::Partition => Self::Partition,
            XtKind::Deltas => Self::Deltas,
            XtKind::Plain | XtKind::Unresolved => Self::Plain,
            XtKind::Preview => Self::Preview,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum StreamBody {
    /// Parasolid records.
    Parasolid {
        subtype: XtKind,
        schema: Option<cadmpeg_parasolid::OwnedSchemaToken>,
    },
    /// Non-Parasolid payload.
    Preview,
}

impl StreamBody {
    pub(crate) fn xt_kind(&self) -> XtKind {
        match self {
            Self::Parasolid { subtype, .. } => *subtype,
            Self::Preview => XtKind::Preview,
        }
    }

    fn kind(&self) -> StreamKind {
        self.xt_kind().into()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Stream {
    /// Byte offset of the stream start in the source file.
    ///
    /// Modern and text-wrapped legacy streams start at a zlib header. Clear
    /// legacy streams start at a Parasolid transmit header.
    pub(crate) file_offset: usize,
    /// Source bytes consumed by the stream at `file_offset`.
    ///
    /// For a zlib member this is the compressed member length. For a clear
    /// legacy section it is the section length. The physical extent
    /// `[file_offset, file_offset + consumed)` is source-owned.
    pub(crate) consumed: u64,
    pub(crate) compressed: bool,
    pub(crate) inflated: Vec<u8>,
    pub(crate) body: StreamBody,
    pub(crate) mesh_file: Option<Vec<u8>>,
}

impl Stream {
    pub(crate) fn kind(&self) -> StreamKind {
        self.body.kind()
    }

    pub(crate) fn schema_token(&self) -> Option<&cadmpeg_parasolid::OwnedSchemaToken> {
        match &self.body {
            StreamBody::Parasolid { schema, .. } => schema.as_ref(),
            StreamBody::Preview => None,
        }
    }
}

pub(crate) fn xt_streams(streams: &[Stream]) -> Vec<cadmpeg_parasolid::xt::XtStream<'_>> {
    streams.iter().map(xt_stream).collect()
}

pub(crate) fn xt_stream(stream: &Stream) -> cadmpeg_parasolid::xt::XtStream<'_> {
    cadmpeg_parasolid::xt::XtStream {
        bytes: &stream.inflated,
        origin: cadmpeg_parasolid::xt::XtOrigin {
            carrier: cadmpeg_parasolid::Carrier::new(format!("stream@{}", stream.file_offset)),
            offset: stream.file_offset,
            compressed: stream.compressed,
        },
        kind: stream.body.xt_kind(),
        schema: stream.schema_token(),
        mesh_file: stream.mesh_file.as_deref(),
    }
}

fn is_mesh_file(inflated: &[u8]) -> bool {
    read_transmit_header(inflated, TransmitForm::Transmit)
        .is_some_and(|header| description_kind(header.description) == DescriptionKind::Mesh)
}

fn sequence_kind(stream: &Stream) -> DescriptionKind {
    if is_mesh_file(&stream.inflated) {
        return DescriptionKind::Mesh;
    }
    match stream.body.xt_kind() {
        XtKind::Partition => DescriptionKind::Partition,
        XtKind::Deltas => DescriptionKind::Deltas,
        XtKind::Plain | XtKind::Unresolved => DescriptionKind::Plain,
        XtKind::Preview => DescriptionKind::Unresolved,
    }
}

fn attach_mesh_files(streams: &mut Vec<Stream>) {
    let kinds = streams.iter().map(sequence_kind).collect::<Vec<_>>();
    if !kinds.contains(&DescriptionKind::Mesh) {
        return;
    }
    let mut received = HashSet::new();
    for (at, kind) in kinds.iter().enumerate() {
        if !matches!(kind, DescriptionKind::Partition | DescriptionKind::Plain) {
            continue;
        }
        let Some(following) = at.checked_add(1_usize) else {
            break;
        };
        if let Some(position) = mesh_file_after(kinds[following..].iter().copied()) {
            let Some(mesh_idx) = following.checked_add(position) else {
                continue;
            };
            let mesh = std::mem::take(&mut streams[mesh_idx].inflated);
            streams[at].mesh_file = Some(mesh);
            received.insert(mesh_idx);
        }
    }
    let mut positions = 0..;
    streams.retain(|_| positions.next().is_none_or(|at| !received.contains(&at)));
}

enum IndexedRead {
    Valid {
        streams: Vec<Stream>,
        unresolved_strict: Vec<usize>,
        skipped: Vec<(usize, u64)>,
        losses: Vec<LossNote>,
    },
    Rejected(String),
}

enum IndexedMemberOutcome {
    Decoded(Vec<u8>, StreamBody),
    SkippedPart(Box<LossNote>),
}

enum IndexedMemberError {
    Fatal(CodecError),
    Rejected(String),
}

fn read_indexed_streams<'a>(
    ctx: &DecodeContext<'a>,
    part_view: View<'a>,
    start: usize,
    container: &Container,
) -> Result<IndexedRead, CodecError> {
    let part = part_view.window();
    let mut seen = BTreeMap::new();
    let mut candidates = Vec::new();
    let mut unresolved_strict = Vec::new();
    let mut pending_rejection = None;

    for wrapper in container.segment_stream_wrappers() {
        let Some(offset) = wrapper.zlib_offset.checked_sub(start) else {
            continue;
        };
        if offset
            .checked_add(2)
            .and_then(|end| part.get(offset..end))
            .is_none_or(|header| !is_zlib_header(header[0], header[1]))
        {
            if wrapper.strict {
                unresolved_strict.push(wrapper.zlib_offset);
            }
            continue;
        }
        if !match seen.entry(offset) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(wrapper.compressed_byte_len);
                true
            }
            std::collections::btree_map::Entry::Occupied(_) => false,
        } {
            let file_offset = start
                .checked_add(offset)
                .ok_or_else(|| CodecError::malformed("indexed NX member file offset overflow"))?;
            if seen.get(&offset) != Some(&wrapper.compressed_byte_len) {
                pending_rejection = Some(format!(
                    "Rejected indexed NX stream directory: conflicting indexed NX member lengths at file offset {file_offset}"
                ));
                break;
            }
            continue;
        }
        let file_offset = start
            .checked_add(offset)
            .ok_or_else(|| CodecError::malformed("indexed NX member file offset overflow"))?;
        let Some(compressed_end) = offset.checked_add(wrapper.compressed_byte_len) else {
            pending_rejection = Some(format!(
                "Rejected indexed NX stream directory: indexed NX member extent overflows at file offset {file_offset}"
            ));
            break;
        };
        let overlaps_preceding =
            seen.range(..offset)
                .next_back()
                .is_some_and(|(&previous, &length)| {
                    offset.checked_sub(previous).is_some_and(|gap| length > gap)
                });
        let overlaps_following = seen
            .range(offset..)
            .nth(1)
            .is_some_and(|(&following, _)| following < compressed_end);
        if overlaps_preceding || overlaps_following {
            pending_rejection = Some(format!(
                "Rejected indexed NX stream directory: overlapping indexed NX members at file offset {file_offset}"
            ));
            break;
        }
        let Some(source) = part_view.child(offset, compressed_end) else {
            pending_rejection = Some(format!(
                "Rejected indexed NX stream directory: indexed NX member exceeds its part payload at file offset {file_offset}"
            ));
            break;
        };
        candidates.push((offset, wrapper.compressed_byte_len, source));
    }

    let workers = cadmpeg_core::parallelism();
    let inflated = ctx.try_map_ordered_with(
        cadmpeg_core::parallelism::Schedule::at_once(workers).when(candidates.len() >= 2),
        &candidates,
        |fork_ctx, &(offset, _, source)| {
            let file_offset = start.checked_add(offset).ok_or_else(|| {
                IndexedMemberError::Fatal(CodecError::malformed(
                    "indexed NX member file offset overflow",
                ))
            })?;
            let mut exact_err = None;
            let part_result = fork_ctx
                .run_part(
                    || match inflate_zlib_exact_owned(fork_ctx, source, ExpandSpec::Unknown) {
                        Ok(inflated) => Ok(Some(inflated)),
                        Err(ExactZlibError::Member(
                            error @ (CodecError::ResourceLimit(_) | CodecError::Io(_)),
                        )) => Err(error),
                        Err(other) => {
                            exact_err = Some(other);
                            Ok(None)
                        }
                    },
                )
                .map_err(IndexedMemberError::Fatal)?;
            let inflated = match part_result {
                Ok(Some(inflated)) => inflated,
                Ok(None) => {
                    return match exact_err {
                        Some(ExactZlibError::Trailing { .. }) => Err(IndexedMemberError::Rejected(
                            format!(
                                "Rejected indexed NX stream directory: indexed zlib member length at file offset {file_offset} differs from its wrapper"
                            ),
                        )),
                        _ => Err(IndexedMemberError::Rejected(format!(
                            "Rejected indexed NX stream directory: invalid indexed zlib member at file offset {file_offset}"
                        ))),
                    };
                }
                Err(error) => {
                    return Ok(IndexedMemberOutcome::SkippedPart(Box::new(
                        NxLossCode::SourceScanBounded.note(format!(
                            "Skipped indexed NX zlib member at file offset {file_offset}: {error}"
                        )),
                    )));
                }
            };
            let body = classify(&inflated);
            fork_ctx
                .charge_entities(1, "admit NX streams")
                .map_err(IndexedMemberError::Fatal)?;
            Ok(IndexedMemberOutcome::Decoded(inflated, body))
        },
    );
    let inflated = match inflated {
        Ok(inflated) => inflated,
        Err(IndexedMemberError::Fatal(error)) => return Err(error),
        Err(IndexedMemberError::Rejected(reason)) => return Ok(IndexedRead::Rejected(reason)),
    };
    if let Some(reason) = pending_rejection {
        return Ok(IndexedRead::Rejected(reason));
    }
    let mut streams = Vec::new();
    let mut skipped = Vec::new();
    let mut losses = Vec::new();
    for ((offset, compressed_byte_len, _), outcome) in candidates.into_iter().zip(inflated) {
        let consumed = cadmpeg_core::decode::u64_from_index(compressed_byte_len);
        let file_offset = start
            .checked_add(offset)
            .ok_or_else(|| CodecError::malformed("indexed NX member file offset overflow"))?;
        match outcome {
            IndexedMemberOutcome::Decoded(inflated, body) => {
                streams.push(Stream {
                    file_offset,
                    consumed,
                    compressed: true,
                    inflated,
                    body,
                    mesh_file: None,
                });
            }
            IndexedMemberOutcome::SkippedPart(loss) => {
                skipped.push((file_offset, consumed));
                losses.push(*loss);
            }
        }
    }
    Ok(IndexedRead::Valid {
        streams,
        unresolved_strict,
        skipped,
        losses,
    })
}

pub(crate) fn extract_streams<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    container: &Container,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Stream>, CodecError> {
    let Some((part_offset, part_size)) = container
        .entries
        .iter()
        .find(|entry| entry.name == "/Root/UG_PART/UG_PART")
        .and_then(crate::container::DirEntry::file_span)
    else {
        return Ok(Vec::new());
    };
    let (Ok(start), Ok(size)) = (usize::try_from(part_offset), usize::try_from(part_size)) else {
        return Ok(Vec::new());
    };
    let Some(end) = start.checked_add(size) else {
        return Ok(Vec::new());
    };
    let part_view = ctx.register_slice(
        root,
        ByteRange {
            start: cadmpeg_core::decode::u64_from_index(start),
            end: cadmpeg_core::decode::u64_from_index(end),
        },
    )?;

    let mut streams = Vec::new();
    if container.segment_index().is_some() {
        match read_indexed_streams(ctx, part_view, start, container)? {
            IndexedRead::Valid {
                streams: indexed,
                unresolved_strict,
                skipped,
                losses: indexed_losses,
            } => {
                streams = indexed;
                losses.extend(indexed_losses);
                let indexed_count = streams.len();
                append_unindexed_structural_streams(
                    ctx,
                    part_view,
                    start,
                    &mut streams,
                    &skipped,
                    losses,
                )?;
                for at in indexed_count..streams.len() {
                    let offset = streams[at].file_offset;
                    if let Some(insertion) = streams[..at]
                        .iter()
                        .position(|stream| stream.file_offset > offset)
                    {
                        streams[insertion..=at].rotate_right(1);
                    }
                }
                for offset in unresolved_strict {
                    if !streams.iter().any(|stream| stream.file_offset == offset)
                        && !skipped.iter().any(|(skipped_at, _)| *skipped_at == offset)
                    {
                        losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                            "Strict indexed NX stream wrapper target at file offset {offset} has no zlib header and remains unresolved."
                        )));
                    }
                }
                attach_mesh_files(&mut streams);
                return Ok(streams);
            }
            IndexedRead::Rejected(reason) => {
                losses.push(NxLossCode::ContainerNoncanonical.note(reason));
            }
        }
    }

    append_all_zlib_streams(ctx, part_view, start, &mut streams, &[], false, losses)?;
    attach_mesh_files(&mut streams);
    Ok(streams)
}

fn append_all_zlib_streams<'a>(
    ctx: &DecodeContext<'a>,
    part_view: View<'a>,
    file_start: usize,
    streams: &mut Vec<Stream>,
    skipped: &[(usize, u64)],
    structural_only: bool,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let part = part_view.window();
    let Some(probe_limit) = part.len().checked_mul(PROBE_WORK_PER_PAYLOAD_BYTE) else {
        losses.push(NxLossCode::SourceScanBounded.note(format!(
            "The NX zlib stream probe at file offset {file_start} could not represent its work limit and stopped before scanning."
        )));
        return Ok(());
    };
    let work = WorkBudget::new(probe_limit);
    let mut seen = BTreeMap::new();

    for stream in streams.iter() {
        seen.entry(stream.file_offset).or_insert(stream.consumed);
    }
    for &(offset, consumed) in skipped {
        seen.entry(offset).or_insert(consumed);
    }
    let mut i = 0_usize;
    while let Some(pair) = i.checked_add(2_usize).and_then(|end| part.get(i..end)) {
        if is_zlib_header(pair[0], pair[1]) {
            let file_offset = file_start
                .checked_add(i)
                .ok_or_else(|| CodecError::malformed("NX zlib member file offset overflow"))?;
            let following = seen.range(file_offset..).next();
            if let Some((&offset, &consumed)) =
                following.filter(|(offset, _)| **offset == file_offset)
            {
                let step = packed_member_advance(offset, consumed)?;
                i = i
                    .checked_add(step)
                    .ok_or_else(|| CodecError::malformed("NX zlib scan cursor overflow"))?;
                continue;
            }
            let view_start = part_view.start();
            let source_end = match following {
                Some((&offset, _)) => offset
                    .checked_sub(file_start)
                    .and_then(|rel| view_start.checked_add(rel))
                    .ok_or_else(|| CodecError::malformed("NX member offset exceeds part start"))?,
                None => part_view.end(),
            };
            let source_start = view_start
                .checked_add(i)
                .ok_or_else(|| CodecError::malformed("NX member start offset overflow"))?;
            let source = part_view.child(source_start, source_end).ok_or_else(|| {
                CodecError::Malformed("NX member offset exceeds its part payload".into())
            })?;
            match ctx.run_part(|| inflate_zlib_member_probe(ctx, source, ExpandSpec::Unknown))? {
                Ok(ZlibMemberProbe::Ok { inflated, consumed }) => {
                    let consumed = u64_from_index(consumed);
                    let body = classify(&inflated);
                    if match seen.entry(file_offset) {
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            entry.insert(consumed);
                            true
                        }
                        std::collections::btree_map::Entry::Occupied(_) => false,
                    } && (!structural_only
                        || structural_stream_candidate(body.kind(), &inflated)?)
                    {
                        ctx.charge_entities(1, "admit NX streams")?;
                        streams.push(Stream {
                            file_offset,
                            consumed,
                            compressed: true,
                            inflated,
                            body,
                            mesh_file: None,
                        });
                    }
                    let step = packed_member_advance(file_offset, consumed)?;
                    i = i
                        .checked_add(step)
                        .ok_or_else(|| CodecError::malformed("NX zlib scan cursor overflow"))?;
                    continue;
                }
                Ok(ZlibMemberProbe::Invalid { consumed }) => {
                    if !work.charge_by(consumed.max(2)) {
                        losses.push(NxLossCode::SourceScanBounded.note(format!(
                            "The NX zlib stream probe at file offset {file_start} reached its work limit of {probe_limit} consumed input bytes before testing every candidate."
                        )));
                        break;
                    }
                }
                Err(error) => {
                    losses.push(NxLossCode::SourceScanBounded.note(format!(
                        "Skipped NX zlib stream candidate at file offset {file_offset}: {error}"
                    )));
                    if !work.charge_by(2) {
                        losses.push(NxLossCode::SourceScanBounded.note(format!(
                            "The NX zlib stream probe at file offset {file_start} reached its work limit of {probe_limit} consumed input bytes before testing every candidate."
                        )));
                        break;
                    }
                }
            }
        }
        i = i
            .checked_add(1_usize)
            .ok_or_else(|| CodecError::malformed("NX zlib scan cursor overflow"))?;
    }
    Ok(())
}

fn append_unindexed_structural_streams<'a>(
    ctx: &DecodeContext<'a>,
    part_view: View<'a>,
    file_start: usize,
    streams: &mut Vec<Stream>,
    skipped: &[(usize, u64)],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    append_all_zlib_streams(ctx, part_view, file_start, streams, skipped, true, losses)
}

fn structural_stream_candidate(kind: StreamKind, inflated: &[u8]) -> Result<bool, CodecError> {
    if !kind.is_parasolid() {
        return Ok(false);
    }
    if is_mesh_file(inflated) {
        return cadmpeg_parasolid::records::PrimaryRecords::has_mesh_record(inflated);
    }
    if kind != StreamKind::Deltas {
        return cadmpeg_parasolid::records::PrimaryRecords::has_record(inflated);
    }
    cadmpeg_parasolid::records::DeltasRecords::has_partition_prefix(inflated)
}

/// Locate the Parasolid transmit sections in a legacy `UG_PART/UG_PART`
/// stream: its clear sections, or, when it holds none, its text-wrapped
/// sections.
///
/// Legacy NX stores multiple self-describing Parasolid sections consecutively.
/// A section begins with `PS`, its big-endian description length, and a
/// printable `TRANSMIT FILE` description. Only those complete transmit headers
/// are admitted as boundaries; arbitrary `PS\0\0` bytes in the payload do not
/// split a stream.
pub(crate) fn extract_legacy_streams<'a>(
    ctx: &DecodeContext<'a>,
    part: View<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Stream>, CodecError> {
    let bytes = part.window();
    let mut streams = Vec::new();
    let mut search = 0;
    while let Some(start) = legacy_stream_start(bytes, search) {
        let next = start
            .checked_add(4)
            .and_then(|next| legacy_stream_start(bytes, next));
        let end = next.unwrap_or(bytes.len());
        let payload = bytes.get(start..end).ok_or_else(|| {
            CodecError::Malformed("legacy Parasolid stream range escapes payload".into())
        })?;
        let inflated = ctx.retained_copy(payload, "retain legacy NX Parasolid stream")?;
        let body = classify(&inflated);
        let consumed = u64::try_from(payload.len()).map_err(|_| {
            CodecError::Malformed("legacy Parasolid stream length exceeds u64".into())
        })?;
        let file_offset = part.start().checked_add(start).ok_or_else(|| {
            CodecError::Malformed("legacy Parasolid stream offset overflow".into())
        })?;
        ctx.charge_entities(1, "admit NX streams")?;
        streams.push(Stream {
            file_offset,
            consumed,
            compressed: false,
            inflated,
            body,
            mesh_file: None,
        });
        let Some(next) = next else {
            break;
        };
        search = next;
    }
    if streams.is_empty() {
        append_text_wrapped_streams(ctx, part, &mut streams, losses)?;
    }
    // NX 9 stores its sections as zlib members inside the same legacy container.
    if streams.is_empty() {
        append_all_zlib_streams(ctx, part, part.start(), &mut streams, &[], false, losses)?;
    }
    attach_mesh_files(&mut streams);
    Ok(streams)
}

/// Inflate the text-wrapped transmit sections of a legacy part payload
/// (spec §2.4): after the end-of-header line, which only `*` fills, an
/// optional `+` and one zlib member. The search resumes after each inflated member.
fn append_text_wrapped_streams<'a>(
    ctx: &DecodeContext<'a>,
    part: View<'a>,
    streams: &mut Vec<Stream>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let bytes = part.window();
    let mut search = 0_usize;
    while let Some((length, filling)) = bytes.get(search..).and_then(file::after_header) {
        let header_end = search.checked_add(length).ok_or_else(|| {
            CodecError::malformed("text-wrapped Parasolid header offset overflow")
        })?;
        search = header_end;
        if filling.iter().any(|byte| *byte != b'*') {
            let abs_end = part.start().checked_add(header_end).ok_or_else(|| {
                CodecError::malformed("text-wrapped Parasolid header offset overflow")
            })?;
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "Skipped legacy text-wrapped Parasolid section ending at offset {abs_end}: header terminator line contains non-`*` bytes."
            )));
            continue;
        }
        let mut start = search;
        if bytes.get(start) == Some(&b'+') {
            start = start.checked_add(1_usize).ok_or_else(|| {
                CodecError::malformed("text-wrapped Parasolid member offset overflow")
            })?;
        }
        if !start
            .checked_add(2_usize)
            .and_then(|end| bytes.get(start..end))
            .is_some_and(|header| is_zlib_header(header[0], header[1]))
        {
            let abs_start = part.start().checked_add(start).ok_or_else(|| {
                CodecError::malformed("text-wrapped Parasolid member offset overflow")
            })?;
            losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                "Skipped legacy text-wrapped Parasolid section at offset {abs_start}: expected zlib header after end-of-header line."
            )));
            continue;
        }
        let absolute = part.start().checked_add(start).ok_or_else(|| {
            CodecError::Malformed("text-wrapped Parasolid member offset overflow".into())
        })?;
        let source = part.child(absolute, part.end()).ok_or_else(|| {
            CodecError::Malformed("text-wrapped Parasolid member escapes payload".into())
        })?;
        let (inflated, consumed) = match ctx.run_part(|| inflate_stream(ctx, source))? {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                    "Skipped legacy text-wrapped Parasolid section at offset {absolute}: zlib member failed to inflate."
                )));
                continue;
            }
            Err(error) => {
                losses.push(NxLossCode::ContainerNoncanonical.note(format!(
                    "Skipped legacy text-wrapped Parasolid section at offset {absolute}: {error}"
                )));
                continue;
            }
        };
        search = usize::try_from(consumed)
            .ok()
            .and_then(|length| start.checked_add(length))
            .ok_or_else(|| {
                CodecError::Malformed("text-wrapped Parasolid member length overflow".into())
            })?;
        let body = classify(&inflated);
        ctx.charge_entities(1, "admit NX streams")?;
        streams.push(Stream {
            file_offset: absolute,
            consumed,
            compressed: true,
            inflated,
            body,
            mesh_file: None,
        });
    }
    Ok(())
}

fn legacy_stream_start(bytes: &[u8], mut search: usize) -> Option<usize> {
    loop {
        let relative = find(bytes.get(search..)?, b"PS\x00\x00")?;
        let start = search.checked_add(relative)?;
        if legacy_transmit_header(bytes, start) {
            return Some(start);
        }
        search = start.checked_add(4)?;
    }
}

fn legacy_transmit_header(bytes: &[u8], start: usize) -> bool {
    bytes
        .get(start..)
        .and_then(|stream| read_transmit_header(stream, TransmitForm::Signature))
        .is_some_and(|header| {
            header
                .description
                .iter()
                .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
                && description_kind(header.description) != DescriptionKind::Unresolved
        })
}

const MIN_ZLIB_MEMBER_LEN: usize = 8;

/// The distance the packed-member scan advances past the member at
/// `file_offset` whose decompressor reported `consumed` source bytes.
///
/// The report comes from the decompressor, not from a byte of the file, so it
/// is read rather than assumed: a count this file cannot address, or one below
/// the shortest zlib member, is a malformed member and is refused by name.
fn packed_member_advance(file_offset: usize, consumed: u64) -> Result<usize, CodecError> {
    let advance = usize::try_from(consumed).map_err(|_| {
        CodecError::malformed(format_args!(
            "nx packed member at {file_offset} reports {consumed} consumed source bytes, \
             which this file cannot address"
        ))
    })?;
    if advance < MIN_ZLIB_MEMBER_LEN {
        return Err(CodecError::malformed(format_args!(
            "nx packed member at {file_offset} reports {advance} consumed source bytes, \
             below the {MIN_ZLIB_MEMBER_LEN} a zlib member holds"
        )));
    }
    Ok(advance)
}

fn inflate_stream<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
) -> Result<Option<(Vec<u8>, u64)>, CodecError> {
    Ok(
        readable(inflate_zlib_member_owned(ctx, source, ExpandSpec::Unknown))?
            .map(|(inflated, consumed)| (inflated, u64_from_index(consumed))),
    )
}

fn is_zlib_header(cmf: u8, flg: u8) -> bool {
    cmf & 0x0f == 8 && cmf >> 4 <= 7 && ((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31)
}

pub(crate) fn classify(inflated: &[u8]) -> StreamBody {
    let Some(header) = read_transmit_header(inflated, TransmitForm::Signature) else {
        return StreamBody::Preview;
    };
    let printable = header
        .description
        .iter()
        .all(|byte| byte.is_ascii_graphic() || *byte == b' ')
        .then_some(header.description);
    let subtype = match description_kind(printable.unwrap_or_default()) {
        DescriptionKind::Partition => XtKind::Partition,
        DescriptionKind::Deltas => XtKind::Deltas,
        DescriptionKind::Plain => XtKind::Plain,
        DescriptionKind::Mesh | DescriptionKind::Unresolved => XtKind::Unresolved,
    };
    StreamBody::Parasolid {
        subtype,
        schema: header.schema.map(cadmpeg_parasolid::OwnedSchemaToken::from),
    }
}

#[cfg(test)]
mod tests;
