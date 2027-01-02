// SPDX-License-Identifier: Apache-2.0
//! Bounded parser for the `AcDb:AcDsPrototype_1b` data storage section used by
//! `AutoCAD` R2013+ (`AC1027`, `AC1032`) drawings to store ACIS/ASM body streams
//! and auxiliary per-handle records such as PNG thumbnails.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use cadmpeg_core::decode::{index_from_u32, index_from_u64, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;

use crate::container::{read_logical_section, OpenedDocument};
use crate::loss::DwgLossCode;

/// Magic header signature of an `AcDb:AcDsPrototype_1b` stream (`"jard"`).
const ACDS_HEADER_SIG: u32 = 0x6472_616A;

/// Minimum byte length of the `AcDb:AcDsPrototype_1b` file header.
const ACDS_HEADER_MIN_LEN: usize = 56;

/// Segment header signature (`0xD5AC`, little-endian).
const ACDS_SEG_SIG: u16 = 0xD5AC;

/// Fixed byte length of every segment header.
const ACDS_SEG_HEADER_LEN: usize = 48;

/// Tag separating schema property definitions from global property entries in `schidx`.
const ACDS_SCHIDX_PROP_TAG: u32 = 0x000A_F10C;

/// Sentinel `dlen` word marking a multi-page `blob01` reference instead of inline bytes.
const ACDS_BLOB_REF_MAGIC: u32 = 0xBB10_6BB1;

/// Fixed header length inside a `blob01` page after the 48-byte segment header.
const ACDS_BLOB_PAGE_HEADER_LEN: usize = 32;

/// Fixed length of the prefix between `total_size`/`num_pages` and page descriptors.
const ACDS_BLOB_REF_PREFIX_LEN: usize = 32;

/// Maximum number of segments admitted in `segidx`.
// resource-cap: MAX_ACDS_SEGMENTS = 2
const MAX_ACDS_SEGMENTS: usize = 131_072;

/// Maximum number of `datidx` entries admitted in one storage section.
// resource-cap: MAX_ACDS_DATA_ENTRIES = 2
const MAX_ACDS_DATA_ENTRIES: usize = 524_288;

/// Maximum number of schema definitions or property entries admitted in `schidx`.
// resource-cap: MAX_ACDS_SCHEMAS = 1
const MAX_ACDS_SCHEMAS: usize = 65_536;

/// Maximum number of string-table entries admitted from `schdat`.
// resource-cap: MAX_ACDS_SCHEMA_STRINGS = 1
const MAX_ACDS_SCHEMA_STRINGS: usize = 16_384;

/// Maximum number of pages admitted for one multi-page `blob01` payload.
// resource-cap: MAX_ACDS_BLOB_PAGES = 2
const MAX_ACDS_BLOB_PAGES: usize = 65_536;

/// Maximum assembled byte length admitted for a single multi-page `blob01` payload.
// resource-cap: MAX_ACDS_BLOB_BYTES = 2
const MAX_ACDS_BLOB_BYTES: usize = 128 * 1024 * 1024;

/// Maximum cumulative assembled byte length admitted across all `blob01` payloads.
// resource-cap: MAX_ACDS_TOTAL_BLOB_BYTES = 2
const MAX_ACDS_TOTAL_BLOB_BYTES: usize = 256 * 1024 * 1024;

/// Maximum number of search table entries parsed from `search`.
// resource-cap: MAX_ACDS_SEARCH_ENTRIES = 2
const MAX_ACDS_SEARCH_ENTRIES: usize = 65_536;

/// Maximum number of free-space entries parsed from `freesp`.
// resource-cap: MAX_ACDS_FREESP_ENTRIES = 1
const MAX_ACDS_FREESP_ENTRIES: usize = 65_536;

/// Header metadata of an `AcDb:AcDsPrototype_1b` data storage stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AcdsHeader {
    pub(crate) segidx_offset: u64,
    pub(crate) num_segidx: u32,
    pub(crate) schidx_idx: u32,
    pub(crate) datidx_idx: u32,
    pub(crate) search_idx: u32,
    pub(crate) prvsav_idx: u32,
}

/// One segment descriptor indexed by `segidx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AcdsSegment {
    pub(crate) name: String,
    pub(crate) offset: usize,
    pub(crate) size: usize,
    pub(crate) segsize: u32,
    pub(crate) objdata_algn_offset: u32,
}

/// One parsed schema reference from `schidx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AcdsSchema {
    pub(crate) index: u32,
    pub(crate) prop_names: Vec<String>,
}

/// One indexed search entry from the `search` segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AcdsSearchGroup {
    pub(crate) handle_count: usize,
}

/// Byte source for a decoded `datidx` payload.
#[derive(Debug, Clone)]
enum PayloadBytes {
    Inline(Range<usize>),
    Assembled(Vec<u8>),
}

/// One decoded record from `datidx` / `_data_` (with optional `blob01` assembly).
#[derive(Debug, Clone)]
pub(crate) struct AcdsRecord {
    bytes: PayloadBytes,
}

/// Classification of one `AcDb:AcDsPrototype_1b` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AcdsRecordKind {
    /// Binary or text ACIS/ASM modeler stream (`ASM BinaryFile4/8`, `ACIS BinaryFile`, or SAT).
    AsmData,
    /// Embedded PNG thumbnail image (`AcDb_Thumbnail_Schema` / `Thumbnail_Data`).
    ThumbnailPng,
    /// Any other recognized or unknown auxiliary record, named by schema/property label.
    Other(String),
}

/// Parsed `AcDb:AcDsPrototype_1b` storage section.
pub(crate) struct AcdsStorage<'a> {
    raw: &'a [u8],
    pub(crate) segment_count: usize,
    pub(crate) schema_count: usize,
    pub(crate) search_handle_count: usize,
    pub(crate) has_prvsav: bool,
    pub(crate) freesp_count: usize,
    pub(crate) records: Vec<AcdsRecord>,
    /// Latest ACIS/ASM record index per entity handle.
    asm_by_handle: HashMap<u64, usize>,
    /// Thumbnail records counted separately from solid payloads.
    pub(crate) thumbnail_count: usize,
    /// Counts of non-ASM auxiliary records grouped by label.
    pub(crate) other_records: BTreeMap<String, usize>,
    /// Total `blob01` pages consumed across all multi-page records.
    pub(crate) blob_page_count: usize,
}

impl AcdsStorage<'_> {
    /// Returns the raw byte slice of `record`.
    pub(crate) fn record_bytes<'b>(&'b self, record: &'b AcdsRecord) -> &'b [u8] {
        match &record.bytes {
            PayloadBytes::Inline(range) => self.raw.get(range.clone()).unwrap_or(&[]),
            PayloadBytes::Assembled(buf) => buf.as_slice(),
        }
    }

    /// Returns the latest ACIS/ASM payload bytes stored for `handle`.
    pub(crate) fn asm_bytes_for_handle(&self, handle: u64) -> Option<&[u8]> {
        let &idx = self.asm_by_handle.get(&handle)?;
        let rec = self.records.get(idx)?;
        Some(self.record_bytes(rec))
    }

    /// Returns the number of unique handles with an ASM payload.
    pub(crate) fn asm_handle_count(&self) -> usize {
        self.asm_by_handle.len()
    }
}

/// Reads and parses `AcDb:AcDsPrototype_1b` from an opened DWG container if present.
pub(crate) fn read_acds_section<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    opened: &OpenedDocument,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<AcdsStorage<'a>>, CodecError> {
    let Some(view) = read_logical_section(
        ctx,
        root,
        opened,
        "AcDb:AcDsPrototype_1b",
        work,
        losses,
        given_up,
    )?
    else {
        return Ok(None);
    };
    match parse_acds(ctx, view.window(), work, losses)? {
        Some(storage) => Ok(Some(storage)),
        None => Ok(None),
    }
}

