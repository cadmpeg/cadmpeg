// SPDX-License-Identifier: Apache-2.0
//! CATIA V4 80-byte-framed `.model` header detection, chunk framing, control
//! block decoding, and bounded element inventory parsing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, ArenaClass, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, CatiaV4Kind};
use crate::ebcdic;
use crate::loss::CatiaV4LossCode;

/// Fixed logical record size in bytes (IBM card-image framing).
pub(crate) const RECORD_LEN: usize = 80;
/// Offset of Record 1 containing the 8-byte ASCII signature.
pub(crate) const MAGIC_OFFSET: usize = RECORD_LEN;
/// 8-byte ASCII signature in Record 1.
pub(crate) const CATIA_MAGIC: &[u8; 8] = b"CATIA   ";
const MAGIC_END: usize = MAGIC_OFFSET + CATIA_MAGIC.len();
const REC1_ZEROS_END: usize = MAGIC_OFFSET + 32;
const REC1_END: usize = RECORD_LEN * 2;
/// Offset of the first framed chunk header (immediately after Records 0, 1, 2).
pub(crate) const HEADER_LEN: usize = RECORD_LEN * 3;
/// Minimum prefix needed for reliable detection (Records 0..=3).
pub(crate) const DETECT_PREFIX_LEN: usize = RECORD_LEN * 4;
/// EBCDIC space byte used to pad chunk headers and chunk payload tails.
pub(crate) const EBCDIC_SPACE: u8 = 0x40;
/// 32-bit sentinel word appearing in terminator records at end of file.
pub(crate) const SENTINEL_WORD: u32 = 0xFFFF_FFFF;
/// 8-byte marker preceding an 8-byte ASCII element name inside a data record.
pub(crate) const ELEMENT_NAME_MARKER: [u8; 8] = [0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02];
/// Length in bytes of an element name following [`ELEMENT_NAME_MARKER`].
pub(crate) const ELEMENT_NAME_LEN: usize = 8;
const ELEMENT_NAME_END: usize = 24 + ELEMENT_NAME_LEN;
/// Minimum control-block (Chunk 0) byte length containing core word counts and summary counts.
const MIN_CONTROL_HEADER_LEN: usize = 0xA8;
/// Upper bound on Chunk 0 length accepted during header detection.
// resource-cap: MAX_DETECT_CHUNK0_LEN = 1
const MAX_DETECT_CHUNK0_LEN: u32 = 0x0100_0000;
/// Maximum number of framed chunks accepted in one `.model` container.
// resource-cap: MAX_CHUNKS = 2
const MAX_CHUNKS: usize = 64;
/// Maximum number of sequential data records scanned inside Chunk 1.
// resource-cap: MAX_ELEMENT_RECORDS = 2
const MAX_ELEMENT_RECORDS: usize = 2_000_000;
/// Maximum number of non-`*` body names retained in metadata attributes.
// resource-cap: MAX_BODY_NAMES = 2
const MAX_BODY_NAMES: usize = 256;
/// Maximum number of `DATAMARK` capability tags retained in metadata attributes.
// resource-cap: MAX_CAPABILITY_TAGS = 2
const MAX_CAPABILITY_TAGS: usize = 64;
/// Minimum work allowance for scanning a data section.
// resource-cap: MAX_SCAN_WORK = 4
pub(crate) const MAX_SCAN_WORK: usize = 256 * 1024;
/// Byte length of the optional trailing `TCX-xxxx` tag at the end of data and index chunks.
const TRAILER_TAG_LEN: usize = 8;

/// Parsed fixed 3-record file header (`0x00..0xF0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileHeader {
    pub(crate) kind: CatiaV4Kind,
    pub(crate) model_name: Option<String>,
    pub(crate) header_version: u32,
    pub(crate) model_id: Option<String>,
    pub(crate) charset_tag: Option<String>,
    pub(crate) platform_code: u32,
}

/// One framed 80-byte-aligned chunk payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChunkSpan {
    pub(crate) index: usize,
    pub(crate) header_offset: usize,
    pub(crate) payload_offset: usize,
    pub(crate) payload_len: usize,
    pub(crate) padded_len: usize,
    pub(crate) trailer_tag: Option<[u8; TRAILER_TAG_LEN]>,
}

