// SPDX-License-Identifier: Apache-2.0
//! Plasticity `.plasticity` chunked binary container framing.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::container::ContainerKind;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::ContainerSummary;

use crate::loss::PlasticityLossCode;

pub(crate) const MAGIC: &[u8; 10] = b"plasticity";
pub(crate) const HEADER_LEN: usize = 18;
pub(crate) const CHUNK_HEADER_LEN: usize = 8;
const FIRST_CHUNK_END: usize = HEADER_LEN + CHUNK_HEADER_LEN;
const FIRST_TAG_START: usize = HEADER_LEN + 4;
const FIRST_TAG_END: usize = HEADER_LEN + 8;
pub(crate) const KNOWN_CONTAINER_VERSION: u32 = 1;

pub(crate) const TAG_JSON: &[u8; 4] = b"JSON";
pub(crate) const TAG_BIN: &[u8; 4] = b"BIN\0";
pub(crate) const TAG_THMB: &[u8; 4] = b"THMB";

use cadmpeg_ir::assets::PNG_MAGIC;
const PNG_IHDR_MIN_LEN: usize = 24;
// resource-cap: MAX_CHUNKS = 1
const MAX_CHUNKS: usize = 1024;

/// Header metadata extracted from the 18-byte file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlasticityHeader {
    pub(crate) version: u32,
    pub(crate) declared_size: u32,
}

/// One framed chunk slice within the container.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChunkRef {
    pub(crate) tag: [u8; 4],
    pub(crate) payload_offset: usize,
    pub(crate) payload_len: usize,
}

/// Parsed PNG thumbnail summary extracted from a `THMB` chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThumbnailInfo {
    pub(crate) byte_len: usize,
    pub(crate) is_png: bool,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
}

/// Opened Plasticity container chunks and structural diagnostics.
#[derive(Debug, Clone)]
pub(crate) struct OpenedContainer {
    pub(crate) header: PlasticityHeader,
    pub(crate) json: Option<ChunkRef>,
    pub(crate) bin: Option<ChunkRef>,
    pub(crate) thmb: Option<ChunkRef>,
    pub(crate) chunks: Vec<ChunkRef>,
    pub(crate) unknown_tags: Vec<String>,
    pub(crate) losses: Vec<LossNote>,
}

/// Detects Plasticity container prefixes without decoding payloads.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    if bytes.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Confidence::No;
    }
    if bytes.len() < HEADER_LEN {
        return Confidence::Medium;
    }
    let (Some(version), Some(declared_size)) =
        (View::u32_le_at(bytes, 10), View::u32_le_at(bytes, 14))
    else {
        return Confidence::Medium;
    };
    let Ok(header_len_u32) = u32::try_from(HEADER_LEN) else {
        return Confidence::No;
    };
    if declared_size < header_len_u32 {
        return Confidence::No;
    }
    if version != KNOWN_CONTAINER_VERSION {
        return Confidence::Medium;
    }
    if let Some(first_tag) = bytes.get(FIRST_TAG_START..FIRST_TAG_END) {
        if first_tag == TAG_JSON {
            return Confidence::High;
        }
        if first_tag.iter().all(|b| b.is_ascii_graphic() || *b == 0) {
            return Confidence::Medium;
        }
        return Confidence::No;
    }
    Confidence::High
}

