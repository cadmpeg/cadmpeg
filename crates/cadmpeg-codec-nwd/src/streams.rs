// SPDX-License-Identifier: Apache-2.0
//! Bounded Autodesk Navisworks body scanning, embedded zlib stream probing,
//! subsystem marker classification, publish metadata extraction, and read-only
//! protection/expiry flag reporting.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_container::compression::{inflate_zlib_member_probe, ZlibMemberProbe};
use cadmpeg_container::property_set::frame::{PropertySetStream, Section};
use cadmpeg_container::property_set::value::{Value, ValueHeader, CODE_PAGE_WIN1252, VT_LPSTR};
use cadmpeg_container::property_set::{
    PID_AUTHOR, PID_CODE_PAGE, PID_COMMENTS, PID_KEYWORDS, PID_SUBJECT, PID_TITLE,
    SUMMARY_INFORMATION,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::NwdLossCode;

// resource-cap: MAX_CONTAINER_WORK = 4
pub(crate) const MAX_CONTAINER_WORK: usize = 256 * 1024;

// resource-cap: MAX_BODY_SCAN_BYTES = 2
const MAX_BODY_SCAN_BYTES: usize = 16 * 1024 * 1024;

// resource-cap: MAX_ZLIB_STREAMS = 2
const MAX_ZLIB_STREAMS: usize = 128;

// resource-cap: MAX_ZLIB_INSPECT_BYTES = 2
const MAX_ZLIB_INSPECT_BYTES: usize = 256 * 1024;

// resource-cap: MAX_METADATA_VALUE_CHARS = 1
const MAX_METADATA_VALUE_CHARS: usize = 256;

// resource-cap: MAX_UTF16_LINE_CHARS = 1
const MAX_UTF16_LINE_CHARS: usize = MAX_METADATA_VALUE_CHARS + 64;

// resource-cap: MAX_UTF16_SCAN_BYTES = 2
const MAX_UTF16_SCAN_BYTES: usize = 256 * 1024;

// resource-cap: MAX_OLE_PROPERTIES = 2
const MAX_OLE_PROPERTIES: usize = 64;

/// Subsystem markers detected across raw body segments and inflated zlib streams.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubsystemFlags(u8);

impl SubsystemFlags {
    const SCENE_GRAPH: u8 = 1 << 0;
    const GEOMETRY: u8 = 1 << 1;
    const VIEWPOINTS: u8 = 1 << 2;
    const CLASH_TESTS: u8 = 1 << 3;
    const PROPERTY_TABLES: u8 = 1 << 4;
    const CACHE_MARKERS: u8 = 1 << 5;
    const PUBLISH_MARKERS: u8 = 1 << 6;

    pub(crate) const fn has_scene_graph(self) -> bool {
        (self.0 & Self::SCENE_GRAPH) != 0
    }

    pub(crate) const fn has_geometry(self) -> bool {
        (self.0 & Self::GEOMETRY) != 0
    }

    pub(crate) const fn has_viewpoints(self) -> bool {
        (self.0 & Self::VIEWPOINTS) != 0
    }

    pub(crate) const fn has_clash_tests(self) -> bool {
        (self.0 & Self::CLASH_TESTS) != 0
    }

    pub(crate) const fn has_property_tables(self) -> bool {
        (self.0 & Self::PROPERTY_TABLES) != 0
    }

    pub(crate) const fn has_cache_markers(self) -> bool {
        (self.0 & Self::CACHE_MARKERS) != 0
    }

    pub(crate) const fn has_publish_markers(self) -> bool {
        (self.0 & Self::PUBLISH_MARKERS) != 0
    }

    fn set(&mut self, bit: u8) {
        self.0 |= bit;
    }

    fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Document publish metadata and read-only protection/lifecycle flags.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct PublishMetadata {
    pub(crate) title: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) publisher: Option<String>,
    pub(crate) copyright: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) published_for: Option<String>,
    pub(crate) comments: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) source_file: Option<String>,
    pub(crate) password_protected: bool,
    pub(crate) display_at_password: Option<bool>,
    pub(crate) expiry_date: Option<String>,
    pub(crate) may_be_resaved: Option<bool>,
    pub(crate) prevent_property_export: Option<bool>,
}

