// SPDX-License-Identifier: Apache-2.0
//! 3D PDF content detection, annotation/RichMedia/name-tree extraction,
//! shared stream resolution, attachments, and typed diagnostic emission.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use memchr::memmem;

use crate::document::{parse_pdf_header, PdfDoc, PdfError, PdfHeader, PdfPageInfo};
use crate::object::{dict_has_name, PdfDict, PdfObj, PdfObjId, PdfStreamRef};
use crate::views::{
    bump, parse_3d_view, parse_animation_style, parse_f64_array, parse_node_dict, Pdf3dView,
    PdfAnimationStyle,
};
use crate::xref::XrefEntry;

/// Base work budget of PDF object operations. Extraction adds one unit per
/// input byte, so a large well-formed document is not cut short.
// resource-cap: MAX_PDF_SCAN_WORK = 4
pub const MAX_PDF_SCAN_WORK: usize = 1 << 20;

/// Maximum bytes scanned linearly when running prefix detection without `startxref`.
// resource-cap: MAX_PDF_DETECT_BYTES = 1
const MAX_PDF_DETECT_BYTES: usize = 1_048_576;

/// Maximum 3D streams extracted from one PDF document.
// resource-cap: MAX_PDF_STREAMS = 2
const MAX_PDF_STREAMS: usize = 4_096;

/// Maximum non-target 3D streams recorded separately.
// resource-cap: MAX_PDF_UNSUPPORTED_STREAMS = 2
const MAX_PDF_UNSUPPORTED_STREAMS: usize = 4_096;

/// Maximum 3D annotations inventoried per PDF document.
// resource-cap: MAX_PDF_ANNOTATIONS = 2
const MAX_PDF_ANNOTATIONS: usize = 4_096;

/// Maximum `/Type /3DView` dictionaries parsed per PDF document.
// resource-cap: MAX_PDF_VIEWS = 2
const MAX_PDF_VIEWS: usize = 4_096;

/// Maximum callout/markup annotations inventoried per PDF document.
// resource-cap: MAX_PDF_CALLOUTS = 2
const MAX_PDF_CALLOUTS: usize = 4_096;

/// Maximum embedded file attachments listed per PDF document.
// resource-cap: MAX_PDF_ATTACHMENTS = 2
const MAX_PDF_ATTACHMENTS: usize = 4_096;

/// Decompressed prefix window probed during stream detection.
// resource-cap: MAX_PDF_PROBE_BYTES = 1
const MAX_PDF_PROBE_BYTES: usize = 128;

/// Target 3D payload format requested by the calling codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target3dFormat {
    /// ISO 14739-1 Product Representation Compact (`/Subtype /PRC`).
    Prc,
    /// ECMA-363 Universal 3D (`/Subtype /U3D`).
    U3d,
}

impl Target3dFormat {
    const fn subtype_name(self) -> &'static [u8] {
        match self {
            Self::Prc => b"PRC",
            Self::U3d => b"U3D",
        }
    }

    const fn other_subtype_name(self) -> &'static [u8] {
        match self {
            Self::Prc => b"U3D",
            Self::U3d => b"PRC",
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Prc => "PRC",
            Self::U3d => "U3D",
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Self::Prc => ".prc",
            Self::U3d => ".u3d",
        }
    }
}

/// How an extracted 3D stream is embedded in a PDF document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamEmbedding {
    /// Standard PDF 3D annotation stream dictionary (`/Subtype /PRC` or `/U3D`).
    Annotation3d,
    /// Embedded file inside a `RichMedia` annotation asset tree.
    RichMedia,
    /// Document-level embedded file or `/Filespec` payload.
    EmbeddedFile,
}

impl StreamEmbedding {
    /// Stable string label for container summaries and attributes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Annotation3d => "3d-annotation",
            Self::RichMedia => "rich-media",
            Self::EmbeddedFile => "embedded-file",
        }
    }
}

/// One extracted target 3D model stream.
pub struct Extracted3dStream<'a> {
    /// Owning indirect stream object id, if known.
    pub object_id: Option<PdfObjId>,
    /// How this stream was attached in the PDF document.
    pub embedding: StreamEmbedding,
    /// True if one or more stream filters were decoded.
    pub compressed: bool,
    /// Ordered filter names decoded from `/Filter`.
    pub filters: Vec<String>,
    /// True if decryption was applied before filter decoding.
    pub decrypted: bool,
    /// Raw stored byte length in the PDF file.
    pub stored_len: usize,
    /// Byte offset of the stream body in the PDF file.
    pub stream_offset: usize,
    /// Decoded payload view backed by the arena or root input.
    pub payload: View<'a>,
    /// Filename from `/Filespec` (`/UF` or `/F`) when embedded as a file.
    pub filename: Option<String>,
    /// Zero-based page index where the referencing annotation sits, if known.
    pub page_index: Option<usize>,
    /// Resolved page label (e.g. `"1"`, `"A-2"`) where the annotation sits, if known.
    pub page_label: Option<String>,
    /// Page title (`/Title`) when present on the hosting page.
    pub page_title: Option<String>,
    /// Annotation object ids referencing this stream (multiple when shared via `/3DRef`).
    pub annotation_ids: Vec<PdfObjId>,
    /// Animation style from the stream's `/AN` dictionary, if present.
    pub animation_style: Option<PdfAnimationStyle>,
}

/// One non-target or unsupported 3D payload tracked separately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherPdfStream {
    /// Owning indirect object id, if known.
    pub object_id: Option<PdfObjId>,
    /// Detected subtype (e.g. `"U3D"`, `"PRC"`).
    pub subtype: String,
    /// Filter pipeline label.
    pub filter: String,
    /// Byte offset of the stream body in the PDF file.
    pub stream_offset: usize,
    /// Stored byte length in the PDF file.
    pub stored_len: usize,
}

/// Non-3D embedded file attachment inventoried from `/EmbeddedFiles` or `/Filespec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfAttachment {
    /// Indirect object id of the `/Filespec` dictionary, if known.
    pub filespec_id: Option<PdfObjId>,
    /// Indirect object id of the embedded file stream.
    pub stream_id: Option<PdfObjId>,
    /// File name (`/UF` preferred, falling back to `/F` or name-tree key).
    pub name: String,
    /// Embedded file MIME subtype (`/Subtype`), if declared.
    pub mime_type: Option<String>,
    /// Uncompressed size from `/Params /Size` or `/DL`, falling back to stored length.
    pub size: Option<u64>,
    /// Optional description (`/Desc`).
    pub description: Option<String>,
    /// True when the filename or MIME type denotes an external CAD file (not decoded).
    pub is_cad_companion: bool,
}

/// Resolution status of a `/3DD` stream link on a 3D annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamLinkStatus {
    /// `/3DD` (or its `/3DRef` target) resolves to a readable target 3D stream.
    Readable(PdfObjId),
    /// `/3DD` points to a target stream that failed extraction or validation.
    Failed(PdfObjId),
    /// `/3DD` points to a separately tracked non-target 3D stream (e.g. `/U3D` for PRC).
    UnsupportedPayload(PdfObjId, String),
    /// `/3DD` indirect reference could not be resolved to any stream object.
    Unresolved(PdfObjId),
    /// Annotation carried no `/3DD` stream reference.
    Missing,
}

impl StreamLinkStatus {
    /// Short stable label for summaries and diagnostics.
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Readable(_) => "readable",
            Self::Failed(_) => "failed",
            Self::UnsupportedPayload(_, _) => "unsupported-payload",
            Self::Unresolved(_) => "unresolved",
            Self::Missing => "missing",
        }
    }
}

/// Activation summary from a PDF `/3DA` or `RichMediaSettings /Activation` dictionary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pdf3dActivation {
    /// Activation trigger name (`/A`, e.g. `"PO"`, `"PV"`, `"XA"`).
    pub trigger: Option<String>,
    /// Deactivation trigger name (`/D`, e.g. `"PI"`, `"PC"`, `"XD"`).
    pub deactivate: Option<String>,
    /// Active instantiation state (`/AIS`).
    pub active_state: Option<String>,
    /// Deactivated instantiation state (`/DIS`).
    pub inactive_state: Option<String>,
    /// Display toolbar flag (`/TB`).
    pub toolbar: Option<bool>,
    /// Display navigation panel flag (`/NP`).
    pub navigation_panel: Option<bool>,
    /// Transparent background flag (`/Transparent`, PDF 2.0).
    pub transparent: Option<bool>,
}