/// Control metadata extracted from Chunk 0.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ControlHeader {
    pub(crate) declared_len: u32,
    pub(crate) data_capacity_bytes: u32,
    pub(crate) index_capacity_bytes: u32,
    pub(crate) data_words: u32,
    pub(crate) index_words: u32,
    pub(crate) scale_factor: Option<f64>,
    pub(crate) plane_count: u32,
    pub(crate) surface_count: u32,
    pub(crate) face_count: u32,
    pub(crate) volume_count: u32,
    pub(crate) sheet_width: Option<f64>,
    pub(crate) sheet_height: Option<f64>,
}

/// Metadata extracted from the `*BASIC` record inside Chunk 1.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BasicMetadata {
    pub(crate) creator_user: Option<String>,
    pub(crate) modified_timestamp: Option<String>,
    pub(crate) release: Option<String>,
}

/// Element inventory built by walking Chunk 1's `(element_id, word_len)` records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DataInventory {
    pub(crate) record_count: u64,
    pub(crate) named_element_count: u64,
    pub(crate) prefix_counts: BTreeMap<String, u64>,
    pub(crate) body_count: u64,
    pub(crate) body_names: Vec<String>,
    pub(crate) basic: BasicMetadata,
    pub(crate) capability_tags: Vec<String>,
    pub(crate) has_datamark: bool,
    pub(crate) scan_complete: bool,
    pub(crate) truncated_or_malformed: bool,
}

/// Result of opening a CATIA V4 `.model` container.
#[derive(Debug, Clone)]
pub(crate) struct OpenedModel {
    pub(crate) header: FileHeader,
    pub(crate) chunks: Vec<ChunkSpan>,
    pub(crate) control: Option<ControlHeader>,
    pub(crate) inventory: Option<DataInventory>,
    pub(crate) sentinel_count: usize,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Vec<GivenUpPart>,
}

/// Detects a CATIA V4 80-byte-framed `.model` header without throwing errors.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    if bytes.len() < DETECT_PREFIX_LEN {
        return Confidence::No;
    }
    if bytes.get(MAGIC_OFFSET..MAGIC_END) != Some(CATIA_MAGIC.as_slice()) {
        return Confidence::No;
    }
    let Some(rec1_zeros) = bytes.get(MAGIC_END..REC1_ZEROS_END) else {
        return Confidence::No;
    };
    if !rec1_zeros.iter().all(|&b| b == 0) {
        return Confidence::No;
    }
    let Some(chunk0_hdr) = bytes.get(HEADER_LEN..DETECT_PREFIX_LEN) else {
        return Confidence::No;
    };
    let Some(chunk0_len) = View::u32_be_at(chunk0_hdr, 0) else {
        return Confidence::No;
    };
    if chunk0_len == 0 || chunk0_len == SENTINEL_WORD || chunk0_len > MAX_DETECT_CHUNK0_LEN {
        return Confidence::No;
    }
    let Some(pad) = chunk0_hdr.get(4..) else {
        return Confidence::No;
    };
    if !pad.iter().all(|&b| b == EBCDIC_SPACE) {
        return Confidence::No;
    }
    Confidence::High
}

