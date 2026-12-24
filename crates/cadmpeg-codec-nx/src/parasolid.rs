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

use std::collections::{BTreeMap, HashSet};

use cadmpeg_container::compression::inflate_zlib_member_owned;
use cadmpeg_core::bytes::{contains, find};
use cadmpeg_core::decode::{u64_from_index, ByteRange, DecodeContext, ExpandSpec, View};
use cadmpeg_core::CodecError;
use cadmpeg_parasolid::xt::XtKind;

use crate::container::Container;
use cadmpeg_parasolid::xt::stream::{
    description_kind, mesh_file_after, read as read_transmit_header, DescriptionKind, TransmitForm,
};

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
    /// Return the stable label used in summaries and reports.
    pub(crate) fn label(self) -> &'static str {
        match self {
            StreamKind::Partition => "partition",
            StreamKind::Deltas => "deltas",
            StreamKind::Plain => "plain",
            StreamKind::Preview => "preview",
        }
    }

    /// Return whether this kind contains Parasolid neutral-binary records.
    pub(crate) fn is_parasolid(self) -> bool {
        !matches!(self, StreamKind::Preview)
    }
}

impl From<XtKind> for StreamKind {
    /// The summary kind of a declared stream form. A retained payload whose
    /// description is unresolved contributes to the plain kind.
    fn from(kind: XtKind) -> Self {
        match kind {
            XtKind::Partition => Self::Partition,
            XtKind::Deltas => Self::Deltas,
            XtKind::Plain | XtKind::Unresolved => Self::Plain,
            XtKind::Preview => Self::Preview,
        }
    }
}

/// Classified stream body and its Parasolid schema.
#[derive(Debug, Clone)]
pub(crate) enum StreamBody {
    /// Parasolid records.
    Parasolid {
        /// Record subtype: any declared form but [`XtKind::Preview`].
        subtype: XtKind,
        /// Schema token.
        schema: Option<cadmpeg_parasolid::OwnedSchemaToken>,
    },
    /// Non-Parasolid payload.
    Preview,
}

impl StreamBody {
    /// The shared stream kind this classification names.
    ///
    /// A preview payload is not a Parasolid body. The shared readers treat it
    /// as an undeclared plain body, so its bytes contribute no topology.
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

/// A located and inflated stream from the canonical part payload.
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
    /// Whether `[file_offset, file_offset + consumed)` holds a zlib member;
    /// otherwise it holds the stream bytes as stored.
    pub(crate) compressed: bool,
    /// Inflated bytes.
    pub(crate) inflated: Vec<u8>,
    /// Payload classification.
    pub(crate) body: StreamBody,
    /// The inflated `MESH FILE` stream that follows this transmit stream and
    /// holds the PSM meshes its MESH records receive.
    pub(crate) mesh_file: Option<Vec<u8>>,
}

impl Stream {
    /// Stream classification.
    pub(crate) fn kind(&self) -> StreamKind {
        self.body.kind()
    }

    /// Parasolid schema token.
    pub(crate) fn schema_token(&self) -> Option<&cadmpeg_parasolid::OwnedSchemaToken> {
        match &self.body {
            StreamBody::Parasolid { schema, .. } => schema.as_ref(),
            StreamBody::Preview => None,
        }
    }
}

/// The shared XT view of every located stream.
pub(crate) fn xt_streams(streams: &[Stream]) -> Vec<cadmpeg_parasolid::xt::XtStream<'_>> {
    streams.iter().map(xt_stream).collect()
}

/// The shared XT view of one located stream.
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

/// Whether an inflated payload is a `MESH FILE` node sequence.
fn is_mesh_file(inflated: &[u8]) -> bool {
    read_transmit_header(inflated, TransmitForm::Transmit)
        .is_some_and(|header| description_kind(header.description) == DescriptionKind::Mesh)
}

/// The body form of a located stream. A retained body with no recognized description counts as a
/// plain one.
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

/// Move each `MESH FILE` stream onto the transmit stream that receives its meshes. A mesh file
/// that no transmit stream receives stays in the list as a retained stream.
fn attach_mesh_files(streams: &mut Vec<Stream>) {
    let kinds = streams.iter().map(sequence_kind).collect::<Vec<_>>();
    if !kinds.contains(&DescriptionKind::Mesh) {
        return;
    }
    let mut received = HashSet::new();
    for (at, kind) in kinds.iter().enumerate() {
        if matches!(kind, DescriptionKind::Mesh | DescriptionKind::Unresolved) {
            continue;
        }
        let following = at + 1;
        if let Some(position) = mesh_file_after(kinds[following..].iter().copied()) {
            let mesh = std::mem::take(&mut streams[following + position].inflated);
            streams[at].mesh_file = Some(mesh);
            received.insert(following + position);
        }
    }
    let mut positions = 0..;
    streams.retain(|_| positions.next().is_none_or(|at| !received.contains(&at)));
}

