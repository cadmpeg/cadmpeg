// SPDX-License-Identifier: Apache-2.0
//! Bentley `MicroStation` DGN V8 (OLE2/CFB) detection, inspection, metadata, and preview reader.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_container::compound::{
    CompoundEntry, CompoundPrefixProbe, CompoundSnapshot, CompoundStreamEntry, CompoundStreamId,
};
use cadmpeg_container::compression::{inflate_zlib_exact_owned, ExactZlibError};
use cadmpeg_container::property_set::frame::{PropertySetStream, Section};
use cadmpeg_container::property_set::value::{Value, ValueHeader, CODE_PAGE_UTF16};
use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION, PID_CODE_PAGE, SUMMARY_INFORMATION,
};
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    u64_from_index, utf16le_checked, ArenaClass, DecodeContext, ExpandSpec, View,
};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::Part;
use cadmpeg_ir::{CadIr, ContainerKind, ContainerSummary};

use crate::dialect::{self, DgnVersion};
use crate::loss::DgnLossCode;

const DGN_H: &str = "Dgn~H";
const DGN_H_ALT: &str = "Dgn^H";
const DGN_MF: &str = "Dgn~Mf";
const DGN_S: &str = "Dgn~S";
const DGN_MD: &str = "Dgn-Md";
const DGN_MD_PREFIX: &str = "Dgn-Md/";
const DGN_MH_ALT: &str = "Dgn-Mh";
const DGN_NM: &str = "Dgn^Nm";
const DGN_NM_PREFIX: &str = "Dgn^Nm/";
const DGN_IX: &str = "Dgn^Ix";
const DGN_IX_PREFIX: &str = "Dgn^Ix/";
const SUMMARY_STREAM: &str = "\u{5}SummaryInformation";
const DOC_SUMMARY_STREAM: &str = "\u{5}DocumentSummaryInformation";

const DGN_H_HEADER_PREFIX_LEN: usize = 20;
const DGN_H_VERSION_OFFSET: usize = 0x114;
const MODEL_TEXT_MARKER: u16 = 0x56D2;
const MODEL_TEXT_PREFIX: [u8; 2] = [0xFF, 0xFD];
const MODEL_FIELD_NAME: u32 = 1;
const MODEL_FIELD_DESCRIPTION: u32 = 2;
const MODEL_FIELD_MASTER_UNIT: u32 = 19;
const MODEL_FIELD_SUB_UNIT: u32 = 20;

const PID_TITLE: u32 = 2;
const PID_SUBJECT: u32 = 3;
const PID_AUTHOR: u32 = 4;
const PID_KEYWORDS: u32 = 5;
const PID_COMMENTS: u32 = 6;
const PID_LAST_SAVED_BY: u32 = 8;
const PID_REVISION: u32 = 9;
const PID_THUMBNAIL: u32 = 17;
const PID_CREATING_APP: u32 = 18;
const PID_COMPANY: u32 = 15;
const CF_BUILTIN_FORMAT: u32 = 0xFFFF_FFFF;
const CF_DIB: u32 = 8;

// resource-cap: MAX_HEADER_STREAM_BYTES = 2
const MAX_HEADER_STREAM_BYTES: u64 = 1024 * 1024;
// resource-cap: MAX_MODEL_HEADER_BYTES = 2
const MAX_MODEL_HEADER_BYTES: u64 = 2 * 1024 * 1024;
// resource-cap: MAX_PROPERTY_SET_BYTES = 2
const MAX_PROPERTY_SET_BYTES: u64 = 8 * 1024 * 1024;
// resource-cap: MAX_DECOMPRESSED_HEADER_BYTES = 2
const MAX_DECOMPRESSED_HEADER_BYTES: u64 = 16 * 1024 * 1024;
// resource-cap: MAX_MODEL_HEADERS = 2
const MAX_MODEL_HEADERS: usize = 256;
// resource-cap: MAX_PREVIEW_BYTES = 2
const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;

