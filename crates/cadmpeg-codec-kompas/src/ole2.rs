// SPDX-License-Identifier: Apache-2.0
//! Legacy ASCON KOMPAS-3D OLE2 Compound File Binary (CFBF) property-set and
//! bounded header/stream metadata extraction.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compound::ledger::{stream_part, StreamLedger};
use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot, CompoundStreamEntry};
use cadmpeg_container::property_set::frame::{Dictionary, NamePadding, PropertySetStream, Section};
use cadmpeg_container::property_set::value::{
    code_page, Value, ValueHeader, CODE_PAGE_UTF16, CODE_PAGE_WIN1252, VT_LPSTR, VT_LPWSTR,
};
use cadmpeg_container::property_set::{
    is_user_pid, Fault, DOCUMENT_SUMMARY_INFORMATION, PID_APP_NAME, PID_AUTHOR, PID_CODE_PAGE,
    PID_COMMENTS, PID_COMPANY, PID_DICTIONARY, PID_KEYWORDS, PID_SUBJECT, PID_TITLE,
    SUMMARY_INFORMATION, USER_DEFINED_PROPERTIES,
};
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::KompasDocKind;
use crate::loss::KompasLossCode;
use crate::xml::{self, ExternalRef, KompasMetadata};

pub(crate) const SUMMARY_INFO_STREAM: &str = "\u{5}SummaryInformation";
pub(crate) const DOC_SUMMARY_INFO_STREAM: &str = "\u{5}DocumentSummaryInformation";

// resource-cap: MAX_OLE_STREAM_BYTES = 2
pub(crate) const MAX_OLE_STREAM_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_OLE_SCAN_BYTES = 2
const MAX_OLE_SCAN_BYTES: usize = 256 * 1024;

// resource-cap: MAX_OLE_SCAN_STREAMS = 4
const MAX_OLE_SCAN_STREAMS: usize = 32;

// resource-cap: MAX_OLE_STRINGS = 4
const MAX_OLE_STRINGS: usize = 4096;

/// Extracts document metadata, version, document kind, sheets, and external
/// `.m3d`/`.a3d`/`.cdw` references from a legacy KOMPAS-3D OLE2 CFBF container.
pub(crate) fn extract_ole2_metadata<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    ledger: &mut StreamLedger<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<KompasMetadata, CodecError> {
    let mut meta = KompasMetadata::default();

    // 1. Parse XML or structured text from `MetaProductInfo` and `MetaInfo` streams first.
    for stream_name in [
        "MetaProductInfo",
        "MetaProductInfo.xml",
        "MetaInfo",
        "MetaInfo.xml",
    ] {
        if let Some(entry) = snapshot.stream(stream_name) {
            if let Some(view) = read_bounded_stream(ctx, snapshot, entry, ledger)? {
                let bytes = view.window();
                if xml::looks_like_kompas_xml(bytes)
                    || bytes.iter().copied().find(|b| !b.is_ascii_whitespace()) == Some(b'<')
                {
                    match xml::parse_kompas_xml(ctx, bytes, stream_name) {
                        Ok(parsed) => meta.merge_from(parsed),
                        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => {
                            return Err(error);
                        }
                        Err(error) => {
                            losses.push(KompasLossCode::ManifestUnreadable.note(format!(
                                "OLE2 stream `{stream_name}` could not be parsed as XML: {error}"
                            )));
                            scan_binary_metadata(bytes, &mut meta);
                        }
                    }
                } else {
                    scan_binary_metadata(bytes, &mut meta);
                }
            }
        }
    }

    // 2. Parse OLE2 `\x05SummaryInformation` and `\x05DocumentSummaryInformation`.
    if let Some(entry) = snapshot.stream(SUMMARY_INFO_STREAM) {
        if let Some(view) = read_bounded_stream(ctx, snapshot, entry, ledger)? {
            if let Err(reason) = parse_ole_property_stream(view, &mut meta) {
                losses.push(KompasLossCode::MetadataUnreadable.note(format!(
                    "OLE2 `{SUMMARY_INFO_STREAM}` could not be parsed ({reason})"
                )));
            }
        }
    }
    if let Some(entry) = snapshot.stream(DOC_SUMMARY_INFO_STREAM) {
        if let Some(view) = read_bounded_stream(ctx, snapshot, entry, ledger)? {
            if let Err(reason) = parse_ole_property_stream(view, &mut meta) {
                losses.push(KompasLossCode::MetadataUnreadable.note(format!(
                    "OLE2 `{DOC_SUMMARY_INFO_STREAM}` could not be parsed ({reason})"
                )));
            }
        }
    }

    // 3. Scan `FileHeader`, `Kompas*`, and primary model/drawing streams boundedly for
    // KOMPAS version strings, key-value metadata, sheets, and external `.m3d`/`.a3d`/`.cdw` paths.
    let mut scanned = 0usize;
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path();
        if path == SUMMARY_INFO_STREAM
            || path == DOC_SUMMARY_INFO_STREAM
            || path.eq_ignore_ascii_case("MetaInfo")
            || path.eq_ignore_ascii_case("MetaProductInfo")
            || !is_scannable_kompas_stream(path)
        {
            continue;
        }
        if scanned >= MAX_OLE_SCAN_STREAMS {
            meta.capped = true;
            break;
        }
        scanned = scanned
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("OLE2 stream scan count overflow"))?;
        if let Some(view) = read_bounded_stream(ctx, snapshot, stream, ledger)? {
            let slice = view.window();
            let cap = slice.len().min(MAX_OLE_SCAN_BYTES);
            if slice.len() > MAX_OLE_SCAN_BYTES {
                meta.capped = true;
            }
            scan_binary_metadata(&slice[..cap], &mut meta);
        }
    }

    // 4. Infer document kind from directory stream names if not stated in metadata.
    if meta.doc_kind.is_none() {
        meta.doc_kind = infer_doc_kind_from_ole2_directory(snapshot, &meta);
    }

    Ok(meta)
}

