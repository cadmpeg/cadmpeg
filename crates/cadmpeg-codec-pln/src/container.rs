// SPDX-License-Identifier: Apache-2.0
//! Graphisoft `ArchiCAD` `.pln` / `.pla` header detection, `ROF FDB ` block
//! container traversal, and container summary.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use cadmpeg_core::bytes::take_at;
use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{
    index_from_u32, index_from_u64, u64_from_index, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, PlnGeneration};
use crate::loss::PlnLossCode;
use crate::metadata::{
    self, PayloadStats, KIND_EMBEDDED_PNG, KIND_PREVIEW_CACHE, MAX_QLZ_CHUNK_BYTES,
};
use crate::quicklz;

/// Magic bytes at offset `0x00` of modern `ArchiCAD` 17+ `.pln`/`.pla` files
/// (PRONOM `fmt/1913`).
pub(crate) const ROF_FDB_MAGIC: &[u8; 8] = b"ROF FDB ";

/// Fixed byte length of the `ROF FDB ` file header before the first block.
pub(crate) const ROF_FDB_HEADER_LEN: usize = 0x20;

/// Two-byte ASCII tag opening every `BL` block.
pub(crate) const BL_TAG: &[u8; 2] = b"BL";

/// 16-byte UUID header opening every compressed `ZBLK` super-block.
pub(crate) const ZBLK_MARKER: [u8; 16] = [
    0x79, 0xA8, 0xA9, 0x96, 0x45, 0xB4, 0x4A, 0xF3, 0x98, 0x38, 0x33, 0xC3, 0x3A, 0x06, 0x1B, 0x06,
];

/// Block kind for the root database header block (`0x20`).
pub(crate) const KIND_ROOT: u16 = 0xFDE8;
/// Block kind for the primary directory block.
pub(crate) const KIND_DIR_PRIMARY: u16 = 0xFDE9;
/// Block kind for compressed-cluster descriptors.
pub(crate) const KIND_CLUSTER_DESC: u16 = 0xFDEA;
/// Block kind for the secondary index block.
pub(crate) const KIND_INDEX_SECONDARY: u16 = 0xFDEB;
/// Block kind for auxiliary directory entries.
pub(crate) const KIND_AUX_DIR: u16 = 0xFFDC;

/// Legacy `ArchiCAD` 6–9 ASCII marker searched within the opening header.
const LEGACY_ARCHICAD_MARKER: &[u8] = b"ArchiCAD";
const LEGACY_MARKER_SEARCH_LIMIT: usize = 64;

/// Maximum top-level `BL` blocks or `ZBLK` super-blocks scanned per file.
// resource-cap: MAX_TOP_LEVEL_RECORDS = 2
const MAX_TOP_LEVEL_RECORDS: usize = 131_072;

/// Maximum inner `BL` blocks parsed inside decompressed `ZBLK` super-blocks.
// resource-cap: MAX_INNER_BL_BLOCKS = 2
const MAX_INNER_BL_BLOCKS: usize = 262_144;

/// Maximum `QuickLZ` chunks allowed inside a single `ZBLK` super-block.
// resource-cap: MAX_ZBLK_CHUNKS = 2
const MAX_ZBLK_CHUNKS: usize = 1_024;

// resource-cap: MAX_ZBLK_EXPANDED_LIMIT = 1
const MAX_ZBLK_EXPANDED_LIMIT: usize = MAX_QLZ_CHUNK_BYTES * 8;

/// Maximum total decompressed bytes expanded across all `ZBLK` super-blocks.
// resource-cap: MAX_TOTAL_EXPANDED_BYTES = 1
const MAX_TOTAL_EXPANDED_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum number of `ContainerEntry` rows emitted in [`ContainerSummary`].
// resource-cap: MAX_SUMMARY_ENTRIES = 2
const MAX_SUMMARY_ENTRIES: usize = 1_024;

/// Base work allowance for traversing `ROF FDB ` containers.
// resource-cap: MAX_CONTAINER_WORK = 4
pub(crate) const MAX_CONTAINER_WORK: usize = 256 * 1024;

/// Parsed `ROF FDB ` 32-byte file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RofFdbHeader {
    pub(crate) block_align: u16,
    pub(crate) format_version: u16,
    pub(crate) reserved: u16,
    pub(crate) flags: [u8; 2],
}