/// One parsed `/Subtype /3D` or `/Subtype /RichMedia` annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct Pdf3dAnnotation {
    /// Annotation indirect object id.
    pub object_id: PdfObjId,
    /// Annotation display name (`/NM` falling back to `/T`).
    pub name: Option<String>,
    /// Referenced stream or `/3DRef` object id from `/3DD`.
    pub stream_ref: Option<PdfObjId>,
    /// Resolved target stream status.
    pub stream_status: StreamLinkStatus,
    /// Activation settings (`/3DA` or `RichMediaSettings /Activation`).
    pub activation: Option<Pdf3dActivation>,
    /// Default view indirect object id (`/3DV`).
    pub default_view_ref: Option<PdfObjId>,
    /// True when `/3DV` resolved to a parsed view.
    pub default_view_resolved: bool,
    /// Additional view references (`/3DVA` or stream `/VA`).
    pub view_array_refs: Vec<PdfObjId>,
    /// Unresolved view references.
    pub unresolved_view_refs: Vec<PdfObjId>,
    /// True when sourced from a `/Subtype /RichMedia` annotation.
    pub is_rich_media: bool,
    /// Interactive flag (`/3DI`).
    pub interactive: Option<bool>,
    /// Annotation bounding rectangle (`/Rect`).
    pub rect: Option<[f64; 4]>,
    /// Zero-based page index when reachable from `/Catalog /Pages`.
    pub page_index: Option<usize>,
    /// Resolved page label when reachable from `/Catalog /Pages`.
    pub page_label: Option<String>,
    /// Optional page title when present on the page dictionary.
    pub page_title: Option<String>,
}

/// One graphical callout or markup annotation inside a review PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfCalloutAnnotation {
    /// Annotation indirect object id.
    pub object_id: PdfObjId,
    /// Annotation subtype (e.g. `"FreeText"`, `"Text"`, `"Callout"`, `"Markup"`, `"Highlight"`).
    pub subtype: String,
    /// Optional name (`/NM` or `/T`).
    pub name: Option<String>,
    /// Optional textual content (`/Contents`).
    pub contents: Option<String>,
    /// Optional linked view indirect ref (`/3DV`).
    pub view_ref: Option<PdfObjId>,
    /// True when `/3DV` resolved to a parsed view.
    pub view_resolved: bool,
    /// Optional linked node indirect ref (`/3DNode`).
    pub node_ref: Option<PdfObjId>,
    /// Resolved node name (`/N`) if present.
    pub node_name: Option<String>,
    /// True when `/3DNode` resolved to a parsed node dictionary.
    pub node_resolved: bool,
}

/// Kind of structured diagnostic reported while reading a PDF document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfDiagnosticKind {
    /// Stream used an unsupported `/Filter`.
    StreamFilterUnsupported,
    /// Stream was truncated, malformed, or failed decoding.
    StreamUnreadable,
    /// Document contained a separately tracked non-target 3D stream.
    UnsupportedPayload,
    /// Indirect reference could not be resolved or had the wrong type.
    LinkUnresolved,
    /// Scan or collection hit an explicit resource cap.
    ScanCapped,
    /// Cross-reference table was damaged and rebuilt by scanning.
    XrefRebuilt,
}

/// One diagnostic message emitted during PDF extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfDiagnostic {
    /// Machine-readable diagnostic category.
    pub kind: PdfDiagnosticKind,
    /// Concise detail message naming the object or filter.
    pub message: String,
}

/// Complete extraction result from a 3D PDF document.
pub struct PdfExtraction<'a> {
    /// Parsed `%PDF-M.m` header.
    pub header: PdfHeader,
    /// Extracted target 3D streams (sorted canonically by `(object_id, stream_offset)`).
    pub streams: Vec<Extracted3dStream<'a>>,
    /// Non-target 3D payloads tracked separately (e.g. U3D inside PRC read).
    pub unsupported_streams: Vec<OtherPdfStream>,
    /// Target streams that failed extraction or validation, keyed by object id.
    pub failed_stream_ids: BTreeMap<PdfObjId, String>,
    /// 3D and `RichMedia` annotations referencing models.
    pub annotations: Vec<Pdf3dAnnotation>,
    /// Typed 3D views extracted from `/Type /3DView` objects.
    pub views: Vec<Pdf3dView>,
    /// Graphic-only callout and markup annotations.
    pub callouts: Vec<PdfCalloutAnnotation>,
    /// Non-3D embedded file attachments.
    pub attachments: Vec<PdfAttachment>,
    /// Page metadata in document order.
    pub pages: Vec<PdfPageInfo>,
    /// Total unresolved indirect links recorded.
    pub unresolved_link_count: usize,
    /// Count of declared target-subtype 3D streams seen (even if unreadable).
    pub declared_target_annotations: usize,
    /// True if empty-password decryption succeeded on this document.
    pub encrypted: bool,
    /// Non-fatal diagnostics recorded while reading the PDF.
    pub diagnostics: Vec<PdfDiagnostic>,
}

/// Bounded detection of whether `view` is a 3D PDF carrying `target` models.
///
/// Uses the cross-reference table and page tree when `startxref` is present so
/// large 2D PDFs are rejected quickly without scanning stream payloads.
pub fn detect_pdf(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    target: Target3dFormat,
    prefix_matches: impl Fn(&[u8]) -> bool,
) -> Result<Confidence, CodecError> {
    let bytes = view.window();
    if parse_pdf_header(bytes).is_none() {
        return Ok(Confidence::No);
    }

    let budget = WorkBudget::new(MAX_PDF_SCAN_WORK);
    if crate::xref::find_last_startxref(bytes).is_some() {
        let doc = match PdfDoc::open(ctx, view, budget) {
            Ok(d) => d,
            Err(
                PdfError::PasswordRequired | PdfError::UnsupportedEncryption(_) | PdfError::NotPdf,
            ) => {
                return Ok(Confidence::No);
            }
            Err(PdfError::Codec(err @ CodecError::ResourceLimit(_))) => return Err(err),
            Err(_) => {
                return detect_bounded_prefix(ctx, view, target, &prefix_matches);
            }
        };
        let conf = detect_via_doc(&doc, target, &prefix_matches);
        if let Some(refusal) = ctx.resource_refusal() {
            return Err(CodecError::ResourceLimit(refusal));
        }
        if conf != Confidence::No {
            return Ok(conf);
        }
        // Only fall back to scanning indexed objects if the document lacked a catalog page tree.
        if doc.pages().is_empty() && doc.catalog().is_none() {
            return detect_bounded_prefix(ctx, view, target, &prefix_matches);
        }
        return Ok(Confidence::No);
    }

    detect_bounded_prefix(ctx, view, target, &prefix_matches)
}

fn detect_via_doc(
    doc: &PdfDoc<'_, '_>,
    target: Target3dFormat,
    prefix_matches: &impl Fn(&[u8]) -> bool,
) -> Confidence {
    let mut best = Confidence::No;
    let target_subtype = target.subtype_name();

    for page in doc.pages() {
        for annot_obj in doc.page_annots(&page) {
            let Some((_, annot_dict)) = doc.resolve_dict(&annot_obj) else {
                continue;
            };
            if dict_has_name(&annot_dict, b"Subtype", b"3D") {
                let Some(dd_obj) = annot_dict.get(b"3DD".as_slice()) else {
                    continue;
                };
                if let Some((stream_id, stream_ref)) = resolve_3d_stream_target(doc, dd_obj) {
                    let is_target = dict_has_name(&stream_ref.dict, b"Subtype", target_subtype);
                    if is_target {
                        if let Some(prefix) =
                            doc.probe_stream_prefix(&stream_ref, MAX_PDF_PROBE_BYTES)
                        {
                            if prefix_matches(&prefix) {
                                return Confidence::High;
                            }
                        }
                        if stream_id.is_some() {
                            best = best.max(Confidence::High);
                        }
                    } else if let Some(prefix) =
                        doc.probe_stream_prefix(&stream_ref, MAX_PDF_PROBE_BYTES)
                    {
                        if prefix_matches(&prefix) {
                            return Confidence::High;
                        }
                    }
                }
            } else if dict_has_name(&annot_dict, b"Subtype", b"RichMedia") {
                for (_, filespec_obj) in collect_rich_media_assets(doc, &annot_dict) {
                    if let Some((_, stream_ref, name)) = resolve_filespec_stream(doc, &filespec_obj)
                    {
                        if matches_embedded_target(
                            doc,
                            &stream_ref,
                            name.as_deref(),
                            target,
                            prefix_matches,
                        ) {
                            return Confidence::High;
                        }
                    }
                }
            }
        }
    }

    if let Some((_, catalog)) = doc.catalog() {
        if let Some(names_dict) = doc
            .resolve_dict_entry(&catalog, b"Names")
            .and_then(|o| o.as_dict().cloned())
        {
            if let Some(ef_tree) = names_dict.get(b"EmbeddedFiles".as_slice()) {
                for (key, filespec_obj) in doc.walk_name_tree(ef_tree) {
                    if let Some((_, stream_ref, name)) = resolve_filespec_stream(doc, &filespec_obj)
                    {
                        let eff_name = name.as_deref().or(Some(key.as_str()));
                        if matches_embedded_target(
                            doc,
                            &stream_ref,
                            eff_name,
                            target,
                            prefix_matches,
                        ) {
                            return Confidence::High;
                        }
                    }
                }
            }
        }
    }

    best
}