const COMPANION_MARKERS: [&str; 6] = [DGN_MF, DGN_MD, DGN_MH_ALT, DGN_S, DGN_NM, DGN_IX];

fn has_dgn_v8_evidence(has: impl Fn(&str) -> bool) -> bool {
    let has_header = has(DGN_H) || has(DGN_H_ALT);
    if has_header && COMPANION_MARKERS.iter().any(|marker| has(marker)) {
        return true;
    }
    has(DGN_MF) && (has(DGN_MD) || has(DGN_MH_ALT))
}

pub(crate) fn detect(ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
    Ok(match CompoundPrefixProbe::inspect(ctx, prefix)? {
        CompoundPrefixProbe::DirectoryEvidence { paths, .. }
            if has_dgn_v8_evidence(|path| paths.has(path)) =>
        {
            Confidence::High
        }
        _ => Confidence::No,
    })
}

pub(crate) fn is_v8_candidate(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<bool, CodecError> {
    Ok(matches!(
        CompoundPrefixProbe::inspect(ctx, root)?,
        CompoundPrefixProbe::DirectoryEvidence { paths, .. }
            if has_dgn_v8_evidence(|path| paths.has(path))
    ))
}

pub(crate) fn open<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<CompoundSnapshot<'a>, CodecError> {
    let snapshot = CompoundSnapshot::new(ctx, root)?;
    if !has_dgn_v8_evidence(|path| snapshot.entry(path).is_some()) {
        return Err(CodecError::WrongFormat(
            "Bentley MicroStation DGN V8 compound directory signature is absent".into(),
        ));
    }
    Ok(snapshot)
}

/// The container deviations, less the broken chains of the streams that
/// `given_up` reports.
pub(crate) fn deviation_losses<'s>(
    snapshot: &'s CompoundSnapshot<'_>,
    given_up: impl Fn(CompoundStreamId) -> bool + 's,
) -> impl Iterator<Item = LossNote> + 's {
    snapshot
        .deviation_notes(given_up)
        .map(|note| DgnLossCode::ContainerNoncanonical.note(note))
}

/// The part that a stream is when its bytes cannot be taken.
pub(crate) fn stream_part<'a>(entry: &CompoundStreamEntry, bytes: &'a [u8]) -> Part<'a> {
    Part::at("dgn", "stream", 0, bytes, [ArenaClass::Model])
        .named(entry.path())
        .in_stream(cadmpeg_ir::stream_name!("dgn:").with_suffix(entry.path()))
        .digest_only()
}

pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let snapshot = open(ctx, root)?;
    let losses = deviation_losses(&snapshot, |_| false).collect();
    Ok(ContainerSummary::new(
        dialect::layers(DgnVersion::V8, std::iter::empty()),
        ContainerKind::Cfb,
        snapshot.container_entries(entry_role),
        losses,
        Vec::new(),
    ))
}

fn entry_role(entry: &CompoundEntry) -> ContainerRole {
    match entry {
        CompoundEntry::Storage(_) => ContainerRole::Storage,
        CompoundEntry::Stream(stream) => {
            let path = stream.path();
            if path == DGN_H
                || path == DGN_H_ALT
                || path == DGN_MF
                || path == DGN_MH_ALT
                || path == SUMMARY_STREAM
                || path == DOC_SUMMARY_STREAM
                || path.starts_with(DGN_IX_PREFIX)
                || path.ends_with("/Dgn~Mh")
            {
                ContainerRole::Metadata
            } else if path.starts_with(DGN_MD_PREFIX)
                && (path.contains("/Dgn^G/") || path.contains("/Dgn^C/"))
            {
                ContainerRole::ModelData
            } else {
                ContainerRole::Stream
            }
        }
    }
}

