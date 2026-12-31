// SPDX-License-Identifier: Apache-2.0
//! Extraction and header parsing for embedded Parasolid streams.
//!
//! A stream starts with `PS\0\0`, a big-endian description length and
//! description, padding, and a length-prefixed
//! `SCH_<modeller>_<schema>_<format>` token. Outer blocks may carry direct
//! streams or zlib-compressed streams inside a transmit wrapper. Stream
//! descriptions identify partition, deltas, and feature-profile payloads.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compression::{
    inflate_zlib_exact_owned, inflate_zlib_member_probe, is_zlib_header, ZlibMemberProbe,
};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::error::readable;
use cadmpeg_core::CodecError;
use cadmpeg_parasolid::stream::{description_kind, mesh_file_after, DescriptionKind};
use std::ops::Range;

use crate::ascii_case::contains_ascii_case_insensitive;
use crate::layout::zlb_wrapper_header as zlb_hdr;
use crate::layout::{
    parasolid_chain_frame_header as chain_frame_hdr,
    parasolid_chain_section_header as chain_section_hdr,
};

// resource-cap: MAX_WRAPPED_FRAME_UNCOMPRESSED = 2
const MAX_WRAPPED_FRAME_UNCOMPRESSED: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct ExtractedStream {
    pub(crate) carrier: StreamCarrier,
    pub(crate) offset: usize,
    pub(crate) payload: Vec<u8>,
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
/// zlib candidate charges the input bytes the inflater consumed.
pub(crate) const PROBE_WORK_PER_PAYLOAD_BYTE: usize = 16;

#[derive(Debug)]
pub(crate) struct ExtractedStreams {
    pub(crate) streams: Vec<ExtractedStream>,
    /// The legacy zlib probe reached its work limit before trying every
    /// candidate, so a later embedded body may be missing.
    pub(crate) probe_capped: bool,
    /// Frames of a ZLB wrapper that do not read.
    pub(crate) unread: Vec<Range<usize>>,
    /// Declared weldment XT extents that do not read.
    pub(crate) unread_extents: Vec<Range<usize>>,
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
            unread_extents: Vec::new(),
        }
    }

    /// Whether every part of the payload that frames a stream read.
    pub(crate) fn is_whole(&self) -> bool {
        self.unread.is_empty() && self.unread_extents.is_empty()
    }
}

mod weldment;