/// Opens a CATIA V4 `.model` container, validates chunk framing and word counts,
/// and optionally walks Chunk 1 for element inventory and metadata.
pub(crate) fn open(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    load_inventory: bool,
    work: &WorkBudget,
) -> Result<OpenedModel, CodecError> {
    if detect(root) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "input does not start with a recognized CATIA V4 `.model` 80-byte-framed header".into(),
        ));
    }

    let bytes = root.window();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();

    if !bytes.len().is_multiple_of(RECORD_LEN) {
        losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
            "file length {} is not a multiple of the 80-byte logical record size",
            bytes.len()
        )));
    }

    let header = parse_file_header(bytes)?;
    let (chunks, sentinel_count) = parse_chunks(bytes, &mut losses);

    let control = if let Some(chunk) = chunks.first() {
        let chunk_view = chunk
            .payload_offset
            .checked_add(chunk.payload_len)
            .and_then(|end| root.child(chunk.payload_offset, end));
        if let Some(view) = chunk_view {
            let mut chunk_losses = Vec::new();
            match ctx.run_part(|| Ok(parse_control_header(view.window(), &mut chunk_losses)))? {
                Ok(ctrl) => {
                    losses.extend(chunk_losses);
                    ctrl
                }
                Err(err) => {
                    losses.extend(chunk_losses);
                    let part = Part::new("catiav4", "chunk", view, [ArenaClass::Model])
                        .named("control-header");
                    given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ctrl) = &control {
        validate_chunk_word_counts(ctrl, &chunks, &mut losses);
    }

    let inventory = if load_inventory {
        if let Some(chunk) = chunks.get(1) {
            let chunk_view = chunk
                .payload_offset
                .checked_add(chunk.payload_len)
                .and_then(|end| root.child(chunk.payload_offset, end));
            if let Some(view) = chunk_view {
                let mut chunk_losses = Vec::new();
                match ctx
                    .run_part(|| Ok(scan_data_chunk(view.window(), work, &mut chunk_losses)))?
                {
                    Ok(inv) => {
                        losses.extend(chunk_losses);
                        Some(inv)
                    }
                    Err(err) => {
                        losses.extend(chunk_losses);
                        let part =
                            Part::new("catiav4", "chunk", view, [ArenaClass::Model]).named("data");
                        given_up.push(ctx.give_up_part(part, Cause::Unreadable, err)?);
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    Ok(OpenedModel {
        header,
        chunks,
        control,
        inventory,
        sentinel_count,
        losses,
        given_up,
    })
}

/// Builds a [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work = WorkBudget::new(MAX_SCAN_WORK.max(root.window().len()));
    let opened = open(ctx, root, true, &work)?;
    let declared = declared_entries(&opened.header);

    let mut header_attrs = BTreeMap::new();
    header_attrs.insert(
        "header_version".to_owned(),
        opened.header.header_version.to_string(),
    );
    header_attrs.insert(
        "platform_code".to_owned(),
        opened.header.platform_code.to_string(),
    );
    if let Some(name) = &opened.header.model_name {
        header_attrs.insert("model_name".to_owned(), name.clone());
    }
    if let Some(model_id) = &opened.header.model_id {
        header_attrs.insert("model_id".to_owned(), model_id.clone());
    }
    if let Some(charset) = &opened.header.charset_tag {
        header_attrs.insert("charset_tag".to_owned(), charset.clone());
    }

    let mut entries = vec![ContainerEntry {
        name: "file-header".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(HEADER_LEN)),
        attributes: header_attrs,
    }];

    for chunk in &opened.chunks {
        let (name, role) = match chunk.index {
            0 => ("control-header".to_owned(), ContainerRole::Metadata),
            1 => ("data".to_owned(), ContainerRole::ModelData),
            2 => ("index".to_owned(), ContainerRole::Document),
            idx => (format!("chunk-{idx}"), ContainerRole::Auxiliary),
        };
        let mut attrs = BTreeMap::new();
        attrs.insert("header_offset".to_owned(), chunk.header_offset.to_string());
        attrs.insert(
            "payload_offset".to_owned(),
            chunk.payload_offset.to_string(),
        );
        attrs.insert("padded_length".to_owned(), chunk.padded_len.to_string());
        if let Some(tag) = chunk
            .trailer_tag
            .as_ref()
            .and_then(|t| ascii_trimmed(t.as_slice()))
        {
            attrs.insert("trailer_tag".to_owned(), tag);
        }
        if let (0, Some(ctrl)) = (chunk.index, &opened.control) {
            attrs.insert("data_words".to_owned(), ctrl.data_words.to_string());
            attrs.insert("index_words".to_owned(), ctrl.index_words.to_string());
            attrs.insert("planes".to_owned(), ctrl.plane_count.to_string());
            attrs.insert("surfaces".to_owned(), ctrl.surface_count.to_string());
            attrs.insert("faces".to_owned(), ctrl.face_count.to_string());
            attrs.insert("volumes".to_owned(), ctrl.volume_count.to_string());
        }
        if let (1, Some(inv)) = (chunk.index, &opened.inventory) {
            attrs.insert("records".to_owned(), inv.record_count.to_string());
            attrs.insert(
                "named_elements".to_owned(),
                inv.named_element_count.to_string(),
            );
            attrs.insert("bodies".to_owned(), inv.body_count.to_string());
            if let Some(release) = &inv.basic.release {
                attrs.insert("release".to_owned(), release.clone());
            }
        }
        entries.push(ContainerEntry {
            name,
            role,
            storage: EntryStorage::verbatim(
                VerbatimLabel::Stored,
                u64_from_index(chunk.payload_len),
            ),
            attributes: attrs,
        });
    }

    let mut notes = vec![format!(
        "CATIA V4 model ({}, {} chunk(s), {} terminator record(s))",
        opened.header.kind.label(),
        opened.chunks.len(),
        opened.sentinel_count,
    )];
    if let Some(inv) = &opened.inventory {
        notes.push(format!(
            "Data stream inventory: {} record(s), {} named element(s), {} body name(s)",
            inv.record_count, inv.named_element_count, inv.body_count
        ));
    }

    Ok(ContainerSummary::new(
        dialect::layers(opened.header.kind, declared),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}

pub(crate) fn declared_entries(header: &FileHeader) -> Vec<(NonBlankString, String)> {
    let mut declared = vec![(
        cadmpeg_core::nonblank_const!("framing"),
        header.kind.label().to_owned(),
    )];
    if let Some(charset) = &header.charset_tag {
        declared.push((
            cadmpeg_core::nonblank_const!("charset_tag"),
            charset.clone(),
        ));
    }
    declared.push((
        cadmpeg_core::nonblank_const!("header_version"),
        header.header_version.to_string(),
    ));
    declared
}

fn parse_file_header(bytes: &[u8]) -> Result<FileHeader, CodecError> {
    let rec0 = bytes
        .get(0..RECORD_LEN)
        .ok_or_else(|| CodecError::Malformed("CATIA V4 header Record 0 truncated".into()))?;
    let rec1 = bytes
        .get(RECORD_LEN..REC1_END)
        .ok_or_else(|| CodecError::Malformed("CATIA V4 header Record 1 truncated".into()))?;
    let rec2 = bytes
        .get(REC1_END..HEADER_LEN)
        .ok_or_else(|| CodecError::Malformed("CATIA V4 header Record 2 truncated".into()))?;

    let model_name = ebcdic::decode_cp037_trimmed(rec0);
    let header_version = View::u32_be_at(rec1, 0x20).unwrap_or(0);
    let model_id = rec2.get(0..40).and_then(ebcdic::decode_cp037_trimmed);
    let charset_tag = rec2.get(48..52).and_then(ebcdic::decode_cp037_trimmed);
    let platform_code = View::u32_be_at(rec2, 52).unwrap_or(0);

    Ok(FileHeader {
        kind: CatiaV4Kind::Model,
        model_name,
        header_version,
        model_id,
        charset_tag,
        platform_code,
    })
}

fn parse_chunks(bytes: &[u8], losses: &mut Vec<LossNote>) -> (Vec<ChunkSpan>, usize) {
    let mut chunks = Vec::new();
    let mut sentinel_count = 0usize;
    let mut pos = HEADER_LEN;

    while let Some(payload_offset) = pos.checked_add(RECORD_LEN) {
        let Some(hdr) = bytes.get(pos..payload_offset) else {
            break;
        };
        let Some(raw_len) = View::u32_be_at(hdr, 0) else {
            break;
        };
        let pad_ok = hdr
            .get(4..)
            .is_some_and(|pad| pad.iter().all(|&b| b == EBCDIC_SPACE));
        if raw_len == SENTINEL_WORD {
            if !pad_ok {
                losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                    "terminator record at offset {pos} contains non-0x40 padding bytes"
                )));
            }
            let Some(next_sentinels) = sentinel_count.checked_add(1) else {
                losses.push(
                    CatiaV4LossCode::BodyScanCapped.note("terminator sentinel count overflow"),
                );
                break;
            };
            sentinel_count = next_sentinels;
            pos = payload_offset;
            continue;
        }
        if sentinel_count > 0 {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "unexpected data record after terminator sentinel at offset {pos}"
            )));
            break;
        }
        if !pad_ok {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "chunk header at offset {pos} contains non-0x40 padding bytes"
            )));
        }
        if chunks.len() >= MAX_CHUNKS {
            losses.push(CatiaV4LossCode::BodyScanCapped.note(format!(
                "container exceeds the {MAX_CHUNKS}-chunk inspection limit"
            )));
            break;
        }
        let payload_len = index_from_u32(raw_len);
        let Some(payload_end) = payload_offset.checked_add(payload_len) else {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "chunk length {raw_len} at offset {pos} overflows file offset"
            )));
            break;
        };
        if payload_end > bytes.len() {
            let remaining = bytes.get(payload_offset..).map_or(0, <[u8]>::len);
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "chunk {} at offset {pos} declares {payload_len} bytes but only {remaining} bytes remain",
                chunks.len(),
            )));
            break;
        }
        let Some(rem) = payload_len.checked_rem(RECORD_LEN) else {
            break;
        };
        let padded_len = if rem == 0 {
            payload_len
        } else {
            match RECORD_LEN
                .checked_sub(rem)
                .and_then(|pad| payload_len.checked_add(pad))
            {
                Some(v) => v,
                None => {
                    losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                        "chunk {} padded length overflows at offset {pos}",
                        chunks.len()
                    )));
                    break;
                }
            }
        };
        let Some(padded_end) = payload_offset.checked_add(padded_len) else {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "chunk {} padded end overflows at offset {pos}",
                chunks.len()
            )));
            break;
        };
        if padded_end <= bytes.len() {
            if let Some(tail_pad) = bytes.get(payload_end..padded_end) {
                if !tail_pad.iter().all(|&b| b == EBCDIC_SPACE) {
                    losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                        "chunk {} trailing padding at offset {payload_end} contains non-0x40 bytes",
                        chunks.len()
                    )));
                }
            }
        } else if rem != 0 {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "chunk {} is not padded to an 80-byte record boundary",
                chunks.len()
            )));
        }
        let trailer_tag = (!chunks.is_empty())
            .then(|| {
                let tag_start = payload_end.checked_sub(TRAILER_TAG_LEN)?;
                bytes
                    .get(tag_start..payload_end)
                    .filter(|s| s.len() == TRAILER_TAG_LEN && s.starts_with(b"TCX-"))
                    .and_then(|s| <[u8; TRAILER_TAG_LEN]>::try_from(s).ok())
            })
            .flatten();

        chunks.push(ChunkSpan {
            index: chunks.len(),
            header_offset: pos,
            payload_offset,
            payload_len,
            padded_len,
            trailer_tag,
        });
        pos = padded_end;
    }

    if sentinel_count == 0 {
        losses.push(
            CatiaV4LossCode::ContainerNoncanonical
                .note("container ended without 0xFFFFFFFF terminator records"),
        );
    } else if let Some(trailing) = bytes.len().checked_sub(pos).filter(|&n| n > 0) {
        losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
            "{trailing} trailing byte(s) remain past the last complete 80-byte record"
        )));
    }

    (chunks, sentinel_count)
}