fn read_bounded_stream<'a>(
    ctx: &DecodeContext<'a>,
    snapshot: &CompoundSnapshot<'a>,
    entry: &CompoundStreamEntry,
    max_bytes: u64,
) -> Result<Result<View<'a>, String>, CodecError> {
    let length = entry.logical_size();
    if length > max_bytes {
        return Ok(Err(format!(
            "stream `{}` ({length} bytes) exceeds admission bound ({max_bytes} bytes)",
            entry.path()
        )));
    }
    if let Some(chain_err) = entry.chain_error() {
        return Ok(Err(format!(
            "stream `{}` has a damaged sector chain ({chain_err})",
            entry.path()
        )));
    }
    match snapshot.open(ctx, entry) {
        Ok(view) => Ok(Ok(view)),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Err(error) => Ok(Err(format!(
            "stream `{}` could not be opened: {error}",
            entry.path()
        ))),
    }
}

fn inflate_dgn_stream(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    prefix_skip: usize,
) -> Result<Result<Vec<u8>, String>, CodecError> {
    let bytes = view.window();
    let offset = if bytes.first() == Some(&0x78) {
        0
    } else if bytes.len() > prefix_skip && bytes.get(prefix_skip) == Some(&0x78) {
        prefix_skip
    } else {
        return Ok(Err("missing zlib header byte (0x78)".to_owned()));
    };
    let Some(start) = view.start().checked_add(offset) else {
        return Ok(Err("stream offset overflow".to_owned()));
    };
    let Some(member) = view.child(start, view.end()) else {
        return Ok(Err("stream slice out of bounds".to_owned()));
    };
    match inflate_zlib_exact_owned(ctx, member, ExpandSpec::Unknown) {
        Ok(buf) => {
            if u64_from_index(buf.len()) > MAX_DECOMPRESSED_HEADER_BYTES {
                return Ok(Err(format!(
                    "decompressed stream ({} bytes) exceeds admission bound ({MAX_DECOMPRESSED_HEADER_BYTES} bytes)",
                    buf.len()
                )));
            }
            Ok(Ok(buf))
        }
        Err(ExactZlibError::Member(error @ CodecError::ResourceLimit(_))) => Err(error),
        Err(ExactZlibError::Member(error)) => {
            Ok(Err(format!("zlib decompression failed: {error}")))
        }
        Err(ExactZlibError::Trailing { declared, actual }) => Ok(Err(format!(
            "zlib decompression failed: {actual} of {declared} bytes consumed"
        ))),
    }
}

pub(crate) fn read_headers(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    declared: &mut Vec<(NonBlankString, String)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let header_entry = snapshot
        .stream(DGN_H)
        .or_else(|| snapshot.stream(DGN_H_ALT));
    if let Some(entry) = header_entry {
        match read_bounded_stream(ctx, snapshot, entry, MAX_HEADER_STREAM_BYTES)? {
            Ok(view) => match inflate_dgn_stream(ctx, view, DGN_H_HEADER_PREFIX_LEN)? {
                Ok(buf) => {
                    insert_attr(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.v8.header_bytes"),
                        buf.len().to_string(),
                    );
                    if let Some(version_word) = View::u32_le_at(&buf, DGN_H_VERSION_OFFSET) {
                        if version_word != 0 {
                            let ver = version_word.to_string();
                            insert_attr(
                                attributes,
                                cadmpeg_core::nonblank_const!("dgn.v8.header_version_word"),
                                ver.clone(),
                            );
                            declared
                                .push((cadmpeg_core::nonblank_const!("header_version_word"), ver));
                        }
                    }
                }
                Err(reason) => losses.push(
                    DgnLossCode::MetadataUnreadable
                        .note(format!("`{}` could not be read: {reason}", entry.path())),
                ),
            },
            Err(reason) => losses.push(DgnLossCode::MetadataUnreadable.note(reason)),
        }
    }

    if let Some(entry) = snapshot.stream(DGN_MF) {
        match read_bounded_stream(ctx, snapshot, entry, MAX_HEADER_STREAM_BYTES)? {
            Ok(view) => match inflate_dgn_stream(ctx, view, 0)? {
                Ok(buf) => {
                    insert_attr(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.v8.manifest_bytes"),
                        buf.len().to_string(),
                    );
                }
                Err(reason) => losses.push(
                    DgnLossCode::MetadataUnreadable
                        .note(format!("`{DGN_MF}` could not be read: {reason}")),
                ),
            },
            Err(reason) => losses.push(DgnLossCode::MetadataUnreadable.note(reason)),
        }
    }

    Ok(())
}