/// Locates, inflates, and classifies zlib streams in `/Root/UG_PART/UG_PART`.
pub(crate) fn extract_streams<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    container: &Container,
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
    let part = part_view.window();

    let mut streams = Vec::new();
    if container.segment_index().is_some() {
        let mut seen = BTreeMap::new();

        for wrapper in container.segment_stream_wrappers() {
            let Some(offset) = wrapper.zlib_offset.checked_sub(start) else {
                continue;
            };
            if offset
                .checked_add(2)
                .and_then(|end| part.get(offset..end))
                .is_none_or(|header| !is_zlib_header(header[0], header[1]))
            {
                continue;
            }
            if !match seen.entry(offset) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(wrapper.compressed_byte_len);
                    true
                }
                std::collections::btree_map::Entry::Occupied(_) => false,
            } {
                if seen.get(&offset) != Some(&wrapper.compressed_byte_len) {
                    return Err(CodecError::malformed(format_args!(
                        "conflicting indexed NX member lengths at file offset {}",
                        start + offset
                    )));
                }
                continue;
            }
            let compressed_end =
                offset
                    .checked_add(wrapper.compressed_byte_len)
                    .ok_or_else(|| {
                        CodecError::Malformed("indexed NX member extent overflows".into())
                    })?;
            let overlaps_preceding = seen
                .range(..offset)
                .next_back()
                .is_some_and(|(&previous, &length)| length > offset - previous);
            let overlaps_following = seen
                .range(offset..)
                .nth(1)
                .is_some_and(|(&following, _)| following < compressed_end);
            if overlaps_preceding || overlaps_following {
                return Err(CodecError::Malformed(
                    "overlapping indexed NX members".into(),
                ));
            }
            let source = part_view.child(offset, compressed_end).ok_or_else(|| {
                CodecError::Malformed("indexed NX member exceeds its part payload".into())
            })?;
            let Some((inflated, consumed)) = inflate_stream(ctx, source)? else {
                return Err(CodecError::malformed(format_args!(
                    "invalid indexed zlib member at file offset {}",
                    start + offset
                )));
            };
            if consumed != cadmpeg_core::decode::u64_from_index(wrapper.compressed_byte_len) {
                return Err(CodecError::malformed(format_args!(
                    "indexed zlib member length at file offset {} differs from its wrapper",
                    start + offset
                )));
            }
            let body = classify(&inflated);
            ctx.charge_entities(1, "admit NX streams")?;
            streams.push(Stream {
                file_offset: start + offset,
                consumed,
                compressed: true,
                inflated,
                body,
                mesh_file: None,
            });
        }
        let indexed_count = streams.len();
        append_unindexed_structural_streams(ctx, part_view, start, &mut streams)?;
        for at in indexed_count..streams.len() {
            let offset = streams[at].file_offset;
            if let Some(insertion) = streams[..at]
                .iter()
                .position(|stream| stream.file_offset > offset)
            {
                streams[insertion..=at].rotate_right(1);
            }
        }
        attach_mesh_files(&mut streams);
        return Ok(streams);
    }

    append_all_zlib_streams(ctx, part_view, start, &mut streams, false)?;
    attach_mesh_files(&mut streams);
    Ok(streams)
}

fn append_all_zlib_streams<'a>(
    ctx: &DecodeContext<'a>,
    part_view: View<'a>,
    file_start: usize,
    streams: &mut Vec<Stream>,
    structural_only: bool,
) -> Result<(), CodecError> {
    let part = part_view.window();
    let mut seen = BTreeMap::new();

    for stream in streams.iter() {
        match seen.entry(stream.file_offset) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(stream.consumed);
                true
            }
            std::collections::btree_map::Entry::Occupied(_) => false,
        };
    }
    let mut i = 0usize;
    while i + 2 <= part.len() {
        if is_zlib_header(part[i], part[i + 1]) {
            let file_offset = file_start + i;
            let following = seen.range(file_offset..).next();
            if let Some((&offset, &consumed)) =
                following.filter(|(offset, _)| **offset == file_offset)
            {
                i += packed_member_advance(offset, consumed)?;
                continue;
            }
            // `child` takes positions in the view's own space, which may not start at zero.
            let view_start = part_view.start();
            let source_end = following.map_or(part_view.end(), |(&offset, _)| {
                view_start + (offset - file_start)
            });
            let source = part_view.child(view_start + i, source_end).ok_or_else(|| {
                CodecError::Malformed("NX member offset exceeds its part payload".into())
            })?;
            if let Some((inflated, consumed)) = inflate_stream(ctx, source)? {
                let body = classify(&inflated);
                if match seen.entry(file_offset) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(consumed);
                        true
                    }
                    std::collections::btree_map::Entry::Occupied(_) => false,
                } && (!structural_only || structural_stream_candidate(body.kind(), &inflated)?)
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
                i += packed_member_advance(file_offset, consumed)?;
                continue;
            }
        }
        i += 1;
    }
    Ok(())
}