fn matches_embedded_target(
    doc: &PdfDoc<'_, '_>,
    stream_ref: &PdfStreamRef,
    filename: Option<&str>,
    target: Target3dFormat,
    prefix_matches: &impl Fn(&[u8]) -> bool,
) -> bool {
    if let Some(prefix) = doc.probe_stream_prefix(stream_ref, MAX_PDF_PROBE_BYTES) {
        if prefix_matches(&prefix) {
            return true;
        }
    }
    if dict_has_name(&stream_ref.dict, b"Subtype", target.subtype_name()) {
        return true;
    }
    if let Some(name) = filename {
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(target.extension()) {
            return true;
        }
    }
    false
}

/// Fast bounded scan used only for truncated prefixes lacking `startxref`.
fn detect_bounded_prefix(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    target: Target3dFormat,
    prefix_matches: &impl Fn(&[u8]) -> bool,
) -> Result<Confidence, CodecError> {
    let bytes = view.window();
    let scan_end = bytes.len().min(MAX_PDF_DETECT_BYTES);
    let scan = bytes.get(..scan_end).unwrap_or(bytes);
    let budget = WorkBudget::new(MAX_PDF_SCAN_WORK);
    let finder = memmem::Finder::new(b"stream");
    let target_subtype = target.subtype_name();
    let mut best = Confidence::No;
    let mut cursor: usize = 0;

    while let Some(rel) = finder.find(scan.get(cursor..).unwrap_or(&[])) {
        if !budget.charge() {
            break;
        }
        let Some(kw_pos) = cursor.checked_add(rel) else {
            break;
        };
        let Some(after_kw) = kw_pos.checked_add(6) else {
            break;
        };
        cursor = after_kw;
        if let Some(&prev) = scan.get(..kw_pos).and_then(<[u8]>::last) {
            if !crate::lex::is_ws(prev) && prev != b'>' {
                continue;
            }
        }
        let tail = scan.get(after_kw..).unwrap_or(&[]);
        let body_start = if tail.starts_with(b"\r\n") {
            after_kw.checked_add(2)
        } else if tail.starts_with(b"\n") || tail.starts_with(b"\r") {
            after_kw.checked_add(1)
        } else {
            None
        };
        let Some(body_start) = body_start else {
            continue;
        };
        // Find the `<<` dictionary immediately before `stream`.
        let mut dict_end = kw_pos;
        while let Some((&last, rest)) = scan.get(..dict_end).and_then(<[u8]>::split_last) {
            if !crate::lex::is_ws(last) {
                break;
            }
            dict_end = rest.len();
        }
        let Some(dict_start) = find_dict_start_rev(scan, dict_end) else {
            continue;
        };
        let Some(dict_slice) = scan.get(dict_start..dict_end) else {
            continue;
        };
        let mut lex = crate::lex::Lexer::new(dict_slice, 0);
        let Ok(PdfObj::Dict(dict)) = lex.parse_object(&budget) else {
            continue;
        };
        let is_target_subtype = dict_has_name(&dict, b"Subtype", target_subtype);
        let is_type_3d = dict_has_name(&dict, b"Type", b"3D");
        let filters = crate::filters::extract_filter_pipeline(&dict);
        let rest = bytes.get(body_start..).unwrap_or(&[]);
        let probe_hit = if filters.is_empty() {
            prefix_matches(rest)
        } else if filters.len() == 1
            && filters
                .first()
                .is_some_and(|f| matches!(f.name.as_str(), "FlateDecode" | "Fl"))
        {
            if crate::filters::is_zlib_header(rest) {
                if let Some(child) = crate::lex::relative_child(view, body_start, bytes.len()) {
                    ctx.inflate_probe(child, MAX_PDF_PROBE_BYTES, true)?
                        .is_some_and(|inflated| prefix_matches(&inflated))
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if probe_hit {
            return Ok(Confidence::High);
        }
        if is_target_subtype {
            if is_type_3d && rest.len() < 64 {
                best = best.max(Confidence::High);
            } else {
                best = best.max(Confidence::Medium);
            }
        }
    }
    Ok(best)
}

fn find_dict_start_rev(bytes: &[u8], end: usize) -> Option<usize> {
    let before = bytes.get(..end)?.strip_suffix(b">>")?;
    let floor = if end > 16_384 {
        end.abs_diff(16_384)
    } else {
        0
    };
    let mut pos = before.len();
    let mut depth: usize = 1;
    while pos > floor {
        pos = pos.checked_sub(1)?;
        if pos > floor {
            let prev = pos.checked_sub(1)?;
            let pair = bytes.get(prev..pos.checked_add(1)?)?;
            if pair == b">>" {
                depth = depth.checked_add(1)?;
                if depth > 32 {
                    return None;
                }
                pos = prev;
            } else if pair == b"<<" {
                depth = depth.checked_sub(1)?;
                pos = prev;
                if depth == 0 {
                    return Some(pos);
                }
            }
        }
    }
    None
}

/// Extracts all target 3D models, non-target 3D payloads, annotations, views,
/// callouts, page metadata, and attachments.
pub fn extract_3d_document<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    target: Target3dFormat,
    prefix_matches: impl Fn(&[u8]) -> bool,
    other_prefix_matches: impl Fn(&[u8]) -> bool,
) -> Result<PdfExtraction<'a>, PdfError> {
    let scan_work = MAX_PDF_SCAN_WORK
        .checked_add(root.window().len())
        .ok_or_else(|| CodecError::Malformed("PDF length overflows the scan budget".into()))?;
    let budget = WorkBudget::new(scan_work);
    let doc = PdfDoc::open(ctx, root, budget)?;
    let mut diagnostics = Vec::new();
    if doc.rebuilt_by_scan() {
        diagnostics.push(PdfDiagnostic {
            kind: PdfDiagnosticKind::XrefRebuilt,
            message: "PDF cross-reference table was missing or damaged and rebuilt by scan"
                .to_owned(),
        });
    }

    let pages = doc.pages();
    let mut streams: Vec<Extracted3dStream<'a>> = Vec::new();
    let mut stream_index_by_id: BTreeMap<PdfObjId, usize> = BTreeMap::new();
    let mut failed_stream_ids: BTreeMap<PdfObjId, String> = BTreeMap::new();
    let mut unsupported_streams: Vec<OtherPdfStream> = Vec::new();
    let mut unsupported_ids: BTreeMap<PdfObjId, String> = BTreeMap::new();
    let mut attachments: Vec<PdfAttachment> = Vec::new();
    let mut seen_attachment_streams: BTreeSet<PdfObjId> = BTreeSet::new();
    let mut seen_3d_streams: BTreeSet<PdfObjId> = BTreeSet::new();
    let mut stream_candidates: Vec<CandidateStream> = Vec::new();
    let mut annotations: Vec<Pdf3dAnnotation> = Vec::new();
    let mut callouts: Vec<PdfCalloutAnnotation> = Vec::new();
    let mut callouts_capped = false;
    let mut views = ViewSet::default();
    let mut default_view_ids: BTreeSet<PdfObjId> = BTreeSet::new();
    let mut unresolved_link_count: usize = 0;
    let mut declared_target_annotations: usize = 0;
    let mut annot_objs: Vec<(PdfObjId, PdfDict, Option<&PdfPageInfo>)> = Vec::new();
    let mut seen_annot_ids: BTreeSet<PdfObjId> = BTreeSet::new();
    let mut inline_ids = 1_u32..u32::MAX;

    let mut ctx_extract = FilespecCtx {
        doc: &doc,
        stream_candidates: &mut stream_candidates,
        attachments: &mut attachments,
        seen_attachment_streams: &mut seen_attachment_streams,
        seen_3d_streams: &mut seen_3d_streams,
        target,
        prefix_matches: &prefix_matches,
        other_prefix_matches: &other_prefix_matches,
    };

    // Catalog attachments: the embedded-file name tree and associated files.
    if let Some((_, catalog)) = doc.catalog() {
        if let Some(names_dict) = doc
            .resolve_dict_entry(&catalog, b"Names")
            .and_then(|o| o.as_dict().cloned())
        {
            if let Some(ef_tree) = names_dict.get(b"EmbeddedFiles".as_slice()) {
                for (tree_key, filespec_obj) in doc.walk_name_tree(ef_tree) {
                    process_filespec(
                        &mut ctx_extract,
                        &filespec_obj,
                        Some(&tree_key),
                        StreamEmbedding::EmbeddedFile,
                        None,
                    );
                }
            }
        }
        process_associated_files(&mut ctx_extract, &catalog, None);
    }

    // Page annotations and page associated files.
    for page in &pages {
        if let Some(page_dict) = doc
            .get_object(page.object_id.0)
            .and_then(|o| o.as_dict().cloned())
        {
            process_associated_files(&mut ctx_extract, &page_dict, Some(page));
        }
        for annot_obj in &doc.page_annots(page) {
            let Some((id, dict)) = doc.resolve_dict(annot_obj) else {
                continue;
            };
            // An annotation written inline has no object number. Object 0 heads
            // the free list, so `(0, n)` cannot collide with a real object.
            let Some(id) = id.or_else(|| inline_ids.next().map(|number| (0, number))) else {
                continue;
            };
            let Some(subtype) = dict.get(b"Subtype".as_slice()).and_then(PdfObj::as_name) else {
                continue;
            };
            match subtype {
                b"3D" | b"RichMedia" => {
                    if seen_annot_ids.insert(id) {
                        annot_objs.push((id, dict, Some(page)));
                    }
                }
                b"FileAttachment" => {
                    if let Some(filespec) = dict.get(b"FS".as_slice()) {
                        process_filespec(
                            &mut ctx_extract,
                            filespec,
                            None,
                            StreamEmbedding::EmbeddedFile,
                            Some(page),
                        );
                    }
                }
                other if is_callout_subtype(other) => {
                    if callouts.len() < MAX_PDF_CALLOUTS {
                        callouts.push(parse_callout(
                            &doc,
                            id,
                            other,
                            &dict,
                            &mut unresolved_link_count,
                            &mut diagnostics,
                        ));
                    } else {
                        callouts_capped = true;
                    }
                }
                _ => {}
            }
        }
    }

    for (annot_id, dict, page) in &annot_objs {
        queue_annotation_models(&mut ctx_extract, *annot_id, dict, *page);
    }

    // No model is reachable from the catalog and the page tree: read every
    // indexed object instead. Nothing else parses objects outside that graph.
    if ctx_extract.stream_candidates.is_empty() {
        let known_annots = annot_objs.len();
        let numbers: Vec<u32> = doc.xref.entries.keys().copied().collect();
        for obj_num in numbers {
            if !doc.budget.charge() {
                diagnostics.push(PdfDiagnostic {
                    kind: PdfDiagnosticKind::ScanCapped,
                    message: "PDF object walk stopped at its work budget".to_owned(),
                });
                break;
            }
            let generation = match doc.xref.get(obj_num) {
                Some(XrefEntry::InUse { generation, .. }) => generation,
                Some(XrefEntry::Compressed { .. }) => 0,
                _ => continue,
            };
            let obj_id = (obj_num, generation);
            match doc.get_object(obj_num) {
                Some(PdfObj::Stream(stream_ref)) => {
                    let subtype = stream_ref
                        .dict
                        .get(b"Subtype".as_slice())
                        .and_then(PdfObj::as_name);
                    let is_model = subtype == Some(target.subtype_name())
                        || subtype == Some(target.other_subtype_name())
                        || dict_has_name(&stream_ref.dict, b"Type", b"3D")
                        || dict_has_name(&stream_ref.dict, b"Type", b"EmbeddedFile");
                    if is_model && ctx_extract.seen_3d_streams.insert(obj_id) {
                        let embedding = if dict_has_name(&stream_ref.dict, b"Type", b"EmbeddedFile")
                        {
                            StreamEmbedding::EmbeddedFile
                        } else {
                            StreamEmbedding::Annotation3d
                        };
                        ctx_extract.stream_candidates.push(CandidateStream {
                            stream_ref,
                            embedding,
                            filename: None,
                            page_index: None,
                            page_label: None,
                            page_title: None,
                            annot_id: None,
                        });
                    }
                }
                Some(PdfObj::Dict(dict)) => {
                    if dict_has_name(&dict, b"Subtype", b"3D")
                        || dict_has_name(&dict, b"Subtype", b"RichMedia")
                    {
                        if seen_annot_ids.insert(obj_id) {
                            annot_objs.push((obj_id, dict, None));
                        }
                    } else if dict_has_name(&dict, b"Type", b"Filespec") {
                        process_filespec(
                            &mut ctx_extract,
                            &PdfObj::Ref(obj_id),
                            None,
                            StreamEmbedding::EmbeddedFile,
                            None,
                        );
                    } else if let Some(subtype) = dict
                        .get(b"Subtype".as_slice())
                        .and_then(PdfObj::as_name)
                        .filter(|name| is_callout_subtype(name))
                    {
                        if callouts.iter().all(|callout| callout.object_id != obj_id) {
                            if callouts.len() < MAX_PDF_CALLOUTS {
                                callouts.push(parse_callout(
                                    &doc,
                                    obj_id,
                                    subtype,
                                    &dict,
                                    &mut unresolved_link_count,
                                    &mut diagnostics,
                                ));
                            } else {
                                callouts_capped = true;
                            }
                        }
                    } else if dict_has_name(&dict, b"Type", b"3DView") {
                        views.add_ref(&doc, obj_id, &mut unresolved_link_count, &mut diagnostics);
                    }
                }
                _ => {}
            }
        }
        for (annot_id, dict, page) in annot_objs.iter().skip(known_annots) {
            queue_annotation_models(&mut ctx_extract, *annot_id, dict, *page);
        }
    }

    // Pass 3: Decode candidate 3D streams once each (shared across annotations via `/3DRef`).
    let mut anim_by_stream: BTreeMap<PdfObjId, PdfAnimationStyle> = BTreeMap::new();
    let mut stream_views: BTreeMap<PdfObjId, Vec<PdfObjId>> = BTreeMap::new();
    let mut stream_default: BTreeMap<PdfObjId, PdfObjId> = BTreeMap::new();
    for cand in stream_candidates {
        let obj_id = cand.stream_ref.object_id;
        let is_target_subtype =
            dict_has_name(&cand.stream_ref.dict, b"Subtype", target.subtype_name());
        let is_type_3d = dict_has_name(&cand.stream_ref.dict, b"Type", b"3D");
        let other_subtype = cand
            .stream_ref
            .dict
            .get(b"Subtype".as_slice())
            .and_then(PdfObj::as_name)
            .filter(|&name| {
                is_type_3d && name != target.subtype_name() || name == target.other_subtype_name()
            })
            .map(|name| String::from_utf8_lossy(name).into_owned());

        let owner_label = match obj_id {
            Some((o, g)) => format!("obj {o} {g} (offset {})", cand.stream_ref.body_offset),
            None => format!("offset {}", cand.stream_ref.body_offset),
        };

        let anim = cand
            .stream_ref
            .dict
            .get(b"AN".as_slice())
            .and_then(|obj| parse_animation_style(&doc, obj));
        let listed = view_list(&doc, &cand.stream_ref.dict, b"VA");
        let mut listed_ids = Vec::new();
        for item in &listed {
            if let Some(id) = views.add(&doc, item, &mut unresolved_link_count, &mut diagnostics) {
                views.bind(id, obj_id, anim.as_ref());
                listed_ids.push(id);
            }
        }
        if let (Some(sid), Some(choice)) = (obj_id, cand.stream_ref.dict.get(b"DV".as_slice())) {
            let chosen = views.select(
                &doc,
                choice,
                &listed_ids,
                &mut unresolved_link_count,
                &mut diagnostics,
            );
            if let Some(id) = chosen {
                views.bind(id, Some(sid), anim.as_ref());
                stream_default.insert(sid, id);
            }
        }
        if let Some(sid) = obj_id {
            stream_views.insert(sid, listed_ids);
            if let Some(ref a) = anim {
                anim_by_stream.insert(sid, a.clone());
            }
        }

        if is_target_subtype {
            declared_target_annotations =
                declared_target_annotations.checked_add(1).ok_or_else(|| {
                    PdfError::Codec(CodecError::Malformed("3D stream count overflow".into()))
                })?;
        }

        if !is_target_subtype {
            if let Some(other_name) = other_subtype {
                if unsupported_streams.len() >= MAX_PDF_UNSUPPORTED_STREAMS {
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::ScanCapped,
                        message: format!(
                            "PDF unsupported stream count reached limit ({MAX_PDF_UNSUPPORTED_STREAMS})"
                        ),
                    });
                } else {
                    let filter = crate::filters::filter_pipeline_label(
                        &doc.stream_filters(&cand.stream_ref),
                    );
                    let stored_len = match doc.stream_length(&cand.stream_ref) {
                        crate::document::StreamLen::Exact(n) => n,
                        crate::document::StreamLen::Truncated(_) => 0,
                    };
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::UnsupportedPayload,
                        message: format!(
                            "PDF stream in {owner_label} has non-{} subtype `/{other_name}` (filter `{filter}`) and is tracked separately",
                            target.label()
                        ),
                    });
                    if let Some(id) = obj_id {
                        unsupported_ids.insert(id, other_name.clone());
                    }
                    unsupported_streams.push(OtherPdfStream {
                        object_id: obj_id,
                        subtype: other_name,
                        filter,
                        stream_offset: cand.stream_ref.body_offset,
                        stored_len,
                    });
                }
                continue;
            }
        }

        if streams.len() >= MAX_PDF_STREAMS {
            diagnostics.push(PdfDiagnostic {
                kind: PdfDiagnosticKind::ScanCapped,
                message: format!(
                    "PDF {} stream count reached limit ({MAX_PDF_STREAMS})",
                    target.label()
                ),
            });
            break;
        }

        match doc.decode_stream(&cand.stream_ref) {
            Ok(decoded) => {
                if prefix_matches(decoded.view.window()) {
                    let idx = streams.len();
                    if let Some(id) = obj_id {
                        stream_index_by_id.insert(id, idx);
                    }
                    let mut ann_ids = Vec::new();
                    if let Some(aid) = cand.annot_id {
                        ann_ids.push(aid);
                    }
                    streams.push(Extracted3dStream {
                        object_id: obj_id,
                        embedding: cand.embedding,
                        compressed: decoded.compressed,
                        filters: decoded.filters,
                        decrypted: decoded.decrypted,
                        stored_len: decoded.stored_len,
                        stream_offset: cand.stream_ref.body_offset,
                        payload: decoded.view,
                        filename: cand.filename,
                        page_index: cand.page_index,
                        page_label: cand.page_label,
                        page_title: cand.page_title,
                        annotation_ids: ann_ids,
                        animation_style: anim,
                    });
                } else if !is_target_subtype && other_prefix_matches(decoded.view.window()) {
                    let other_name =
                        String::from_utf8_lossy(target.other_subtype_name()).into_owned();
                    let filter = crate::filters::filter_pipeline_label(
                        &doc.stream_filters(&cand.stream_ref),
                    );
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::UnsupportedPayload,
                        message: format!(
                            "PDF stream in {owner_label} carries {other_name} payload (filter `{filter}`) and is tracked separately"
                        ),
                    });
                    if let Some(id) = obj_id {
                        unsupported_ids.insert(id, other_name.clone());
                    }
                    unsupported_streams.push(OtherPdfStream {
                        object_id: obj_id,
                        subtype: other_name,
                        filter,
                        stream_offset: cand.stream_ref.body_offset,
                        stored_len: decoded.stored_len,
                    });
                } else if is_target_subtype {
                    let msg = format!(
                        "PDF /Subtype /{} stream in {owner_label} does not open with a valid {} header",
                        target.label(),
                        target.label()
                    );
                    if let Some(id) = obj_id {
                        failed_stream_ids.insert(id, msg.clone());
                    }
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::StreamUnreadable,
                        message: msg,
                    });
                }
            }
            Err(PdfError::PasswordRequired) => return Err(PdfError::PasswordRequired),
            Err(PdfError::UnsupportedEncryption(h)) => {
                return Err(PdfError::UnsupportedEncryption(h))
            }
            Err(PdfError::Codec(err @ CodecError::ResourceLimit(_))) => {
                return Err(PdfError::Codec(err));
            }
            Err(PdfError::UnsupportedFilter { filter }) => {
                if is_target_subtype {
                    let msg = format!(
                        "PDF /Subtype /{} stream in {owner_label} uses unsupported filter `{filter}`",
                        target.label()
                    );
                    if let Some(id) = obj_id {
                        failed_stream_ids.insert(id, msg.clone());
                    }
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::StreamFilterUnsupported,
                        message: msg,
                    });
                }
            }
            Err(err) => {
                if is_target_subtype {
                    let msg = format!(
                        "PDF /Subtype /{} stream in {owner_label} could not be decoded: {err}",
                        target.label()
                    );
                    if let Some(id) = obj_id {
                        failed_stream_ids.insert(id, msg.clone());
                    }
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::StreamUnreadable,
                        message: msg,
                    });
                }
            }
        }
    }

    // Pass 4: Build structured annotations and link shared streams / page info / views.
    for (annot_id, dict, page) in annot_objs {
        if annotations.len() >= MAX_PDF_ANNOTATIONS {
            diagnostics.push(PdfDiagnostic {
                kind: PdfDiagnosticKind::ScanCapped,
                message: format!("PDF 3D annotation count reached limit ({MAX_PDF_ANNOTATIONS})"),
            });
            break;
        }
        let is_rich_media = dict_has_name(&dict, b"Subtype", b"RichMedia");
        let name = doc
            .resolve_dict_entry(&dict, b"NM")
            .or_else(|| doc.resolve_dict_entry(&dict, b"T"))
            .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
        let interactive = doc
            .resolve_dict_entry(&dict, b"3DI")
            .and_then(|o| o.as_bool());
        let rect = doc
            .resolve_dict_entry(&dict, b"Rect")
            .and_then(|o| parse_f64_array::<4>(&doc, &o));

        let mut model_ids: Vec<PdfObjId> = Vec::new();
        let (stream_ref, stream_status, activation, default_choice, view_items) = if is_rich_media {
            for (_, filespec) in collect_rich_media_assets(&doc, &dict) {
                if let Some((_, sr, _)) = resolve_filespec_stream(&doc, &filespec) {
                    if let Some(id) = sr.object_id {
                        if stream_index_by_id.contains_key(&id) && !model_ids.contains(&id) {
                            model_ids.push(id);
                        }
                    }
                }
            }
            let first = model_ids.first().copied();
            let status = first.map_or(StreamLinkStatus::Missing, StreamLinkStatus::Readable);
            let (activation, choice) = parse_rich_media_settings(&doc, &dict);
            let content = doc
                .resolve_dict_entry(&dict, b"RichMediaContent")
                .and_then(|o| o.as_dict().cloned())
                .unwrap_or_default();
            let view_items = view_list(&doc, &content, b"Views");
            (first, status, activation, choice, view_items)
        } else {
            let raw_dd = dict.get(b"3DD".as_slice());
            let raw_ref = raw_dd.and_then(PdfObj::as_ref);
            let resolved_target = raw_dd.and_then(|o| resolve_3d_stream_target(&doc, o));
            let target_id = resolved_target.as_ref().and_then(|(id, _)| *id).or(raw_ref);
            let status = match target_id {
                Some(id) if stream_index_by_id.contains_key(&id) => StreamLinkStatus::Readable(id),
                Some(id) if failed_stream_ids.contains_key(&id) => {
                    bump(&mut unresolved_link_count);
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::LinkUnresolved,
                        message: format!(
                            "PDF /Subtype /3D annotation obj {} {} references failed {} stream obj {} {} via /3DD (no substitute selected)",
                            annot_id.0, annot_id.1, target.label(), id.0, id.1
                        ),
                    });
                    StreamLinkStatus::Failed(id)
                }
                Some(id) => {
                    if let Some(sub) = unsupported_ids.get(&id) {
                        StreamLinkStatus::UnsupportedPayload(id, sub.clone())
                    } else {
                        bump(&mut unresolved_link_count);
                        diagnostics.push(PdfDiagnostic {
                            kind: PdfDiagnosticKind::LinkUnresolved,
                            message: format!(
                                "PDF /Subtype /3D annotation obj {} {} has unresolved /3DD reference to obj {} {} (no substitute selected)",
                                annot_id.0, annot_id.1, id.0, id.1
                            ),
                        });
                        StreamLinkStatus::Unresolved(id)
                    }
                }
                None => StreamLinkStatus::Missing,
            };
            if let StreamLinkStatus::Readable(id) = status {
                model_ids.push(id);
            }
            let activation = dict
                .get(b"3DA".as_slice())
                .and_then(|o| doc.resolve_dict(o))
                .map(|(_, d)| parse_activation_dict(&doc, &d));
            let choice = dict.get(b"3DV".as_slice()).cloned();
            let view_items = view_list(&doc, &dict, b"3DVA");
            (target_id, status, activation, choice, view_items)
        };

        for sid in &model_ids {
            if let Some(s) = stream_index_by_id
                .get(sid)
                .and_then(|&idx| streams.get_mut(idx))
            {
                if is_rich_media && s.embedding == StreamEmbedding::EmbeddedFile {
                    s.embedding = StreamEmbedding::RichMedia;
                }
                if !s.annotation_ids.contains(&annot_id) {
                    s.annotation_ids.push(annot_id);
                }
                if s.page_index.is_none() {
                    s.page_index = page.map(|p| p.index);
                    s.page_label = page.map(|p| p.label.clone());
                    s.page_title = page.and_then(|p| p.title.clone());
                }
            }
        }

        let model = model_ids.first().copied();
        let anim = model.and_then(|sid| anim_by_stream.get(&sid)).cloned();
        let mut view_array_refs = Vec::new();
        let mut unresolved_view_refs = Vec::new();
        for item in &view_items {
            match views.add(&doc, item, &mut unresolved_link_count, &mut diagnostics) {
                Some(id) => {
                    views.bind(id, model, anim.as_ref());
                    views.place(id, rect);
                    view_array_refs.push(id);
                }
                None => {
                    if let Some(id) = item.as_ref() {
                        view_array_refs.push(id);
                        unresolved_view_refs.push(id);
                        bump(&mut unresolved_link_count);
                        diagnostics.push(PdfDiagnostic {
                            kind: PdfDiagnosticKind::LinkUnresolved,
                            message: format!(
                                "PDF /Subtype /3D annotation obj {} {} has unresolved /3DVA reference to obj {} {}",
                                annot_id.0, annot_id.1, id.0, id.1
                            ),
                        });
                    }
                }
            }
        }

        for &id in model_ids
            .iter()
            .filter_map(|sid| stream_views.get(sid))
            .flatten()
        {
            views.place(id, rect);
        }

        // The annotation's `/3DV` wins; without one the stream's `/DV` applies,
        // and without that the first listed view.
        let listed = model
            .and_then(|sid| stream_views.get(&sid))
            .filter(|listed| !listed.is_empty())
            .unwrap_or(&view_array_refs);
        let (default_view_ref, default_view_resolved) = match default_choice {
            Some(choice) => {
                let chosen = views.select(
                    &doc,
                    &choice,
                    listed,
                    &mut unresolved_link_count,
                    &mut diagnostics,
                );
                if let (None, Some(id)) = (chosen, choice.as_ref()) {
                    bump(&mut unresolved_link_count);
                    diagnostics.push(PdfDiagnostic {
                        kind: PdfDiagnosticKind::LinkUnresolved,
                        message: format!(
                            "PDF /Subtype /3D annotation obj {} {} has unresolved /3DV reference to obj {} {} (no substitute view selected)",
                            annot_id.0, annot_id.1, id.0, id.1
                        ),
                    });
                }
                (chosen.or_else(|| choice.as_ref()), chosen.is_some())
            }
            None => {
                let implied = model
                    .and_then(|sid| stream_default.get(&sid).copied())
                    .or_else(|| listed.first().copied());
                (implied, implied.is_some())
            }
        };
        if let Some(vid) = default_view_ref {
            if default_view_resolved {
                views.bind(vid, model, anim.as_ref());
                views.place(vid, rect);
                if model.is_some() {
                    default_view_ids.insert(vid);
                }
            }
        }

        annotations.push(Pdf3dAnnotation {
            object_id: annot_id,
            name,
            stream_ref,
            stream_status,
            activation,
            default_view_ref,
            default_view_resolved,
            view_array_refs,
            unresolved_view_refs,
            is_rich_media,
            interactive,
            rect,
            page_index: page.map(|p| p.index),
            page_label: page.map(|p| p.label.clone()),
            page_title: page.and_then(|p| p.title.clone()),
        });
    }

    for callout in &mut callouts {
        if let Some(vid) = callout.view_ref {
            let found = views.add(
                &doc,
                &PdfObj::Ref(vid),
                &mut unresolved_link_count,
                &mut diagnostics,
            );
            callout.view_resolved = found.is_some();
            if found.is_none() {
                bump(&mut unresolved_link_count);
                diagnostics.push(PdfDiagnostic {
                    kind: PdfDiagnosticKind::LinkUnresolved,
                    message: format!(
                        "PDF callout obj {} {} has unresolved /3DV reference to obj {} {}",
                        callout.object_id.0, callout.object_id.1, vid.0, vid.1
                    ),
                });
            }
        }
    }
    for (capped, what, limit) in [
        (callouts_capped, "callout annotation", MAX_PDF_CALLOUTS),
        (views.capped, "/Type /3DView", MAX_PDF_VIEWS),
    ] {
        if capped {
            diagnostics.push(PdfDiagnostic {
                kind: PdfDiagnosticKind::ScanCapped,
                message: format!("PDF {what} count reached limit ({limit})"),
            });
        }
    }

    // Canonical ordering independent of object layout order.
    streams.sort_by_key(|s| (s.object_id, s.stream_offset));
    unsupported_streams.sort_by_key(|s| (s.object_id, s.stream_offset));
    annotations.sort_by_key(|a| a.object_id);
    callouts.sort_by_key(|c| c.object_id);
    attachments.sort_by(|a, b| (a.stream_id, &a.name).cmp(&(b.stream_id, &b.name)));

    let mut views = views.list;
    for view in &mut views {
        if default_view_ids.contains(&view.object_id) {
            view.is_default = true;
        }
    }

    for (number, error) in doc.take_unreadable_objstms() {
        diagnostics.push(PdfDiagnostic {
            kind: match error {
                PdfError::UnsupportedFilter { .. } => PdfDiagnosticKind::StreamFilterUnsupported,
                _ => PdfDiagnosticKind::StreamUnreadable,
            },
            message: format!("PDF object stream {number} is unreadable: {error}"),
        });
    }
    // Object resolution answers `None` after a refusal; the refusal stands.
    if let Some(refusal) = ctx.resource_refusal() {
        return Err(CodecError::ResourceLimit(refusal).into());
    }
    if doc.budget.exhausted() {
        diagnostics.push(PdfDiagnostic {
            kind: PdfDiagnosticKind::ScanCapped,
            message: "PDF reading stopped at its work budget".to_owned(),
        });
    }

    if doc.had_bad_utf16() {
        diagnostics.push(PdfDiagnostic {
            kind: PdfDiagnosticKind::StreamUnreadable,
            message: "PDF text string contains malformed UTF-16; each bad unit or trailing byte is replaced".to_owned(),
        });
    }

    Ok(PdfExtraction {
        header: doc.header.clone(),
        streams,
        unsupported_streams,
        failed_stream_ids,
        annotations,
        views,
        callouts,
        attachments,
        pages,
        unresolved_link_count,
        declared_target_annotations,
        encrypted: doc.is_encrypted(),
        diagnostics,
    })
}