/// One validated embedded RFC 1950 zlib stream discovered in the container body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZlibStreamRecord {
    pub(crate) offset: usize,
    pub(crate) compressed_len: usize,
    pub(crate) uncompressed_len: usize,
    pub(crate) header_hex: String,
    pub(crate) role: ContainerRole,
    pub(crate) label: &'static str,
}

/// One raw uncompressed body segment located outside validated zlib streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawSegmentRecord {
    pub(crate) offset: usize,
    pub(crate) len: usize,
    pub(crate) role: ContainerRole,
    pub(crate) label: &'static str,
}

/// Aggregated result of bounded body, zlib stream, marker, and metadata analysis.
#[derive(Debug, Default)]
pub(crate) struct StreamScanResult {
    pub(crate) body_len: usize,
    pub(crate) zlib_streams: Vec<ZlibStreamRecord>,
    pub(crate) raw_segments: Vec<RawSegmentRecord>,
    pub(crate) subsystems: SubsystemFlags,
    pub(crate) metadata: PublishMetadata,
    pub(crate) scan_capped: bool,
    pub(crate) corrupt_zlib_candidates: usize,
}

const SCENE_GRAPH_MARKERS: &[&[u8]] = &[
    b"LcOaPartition",
    b"LcOaNode",
    b"SceneGraph",
    b"ModelHierarchy",
    b"LogicalHierarchy",
];

const GEOMETRY_MARKERS: &[&[u8]] = &[
    b"LcOaGeometry",
    b"LcOaFragment",
    b"FragStream",
    b"FacetedGeometry",
    b"MeshData",
];

const VIEWPOINT_MARKERS: &[&[u8]] = &[
    b"LcOpViewpoint",
    b"SavedViewpoints",
    b"Viewpoints",
    b"LcOpAnimation",
    b"Redline",
];

const CLASH_MARKERS: &[&[u8]] = &[
    b"LcClTest",
    b"ClashDetective",
    b"ClashTests",
    b"ClashResults",
];

const PROPERTY_MARKERS: &[&[u8]] = &[
    b"LcOaProperty",
    b"LcOaAttribute",
    b"PropertyTable",
    b"PropertyCategories",
];

const CACHE_MARKERS: &[&[u8]] = &[b"LcNwc", b"LcOaNwc", b"CacheValidity", b"NavisworksCache"];

const PUBLISH_MARKERS: &[&[u8]] = &[
    b"LcOpPublish",
    b"PublishHeader",
    b"PublishInfo",
    b"NavisworksPublish",
];