#[derive(Default)]
struct ModelTextFields {
    name: Option<String>,
    description: Option<String>,
    master_unit: Option<String>,
    sub_unit: Option<String>,
    bad_utf16: usize,
}

fn parse_model_text_fields(buf: &[u8]) -> Result<ModelTextFields, CodecError> {
    let mut fields = ModelTextFields::default();
    let mut offset = 0usize;
    while let Some(header_end) = offset.checked_add(12).filter(|&end| end <= buf.len()) {
        let Some(hdr) = buf.get(offset..header_end) else {
            break;
        };
        let is_marker = View::u16_le_at(hdr, 2) == Some(MODEL_TEXT_MARKER);
        if !is_marker {
            let Some(next) = offset.checked_add(1) else {
                break;
            };
            offset = next;
            continue;
        }
        let Some(field_id) = View::u32_le_at(hdr, 4) else {
            break;
        };
        let Some(value_len) = View::u32_le_at(hdr, 8).and_then(|v| usize::try_from(v).ok()) else {
            break;
        };
        let Some(next_step) = offset.checked_add(4) else {
            break;
        };
        let Some(val_end) = header_end.checked_add(value_len) else {
            offset = next_step;
            continue;
        };
        if val_end > buf.len() || value_len < 2 {
            offset = next_step;
            continue;
        }
        let Some(raw) = buf.get(header_end..val_end) else {
            break;
        };
        let Some(utf16_bytes) = raw.strip_prefix(&MODEL_TEXT_PREFIX) else {
            offset = next_step;
            continue;
        };
        if !utf16_bytes.len().is_multiple_of(2) {
            offset = next_step;
            continue;
        }
        let (decoded, replaced) = utf16le_checked(utf16_bytes);
        let text = decoded.trim_end_matches('\0').trim().to_owned();
        if !text.is_empty() {
            let stored = match field_id {
                MODEL_FIELD_NAME if fields.name.is_none() => {
                    fields.name = Some(text);
                    true
                }
                MODEL_FIELD_DESCRIPTION if fields.description.is_none() => {
                    fields.description = Some(text);
                    true
                }
                MODEL_FIELD_MASTER_UNIT if fields.master_unit.is_none() => {
                    fields.master_unit = Some(text);
                    true
                }
                MODEL_FIELD_SUB_UNIT if fields.sub_unit.is_none() => {
                    fields.sub_unit = Some(text);
                    true
                }
                _ => false,
            };
            if stored && replaced {
                fields.bad_utf16 = fields
                    .bad_utf16
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("malformed text field count overflow"))?;
            }
        }
        offset = val_end;
    }
    Ok(fields)
}

