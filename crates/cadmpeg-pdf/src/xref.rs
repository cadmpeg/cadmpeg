// SPDX-License-Identifier: Apache-2.0
//! ISO 32000-1 §7.5.4 / §7.5.8 cross-reference table, cross-reference stream,
//! hybrid `/XRefStm`, incremental `/Prev` chain, and damaged-table scan rebuild.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use memchr::memmem;

use crate::filters::{apply_filters, extract_filter_pipeline};
use crate::lex::{is_ws, parse_u32_ascii, relative_child, Lexer};
use crate::object::{dict_has_name, PdfDict, PdfObj, PdfObjId};

/// Maximum `/Prev` incremental update hops allowed before stopping.
// resource-cap: MAX_XREF_CHAIN = 2
const MAX_XREF_CHAIN: usize = 4_096;

/// Maximum cross-reference entries accepted from one PDF file.
// resource-cap: MAX_XREF_ENTRIES = 2
const MAX_XREF_ENTRIES: usize = 1_048_576;

/// Tail window checked first for `startxref`.
const STARTXREF_TAIL_WINDOW: usize = 65_536;

/// Bytes read after a `startxref` keyword for the offset it states.
const STARTXREF_OFFSET_WINDOW: usize = 64;

/// Maximum indirect objects indexed during a damaged-file fallback scan.
// resource-cap: MAX_REBUILD_OBJECTS = 2
const MAX_REBUILD_OBJECTS: usize = 262_144;

/// Location of an indirect object in the PDF cross-reference map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XrefEntry {
    /// Free object entry (reusable/deleted slot).
    Free { generation: u32 },
    /// Uncompressed indirect object starting at byte offset `offset`.
    InUse { offset: usize, generation: u32 },
    /// Compressed object stored inside object stream `objstm_num` at `index`.
    Compressed { objstm_num: u32, index: u32 },
}

/// Merged cross-reference table and trailer dictionaries (newest first).
#[derive(Debug, Clone)]
pub(crate) struct XrefTable {
    /// Map from object number to the winning (most recent) entry.
    pub(crate) entries: BTreeMap<u32, XrefEntry>,
    /// Merged trailer dictionary (newest entries win).
    pub(crate) trailer: PdfDict,
    /// True when the table was reconstructed by scanning the file body.
    pub(crate) rebuilt_by_scan: bool,
}

impl XrefTable {
    /// Parses the cross-reference chain starting at the last `startxref`, falling
    /// back to a bounded object scan when the table is missing or damaged.
    pub(crate) fn load<'a>(
        ctx: &DecodeContext<'a>,
        root: View<'a>,
        header_offset: usize,
        budget: &WorkBudget,
    ) -> Self {
        let bytes = root.window();
        // Objects after the last `startxref` mean an update whose table is
        // missing, so the table found there is out of date.
        if let Some(start_offset) =
            find_last_startxref(bytes).filter(|_| !has_unindexed_tail(bytes))
        {
            if let Ok(table) = load_chain(ctx, root, start_offset, budget) {
                if !table.entries.is_empty() {
                    return table;
                }
            }
        }
        rebuild_by_scan(bytes, header_offset, budget)
    }

    /// Rebuilds the cross-reference map by scanning for `N G obj` headers.
    pub(crate) fn rebuild(bytes: &[u8], header_offset: usize, budget: &WorkBudget) -> Self {
        rebuild_by_scan(bytes, header_offset, budget)
    }

    /// Returns the winning entry for object number `obj_num`.
    pub(crate) fn get(&self, obj_num: u32) -> Option<XrefEntry> {
        self.entries.get(&obj_num).copied()
    }

    /// Returns the `/Root` catalog reference from the merged trailer, if any.
    pub(crate) fn root_ref(&self) -> Option<PdfObjId> {
        self.trailer
            .get(b"Root".as_slice())
            .and_then(PdfObj::as_ref)
    }

    /// Returns the `/Encrypt` dictionary object or reference from the merged trailer.
    pub(crate) fn encrypt_entry(&self) -> Option<&PdfObj> {
        self.trailer.get(b"Encrypt".as_slice())
    }

    /// Returns the first trailer `/ID` byte string, if present.
    pub(crate) fn file_id(&self) -> Option<&[u8]> {
        self.trailer
            .get(b"ID".as_slice())
            .and_then(PdfObj::as_array)
            .and_then(|arr| arr.first())
            .and_then(PdfObj::as_str_bytes)
    }
}

/// True when an indirect object ends after the last `startxref` keyword.
fn has_unindexed_tail(bytes: &[u8]) -> bool {
    memmem::rfind(bytes, b"startxref")
        .and_then(|at| bytes.get(at..))
        .is_some_and(|tail| memmem::find(tail, b"endobj").is_some())
}