/// Parsed root `BL` (`0xFDE8`) header metadata when present at offset `0x20`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RootBlockInfo {
    pub(crate) block_guid: [u8; 16],
    pub(crate) schema_or_build: Option<u32>,
    pub(crate) secondary_guid: Option<[u8; 16]>,
}

/// Summary of a single compressed `ZBLK` super-block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ZblkRecord {
    pub(crate) offset: u64,
    pub(crate) physical_len: usize,
    pub(crate) declared_uncompressed_len: u64,
    pub(crate) chunk_count: u64,
    pub(crate) pad_len: u16,
    pub(crate) pad_canonical: bool,
    pub(crate) inner_bl_count: usize,
    pub(crate) expanded_ok: bool,
}

/// Result of opening and scanning a `.pln` / `.pla` container.
#[derive(Debug, Clone)]
pub(crate) struct OpenedContainer {
    pub(crate) generation: PlnGeneration,
    pub(crate) file_len: u64,
    pub(crate) header: Option<RofFdbHeader>,
    pub(crate) root_block: Option<RootBlockInfo>,
    pub(crate) legacy_endian_tag: Option<[u8; 2]>,
    pub(crate) top_level_bl_count: usize,
    pub(crate) inner_bl_count: usize,
    pub(crate) inner_qlz_count: usize,
    pub(crate) inner_qlz_ok_count: usize,
    pub(crate) zblk_records: Vec<ZblkRecord>,
    pub(crate) kind_counts: BTreeMap<u16, usize>,
    pub(crate) total_expanded_bytes: u64,
    pub(crate) trailing_bytes: u64,
    pub(crate) noncanonical_count: usize,
    pub(crate) scan_capped: bool,
    pub(crate) embedded_png_count: usize,
    pub(crate) embedded_png_dimensions: Option<(u32, u32)>,
    pub(crate) embedded_png_bytes: usize,
    pub(crate) preview_jpeg_count: usize,
    pub(crate) preview_jpeg_bytes: u64,
    pub(crate) losses: Vec<LossNote>,
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    View::u16_le_at(bytes, off)
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    View::u32_le_at(bytes, off)
}

fn read_u64_le(bytes: &[u8], off: usize) -> Option<u64> {
    View::u64_le_at(bytes, off)
}

/// Parses the 32-byte `ROF FDB ` file header.
fn parse_rof_fdb_header(bytes: &[u8]) -> Option<RofFdbHeader> {
    let hdr = bytes.get(..ROF_FDB_HEADER_LEN)?;
    if hdr.get(..8)? != ROF_FDB_MAGIC {
        return None;
    }
    let block_align = read_u16_le(hdr, 0x08)?;
    let format_version = read_u16_le(hdr, 0x0A)?;
    let reserved = read_u16_le(hdr, 0x0C)?;
    let flags = [*hdr.get(0x0E)?, *hdr.get(0x0F)?];
    if block_align == 0 || !block_align.is_power_of_two() || block_align > 4096 {
        return None;
    }
    Some(RofFdbHeader {
        block_align,
        format_version,
        reserved,
        flags,
    })
}

fn detect_legacy_archicad(bytes: &[u8]) -> Option<[u8; 2]> {
    let tag: [u8; 2] = [(*bytes.first()?), (*bytes.get(1)?)];
    if !matches!(&tag, b"MM" | b"mm" | b"WW") {
        return None;
    }
    let search_end = bytes.len().min(LEGACY_MARKER_SEARCH_LIMIT);
    let hay = bytes.get(2..search_end)?;
    if hay
        .windows(LEGACY_ARCHICAD_MARKER.len())
        .any(|w| w == LEGACY_ARCHICAD_MARKER)
    {
        Some(tag)
    } else {
        None
    }
}

fn first_record_looks_valid(bytes: &[u8], block_align: u16) -> bool {
    let align = usize::from(block_align);
    let Some(rest) = bytes.get(ROF_FDB_HEADER_LEN..) else {
        return false;
    };
    if rest.len() >= 16 && rest.starts_with(BL_TAG) {
        if let Some(npara) = read_u32_le(rest, 2) {
            return npara > 0
                && index_from_u32(npara)
                    .checked_mul(align)
                    .is_some_and(|sz| sz >= 16 && sz <= rest.len());
        }
    }
    rest.len() >= 36 && rest.starts_with(&ZBLK_MARKER)
}