fn parse_control_header(payload: &[u8], losses: &mut Vec<LossNote>) -> Option<ControlHeader> {
    if payload.len() < MIN_CONTROL_HEADER_LEN {
        losses.push(CatiaV4LossCode::HeaderUnreadable.note(format!(
            "control header chunk is {} bytes; expected at least {MIN_CONTROL_HEADER_LEN} bytes",
            payload.len()
        )));
        return None;
    }
    let declared_len = View::u32_be_at(payload, 0x00)?;
    if usize::try_from(declared_len).ok() != Some(payload.len()) {
        losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
            "control header internal length ({declared_len}) does not match chunk length ({})",
            payload.len()
        )));
    }
    let data_capacity_bytes = View::u32_be_at(payload, 0x0C)?;
    let index_capacity_bytes = View::u32_be_at(payload, 0x10)?;
    let data_words = View::u32_be_at(payload, 0x28)?;
    let index_words = View::u32_be_at(payload, 0x2C)?;
    let scale_factor = View::f64_be_at(payload, 0x50).filter(|v| v.is_finite());
    let plane_count = View::u32_be_at(payload, 0x98)?;
    let surface_count = View::u32_be_at(payload, 0x9C)?;
    let face_count = View::u32_be_at(payload, 0xA0)?;
    let volume_count = View::u32_be_at(payload, 0xA4)?;
    let sheet_width = View::f64_be_at(payload, 0x4C8).filter(|v| v.is_finite());
    let sheet_height = View::f64_be_at(payload, 0x4D0).filter(|v| v.is_finite());

    Some(ControlHeader {
        declared_len,
        data_capacity_bytes,
        index_capacity_bytes,
        data_words,
        index_words,
        scale_factor,
        plane_count,
        surface_count,
        face_count,
        volume_count,
        sheet_width,
        sheet_height,
    })
}