/// Views in the order the document lists them, one entry per view object.
#[derive(Default)]
struct ViewSet {
    list: Vec<Pdf3dView>,
    index: BTreeMap<PdfObjId, usize>,
    inline: u32,
    capped: bool,
}

impl ViewSet {
    /// Adds the view that `item` names or holds. A dictionary written inline
    /// gets the synthetic id `(0, n)`.
    fn add(
        &mut self,
        doc: &PdfDoc<'_, '_>,
        item: &PdfObj,
        unresolved: &mut usize,
        diagnostics: &mut Vec<PdfDiagnostic>,
    ) -> Option<PdfObjId> {
        match item {
            PdfObj::Ref(id) => self.add_ref(doc, *id, unresolved, diagnostics),
            PdfObj::Dict(dict) => {
                if let Some(found) = self
                    .list
                    .iter()
                    .find(|v| v.object_id.0 == 0 && v.same_as(dict))
                {
                    return Some(found.object_id);
                }
                self.inline = self.inline.checked_add(1)?;
                let id = (0, self.inline);
                self.push(doc, id, dict, unresolved, diagnostics)
            }
            _ => None,
        }
    }

    fn add_ref(
        &mut self,
        doc: &PdfDoc<'_, '_>,
        id: PdfObjId,
        unresolved: &mut usize,
        diagnostics: &mut Vec<PdfDiagnostic>,
    ) -> Option<PdfObjId> {
        if self.index.contains_key(&id) {
            return Some(id);
        }
        let dict = doc.get_object(id.0).and_then(|o| o.as_dict().cloned())?;
        self.push(doc, id, &dict, unresolved, diagnostics)
    }