/// Detects whether `prefix` is a Graphisoft `ArchiCAD` `.pln` / `.pla` file.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    if let Some(hdr) = parse_rof_fdb_header(bytes) {
        if first_record_looks_valid(bytes, hdr.block_align) {
            return Confidence::High;
        }
        // Still recognize a valid 32-byte ROF FDB header when the prefix window
        // ends before the first block finishes.
        if bytes.len() == ROF_FDB_HEADER_LEN
            || bytes
                .get(ROF_FDB_HEADER_LEN..)
                .is_some_and(|rest| rest.starts_with(BL_TAG))
        {
            return Confidence::Medium;
        }
    }
    if detect_legacy_archicad(bytes).is_some() {
        return Confidence::High;
    }
    Confidence::No
}

/// Builds a [`ContainerSummary`] for a `.pln` / `.pla` file.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work = WorkBudget::new(MAX_CONTAINER_WORK.max(root.window().len()));
    let opened = open(ctx, root, false, &work)?;
    let declared = declared_entries(&opened);
    let mut entries = Vec::new();
    let mut notes = Vec::new();
    match opened.generation {
        PlnGeneration::RofFdbV2 => {
            let mut header_attrs = BTreeMap::new();
            if let Some(hdr) = opened.header {
                header_attrs.insert("block_align".to_owned(), hdr.block_align.to_string());
                header_attrs.insert(
                    "container_version".to_owned(),
                    hdr.format_version.to_string(),
                );
            }
            entries.push(ContainerEntry {
                name: "rof-fdb/header".to_owned(),
                role: ContainerRole::Metadata,
                storage: EntryStorage::verbatim(
                    VerbatimLabel::Stored,
                    u64_from_index(ROF_FDB_HEADER_LEN),
                ),
                attributes: header_attrs,
            });
            for (kind, count) in &opened.kind_counts {
                if entries.len() >= MAX_SUMMARY_ENTRIES {
                    break;
                }
                let mut attrs = BTreeMap::new();
                attrs.insert("block_count".to_owned(), count.to_string());
                entries.push(ContainerEntry {
                    name: format!("rof-fdb/bl/0x{kind:04x}"),
                    role: role_for_kind(*kind),
                    storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(*count)),
                    attributes: attrs,
                });
            }
            for (idx, z) in opened.zblk_records.iter().enumerate() {
                if entries.len() >= MAX_SUMMARY_ENTRIES {
                    break;
                }
                let mut attrs = BTreeMap::new();
                attrs.insert("compression".to_owned(), "quicklz-l1".to_owned());
                attrs.insert(
                    "declared_uncompressed_bytes".to_owned(),
                    z.declared_uncompressed_len.to_string(),
                );
                attrs.insert("chunks".to_owned(), z.chunk_count.to_string());
                entries.push(ContainerEntry {
                    name: format!("rof-fdb/zblk/{idx}"),
                    role: ContainerRole::ModelData,
                    storage: EntryStorage::verbatim(
                        VerbatimLabel::Stored,
                        u64_from_index(z.physical_len),
                    ),
                    attributes: attrs,
                });
            }
            notes.push(format!(
                "Graphisoft ArchiCAD ROF FDB v2 ({} top-level BL block(s), {} ZBLK super-block(s))",
                opened.top_level_bl_count,
                opened.zblk_records.len(),
            ));
        }
        PlnGeneration::Legacy => {
            entries.push(ContainerEntry {
                name: "legacy/body".to_owned(),
                role: ContainerRole::ModelData,
                storage: EntryStorage::verbatim(VerbatimLabel::Stored, opened.file_len),
                attributes: BTreeMap::new(),
            });
            notes.push("Graphisoft ArchiCAD legacy container (ArchiCAD 6-9)".to_owned());
        }
    }

    Ok(ContainerSummary::new(
        dialect::layers(opened.generation, declared),
        ContainerKind::Binary,
        entries,
        opened.losses,
        notes,
    ))
}