/// Scans the container body under `WorkBudget` and `DecodeContext` bounds.
pub(crate) fn scan_body(
    ctx: &DecodeContext<'_>,
    payload_view: View<'_>,
    body_offset: usize,
    expects_zlib: bool,
    summary_info_bytes: Option<&[u8]>,
    publish_info_bytes: Option<&[u8]>,
    losses: &mut Vec<LossNote>,
) -> Result<StreamScanResult, CodecError> {
    let full = payload_view.window();
    let body_start = body_offset.min(full.len());
    let total_body_len = full.get(body_start..).map_or(0, <[u8]>::len);
    let scan_len = total_body_len.min(MAX_BODY_SCAN_BYTES);
    let scan_end = body_start
        .checked_add(scan_len)
        .ok_or_else(|| CodecError::Malformed("Navisworks body offset overflows".to_owned()))?;

    let budget_floor = scan_len
        .checked_mul(2)
        .ok_or_else(|| CodecError::Malformed("Navisworks work budget overflows".to_owned()))?;
    let work = WorkBudget::new(MAX_CONTAINER_WORK.max(budget_floor));
    let mut result = StreamScanResult {
        body_len: total_body_len,
        scan_capped: total_body_len > MAX_BODY_SCAN_BYTES,
        ..StreamScanResult::default()
    };

    if let Some(ole_bytes) = summary_info_bytes {
        parse_ole_summary_information(ole_bytes, &mut result.metadata);
    }
    if let Some(pub_bytes) = publish_info_bytes {
        scan_slice_markers(pub_bytes, &mut result.subsystems);
        extract_ascii_metadata(pub_bytes, &mut result.metadata);
        extract_utf16le_metadata(pub_bytes, &mut result.metadata);
    }

    let mut cursor = body_start;
    let mut raw_start = body_start;

    while cursor < scan_end {
        if !work.charge() {
            result.scan_capped = true;
            break;
        }

        let remaining = &full[cursor..scan_end];
        if remaining.len() >= 6 && is_candidate_zlib_header(remaining[0], remaining[1]) {
            if result.zlib_streams.len() >= MAX_ZLIB_STREAMS {
                result.scan_capped = true;
                break;
            }
            if let Some(slice_view) = payload_view.child(cursor, scan_end) {
                match inflate_zlib_member_probe(ctx, slice_view, ExpandSpec::Unknown)? {
                    ZlibMemberProbe::Ok { inflated, consumed } if consumed >= 6 => {
                        if cursor > raw_start {
                            record_raw_segment(full, raw_start, cursor, &mut result);
                        }
                        let inspect_slice = &inflated[..inflated.len().min(MAX_ZLIB_INSPECT_BYTES)];
                        let mut stream_flags = SubsystemFlags::default();
                        scan_slice_markers(inspect_slice, &mut stream_flags);
                        result.subsystems.merge(stream_flags);
                        extract_ascii_metadata(inspect_slice, &mut result.metadata);
                        extract_utf16le_metadata(inspect_slice, &mut result.metadata);

                        let (role, label) = classify_subsystem_role(stream_flags, true);
                        let header_hex = format!("{:02x}{:02x}", remaining[0], remaining[1]);
                        result.zlib_streams.push(ZlibStreamRecord {
                            offset: cursor,
                            compressed_len: consumed,
                            uncompressed_len: inflated.len(),
                            header_hex,
                            role,
                            label,
                        });
                        if !work.charge_by(consumed.min(4096)) {
                            result.scan_capped = true;
                            break;
                        }
                        let Some(next) = cursor.checked_add(consumed) else {
                            result.scan_capped = true;
                            break;
                        };
                        cursor = next;
                        raw_start = cursor;
                        continue;
                    }
                    ZlibMemberProbe::Ok { consumed, .. } => {
                        let step = consumed.max(1);
                        if !work.charge_by(step) {
                            result.scan_capped = true;
                            break;
                        }
                        let Some(next) = cursor.checked_add(step) else {
                            result.scan_capped = true;
                            break;
                        };
                        cursor = next;
                        continue;
                    }
                    ZlibMemberProbe::Invalid { consumed } => {
                        if consumed >= 16 {
                            if let Some(count) = result.corrupt_zlib_candidates.checked_add(1) {
                                result.corrupt_zlib_candidates = count;
                            }
                        }
                        let cost = consumed.clamp(1, 4096);
                        if !work.charge_by(cost) {
                            result.scan_capped = true;
                            break;
                        }
                        let Some(next) = cursor.checked_add(1) else {
                            result.scan_capped = true;
                            break;
                        };
                        cursor = next;
                        continue;
                    }
                }
            }
        }

        let Some(next) = cursor.checked_add(1) else {
            break;
        };
        cursor = next;
    }

    if scan_end > raw_start {
        record_raw_segment(full, raw_start, scan_end, &mut result);
    }

    if result.scan_capped {
        losses.push(
            NwdLossCode::ScanCapped.note(
                "Navisworks container body or zlib stream scan hit its bounded work/stream cap",
            ),
        );
    }

    if result.corrupt_zlib_candidates > 0
        || (expects_zlib && result.body_len >= 8 && result.zlib_streams.is_empty())
    {
        losses.push(NwdLossCode::CompressedStreamCorrupt.note(format!(
            "container declares or exhibits compressed zlib payload with {} unreadable zlib candidate(s) and {} valid zlib stream(s)",
            result.corrupt_zlib_candidates,
            result.zlib_streams.len()
        )));
    }

    Ok(result)
}

