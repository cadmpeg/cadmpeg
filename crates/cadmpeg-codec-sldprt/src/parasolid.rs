// SPDX-License-Identifier: Apache-2.0
//! Extraction and header parsing for embedded Parasolid streams.
//!
//! A stream starts with `PS\0\0`, a big-endian description length and
//! description, padding, and a length-prefixed
//! `SCH_<modeller>_<schema>_<format>` token. Outer blocks may carry direct
//! streams or zlib-compressed streams inside a transmit wrapper. Stream
//! descriptions identify partition, deltas, and feature-profile payloads.

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;
use flate2::{Decompress, FlushDecompress, Status};
use std::ops::Range;

use crate::layout::{
    parasolid_chain_frame_header as chain_frame_hdr,
    parasolid_chain_section_header as chain_section_hdr, zlb_wrapper_header as zlb_hdr,
};

/// The constant 16-byte prefix of the wrapped Parasolid transmit-container
/// magic. When it is present, the actual `PS\0\0` stream is a nested zlib member
/// rather than bytes at the block payload's start ([spec §3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/sldprt.md#3-parasolid-stream), "wrapped"/"nested"
/// families). Native block sections place a chain length immediately before
/// this magic; compound one-frame wrappers place the frame header immediately
/// after it.
const WRAPPED_MAGIC_PREFIX: [u8; 16] = zlb_hdr::MAGIC_VALUE;
const WRAPPED_FRAME_HEADER_LEN: usize = chain_frame_hdr::LEN;
// resource-cap: MAX_WRAPPED_FRAME_UNCOMPRESSED = 2
const MAX_WRAPPED_FRAME_UNCOMPRESSED: usize = 512 * 1024 * 1024;

/// One extracted stream with the location and header proven during extraction.
#[derive(Debug, Clone)]
pub(crate) struct ExtractedStream {
    pub(crate) carrier: StreamCarrier,
    /// Direct-stream or wrapper offset in the outer payload.
    pub(crate) offset: usize,
    /// Extracted Parasolid stream bytes. A chained section cut at a frame
    /// that does not read holds the frames before that frame.
    pub(crate) payload: Vec<u8>,
    /// Header parsed from `payload` at extraction time.
    pub(crate) header: StreamHeader,
}

#[derive(Debug, Clone)]
pub(crate) enum StreamCarrier {
    Direct,
    Zlib(Range<usize>),
    Wrapped {
        frame: Range<usize>,
        chain_len_at: Option<usize>,
    },
    Unwritable,
}

/// Work allowed to the legacy zlib probe per byte of the outer payload. Each
/// zlib candidate charges the payload bytes after it.
pub(crate) const PROBE_WORK_PER_PAYLOAD_BYTE: usize = 16;

/// Streams extracted from one outer payload.
#[derive(Debug)]
pub(crate) struct ExtractedStreams {
    /// Streams in payload order.
    pub(crate) streams: Vec<ExtractedStream>,
    /// The legacy zlib probe reached its work limit before trying every
    /// candidate, so a later embedded body may be missing.
    pub(crate) probe_capped: bool,
    /// The byte ranges of the outer payload whose ZLB-wrapped frames do not
    /// read, in payload order.
    pub(crate) unread: Vec<Range<usize>>,
}

impl ExtractedStreams {
    fn complete(streams: Vec<ExtractedStream>) -> Self {
        Self::of(streams, false)
    }

    pub(crate) fn of(streams: Vec<ExtractedStream>, probe_capped: bool) -> Self {
        Self {
            streams,
            probe_capped,
            unread: Vec::new(),
        }
    }
}

mod weldment;

pub(crate) fn extract_streams_in_section(
    payload: &[u8],
    section: Option<&str>,
    ctx: &DecodeContext<'_>,
) -> Result<ExtractedStreams, CodecError> {
    if section == Some("ThirdPty/WELDMENT_STORAGE") && !has_wrapped_prefix(payload) {
        let direct = weldment::extract(payload, ctx)?;
        if !direct.streams.is_empty()
            || memchr::memmem::find(payload, &WRAPPED_MAGIC_PREFIX).is_none()
        {
            return Ok(direct);
        }
    }
    let dedup = !section.is_some_and(crate::decode::is_local_bodies_section);
    extract_streams_with_offsets_mode(payload, ctx, dedup)
}