    fn push(
        &mut self,
        doc: &PdfDoc<'_, '_>,
        id: PdfObjId,
        dict: &PdfDict,
        unresolved: &mut usize,
        diagnostics: &mut Vec<PdfDiagnostic>,
    ) -> Option<PdfObjId> {
        if self.list.len() >= MAX_PDF_VIEWS {
            self.capped = true;
            return None;
        }
        let view = parse_3d_view(doc, id, dict, unresolved, &mut |message| {
            diagnostics.push(PdfDiagnostic {
                kind: PdfDiagnosticKind::LinkUnresolved,
                message,
            });
        });
        self.index.insert(id, self.list.len());
        self.list.push(view);
        Some(id)
    }

    /// Records the model a view belongs to and that model's animation style.
    fn bind(&mut self, id: PdfObjId, stream: Option<PdfObjId>, anim: Option<&PdfAnimationStyle>) {
        if let Some(view) = self.index.get(&id).and_then(|&i| self.list.get_mut(i)) {
            view.stream_object_id = view.stream_object_id.or(stream);
            if view.animation_style.is_none() {
                view.animation_style = anim.cloned();
            }
        }
    }

    /// Records the size of the annotation that shows a view.
    fn place(&mut self, id: PdfObjId, rect: Option<[f64; 4]>) {
        let Some([x0, y0, x1, y1]) = rect else {
            return;
        };
        let size = [(x1 - x0).abs(), (y1 - y0).abs()];
        if size.iter().any(|side| !side.is_finite() || *side <= 0.0) {
            return;
        }
        if let Some(view) = self.index.get(&id).and_then(|&i| self.list.get_mut(i)) {
            view.viewport = view.viewport.or(Some(size));
        }
    }