fn record_raw_segment(full: &[u8], start: usize, end: usize, result: &mut StreamScanResult) {
    let slice = &full[start..end];
    let inspect_slice = &slice[..slice.len().min(MAX_ZLIB_INSPECT_BYTES)];
    let mut flags = SubsystemFlags::default();
    scan_slice_markers(inspect_slice, &mut flags);
    result.subsystems.merge(flags);
    extract_ascii_metadata(inspect_slice, &mut result.metadata);
    extract_utf16le_metadata(inspect_slice, &mut result.metadata);
    let (role, label) = classify_subsystem_role(flags, false);
    result.raw_segments.push(RawSegmentRecord {
        offset: start,
        len: slice.len(),
        role,
        label,
    });
}

fn is_candidate_zlib_header(cmf: u8, flg: u8) -> bool {
    let method = cmf & 0x0f;
    let cinfo = cmf >> 4;
    let fdict = flg & 0x20;
    if method != 8 || cinfo > 7 || fdict != 0 {
        return false;
    }
    let check = (u16::from(cmf) << 8) | u16::from(flg);
    check % 31 == 0
}

fn contains_any(haystack: &[u8], needles: &[&[u8]]) -> bool {
    needles
        .iter()
        .any(|needle| find_subslice(haystack, needle).is_some())
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn scan_slice_markers(slice: &[u8], flags: &mut SubsystemFlags) {
    if contains_any(slice, SCENE_GRAPH_MARKERS) {
        flags.set(SubsystemFlags::SCENE_GRAPH);
    }
    if contains_any(slice, GEOMETRY_MARKERS) {
        flags.set(SubsystemFlags::GEOMETRY);
    }
    if contains_any(slice, VIEWPOINT_MARKERS) {
        flags.set(SubsystemFlags::VIEWPOINTS);
    }
    if contains_any(slice, CLASH_MARKERS) {
        flags.set(SubsystemFlags::CLASH_TESTS);
    }
    if contains_any(slice, PROPERTY_MARKERS) {
        flags.set(SubsystemFlags::PROPERTY_TABLES);
    }
    if contains_any(slice, CACHE_MARKERS) {
        flags.set(SubsystemFlags::CACHE_MARKERS);
    }
    if contains_any(slice, PUBLISH_MARKERS) {
        flags.set(SubsystemFlags::PUBLISH_MARKERS);
    }
}

fn classify_subsystem_role(flags: SubsystemFlags, is_zlib: bool) -> (ContainerRole, &'static str) {
    if flags.has_geometry() {
        (ContainerRole::ModelData, "geometry")
    } else if flags.has_scene_graph() {
        (ContainerRole::Section, "scene-graph")
    } else if flags.has_viewpoints() {
        (ContainerRole::Auxiliary, "viewpoints")
    } else if flags.has_clash_tests() {
        (ContainerRole::Properties, "clash-tests")
    } else if flags.has_property_tables() {
        (ContainerRole::Properties, "property-tables")
    } else if flags.has_publish_markers() {
        (ContainerRole::Metadata, "publish-metadata")
    } else if flags.has_cache_markers() {
        (ContainerRole::CacheCell, "cache-validity")
    } else if is_zlib {
        (ContainerRole::Stream, "zlib-stream")
    } else {
        (ContainerRole::Opaque, "raw-body")
    }
}

/// Extracts Navisworks publish metadata and protection/expiry flags from ASCII/UTF-8
/// `Key=Value` or `Key: Value` lines separated by `\n`, `\r`, or `\0`.
fn extract_ascii_metadata(slice: &[u8], meta: &mut PublishMetadata) {
    for raw_record in slice.split(|&b| b == b'\n' || b == b'\r' || b == 0) {
        if raw_record.len() < 3 || raw_record.len() > 1024 {
            continue;
        }
        let Ok(text) = std::str::from_utf8(raw_record) else {
            continue;
        };
        apply_metadata_line(text, meta);
    }
}

/// Extracts Navisworks publish metadata from bounded UTF-16LE `Key=Value` strings.
fn extract_utf16le_metadata(slice: &[u8], meta: &mut PublishMetadata) {
    let capped = &slice[..slice.len().min(MAX_UTF16_SCAN_BYTES)];
    let mut i = 0usize;
    while let Some(min_end) = i.checked_add(8) {
        if min_end > capped.len() {
            break;
        }
        // Look for an ASCII-range UTF-16LE run (lo in 0x20..=0x7e, hi == 0),
        // avoiding grabbing the final character + NUL terminator of a preceding
        // single-byte ASCII string.
        let preceded_by_ascii = i
            .checked_sub(1)
            .and_then(|prev| capped.get(prev))
            .is_some_and(u8::is_ascii_graphic);
        let Some(first_hi_idx) = i.checked_add(1) else {
            break;
        };
        if !preceded_by_ascii
            && capped[i].is_ascii_alphabetic()
            && capped.get(first_hi_idx) == Some(&0)
        {
            let start = i;
            let mut decoded = String::new();
            while let Some(hi_idx) = i.checked_add(1) {
                if hi_idx >= capped.len() || decoded.len() >= MAX_UTF16_LINE_CHARS {
                    break;
                }
                let lo = capped[i];
                let hi = capped[hi_idx];
                if hi == 0 && (0x20..=0x7e).contains(&lo) {
                    decoded.push(char::from(lo));
                    let Some(next) = i.checked_add(2) else {
                        break;
                    };
                    i = next;
                } else {
                    break;
                }
            }
            if decoded.len() >= 4 && (decoded.contains('=') || decoded.contains(':')) {
                apply_metadata_line(&decoded, meta);
            }
            if i == start {
                let Some(next) = i.checked_add(2) else {
                    break;
                };
                i = next;
            }
        } else {
            let Some(next) = i.checked_add(1) else {
                break;
            };
            i = next;
        }
    }
}

fn apply_metadata_line(raw: &str, meta: &mut PublishMetadata) {
    let trimmed = raw.trim();
    let Some((raw_key, raw_val)) = split_key_value(trimmed) else {
        return;
    };
    let key = normalize_key(raw_key);
    let val = sanitize_value(raw_val);
    if val.is_empty() {
        return;
    }

    match key.as_str() {
        "title" | "documenttitle" | "nwdtitle" => set_if_absent(&mut meta.title, val),
        "author" | "documentauthor" | "nwdauthor" => set_if_absent(&mut meta.author, val),
        "publisher" | "documentpublisher" | "nwdpublisher" => {
            set_if_absent(&mut meta.publisher, val);
        }
        "copyright" | "documentcopyright" | "nwdcopyright" => {
            set_if_absent(&mut meta.copyright, val);
        }
        "subject" | "documentsubject" => set_if_absent(&mut meta.subject, val),
        "publishedfor" => set_if_absent(&mut meta.published_for, val),
        "comments" | "comment" => set_if_absent(&mut meta.comments, val),
        "keywords" => set_if_absent(&mut meta.keywords, val),
        "sourcefile" | "originalsourcefile" => set_if_absent(&mut meta.source_file, val),
        "passwordprotected" | "haspassword" | "password" => {
            if parse_bool_flag(&val).unwrap_or(false) {
                meta.password_protected = true;
            }
        }
        "displayatpassword" | "displayonopen" => {
            if let Some(flag) = parse_bool_flag(&val) {
                meta.display_at_password.get_or_insert(flag);
            }
        }
        "expires" | "expirydate" | "expirationdate" => {
            if !val.eq_ignore_ascii_case("none") && !val.eq_ignore_ascii_case("false") {
                set_if_absent(&mut meta.expiry_date, val);
            }
        }
        "mayberesaved" | "allowresave" => {
            if let Some(flag) = parse_bool_flag(&val) {
                meta.may_be_resaved.get_or_insert(flag);
            }
        }
        "preventobjectpropertyexport" | "preventpropertyexport" => {
            if let Some(flag) = parse_bool_flag(&val) {
                meta.prevent_property_export.get_or_insert(flag);
            }
        }
        _ => {}
    }
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let eq_pos = line.find('=');
    let colon_pos = line.find(':');
    let idx = match (eq_pos, colon_pos) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return None,
    };
    let key = line.get(..idx)?.trim();
    let val = line.get(idx.checked_add(1)?..)?.trim();
    if key.is_empty() || key.len() > 40 {
        return None;
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b' ' | b'.'))
    {
        return None;
    }
    Some((key, val))
}