fn role_for_kind(kind: u16) -> ContainerRole {
    match kind {
        KIND_ROOT | KIND_DIR_PRIMARY | KIND_CLUSTER_DESC | KIND_INDEX_SECONDARY | KIND_AUX_DIR => {
            ContainerRole::Metadata
        }
        KIND_EMBEDDED_PNG | KIND_PREVIEW_CACHE => ContainerRole::Preview,
        _ => ContainerRole::ModelData,
    }
}

/// Opens a `.pln` / `.pla` container and walks its block structure when
/// `ROF FDB ` framing is present.
pub(crate) fn open(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    scan_payloads: bool,
    work: &WorkBudget,
) -> Result<OpenedContainer, CodecError> {
    let bytes = root.window();
    let file_len = u64_from_index(bytes.len());

    if let Some(header) = parse_rof_fdb_header(bytes) {
        if !first_record_looks_valid(bytes, header.block_align) {
            return Err(CodecError::WrongFormat(
                "ROF FDB header is not followed by a valid BL or ZBLK record".to_owned(),
            ));
        }
        return open_rof_fdb(ctx, bytes, file_len, header, scan_payloads, work);
    }

    if let Some(tag) = detect_legacy_archicad(bytes) {
        return Ok(OpenedContainer {
            generation: PlnGeneration::Legacy,
            file_len,
            header: None,
            root_block: None,
            legacy_endian_tag: Some(tag),
            top_level_bl_count: 0,
            inner_bl_count: 0,
            inner_qlz_count: 0,
            inner_qlz_ok_count: 0,
            zblk_records: Vec::new(),
            kind_counts: BTreeMap::new(),
            total_expanded_bytes: 0,
            trailing_bytes: 0,
            noncanonical_count: 0,
            scan_capped: false,
            embedded_png_count: 0,
            embedded_png_dimensions: None,
            embedded_png_bytes: 0,
            preview_jpeg_count: 0,
            preview_jpeg_bytes: 0,
            losses: Vec::new(),
        });
    }

    Err(CodecError::WrongFormat(
        "input does not match Graphisoft ArchiCAD PLN/PLA signatures".to_owned(),
    ))
}