/// Parses an already-reassembled `AcDb:AcDsPrototype_1b` byte slice.
pub(crate) fn parse_acds<'a>(
    ctx: &DecodeContext<'a>,
    raw: &'a [u8],
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Result<Option<AcdsStorage<'a>>, CodecError> {
    let Some(header) = parse_header(raw) else {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b header signature or length is invalid"),
        );
        return Ok(None);
    };

    let seg_count = index_from_u32(header.num_segidx);
    if seg_count > MAX_ACDS_SEGMENTS {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b segment count {seg_count} exceeds cap {MAX_ACDS_SEGMENTS}"
        )));
        return Ok(None);
    }
    let Some(segidx_off) = index_from_u64(header.segidx_offset) else {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b segidx offset overflows platform index"),
        );
        return Ok(None);
    };
    let Some(segidx_hdr) = parse_segment_header(raw, segidx_off) else {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b segidx segment header is invalid or truncated"),
        );
        return Ok(None);
    };
    if segidx_hdr.name != "segidx" {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b segidx segment name mismatch: '{}'",
            segidx_hdr.name
        )));
        return Ok(None);
    }

    let Some(segidx_table_start) = segidx_off.checked_add(ACDS_SEG_HEADER_LEN) else {
        return Ok(None);
    };
    let Some(segidx_table_len) = seg_count.checked_mul(12) else {
        return Ok(None);
    };
    let Some(segidx_table_end) = segidx_table_start.checked_add(segidx_table_len) else {
        return Ok(None);
    };
    let Some(segidx_bytes) = raw.get(segidx_table_start..segidx_table_end) else {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b segment index table is truncated"),
        );
        return Ok(None);
    };

    let mut segidx_view = View::over_retained(segidx_bytes);
    let mut segments: Vec<Option<AcdsSegment>> = Vec::new();
    let mut segment_count = 0_usize;
    for idx in 0..seg_count {
        if !work.charge() {
            losses.push(
                DwgLossCode::BodyScanCapped
                    .note("AcDb:AcDsPrototype_1b segment index walk reached work bound"),
            );
            break;
        }
        let Some(off_u64) = segidx_view.u64_le() else {
            break;
        };
        let Some(sz_u32) = segidx_view.u32_le() else {
            break;
        };
        if off_u64 == 0 {
            segments.push(None);
            continue;
        }
        let Some(off) = index_from_u64(off_u64) else {
            segments.push(None);
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b segment {idx} offset overflows index"
            )));
            continue;
        };
        let sz = index_from_u32(sz_u32);
        let Some(hdr) = parse_segment_header(raw, off) else {
            segments.push(None);
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b segment {idx} header at offset {off} is invalid"
            )));
            continue;
        };
        segment_count = segment_count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("AcDs segment count overflow".to_owned()))?;
        segments.push(Some(AcdsSegment {
            name: hdr.name,
            offset: off,
            size: sz,
            segsize: hdr.segsize,
            objdata_algn_offset: hdr.objdata_algn_offset,
        }));
    }

    // Parse schema strings and schema index (`schidx` + `schdat`), then index by schema ID.
    let (_schema_strings, schemas, _uprops) = parse_schemas(raw, &header, &segments, work, losses);
    let mut schema_index: HashMap<u32, usize> = HashMap::with_capacity(schemas.len());
    for (pos, schema) in schemas.iter().enumerate() {
        schema_index.entry(schema.index).or_insert(pos);
    }

    // Parse optional `search`, `prvsav`, and `freesp` segments.
    let search_groups = parse_search(raw, &header, &segments, work);
    let (has_prvsav, _prvsav_header) = parse_prvsav(raw, &header, &segments);
    let freesp_entries = parse_freesp(raw, &segments, work);

    let schema_count = schemas.len();
    let search_handle_count: usize = search_groups.iter().map(|g| g.handle_count).sum();
    let freesp_count = freesp_entries.len();

    // Parse `datidx`, `_data_`, and multi-page `blob01` records.
    let mut state = DatidxState {
        records: Vec::new(),
        asm_by_handle: HashMap::new(),
        thumbnail_count: 0,
        other_records: BTreeMap::new(),
        blob_page_count: 0,
        total_blob_bytes: 0,
    };

    let datidx_seg = segment_at(&segments, header.datidx_idx)
        .or_else(|| segments.iter().flatten().find(|s| s.name == "datidx"));

    if let Some(ds) = datidx_seg {
        parse_datidx_records(
            ctx,
            DatidxInput {
                raw,
                datidx: ds,
                segments: &segments,
                schemas: &schemas,
                schema_index: &schema_index,
                work,
            },
            &mut state,
            losses,
        )?;
    } else if !segments.is_empty() {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b is missing a readable datidx segment"),
        );
    }

    Ok(Some(AcdsStorage {
        raw,
        segment_count,
        schema_count,
        search_handle_count,
        has_prvsav,
        freesp_count,
        records: state.records,
        asm_by_handle: state.asm_by_handle,
        thumbnail_count: state.thumbnail_count,
        other_records: state.other_records,
        blob_page_count: state.blob_page_count,
    }))
}

struct ParsedSegHeader {
    name: String,
    segsize: u32,
    objdata_algn_offset: u32,
}

fn parse_header(raw: &[u8]) -> Option<AcdsHeader> {
    if raw.len() < ACDS_HEADER_MIN_LEN {
        return None;
    }
    let mut v = View::over_retained(raw);
    let sig = v.u32_le()?;
    if sig != ACDS_HEADER_SIG {
        return None;
    }
    let header_size = v.u32_le()?;
    let _unk1 = v.u32_le()?;
    let _version = v.u32_le()?;
    let _unk2 = v.u32_le()?;
    let _ds_version = v.u32_le()?;
    let segidx_offset_lo = v.u32_le()?;
    let segidx_offset_hi = v.u32_le()?;
    let num_segidx = v.u32_le()?;
    let schidx_idx = v.u32_le()?;
    let datidx_idx = v.u32_le()?;
    let search_idx = v.u32_le()?;
    let prvsav_idx = v.u32_le()?;
    let _file_size = v.u32_le()?;
    if header_size < 56 {
        return None;
    }
    let segidx_offset = u64::from(segidx_offset_lo) | (u64::from(segidx_offset_hi) << 32);
    Some(AcdsHeader {
        segidx_offset,
        num_segidx,
        schidx_idx,
        datidx_idx,
        search_idx,
        prvsav_idx,
    })
}

fn parse_segment_header(raw: &[u8], offset: usize) -> Option<ParsedSegHeader> {
    let end = offset.checked_add(ACDS_SEG_HEADER_LEN)?;
    let slice = raw.get(offset..end)?;
    let mut v = View::over_retained(slice);
    let sig = v.u16_le()?;
    if sig != ACDS_SEG_SIG {
        return None;
    }
    let name_bytes = v.take(6)?;
    let name = decode_seg_name(name_bytes);
    let _seg_index = v.u32_le()?;
    let _is_blob01 = v.u32_le()?;
    let segsize = v.u32_le()?;
    let _unk2 = v.u32_le()?;
    let _ds_version = v.u32_le()?;
    let _unk3 = v.u32_le()?;
    let _data_algn_offset = v.u32_le()?;
    let objdata_algn_offset = v.u32_le()?;
    Some(ParsedSegHeader {
        name,
        segsize,
        objdata_algn_offset,
    })
}