fn normalize_key(key: &str) -> String {
    key.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect()
}

fn sanitize_value(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if out.len() >= MAX_METADATA_VALUE_CHARS {
            break;
        }
        if !ch.is_control() {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

fn set_if_absent(slot: &mut Option<String>, val: String) {
    if slot.is_none() && !val.is_empty() {
        *slot = Some(val);
    }
}

fn parse_bool_flag(val: &str) -> Option<bool> {
    match val.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "enabled" => Some(true),
        "0" | "false" | "no" | "off" | "disabled" => Some(false),
        _ => None,
    }
}

/// Bounded OLE2 `\x05SummaryInformation` property-set reader for CFB wrappers.
fn parse_ole_summary_information(bytes: &[u8], meta: &mut PublishMetadata) {
    let view = View::over_retained(bytes);
    let Ok(header) = PropertySetStream::read(view) else {
        return;
    };
    let Some(entry) = header
        .sections()
        .find(|entry| entry.fmtid == SUMMARY_INFORMATION)
        .or_else(|| header.sections().next())
    else {
        return;
    };
    let Ok(section) = Section::read(view, entry.offset) else {
        return;
    };
    let code_page = section
        .properties()
        .take(MAX_OLE_PROPERTIES)
        .find(|prop| prop.id == PID_CODE_PAGE)
        .and_then(|prop| {
            let mut cursor = section.value_at(prop.offset).ok()?;
            let header = ValueHeader::read(&mut cursor).ok()?;
            match Value::read(&mut cursor, header.type_code, CODE_PAGE_WIN1252).ok()? {
                Value::Signed(cp) => i16::try_from(cp).ok().map(i16::cast_unsigned),
                _ => None,
            }
        })
        .unwrap_or(CODE_PAGE_WIN1252);
    for prop in section.properties().take(MAX_OLE_PROPERTIES) {
        let Ok(mut cursor) = section.value_at(prop.offset) else {
            continue;
        };
        let Ok(value_header) = ValueHeader::read(&mut cursor) else {
            continue;
        };
        if value_header.type_code != VT_LPSTR {
            continue;
        }
        let Ok(Value::Text(stored)) = Value::read(&mut cursor, VT_LPSTR, code_page) else {
            continue;
        };
        let Ok(decoded) = stored.decode() else {
            continue;
        };
        let clean = sanitize_value(&decoded);
        match prop.id {
            PID_TITLE => set_if_absent(&mut meta.title, clean),
            PID_SUBJECT => set_if_absent(&mut meta.subject, clean),
            PID_AUTHOR => set_if_absent(&mut meta.author, clean),
            PID_KEYWORDS => set_if_absent(&mut meta.keywords, clean),
            PID_COMMENTS => set_if_absent(&mut meta.comments, clean),
            _ => {}
        }
    }
}