fn open_rof_fdb(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    file_len: u64,
    header: RofFdbHeader,
    scan_payloads: bool,
    work: &WorkBudget,
) -> Result<OpenedContainer, CodecError> {
    let align = usize::from(header.block_align);
    let mut kind_counts: BTreeMap<u16, usize> = BTreeMap::new();
    let mut zblk_records = Vec::new();
    let mut top_level_bl_count = 0_usize;
    let mut inner_bl_count = 0_usize;
    let mut total_expanded_bytes = 0_u64;
    let mut noncanonical_count = 0_usize;
    let mut scan_capped = false;
    let mut root_block: Option<RootBlockInfo> = None;

    let mut stats = PayloadStats::default();
    let mut off = ROF_FDB_HEADER_LEN;
    let mut records = 0_usize;

    while off < bytes.len() {
        if records >= MAX_TOP_LEVEL_RECORDS || !work.charge() {
            scan_capped = true;
            stats.losses.push(PlnLossCode::BodyScanCapped.note(format!(
                "stopped scanning ROF FDB stream at offset 0x{off:x} after {records} top-level records"
            )));
            break;
        }
        let Some(next_records) = records.checked_add(1) else {
            scan_capped = true;
            break;
        };
        records = next_records;

        let Some(rem) = bytes.get(off..) else {
            break;
        };
        if rem.len() >= 16 && rem.starts_with(BL_TAG) {
            let Some(npara) = read_u32_le(rem, 2) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let Some(size) = index_from_u32(npara).checked_mul(align) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                stats
                    .losses
                    .push(PlnLossCode::ContainerNoncanonical.note(format!(
                        "BL block at offset 0x{off:x} overflows size with npara={npara}"
                    )));
                break;
            };
            if size < 16 || size > rem.len() {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                stats
                    .losses
                    .push(PlnLossCode::ContainerNoncanonical.note(format!(
                        "BL block at offset 0x{off:x} declares {size} bytes but only {} remain",
                        rem.len()
                    )));
                break;
            }
            let Some(block) = rem.get(..size) else {
                break;
            };
            let kind = read_u16_le(block, 6).unwrap_or(0);
            let header_version = block.get(8).copied().unwrap_or(0);
            if header_version != 1 {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
            }
            if off == ROF_FDB_HEADER_LEN && kind == KIND_ROOT {
                root_block = parse_root_block(block);
            }
            let Some(next_top_level) = top_level_bl_count.checked_add(1) else {
                scan_capped = true;
                break;
            };
            top_level_bl_count = next_top_level;
            let entry = kind_counts.entry(kind).or_insert(0);
            let Some(next_kind_count) = entry.checked_add(1) else {
                scan_capped = true;
                break;
            };
            *entry = next_kind_count;

            if scan_payloads {
                metadata::inspect_bl_block(ctx, u64_from_index(off), kind, block, &mut stats)?;
            }

            let Some(next_off) = off.checked_add(size) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            off = next_off;
        } else if rem.len() >= 36 && rem.starts_with(&ZBLK_MARKER) {
            let Some(declared_uncomp) = read_u64_le(rem, 16) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let Some(chunk_count) = read_u64_le(rem, 24) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            if chunk_count == 0 || chunk_count > u64_from_index(MAX_ZBLK_CHUNKS) {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                stats
                    .losses
                    .push(PlnLossCode::ContainerNoncanonical.note(format!(
                        "ZBLK at offset 0x{off:x} declares invalid chunk count {chunk_count}"
                    )));
                break;
            }
            let Some(count_usize) = index_from_u64(chunk_count) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let Some(mut pos) = off.checked_add(32) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let mut chunk_slices: Vec<&[u8]> = Vec::new();
            let mut chunk_error = false;
            for _ in 0..count_usize {
                let Some(comp_len_u32) = read_u32_le(bytes, pos) else {
                    chunk_error = true;
                    break;
                };
                let comp_len = index_from_u32(comp_len_u32);
                let Some(data_start) = pos.checked_add(4) else {
                    chunk_error = true;
                    break;
                };
                pos = data_start;
                let Some(chunk_bytes) = take_at(bytes, &mut pos, comp_len) else {
                    chunk_error = true;
                    break;
                };
                chunk_slices.push(chunk_bytes);
            }
            if chunk_error {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                stats
                    .losses
                    .push(PlnLossCode::ContainerNoncanonical.note(format!(
                        "ZBLK at offset 0x{off:x} has truncated chunk payload"
                    )));
                break;
            }
            let Some(pad_len) = read_u16_le(bytes, pos) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                stats
                    .losses
                    .push(PlnLossCode::ContainerNoncanonical.note(format!(
                        "ZBLK at offset 0x{off:x} is missing trailing pad length"
                    )));
                break;
            };
            let Some(pad_end_hdr) = pos.checked_add(2) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let Some(exp_pad) = pad_end_hdr
                .checked_rem(align)
                .and_then(|rem_val| align.checked_sub(rem_val))
                .and_then(|diff| diff.checked_rem(align))
            else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let pad_usize = usize::from(pad_len);
            let Some(next_off) = pad_end_hdr.checked_add(pad_usize) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            let Some(pad_bytes) = bytes.get(pad_end_hdr..next_off) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                stats
                    .losses
                    .push(PlnLossCode::ContainerNoncanonical.note(format!(
                        "ZBLK at offset 0x{off:x} padding extends past end of file"
                    )));
                break;
            };
            let pad_canonical = pad_usize == exp_pad && pad_bytes.iter().all(|&b| b == 0);
            if !pad_canonical {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
            }

            let mut z_inner_bl = 0_usize;
            let mut expanded_ok = false;
            if scan_payloads {
                let exceeds_cap = total_expanded_bytes
                    .checked_add(declared_uncomp)
                    .is_none_or(|sum| sum > MAX_TOTAL_EXPANDED_BYTES);
                if exceeds_cap {
                    scan_capped = true;
                    stats.losses.push(PlnLossCode::BodyScanCapped.note(format!(
                        "ZBLK expansion cap reached at offset 0x{off:x}; skipping decompression"
                    )));
                } else {
                    match ctx.run_part(|| {
                        expand_zblk(ctx, &chunk_slices, declared_uncomp).map_err(|err| match err {
                            quicklz::QlzError::Context(ce) => ce,
                            other => CodecError::malformed(other),
                        })
                    })? {
                        Ok(joined) => {
                            if let Some(sum) =
                                total_expanded_bytes.checked_add(u64_from_index(joined.len()))
                            {
                                total_expanded_bytes = sum;
                            }
                            expanded_ok = true;
                            if let Some(remaining_budget) =
                                MAX_INNER_BL_BLOCKS.checked_sub(inner_bl_count)
                            {
                                if remaining_budget > 0 {
                                    let (count, ok_walk) = walk_inner_bl_blocks(
                                        ctx,
                                        u64_from_index(off),
                                        &joined,
                                        align,
                                        remaining_budget,
                                        &mut kind_counts,
                                        &mut stats,
                                    )?;
                                    z_inner_bl = count;
                                    if let Some(next_inner) = inner_bl_count.checked_add(count) {
                                        inner_bl_count = next_inner;
                                    } else {
                                        scan_capped = true;
                                    }
                                    if !ok_walk {
                                        if let Some(next) = noncanonical_count.checked_add(1) {
                                            noncanonical_count = next;
                                        }
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            stats
                                .losses
                                .push(PlnLossCode::CompressionUnreadable.note(format!(
                                    "failed to decompress ZBLK at offset 0x{off:x}: {err}"
                                )));
                        }
                    }
                }
            }

            let Some(physical_len) = next_off.checked_sub(off) else {
                if let Some(next) = noncanonical_count.checked_add(1) {
                    noncanonical_count = next;
                }
                break;
            };
            zblk_records.push(ZblkRecord {
                offset: u64_from_index(off),
                physical_len,
                declared_uncompressed_len: declared_uncomp,
                chunk_count,
                pad_len,
                pad_canonical,
                inner_bl_count: z_inner_bl,
                expanded_ok,
            });
            off = next_off;
        } else {
            if let Some(next) = noncanonical_count.checked_add(1) {
                noncanonical_count = next;
            }
            stats
                .losses
                .push(PlnLossCode::ContainerNoncanonical.note(format!(
                    "unrecognized record framing at offset 0x{off:x} ({} trailing bytes)",
                    rem.len()
                )));
            break;
        }
    }

    let trailing_bytes = u64_from_index(bytes.get(off..).map_or(0, <[u8]>::len));
    if noncanonical_count > 0 && stats.losses.is_empty() {
        stats
            .losses
            .push(PlnLossCode::ContainerNoncanonical.note(format!(
                "ROF FDB container reported {noncanonical_count} noncanonical framing condition(s)"
            )));
    }

    Ok(OpenedContainer {
        generation: PlnGeneration::RofFdbV2,
        file_len,
        header: Some(header),
        root_block,
        legacy_endian_tag: None,
        top_level_bl_count,
        inner_bl_count,
        inner_qlz_count: stats.inner_qlz_count,
        inner_qlz_ok_count: stats.inner_qlz_ok_count,
        zblk_records,
        kind_counts,
        total_expanded_bytes,
        trailing_bytes,
        noncanonical_count,
        scan_capped,
        embedded_png_count: stats.embedded_png_count,
        embedded_png_dimensions: stats.embedded_png_dimensions,
        embedded_png_bytes: stats.embedded_png_bytes,
        preview_jpeg_count: stats.preview_jpeg_count,
        preview_jpeg_bytes: stats.preview_jpeg_bytes,
        losses: stats.losses,
    })
}