pub(crate) fn read_models(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut model_count = 0usize;
    let mut names = Vec::new();
    let mut descriptions = Vec::new();
    let mut master_unit: Option<String> = None;
    let mut sub_unit: Option<String> = None;

    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let path = stream.path();
        if !path.starts_with(DGN_MD_PREFIX) || !path.ends_with("/Dgn~Mh") {
            continue;
        }
        if model_count >= MAX_MODEL_HEADERS {
            losses.push(DgnLossCode::BodyScanCapped.note(format!(
                "V8 model header scan stopped after {MAX_MODEL_HEADERS} model(s)"
            )));
            break;
        }
        let Some(next_model_count) = model_count.checked_add(1) else {
            losses.push(
                DgnLossCode::BodyScanCapped.note("V8 model header scan hit counter overflow"),
            );
            break;
        };
        model_count = next_model_count;
        match read_bounded_stream(ctx, snapshot, stream, MAX_MODEL_HEADER_BYTES)? {
            Ok(view) => match inflate_dgn_stream(ctx, view, 0)? {
                Ok(buf) => {
                    let fields = parse_model_text_fields(&buf)?;
                    if fields.bad_utf16 > 0 {
                        losses.push(DgnLossCode::MetadataUnreadable.note(format!(
                            "`{path}` contains {} model header field(s) with malformed UTF-16LE text",
                            fields.bad_utf16
                        )));
                    }
                    if let Some(name) = fields.name {
                        names.push(name);
                    }
                    if let Some(desc) = fields.description {
                        descriptions.push(desc);
                    }
                    if master_unit.is_none() {
                        master_unit = fields.master_unit;
                    }
                    if sub_unit.is_none() {
                        sub_unit = fields.sub_unit;
                    }
                }
                Err(reason) => losses.push(
                    DgnLossCode::MetadataUnreadable
                        .note(format!("`{path}` could not be read: {reason}")),
                ),
            },
            Err(reason) => losses.push(DgnLossCode::MetadataUnreadable.note(reason)),
        }
    }

    if model_count > 0 {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("dgn.v8.model_count"),
            model_count.to_string(),
        );
    }
    if !names.is_empty() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("dgn.v8.model_names"),
            names.join(","),
        );
    }
    if !descriptions.is_empty() {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("dgn.v8.model_descriptions"),
            descriptions.join(","),
        );
    }
    if let Some(mu) = master_unit {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("dgn.v8.master_unit"),
            mu,
        );
    }
    if let Some(su) = sub_unit {
        insert_attr(
            attributes,
            cadmpeg_core::nonblank_const!("dgn.v8.sub_unit"),
            su,
        );
    }
    Ok(())
}

pub(crate) fn read_property_sets(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    ir: Option<&mut CadIr>,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let mut preview_attached = false;
    if let Some(entry) = snapshot.stream(SUMMARY_STREAM) {
        if let Some(attached) = read_one_property_set(
            ctx,
            snapshot,
            entry,
            &SUMMARY_INFORMATION,
            attributes,
            ir,
            losses,
        )? {
            preview_attached |= attached;
        }
    }
    if let Some(entry) = snapshot.stream(DOC_SUMMARY_STREAM) {
        // discarded-value: DocumentSummaryInformation holds no preview asset to attach
        let _ = read_one_property_set(
            ctx,
            snapshot,
            entry,
            &DOCUMENT_SUMMARY_INFORMATION,
            attributes,
            None,
            losses,
        )?;
    }
    Ok(preview_attached)
}