/// Locates the numeric byte offset from the final `startxref` marker before EOF.
pub(crate) fn find_last_startxref(bytes: &[u8]) -> Option<usize> {
    let tail_start = if bytes.len() > STARTXREF_TAIL_WINDOW {
        bytes.len().abs_diff(STARTXREF_TAIL_WINDOW)
    } else {
        0
    };
    if let Some(val) = find_startxref_in(bytes, tail_start) {
        return Some(val);
    }
    if tail_start > 0 {
        return find_startxref_in(bytes, 0);
    }
    None
}

fn find_startxref_in(bytes: &[u8], start: usize) -> Option<usize> {
    let slice = bytes.get(start..)?;
    let finder = memmem::FinderRev::new(b"startxref");
    let mut end = slice.len();
    while let Some(rel) = finder.rfind(slice.get(..end)?) {
        let abs = start.checked_add(rel)?;
        let after = abs.checked_add(9)?;
        let window = after.checked_add(STARTXREF_OFFSET_WINDOW)?;
        let mut lex = Lexer::new(bytes.get(..window).unwrap_or(bytes), after);
        if let Some(tok) = lex.read_token() {
            if let Ok(offset) = std::str::from_utf8(tok).ok()?.parse::<usize>() {
                if offset < bytes.len() {
                    return Some(offset);
                }
            }
        }
        end = rel;
    }
    None
}

fn load_chain<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    initial_offset: usize,
    budget: &WorkBudget,
) -> Result<XrefTable, CodecError> {
    let bytes = root.window();
    let mut entries = BTreeMap::new();
    let mut trailer = PdfDict::new();
    let mut visited = BTreeSet::new();
    let mut current = Some(initial_offset);

    while let Some(offset) = current {
        if visited.len() >= MAX_XREF_CHAIN || !visited.insert(offset) {
            break;
        }
        if !budget.charge() {
            break;
        }
        let mut lex = Lexer::new(bytes, offset);
        lex.skip_ws_and_comments();
        // One section at a time: merging costs the section, not the chain.
        let mut section = BTreeMap::new();
        let next_trailer = if lex.eat_keyword(b"xref") {
            let section_trailer = parse_xref_table_section(bytes, &mut lex, &mut section, budget)?;
            // Hybrid PDFs attach a supplemental cross-reference stream via `/XRefStm`.
            // Per ISO 32000-1 §7.5.8.4, the table marks compressed objects free, so
            // `/XRefStm` fills both missing slots and `Free` placeholders in the same
            // update without overriding an `InUse` table entry or a newer update.
            if let Some(stm_off) = section_trailer
                .get(b"XRefStm".as_slice())
                .and_then(PdfObj::as_usize)
            {
                if stm_off < bytes.len() && visited.insert(stm_off) {
                    let mut stm_entries = BTreeMap::new();
                    let mut stm_lex = Lexer::new(bytes, stm_off);
                    if let Ok(stm_trailer) =
                        parse_xref_stream_section(ctx, root, &mut stm_lex, &mut stm_entries, budget)
                    {
                        for (obj_num, stm_entry) in stm_entries {
                            match section.get(&obj_num) {
                                None => {
                                    section.insert(obj_num, stm_entry);
                                }
                                Some(XrefEntry::Free { .. })
                                    if matches!(
                                        stm_entry,
                                        XrefEntry::InUse { .. } | XrefEntry::Compressed { .. }
                                    ) =>
                                {
                                    section.insert(obj_num, stm_entry);
                                }
                                _ => {}
                            }
                        }
                        merge_trailer_older(&mut trailer, stm_trailer);
                    }
                }
            }
            section_trailer
        } else {
            parse_xref_stream_section(ctx, root, &mut lex, &mut section, budget)?
        };
        // The newer sections stand over this one.
        for (obj_num, entry) in section {
            entries.entry(obj_num).or_insert(entry);
        }
        if entries.len() > MAX_XREF_ENTRIES {
            return Err(CodecError::Malformed("xref entry limit exceeded".into()));
        }

        let prev = next_trailer
            .get(b"Prev".as_slice())
            .and_then(PdfObj::as_usize)
            .filter(|&off| off < bytes.len());
        merge_trailer_older(&mut trailer, next_trailer);
        current = prev;
    }

    Ok(XrefTable {
        entries,
        trailer,
        rebuilt_by_scan: false,
    })
}

fn merge_trailer_older(newest: &mut PdfDict, older: PdfDict) {
    for (k, v) in older {
        newest.entry(k).or_insert(v);
    }
}