/// Checks whether a `\x05SummaryInformation` stream declares KOMPAS-3D / ASCON
/// as its authoring application.
pub(crate) fn summary_info_mentions_kompas(view: View<'_>) -> bool {
    let mut probe = KompasMetadata::default();
    if parse_ole_property_stream(view, &mut probe).is_err() {
        return false;
    }
    probe.application.as_deref().is_some_and(is_kompas_brand) || probe.kompas_version.is_some()
}

/// Checks whether a `FileHeader` or `MetaInfo` stream prefix carries explicit
/// KOMPAS-3D / ASCON signature markers.
pub(crate) fn stream_bytes_mention_kompas(bytes: &[u8]) -> bool {
    let cap = bytes.len().min(MAX_OLE_SCAN_BYTES);
    let window = &bytes[..cap];
    if xml::looks_like_kompas_xml(window) {
        return true;
    }
    if xml::contains_ci(window, b"kompas")
        || xml::contains_ci(window, b"ascon")
        || window
            .windows("КОМПАС".len())
            .any(|w| w == "КОМПАС".as_bytes())
    {
        return true;
    }
    // Check UTF-16LE encoding of "KOMPAS" / "ASCON".
    let utf16_kompas = b"K\0O\0M\0P\0A\0S\0";
    let utf16_ascon = b"A\0S\0C\0O\0N\0";
    window
        .windows(utf16_kompas.len())
        .any(|w| w == utf16_kompas)
        || window.windows(utf16_ascon.len()).any(|w| w == utf16_ascon)
}

pub(crate) fn is_kompas_brand(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("kompas")
        || lower.contains("ascon")
        || text.contains("КОМПАС")
        || text.contains("Компас")
        || text.contains("АСКОН")
}

pub(crate) fn infer_doc_kind_from_ole2_directory(
    snapshot: &CompoundSnapshot<'_>,
    meta: &KompasMetadata,
) -> Option<KompasDocKind> {
    if let Some(kind) = meta.doc_kind {
        return Some(kind);
    }
    let has = |name: &str| snapshot.entry(name).is_some();
    if has("Drawing") || has("KompasDrawing") || has("Graphic") || has("Sheets") {
        return Some(KompasDocKind::Drawing);
    }
    if has("Assembly") || has("KompasAssembly") {
        return Some(KompasDocKind::Assembly);
    }
    if has("Part") || has("KompasPart") {
        return Some(KompasDocKind::Part);
    }
    if !meta.external_refs.is_empty() {
        return Some(KompasDocKind::Assembly);
    }
    if has("Model") || has("KompasModel") || has("C3D") {
        return Some(KompasDocKind::Part);
    }
    None
}