fn read_one_property_set(
    ctx: &DecodeContext<'_>,
    snapshot: &CompoundSnapshot<'_>,
    entry: &CompoundStreamEntry,
    expected_fmtid: &[u8; 16],
    attributes: &mut BTreeMap<NonBlankString, String>,
    mut ir: Option<&mut CadIr>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<bool>, CodecError> {
    let view = match read_bounded_stream(ctx, snapshot, entry, MAX_PROPERTY_SET_BYTES)? {
        Ok(view) => view,
        Err(reason) => {
            losses.push(DgnLossCode::MetadataUnreadable.note(reason));
            return Ok(None);
        }
    };
    let stream = match PropertySetStream::read(view) {
        Ok(stream) => stream,
        Err(fault) => {
            losses.push(DgnLossCode::MetadataUnreadable.note(format!(
                "OLE property set `{}` could not be read: {}",
                entry.path(),
                fault.reason()
            )));
            return Ok(None);
        }
    };
    let mut preview_attached = false;
    for sec_entry in stream.sections() {
        if &sec_entry.fmtid != expected_fmtid {
            continue;
        }
        let section = match Section::read(view, sec_entry.offset) {
            Ok(section) => section,
            Err(fault) => {
                losses.push(DgnLossCode::MetadataUnreadable.note(format!(
                    "OLE property section in `{}` could not be read: {}",
                    entry.path(),
                    fault.reason()
                )));
                continue;
            }
        };
        let slots = section.slots(ctx)?;
        let code_page = slots
            .find(PID_CODE_PAGE)
            .and_then(|slot| {
                cadmpeg_container::property_set::value::code_page(slot)
                    .ok()
                    .flatten()
            })
            .unwrap_or(CODE_PAGE_UTF16);
        let is_summary = expected_fmtid == &SUMMARY_INFORMATION;

        for slot in slots.iter() {
            let mut cursor = slot.view;
            let Ok(header) = ValueHeader::read(&mut cursor) else {
                continue;
            };
            let Ok(value) = Value::read(&mut cursor, header.type_code, code_page) else {
                if slot.id == PID_THUMBNAIL && is_summary {
                    losses.push(
                        DgnLossCode::PreviewUnreadable
                            .note("OLE thumbnail clipboard property could not be parsed"),
                    );
                }
                continue;
            };
            match (is_summary, slot.id, value) {
                (true, PID_TITLE, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.title"),
                        text,
                    );
                }
                (true, PID_SUBJECT, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.subject"),
                        text,
                    );
                }
                (true, PID_AUTHOR, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.author"),
                        text,
                    );
                }
                (true, PID_KEYWORDS, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.keywords"),
                        text,
                    );
                }
                (true, PID_COMMENTS, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.comments"),
                        text,
                    );
                }
                (true, PID_LAST_SAVED_BY, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.last_saved_by"),
                        text,
                    );
                }
                (true, PID_REVISION, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.revision"),
                        text,
                    );
                }
                (true, PID_CREATING_APP, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.creating_app"),
                        text,
                    );
                }
                (false, PID_COMPANY, Value::Text(text)) => {
                    insert_text(
                        attributes,
                        cadmpeg_core::nonblank_const!("dgn.summary.company"),
                        text,
                    );
                }
                (true, PID_THUMBNAIL, Value::Clipboard { format, data }) => {
                    if let Some(target_ir) = ir.as_deref_mut() {
                        match extract_dib_as_bmp(format, data.window()) {
                            Ok(bmp) => {
                                if attach_preview_asset(ctx, &bmp, target_ir, losses)? {
                                    preview_attached = true;
                                }
                            }
                            Err(reason) => {
                                losses.push(DgnLossCode::PreviewUnreadable.note(reason));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(Some(preview_attached))
}

fn insert_text(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    text: cadmpeg_container::property_set::value::StoredText<'_>,
) {
    if let Ok(decoded) = text.decode() {
        let trimmed = decoded.trim();
        if !trimmed.is_empty() {
            attributes.insert(key, trimmed.to_owned());
        }
    }
}

fn extract_dib_as_bmp(format: u32, payload: &[u8]) -> Result<Vec<u8>, String> {
    if format != CF_BUILTIN_FORMAT {
        return Err(format!(
            "unsupported OLE thumbnail clipboard format tag (0x{format:08x})"
        ));
    }
    let Some(dib_tag) = View::u32_le_at(payload, 0) else {
        return Err("OLE thumbnail clipboard payload is truncated".to_owned());
    };
    if dib_tag != CF_DIB {
        return Err(format!(
            "unsupported OLE thumbnail Windows clipboard format ({dib_tag})"
        ));
    }
    let dib = &payload[4..];
    let Some(header_size) = View::u32_le_at(dib, 0).and_then(|v| usize::try_from(v).ok()) else {
        return Err("OLE CF_DIB thumbnail is shorter than BITMAPINFOHEADER".to_owned());
    };
    if header_size < 40 || header_size > dib.len() {
        return Err(format!(
            "OLE CF_DIB thumbnail declares invalid BITMAPINFOHEADER size ({header_size})"
        ));
    }
    let Some(bpp) = View::u16_le_at(dib, 14) else {
        return Err("OLE CF_DIB thumbnail omits bit depth".to_owned());
    };
    let clr_used = View::u32_le_at(dib, 32).unwrap_or(0);
    let palette_entries = if clr_used != 0 {
        usize::try_from(clr_used).map_err(|_| "CF_DIB palette count overflow".to_owned())?
    } else if bpp <= 8 {
        1_usize << bpp
    } else {
        0
    };
    let palette_bytes = palette_entries
        .checked_mul(4)
        .ok_or_else(|| "CF_DIB palette byte length overflow".to_owned())?;
    let pixel_offset = 14_usize
        .checked_add(header_size)
        .and_then(|v| v.checked_add(palette_bytes))
        .ok_or_else(|| "BMP pixel offset overflow".to_owned())?;
    let total_size = 14_usize
        .checked_add(dib.len())
        .ok_or_else(|| "BMP file size overflow".to_owned())?;
    if pixel_offset > total_size || total_size > MAX_PREVIEW_BYTES {
        return Err(format!(
            "BMP preview size ({total_size} bytes) exceeds bounds or pixel offset ({pixel_offset})"
        ));
    }
    let total_u32 =
        u32::try_from(total_size).map_err(|_| "BMP file size exceeds u32".to_owned())?;
    let offset_u32 =
        u32::try_from(pixel_offset).map_err(|_| "BMP pixel offset exceeds u32".to_owned())?;

    let mut bmp = Vec::with_capacity(total_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&total_u32.to_le_bytes());
    bmp.extend_from_slice(&0_u32.to_le_bytes());
    bmp.extend_from_slice(&offset_u32.to_le_bytes());
    bmp.extend_from_slice(dib);
    Ok(bmp)
}

fn attach_preview_asset(
    ctx: &DecodeContext<'_>,
    bmp: &[u8],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<bool, CodecError> {
    let length = u64_from_index(bmp.len());
    if let Err(limit) = ctx.admit_optional(length, 1, "admit DGN preview asset") {
        losses.push(DgnLossCode::PreviewUnreadable.note(format!(
            "the {} budget cannot hold the DGN preview image",
            limit.dimension.as_str()
        )));
        return Ok(false);
    }
    let data = AssetData::new(bmp.to_vec())
        .ok_or_else(|| CodecError::Malformed("asset data must not be empty".into()))?;
    let asset = Asset::try_new(
        AssetId::compose(
            &cadmpeg_ir::identity_namespace!("dgn", "document", "asset"),
            cadmpeg_ir::identity_key!("preview"),
        ),
        Some("document preview".into()),
        Some("image/bmp".into()),
        AssetContent::Embedded { data },
        None,
    )
    .map_err(CodecError::Malformed)?;
    ir.model.assets.push(asset);
    Ok(true)
}

pub(crate) fn insert_attr(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}

#[derive(Debug, PartialEq, Eq)]
struct PendingStreamTotals {
    element_streams: Option<usize>,
    element_bytes: Option<u64>,
    table_streams: Option<usize>,
    table_bytes: Option<u64>,
}

impl PendingStreamTotals {
    fn new() -> Self {
        Self {
            element_streams: Some(0),
            element_bytes: Some(0),
            table_streams: Some(0),
            table_bytes: Some(0),
        }
    }

    fn record(&mut self, path: &str, size: u64) {
        if path.starts_with(DGN_MD_PREFIX) && (path.contains("/Dgn^G/") || path.contains("/Dgn^C/"))
        {
            self.element_streams = self.element_streams.and_then(|n| n.checked_add(1));
            self.element_bytes = self.element_bytes.and_then(|b| b.checked_add(size));
        } else if path.starts_with(DGN_NM_PREFIX) || path == DGN_S {
            self.table_streams = self.table_streams.and_then(|n| n.checked_add(1));
            self.table_bytes = self.table_bytes.and_then(|b| b.checked_add(size));
        }
    }
}

fn apply_pending_stream_totals(
    totals: &PendingStreamTotals,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) {
    match totals.element_streams {
        Some(0) => {}
        Some(element_streams) => {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("dgn.v8.element_stream_count"),
                element_streams.to_string(),
            );
            let bytes_label = match totals.element_bytes {
                Some(bytes) => format!("{bytes} bytes"),
                None => "byte total overflowed u64".to_owned(),
            };
            losses.push(DgnLossCode::ElementsPending.note(format!(
                "{element_streams} V8 model element stream(s) ({bytes_label}) are not decoded"
            )));
        }
        None => {
            losses.push(
                DgnLossCode::ElementsPending
                    .note("V8 model element streams (count overflowed usize) are not decoded"),
            );
        }
    }
    match totals.table_streams {
        Some(0) => {}
        Some(table_streams) => {
            insert_attr(
                attributes,
                cadmpeg_core::nonblank_const!("dgn.v8.table_stream_count"),
                table_streams.to_string(),
            );
            let bytes_label = match totals.table_bytes {
                Some(bytes) => format!("{bytes} bytes"),
                None => "byte total overflowed u64".to_owned(),
            };
            losses.push(DgnLossCode::ModelMetadataPending.note(format!(
                "{table_streams} V8 non-model/session stream(s) ({bytes_label}) are not decoded"
            )));
        }
        None => {
            losses.push(
                DgnLossCode::ModelMetadataPending
                    .note("V8 non-model/session streams (count overflowed usize) are not decoded"),
            );
        }
    }
}

pub(crate) fn record_pending_streams(
    snapshot: &CompoundSnapshot<'_>,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) {
    let mut totals = PendingStreamTotals::new();
    for entry in snapshot.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        totals.record(stream.path(), stream.logical_size());
    }
    apply_pending_stream_totals(&totals, attributes, losses);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        apply_pending_stream_totals, parse_model_text_fields, PendingStreamTotals,
        MODEL_FIELD_NAME, MODEL_TEXT_MARKER, MODEL_TEXT_PREFIX,
    };

    #[test]
    fn pending_stream_byte_totals_report_u64_overflow_instead_of_clamping() {
        let mut totals = PendingStreamTotals::new();
        totals.record("Dgn-Md/0/Dgn^G/a", u64::MAX - 5);
        totals.record("Dgn-Md/0/Dgn^G/b", 10);
        totals.record("Dgn^Nm/table-a", u64::MAX);
        totals.record("Dgn~S", 1);

        assert_eq!(totals.element_streams, Some(2));
        assert_eq!(totals.element_bytes, None);
        assert_eq!(totals.table_streams, Some(2));
        assert_eq!(totals.table_bytes, None);

        let mut attrs = BTreeMap::new();
        let mut losses = Vec::new();
        apply_pending_stream_totals(&totals, &mut attrs, &mut losses);

        assert_eq!(losses.len(), 2);
        assert!(losses[0].message.contains("byte total overflowed u64"));
        assert!(losses[1].message.contains("byte total overflowed u64"));
        assert_eq!(
            attrs
                .get(&cadmpeg_core::nonblank_const!(
                    "dgn.v8.element_stream_count"
                ))
                .map(String::as_str),
            Some("2")
        );
        assert_eq!(
            attrs
                .get(&cadmpeg_core::nonblank_const!("dgn.v8.table_stream_count"))
                .map(String::as_str),
            Some("2")
        );
    }

    #[test]
    fn malformed_utf16_model_text_field_counts_bad_utf16() {
        let mut units: Vec<u16> = "Mod".encode_utf16().collect();
        units.push(0xD800);
        let mut payload = MODEL_TEXT_PREFIX.to_vec();
        for unit in units {
            payload.extend_from_slice(&unit.to_le_bytes());
        }
        let mut buf = vec![0u8, 0];
        buf.extend_from_slice(&MODEL_TEXT_MARKER.to_le_bytes());
        buf.extend_from_slice(&MODEL_FIELD_NAME.to_le_bytes());
        buf.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
        buf.extend_from_slice(&payload);
        let fields = parse_model_text_fields(&buf).unwrap();
        assert_eq!(fields.name.as_deref(), Some("Mod\u{fffd}"));
        assert_eq!(fields.bad_utf16, 1);
    }
}