/// Extract every stream with its direct or wrapper offset in the outer payload.
pub(crate) fn extract_streams_with_offsets(
    payload: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<ExtractedStreams, CodecError> {
    extract_streams_with_offsets_mode(payload, ctx, true)
}

fn extract_streams_with_offsets_mode(
    payload: &[u8],
    ctx: &DecodeContext<'_>,
    dedup: bool,
) -> Result<ExtractedStreams, CodecError> {
    let mut out = Vec::new();
    let wrapped_prefix = has_wrapped_prefix(payload);
    let starts = if wrapped_prefix {
        Vec::new()
    } else {
        direct_stream_headers(payload)?
    };
    let mut starts = starts.into_iter().peekable();
    while let Some((start, header)) = starts.next() {
        let end = starts.peek().map_or(payload.len(), |(offset, _)| *offset);
        let payload = retained_copy(ctx, &payload[start..end], "retain direct Parasolid stream")?;
        out.push(ExtractedStream {
            offset: start,
            carrier: StreamCarrier::Direct,
            payload,
            header,
        });
    }
    if !out.is_empty() {
        return Ok(ExtractedStreams::complete(out));
    }
    let mut has_magic = false;
    let mut unread = Vec::new();
    for magic_at in memchr::memmem::find_iter(payload, &WRAPPED_MAGIC_PREFIX) {
        has_magic = true;
        let stream = if magic_at == 0 {
            single_wrapped_stream(payload, magic_at, ctx)?
        } else {
            chained_wrapped_stream(payload, magic_at, ctx)?
        };
        match stream {
            Wrapped::Stream(stream) => {
                if !dedup || !stream_payload_present(&out, &stream.payload) {
                    out.push(stream);
                }
            }
            Wrapped::Cut {
                stream,
                unread: span,
            } => {
                if !dedup || !stream_payload_present(&out, &stream.payload) {
                    out.push(stream);
                }
                unread.push(span);
            }
            Wrapped::Unread(span) => unread.push(span),
            Wrapped::None => {}
        }
    }
    if !has_magic {
        return Ok(ExtractedStreams::complete(out));
    }
    if !out.is_empty() || wrapped_prefix {
        // A payload with the section prefix is a malformed chained wrapper,
        // not a reason to retain its first frame as a complete stream. This
        // prevents a bad continuation from silently recreating the historical
        // one-megabyte truncation.
        out.sort_by_key(|stream| stream.offset);
        return Ok(ExtractedStreams {
            streams: out,
            probe_capped: false,
            unread,
        });
    }

    // Preserve older nested wrappers that do not carry the chained-section
    // prefix. Try each zlib member; the first that inflates to a `PS\0\0`-leading
    // stream is the embedded body. zlib headers are `78 01` / `78 9c` / `78 da`.
    // Each candidate charges the payload bytes after it; the probe stops at
    // `PROBE_WORK_PER_PAYLOAD_BYTE` times the payload length and reports the
    // stop. A payload too large to state that limit is reported unprobed.
    let Some(probe_limit) = payload.len().checked_mul(PROBE_WORK_PER_PAYLOAD_BYTE) else {
        return Ok(ExtractedStreams {
            streams: out,
            probe_capped: true,
            unread,
        });
    };
    let work = WorkBudget::new(probe_limit);
    let mut probe_capped = false;
    let Some(probe_end) = payload.len().checked_sub(1) else {
        return Ok(ExtractedStreams {
            streams: out,
            probe_capped: false,
            unread,
        });
    };
    for i in memchr::memchr_iter(0x78, &payload[..probe_end]) {
        if matches!(payload[i + 1], 0x01 | 0x9c | 0xda) {
            if !work.charge_by(payload.len() - i) {
                probe_capped = true;
                break;
            }
            let inner = match inflate_zlib_member(
                ctx,
                View::over_retained(&payload[i..]),
                ExpandSpec::Unknown,
            ) {
                Ok((view, consumed)) if view.window().starts_with(b"PS\0\0") => {
                    if let Some(header) = stream_header(view.window())? {
                        Some(ExtractedStream {
                            offset: i,
                            carrier: StreamCarrier::Zlib(i..i + consumed),
                            payload: retained_copy(
                                ctx,
                                view.window(),
                                "retain Parasolid zlib candidate",
                            )?,
                            header,
                        })
                    } else {
                        None
                    }
                }
                Ok(_) => None,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => None,
            };
            if let Some(stream) = inner {
                if !stream_payload_present(&out, &stream.payload) {
                    out.push(stream);
                }
            }
        }
    }
    // A probe stream that starts inside an uninflated frame reads that frame's
    // member, so the frame is not unread.
    unread.retain(|span| !out.iter().any(|stream| span.contains(&stream.offset)));
    Ok(ExtractedStreams {
        streams: out,
        probe_capped,
        unread,
    })
}

/// What one ZLB wrapper at a magic offset holds.
enum Wrapped {
    /// The wrapper's members inflate to a Parasolid stream.
    Stream(ExtractedStream),
    /// The wrapper's frames do not read: a zlib member does not inflate to
    /// its declared size or declares more than the frame ceiling, or a frame
    /// runs past its section. A chained section is also unread when it is
    /// cut at its first frame, or when it is cut and the frames before the
    /// cut do not inflate to a Parasolid stream. The range spans the wrapper
    /// in the outer payload.
    Unread(Range<usize>),
    /// A chained section is cut at a frame that does not read; the frames
    /// before it inflate to `stream`, and `unread` spans the cut frame to the
    /// section end.
    Cut {
        stream: ExtractedStream,
        unread: Range<usize>,
    },
    /// The bytes at the magic frame no member, the frame states an empty
    /// stream, or the inflated bytes are not a Parasolid stream.
    None,
}

impl Wrapped {
    fn stream(stream: Option<ExtractedStream>) -> Self {
        stream.map_or(Self::None, Self::Stream)
    }
}

fn stream_payload_present(streams: &[ExtractedStream], payload: &[u8]) -> bool {
    streams.iter().any(|known| known.payload == payload)
}

/// Copy stream bytes that the decoded output keeps.
fn retained_copy(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    operation: &'static str,
) -> Result<Vec<u8>, CodecError> {
    ctx.retain_bytes(cadmpeg_core::decode::u64_from_index(bytes.len()), operation)?;
    Ok(bytes.to_vec())
}

fn has_wrapped_prefix(payload: &[u8]) -> bool {
    payload.starts_with(&WRAPPED_MAGIC_PREFIX)
        || payload
            .get(chain_section_hdr::MAGIC..chain_section_hdr::MAGIC + WRAPPED_MAGIC_PREFIX.len())
            == Some(&WRAPPED_MAGIC_PREFIX)
}

fn single_wrapped_stream(
    payload: &[u8],
    magic_at: usize,
    ctx: &DecodeContext<'_>,
) -> Result<Wrapped, CodecError> {
    let frame = (|| {
        let frame_at = magic_at.checked_add(WRAPPED_MAGIC_PREFIX.len())?;
        let uncompressed_size = View::u32_le_at(
            payload,
            frame_at.checked_add(chain_frame_hdr::UNCOMPRESSED_SIZE)?,
        )
        .and_then(as_usize)?;
        let member_size = View::u32_le_at(
            payload,
            frame_at.checked_add(chain_frame_hdr::ZLIB_MEMBER_SIZE)?,
        )
        .and_then(as_usize)?;
        let member_start = frame_at.checked_add(WRAPPED_FRAME_HEADER_LEN)?;
        let member_end = member_start.checked_add(member_size)?;
        Some((
            payload.get(member_start..member_end)?,
            uncompressed_size,
            member_end,
        ))
    })();
    let Some((member, uncompressed_size, member_end)) = frame else {
        return Ok(Wrapped::None);
    };
    if uncompressed_size == 0 || member.is_empty() {
        return Ok(Wrapped::None);
    }
    match inflate_zlib_frame(ctx, member, uncompressed_size)? {
        Some(bytes) => extracted_stream(
            magic_at,
            bytes,
            StreamCarrier::Wrapped {
                frame: magic_at + WRAPPED_MAGIC_PREFIX.len()..member_end,
                chain_len_at: None,
            },
        )
        .map(Wrapped::stream),
        None => Ok(Wrapped::Unread(magic_at..member_end)),
    }
}

fn chained_wrapped_stream(
    payload: &[u8],
    magic_at: usize,
    ctx: &DecodeContext<'_>,
) -> Result<Wrapped, CodecError> {
    let Some(chain_len_at) = magic_at.checked_sub(chain_section_hdr::MAGIC) else {
        return Ok(Wrapped::None);
    };
    let Some(chain_len) = View::u32_le_at(payload, chain_len_at).and_then(as_usize) else {
        return Ok(Wrapped::None);
    };
    if chain_len < WRAPPED_MAGIC_PREFIX.len() + WRAPPED_FRAME_HEADER_LEN {
        return Ok(Wrapped::None);
    }
    let Some(section_end) = magic_at.checked_add(chain_len) else {
        return Ok(Wrapped::None);
    };
    if section_end > payload.len() {
        return Ok(Wrapped::None);
    }

    let Some(mut frame_at) = magic_at.checked_add(WRAPPED_MAGIC_PREFIX.len()) else {
        return Ok(Wrapped::None);
    };
    // A frame that runs past the section, a member that does not inflate, or
    // bytes after the frames that are neither a frame nor zero padding cut
    // the section at that frame: the frames before it read, the rest does not.
    let mut frame_outputs = Vec::new();
    let mut first_frame = None;
    let cut = loop {
        if frame_at >= section_end {
            break None;
        }
        let start = frame_at;
        let Some(remaining) = payload.get(frame_at..section_end) else {
            break Some(start);
        };
        if remaining.iter().all(|byte| *byte == 0) {
            break None;
        }
        if remaining.len() < WRAPPED_FRAME_HEADER_LEN {
            break Some(start);
        }
        let Some(uncompressed_size) = frame_at
            .checked_add(chain_frame_hdr::UNCOMPRESSED_SIZE)
            .and_then(|at| View::u32_le_at(payload, at))
            .and_then(as_usize)
        else {
            break Some(start);
        };
        let Some(member_size) = frame_at
            .checked_add(chain_frame_hdr::ZLIB_MEMBER_SIZE)
            .and_then(|at| View::u32_le_at(payload, at))
            .and_then(as_usize)
        else {
            break Some(start);
        };
        let Some(member_end) = frame_at
            .checked_add(WRAPPED_FRAME_HEADER_LEN)
            .and_then(|member_start| member_start.checked_add(member_size))
            .filter(|member_end| *member_end <= section_end)
        else {
            break Some(start);
        };
        frame_at = member_end;
        // A frame with no bytes on either side holds an empty stream.
        if uncompressed_size == 0 || member_size == 0 {
            continue;
        }
        let Some(member) = payload.get(start + WRAPPED_FRAME_HEADER_LEN..member_end) else {
            break Some(start);
        };
        let Some(frame) = inflate_zlib_frame(ctx, member, uncompressed_size)? else {
            break Some(start);
        };
        first_frame.get_or_insert(start..member_end);
        frame_outputs.push(frame);
    };
    let whole = |cut: Option<usize>| match cut {
        Some(_) => Wrapped::Unread(chain_len_at..section_end),
        None => Wrapped::None,
    };
    if frame_outputs.is_empty() {
        return Ok(whole(cut));
    }
    let carrier = match first_frame {
        Some(frame) if cut.is_none() && frame_outputs.len() == 1 => StreamCarrier::Wrapped {
            frame,
            chain_len_at: Some(chain_len_at),
        },
        _ => StreamCarrier::Unwritable,
    };
    let stream = if frame_outputs.len() == 1 {
        frame_outputs.remove(0)
    } else {
        ctx.concat_retained(&frame_outputs, "retain concatenated Parasolid stream")?
    };
    Ok(
        match (extracted_stream(chain_len_at, stream, carrier)?, cut) {
            (None, cut) => whole(cut),
            (Some(stream), None) => Wrapped::Stream(stream),
            (Some(stream), Some(start)) => Wrapped::Cut {
                stream,
                unread: start..section_end,
            },
        },
    )
}

fn extracted_stream(
    offset: usize,
    payload: Vec<u8>,
    carrier: StreamCarrier,
) -> Result<Option<ExtractedStream>, CodecError> {
    if !payload.starts_with(b"PS\0\0") {
        return Ok(None);
    }
    let Some(header) = stream_header(&payload)? else {
        return Ok(None);
    };
    Ok(Some(ExtractedStream {
        carrier,
        offset,
        payload,
        header,
    }))
}

fn as_usize(value: u32) -> Option<usize> {
    usize::try_from(value).ok()
}

fn inflate_zlib_frame(
    ctx: &DecodeContext<'_>,
    member: &[u8],
    expected: usize,
) -> Result<Option<Vec<u8>>, CodecError> {
    if expected == 0 {
        return Ok(None);
    }
    let declared = u64::try_from(expected)
        .map_err(|_| CodecError::NotImplemented("Parasolid frame length exceeds u64".into()))?;
    // A frame that declares more than the frame ceiling is not extracted; the
    // block keeps its other stream candidates.
    if expected > MAX_WRAPPED_FRAME_UNCOMPRESSED {
        return Ok(None);
    }
    let mut output = ctx.begin_expand(ExpandSpec::Exact(declared))?;
    let mut decoder = Decompress::new(true);
    let mut input_at = 0usize;
    let mut chunk = [0_u8; 8192];
    loop {
        let before_input = decoder.total_in();
        let before_output = decoder.total_out();
        let Some(input) = member.get(input_at..) else {
            return Ok(None);
        };
        let Ok(status) = decoder.decompress(input, &mut chunk, FlushDecompress::None) else {
            return Ok(None);
        };
        let Some(consumed) = usize::try_from(decoder.total_in() - before_input).ok() else {
            return Ok(None);
        };
        let Some(produced) = usize::try_from(decoder.total_out() - before_output).ok() else {
            return Ok(None);
        };
        let Some(next_input_at) = input_at.checked_add(consumed) else {
            return Ok(None);
        };
        input_at = next_input_at;
        let Some(remaining) = u64::try_from(expected)
            .ok()
            .and_then(|expected| expected.checked_sub(output.written()))
        else {
            return Ok(None);
        };
        let produced_u64 = u64::try_from(produced)
            .map_err(|_| CodecError::NotImplemented("Parasolid frame output exceeds u64".into()))?;
        if input_at > member.len() || produced_u64 > remaining {
            return Ok(None);
        }
        output.write(&chunk[..produced])?;
        if status == Status::StreamEnd {
            if input_at != member.len() || output.written() != declared {
                return Ok(None);
            }
            return output.finalize_owned().map(Some);
        }
        if consumed == 0 && produced == 0 {
            return Ok(None);
        }
    }
}

fn direct_stream_headers(payload: &[u8]) -> Result<Vec<(usize, StreamHeader)>, CodecError> {
    let mut headers = Vec::new();
    for start in memchr::memmem::find_iter(payload, b"PS\0\0") {
        if let Some(header) = stream_header(&payload[start..])? {
            headers.push((start, header));
        }
    }
    Ok(headers)
}

/// Parsed framing fields for one Parasolid stream.
#[derive(Debug, Clone)]
pub(crate) struct StreamHeader {
    /// Human-readable stream description.
    pub(crate) description: String,
    /// `SCH_<modeller>_<schema>_<format>` schema token.
    pub(crate) schema: cadmpeg_parasolid::OwnedSchemaToken,
    /// Exclusive byte end of the schema token.
    pub(crate) body_offset: usize,
}

/// Parse a Parasolid header from a buffer containing a leading-window signature.
///
/// Returns `None` when the signature, description, or schema token is missing or
/// truncated.
pub(crate) fn stream_header(payload: &[u8]) -> Result<Option<StreamHeader>, CodecError> {
    let Some(header) = cadmpeg_parasolid::xt::stream::read(
        payload,
        cadmpeg_parasolid::xt::stream::TransmitForm::Windowed,
    ) else {
        return Ok(None);
    };
    let Some(token) = header.schema else {
        return Ok(None);
    };
    let mut description = String::new();
    append_lossy_utf8(&mut description, header.description);

    let schema = cadmpeg_parasolid::OwnedSchemaToken::try_from(token.value().to_owned())
        .map_err(|_| CodecError::Malformed("Parasolid schema token is invalid".into()))?;

    Ok(Some(StreamHeader {
        description,
        schema,
        body_offset: header.schema_end,
    }))
}

fn append_lossy_utf8(output: &mut String, mut bytes: &[u8]) {
    loop {
        match std::str::from_utf8(bytes) {
            Ok(valid) => {
                output.push_str(valid);
                break;
            }
            Err(error) => {
                let valid = std::str::from_utf8(&bytes[..error.valid_up_to()]);
                if let Ok(valid) = valid {
                    output.push_str(valid);
                }
                output.push(char::REPLACEMENT_CHARACTER);
                let invalid = error
                    .error_len()
                    .unwrap_or(bytes.len() - error.valid_up_to());
                let Some(remaining) = bytes.get(error.valid_up_to() + invalid..) else {
                    break;
                };
                bytes = remaining;
            }
        }
    }
}

/// The body bytes a Parasolid stream header names.
///
/// # Errors
///
/// Refuses a body offset past the payload, naming the offset and the payload
/// length: a header that states its body outside its own stream is a framing
/// error, not an empty body.
pub(crate) fn header_body<'a>(
    payload: &'a [u8],
    header: &StreamHeader,
) -> Result<&'a [u8], CodecError> {
    payload.get(header.body_offset..).ok_or_else(|| {
        CodecError::malformed(format!(
            "sldprt Parasolid stream header states body offset {} past its {}-byte payload",
            header.body_offset,
            payload.len()
        ))
    })
}

