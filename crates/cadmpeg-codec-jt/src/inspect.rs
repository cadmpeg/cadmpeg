// SPDX-License-Identifier: Apache-2.0
//! Container inspection for standalone Siemens JT files.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{
    CompressionMethod, ContainerEntry, EntryStorage, VerbatimLabel, VerbatimSize,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::{ContainerKind, ContainerSummary};
use cadmpeg_jt::container::{
    format_guid_hex, parse_file_header, parse_segment_header, parse_toc, JtCompressionAlgorithm,
    JtCompressionEnvelope, JtSegmentType, COMPRESSION_ENVELOPE_LEN, SEGMENT_HEADER_LEN,
};

use crate::dialect::classify;
use crate::loss::JtLossCode;

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let bytes = root.window();
    let Some(header) = parse_file_header(bytes) else {
        return Err(CodecError::WrongFormat("not a Siemens JT file".to_owned()));
    };
    let dialect = classify(&header.version);
    let mut entries = Vec::new();
    let mut losses = Vec::new();
    let version_trimmed = header.version.as_str().trim();
    let toc = match ctx.run_part(|| parse_toc(ctx, bytes, &header))? {
        Ok(Some(toc)) => Some(toc),
        Ok(None) => {
            losses.push(
                Cause::Unreadable
                    .note("JT file header has a missing or out-of-bounds table of contents."),
            );
            None
        }
        Err(error) => {
            losses.push(
                Cause::Unreadable
                    .of(&error)
                    .note(format!("JT table of contents could not be read: {error}.")),
            );
            None
        }
    };
    let mut duplicate_count = 0usize;

    if let Some(toc) = toc {
        let mut seen_segments = BTreeSet::new();
        for toc_entry in &toc.entries {
            let dedup_key = (
                toc_entry.segment_id,
                toc_entry.segment_offset,
                toc_entry.segment_byte_len,
            );
            if !seen_segments.insert(dedup_key) {
                duplicate_count = duplicate_count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("JT duplicate TOC entry count overflow")
                })?;
                continue;
            }
            let framed = ctx.run_part(|| {
                let seg_start = usize::try_from(toc_entry.segment_offset).map_err(|_| {
                    CodecError::malformed("JT segment offset exceeds address space")
                })?;
                let seg_len = cadmpeg_core::decode::index_from_u32(toc_entry.segment_byte_len);
                let seg_end = seg_start
                    .checked_add(seg_len)
                    .ok_or_else(|| CodecError::malformed("JT segment span overflows"))?;
                let seg_bytes = bytes
                    .get(seg_start..seg_end)
                    .ok_or_else(|| CodecError::malformed("JT segment extends past end of file"))?;
                let seg_hdr = parse_segment_header(seg_bytes, header.byte_order)
                    .ok_or_else(|| CodecError::malformed("JT segment header is truncated"))?;
                let payload = seg_bytes
                    .get(SEGMENT_HEADER_LEN..)
                    .ok_or_else(|| CodecError::malformed("JT segment header is truncated"))?;
                Ok((seg_hdr, payload))
            })?;
            let (seg_hdr, payload) = match framed {
                Ok(values) => values,
                Err(error) => {
                    losses.push(Cause::Unreadable.of(&error).note(format!(
                        "Segment {} ({}) could not be framed: {error}.",
                        toc_entry.ordinal,
                        format_guid_hex(&toc_entry.segment_id)
                    )));
                    continue;
                }
            };
            let toc_type = toc_entry.segment_type(header.byte_order);
            if seg_hdr.segment_id != toc_entry.segment_id
                || seg_hdr.segment_type != toc_type
                || seg_hdr.segment_byte_len != toc_entry.segment_byte_len
            {
                losses.push(JtLossCode::ContainerSegmentHeaderMismatch.note(format!(
                    "TOC entry {} disagreed with the 24-byte header of segment {} at offset {}.",
                    toc_entry.ordinal,
                    format_guid_hex(&toc_entry.segment_id),
                    toc_entry.segment_offset
                )));
            }

            let seg_type = JtSegmentType::from_raw(seg_hdr.segment_type);
            let guid_hex = format_guid_hex(&seg_hdr.segment_id);
            let name = format!(
                "segment/{:03}-{}-{}",
                toc_entry.ordinal,
                seg_type.slug(),
                guid_hex
            );

            let mut attributes = BTreeMap::new();
            attributes.insert("segment_id".to_owned(), guid_hex);
            attributes.insert("segment_type".to_owned(), seg_hdr.segment_type.to_string());
            attributes.insert("segment_type_name".to_owned(), seg_type.slug().to_owned());
            attributes.insert("offset".to_owned(), toc_entry.segment_offset.to_string());
            if seg_hdr.segment_id == header.lsg_segment_id {
                attributes.insert("root_lsg".to_owned(), "true".to_owned());
            }

            let storage = if seg_type.supports_envelope_compression() {
                match JtCompressionEnvelope::parse_payload(payload, header.byte_order) {
                    Ok(Some(env)) => match env.algorithm {
                        JtCompressionAlgorithm::Zlib => {
                            attributes.insert("compression".to_owned(), "zlib".to_owned());
                            EntryStorage::Compressed {
                                method: CompressionMethod::Zlib,
                                stored: Some(u64::from(env.compressed_byte_len)),
                                expanded: None,
                            }
                        }
                        JtCompressionAlgorithm::Lzma => {
                            attributes.insert("compression".to_owned(), "lzma".to_owned());
                            EntryStorage::Verbatim {
                                label: VerbatimLabel::Stored,
                                size: VerbatimSize::Exact(u64::from(env.compressed_byte_len)),
                            }
                        }
                        JtCompressionAlgorithm::None => {
                            attributes.insert("compression".to_owned(), "none".to_owned());
                            EntryStorage::Verbatim {
                                label: VerbatimLabel::Stored,
                                size: VerbatimSize::Exact(cadmpeg_core::decode::u64_from_index(
                                    payload
                                        .get(COMPRESSION_ENVELOPE_LEN..)
                                        .map_or(0, <[u8]>::len),
                                )),
                            }
                        }
                    },
                    Ok(None) => {
                        attributes.insert("compression".to_owned(), "none".to_owned());
                        EntryStorage::Verbatim {
                            label: VerbatimLabel::Stored,
                            size: VerbatimSize::Exact(cadmpeg_core::decode::u64_from_index(
                                payload.len(),
                            )),
                        }
                    }
                    Err(reason) => {
                        attributes.insert("compression".to_owned(), "invalid".to_owned());
                        losses.push(
                            JtLossCode::ContainerSegmentCompressionUnsupported.note(format!(
                                "Segment {} ({}) has an unsupported or invalid compression envelope: {reason}.",
                                toc_entry.ordinal,
                                seg_type.slug()
                            )),
                        );
                        EntryStorage::Verbatim {
                            label: VerbatimLabel::Stored,
                            size: VerbatimSize::Exact(cadmpeg_core::decode::u64_from_index(
                                payload.len(),
                            )),
                        }
                    }
                }
            } else {
                attributes.insert("compression".to_owned(), "none".to_owned());
                EntryStorage::Verbatim {
                    label: VerbatimLabel::Stored,
                    size: VerbatimSize::Exact(cadmpeg_core::decode::u64_from_index(payload.len())),
                }
            };

            entries.push(ContainerEntry {
                name,
                role: seg_type.container_role(),
                storage,
                attributes,
            });
        }
    }

    if duplicate_count > 0 {
        losses.push(JtLossCode::ContainerDuplicateTocEntry.note(format!(
            "Skipped {duplicate_count} duplicate table-of-contents entries addressing already-indexed JT segments."
        )));
    }

    let mut notes = vec![
        format!(
            "JT {}.{} ({version_trimmed})",
            header.version.major(),
            header.version.minor()
        ),
        format!("byte order: {}", header.byte_order.label()),
        format!(
            "TOC at offset {} ({} segments)",
            header.toc_offset,
            entries.len()
        ),
        format!("LSG segment: {}", format_guid_hex(&header.lsg_segment_id)),
    ];
    if duplicate_count > 0 {
        notes.push(format!("{duplicate_count} duplicate TOC entries omitted"));
    }

    Ok(ContainerSummary::new(
        DialectLayers::of(dialect),
        ContainerKind::Binary,
        entries,
        losses,
        notes,
    ))
}