fn parse_root_block(block: &[u8]) -> Option<RootBlockInfo> {
    let block_guid: [u8; 16] = block.get(0x0B..0x1B)?.try_into().ok()?;
    let schema_or_build = read_u32_le(block, 0x1F);
    let secondary_guid = block
        .get(0x23..0x33)
        .and_then(|s| <[u8; 16]>::try_from(s).ok());
    Some(RootBlockInfo {
        block_guid,
        schema_or_build,
        secondary_guid,
    })
}

fn expand_zblk(
    ctx: &DecodeContext<'_>,
    chunks: &[&[u8]],
    declared_uncomp: u64,
) -> Result<Vec<u8>, quicklz::QlzError> {
    let mut joined = Vec::new();
    let limit = declared_uncomp.min(u64_from_index(MAX_ZBLK_EXPANDED_LIMIT));
    for &chunk in chunks {
        let part = quicklz::decompress_level1(ctx, chunk, MAX_QLZ_CHUNK_BYTES)?;
        let next_len =
            joined
                .len()
                .checked_add(part.len())
                .ok_or(quicklz::QlzError::OutputLimitExceeded {
                    declared: joined.len(),
                    limit,
                })?;
        let next_u64 = u64_from_index(next_len);
        if next_u64 > limit {
            return Err(quicklz::QlzError::OutputLimitExceeded {
                declared: next_len,
                limit,
            });
        }
        if next_u64 > declared_uncomp {
            return Err(quicklz::QlzError::InvalidSize {
                compressed: chunk.len(),
                decompressed: next_len,
            });
        }
        joined.extend_from_slice(&part);
    }
    if u64_from_index(joined.len()) != declared_uncomp {
        return Err(quicklz::QlzError::InvalidSize {
            compressed: 0,
            decompressed: joined.len(),
        });
    }
    Ok(joined)
}