fn validate_chunk_word_counts(
    ctrl: &ControlHeader,
    chunks: &[ChunkSpan],
    losses: &mut Vec<LossNote>,
) {
    if let Some(data_chunk) = chunks.get(1) {
        let Some(expected_bytes) = u64::from(ctrl.data_words).checked_mul(8) else {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "control header data word count {} overflows byte length",
                ctrl.data_words
            )));
            return;
        };
        let actual_bytes = u64_from_index(data_chunk.payload_len);
        if expected_bytes != actual_bytes {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "control header declares {expected_bytes} data bytes ({} 8-byte words) but data chunk holds {actual_bytes} bytes",
                ctrl.data_words
            )));
        }
    }
    if let Some(index_chunk) = chunks.get(2) {
        let Some(expected_bytes) = u64::from(ctrl.index_words).checked_mul(8) else {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "control header index word count {} overflows byte length",
                ctrl.index_words
            )));
            return;
        };
        let actual_bytes = u64_from_index(index_chunk.payload_len);
        if expected_bytes != actual_bytes {
            losses.push(CatiaV4LossCode::ContainerNoncanonical.note(format!(
                "control header declares {expected_bytes} index bytes ({} 8-byte words) but index chunk holds {actual_bytes} bytes",
                ctrl.index_words
            )));
        }
    }
}