fn parse_xref_table_section(
    bytes: &[u8],
    lex: &mut Lexer<'_>,
    entries: &mut BTreeMap<u32, XrefEntry>,
    budget: &WorkBudget,
) -> Result<PdfDict, CodecError> {
    loop {
        lex.skip_ws_and_comments();
        if lex.eat_keyword(b"trailer") {
            break;
        }
        let first = lex
            .read_token()
            .and_then(parse_u32_ascii)
            .ok_or_else(|| CodecError::Malformed("expected xref subsection start".into()))?;
        let count = lex
            .read_token()
            .and_then(parse_u32_ascii)
            .ok_or_else(|| CodecError::Malformed("expected xref subsection count".into()))?;

        for i in 0..count {
            if !budget.charge() || entries.len() >= MAX_XREF_ENTRIES {
                return Err(CodecError::Malformed("xref entry limit exceeded".into()));
            }
            let obj_num = first
                .checked_add(i)
                .ok_or_else(|| CodecError::Malformed("xref object number overflow".into()))?;
            let off_tok = lex
                .read_token()
                .ok_or_else(|| CodecError::Malformed("expected xref entry offset".into()))?;
            let gen_tok = lex
                .read_token()
                .ok_or_else(|| CodecError::Malformed("expected xref entry generation".into()))?;
            let flag_tok = lex
                .read_token()
                .ok_or_else(|| CodecError::Malformed("expected xref entry flag".into()))?;
            let generation = parse_u32_ascii(gen_tok)
                .ok_or_else(|| CodecError::Malformed("invalid xref generation".into()))?;
            match flag_tok {
                b"f" => {
                    entries
                        .entry(obj_num)
                        .or_insert(XrefEntry::Free { generation });
                }
                b"n" => {
                    let offset = std::str::from_utf8(off_tok)
                        .ok()
                        .and_then(|s| s.parse::<usize>().ok())
                        .ok_or_else(|| CodecError::Malformed("invalid xref byte offset".into()))?;
                    if offset < bytes.len() {
                        entries
                            .entry(obj_num)
                            .or_insert(XrefEntry::InUse { offset, generation });
                    } else {
                        entries
                            .entry(obj_num)
                            .or_insert(XrefEntry::Free { generation });
                    }
                }
                _ => {
                    return Err(CodecError::Malformed("invalid xref entry kind".into()));
                }
            }
        }
    }

    let obj = lex.parse_object(budget)?;
    match obj {
        PdfObj::Dict(dict) => Ok(dict),
        _ => Err(CodecError::Malformed(
            "expected trailer dictionary after `trailer`".into(),
        )),
    }
}