pub(crate) fn extract_streams_in_section(
    payload: &[u8],
    section: Option<&str>,
    ctx: &DecodeContext<'_>,
) -> Result<ExtractedStreams, CodecError> {
    if section == Some("ThirdPty/WELDMENT_STORAGE") && !has_wrapped_prefix(payload) {
        let (direct, damaged) = weldment::extract(payload, ctx)?;
        if !direct.streams.is_empty() {
            return Ok(direct);
        }
        if let Some(error) = damaged {
            // Only framed wrappers are looked for beside a damaged extent. The
            // extent is never read as a stream and stays listed as unread, up
            // to the first wrapper that reads inside it.
            let mut framed = framed_wrappers(payload, ctx, true)?;
            if framed.streams.is_empty() {
                return Err(error);
            }
            framed.unread_extents = direct.unread_extents;
            for span in &mut framed.unread_extents {
                for stream in &framed.streams {
                    if span.contains(&stream.offset) {
                        span.end = stream.offset;
                    }
                }
            }
            return Ok(framed);
        }
        if memchr::memmem::find(payload, &WRAPPED_PAYLOAD_MAGIC).is_none() {
            return Ok(direct);
        }
    }
    let dedup = section.is_none_or(|s| !crate::parasolid::is_local_bodies_section(s));
    extract_streams_with_offsets_mode(payload, ctx, dedup)
}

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
        let payload = ctx.retained_copy(&payload[start..end], "retain direct Parasolid stream")?;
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
    let has_magic = memchr::memmem::find(payload, &WRAPPED_PAYLOAD_MAGIC).is_some();
    let ExtractedStreams {
        streams: mut out,
        mut unread,
        ..
    } = framed_wrappers(payload, ctx, dedup)?;
    if !has_magic {
        return Ok(ExtractedStreams::complete(out));
    }
    if !out.is_empty() || wrapped_prefix {
        out.sort_by_key(|stream| stream.offset);
        return Ok(ExtractedStreams {
            streams: out,
            probe_capped: false,
            unread,
            unread_extents: Vec::new(),
        });
    }

    // Preserve older nested wrappers that do not carry the chained-section
    // prefix. Try each zlib member; one that inflates to a `PS\0\0`-leading
    // stream is an embedded body.
    // Each candidate charges the input bytes the inflater consumed; the probe
    // stops at `PROBE_WORK_PER_PAYLOAD_BYTE` times the payload length and
    // reports the stop. A payload too large to state that limit is reported
    // unprobed.
    let Some(probe_limit) = payload.len().checked_mul(PROBE_WORK_PER_PAYLOAD_BYTE) else {
        return Ok(ExtractedStreams {
            streams: out,
            probe_capped: true,
            unread,
            unread_extents: Vec::new(),
        });
    };
    let work = WorkBudget::new(probe_limit);
    let mut probe_capped = false;
    let Some(probe_end) = payload.len().checked_sub(1) else {
        return Ok(ExtractedStreams {
            streams: out,
            probe_capped: false,
            unread,
            unread_extents: Vec::new(),
        });
    };
    for i in memchr::memchr_iter(0x78, &payload[..probe_end]) {
        let Some(&next_byte) = i.checked_add(1).and_then(|at| payload.get(at)) else {
            continue;
        };
        if !is_zlib_header([0x78, next_byte]) {
            continue;
        }
        match inflate_zlib_member_probe(
            ctx,
            View::over_retained(&payload[i..]),
            ExpandSpec::Unknown,
        )? {
            ZlibMemberProbe::Ok { inflated, consumed } => {
                let end = i
                    .checked_add(consumed)
                    .ok_or_else(|| CodecError::malformed("Parasolid zlib stream end overflow"))?;
                let admitted = if inflated.starts_with(b"PS\0\0") {
                    if let Some(header) = stream_header(&inflated)? {
                        Some(ExtractedStream {
                            offset: i,
                            carrier: StreamCarrier::Zlib(i..end),
                            payload: ctx
                                .retained_copy(&inflated, "retain Parasolid zlib candidate")?,
                            header,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                let charged = work.charge_by(consumed.max(1));
                if let Some(stream) = admitted {
                    if !stream_payload_present(&out, &stream.payload) {
                        out.push(stream);
                    }
                }
                if !charged {
                    probe_capped = true;
                    break;
                }
            }
            ZlibMemberProbe::Invalid { consumed } => {
                if !work.charge_by(consumed.max(2)) {
                    probe_capped = true;
                    break;
                }
            }
        }
    }
    unread.retain(|span| !out.iter().any(|stream| span.contains(&stream.offset)));
    Ok(ExtractedStreams {
        streams: out,
        probe_capped,
        unread,
        unread_extents: Vec::new(),
    })
}

/// The streams of the framed ZLB wrappers in `payload`, in the order of their
/// magic, and the frames that do not read.
fn framed_wrappers(
    payload: &[u8],
    ctx: &DecodeContext<'_>,
    dedup: bool,
) -> Result<ExtractedStreams, CodecError> {
    let mut out = Vec::new();
    let mut unread = Vec::new();
    for magic_at in memchr::memmem::find_iter(payload, &WRAPPED_PAYLOAD_MAGIC) {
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
    Ok(ExtractedStreams {
        unread,
        ..ExtractedStreams::complete(out)
    })
}

enum Wrapped {
    Stream(ExtractedStream),
    /// The wrapper's frames do not read: a zlib member does not inflate to
    /// its declared size or declares more than the frame ceiling, or a frame
    /// runs past its section. A chained section is also unread when it is
    /// cut at its first frame, or when it is cut and the frames before the
    /// cut do not inflate to a Parasolid stream. The range spans the wrapper
    /// in the outer payload.
    Unread(Range<usize>),
    Cut {
        stream: ExtractedStream,
        unread: Range<usize>,
    },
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

fn has_wrapped_prefix(payload: &[u8]) -> bool {
    const CHAIN_MAGIC_END: usize = chain_section_hdr::MAGIC + WRAPPED_PAYLOAD_MAGIC.len();
    payload.starts_with(&WRAPPED_PAYLOAD_MAGIC)
        || payload.get(chain_section_hdr::MAGIC..CHAIN_MAGIC_END) == Some(&WRAPPED_PAYLOAD_MAGIC)
}

fn single_wrapped_stream(
    payload: &[u8],
    magic_at: usize,
    ctx: &DecodeContext<'_>,
) -> Result<Wrapped, CodecError> {
    let Some(frame_at) = magic_at.checked_add(WRAPPED_PAYLOAD_MAGIC.len()) else {
        return Ok(Wrapped::None);
    };
    let Some(frame) = ZlibFrame::at(payload, frame_at) else {
        return Ok(Wrapped::Unread(magic_at..payload.len()));
    };
    if frame.is_empty() {
        return Ok(Wrapped::None);
    }
    if frame.member.end > payload.len() {
        return Ok(Wrapped::Unread(magic_at..payload.len()));
    }
    let member_end = frame.member.end;
    match inflate_kernel_frame(ctx, payload, &frame)? {
        Some(bytes) => extracted_stream(
            magic_at,
            bytes,
            StreamCarrier::Wrapped {
                frame: frame_at..member_end,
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
    const MIN_CHAIN_LEN: usize = WRAPPED_PAYLOAD_MAGIC.len() + chain_frame_hdr::LEN;
    let Some(chain_len_at) = magic_at.checked_sub(chain_section_hdr::MAGIC) else {
        return Ok(Wrapped::None);
    };
    let Some(chain_len) = View::u32_le_at(payload, chain_len_at).and_then(as_usize) else {
        return Ok(Wrapped::None);
    };
    if chain_len < MIN_CHAIN_LEN {
        return Ok(Wrapped::None);
    }
    let Some(section_end) = magic_at.checked_add(chain_len) else {
        return Ok(Wrapped::None);
    };
    if section_end > payload.len() {
        return Ok(Wrapped::Unread(chain_len_at..payload.len()));
    }

    let Some(mut frame_at) = magic_at.checked_add(WRAPPED_PAYLOAD_MAGIC.len()) else {
        return Ok(Wrapped::None);
    };
    let mut frames = Vec::new();
    let header_cut = loop {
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
        let Some(frame) =
            ZlibFrame::at(payload, start).filter(|frame| frame.member.end <= section_end)
        else {
            break Some(start);
        };
        frame_at = frame.member.end;
        if frame.is_empty() {
            continue;
        }
        frames.push((start, frame));
    };
    let mut frame_outputs = Vec::with_capacity(frames.len());
    let mut first_frame = None;
    let helpers = cadmpeg_core::parallelism::available_helpers();
    let parallel_workers = helpers
        .checked_add(1)
        .map_or_else(cadmpeg_core::parallelism, |w| {
            w.min(cadmpeg_core::parallelism())
        })
        .min(frames.len());
    let start_serial = if frames.len() >= 4 && parallel_workers > 1 {
        let inflated = ctx.fork_prefix(parallel_workers, &frames, |fork_ctx, (_, frame)| {
            inflate_kernel_frame(fork_ctx, payload, frame).ok()?
        });
        let count = inflated.len();
        if count > 0 {
            let (start, ref frame) = frames[0];
            first_frame = Some(start..frame.member.end);
        }
        frame_outputs.extend(inflated);
        count
    } else {
        0
    };
    let mut cut = header_cut;
    for &(start, ref frame) in &frames[start_serial..] {
        let Some(bytes) = inflate_kernel_frame(ctx, payload, frame)? else {
            cut = Some(start);
            break;
        };
        first_frame.get_or_insert(start..frame.member.end);
        frame_outputs.push(bytes);
    }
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

/// A zlib member with its stated sizes, as it follows the wrapper magic and as
/// each frame of a chained section holds it.
pub(crate) struct ZlibFrame {
    uncompressed_size: usize,
    member: Range<usize>,
}

impl ZlibFrame {
    pub(crate) fn at(bytes: &[u8], at: usize) -> Option<Self> {
        let header = bytes.get(at..at.checked_add(chain_frame_hdr::LEN)?)?;
        let size = |offset| usize::try_from(View::u32_le_at(header, offset)?).ok();
        let start = at.checked_add(chain_frame_hdr::LEN)?;
        Some(Self {
            uncompressed_size: size(chain_frame_hdr::UNCOMPRESSED_SIZE)?,
            member: start..start.checked_add(size(chain_frame_hdr::ZLIB_MEMBER_SIZE)?)?,
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.uncompressed_size == 0 && self.member.is_empty()
    }

    /// The offset after the member, where the next frame starts.
    pub(crate) fn end(&self) -> usize {
        self.member.end
    }

    pub(crate) fn expand(
        &self,
        ctx: &DecodeContext<'_>,
        bytes: &[u8],
    ) -> Result<Option<Vec<u8>>, CodecError> {
        let Some(member) = bytes.get(self.member.clone()) else {
            return Ok(None);
        };
        let size = ExpandSpec::Exact(u64_from_index(self.uncompressed_size));
        readable(
            inflate_zlib_exact_owned(ctx, View::over_retained(member), size)
                .map_err(CodecError::from),
        )
    }
}

pub(crate) fn inflate_kernel_frame(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    frame: &ZlibFrame,
) -> Result<Option<Vec<u8>>, CodecError> {
    if frame.uncompressed_size > MAX_WRAPPED_FRAME_UNCOMPRESSED {
        return Ok(None);
    }
    frame.expand(ctx, payload)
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

#[derive(Debug, Clone)]
pub(crate) struct StreamHeader {
    pub(crate) description: String,
    pub(crate) schema: cadmpeg_parasolid::OwnedSchemaToken,
    pub(crate) body_offset: usize,
}

pub(crate) fn stream_header(payload: &[u8]) -> Result<Option<StreamHeader>, CodecError> {
    let Some(header) =
        cadmpeg_parasolid::stream::read(payload, cadmpeg_parasolid::stream::TransmitForm::Windowed)
    else {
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
                    .or_else(|| bytes.len().checked_sub(error.valid_up_to()))
                    .unwrap_or(1);
                let Some(remaining) = error
                    .valid_up_to()
                    .checked_add(invalid)
                    .and_then(|at| bytes.get(at..))
                else {
                    break;
                };
                bytes = remaining;
            }
        }
    }
}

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

/// The body form the transmit description names: one of the forms of `parasolid.md` §1, else the
/// one whose word the description holds.
pub(crate) fn stream_kind(header: &StreamHeader) -> DescriptionKind {
    let kind = description_kind(header.description.as_bytes());
    if kind != DescriptionKind::Unresolved {
        kind
    } else if contains_ascii_case_insensitive(&header.description, "deltas") {
        DescriptionKind::Deltas
    } else if contains_ascii_case_insensitive(&header.description, "partition") {
        DescriptionKind::Partition
    } else {
        DescriptionKind::Unresolved
    }
}

pub(crate) fn is_body_stream(header: &StreamHeader) -> bool {
    matches!(
        stream_kind(header),
        DescriptionKind::Partition | DescriptionKind::Deltas
    )
}

pub(crate) fn following_mesh_file(streams: &[ExtractedStream], offset: usize) -> Option<&[u8]> {
    let following = || streams.iter().filter(|stream| stream.offset > offset);
    let position = mesh_file_after(following().map(|stream| stream_kind(&stream.header)))?;
    Some(following().nth(position)?.payload.as_slice())
}

pub(crate) mod control_vertices;

/// Test whether a section holds the bodies of imported features (spec §3.3).
pub(crate) fn is_local_bodies_section(name: &str) -> bool {
    let name = name.replace('\\', "/");
    let mut parts = name.rsplit('/');
    parts
        .next()
        .is_some_and(|last| last.eq_ignore_ascii_case("LocalBodies"))
        && parts
            .next()
            .is_some_and(|folder| contains_ascii_case_insensitive(folder, "FeatureBodies"))
}

pub(crate) const WRAPPED_PAYLOAD_MAGIC: [u8; 16] = zlb_hdr::MAGIC_VALUE;

pub(crate) const XT_PRODUCT_LABEL: &str = "SLDPRT";

#[cfg(test)]
mod tests;