fn is_scannable_kompas_stream(path: &str) -> bool {
    let top = path.split('/').next().unwrap_or(path);
    [
        "FileHeader",
        "Kompas",
        "KompasHeader",
        "KompasDocument",
        "KompasModel",
        "KompasDrawing",
        "KompasPart",
        "KompasAssembly",
        "Kompas3D",
        "Model",
        "Part",
        "Assembly",
        "Drawing",
        "Graphic",
        "Stamp",
        "Sheets",
        "Document",
        "Header",
        "Links",
        "References",
    ]
    .iter()
    .any(|name| top.eq_ignore_ascii_case(name))
}

fn read_bounded_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    ledger: &mut StreamLedger<'a>,
) -> Result<Option<View<'a>>, CodecError> {
    if entry.logical_size() == 0 {
        return Ok(None);
    }
    let reason = match snapshot.open_bounded(ctx, entry, MAX_OLE_STREAM_BYTES)? {
        Ok(view) => return Ok(Some(view)),
        Err(reason) => reason,
    };
    let part = |bytes| stream_part("kompas", cadmpeg_ir::stream_name!("kompas:"), entry, bytes);
    let error = CodecError::NotImplemented(format!("OLE2 {reason}"));
    ledger.inventory(snapshot, entry, part, Some(&error))?;
    Ok(None)
}

fn parse_ole_property_stream(
    stream: View<'_>,
    meta: &mut KompasMetadata,
) -> Result<(), &'static str> {
    let header = PropertySetStream::read(stream).map_err(Fault::reason)?;
    for sec_entry in header.sections() {
        if sec_entry.fmtid != SUMMARY_INFORMATION
            && sec_entry.fmtid != DOCUMENT_SUMMARY_INFORMATION
            && sec_entry.fmtid != USER_DEFINED_PROPERTIES
        {
            continue;
        }
        let section = Section::read(stream, sec_entry.offset).map_err(Fault::reason)?;
        let code_page = read_code_page(&section).unwrap_or(CODE_PAGE_WIN1252);
        let dict_names = if sec_entry.fmtid == USER_DEFINED_PROPERTIES {
            read_dictionary(&section, code_page)
        } else {
            Vec::new()
        };

        for prop in section.properties() {
            if !is_user_pid(prop.id) {
                continue;
            }
            let Some(text_val) = read_string_property(&section, prop.offset, code_page) else {
                continue;
            };
            let Some(cleaned) = xml::clean_text(&text_val) else {
                continue;
            };
            if sec_entry.fmtid == SUMMARY_INFORMATION {
                match prop.id {
                    PID_TITLE => set_if_none(&mut meta.title, &cleaned),
                    PID_SUBJECT => set_if_none(&mut meta.subject, &cleaned),
                    PID_AUTHOR => set_if_none(&mut meta.author, &cleaned),
                    PID_KEYWORDS => set_if_none(&mut meta.keywords, &cleaned),
                    PID_COMMENTS => set_if_none(&mut meta.comments, &cleaned),
                    PID_APP_NAME => {
                        if let Some(ver) = extract_kompas_version(&cleaned) {
                            set_if_none(&mut meta.kompas_version, &ver);
                        }
                        set_if_none(&mut meta.application, &cleaned);
                    }
                    _ => {}
                }
            } else if sec_entry.fmtid == DOCUMENT_SUMMARY_INFORMATION {
                if prop.id == PID_COMPANY {
                    set_if_none(&mut meta.organization, &cleaned);
                }
            } else if sec_entry.fmtid == USER_DEFINED_PROPERTIES {
                if let Some((_, name)) = dict_names.iter().find(|(id, _)| *id == prop.id) {
                    apply_user_property(name, &cleaned, meta);
                }
            }
        }
    }
    Ok(())
}

fn read_code_page(section: &Section<'_>) -> Option<u16> {
    let entry = section.properties().find(|prop| prop.id == PID_CODE_PAGE)?;
    code_page(section.value_at(entry.offset).ok()?).ok()?
}

fn read_dictionary(section: &Section<'_>, code_page: u16) -> Vec<(u32, String)> {
    let Some(entry) = section.properties().find(|prop| prop.id == PID_DICTIONARY) else {
        return Vec::new();
    };
    let padding = if code_page == CODE_PAGE_UTF16 {
        NamePadding::Any
    } else {
        NamePadding::Packed
    };
    let Ok(view) = section.value_at(entry.offset) else {
        return Vec::new();
    };
    let Ok(entries) = Dictionary::read(view, code_page, padding) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, stored) in entries.take(256).flatten() {
        if let Ok(decoded) = stored.decode() {
            out.push((id, decoded));
        }
    }
    out
}