fn parse_xref_stream_section<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    lex: &mut Lexer<'_>,
    entries: &mut BTreeMap<u32, XrefEntry>,
    budget: &WorkBudget,
) -> Result<PdfDict, CodecError> {
    let (_, obj) = lex.parse_indirect_object(budget)?;
    let PdfObj::Stream(stream_ref) = obj else {
        return Err(CodecError::Malformed(
            "expected cross-reference stream object".into(),
        ));
    };
    if !dict_has_name(&stream_ref.dict, b"Type", b"XRef") {
        return Err(CodecError::Malformed(
            "stream at startxref is not /Type /XRef".into(),
        ));
    }
    let body_len = stream_ref
        .body_len
        .ok_or_else(|| CodecError::Malformed("XRef stream lacks direct /Length".into()))?;
    let end = stream_ref
        .body_offset
        .checked_add(body_len)
        .ok_or_else(|| CodecError::Malformed("XRef stream end overflows input".into()))?;
    let bytes = root.window();
    let raw = relative_child(root, stream_ref.body_offset, end)
        .ok_or_else(|| CodecError::Malformed("XRef stream extends past EOF".into()))?;
    let filters = extract_filter_pipeline(&stream_ref.dict);
    let decoded = apply_filters(ctx, raw, &filters).map_err(|e| match e {
        crate::filters::FilterError::Unsupported(name) => {
            CodecError::malformed(format_args!("unsupported XRef filter `{name}`"))
        }
        crate::filters::FilterError::Codec(err) => err,
    })?;
    let decoded = decoded.window();

    let w_arr = stream_ref
        .dict
        .get(b"W".as_slice())
        .and_then(PdfObj::as_array)
        .ok_or_else(|| CodecError::Malformed("XRef stream missing /W array".into()))?;
    let [w0_obj, w1_obj, w2_obj] = w_arr else {
        return Err(CodecError::Malformed(
            "XRef stream /W must have 3 elements".into(),
        ));
    };
    let w0 = w0_obj
        .as_usize()
        .filter(|&w| w <= 8)
        .ok_or_else(|| CodecError::Malformed("invalid XRef /W[0]".into()))?;
    let w1 = w1_obj
        .as_usize()
        .filter(|&w| w <= 8)
        .ok_or_else(|| CodecError::Malformed("invalid XRef /W[1]".into()))?;
    let w2 = w2_obj
        .as_usize()
        .filter(|&w| w <= 8)
        .ok_or_else(|| CodecError::Malformed("invalid XRef /W[2]".into()))?;
    let entry_width = w0
        .checked_add(w1)
        .and_then(|v| v.checked_add(w2))
        .filter(|&w| w > 0)
        .ok_or_else(|| CodecError::Malformed("invalid XRef entry width".into()))?;

    let size = stream_ref
        .dict
        .get(b"Size".as_slice())
        .and_then(PdfObj::as_u32)
        .ok_or_else(|| CodecError::Malformed("XRef stream missing /Size".into()))?;
    let subsections: Vec<(u32, u32)> = match stream_ref
        .dict
        .get(b"Index".as_slice())
        .and_then(PdfObj::as_array)
    {
        Some(idx_arr) if idx_arr.len().is_multiple_of(2) => {
            let mut pairs = Vec::new();
            pairs.try_reserve_exact(idx_arr.len() / 2).map_err(|_| {
                CodecError::Malformed("XRef /Index buffer allocation failed".into())
            })?;
            for [start_obj, count_obj] in idx_arr.as_chunks::<2>().0 {
                let start = start_obj
                    .as_u32()
                    .ok_or_else(|| CodecError::Malformed("invalid XRef /Index start".into()))?;
                let count = count_obj
                    .as_u32()
                    .ok_or_else(|| CodecError::Malformed("invalid XRef /Index count".into()))?;
                pairs.push((start, count));
            }
            pairs
        }
        Some(_) => {
            return Err(CodecError::Malformed(
                "XRef stream /Index must contain an even number of integers".into(),
            ));
        }
        None => vec![(0, size)],
    };

    let mut cursor: usize = 0;
    for (start, count) in subsections {
        for i in 0..count {
            if !budget.charge() || entries.len() >= MAX_XREF_ENTRIES {
                return Err(CodecError::Malformed(
                    "XRef stream entry limit exceeded".into(),
                ));
            }
            let obj_num = start
                .checked_add(i)
                .ok_or_else(|| CodecError::Malformed("XRef object number overflow".into()))?;
            let row_end = cursor
                .checked_add(entry_width)
                .ok_or_else(|| CodecError::Malformed("XRef stream offset overflow".into()))?;
            let row = decoded
                .get(cursor..row_end)
                .ok_or_else(|| CodecError::Malformed("truncated XRef stream row".into()))?;
            cursor = row_end;

            let f0 = if w0 == 0 {
                1_u64
            } else {
                let f0_bytes = row
                    .get(..w0)
                    .ok_or_else(|| CodecError::Malformed("truncated XRef row type field".into()))?;
                read_be_u64(f0_bytes)?
            };
            let f1_end = w0
                .checked_add(w1)
                .ok_or_else(|| CodecError::Malformed("XRef field overflow".into()))?;
            let f1_bytes = row
                .get(w0..f1_end)
                .ok_or_else(|| CodecError::Malformed("truncated XRef row field 1".into()))?;
            let f2_bytes = row
                .get(f1_end..)
                .ok_or_else(|| CodecError::Malformed("truncated XRef row field 2".into()))?;
            let f1 = read_be_u64(f1_bytes)?;
            let f2 = read_be_u64(f2_bytes)?;

            match f0 {
                0 => {
                    let generation = u32::try_from(f2).unwrap_or(0);
                    entries
                        .entry(obj_num)
                        .or_insert(XrefEntry::Free { generation });
                }
                1 => {
                    let generation = u32::try_from(f2).unwrap_or(0);
                    if let Ok(offset) = usize::try_from(f1) {
                        if offset < bytes.len() {
                            entries
                                .entry(obj_num)
                                .or_insert(XrefEntry::InUse { offset, generation });
                        } else {
                            entries
                                .entry(obj_num)
                                .or_insert(XrefEntry::Free { generation });
                        }
                    }
                }
                2 => {
                    if let (Ok(objstm_num), Ok(index)) = (u32::try_from(f1), u32::try_from(f2)) {
                        entries
                            .entry(obj_num)
                            .or_insert(XrefEntry::Compressed { objstm_num, index });
                    }
                }
                _ => {
                    // ISO 32000-1 §7.5.8.3: unknown types behave as references to the null object.
                }
            }
        }
    }

    Ok(stream_ref.dict)
}