    /// Resolves a `/3DV` or `/DV` value: a view, an index into `listed`, one
    /// of the names `/F` (first), `/L` (last) and `/D` (default), or the
    /// internal name (`/IN`) of a listed view.
    fn select(
        &mut self,
        doc: &PdfDoc<'_, '_>,
        choice: &PdfObj,
        listed: &[PdfObjId],
        unresolved: &mut usize,
        diagnostics: &mut Vec<PdfDiagnostic>,
    ) -> Option<PdfObjId> {
        match choice {
            PdfObj::Ref(_) | PdfObj::Dict(_) => self.add(doc, choice, unresolved, diagnostics),
            PdfObj::Int(index) => usize::try_from(*index)
                .ok()
                .and_then(|i| listed.get(i))
                .copied(),
            PdfObj::Name(name) => match name.as_slice() {
                b"F" | b"D" => listed.first().copied(),
                b"L" => listed.last().copied(),
                _ => None,
            },
            PdfObj::Str(raw) => {
                let wanted = doc.decode_text_string(raw);
                listed.iter().copied().find(|id| {
                    self.index
                        .get(id)
                        .and_then(|&i| self.list.get(i))
                        .is_some_and(|v| v.internal_name.as_deref() == Some(wanted.as_str()))
                })
            }
            _ => None,
        }
    }
}