fn scan_data_chunk(payload: &[u8], work: &WorkBudget, losses: &mut Vec<LossNote>) -> DataInventory {
    let mut inv = DataInventory::default();
    let end = match payload.len().checked_sub(TRAILER_TAG_LEN) {
        Some(tag_start)
            if payload
                .get(tag_start..)
                .is_some_and(|s| s.starts_with(b"TCX-")) =>
        {
            tag_start
        }
        _ => payload.len(),
    };

    let mut pos = 0usize;
    while pos < end {
        if inv.record_count >= u64_from_index(MAX_ELEMENT_RECORDS) || !work.charge() {
            losses.push(CatiaV4LossCode::BodyScanCapped.note(format!(
                "data record scan stopped after {} record(s) at offset {pos}",
                inv.record_count
            )));
            return inv;
        }
        let Some(word_len_u32) = pos
            .checked_add(4)
            .and_then(|off| View::u32_be_at(payload, off))
        else {
            inv.truncated_or_malformed = true;
            losses.push(CatiaV4LossCode::HeaderUnreadable.note(format!(
                "truncated data record header at offset {pos} of {end} bytes"
            )));
            return inv;
        };
        let word_len = index_from_u32(word_len_u32);
        let Some(record_bytes) = word_len.checked_mul(8) else {
            inv.truncated_or_malformed = true;
            losses.push(
                CatiaV4LossCode::HeaderUnreadable
                    .note(format!("data record byte length overflow at offset {pos}")),
            );
            return inv;
        };
        let Some(record_end) = pos.checked_add(record_bytes) else {
            inv.truncated_or_malformed = true;
            losses.push(
                CatiaV4LossCode::HeaderUnreadable
                    .note(format!("data record offset overflow at offset {pos}")),
            );
            return inv;
        };
        if word_len == 0 || record_end > end {
            inv.truncated_or_malformed = true;
            losses.push(CatiaV4LossCode::HeaderUnreadable.note(format!(
                "invalid data record length {word_len} word(s) at offset {pos} (section end {end})"
            )));
            return inv;
        }
        let Some(record) = payload.get(pos..record_end) else {
            inv.truncated_or_malformed = true;
            return inv;
        };
        let Some(next_record_count) = inv.record_count.checked_add(1) else {
            inv.truncated_or_malformed = true;
            return inv;
        };
        inv.record_count = next_record_count;

        if let Some(raw_name) = record
            .get(16..24)
            .filter(|m| *m == ELEMENT_NAME_MARKER.as_slice())
            .and_then(|_| record.get(24..ELEMENT_NAME_END))
        {
            if let Some(name) = ascii_trimmed(raw_name) {
                let Some(next_named) = inv.named_element_count.checked_add(1) else {
                    inv.truncated_or_malformed = true;
                    return inv;
                };
                inv.named_element_count = next_named;
                if let Some(rest) = name.strip_prefix('*') {
                    let prefix: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphabetic() || *c == '_')
                        .collect();
                    if !prefix.is_empty() {
                        let count = inv.prefix_counts.entry(prefix).or_insert(0);
                        let Some(next_prefix) = count.checked_add(1) else {
                            inv.truncated_or_malformed = true;
                            return inv;
                        };
                        *count = next_prefix;
                    }
                    if name == "*BASIC" {
                        parse_basic_record(record, &mut inv.basic);
                    }
                } else {
                    let Some(next_body) = inv.body_count.checked_add(1) else {
                        inv.truncated_or_malformed = true;
                        return inv;
                    };
                    inv.body_count = next_body;
                    if inv.body_names.len() < MAX_BODY_NAMES {
                        inv.body_names.push(name);
                    }
                }
            }
        }

        if record.len() >= 24 && record.get(16..24) == Some(b"DATAMARK".as_slice()) {
            inv.has_datamark = true;
            extract_capability_tags(record, &mut inv.capability_tags);
        }

        pos = record_end;
    }

    inv.scan_complete = true;
    inv
}