fn decode_seg_name(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes
        .get(..end)
        .unwrap_or(&[])
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b'_' {
                char::from(b)
            } else {
                '?'
            }
        })
        .collect()
}

fn segment_at(segments: &[Option<AcdsSegment>], idx: u32) -> Option<&AcdsSegment> {
    if idx == 0 {
        return None;
    }
    segments.get(index_from_u32(idx))?.as_ref()
}

fn segment_body_range(raw: &[u8], seg: &AcdsSegment) -> Option<Range<usize>> {
    let start = seg.offset.checked_add(ACDS_SEG_HEADER_LEN)?;
    let declared = index_from_u32(seg.segsize).max(seg.size);
    let end = seg.offset.checked_add(declared)?.min(raw.len());
    if start > end {
        return None;
    }
    Some(start..end)
}

fn parse_schemas(
    raw: &[u8],
    header: &AcdsHeader,
    segments: &[Option<AcdsSegment>],
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> (Vec<String>, Vec<AcdsSchema>, Vec<(u32, u32)>) {
    let mut schema_strings = Vec::new();
    let mut schemas = Vec::new();
    let mut uprops = Vec::new();

    for schdat in segments.iter().flatten().filter(|s| s.name == "schdat") {
        if let Some(range) = segment_body_range(raw, schdat) {
            if let Some(body) = raw.get(range) {
                if let Some(pos) = memchr::memmem::rfind(body, b"sss") {
                    if let Some(tail) = pos.checked_add(3).and_then(|s| body.get(s..)) {
                        let mut v = View::over_retained(tail);
                        if let Some(count_u32) = v.u32_le() {
                            let count = index_from_u32(count_u32).min(MAX_ACDS_SCHEMA_STRINGS);
                            let Some(mut p) = pos.checked_add(7) else {
                                continue;
                            };
                            for _ in 0..count {
                                let Some(rest) = body.get(p..) else {
                                    break;
                                };
                                let Some(nul) = memchr::memchr(0, rest) else {
                                    break;
                                };
                                let s = String::from_utf8_lossy(rest.get(..nul).unwrap_or(&[]))
                                    .into_owned();
                                schema_strings.push(s);
                                p = match p.checked_add(nul).and_then(|v| v.checked_add(1)) {
                                    Some(next) => next,
                                    None => break,
                                };
                            }
                            if !schema_strings.is_empty() {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let Some(schidx) = segment_at(segments, header.schidx_idx)
        .or_else(|| segments.iter().flatten().find(|s| s.name == "schidx"))
    else {
        return (schema_strings, schemas, uprops);
    };
    let Some(range) = segment_body_range(raw, schidx) else {
        return (schema_strings, schemas, uprops);
    };
    let Some(body) = raw.get(range) else {
        return (schema_strings, schemas, uprops);
    };
    let mut v = View::over_retained(body);
    let (Some(num_props_u32), Some(_u1)) = (v.u32_le(), v.u32_le()) else {
        return (schema_strings, schemas, uprops);
    };
    let num_props = index_from_u32(num_props_u32);
    if num_props > MAX_ACDS_SCHEMAS {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b schema count {num_props} exceeds cap {MAX_ACDS_SCHEMAS}"
        )));
        return (schema_strings, schemas, uprops);
    }

    let mut prop_descs = Vec::new();
    for _ in 0..num_props {
        if !work.charge() {
            break;
        }
        let (Some(index), Some(segidx), Some(offset)) = (v.u32_le(), v.u32_le(), v.u32_le()) else {
            break;
        };
        prop_descs.push((index, segidx, offset));
    }

    // Resolve schema property names from `schdat` records referenced by `prop_descs`.
    for (index, segidx, offset) in prop_descs {
        if !work.charge() {
            losses.push(
                DwgLossCode::BodyScanCapped
                    .note("AcDb:AcDsPrototype_1b schema property resolution reached work bound"),
            );
            break;
        }
        let mut prop_names = Vec::new();
        if let Some(target) = segment_at(segments, segidx) {
            if let Some(base) = target.offset.checked_add(ACDS_SEG_HEADER_LEN) {
                if let Some(pos) = base.checked_add(index_from_u32(offset)) {
                    let end = pos.checked_add(64).map_or(raw.len(), |e| e.min(raw.len()));
                    if let Some(slice) = raw.get(pos..end) {
                        collect_schema_prop_names(slice, &schema_strings, &mut prop_names);
                    }
                }
            }
        }
        schemas.push(AcdsSchema { index, prop_names });
    }

    // Optional second table: `si_tag = 0x0AF10C`, `num_prop_entries`, `unk2`,
    // then `(segidx, offset, prop_idx)` triples pointing into `schdat` uprops.
    if let Some(tag) = v.u32_le() {
        if tag == ACDS_SCHIDX_PROP_TAG {
            if let (Some(n_pe_u32), Some(_u2)) = (v.u32_le(), v.u32_le()) {
                let n_pe = index_from_u32(n_pe_u32).min(MAX_ACDS_SCHEMAS);
                for _ in 0..n_pe {
                    if !work.charge() {
                        break;
                    }
                    let (Some(segidx), Some(offset), Some(_prop_idx)) =
                        (v.u32_le(), v.u32_le(), v.u32_le())
                    else {
                        break;
                    };
                    if let Some(target) = segment_at(segments, segidx) {
                        if let Some(pos) = target
                            .offset
                            .checked_add(ACDS_SEG_HEADER_LEN)
                            .and_then(|b| b.checked_add(index_from_u32(offset)))
                        {
                            if let Some(end) = pos.checked_add(8) {
                                if let Some(pair) = raw.get(pos..end) {
                                    let mut pv = View::over_retained(pair);
                                    if let (Some(sz), Some(val)) = (pv.u32_le(), pv.u32_le()) {
                                        uprops.push((sz, val));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    (schema_strings, schemas, uprops)
}

fn collect_schema_prop_names(slice: &[u8], table: &[String], out: &mut Vec<String>) {
    let mut v = View::over_retained(slice);
    let Some(count_u16) = v.u16_le() else {
        return;
    };
    if count_u16 == 0 {
        // Standalone property descriptor: skip u32 + u32, read u32 name index.
        if v.skip(8).is_some() {
            if let Some(name_idx) = v.u32_le() {
                if let Some(name) = table.get(index_from_u32(name_idx)) {
                    out.push(name.clone());
                }
            }
        }
        return;
    }
    let count = usize::from(count_u16).min(16);
    for _ in 0..count {
        let Some(name_idx) = v.u32_le() else {
            break;
        };
        let _flags = v.u32_le();
        if let Some(name) = table.get(index_from_u32(name_idx)) {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
    }
}

fn parse_search(
    raw: &[u8],
    header: &AcdsHeader,
    segments: &[Option<AcdsSegment>],
    work: &WorkBudget,
) -> Vec<AcdsSearchGroup> {
    let Some(seg) = segment_at(segments, header.search_idx)
        .or_else(|| segments.iter().flatten().find(|s| s.name == "search"))
    else {
        return Vec::new();
    };
    let Some(range) = segment_body_range(raw, seg) else {
        return Vec::new();
    };
    let Some(body) = raw.get(range) else {
        return Vec::new();
    };
    let mut v = View::over_retained(body);
    let Some(num_groups_u32) = v.u32_le() else {
        return Vec::new();
    };
    let num_groups = index_from_u32(num_groups_u32).min(MAX_ACDS_SCHEMAS);
    let mut groups = Vec::new();
    let mut seen_entries = 0_usize;
    for _ in 0..num_groups {
        if !work.charge() || seen_entries >= MAX_ACDS_SEARCH_ENTRIES {
            break;
        }
        let (Some(_schema_idx), Some(n_ids_u32), Some(has_next)) =
            (v.u32_le(), v.u32_le(), v.u32_le())
        else {
            break;
        };
        let n_ids = index_from_u32(n_ids_u32).min(MAX_ACDS_SEARCH_ENTRIES);
        let mut handle_count = 0_usize;
        for _ in 0..n_ids {
            if seen_entries >= MAX_ACDS_SEARCH_ENTRIES {
                break;
            }
            let Some(next_seen) = seen_entries.checked_add(1) else {
                return groups;
            };
            seen_entries = next_seen;
            let Some(_id_tag) = v.u32_le() else {
                return groups;
            };
            let Some(_handle) = v.u64_le() else {
                return groups;
            };
            let Some(next_hc) = handle_count.checked_add(1) else {
                return groups;
            };
            handle_count = next_hc;
        }
        if has_next != 0 {
            let _next = v.u32_le();
        }
        groups.push(AcdsSearchGroup { handle_count });
    }
    groups
}

fn parse_prvsav(
    raw: &[u8],
    header: &AcdsHeader,
    segments: &[Option<AcdsSegment>],
) -> (bool, Option<AcdsHeader>) {
    let Some(seg) = segment_at(segments, header.prvsav_idx)
        .or_else(|| segments.iter().flatten().find(|s| s.name == "prvsav"))
    else {
        return (false, None);
    };
    let Some(range) = segment_body_range(raw, seg) else {
        return (true, None);
    };
    let Some(body) = raw.get(range) else {
        return (true, None);
    };
    (true, parse_header(body))
}

fn parse_freesp(
    raw: &[u8],
    segments: &[Option<AcdsSegment>],
    work: &WorkBudget,
) -> Vec<(u64, u32)> {
    let mut entries = Vec::new();
    for seg in segments.iter().flatten() {
        if seg.name != "freesp" {
            continue;
        }
        let Some(range) = segment_body_range(raw, seg) else {
            continue;
        };
        let Some(body) = raw.get(range) else {
            continue;
        };
        let mut v = View::over_retained(body);
        if v.skip(8).is_none() {
            continue;
        }
        while entries.len() < MAX_ACDS_FREESP_ENTRIES && v.remaining() >= 12 {
            if !work.charge() {
                break;
            }
            let (Some(off), Some(sz)) = (v.u64_le(), v.u32_le()) else {
                break;
            };
            // Free-space segment bodies are padded with 0x70 bytes after valid entries.
            if off == 0x7070_7070_7070_7070 && sz == 0x7070_7070 {
                break;
            }
            if sz == 0 {
                break;
            }
            entries.push((off, sz));
        }
    }
    entries
}

#[derive(Clone, Copy)]
struct DatidxInput<'a> {
    raw: &'a [u8],
    datidx: &'a AcdsSegment,
    segments: &'a [Option<AcdsSegment>],
    schemas: &'a [AcdsSchema],
    schema_index: &'a HashMap<u32, usize>,
    work: &'a WorkBudget,
}

struct DatidxState {
    records: Vec<AcdsRecord>,
    asm_by_handle: HashMap<u64, usize>,
    thumbnail_count: usize,
    other_records: BTreeMap<String, usize>,
    blob_page_count: usize,
    total_blob_bytes: usize,
}

fn parse_datidx_records(
    ctx: &DecodeContext<'_>,
    input: DatidxInput<'_>,
    state: &mut DatidxState,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let raw = input.raw;
    let datidx = input.datidx;
    let segments = input.segments;
    let schemas = input.schemas;
    let schema_index = input.schema_index;
    let work = input.work;
    let Some(range) = segment_body_range(raw, datidx) else {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b datidx body range is invalid"),
        );
        return Ok(());
    };
    let Some(body) = raw.get(range) else {
        return Ok(());
    };
    let mut v = View::over_retained(body);
    let (Some(n_entries_u32), Some(_di_unk)) = (v.u32_le(), v.u32_le()) else {
        return Ok(());
    };
    let n_entries = index_from_u32(n_entries_u32);
    if n_entries > MAX_ACDS_DATA_ENTRIES {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b datidx entry count {n_entries} exceeds cap {MAX_ACDS_DATA_ENTRIES}"
        )));
        return Ok(());
    }

    for entry_i in 0..n_entries {
        if !work.charge() {
            losses.push(
                DwgLossCode::BodyScanCapped
                    .note("AcDb:AcDsPrototype_1b datidx walk reached work bound"),
            );
            break;
        }
        let (Some(segidx), Some(rec_offset), Some(schema_idx)) =
            (v.u32_le(), v.u32_le(), v.u32_le())
        else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b datidx entry {entry_i} is truncated"
            )));
            break;
        };
        if segidx == 0 {
            continue;
        }
        let Some(data_seg) = segment_at(segments, segidx) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b datidx entry {entry_i} references missing segment {segidx}"
            )));
            continue;
        };
        if data_seg.name != "_data_" {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b datidx entry {entry_i} points to segment '{}' instead of '_data_'",
                data_seg.name
            )));
            continue;
        }
        let Some(hdr_pos) = data_seg
            .offset
            .checked_add(ACDS_SEG_HEADER_LEN)
            .and_then(|b| b.checked_add(index_from_u32(rec_offset)))
        else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b record {entry_i} header offset overflows"
            )));
            continue;
        };
        let Some(hdr_end) = hdr_pos.checked_add(20) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b record {entry_i} header offset overflows"
            )));
            continue;
        };
        let Some(hdr_bytes) = raw.get(hdr_pos..hdr_end) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b record {entry_i} header is truncated"
            )));
            continue;
        };
        let mut hv = View::over_retained(hdr_bytes);
        let (Some(_rec_size), Some(_flags), Some(handle), Some(local_offset)) =
            (hv.u32_le(), hv.u32_le(), hv.u64_le(), hv.u32_le())
        else {
            continue;
        };
        let Some(obj_base_shift) = index_from_u32(data_seg.objdata_algn_offset).checked_shl(4)
        else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b segment {segidx} objdata alignment overflows"
            )));
            continue;
        };
        let Some(dpos) = data_seg
            .offset
            .checked_add(obj_base_shift)
            .and_then(|b| b.checked_add(index_from_u32(local_offset)))
        else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b record {entry_i} payload offset overflows"
            )));
            continue;
        };
        let Some(dlen_end) = dpos.checked_add(4) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b record {entry_i} payload length overflows"
            )));
            continue;
        };
        let Some(dlen_bytes) = raw.get(dpos..dlen_end) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b record {entry_i} payload length is truncated"
            )));
            continue;
        };
        let Some(dlen) = View::over_retained(dlen_bytes).u32_le() else {
            continue;
        };

        let (payload_bytes, _from_blob, _page_count) = if dlen == ACDS_BLOB_REF_MAGIC {
            match assemble_blob(
                ctx,
                &input,
                dlen_end,
                entry_i,
                &mut state.total_blob_bytes,
                losses,
            )? {
                Some((buf, pages)) => {
                    state.blob_page_count =
                        state.blob_page_count.checked_add(pages).ok_or_else(|| {
                            CodecError::Malformed("AcDs blob page count overflow".to_owned())
                        })?;
                    (PayloadBytes::Assembled(buf), true, pages)
                }
                None => continue,
            }
        } else {
            let Some(len) = index_from_u32(dlen).checked_add(0) else {
                continue;
            };
            let Some(pstart) = dpos.checked_add(4) else {
                continue;
            };
            let Some(pend) = pstart.checked_add(len) else {
                losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                    "AcDb:AcDsPrototype_1b inline record {entry_i} length overflows"
                )));
                continue;
            };
            if pend > raw.len() {
                losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                    "AcDb:AcDsPrototype_1b inline record {entry_i} exceeds section size"
                )));
                continue;
            }
            (PayloadBytes::Inline(pstart..pend), false, 0)
        };

        let slice = match &payload_bytes {
            PayloadBytes::Inline(r) => raw.get(r.clone()).unwrap_or(&[]),
            PayloadBytes::Assembled(b) => b.as_slice(),
        };
        let kind = classify_payload(slice, schema_idx, schemas, schema_index, work);
        let rec_idx = state.records.len();
        match &kind {
            AcdsRecordKind::AsmData => {
                if handle != 0 {
                    // Later records for the same handle replace earlier ones.
                    state.asm_by_handle.insert(handle, rec_idx);
                }
            }
            AcdsRecordKind::ThumbnailPng => {
                state.thumbnail_count = state.thumbnail_count.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("AcDs thumbnail count overflow".to_owned())
                })?;
                let count = state
                    .other_records
                    .entry("AcDb_Thumbnail_Schema".to_owned())
                    .or_insert(0);
                *count = count.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("AcDs thumbnail record count overflow".to_owned())
                })?;
            }
            AcdsRecordKind::Other(label) => {
                let count = state.other_records.entry(label.clone()).or_insert(0);
                *count = count.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("AcDs record count overflow".to_owned())
                })?;
            }
        }
        state.records.push(AcdsRecord {
            bytes: payload_bytes,
        });
    }
    Ok(())
}