/// The entries of the view array `dict[key]`.
fn view_list(doc: &PdfDoc<'_, '_>, dict: &PdfDict, key: &[u8]) -> Vec<PdfObj> {
    match doc.resolve_dict_entry(dict, key) {
        Some(PdfObj::Array(items)) => items.into_iter().take(MAX_PDF_VIEWS).collect(),
        _ => Vec::new(),
    }
}

/// Queues the model streams an annotation shows.
fn queue_annotation_models(
    ctx: &mut FilespecCtx<'_, '_, '_, '_, '_>,
    annot_id: PdfObjId,
    dict: &PdfDict,
    page: Option<&PdfPageInfo>,
) {
    let doc = ctx.doc;
    if dict_has_name(dict, b"Subtype", b"RichMedia") {
        for (asset_key, filespec_obj) in collect_rich_media_assets(doc, dict) {
            process_filespec(
                ctx,
                &filespec_obj,
                Some(&asset_key),
                StreamEmbedding::RichMedia,
                page,
            );
        }
    } else if let Some(dd_obj) = dict.get(b"3DD".as_slice()) {
        if let Some((Some(target_id), stream_ref)) = resolve_3d_stream_target(doc, dd_obj) {
            if ctx.seen_3d_streams.insert(target_id) {
                ctx.stream_candidates.push(CandidateStream {
                    stream_ref,
                    embedding: StreamEmbedding::Annotation3d,
                    filename: None,
                    page_index: page.map(|p| p.index),
                    page_label: page.map(|p| p.label.clone()),
                    page_title: page.and_then(|p| p.title.clone()),
                    annot_id: Some(annot_id),
                });
            }
        }
    }
}

/// Lists the files of a catalog or page `/AF` array.
fn process_associated_files(
    ctx: &mut FilespecCtx<'_, '_, '_, '_, '_>,
    owner: &PdfDict,
    page: Option<&PdfPageInfo>,
) {
    if let Some(PdfObj::Array(items)) = ctx.doc.resolve_dict_entry(owner, b"AF") {
        for filespec in items.into_iter().take(MAX_PDF_ATTACHMENTS) {
            process_filespec(ctx, &filespec, None, StreamEmbedding::EmbeddedFile, page);
        }
    }
}

fn is_callout_subtype(subtype: &[u8]) -> bool {
    matches!(
        subtype,
        b"FreeText" | b"Text" | b"Callout" | b"Markup" | b"Highlight"
    )
}

struct CandidateStream {
    stream_ref: PdfStreamRef,
    embedding: StreamEmbedding,
    filename: Option<String>,
    page_index: Option<usize>,
    page_label: Option<String>,
    page_title: Option<String>,
    annot_id: Option<PdfObjId>,
}

/// Resolves `/3DD` directly or through a `/Type /3DRef` shared-stream dictionary.
fn resolve_3d_stream_target(
    doc: &PdfDoc<'_, '_>,
    obj: &PdfObj,
) -> Option<(Option<PdfObjId>, PdfStreamRef)> {
    let mut current = obj.clone();
    let mut visited = BTreeSet::new();
    for _ in 0..8 {
        let obj_id = current.as_ref();
        if let Some(id) = obj_id {
            if !visited.insert(id.0) {
                return None;
            }
        }
        let resolved = doc.resolve(&current)?;
        match resolved {
            PdfObj::Stream(mut stream_ref) => {
                if stream_ref.object_id.is_none() {
                    stream_ref.object_id = obj_id;
                }
                return Some((stream_ref.object_id, stream_ref));
            }
            PdfObj::Dict(dict)
                if dict_has_name(&dict, b"Type", b"3DRef")
                    || dict.contains_key(b"3DD".as_slice()) =>
            {
                current = dict.get(b"3DD".as_slice())?.clone();
            }
            _ => return None,
        }
    }
    None
}

fn collect_rich_media_assets(doc: &PdfDoc<'_, '_>, annot_dict: &PdfDict) -> Vec<(String, PdfObj)> {
    let mut out = Vec::new();
    let Some(content_dict) = doc
        .resolve_dict_entry(annot_dict, b"RichMediaContent")
        .and_then(|o| o.as_dict().cloned())
    else {
        return out;
    };
    if let Some(assets_tree) = content_dict.get(b"Assets".as_slice()) {
        out.extend(doc.walk_name_tree(assets_tree));
    }
    if let Some(PdfObj::Array(configs)) = doc.resolve_dict_entry(&content_dict, b"Configurations") {
        for cfg in configs {
            let Some(cfg_dict) = doc.resolve(&cfg).and_then(|o| o.as_dict().cloned()) else {
                continue;
            };
            if let Some(PdfObj::Array(instances)) = doc.resolve_dict_entry(&cfg_dict, b"Instances")
            {
                for inst in instances {
                    let Some(inst_dict) = doc.resolve(&inst).and_then(|o| o.as_dict().cloned())
                    else {
                        continue;
                    };
                    if let Some(asset_obj) = inst_dict.get(b"Asset".as_slice()) {
                        out.push((String::new(), asset_obj.clone()));
                    }
                }
            }
        }
    }
    out
}

fn parse_rich_media_settings(
    doc: &PdfDoc<'_, '_>,
    annot_dict: &PdfDict,
) -> (Option<Pdf3dActivation>, Option<PdfObj>) {
    let Some(settings_dict) = doc
        .resolve_dict_entry(annot_dict, b"RichMediaSettings")
        .and_then(|o| o.as_dict().cloned())
    else {
        return (None, None);
    };
    let act_dict = doc
        .resolve_dict_entry(&settings_dict, b"Activation")
        .and_then(|o| o.as_dict().cloned());
    let view_ref = act_dict
        .as_ref()
        .and_then(|d| d.get(b"View".as_slice()))
        .cloned();
    let mut act = act_dict.as_ref().map(|d| Pdf3dActivation {
        trigger: d
            .get(b"Condition".as_slice())
            .and_then(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned()),
        deactivate: None,
        active_state: None,
        inactive_state: None,
        toolbar: None,
        navigation_panel: None,
        transparent: None,
    });
    if let Some(deact_dict) = doc
        .resolve_dict_entry(&settings_dict, b"Deactivation")
        .and_then(|o| o.as_dict().cloned())
    {
        let cond = deact_dict
            .get(b"Condition".as_slice())
            .and_then(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned());
        if let Some(ref mut a) = act {
            a.deactivate = cond;
        }
    }
    (act, view_ref)
}

fn parse_activation_dict(doc: &PdfDoc<'_, '_>, dict: &PdfDict) -> Pdf3dActivation {
    Pdf3dActivation {
        trigger: dict
            .get(b"A".as_slice())
            .and_then(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned()),
        deactivate: dict
            .get(b"D".as_slice())
            .and_then(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned()),
        active_state: dict
            .get(b"AIS".as_slice())
            .and_then(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned()),
        inactive_state: dict
            .get(b"DIS".as_slice())
            .and_then(PdfObj::as_name)
            .map(|n| String::from_utf8_lossy(n).into_owned()),
        toolbar: doc
            .resolve_dict_entry(dict, b"TB")
            .and_then(|o| o.as_bool()),
        navigation_panel: doc
            .resolve_dict_entry(dict, b"NP")
            .and_then(|o| o.as_bool()),
        transparent: doc
            .resolve_dict_entry(dict, b"Transparent")
            .and_then(|o| o.as_bool()),
    }
}