/// Whether the transmit description names a deltas stream.
pub(crate) fn is_deltas_stream(header: &StreamHeader) -> bool {
    header
        .description
        .as_bytes()
        .windows(b"deltas".len())
        .any(|window| window.eq_ignore_ascii_case(b"deltas"))
}

/// Test whether the description identifies a partition or deltas body stream.
pub(crate) fn is_body_stream(header: &StreamHeader) -> bool {
    let bytes = header.description.as_bytes();
    bytes
        .windows(9)
        .any(|part| part.eq_ignore_ascii_case(b"partition"))
        || bytes
            .windows(6)
            .any(|part| part.eq_ignore_ascii_case(b"deltas"))
}

/// Test whether the description identifies a Parasolid `: MESH FILE` stream.
pub(crate) fn is_mesh_file_stream(header: &StreamHeader) -> bool {
    matches!(
        cadmpeg_parasolid::xt::stream::description_kind(header.description.as_bytes()),
        cadmpeg_parasolid::xt::stream::DescriptionKind::Mesh
    )
}

/// Return the `: MESH FILE` stream payload immediately following the body stream
/// at `offset` within `streams`, stopping before the next body stream.
pub(crate) fn following_mesh_file(streams: &[ExtractedStream], offset: usize) -> Option<&[u8]> {
    for stream in streams.iter().filter(|stream| stream.offset > offset) {
        if is_mesh_file_stream(&stream.header) {
            return Some(stream.payload.as_slice());
        }
        if is_body_stream(&stream.header) {
            break;
        }
    }
    None
}

pub(crate) mod control_vertices;

#[cfg(test)]
mod tests;