fn assemble_blob(
    ctx: &DecodeContext<'_>,
    input: &DatidxInput<'_>,
    ref_pos: usize,
    entry_i: usize,
    total_blob_bytes: &mut usize,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(Vec<u8>, usize)>, CodecError> {
    let raw = input.raw;
    let segments = input.segments;
    let work = input.work;
    let Some(hdr_slice) = ref_pos
        .checked_add(20)
        .and_then(|end| raw.get(ref_pos..end))
    else {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob reference {entry_i} header is truncated"
        )));
        return Ok(None);
    };
    let mut rv = View::over_retained(hdr_slice);
    let (Some(total_u64), Some(num_pages_u32), Some(ref_len_u32)) =
        (rv.u64_le(), rv.u32_le(), rv.u32_le())
    else {
        return Ok(None);
    };
    let Some(total_len) = index_from_u64(total_u64) else {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob {entry_i} total size overflows"
        )));
        return Ok(None);
    };
    let num_pages = index_from_u32(num_pages_u32);
    if num_pages == 0 || num_pages > MAX_ACDS_BLOB_PAGES {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob {entry_i} page count {num_pages} out of bounds"
        )));
        return Ok(None);
    }
    let expected_ref_len = ACDS_BLOB_REF_PREFIX_LEN.checked_add(
        num_pages
            .checked_mul(8)
            .ok_or_else(|| CodecError::Malformed("blob01 page table overflow".to_owned()))?,
    );
    if expected_ref_len != Some(index_from_u32(ref_len_u32)) {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob {entry_i} ref length {ref_len_u32} does not match page count {num_pages}"
        )));
        return Ok(None);
    }
    if total_len > MAX_ACDS_BLOB_BYTES {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob {entry_i} size {total_len} exceeds cap {MAX_ACDS_BLOB_BYTES}"
        )));
        return Ok(None);
    }
    let Some(next_total) = total_blob_bytes.checked_add(total_len) else {
        losses.push(
            DwgLossCode::AcisStorageMalformed
                .note("AcDb:AcDsPrototype_1b cumulative blob size overflow"),
        );
        return Ok(None);
    };
    if next_total > MAX_ACDS_TOTAL_BLOB_BYTES {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b cumulative blob size exceeds cap {MAX_ACDS_TOTAL_BLOB_BYTES}"
        )));
        return Ok(None);
    }

    let Some(table_start) = ref_pos.checked_add(ACDS_BLOB_REF_PREFIX_LEN) else {
        return Ok(None);
    };
    let Some(table_bytes) = num_pages.checked_mul(8) else {
        return Ok(None);
    };
    let Some(table_end) = table_start.checked_add(table_bytes) else {
        return Ok(None);
    };
    let Some(table_slice) = raw.get(table_start..table_end) else {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob {entry_i} page table is truncated"
        )));
        return Ok(None);
    };

    // Reserve cumulative blob bytes before allocating/copying so repeated
    // failing blobs cannot bypass `MAX_ACDS_TOTAL_BLOB_BYTES`.
    *total_blob_bytes = next_total;

    ctx.retain_bytes(
        cadmpeg_core::decode::u64_from_index(total_len),
        "dwg acds blob01 buffer",
    )?;
    let mut out = ctx.alloc_filled(total_len, 0_u8, "dwg acds blob01 buffer")?;
    let mut intervals: Vec<(usize, usize)> = Vec::new();
    let mut tv = View::over_retained(table_slice);
    for page_i in 0..num_pages {
        if !work.charge() {
            losses.push(
                DwgLossCode::BodyScanCapped
                    .note("AcDb:AcDsPrototype_1b blob01 assembly reached work bound"),
            );
            return Ok(None);
        }
        let (Some(page_seg_idx), Some(declared_pg_size_u32)) = (tv.u32_le(), tv.u32_le()) else {
            return Ok(None);
        };
        let Some(page_seg) = segment_at(segments, page_seg_idx) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} page {page_i} references missing segment {page_seg_idx}"
            )));
            return Ok(None);
        };
        if page_seg.name != "blob01" {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} page {page_i} points to segment '{}' instead of 'blob01'",
                page_seg.name
            )));
            return Ok(None);
        }
        let Some(pg_base) = page_seg.offset.checked_add(ACDS_SEG_HEADER_LEN) else {
            return Ok(None);
        };
        let Some(pg_hdr_end) = pg_base.checked_add(ACDS_BLOB_PAGE_HEADER_LEN) else {
            return Ok(None);
        };
        let Some(pg_hdr) = raw.get(pg_base..pg_hdr_end) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} page {page_i} header is truncated"
            )));
            return Ok(None);
        };
        let mut pv = View::over_retained(pg_hdr);
        if pv.skip(8).is_none() {
            return Ok(None);
        }
        let Some(pstart_u64) = pv.u64_le() else {
            return Ok(None);
        };
        if pv.skip(8).is_none() {
            return Ok(None);
        }
        let Some(psize_u64) = pv.u64_le() else {
            return Ok(None);
        };
        if psize_u64 != u64::from(declared_pg_size_u32) {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} page {page_i} size mismatch ({psize_u64} != {declared_pg_size_u32})"
            )));
            return Ok(None);
        }
        let (Some(pstart), Some(psize)) = (index_from_u64(pstart_u64), index_from_u64(psize_u64))
        else {
            return Ok(None);
        };
        let Some(pend) = pstart.checked_add(psize) else {
            return Ok(None);
        };
        let Ok(dst) = cadmpeg_core::bytes::slot_mut(&mut out, pstart, psize) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} page {page_i} exceeds total size {total_len}"
            )));
            return Ok(None);
        };
        let Some(src_start) = pg_base.checked_add(ACDS_BLOB_PAGE_HEADER_LEN) else {
            return Ok(None);
        };
        let Some(src_end) = src_start.checked_add(psize) else {
            return Ok(None);
        };
        let Some(src) = raw.get(src_start..src_end) else {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} page {page_i} data is truncated"
            )));
            return Ok(None);
        };
        dst.copy_from_slice(src);
        intervals.push((pstart, pend));
    }

    // Verify exact, non-overlapping coverage of 0..total_len (pages may be out of order).
    intervals.sort_unstable();
    let mut covered = 0_usize;
    for (start, end) in intervals {
        if start != covered {
            losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
                "AcDb:AcDsPrototype_1b blob {entry_i} pages leave gap or overlap at byte {covered}"
            )));
            return Ok(None);
        }
        covered = end;
    }
    if covered != total_len {
        losses.push(DwgLossCode::AcisStorageMalformed.note(format!(
            "AcDb:AcDsPrototype_1b blob {entry_i} pages cover {covered} of {total_len} bytes"
        )));
        return Ok(None);
    }

    Ok(Some((out, num_pages)))
}