fn walk_inner_bl_blocks(
    ctx: &DecodeContext<'_>,
    zblk_offset: u64,
    joined: &[u8],
    align: usize,
    budget: usize,
    kind_counts: &mut BTreeMap<u16, usize>,
    stats: &mut PayloadStats,
) -> Result<(usize, bool), CodecError> {
    let mut bo = 0_usize;
    let mut count = 0_usize;
    while bo < joined.len() {
        if count >= budget {
            return Ok((count, true));
        }
        let Some(rem) = joined.get(bo..) else {
            return Ok((count, false));
        };
        if rem.len() < 16 || !rem.starts_with(BL_TAG) {
            stats
                .losses
                .push(PlnLossCode::ContainerNoncanonical.note(format!(
                "decompressed ZBLK at offset 0x{zblk_offset:x} contains non-BL bytes at +0x{bo:x}"
            )));
            return Ok((count, false));
        }
        let Some(npara) = read_u32_le(rem, 2) else {
            return Ok((count, false));
        };
        let Some(size) = index_from_u32(npara).checked_mul(align) else {
            return Ok((count, false));
        };
        if size < 16 || size > rem.len() {
            stats.losses.push(PlnLossCode::ContainerNoncanonical.note(format!(
                "inner BL block inside ZBLK at offset 0x{zblk_offset:x} +0x{bo:x} exceeds unpacked payload"
            )));
            return Ok((count, false));
        }
        let Some(block) = rem.get(..size) else {
            return Ok((count, false));
        };
        let kind = read_u16_le(block, 6).unwrap_or(0);
        let entry = kind_counts.entry(kind).or_insert(0);
        let Some(next_kind_count) = entry.checked_add(1) else {
            return Ok((count, false));
        };
        *entry = next_kind_count;
        metadata::inspect_bl_block(ctx, zblk_offset, kind, block, stats)?;
        let Some(next_count) = count.checked_add(1) else {
            return Ok((count, false));
        };
        count = next_count;
        let Some(next_bo) = bo.checked_add(size) else {
            return Ok((count, false));
        };
        bo = next_bo;
    }
    Ok((count, true))
}

pub(crate) fn declared_entries(opened: &OpenedContainer) -> Vec<(NonBlankString, String)> {
    let mut declared = Vec::new();
    if let Some(hdr) = opened.header {
        declared.push((
            cadmpeg_core::nonblank_const!("block_align"),
            hdr.block_align.to_string(),
        ));
        declared.push((
            cadmpeg_core::nonblank_const!("container_version"),
            hdr.format_version.to_string(),
        ));
    }
    if let Some(tag) = opened.legacy_endian_tag {
        declared.push((
            cadmpeg_core::nonblank_const!("legacy_tag"),
            String::from_utf8_lossy(&tag).into_owned(),
        ));
    }
    declared
}

pub(crate) fn format_guid(bytes: [u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::new();
    for b in bytes {
        if let Some(&hi) = HEX.get(usize::from(b >> 4)) {
            out.push(char::from(hi));
        }
        if let Some(&lo) = HEX.get(usize::from(b & 0x0F)) {
            out.push(char::from(lo));
        }
    }
    out
}