fn read_be_u64(slice: &[u8]) -> Result<u64, CodecError> {
    if slice.len() > 8 {
        return Err(CodecError::Malformed(
            "XRef field wider than 8 bytes".into(),
        ));
    }
    let mut val: u64 = 0;
    for &byte in slice {
        val = (val << 8) | u64::from(byte);
    }
    Ok(val)
}

fn rebuild_by_scan(bytes: &[u8], header_offset: usize, budget: &WorkBudget) -> XrefTable {
    let mut entries = BTreeMap::new();
    let mut trailer = PdfDict::new();
    let finder = memmem::Finder::new(b"obj");
    let mut cursor = header_offset;

    while let Some(rel) = finder.find(bytes.get(cursor..).unwrap_or(&[])) {
        if entries.len() >= MAX_REBUILD_OBJECTS || !budget.charge() {
            break;
        }
        let Some(kw_pos) = cursor.checked_add(rel) else {
            break;
        };
        let Some(after_kw) = kw_pos.checked_add(3) else {
            break;
        };
        cursor = after_kw;
        if let Some(&prev) = bytes.get(..kw_pos).and_then(<[u8]>::last) {
            if !is_ws(prev) {
                continue;
            }
        }
        if let Some(&next) = bytes.get(after_kw) {
            if !is_ws(next) && !matches!(next, b'<' | b'[' | b'(' | b'/') {
                continue;
            }
        }
        if let Some(((obj_num, gen_num), start_off)) = parse_preceding_obj_header(bytes, kw_pos) {
            // Later occurrences of the same object number overwrite earlier ones.
            entries.insert(
                obj_num,
                XrefEntry::InUse {
                    offset: start_off,
                    generation: gen_num,
                },
            );
            // Skip past stream body when a direct `/Length` is available to avoid scanning inside binary data.
            let mut lex = Lexer::new(bytes, start_off);
            if let Ok((_, PdfObj::Stream(s))) = lex.parse_indirect_object(budget) {
                if dict_has_name(&s.dict, b"Type", b"XRef") {
                    merge_trailer_newer(&mut trailer, s.dict.clone());
                }
                if let Some(len) = s.body_len {
                    if let Some(end) = s.body_offset.checked_add(len) {
                        if end > cursor {
                            cursor = end;
                        }
                    }
                }
            }
        }
    }

    // Grab the latest `trailer << ... >>` dictionary if present.
    let trailer_finder = memmem::FinderRev::new(b"trailer");
    if let Some(pos) = trailer_finder.rfind(bytes) {
        let mut lex = Lexer::new(bytes, pos.checked_add(7).unwrap_or(bytes.len()));
        if let Ok(PdfObj::Dict(dict)) = lex.parse_object(budget) {
            merge_trailer_newer(&mut trailer, dict);
        }
    }

    XrefTable {
        entries,
        trailer,
        rebuilt_by_scan: true,
    }
}

fn merge_trailer_newer(dst: &mut PdfDict, src: PdfDict) {
    for (k, v) in src {
        dst.insert(k, v);
    }
}

fn parse_preceding_obj_header(bytes: &[u8], kw_pos: usize) -> Option<(PdfObjId, usize)> {
    let mut pos = kw_pos;
    while let Some((&last, rest)) = bytes.get(..pos).and_then(<[u8]>::split_last) {
        if !is_ws(last) {
            break;
        }
        pos = rest.len();
    }
    let (gen_num, before_gen) = read_u32_rev(bytes, pos)?;
    pos = before_gen;
    while let Some((&last, rest)) = bytes.get(..pos).and_then(<[u8]>::split_last) {
        if !is_ws(last) {
            break;
        }
        pos = rest.len();
    }
    let (obj_num, before_obj) = read_u32_rev(bytes, pos)?;
    if let Some(&prev) = bytes.get(..before_obj).and_then(<[u8]>::last) {
        if !is_ws(prev) {
            return None;
        }
    }
    Some(((obj_num, gen_num), before_obj))
}

fn read_u32_rev(bytes: &[u8], end: usize) -> Option<(u32, usize)> {
    let mut start = end;
    while let Some((&last, rest)) = bytes.get(..start).and_then(<[u8]>::split_last) {
        if !last.is_ascii_digit() {
            break;
        }
        start = rest.len();
    }
    if start == end {
        return None;
    }
    let val = parse_u32_ascii(bytes.get(start..end)?)?;
    Some((val, start))
}