fn classify_payload(
    bytes: &[u8],
    schema_idx: u32,
    schemas: &[AcdsSchema],
    schema_index: &HashMap<u32, usize>,
    work: &WorkBudget,
) -> AcdsRecordKind {
    // Charge one unit per constant-time schema index lookup; the caller bounds loop count.
    if !work.charge() {
        return AcdsRecordKind::Other(format!("schema-{schema_idx}"));
    }
    if bytes.starts_with(b"ASM BinaryFile4")
        || bytes.starts_with(b"ASM BinaryFile8")
        || bytes.starts_with(b"ACIS BinaryFile")
    {
        return AcdsRecordKind::AsmData;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return AcdsRecordKind::ThumbnailPng;
    }
    if let Some(schema) = schema_index.get(&schema_idx).and_then(|&i| schemas.get(i)) {
        if schema.prop_names.iter().any(|n| n == "ASM_Data") {
            return AcdsRecordKind::AsmData;
        }
        if schema.prop_names.iter().any(|n| n == "Thumbnail_Data") {
            return AcdsRecordKind::ThumbnailPng;
        }
        if let Some(first) = schema.prop_names.first() {
            return AcdsRecordKind::Other(first.clone());
        }
    }
    AcdsRecordKind::Other(format!("schema-{schema_idx}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    fn write_seg_header(
        buf: &mut Vec<u8>,
        name: [u8; 6],
        seg_index: u32,
        is_blob01: u32,
        segsize: u32,
        obj_algn: u32,
    ) {
        buf.extend_from_slice(&ACDS_SEG_SIG.to_le_bytes());
        buf.extend_from_slice(&name);
        buf.extend_from_slice(&seg_index.to_le_bytes());
        buf.extend_from_slice(&is_blob01.to_le_bytes());
        buf.extend_from_slice(&segsize.to_le_bytes());
        buf.extend_from_slice(&0_u32.to_le_bytes()); // unk2
        buf.extend_from_slice(&1_u32.to_le_bytes()); // ds_ver
        buf.extend_from_slice(&0_u32.to_le_bytes()); // unk3
        buf.extend_from_slice(&0_u32.to_le_bytes()); // data_algn
        buf.extend_from_slice(&obj_algn.to_le_bytes());
        buf.extend_from_slice(&[0x55_u8; 8]);
    }

    struct BuiltSeg {
        offset: usize,
        size: usize,
    }

    fn build_acds_fixture(
        inline_asm: &[u8],
        blob_payload: Option<&[u8]>,
        reverse_blob_pages: bool,
        inject_blob_gap: bool,
        thumbnail: &[u8],
    ) -> Vec<u8> {
        let mut out = vec![0_u8; 128];
        let mut segs: Vec<Option<BuiltSeg>> = vec![None]; // index 0 unused

        // seg 1: _data_ containing inline ASM (handle 0x22), thumbnail (handle 0x10), and optional blob ref (handle 0x33)
        let data_off = out.len();
        let rec_count: u32 = if blob_payload.is_some() { 3 } else { 2 };
        let hdr_area = usize::try_from(rec_count).unwrap() * 20;
        let obj_algn = (ACDS_SEG_HEADER_LEN + hdr_area).div_ceil(16);
        let mut data_seg = Vec::new();
        let mut obj_buf = Vec::new();

        // record 0: inline ASM
        let l0 = u32::try_from(obj_buf.len()).unwrap();
        obj_buf.extend_from_slice(&u32::try_from(inline_asm.len()).unwrap().to_le_bytes());
        obj_buf.extend_from_slice(inline_asm);
        data_seg.extend_from_slice(&20_u32.to_le_bytes());
        data_seg.extend_from_slice(&0_u32.to_le_bytes());
        data_seg.extend_from_slice(&0x22_u64.to_le_bytes());
        data_seg.extend_from_slice(&l0.to_le_bytes());

        // record 1: thumbnail
        let l1 = u32::try_from(obj_buf.len()).unwrap();
        obj_buf.extend_from_slice(&u32::try_from(thumbnail.len()).unwrap().to_le_bytes());
        obj_buf.extend_from_slice(thumbnail);
        data_seg.extend_from_slice(&20_u32.to_le_bytes());
        data_seg.extend_from_slice(&0_u32.to_le_bytes());
        data_seg.extend_from_slice(&0x10_u64.to_le_bytes());
        data_seg.extend_from_slice(&l1.to_le_bytes());

        // optional record 2: blob ref placeholder (patched after blob pages are allocated)
        let mut blob_ref_pos_in_obj = None;
        if let Some(bp) = blob_payload {
            let l2 = u32::try_from(obj_buf.len()).unwrap();
            blob_ref_pos_in_obj = Some(obj_buf.len());
            obj_buf.extend_from_slice(&ACDS_BLOB_REF_MAGIC.to_le_bytes());
            obj_buf.extend_from_slice(&u64::try_from(bp.len()).unwrap().to_le_bytes());
            obj_buf.extend_from_slice(&2_u32.to_le_bytes()); // num_pages
            obj_buf.extend_from_slice(&48_u32.to_le_bytes()); // ref_len (32 + 2*8)
            obj_buf.extend_from_slice(&[0_u8; 16]); // remainder of 32-byte prefix
            obj_buf.extend_from_slice(&[0_u8; 16]); // 2 page entries
            data_seg.extend_from_slice(&20_u32.to_le_bytes());
            data_seg.extend_from_slice(&0_u32.to_le_bytes());
            data_seg.extend_from_slice(&0x33_u64.to_le_bytes());
            data_seg.extend_from_slice(&l2.to_le_bytes());
        }

        let pad_len = obj_algn * 16 - (ACDS_SEG_HEADER_LEN + data_seg.len());
        data_seg.extend_from_slice(&vec![0_u8; pad_len]);
        let obj_start_in_file = data_off + ACDS_SEG_HEADER_LEN + data_seg.len();
        data_seg.extend_from_slice(&obj_buf);
        let data_size = ACDS_SEG_HEADER_LEN + data_seg.len();
        write_seg_header(
            &mut out,
            *b"_data_",
            1,
            0,
            u32::try_from(data_size).unwrap(),
            u32::try_from(obj_algn).unwrap(),
        );
        out.extend_from_slice(&data_seg);
        segs.push(Some(BuiltSeg {
            offset: data_off,
            size: data_size,
        }));

        // Optional blob01 pages (seg 2 and seg 3)
        if let Some(bp) = blob_payload {
            let mid = bp.len() / 2;
            let p0 = (0_usize, &bp[..mid]);
            let p1 = (if inject_blob_gap { mid + 1 } else { mid }, &bp[mid..]);
            let ordered = if reverse_blob_pages {
                [p1, p0]
            } else {
                [p0, p1]
            };
            let mut refs = Vec::new();
            for (start, slice) in &ordered {
                let s_idx = segs.len();
                let s_off = out.len();
                let s_sz = ACDS_SEG_HEADER_LEN + ACDS_BLOB_PAGE_HEADER_LEN + slice.len();
                write_seg_header(
                    &mut out,
                    *b"blob01",
                    u32::try_from(s_idx).unwrap(),
                    1,
                    u32::try_from(s_sz).unwrap(),
                    0,
                );
                let mut phdr = vec![0_u8; ACDS_BLOB_PAGE_HEADER_LEN];
                phdr[8..16].copy_from_slice(&u64::try_from(*start).unwrap().to_le_bytes());
                phdr[24..32].copy_from_slice(&u64::try_from(slice.len()).unwrap().to_le_bytes());
                out.extend_from_slice(&phdr);
                out.extend_from_slice(slice);
                segs.push(Some(BuiltSeg {
                    offset: s_off,
                    size: s_sz,
                }));
                refs.push((
                    u32::try_from(s_idx).unwrap(),
                    u32::try_from(slice.len()).unwrap(),
                ));
            }
            let tbl_pos =
                obj_start_in_file + blob_ref_pos_in_obj.unwrap() + 4 + ACDS_BLOB_REF_PREFIX_LEN;
            for (i, (sidx, pgsz)) in refs.into_iter().enumerate() {
                let at = tbl_pos + i * 8;
                out[at..at + 4].copy_from_slice(&sidx.to_le_bytes());
                out[at + 4..at + 8].copy_from_slice(&pgsz.to_le_bytes());
            }
        }

        // schdat
        let schdat_idx = segs.len();
        let schdat_off = out.len();
        let mut schdat = Vec::new();
        // uprop[0] at offset 0
        schdat.extend_from_slice(&8_u32.to_le_bytes());
        schdat.extend_from_slice(&1_u32.to_le_bytes());
        // pad to 64
        schdat.resize(64, 0);
        // schema 0 at rel=64: 2 props (indices 0, 1 -> AcDbDs::ID, ASM_Data)
        schdat.extend_from_slice(&2_u16.to_le_bytes());
        schdat.extend_from_slice(&0_u32.to_le_bytes());
        schdat.extend_from_slice(&0_u32.to_le_bytes());
        schdat.extend_from_slice(&1_u32.to_le_bytes());
        schdat.extend_from_slice(&0_u32.to_le_bytes());
        // string table
        schdat.extend_from_slice(b"sss");
        schdat.extend_from_slice(&3_u32.to_le_bytes());
        schdat.extend_from_slice(b"AcDbDs::ID\0ASM_Data\0Thumbnail_Data\0");
        let schdat_sz = ACDS_SEG_HEADER_LEN + schdat.len();
        write_seg_header(
            &mut out,
            *b"schdat",
            u32::try_from(schdat_idx).unwrap(),
            0,
            u32::try_from(schdat_sz).unwrap(),
            0,
        );
        out.extend_from_slice(&schdat);
        segs.push(Some(BuiltSeg {
            offset: schdat_off,
            size: schdat_sz,
        }));

        // schidx
        let schidx_idx = segs.len();
        let schidx_off = out.len();
        let mut schidx = Vec::new();
        schidx.extend_from_slice(&1_u32.to_le_bytes()); // num_props
        schidx.extend_from_slice(&0_u32.to_le_bytes()); // u1
        schidx.extend_from_slice(&0_u32.to_le_bytes()); // schema index 0
        schidx.extend_from_slice(&u32::try_from(schdat_idx).unwrap().to_le_bytes());
        schidx.extend_from_slice(&64_u32.to_le_bytes());
        schidx.extend_from_slice(&ACDS_SCHIDX_PROP_TAG.to_le_bytes());
        schidx.extend_from_slice(&1_u32.to_le_bytes()); // n_pe
        schidx.extend_from_slice(&8_u32.to_le_bytes());
        schidx.extend_from_slice(&u32::try_from(schdat_idx).unwrap().to_le_bytes());
        schidx.extend_from_slice(&0_u32.to_le_bytes());
        schidx.extend_from_slice(&0_u32.to_le_bytes());
        let schidx_sz = ACDS_SEG_HEADER_LEN + schidx.len();
        write_seg_header(
            &mut out,
            *b"schidx",
            u32::try_from(schidx_idx).unwrap(),
            0,
            u32::try_from(schidx_sz).unwrap(),
            0,
        );
        out.extend_from_slice(&schidx);
        segs.push(Some(BuiltSeg {
            offset: schidx_off,
            size: schidx_sz,
        }));

        // datidx
        let datidx_idx = segs.len();
        let datidx_off = out.len();
        let mut datidx = Vec::new();
        datidx.extend_from_slice(&rec_count.to_le_bytes());
        datidx.extend_from_slice(&0_u32.to_le_bytes());
        for i in 0..rec_count {
            datidx.extend_from_slice(&1_u32.to_le_bytes()); // seg 1 (_data_)
            datidx.extend_from_slice(&(i * 20).to_le_bytes());
            datidx.extend_from_slice(&0_u32.to_le_bytes());
        }
        let datidx_sz = ACDS_SEG_HEADER_LEN + datidx.len();
        write_seg_header(
            &mut out,
            *b"datidx",
            u32::try_from(datidx_idx).unwrap(),
            0,
            u32::try_from(datidx_sz).unwrap(),
            0,
        );
        out.extend_from_slice(&datidx);
        segs.push(Some(BuiltSeg {
            offset: datidx_off,
            size: datidx_sz,
        }));

        // segidx
        let segidx_idx = segs.len();
        let segidx_off = out.len();
        let total_segs = segs.len() + 1;
        let segidx_sz = ACDS_SEG_HEADER_LEN + total_segs * 12;
        segs.push(Some(BuiltSeg {
            offset: segidx_off,
            size: segidx_sz,
        }));
        write_seg_header(
            &mut out,
            *b"segidx",
            u32::try_from(segidx_idx).unwrap(),
            0,
            u32::try_from(segidx_sz).unwrap(),
            0,
        );
        for seg in &segs {
            match seg {
                Some(s) => {
                    out.extend_from_slice(&u64::try_from(s.offset).unwrap().to_le_bytes());
                    out.extend_from_slice(&u32::try_from(s.size).unwrap().to_le_bytes());
                }
                None => out.extend_from_slice(&[0_u8; 12]),
            }
        }

        // header
        let fsz = u32::try_from(out.len()).unwrap();
        out[0..4].copy_from_slice(&ACDS_HEADER_SIG.to_le_bytes());
        out[4..8].copy_from_slice(&128_u32.to_le_bytes());
        out[12..16].copy_from_slice(&2_u32.to_le_bytes());
        out[20..24].copy_from_slice(&1_u32.to_le_bytes());
        out[24..32].copy_from_slice(&u64::try_from(segidx_off).unwrap().to_le_bytes());
        out[32..36].copy_from_slice(&u32::try_from(total_segs).unwrap().to_le_bytes());
        out[36..40].copy_from_slice(&u32::try_from(schidx_idx).unwrap().to_le_bytes());
        out[40..44].copy_from_slice(&u32::try_from(datidx_idx).unwrap().to_le_bytes());
        out[52..56].copy_from_slice(&fsz.to_le_bytes());
        out
    }

    #[test]
    fn parses_inline_asm_thumbnail_and_schema() {
        let asm = b"ASM BinaryFile4\xdf\x56\x00\x00";
        let png = b"\x89PNG\r\n\x1a\nthumb";
        let bytes = build_acds_fixture(asm, None, false, false, png);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let mut losses = Vec::new();
        let storage = parse_acds(&ctx, &bytes, &work, &mut losses)
            .unwrap()
            .unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(storage.asm_bytes_for_handle(0x22), Some(asm.as_slice()));
        assert_eq!(storage.thumbnail_count, 1);
        assert_eq!(storage.schema_count, 1);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn assembles_out_of_order_blob01_and_rejects_gaps() {
        let asm = b"ASM BinaryFile4inline";
        let blob = b"ACIS BinaryFile0123456789ABCDEF";
        let png = b"\x89PNG\r\n\x1a\nx";
        let good = build_acds_fixture(asm, Some(blob), true, false, png);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&good, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let mut losses = Vec::new();
        let storage = parse_acds(&ctx, &good, &work, &mut losses)
            .unwrap()
            .unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(storage.asm_bytes_for_handle(0x33), Some(blob.as_slice()));
        assert_eq!(storage.blob_page_count, 2);
        ctx.finish_session().unwrap();

        let bad = build_acds_fixture(asm, Some(blob), false, true, png);
        let arena2 = DecodeArena::new();
        let (ctx2, _) =
            DecodeContext::from_root_bytes(&bad, &arena2, &DecodePolicy::default()).unwrap();
        let work2 = WorkBudget::new(1024);
        let mut losses2 = Vec::new();
        let storage2 = parse_acds(&ctx2, &bad, &work2, &mut losses2)
            .unwrap()
            .unwrap();
        assert!(storage2.asm_bytes_for_handle(0x33).is_none());
        assert!(losses2
            .iter()
            .any(|n| DwgLossCode::AcisStorageMalformed.matches(n)));
        ctx2.finish_session().unwrap();
    }

    #[test]
    fn classifies_many_schemas_and_records_in_linear_work() {
        let num_schemas = 10_000_usize;
        let num_records = 10_000_usize;
        let mut out = vec![0_u8; 128];
        let mut segs: Vec<Option<BuiltSeg>> = vec![None];

        // seg 1: _data_ with one minimal inline record header + empty payload
        let d_off = out.len();
        let obj_algn = (ACDS_SEG_HEADER_LEN + 20).div_ceil(16);
        let mut d_body = Vec::new();
        d_body.extend_from_slice(&20_u32.to_le_bytes());
        d_body.extend_from_slice(&0_u32.to_le_bytes());
        d_body.extend_from_slice(&1_u64.to_le_bytes());
        d_body.extend_from_slice(&0_u32.to_le_bytes());
        d_body.resize(obj_algn * 16 - ACDS_SEG_HEADER_LEN, 0);
        d_body.extend_from_slice(&0_u32.to_le_bytes());
        let d_sz = ACDS_SEG_HEADER_LEN + d_body.len();
        write_seg_header(
            &mut out,
            *b"_data_",
            1,
            0,
            u32::try_from(d_sz).unwrap(),
            u32::try_from(obj_algn).unwrap(),
        );
        out.extend_from_slice(&d_body);
        segs.push(Some(BuiltSeg {
            offset: d_off,
            size: d_sz,
        }));

        // seg 2: empty schdat
        let sd_off = out.len();
        let sd_body = b"sss\x00\x00\x00\x00";
        let sd_sz = ACDS_SEG_HEADER_LEN + sd_body.len();
        write_seg_header(&mut out, *b"schdat", 2, 0, u32::try_from(sd_sz).unwrap(), 0);
        out.extend_from_slice(sd_body);
        segs.push(Some(BuiltSeg {
            offset: sd_off,
            size: sd_sz,
        }));

        // seg 3: schidx with 10k schemas
        let si_off = out.len();
        let mut si_body = Vec::with_capacity(8 + num_schemas * 12);
        si_body.extend_from_slice(&u32::try_from(num_schemas).unwrap().to_le_bytes());
        si_body.extend_from_slice(&0_u32.to_le_bytes());
        for i in 0..num_schemas {
            si_body.extend_from_slice(&u32::try_from(i).unwrap().to_le_bytes());
            si_body.extend_from_slice(&2_u32.to_le_bytes());
            si_body.extend_from_slice(&0_u32.to_le_bytes());
        }
        let si_sz = ACDS_SEG_HEADER_LEN + si_body.len();
        write_seg_header(&mut out, *b"schidx", 3, 0, u32::try_from(si_sz).unwrap(), 0);
        out.extend_from_slice(&si_body);
        segs.push(Some(BuiltSeg {
            offset: si_off,
            size: si_sz,
        }));

        // seg 4: datidx with 10k entries referencing a missing schema ID
        let di_off = out.len();
        let mut di_body = Vec::with_capacity(8 + num_records * 12);
        di_body.extend_from_slice(&u32::try_from(num_records).unwrap().to_le_bytes());
        di_body.extend_from_slice(&0_u32.to_le_bytes());
        for _ in 0..num_records {
            di_body.extend_from_slice(&1_u32.to_le_bytes());
            di_body.extend_from_slice(&0_u32.to_le_bytes());
            di_body.extend_from_slice(&0xDEAD_0000_u32.to_le_bytes());
        }
        let di_sz = ACDS_SEG_HEADER_LEN + di_body.len();
        write_seg_header(&mut out, *b"datidx", 4, 0, u32::try_from(di_sz).unwrap(), 0);
        out.extend_from_slice(&di_body);
        segs.push(Some(BuiltSeg {
            offset: di_off,
            size: di_sz,
        }));

        // seg 5: segidx
        let sg_off = out.len();
        let total_segs = segs.len() + 1;
        let sg_sz = ACDS_SEG_HEADER_LEN + total_segs * 12;
        segs.push(Some(BuiltSeg {
            offset: sg_off,
            size: sg_sz,
        }));
        write_seg_header(&mut out, *b"segidx", 5, 0, u32::try_from(sg_sz).unwrap(), 0);
        for seg in &segs {
            match seg {
                Some(s) => {
                    out.extend_from_slice(&u64::try_from(s.offset).unwrap().to_le_bytes());
                    out.extend_from_slice(&u32::try_from(s.size).unwrap().to_le_bytes());
                }
                None => out.extend_from_slice(&[0_u8; 12]),
            }
        }
        let fsz = u32::try_from(out.len()).unwrap();
        out[0..4].copy_from_slice(&ACDS_HEADER_SIG.to_le_bytes());
        out[4..8].copy_from_slice(&128_u32.to_le_bytes());
        out[12..16].copy_from_slice(&2_u32.to_le_bytes());
        out[20..24].copy_from_slice(&1_u32.to_le_bytes());
        out[24..32].copy_from_slice(&u64::try_from(sg_off).unwrap().to_le_bytes());
        out[32..36].copy_from_slice(&u32::try_from(total_segs).unwrap().to_le_bytes());
        out[36..40].copy_from_slice(&3_u32.to_le_bytes());
        out[40..44].copy_from_slice(&4_u32.to_le_bytes());
        out[52..56].copy_from_slice(&fsz.to_le_bytes());

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&out, &arena, &DecodePolicy::default()).unwrap();
        // O(N + M) budget: would be exceeded by orders of magnitude under linear scan.
        let work = WorkBudget::new(num_schemas * 2 + num_records * 2 + 64);
        let mut losses = Vec::new();
        let storage = parse_acds(&ctx, &out, &work, &mut losses).unwrap().unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(storage.records.len(), num_records);
        assert_eq!(
            storage.other_records.get("schema-3735879680").copied(),
            Some(num_records)
        );
        ctx.finish_session().unwrap();
    }
}