fn append_unindexed_structural_streams<'a>(
    ctx: &DecodeContext<'a>,
    part_view: View<'a>,
    file_start: usize,
    streams: &mut Vec<Stream>,
) -> Result<(), CodecError> {
    append_all_zlib_streams(ctx, part_view, file_start, streams, true)
}

fn structural_stream_candidate(kind: StreamKind, inflated: &[u8]) -> Result<bool, CodecError> {
    if !kind.is_parasolid() {
        return Ok(false);
    }
    if is_mesh_file(inflated) {
        return Ok(
            cadmpeg_parasolid::records::PrimaryRecords::read_mesh_file(inflated)?
                .is_some_and(|mesh| !mesh.records().is_empty()),
        );
    }
    if kind != StreamKind::Deltas {
        return Ok(cadmpeg_parasolid::records::PrimaryRecords::read(inflated)?
            .is_some_and(|primary| !primary.records().is_empty()));
    }
    let owner = cadmpeg_parasolid::records::DeltasRecords::read(inflated)?;
    Ok(owner.events().iter().any(|event| {
        matches!(
            event.content(),
            cadmpeg_parasolid::records::deltas::EventContent::PartitionPrefix(_)
        )
    }))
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
        let inflated = payload.to_vec();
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
        append_text_wrapped_streams(ctx, part, &mut streams)?;
    }
    // NX 9 stores its sections as zlib members inside the same legacy container.
    if streams.is_empty() {
        append_all_zlib_streams(ctx, part, part.start(), &mut streams, false)?;
    }
    Ok(streams)
}

/// The text-header terminator of a text-wrapped transmit section.
const TEXT_HEADER_END: &[u8] = b"**END_OF_HEADER";

/// Inflate the text-wrapped transmit sections of a legacy part payload
/// (spec §2.4): after `**END_OF_HEADER`, zero or more `*` to the line end,
/// the newline, an optional `+`, and one zlib member. The search resumes
/// after each inflated member.
fn append_text_wrapped_streams<'a>(
    ctx: &DecodeContext<'a>,
    part: View<'a>,
    streams: &mut Vec<Stream>,
) -> Result<(), CodecError> {
    let bytes = part.window();
    let mut search = 0;
    while let Some(relative) = bytes
        .get(search..)
        .and_then(|rest| find(rest, TEXT_HEADER_END))
    {
        let Some(after) = search
            .checked_add(relative)
            .and_then(|at| at.checked_add(TEXT_HEADER_END.len()))
        else {
            break;
        };
        search = after;
        let Some(rest) = bytes.get(after..) else {
            break;
        };
        let stars = rest.iter().take_while(|byte| **byte == b'*').count();
        if rest.get(stars) != Some(&b'\n') {
            continue;
        }
        let mut start = after + stars + 1;
        if bytes.get(start) == Some(&b'+') {
            start += 1;
        }
        if !bytes
            .get(start..start + 2)
            .is_some_and(|header| is_zlib_header(header[0], header[1]))
        {
            continue;
        }
        let absolute = part.start().checked_add(start).ok_or_else(|| {
            CodecError::Malformed("text-wrapped Parasolid member offset overflow".into())
        })?;
        let source = part.child(absolute, part.end()).ok_or_else(|| {
            CodecError::Malformed("text-wrapped Parasolid member escapes payload".into())
        })?;
        let Some((inflated, consumed)) = inflate_stream(ctx, source)? else {
            continue;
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
                && contains(header.description, b"TRANSMIT FILE")
        })
}

/// The shortest zlib member: the two-byte header, the two bytes a final empty
/// deflate block needs, and the four-byte Adler-32 trailer.
///
/// `inflate_zlib_member` returns only on the decompressor's `StreamEnd`, so it
/// read a complete member and nothing shorter than this is one.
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
    match inflate_zlib_member_owned(ctx, source, ExpandSpec::Unknown) {
        Ok((inflated, consumed)) => Ok(Some((inflated, u64_from_index(consumed)))),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(_) => Ok(None),
    }
}

/// A zlib header has compression method 8 and a 16-bit header divisible by
/// 31. NX uses the standard `78 01`, `78 9c`, and `78 da` variants, but the
/// predicate accepts every standards-conforming FLG byte rather than treating a
/// compression level as a format discriminator.
fn is_zlib_header(cmf: u8, flg: u8) -> bool {
    cmf & 0x0f == 8 && cmf >> 4 <= 7 && ((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31)
}

/// Classify an inflated payload from its prologue text and read the schema token.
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