fn parse_basic_record(record: &[u8], out: &mut BasicMetadata) {
    let Some(marker_pos) = find_subsequence(record, b"CATIA SOLUTIONS V4") else {
        return;
    };
    if let Some(release_slice) = marker_pos
        .checked_add(48)
        .and_then(|end| record.get(marker_pos..end))
    {
        if out.release.is_none() {
            out.release = ascii_trimmed(release_slice);
        }
    }
    if let (Some(user_start), Some(ts_start)) =
        (marker_pos.checked_sub(24), marker_pos.checked_sub(14))
    {
        if let Some(user_slice) = record.get(user_start..ts_start) {
            if out.creator_user.is_none() {
                out.creator_user = ascii_trimmed(user_slice);
            }
        }
        if let Some(ts_slice) = record.get(ts_start..marker_pos) {
            if out.modified_timestamp.is_none() {
                out.modified_timestamp = ascii_trimmed(ts_slice);
            }
        }
    }
}

fn extract_capability_tags(record: &[u8], out: &mut Vec<String>) {
    let mut i = 0usize;
    while let Some(tag_end) = i.checked_add(4).filter(|&end| end <= record.len()) {
        if out.len() >= MAX_CAPABILITY_TAGS {
            break;
        }
        if record.get(i..tag_end) == Some(b"CAT_".as_slice()) {
            let mut end = i;
            while let Some(&b) = record.get(end) {
                if b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' {
                    let Some(next) = end.checked_add(1) else {
                        break;
                    };
                    end = next;
                } else {
                    break;
                }
            }
            if let Some(tag_bytes) = record.get(i..end) {
                if let Ok(tag) = std::str::from_utf8(tag_bytes) {
                    if !out.iter().any(|existing| existing == tag) {
                        out.push(tag.to_owned());
                    }
                }
            }
            i = end;
        } else {
            let Some(next) = i.checked_add(1) else {
                break;
            };
            i = next;
        }
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub(crate) fn ascii_trimmed(raw: &[u8]) -> Option<String> {
    let mut out = Vec::new();
    if out.try_reserve_exact(raw.len()).is_err() {
        return None;
    }
    for &b in raw {
        if b == 0 {
            break;
        }
        if (0x20..=0x7E).contains(&b) {
            out.push(b);
        } else {
            return None;
        }
    }
    while out.last() == Some(&b' ') {
        out.pop();
    }
    if out.is_empty() {
        None
    } else {
        String::from_utf8(out).ok()
    }
}