fn resolve_filespec_stream(
    doc: &PdfDoc<'_, '_>,
    filespec_obj: &PdfObj,
) -> Option<(Option<PdfObjId>, PdfStreamRef, Option<String>)> {
    let (fs_id, fs_dict) = doc.resolve_dict(filespec_obj)?;
    let filename = doc
        .resolve_dict_entry(&fs_dict, b"UF")
        .or_else(|| doc.resolve_dict_entry(&fs_dict, b"F"))
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let ef_dict = doc
        .resolve_dict_entry(&fs_dict, b"EF")
        .and_then(|o| o.as_dict().cloned())?;
    let stream_obj = ef_dict
        .get(b"UF".as_slice())
        .or_else(|| ef_dict.get(b"F".as_slice()))?;
    let stream_id = stream_obj.as_ref();
    let PdfObj::Stream(mut stream_ref) = doc.resolve(stream_obj)? else {
        return None;
    };
    if stream_ref.object_id.is_none() {
        stream_ref.object_id = stream_id;
    }
    Some((fs_id, stream_ref, filename))
}

struct FilespecCtx<'doc, 'a, 'ctx, 'p, 'o> {
    doc: &'doc PdfDoc<'a, 'ctx>,
    stream_candidates: &'doc mut Vec<CandidateStream>,
    attachments: &'doc mut Vec<PdfAttachment>,
    seen_attachment_streams: &'doc mut BTreeSet<PdfObjId>,
    seen_3d_streams: &'doc mut BTreeSet<PdfObjId>,
    target: Target3dFormat,
    prefix_matches: &'p dyn Fn(&[u8]) -> bool,
    other_prefix_matches: &'o dyn Fn(&[u8]) -> bool,
}

fn process_filespec(
    ctx: &mut FilespecCtx<'_, '_, '_, '_, '_>,
    filespec_obj: &PdfObj,
    fallback_name: Option<&str>,
    embedding: StreamEmbedding,
    page: Option<&PdfPageInfo>,
) {
    let doc = ctx.doc;
    let Some((fs_id, fs_dict)) = doc.resolve_dict(filespec_obj) else {
        return;
    };
    let name = doc
        .resolve_dict_entry(&fs_dict, b"UF")
        .or_else(|| doc.resolve_dict_entry(&fs_dict, b"F"))
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)))
        .or_else(|| fallback_name.filter(|s| !s.is_empty()).map(str::to_owned))
        .unwrap_or_default();
    let description = doc
        .resolve_dict_entry(&fs_dict, b"Desc")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let Some((_, stream_ref, _)) = resolve_filespec_stream(doc, filespec_obj) else {
        return;
    };
    let stream_id = stream_ref.object_id;
    let is_3d_target = matches_embedded_target(doc, &stream_ref, Some(&name), ctx.target, &|b| {
        (ctx.prefix_matches)(b)
    });
    let other_target = match ctx.target {
        Target3dFormat::Prc => Target3dFormat::U3d,
        Target3dFormat::U3d => Target3dFormat::Prc,
    };
    let is_3d_other = !is_3d_target
        && matches_embedded_target(doc, &stream_ref, Some(&name), other_target, &|b| {
            (ctx.other_prefix_matches)(b)
        });

    if is_3d_target || is_3d_other {
        if let Some(sid) = stream_id {
            if ctx.seen_3d_streams.insert(sid) {
                ctx.stream_candidates.push(CandidateStream {
                    stream_ref,
                    embedding,
                    filename: (!name.is_empty()).then_some(name),
                    page_index: page.map(|p| p.index),
                    page_label: page.map(|p| p.label.clone()),
                    page_title: page.and_then(|p| p.title.clone()),
                    annot_id: None,
                });
            }
        }
        return;
    }

    if ctx.attachments.len() >= MAX_PDF_ATTACHMENTS {
        return;
    }
    if let Some(sid) = stream_id {
        if !ctx.seen_attachment_streams.insert(sid) {
            return;
        }
    }
    let mime_type = stream_ref
        .dict
        .get(b"Subtype".as_slice())
        .and_then(PdfObj::as_name)
        .map(|n| String::from_utf8_lossy(n).into_owned());
    let params_size = doc
        .resolve_dict_entry(&stream_ref.dict, b"Params")
        .and_then(|o| o.as_dict().cloned())
        .and_then(|d| doc.resolve_dict_entry(&d, b"Size"))
        .and_then(|o| o.as_int())
        .and_then(|v| u64::try_from(v).ok());
    let dl_size = doc
        .resolve_dict_entry(&stream_ref.dict, b"DL")
        .and_then(|o| o.as_int())
        .and_then(|v| u64::try_from(v).ok());
    let stored_size = match doc.stream_length(&stream_ref) {
        crate::document::StreamLen::Exact(n) => u64::try_from(n).ok(),
        crate::document::StreamLen::Truncated(_) => None,
    };
    let is_cad_companion = is_cad_attachment(&name, mime_type.as_deref());
    ctx.attachments.push(PdfAttachment {
        filespec_id: fs_id,
        stream_id,
        name,
        mime_type,
        size: params_size.or(dl_size).or(stored_size),
        description,
        is_cad_companion,
    });
}

fn is_cad_attachment(name: &str, mime: Option<&str>) -> bool {
    let lower = name.to_ascii_lowercase();
    if [
        ".stp",
        ".step",
        ".stpz",
        ".p21",
        ".iges",
        ".igs",
        ".jt",
        ".sat",
        ".sab",
        ".x_t",
        ".x_b",
        ".prt",
        ".asm",
        ".sldprt",
        ".sldasm",
        ".catpart",
        ".catproduct",
        ".dwg",
        ".dxf",
        ".obj",
        ".stl",
        ".3mf",
        ".gltf",
        ".glb",
        ".brep",
        ".ifc",
        ".ipt",
        ".iam",
        ".3dm",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
    {
        return true;
    }
    if let Some(m) = mime {
        let ml = m.to_ascii_lowercase();
        if ml.contains("step")
            || ml.contains("iges")
            || ml.contains("model/")
            || ml.contains("cad")
            || ml.contains("jt")
        {
            return true;
        }
    }
    false
}

fn parse_callout(
    doc: &PdfDoc<'_, '_>,
    object_id: PdfObjId,
    subtype_bytes: &[u8],
    dict: &PdfDict,
    unresolved_link_count: &mut usize,
    diagnostics: &mut Vec<PdfDiagnostic>,
) -> PdfCalloutAnnotation {
    let subtype = String::from_utf8_lossy(subtype_bytes).into_owned();
    let name = doc
        .resolve_dict_entry(dict, b"NM")
        .or_else(|| doc.resolve_dict_entry(dict, b"T"))
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let contents = doc
        .resolve_dict_entry(dict, b"Contents")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    // A 3D markup names its view in `/ExData`, other annotations in `/3DV`.
    let view_ref = dict
        .get(b"3DV".as_slice())
        .and_then(PdfObj::as_ref)
        .or_else(|| {
            doc.resolve_dict_entry(dict, b"ExData")
                .and_then(|o| o.as_dict().and_then(|d| d.get(b"3DV".as_slice())).cloned())
                .and_then(|o| o.as_ref())
        });
    let node_raw = dict.get(b"3DNode".as_slice());
    let node_ref = node_raw.and_then(PdfObj::as_ref);
    let (node_name, node_resolved) = match node_ref {
        Some(target) => match doc.get_object(target.0).and_then(|o| o.as_dict().cloned()) {
            Some(nd) => {
                let parsed = parse_node_dict(doc, Some(target), &nd);
                (parsed.node_name, true)
            }
            None => {
                *unresolved_link_count = unresolved_link_count
                    .checked_add(1)
                    .unwrap_or(*unresolved_link_count);
                diagnostics.push(PdfDiagnostic {
                    kind: PdfDiagnosticKind::LinkUnresolved,
                    message: format!(
                        "PDF callout obj {} {} has unresolved /3DNode reference to obj {} {}",
                        object_id.0, object_id.1, target.0, target.1
                    ),
                });
                (None, false)
            }
        },
        None => (
            node_raw.and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw))),
            false,
        ),
    };
    PdfCalloutAnnotation {
        object_id,
        subtype,
        name,
        contents,
        view_ref,
        view_resolved: false,
        node_ref,
        node_name,
        node_resolved,
    }
}