/// Parses the container header and chunk directory without copying payloads.
pub(crate) fn open(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<OpenedContainer, CodecError> {
    let bytes = root.window();
    if bytes.len() < HEADER_LEN || bytes.get(..MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err(CodecError::WrongFormat(
            "input does not start with the plasticity container header".to_owned(),
        ));
    }
    let (Some(version), Some(declared_size)) =
        (View::u32_le_at(bytes, 10), View::u32_le_at(bytes, 14))
    else {
        return Err(CodecError::WrongFormat(
            "input does not contain a complete plasticity container header".to_owned(),
        ));
    };
    let header = PlasticityHeader {
        version,
        declared_size,
    };
    let mut losses = Vec::new();
    let declared_matches = usize::try_from(declared_size).is_ok_and(|sz| sz == bytes.len());
    if !declared_matches {
        losses.push(PlasticityLossCode::ContainerNoncanonical.note(format!(
            "declared file size ({declared_size} bytes) differs from input length ({} bytes)",
            bytes.len()
        )));
    }

    let mut json = None;
    let mut bin = None;
    let mut thmb = None;
    let mut chunks = Vec::new();
    let mut unknown_tags = Vec::new();
    let mut offset = HEADER_LEN;

    while offset < bytes.len() {
        if chunks.len() >= MAX_CHUNKS {
            losses.push(PlasticityLossCode::BodyScanCapped.note(format!(
                "container chunk scan stopped at {MAX_CHUNKS} chunks"
            )));
            break;
        }
        let Some(chunk_bytes_left) = bytes.get(offset..) else {
            break;
        };
        let Some((hdr, after_hdr)) = chunk_bytes_left.split_at_checked(CHUNK_HEADER_LEN) else {
            losses.push(PlasticityLossCode::ContainerNoncanonical.note(format!(
                "trailing {} byte(s) after last complete chunk at offset {offset}",
                chunk_bytes_left.len()
            )));
            break;
        };
        let Some(chunk_hdr_end) = offset.checked_add(CHUNK_HEADER_LEN) else {
            losses.push(
                PlasticityLossCode::ContainerNoncanonical
                    .note("chunk header offset overflowed usize"),
            );
            break;
        };
        let Some(payload_len_u32) = View::u32_le_at(hdr, 0) else {
            losses.push(
                PlasticityLossCode::ContainerNoncanonical
                    .note(format!("truncated chunk length at offset {offset}")),
            );
            break;
        };
        let Some(tag_slice) = hdr.get(4..8) else {
            losses.push(
                PlasticityLossCode::ContainerNoncanonical
                    .note(format!("truncated chunk tag at offset {offset}")),
            );
            break;
        };
        let Ok(tag) = <[u8; 4]>::try_from(tag_slice) else {
            break;
        };
        let Ok(payload_len) = usize::try_from(payload_len_u32) else {
            losses.push(PlasticityLossCode::ContainerNoncanonical.note(format!(
                "chunk length {payload_len_u32} at offset {offset} does not fit usize"
            )));
            break;
        };
        let Some(payload_end) = chunk_hdr_end.checked_add(payload_len) else {
            losses.push(PlasticityLossCode::ContainerNoncanonical.note(format!(
                "chunk length {payload_len_u32} at offset {offset} overflows usize"
            )));
            break;
        };
        if payload_len > after_hdr.len() {
            losses.push(PlasticityLossCode::ContainerNoncanonical.note(format!(
                "chunk '{}' at offset {offset} declares {payload_len_u32} bytes, exceeding remaining {} byte(s)",
                display_tag(tag),
                after_hdr.len()
            )));
            break;
        }
        ctx.charge_entities(1, "scan Plasticity container chunk")?;
        let chunk = ChunkRef {
            tag,
            payload_offset: chunk_hdr_end,
            payload_len,
        };
        match &tag {
            TAG_JSON => {
                if json.is_none() {
                    json = Some(chunk);
                } else {
                    losses.push(
                        PlasticityLossCode::ContainerNoncanonical
                            .note(format!("duplicate JSON chunk at offset {offset} ignored")),
                    );
                }
            }
            TAG_BIN => {
                if bin.is_none() {
                    bin = Some(chunk);
                } else {
                    losses.push(
                        PlasticityLossCode::ContainerNoncanonical
                            .note(format!("duplicate BIN chunk at offset {offset} ignored")),
                    );
                }
            }
            TAG_THMB => {
                if thmb.is_none() {
                    thmb = Some(chunk);
                } else {
                    losses.push(
                        PlasticityLossCode::ContainerNoncanonical
                            .note(format!("duplicate THMB chunk at offset {offset} ignored")),
                    );
                }
            }
            _ => {
                let tag_name = display_tag(tag);
                if !unknown_tags.contains(&tag_name) {
                    unknown_tags.push(tag_name);
                }
            }
        }
        chunks.push(chunk);
        offset = payload_end;
    }

    if !unknown_tags.is_empty() {
        losses.push(PlasticityLossCode::ContainerUnknownChunk.note(format!(
            "container holds unrecognized chunk tag(s): {}",
            unknown_tags.join(", ")
        )));
    }

    Ok(OpenedContainer {
        header,
        json,
        bin,
        thmb,
        chunks,
        unknown_tags,
        losses,
    })
}

pub(crate) fn chunk_bytes(root: View<'_>, chunk: ChunkRef) -> Option<&[u8]> {
    let end = chunk.payload_offset.checked_add(chunk.payload_len)?;
    root.window().get(chunk.payload_offset..end)
}

pub(crate) fn inspect_thumbnail(bytes: &[u8]) -> ThumbnailInfo {
    let is_png = bytes.starts_with(&PNG_MAGIC);
    let (width, height) = if is_png && bytes.get(12..16) == Some(b"IHDR") {
        (View::u32_be_at(bytes, 16), View::u32_be_at(bytes, 20))
    } else {
        (None, None)
    };
    ThumbnailInfo {
        byte_len: bytes.len(),
        is_png,
        width,
        height,
    }
}

pub(crate) fn display_tag(tag: [u8; 4]) -> String {
    let [t0, t1, t2, t3] = tag;
    let trimmed = tag
        .iter()
        .copied()
        .take_while(|b| *b != 0)
        .collect::<Vec<_>>();
    if trimmed.is_empty() {
        return format!("{t0:02x}{t1:02x}{t2:02x}{t3:02x}");
    }
    if trimmed.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        String::from_utf8_lossy(&trimmed).into_owned()
    } else {
        format!("{t0:02x}{t1:02x}{t2:02x}{t3:02x}")
    }
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    let entries = opened
        .chunks
        .iter()
        .map(|chunk| {
            let role = match &chunk.tag {
                TAG_JSON => ContainerRole::Metadata,
                TAG_BIN => ContainerRole::ModelData,
                TAG_THMB => ContainerRole::Image,
                _ => ContainerRole::Auxiliary,
            };
            ContainerEntry {
                name: display_tag(chunk.tag),
                role,
                storage: EntryStorage::verbatim(
                    VerbatimLabel::Stored,
                    u64_from_index(chunk.payload_len),
                ),
                attributes: BTreeMap::new(),
            }
        })
        .collect();
    let mut notes = vec![format!(
        "Plasticity container v{} ({} chunk(s))",
        opened.header.version,
        opened.chunks.len()
    )];
    if !opened.unknown_tags.is_empty() {
        notes.push(format!(
            "Unrecognized chunk tag(s): {}",
            opened.unknown_tags.join(", ")
        ));
    }
    Ok(ContainerSummary::new(
        cadmpeg_ir::codec_id!("plasticity"),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}