fn read_string_property(section: &Section<'_>, offset: u32, code_page: u16) -> Option<String> {
    let mut cursor = section.value_at(offset).ok()?;
    let header = ValueHeader::read(&mut cursor).ok()?;
    if header.type_code != VT_LPWSTR && header.type_code != VT_LPSTR {
        return None;
    }
    let val = Value::read(&mut cursor, header.type_code, code_page).ok()?;
    match val {
        Value::Text(stored) => stored.decode().ok(),
        _ => None,
    }
}

fn apply_user_property(name: &str, value: &str, meta: &mut KompasMetadata) {
    match name.trim().to_ascii_lowercase().as_str() {
        "designation" | "marking" | "partnumber" | "обозначение" => {
            set_if_none(&mut meta.designation, value);
        }
        "material" | "материал" => set_if_none(&mut meta.material, value),
        "mass" | "weight" | "масса" => set_if_none(&mut meta.mass, value),
        "density" | "плотность" => set_if_none(&mut meta.density, value),
        "organization" | "company" | "организация" => {
            set_if_none(&mut meta.organization, value);
        }
        "kompasversion" | "version" => set_if_none(&mut meta.kompas_version, value),
        "doctype" | "documenttype" if meta.doc_kind.is_none() => {
            meta.doc_kind = KompasDocKind::from_token(value);
        }
        _ => {}
    }
}

fn scan_binary_metadata(bytes: &[u8], meta: &mut KompasMetadata) {
    let budget = WorkBudget::new(MAX_OLE_STRINGS);
    let mut runs = Vec::new();
    collect_ascii_runs(bytes, &mut runs, &budget);
    collect_utf16le_runs(bytes, &mut runs, &budget);
    if budget.exhausted() {
        meta.capped = true;
    }

    for text in runs {
        if meta.kompas_version.is_none() {
            if let Some(ver) = extract_kompas_version(&text) {
                meta.kompas_version = Some(ver);
            }
        }
        if meta.application.is_none() && is_kompas_brand(&text) && text.len() <= 64 {
            meta.application = xml::clean_text(&text);
        }
        extract_key_value_fields(&text, meta);
        extract_kompas_file_refs(&text, meta);
        extract_sheet_tokens(&text, meta);
    }
}

fn collect_ascii_runs(bytes: &[u8], out: &mut Vec<String>, budget: &WorkBudget) {
    let mut start = None;
    for (idx, &b) in bytes.iter().enumerate() {
        if (0x20..=0x7e).contains(&b) {
            if start.is_none() {
                start = Some(idx);
            }
        } else if let Some(begin) = start.take() {
            if let Some(slice) = bytes.get(begin..idx).filter(|slice| slice.len() >= 4) {
                if !budget.charge() {
                    return;
                }
                if let Ok(text) = std::str::from_utf8(slice) {
                    out.push(text.to_owned());
                }
            }
        }
    }
    if let Some(begin) = start {
        if let Some(slice) = bytes.get(begin..).filter(|slice| slice.len() >= 4) {
            if budget.charge() {
                if let Ok(text) = std::str::from_utf8(slice) {
                    out.push(text.to_owned());
                }
            }
        }
    }
}

fn collect_utf16le_runs(bytes: &[u8], out: &mut Vec<String>, budget: &WorkBudget) {
    for phase in 0..2 {
        let mut current = String::new();
        for pair in bytes.get(phase..).unwrap_or(&[]).chunks_exact(2) {
            let Some(unit) = View::u16_le_at(pair, 0) else {
                continue;
            };
            if (0x0020..=0x007e).contains(&unit) || (0x0410..=0x044f).contains(&unit) {
                if let Some(ch) = char::from_u32(u32::from(unit)) {
                    current.push(ch);
                }
            } else if current.chars().count() >= 4 {
                if !budget.charge() {
                    return;
                }
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
        if current.chars().count() >= 4 && budget.charge() {
            out.push(current);
        }
    }
}

fn extract_kompas_version(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let idx = lower.find("kompas-3d").or_else(|| lower.find("kompas"))?;
    let rest = &text[idx..];
    for token in rest.split(|ch: char| ch.is_ascii_whitespace() || ch == ';' || ch == ',') {
        let candidate = token
            .trim()
            .trim_start_matches(['v', 'V'])
            .trim_end_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '.');
        if !candidate.is_empty()
            && candidate.len() <= 24
            && candidate.as_bytes()[0].is_ascii_digit()
            && candidate
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
        {
            return Some(format!("V{candidate}"));
        }
    }
    None
}

fn extract_key_value_fields(text: &str, meta: &mut KompasMetadata) {
    let Some((raw_key, raw_val)) = text.split_once('=') else {
        return;
    };
    let key = raw_key.trim().to_ascii_lowercase();
    let val = raw_val.trim();
    if val.is_empty() || val.len() > 256 {
        return;
    }
    match key.as_str() {
        "title" | "name" | "documentname" => set_if_none(&mut meta.title, val),
        "designation" | "marking" => set_if_none(&mut meta.designation, val),
        "author" | "creator" => set_if_none(&mut meta.author, val),
        "organization" | "company" => set_if_none(&mut meta.organization, val),
        "material" => set_if_none(&mut meta.material, val),
        "mass" => set_if_none(&mut meta.mass, val),
        "density" => set_if_none(&mut meta.density, val),
        "doctype" | "documenttype" if meta.doc_kind.is_none() => {
            meta.doc_kind = KompasDocKind::from_token(val);
        }
        "version" | "kompasversion" => set_if_none(&mut meta.kompas_version, val),
        _ => {}
    }
}

fn extract_kompas_file_refs(text: &str, meta: &mut KompasMetadata) {
    let lower = text.to_ascii_lowercase();
    for ext in [".m3d", ".a3d", ".cdw"] {
        let mut search = 0_usize;
        while let Some(pos) = lower.get(search..).and_then(|tail| tail.find(ext)) {
            let Some(ext_start) = search.checked_add(pos) else {
                break;
            };
            let Some(ext_end) = ext_start.checked_add(ext.len()) else {
                break;
            };
            let boundary_ok = text
                .as_bytes()
                .get(ext_end)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_' && *b != b'-');
            if boundary_ok {
                if let Some(prefix) = text.get(..ext_start) {
                    let start = prefix
                        .rfind(|ch: char| {
                            matches!(
                                ch,
                                '"' | '\'' | '<' | '>' | '|' | ';' | ',' | '?' | '*' | '\t' | '='
                            )
                        })
                        .map_or(0, |idx| idx.checked_add(1).unwrap_or(ext_start));
                    if let Some(candidate) = text.get(start..ext_end).map(str::trim) {
                        if candidate.len() > ext.len() && candidate.len() <= 512 {
                            meta.push_external_ref(ExternalRef {
                                path: candidate.to_owned(),
                                name: None,
                                designation: None,
                                kind: xml::kind_from_path(candidate),
                            });
                        }
                    }
                }
            }
            search = ext_end;
        }
    }
}

fn extract_sheet_tokens(text: &str, meta: &mut KompasMetadata) {
    let trimmed = text.trim();
    if is_sheet_label(trimmed) {
        meta.push_sheet(trimmed);
    }
}

fn is_sheet_label(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let rest = if let Some(after) = lower.strip_prefix("sheet") {
        after
    } else if let Some(after) = text.strip_prefix("Лист") {
        after
    } else {
        return false;
    };
    let rest = rest.trim_start_matches([' ', '_', '-', '#']);
    !rest.is_empty() && rest.len() <= 16 && rest.bytes().all(|b| b.is_ascii_digit())
}

fn set_if_none(slot: &mut Option<String>, value: &str) {
    if slot.is_none() {
        *slot = xml::clean_text(value);
    }
}

#[cfg(test)]
mod tests {
    use super::read_code_page;
    use cadmpeg_container::property_set::frame::Section;
    use cadmpeg_core::decode::View;

    fn stated(value: [u8; 8]) -> Option<u16> {
        // A section of one property: the code page, at offset 16.
        let mut bytes = Vec::new();
        for word in [24_u32, 1, 1, 16] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&value);
        read_code_page(&Section::read(View::over_retained(&bytes), 0).expect("section"))
    }

    #[test]
    fn the_code_page_is_the_two_byte_integer_of_the_property_set() {
        // 65001 does not fit a signed two-byte integer and is stored as -535.
        assert_eq!(stated([2, 0, 0, 0, 0xe9, 0xfd, 0, 0]), Some(65001));
        // A four-byte integer states no code page.
        assert_eq!(stated([3, 0, 0, 0, 0xe3, 0x04, 0, 0]), None);
    }
}
