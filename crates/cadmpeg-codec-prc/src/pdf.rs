// SPDX-License-Identifier: Apache-2.0
//! Bounded 3D PDF container detection, embedded PRC stream extraction, and
//! ISO 32000-1 §13.6 3D annotation, view, node, cross-section, and callout
//! inventory with strict indirect-reference resolution.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compression::inflate_zlib_member;
use cadmpeg_core::decode::{DecodeContext, ExpandSpec, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SectionPlane, ViewCamera, ViewProjection, ViewSection};
use memchr::memmem;

use crate::loss::PrcLossCode;
use crate::prc;

/// PDF header scan window per ISO 32000-1 §7.5.2.
// resource-cap: MAX_PDF_HEADER_OFFSET = 1
const MAX_PDF_HEADER_OFFSET: usize = 1_024;

/// Maximum backward byte window searched for a stream dictionary before
/// `stream`.
// resource-cap: MAX_PDF_DICT_BYTES = 2
const MAX_PDF_DICT_BYTES: usize = 16_384;

/// Maximum nested dictionary depth accepted while matching `<< ... >>`.
// resource-cap: MAX_PDF_DICT_DEPTH = 2
const MAX_PDF_DICT_DEPTH: usize = 32;

/// Maximum embedded PRC streams collected from one PDF container.
// resource-cap: MAX_PDF_STREAMS = 2
const MAX_PDF_STREAMS: usize = 4_096;

/// Maximum non-PRC or unsupported 3D streams recorded separately.
// resource-cap: MAX_PDF_UNSUPPORTED_STREAMS = 2
const MAX_PDF_UNSUPPORTED_STREAMS: usize = 4_096;

/// Maximum indirect PDF objects indexed for order-independent resolution.
// resource-cap: MAX_PDF_OBJECTS = 2
const MAX_PDF_OBJECTS: usize = 65_536;

/// Maximum 3D annotations inventoried per PDF document.
// resource-cap: MAX_PDF_ANNOTATIONS = 2
const MAX_PDF_ANNOTATIONS: usize = 4_096;

/// Maximum `/Type /3DView` dictionaries parsed per PDF document.
// resource-cap: MAX_PDF_VIEWS = 2
const MAX_PDF_VIEWS: usize = 4_096;

/// Maximum `/Type /3DNode` overrides parsed per view.
// resource-cap: MAX_PDF_NODES_PER_VIEW = 2
const MAX_PDF_NODES_PER_VIEW: usize = 4_096;

/// Maximum `/Type /3DCrossSection` dictionaries parsed per view.
// resource-cap: MAX_PDF_SECTIONS_PER_VIEW = 2
const MAX_PDF_SECTIONS_PER_VIEW: usize = 1_024;

/// Maximum callout/markup annotations inventoried per PDF document.
// resource-cap: MAX_PDF_CALLOUTS = 2
const MAX_PDF_CALLOUTS: usize = 4_096;

/// Maximum elements read from one PDF array token.
// resource-cap: MAX_PDF_ARRAY_ITEMS = 2
const MAX_PDF_ARRAY_ITEMS: usize = 4_096;

/// Decompressed prefix window probed during PDF stream detection.
// resource-cap: MAX_PDF_PROBE_BYTES = 1
const MAX_PDF_PROBE_BYTES: usize = 128;

/// Local work budget capping stream-dictionary scans per PDF input.
// resource-cap: MAX_PDF_SCAN_WORK = 4
pub(crate) const MAX_PDF_SCAN_WORK: usize = 1 << 20;

/// Four-byte ECMA-363 U3D signature detected only to classify non-PRC payloads
/// separately.
const U3D_SIGNATURE: &[u8; 4] = b"U3D\0";

/// Parsed `%PDF-M.m` header signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdfHeader {
    pub(crate) version: String,
    pub(crate) header_offset: usize,
}

/// How a PRC stream is attached inside a PDF document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrcEmbedding {
    /// Standard PDF 3D stream dictionary carrying `/Subtype /PRC`.
    Annotation3d,
    /// Embedded file / `RichMedia` stream whose payload opens with a valid PRC
    /// header.
    EmbeddedFile,
}

impl PrcEmbedding {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Annotation3d => "3d-annotation",
            Self::EmbeddedFile => "embedded-file",
        }
    }
}

/// Filter classification for a PDF stream dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PdfFilter {
    None,
    FlateDecode,
    Unsupported(String),
}

impl PdfFilter {
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::None => "none",
            Self::FlateDecode => "FlateDecode",
            Self::Unsupported(name) => name.as_str(),
        }
    }
}

/// One PRC stream extracted from a 3D PDF container.
pub(crate) struct ExtractedPrcStream<'a> {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) embedding: PrcEmbedding,
    pub(crate) compressed: bool,
    pub(crate) stored_len: usize,
    pub(crate) stream_offset: usize,
    pub(crate) payload: View<'a>,
}

/// One non-PRC or unsupported 3D payload kept separately from PRC streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OtherPdfStream {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) subtype: String,
    pub(crate) filter: String,
    pub(crate) stream_offset: usize,
    pub(crate) stored_len: usize,
}

/// Resolution status of a `/3DD` stream link on a 3D annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamLinkStatus {
    /// `/3DD` resolves to a readable PRC stream object.
    Readable((u32, u32)),
    /// `/3DD` points to a PRC stream that failed extraction or validation.
    Failed((u32, u32)),
    /// `/3DD` points to a separately identified non-PRC stream (e.g. `/U3D`).
    UnsupportedPayload((u32, u32), String),
    /// `/3DD` indirect reference could not be resolved to any stream object.
    Unresolved((u32, u32)),
    /// Annotation carried no `/3DD` stream reference.
    Missing,
}

impl StreamLinkStatus {
    pub(crate) const fn label(&self) -> &'static str {
        match self {
            Self::Readable(_) => "readable",
            Self::Failed(_) => "failed",
            Self::UnsupportedPayload(_, _) => "unsupported-payload",
            Self::Unresolved(_) => "unresolved",
            Self::Missing => "missing",
        }
    }
}

/// Activation summary from a PDF `/3DA` dictionary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Pdf3dActivation {
    pub(crate) trigger: Option<String>,
    pub(crate) deactivate: Option<String>,
    pub(crate) toolbar: Option<bool>,
    pub(crate) navigation_panel: Option<bool>,
}

/// One parsed `/Subtype /3D` PDF annotation dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pdf3dAnnotation {
    pub(crate) object_id: (u32, u32),
    pub(crate) name: Option<String>,
    pub(crate) stream_ref: Option<(u32, u32)>,
    pub(crate) stream_status: StreamLinkStatus,
    pub(crate) activation: Option<Pdf3dActivation>,
    pub(crate) default_view_ref: Option<(u32, u32)>,
    pub(crate) default_view_resolved: bool,
    pub(crate) view_array_refs: Vec<(u32, u32)>,
    pub(crate) unresolved_view_refs: Vec<(u32, u32)>,
}

/// Projection dictionary from `/Type /3DView` `/P`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Pdf3dProjection {
    /// Perspective projection with field-of-view angle in radians.
    Perspective { fov_radians: f64 },
    /// Orthographic projection with positive scale / view height.
    Orthographic { scale: f64 },
}

/// One `/Type /3DNode` override attached to a 3D view.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pdf3dNodeOverride {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) node_name: Option<String>,
    pub(crate) visible: Option<bool>,
    pub(crate) opacity: Option<f64>,
    pub(crate) matrix: Option<[f64; 12]>,
}

/// One `/Type /3DCrossSection` plane attached to a 3D view.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pdf3dCrossSection {
    pub(crate) object_id: Option<(u32, u32)>,
    pub(crate) center: Option<[f64; 3]>,
    pub(crate) orientation_deg: Option<[f64; 3]>,
    pub(crate) plane_opacity: Option<f64>,
    pub(crate) intersection_visible: Option<bool>,
}

impl Pdf3dCrossSection {
    /// Converts this PDF cross-section plane into a neutral [`SectionPlane`].
    ///
    /// Per ISO 32000-1 §13.6.4.4, `/O` stores X/Y/Z Euler rotations in degrees
    /// applied to `(0, 0, 1)`; absent `/O` defaults to `(0, 0, 1)`.
    pub(crate) fn to_section_plane(&self) -> Option<SectionPlane> {
        let [cx, cy, cz] = self.center?;
        let origin = FinitePoint3::new(Point3::new(cx, cy, cz))?;
        let [rx, ry, rz] = self.orientation_deg.unwrap_or([0.0, 0.0, 0.0]);
        let normal_vec = rotate_z_unit_by_euler_deg(rx, ry, rz);
        let normal = UnitVector3::normalized(normal_vec)?;
        Some(SectionPlane::new(origin, normal, true))
    }
}

/// One parsed `/Type /3DView` dictionary.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pdf3dView {
    pub(crate) object_id: (u32, u32),
    pub(crate) external_name: Option<String>,
    pub(crate) internal_name: Option<String>,
    pub(crate) u3d_path: Option<String>,
    pub(crate) camera_to_world: Option<[f64; 12]>,
    pub(crate) center_of_orbit: Option<f64>,
    pub(crate) projection: Option<Pdf3dProjection>,
    pub(crate) nodes: Vec<Pdf3dNodeOverride>,
    pub(crate) cross_sections: Vec<Pdf3dCrossSection>,
    pub(crate) unresolved_node_refs: Vec<(u32, u32)>,
    pub(crate) unresolved_section_refs: Vec<(u32, u32)>,
    pub(crate) is_default: bool,
}

impl Pdf3dView {
    /// Display name (`/XN` falling back to `/IN`). Never used for identity.
    pub(crate) fn display_name(&self) -> Option<&str> {
        self.external_name
            .as_deref()
            .or(self.internal_name.as_deref())
    }

    /// Converts camera parameters (`/C2W`, `/CO`, `/P`) into a neutral
    /// [`ViewCamera`].
    pub(crate) fn to_view_camera(&self) -> Option<ViewCamera> {
        let c2w = self.camera_to_world?;
        let co = self.center_of_orbit?;
        if !co.is_finite() || co <= 0.0 {
            return None;
        }
        let proj = self.projection?;
        let projection = match proj {
            Pdf3dProjection::Perspective { fov_radians } => ViewProjection::Perspective {
                field_of_view: InteriorAngle::new(fov_radians)?,
            },
            Pdf3dProjection::Orthographic { scale } => ViewProjection::Orthographic {
                height: PositiveLength::new(scale)?,
            },
        };
        // ISO 32000-1 §13.6.4.1: row-vector 4x3 transform `[a b c d e f g h i tx ty tz]`
        // places camera +Y in row 1 `(d, e, f)`, +Z (away from target) in row 2
        // `(g, h, i)`, and eye position in row 3 `(tx, ty, tz)`.
        let up_raw = Vector3::new(c2w[3], c2w[4], c2w[5]);
        let back_dir = UnitVector3::normalized(Vector3::new(c2w[6], c2w[7], c2w[8]))?;
        let up = UnitVector3::normalized(up_raw)?;
        let eye = FinitePoint3::new(Point3::new(c2w[9], c2w[10], c2w[11]))?;
        let back = back_dir.as_raw();
        let target = FinitePoint3::new(Point3::new(
            c2w[9] - back.x * co,
            c2w[10] - back.y * co,
            c2w[11] - back.z * co,
        ))?;
        Some(ViewCamera {
            eye,
            target,
            up,
            projection,
        })
    }

    /// Converts resolved cross-sections into a neutral [`ViewSection`].
    pub(crate) fn to_view_section(&self) -> Option<ViewSection> {
        let planes: Vec<SectionPlane> = self
            .cross_sections
            .iter()
            .filter_map(Pdf3dCrossSection::to_section_plane)
            .collect();
        if planes.is_empty() {
            return None;
        }
        let mut section = ViewSection::new(false);
        section.planes = planes;
        Some(section)
    }
}

/// One graphical callout or markup annotation inside a review PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdfCalloutAnnotation {
    pub(crate) object_id: (u32, u32),
    pub(crate) subtype: String,
    pub(crate) name: Option<String>,
    pub(crate) contents: Option<String>,
    pub(crate) view_ref: Option<(u32, u32)>,
    pub(crate) view_resolved: bool,
    pub(crate) node_ref: Option<(u32, u32)>,
    pub(crate) node_name: Option<String>,
    pub(crate) node_resolved: bool,
}

/// Extracted 3D PDF container state.
pub(crate) struct PdfDocument<'a> {
    pub(crate) header: PdfHeader,
    pub(crate) prc_streams: Vec<ExtractedPrcStream<'a>>,
    pub(crate) unsupported_streams: Vec<OtherPdfStream>,
    pub(crate) failed_stream_ids: BTreeMap<(u32, u32), String>,
    pub(crate) annotations: Vec<Pdf3dAnnotation>,
    pub(crate) views: Vec<Pdf3dView>,
    pub(crate) callouts: Vec<PdfCalloutAnnotation>,
    pub(crate) unresolved_link_count: usize,
    pub(crate) declared_prc_annotations: usize,
}

#[derive(Debug, Clone, Copy)]
struct PdfObjectSpan {
    dict_start: usize,
    dict_end: usize,
}

#[derive(Debug, Clone, Copy)]
enum PdfArrayItem<'a> {
    Ref((u32, u32)),
    InlineDict(&'a [u8]),
    Other(&'a [u8]),
}

/// Parses a `%PDF-M.m` header within the leading header window.
pub(crate) fn parse_pdf_header(bytes: &[u8]) -> Option<PdfHeader> {
    let window = &bytes[..bytes.len().min(MAX_PDF_HEADER_OFFSET)];
    let offset = memmem::find(window, b"%PDF-")?;
    // Allow only optional UTF-8 BOM and ASCII whitespace before `%PDF-`.
    let leading = &window[..offset];
    let leading = leading.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(leading);
    if !leading.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let version_bytes = bytes.get(offset..)?.get(5..8)?;
    if !version_bytes[0].is_ascii_digit()
        || version_bytes[1] != b'.'
        || !version_bytes[2].is_ascii_digit()
    {
        return None;
    }
    let version = String::from_utf8(version_bytes.to_vec()).ok()?;
    Some(PdfHeader {
        version,
        header_offset: offset,
    })
}

/// Detects whether `view` is a 3D PDF carrying an embedded PRC stream.
///
/// Ordinary 2D PDFs and U3D-only 3D PDFs return [`Confidence::No`].
pub(crate) fn detect_pdf(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
) -> Result<Confidence, CodecError> {
    let bytes = view.window();
    if parse_pdf_header(bytes).is_none() {
        return Ok(Confidence::No);
    }
    let budget = WorkBudget::new(MAX_PDF_SCAN_WORK);
    let mut best = Confidence::No;
    let mut cursor = 0_usize;
    let finder = memmem::Finder::new(b"stream");

    while let Some(rel) = finder.find(bytes.get(cursor..).unwrap_or(&[])) {
        if !budget.charge() {
            break;
        }
        let Some(kw_pos) = cursor.checked_add(rel) else {
            break;
        };
        let Some(body_start) = stream_body_start(bytes, kw_pos) else {
            cursor = match kw_pos.checked_add(6) {
                Some(next) => next,
                None => break,
            };
            continue;
        };
        let Some((dict_start, dict_end)) = find_preceding_dictionary(bytes, kw_pos) else {
            cursor = body_start;
            continue;
        };
        let dict = &bytes[dict_start..dict_end];
        let is_subtype_prc = has_top_level_name_pair(dict, b"Subtype", b"PRC");
        let is_type_3d = has_top_level_name_pair(dict, b"Type", b"3D");
        let filter = parse_filter(dict);
        let declared_len = parse_direct_length(dict);

        let body_available = &bytes[body_start..];
        let next_cursor = advance_past_stream(bytes, body_start, declared_len);

        if is_subtype_prc {
            if matches_prc_payload_prefix(ctx, view, body_start, &filter)? {
                return Ok(Confidence::High);
            }
            if is_type_3d && body_available.len() < prc::MIN_HEADER_PREFIX_LEN {
                best = best.max(Confidence::High);
            } else if body_available.len() < prc::MIN_HEADER_PREFIX_LEN
                || matches!(filter, PdfFilter::Unsupported(_))
            {
                best = best.max(Confidence::Medium);
            }
        } else if matches_prc_payload_prefix(ctx, view, body_start, &filter)? {
            return Ok(Confidence::High);
        }

        cursor = next_cursor;
    }

    Ok(best)
}

/// Extracts all embedded PRC streams and 3D PDF metadata using the default
/// [`MAX_PDF_SCAN_WORK`] budget.
pub(crate) fn extract_prc_streams<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    losses: &mut Vec<LossNote>,
) -> Result<PdfDocument<'a>, CodecError> {
    extract_prc_streams_with_budget(ctx, root, &WorkBudget::new(MAX_PDF_SCAN_WORK), losses)
}

/// Extracts all embedded PRC streams and 3D PDF metadata under `budget`.
pub(crate) fn extract_prc_streams_with_budget<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    budget: &WorkBudget,
    losses: &mut Vec<LossNote>,
) -> Result<PdfDocument<'a>, CodecError> {
    let bytes = root.window();
    let header = parse_pdf_header(bytes)
        .ok_or_else(|| CodecError::WrongFormat("input does not open with a %PDF- header".into()))?;

    let mut prc_streams = Vec::new();
    let mut unsupported_streams = Vec::new();
    let mut failed_stream_ids = BTreeMap::new();
    let mut readable_prc_ids = BTreeSet::new();
    let mut unsupported_ids = BTreeMap::new();
    let mut declared_prc_annotations = 0_usize;
    let mut cursor = header.header_offset;
    let finder = memmem::Finder::new(b"stream");

    while let Some(rel) = finder.find(bytes.get(cursor..).unwrap_or(&[])) {
        if !budget.charge() {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF stream scan stopped at work budget ({MAX_PDF_SCAN_WORK} stream steps)"
            )));
            break;
        }
        let Some(kw_pos) = cursor.checked_add(rel) else {
            break;
        };
        let Some(body_start) = stream_body_start(bytes, kw_pos) else {
            cursor = match kw_pos.checked_add(6) {
                Some(next) => next,
                None => break,
            };
            continue;
        };
        let Some((dict_start, dict_end)) = find_preceding_dictionary(bytes, kw_pos) else {
            cursor = body_start;
            continue;
        };
        let dict = &bytes[dict_start..dict_end];
        let is_subtype_prc = has_top_level_name_pair(dict, b"Subtype", b"PRC");
        let is_type_3d = has_top_level_name_pair(dict, b"Type", b"3D");
        let subtype_name = top_level_name_value(dict, b"Subtype");
        let filter = parse_filter(dict);
        let declared_len = parse_direct_length(dict);
        let object_id = parse_preceding_object_id(bytes, dict_start);
        let owner_label = format_stream_owner(object_id, body_start);

        if is_subtype_prc {
            declared_prc_annotations = declared_prc_annotations
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("PDF PRC annotation count overflow"))?;
        }

        let next_cursor = advance_past_stream(bytes, body_start, declared_len);

        // Identify non-PRC 3D payloads (including U3D) separately without ever
        // counting them as PRC.
        if !is_subtype_prc {
            let is_prc_prefix = matches_prc_payload_prefix(ctx, root, body_start, &filter)?;
            if !is_prc_prefix {
                let detected_other = subtype_name
                    .filter(|name| is_type_3d || *name == b"U3D")
                    .map(|name| String::from_utf8_lossy(name).into_owned())
                    .or_else(|| {
                        if matches_u3d_prefix(ctx, root, body_start, &filter) {
                            Some("U3D".to_owned())
                        } else {
                            None
                        }
                    });
                if let Some(other_subtype) = detected_other {
                    record_unsupported_stream(
                        &mut unsupported_streams,
                        &mut unsupported_ids,
                        losses,
                        OtherPdfStream {
                            object_id,
                            subtype: other_subtype,
                            filter: filter.label().to_owned(),
                            stream_offset: body_start,
                            stored_len: declared_len
                                .unwrap_or_else(|| bytes.get(body_start..).map_or(0, <[u8]>::len)),
                        },
                        &owner_label,
                    );
                }
                cursor = next_cursor;
                continue;
            }
        }

        if prc_streams.len() >= MAX_PDF_STREAMS {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF PRC stream count reached limit ({MAX_PDF_STREAMS})"
            )));
            break;
        }

        let stream_end = check_stream_bounds(bytes, body_start, declared_len);
        let raw_end = match stream_end {
            StreamBounds::Complete(end) => end,
            StreamBounds::Truncated(reason) => {
                if is_subtype_prc {
                    let msg =
                        format!("PDF /Subtype /PRC stream in {owner_label} is truncated: {reason}");
                    if let Some(id) = object_id {
                        failed_stream_ids.insert(id, msg.clone());
                    }
                    losses.push(PrcLossCode::PdfStreamUnreadable.note(msg));
                }
                cursor = next_cursor;
                continue;
            }
        };

        match filter {
            PdfFilter::Unsupported(ref name) => {
                if is_subtype_prc {
                    let msg = format!(
                        "PDF /Subtype /PRC stream in {owner_label} uses unsupported filter `{name}`"
                    );
                    if let Some(id) = object_id {
                        failed_stream_ids.insert(id, msg.clone());
                    }
                    losses.push(PrcLossCode::PdfStreamFilterUnsupported.note(msg));
                }
            }
            PdfFilter::None => {
                let Some(payload) = prc::relative_child(root, body_start, raw_end) else {
                    if is_subtype_prc {
                        let msg = format!(
                            "PDF /Subtype /PRC stream span {body_start}..{raw_end} in {owner_label} lies outside input"
                        );
                        if let Some(id) = object_id {
                            failed_stream_ids.insert(id, msg.clone());
                        }
                        losses.push(PrcLossCode::PdfStreamUnreadable.note(msg));
                    }
                    cursor = next_cursor;
                    continue;
                };
                let effective_payload = trim_to_declared_prc_size(payload);
                if prc::looks_like_prc_header(effective_payload.window()) {
                    if let Some(id) = object_id {
                        readable_prc_ids.insert(id);
                    }
                    prc_streams.push(ExtractedPrcStream {
                        object_id,
                        embedding: if is_subtype_prc {
                            PrcEmbedding::Annotation3d
                        } else {
                            PrcEmbedding::EmbeddedFile
                        },
                        compressed: false,
                        stored_len: effective_payload.window().len(),
                        stream_offset: body_start,
                        payload: effective_payload,
                    });
                } else if is_subtype_prc {
                    let msg = format!(
                        "PDF /Subtype /PRC stream in {owner_label} does not open with a valid PRC header"
                    );
                    if let Some(id) = object_id {
                        failed_stream_ids.insert(id, msg.clone());
                    }
                    losses.push(PrcLossCode::PdfStreamUnreadable.note(msg));
                }
            }
            PdfFilter::FlateDecode => {
                let Some(encoded_view) = prc::relative_child(root, body_start, raw_end) else {
                    if is_subtype_prc {
                        let msg = format!(
                            "PDF /Subtype /PRC FlateDecode stream span {body_start}..{raw_end} in {owner_label} lies outside input"
                        );
                        if let Some(id) = object_id {
                            failed_stream_ids.insert(id, msg.clone());
                        }
                        losses.push(PrcLossCode::PdfStreamUnreadable.note(msg));
                    }
                    cursor = next_cursor;
                    continue;
                };
                match inflate_zlib_member(ctx, encoded_view, ExpandSpec::Unknown) {
                    Ok((expanded, consumed)) => {
                        let effective_payload = trim_to_declared_prc_size(expanded);
                        if prc::looks_like_prc_header(effective_payload.window()) {
                            if let Some(id) = object_id {
                                readable_prc_ids.insert(id);
                            }
                            prc_streams.push(ExtractedPrcStream {
                                object_id,
                                embedding: if is_subtype_prc {
                                    PrcEmbedding::Annotation3d
                                } else {
                                    PrcEmbedding::EmbeddedFile
                                },
                                compressed: true,
                                stored_len: declared_len.unwrap_or(consumed),
                                stream_offset: body_start,
                                payload: effective_payload,
                            });
                        } else if is_subtype_prc {
                            let msg = format!(
                                "decompressed PDF /Subtype /PRC stream in {owner_label} does not open with a valid PRC header"
                            );
                            if let Some(id) = object_id {
                                failed_stream_ids.insert(id, msg.clone());
                            }
                            losses.push(PrcLossCode::PdfStreamUnreadable.note(msg));
                        }
                    }
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Err(error) => {
                        if is_subtype_prc {
                            let msg = format!(
                                "PDF /Subtype /PRC FlateDecode stream in {owner_label} failed decompression: {error}"
                            );
                            if let Some(id) = object_id {
                                failed_stream_ids.insert(id, msg.clone());
                            }
                            losses.push(PrcLossCode::PdfStreamUnreadable.note(msg));
                        }
                    }
                }
            }
        }

        cursor = next_cursor;
    }

    // Canonicalize order by owning PDF object ID so reversing object order
    // produces identical structured extraction.
    prc_streams.sort_by_key(|stream| (stream.object_id, stream.stream_offset));
    unsupported_streams.sort_by_key(|stream| (stream.object_id, stream.stream_offset));

    let objects = index_pdf_objects(bytes, header.header_offset, budget);
    let mut unresolved_link_count = 0_usize;
    let mut views = parse_pdf_3d_views(bytes, &objects, losses, &mut unresolved_link_count);
    let view_ids: BTreeSet<(u32, u32)> = views.iter().map(|v| v.object_id).collect();
    let annot_ctx = AnnotationParseContext {
        bytes,
        objects: &objects,
        readable_prc_ids: &readable_prc_ids,
        failed_stream_ids: &failed_stream_ids,
        unsupported_ids: &unsupported_ids,
        view_ids: &view_ids,
    };
    let annotations = parse_pdf_3d_annotations(&annot_ctx, losses, &mut unresolved_link_count);
    let default_view_ids: BTreeSet<(u32, u32)> = annotations
        .iter()
        .filter(|annot| matches!(annot.stream_status, StreamLinkStatus::Readable(_)))
        .filter_map(|annot| {
            annot
                .default_view_resolved
                .then_some(annot.default_view_ref)
                .flatten()
        })
        .collect();
    for view in &mut views {
        if default_view_ids.contains(&view.object_id) {
            view.is_default = true;
        }
    }
    let callouts = parse_pdf_callouts(
        bytes,
        &objects,
        &view_ids,
        losses,
        &mut unresolved_link_count,
    );

    Ok(PdfDocument {
        header,
        prc_streams,
        unsupported_streams,
        failed_stream_ids,
        annotations,
        views,
        callouts,
        unresolved_link_count,
        declared_prc_annotations,
    })
}

fn record_unsupported_stream(
    unsupported_streams: &mut Vec<OtherPdfStream>,
    unsupported_ids: &mut BTreeMap<(u32, u32), String>,
    losses: &mut Vec<LossNote>,
    entry: OtherPdfStream,
    owner_label: &str,
) {
    if unsupported_streams.len() >= MAX_PDF_UNSUPPORTED_STREAMS {
        losses.push(PrcLossCode::PdfScanCapped.note(format!(
            "PDF unsupported stream count reached limit ({MAX_PDF_UNSUPPORTED_STREAMS})"
        )));
        return;
    }
    losses.push(PrcLossCode::PdfUnsupportedPayload.note(format!(
        "PDF stream in {owner_label} has non-PRC subtype `/{}` (filter `{}`) and is tracked separately",
        entry.subtype, entry.filter
    )));
    if let Some(id) = entry.object_id {
        unsupported_ids.insert(id, entry.subtype.clone());
    }
    unsupported_streams.push(entry);
}

fn format_stream_owner(object_id: Option<(u32, u32)>, offset: usize) -> String {
    match object_id {
        Some((obj, gen_num)) => format!("obj {obj} {gen_num} (offset {offset})"),
        None => format!("offset {offset}"),
    }
}

enum StreamBounds {
    Complete(usize),
    Truncated(String),
}

fn check_stream_bounds(
    bytes: &[u8],
    body_start: usize,
    declared_len: Option<usize>,
) -> StreamBounds {
    if let Some(len) = declared_len {
        let Some(end) = body_start.checked_add(len) else {
            return StreamBounds::Truncated(format!("declared /Length {len} overflows input"));
        };
        if end > bytes.len() {
            let available = bytes.get(body_start..).map_or(0, <[u8]>::len);
            return StreamBounds::Truncated(format!(
                "declared /Length {len} exceeds remaining {available} bytes"
            ));
        }
        return StreamBounds::Complete(end);
    }
    if let Some(rel) = bytes
        .get(body_start..)
        .and_then(|rest| memmem::find(rest, b"endstream"))
    {
        let Some(mut end) = body_start.checked_add(rel) else {
            return StreamBounds::Truncated("stream end offset overflows".to_owned());
        };
        if end > body_start && bytes.get(end.abs_diff(1)) == Some(&b'\n') {
            end = end.abs_diff(1);
            if end > body_start && bytes.get(end.abs_diff(1)) == Some(&b'\r') {
                end = end.abs_diff(1);
            }
        } else if end > body_start && bytes.get(end.abs_diff(1)) == Some(&b'\r') {
            end = end.abs_diff(1);
        }
        return StreamBounds::Complete(end);
    }
    StreamBounds::Truncated("missing endstream terminator".to_owned())
}

fn index_pdf_objects(
    bytes: &[u8],
    start_offset: usize,
    budget: &WorkBudget,
) -> BTreeMap<(u32, u32), PdfObjectSpan> {
    let mut objects = BTreeMap::new();
    let finder = memmem::Finder::new(b"obj");
    let mut cursor = start_offset;
    while let Some(rel) = finder.find(&bytes[cursor..]) {
        if objects.len() >= MAX_PDF_OBJECTS || !budget.charge() {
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
            if !is_pdf_whitespace(prev) {
                continue;
            }
        }
        if let Some(&after) = bytes.get(after_kw) {
            if !is_pdf_whitespace(after) && after != b'<' {
                continue;
            }
        }
        let dict_start = skip_pdf_ws(bytes, after_kw);
        let Some(dict_head_end) = dict_start.checked_add(2) else {
            continue;
        };
        if bytes.get(dict_start..dict_head_end) != Some(b"<<") {
            continue;
        }
        let Some(object_id) = parse_preceding_object_id(bytes, dict_start) else {
            continue;
        };
        let Some(dict_end) = find_matching_dict_end(bytes, dict_start) else {
            continue;
        };
        objects.insert(
            object_id,
            PdfObjectSpan {
                dict_start,
                dict_end,
            },
        );
        cursor = dict_end;
    }
    objects
}

fn record_unresolved(count: &mut usize) {
    *count = count.checked_add(1).unwrap_or(*count);
}

fn parse_pdf_3d_views(
    bytes: &[u8],
    objects: &BTreeMap<(u32, u32), PdfObjectSpan>,
    losses: &mut Vec<LossNote>,
    unresolved_link_count: &mut usize,
) -> Vec<Pdf3dView> {
    let mut views = Vec::new();
    for (&object_id, span) in objects {
        if views.len() >= MAX_PDF_VIEWS {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF /Type /3DView count reached limit ({MAX_PDF_VIEWS})"
            )));
            break;
        }
        let dict = &bytes[span.dict_start..span.dict_end];
        if !has_top_level_name_pair(dict, b"Type", b"3DView") {
            continue;
        }
        let external_name = extract_top_level_value_slice(dict, b"XN").and_then(parse_pdf_string);
        let internal_name = extract_top_level_value_slice(dict, b"IN").and_then(parse_pdf_string);
        let u3d_path = extract_top_level_value_slice(dict, b"U3DPath").and_then(parse_pdf_string);
        let camera_to_world =
            extract_top_level_value_slice(dict, b"C2W").and_then(parse_fixed_f64_array::<12>);
        let center_of_orbit = extract_top_level_value_slice(dict, b"CO").and_then(parse_pdf_f64);
        let projection = extract_top_level_value_slice(dict, b"P").and_then(|val| {
            if let Some(target) = parse_indirect_ref(val) {
                let target_span = objects.get(&target)?;
                parse_projection_dict(&bytes[target_span.dict_start..target_span.dict_end])
            } else {
                parse_projection_dict(val)
            }
        });
        if let Some(p_val) = extract_top_level_value_slice(dict, b"P") {
            if let Some(target) = parse_indirect_ref(p_val) {
                if !objects.contains_key(&target) {
                    record_unresolved(unresolved_link_count);
                    losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                        "PDF /Type /3DView obj {} {} has unresolved /P reference to obj {} {}",
                        object_id.0, object_id.1, target.0, target.1
                    )));
                }
            }
        }

        let mut nodes = Vec::new();
        let mut unresolved_node_refs = Vec::new();
        if let Some(na_val) = extract_top_level_value_slice(dict, b"NA") {
            for item in parse_array_items(na_val, MAX_PDF_NODES_PER_VIEW) {
                match item {
                    PdfArrayItem::Ref(target) => match objects.get(&target) {
                        Some(target_span) => {
                            let node_dict = &bytes[target_span.dict_start..target_span.dict_end];
                            if has_top_level_name_pair(node_dict, b"Type", b"3DNode")
                                || extract_top_level_value_slice(node_dict, b"N").is_some()
                            {
                                nodes.push(parse_node_dict(Some(target), node_dict));
                            } else {
                                unresolved_node_refs.push(target);
                                record_unresolved(unresolved_link_count);
                                losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                                    "PDF /Type /3DView obj {} {} /NA target obj {} {} is not a /Type /3DNode dictionary",
                                    object_id.0, object_id.1, target.0, target.1
                                )));
                            }
                        }
                        None => {
                            unresolved_node_refs.push(target);
                            record_unresolved(unresolved_link_count);
                            losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                                "PDF /Type /3DView obj {} {} has unresolved /NA reference to obj {} {}",
                                object_id.0, object_id.1, target.0, target.1
                            )));
                        }
                    },
                    PdfArrayItem::InlineDict(node_dict) => {
                        nodes.push(parse_node_dict(None, node_dict));
                    }
                    PdfArrayItem::Other(_) => {}
                }
            }
        }

        let mut cross_sections = Vec::new();
        let mut unresolved_section_refs = Vec::new();
        if let Some(sa_val) = extract_top_level_value_slice(dict, b"SA") {
            for item in parse_array_items(sa_val, MAX_PDF_SECTIONS_PER_VIEW) {
                match item {
                    PdfArrayItem::Ref(target) => match objects.get(&target) {
                        Some(target_span) => {
                            let sa_dict = &bytes[target_span.dict_start..target_span.dict_end];
                            if has_top_level_name_pair(sa_dict, b"Type", b"3DCrossSection")
                                || extract_top_level_value_slice(sa_dict, b"C").is_some()
                            {
                                cross_sections
                                    .push(parse_cross_section_dict(Some(target), sa_dict));
                            } else {
                                unresolved_section_refs.push(target);
                                record_unresolved(unresolved_link_count);
                                losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                                    "PDF /Type /3DView obj {} {} /SA target obj {} {} is not a /Type /3DCrossSection dictionary",
                                    object_id.0, object_id.1, target.0, target.1
                                )));
                            }
                        }
                        None => {
                            unresolved_section_refs.push(target);
                            record_unresolved(unresolved_link_count);
                            losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                                "PDF /Type /3DView obj {} {} has unresolved /SA reference to obj {} {}",
                                object_id.0, object_id.1, target.0, target.1
                            )));
                        }
                    },
                    PdfArrayItem::InlineDict(sa_dict) => {
                        cross_sections.push(parse_cross_section_dict(None, sa_dict));
                    }
                    PdfArrayItem::Other(_) => {}
                }
            }
        }

        views.push(Pdf3dView {
            object_id,
            external_name,
            internal_name,
            u3d_path,
            camera_to_world,
            center_of_orbit,
            projection,
            nodes,
            cross_sections,
            unresolved_node_refs,
            unresolved_section_refs,
            is_default: false,
        });
    }
    views
}

struct AnnotationParseContext<'a> {
    bytes: &'a [u8],
    objects: &'a BTreeMap<(u32, u32), PdfObjectSpan>,
    readable_prc_ids: &'a BTreeSet<(u32, u32)>,
    failed_stream_ids: &'a BTreeMap<(u32, u32), String>,
    unsupported_ids: &'a BTreeMap<(u32, u32), String>,
    view_ids: &'a BTreeSet<(u32, u32)>,
}

fn parse_pdf_3d_annotations(
    ctx: &AnnotationParseContext<'_>,
    losses: &mut Vec<LossNote>,
    unresolved_link_count: &mut usize,
) -> Vec<Pdf3dAnnotation> {
    let bytes = ctx.bytes;
    let objects = ctx.objects;
    let readable_prc_ids = ctx.readable_prc_ids;
    let failed_stream_ids = ctx.failed_stream_ids;
    let unsupported_ids = ctx.unsupported_ids;
    let view_ids = ctx.view_ids;
    let mut annotations = Vec::new();
    for (&object_id, span) in objects {
        if annotations.len() >= MAX_PDF_ANNOTATIONS {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF /Subtype /3D annotation count reached limit ({MAX_PDF_ANNOTATIONS})"
            )));
            break;
        }
        let dict = &bytes[span.dict_start..span.dict_end];
        if !has_top_level_name_pair(dict, b"Subtype", b"3D") {
            continue;
        }
        let name = extract_top_level_value_slice(dict, b"NM")
            .or_else(|| extract_top_level_value_slice(dict, b"T"))
            .and_then(parse_pdf_string);
        let stream_ref = extract_top_level_value_slice(dict, b"3DD").and_then(parse_indirect_ref);
        let stream_status = match stream_ref {
            Some(target) if readable_prc_ids.contains(&target) => {
                StreamLinkStatus::Readable(target)
            }
            Some(target) if failed_stream_ids.contains_key(&target) => {
                record_unresolved(unresolved_link_count);
                losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                    "PDF /Subtype /3D annotation obj {} {} references failed PRC stream obj {} {} via /3DD (no substitute selected)",
                    object_id.0, object_id.1, target.0, target.1
                )));
                StreamLinkStatus::Failed(target)
            }
            Some(target) => {
                if let Some(subtype) = unsupported_ids.get(&target) {
                    StreamLinkStatus::UnsupportedPayload(target, subtype.clone())
                } else {
                    record_unresolved(unresolved_link_count);
                    losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                        "PDF /Subtype /3D annotation obj {} {} has unresolved /3DD reference to obj {} {} (no substitute selected)",
                        object_id.0, object_id.1, target.0, target.1
                    )));
                    StreamLinkStatus::Unresolved(target)
                }
            }
            None => StreamLinkStatus::Missing,
        };

        let activation = extract_top_level_value_slice(dict, b"3DA").and_then(|val| {
            let act_dict = if let Some(target) = parse_indirect_ref(val) {
                let target_span = objects.get(&target)?;
                &bytes[target_span.dict_start..target_span.dict_end]
            } else {
                val
            };
            Some(Pdf3dActivation {
                trigger: top_level_name_value(act_dict, b"A")
                    .map(|n| String::from_utf8_lossy(n).into_owned()),
                deactivate: top_level_name_value(act_dict, b"D")
                    .map(|n| String::from_utf8_lossy(n).into_owned()),
                toolbar: extract_top_level_value_slice(act_dict, b"TB").and_then(parse_pdf_bool),
                navigation_panel: extract_top_level_value_slice(act_dict, b"NP")
                    .and_then(parse_pdf_bool),
            })
        });

        let default_view_ref =
            extract_top_level_value_slice(dict, b"3DV").and_then(parse_indirect_ref);
        let default_view_resolved = match default_view_ref {
            Some(target) if view_ids.contains(&target) => true,
            Some(target) => {
                record_unresolved(unresolved_link_count);
                losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                    "PDF /Subtype /3D annotation obj {} {} has unresolved /3DV reference to obj {} {} (no substitute view selected)",
                    object_id.0, object_id.1, target.0, target.1
                )));
                false
            }
            None => false,
        };

        let mut view_array_refs = Vec::new();
        let mut unresolved_view_refs = Vec::new();
        if let Some(va_val) = extract_top_level_value_slice(dict, b"3DVA") {
            for item in parse_array_items(va_val, MAX_PDF_ARRAY_ITEMS) {
                if let PdfArrayItem::Ref(target) = item {
                    view_array_refs.push(target);
                    if !view_ids.contains(&target) {
                        unresolved_view_refs.push(target);
                        record_unresolved(unresolved_link_count);
                        losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                            "PDF /Subtype /3D annotation obj {} {} has unresolved /3DVA reference to obj {} {}",
                            object_id.0, object_id.1, target.0, target.1
                        )));
                    }
                }
            }
        }

        annotations.push(Pdf3dAnnotation {
            object_id,
            name,
            stream_ref,
            stream_status,
            activation,
            default_view_ref,
            default_view_resolved,
            view_array_refs,
            unresolved_view_refs,
        });
    }
    annotations
}

fn parse_pdf_callouts(
    bytes: &[u8],
    objects: &BTreeMap<(u32, u32), PdfObjectSpan>,
    view_ids: &BTreeSet<(u32, u32)>,
    losses: &mut Vec<LossNote>,
    unresolved_link_count: &mut usize,
) -> Vec<PdfCalloutAnnotation> {
    let mut callouts = Vec::new();
    for (&object_id, span) in objects {
        if callouts.len() >= MAX_PDF_CALLOUTS {
            losses.push(PrcLossCode::PdfScanCapped.note(format!(
                "PDF callout annotation count reached limit ({MAX_PDF_CALLOUTS})"
            )));
            break;
        }
        let dict = &bytes[span.dict_start..span.dict_end];
        let Some(subtype_bytes) = top_level_name_value(dict, b"Subtype") else {
            continue;
        };
        if !matches!(
            subtype_bytes,
            b"FreeText" | b"Text" | b"Callout" | b"Markup" | b"Highlight"
        ) {
            continue;
        }
        let subtype = String::from_utf8_lossy(subtype_bytes).into_owned();
        let name = extract_top_level_value_slice(dict, b"NM")
            .or_else(|| extract_top_level_value_slice(dict, b"T"))
            .and_then(parse_pdf_string);
        let contents = extract_top_level_value_slice(dict, b"Contents").and_then(parse_pdf_string);
        let view_ref = extract_top_level_value_slice(dict, b"3DV").and_then(parse_indirect_ref);
        let view_resolved = match view_ref {
            Some(target) if view_ids.contains(&target) => true,
            Some(target) => {
                record_unresolved(unresolved_link_count);
                losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                    "PDF callout obj {} {} has unresolved /3DV reference to obj {} {}",
                    object_id.0, object_id.1, target.0, target.1
                )));
                false
            }
            None => false,
        };
        let node_val = extract_top_level_value_slice(dict, b"3DNode");
        let node_ref = node_val.and_then(parse_indirect_ref);
        let (node_name, node_resolved) = match node_ref {
            Some(target) => match objects.get(&target) {
                Some(target_span) => {
                    let node_dict = &bytes[target_span.dict_start..target_span.dict_end];
                    let parsed = parse_node_dict(Some(target), node_dict);
                    (parsed.node_name, true)
                }
                None => {
                    record_unresolved(unresolved_link_count);
                    losses.push(PrcLossCode::PdfLinkUnresolved.note(format!(
                        "PDF callout obj {} {} has unresolved /3DNode reference to obj {} {}",
                        object_id.0, object_id.1, target.0, target.1
                    )));
                    (None, false)
                }
            },
            None => (node_val.and_then(parse_pdf_string), false),
        };
        callouts.push(PdfCalloutAnnotation {
            object_id,
            subtype,
            name,
            contents,
            view_ref,
            view_resolved,
            node_ref,
            node_name,
            node_resolved,
        });
    }
    callouts
}

fn parse_projection_dict(dict: &[u8]) -> Option<Pdf3dProjection> {
    let subtype = top_level_name_value(dict, b"Subtype")?;
    match subtype {
        b"P" => {
            let fov = extract_top_level_value_slice(dict, b"FOV").and_then(parse_pdf_f64)?;
            let fov_radians = if fov > std::f64::consts::PI {
                fov.to_radians()
            } else {
                fov
            };
            Some(Pdf3dProjection::Perspective { fov_radians })
        }
        b"O" => {
            let scale = extract_top_level_value_slice(dict, b"OS").and_then(parse_pdf_f64)?;
            Some(Pdf3dProjection::Orthographic { scale })
        }
        _ => None,
    }
}

fn parse_node_dict(object_id: Option<(u32, u32)>, dict: &[u8]) -> Pdf3dNodeOverride {
    let node_name = extract_top_level_value_slice(dict, b"N").and_then(parse_pdf_string);
    let visible = extract_top_level_value_slice(dict, b"V").and_then(parse_pdf_bool);
    let opacity = extract_top_level_value_slice(dict, b"O").and_then(parse_pdf_f64);
    let matrix = extract_top_level_value_slice(dict, b"M").and_then(parse_fixed_f64_array::<12>);
    Pdf3dNodeOverride {
        object_id,
        node_name,
        visible,
        opacity,
        matrix,
    }
}

fn parse_cross_section_dict(object_id: Option<(u32, u32)>, dict: &[u8]) -> Pdf3dCrossSection {
    let center = extract_top_level_value_slice(dict, b"C").and_then(parse_fixed_f64_array::<3>);
    let orientation_deg =
        extract_top_level_value_slice(dict, b"O").and_then(parse_fixed_f64_array::<3>);
    let plane_opacity = extract_top_level_value_slice(dict, b"PO").and_then(parse_pdf_f64);
    let intersection_visible = extract_top_level_value_slice(dict, b"IV").and_then(parse_pdf_bool);
    Pdf3dCrossSection {
        object_id,
        center,
        orientation_deg,
        plane_opacity,
        intersection_visible,
    }
}

fn rotate_z_unit_by_euler_deg(rx_deg: f64, ry_deg: f64, rz_deg: f64) -> Vector3 {
    let (sx, cx) = rx_deg.to_radians().sin_cos();
    let (sy, cy) = ry_deg.to_radians().sin_cos();
    let (sz, cz) = rz_deg.to_radians().sin_cos();
    // Apply Rz * Ry * Rx to (0, 0, 1).
    let y1 = -sx;
    let z1 = cx;
    let x2 = sy * z1;
    let z2 = cy * z1;
    let x3 = x2 * cz - y1 * sz;
    let y3 = x2 * sz + y1 * cz;
    Vector3::new(x3, y3, z2)
}

fn trim_to_declared_prc_size(view: View<'_>) -> View<'_> {
    if let Ok(header) = prc::parse_header(view) {
        if let Ok(declared) = usize::try_from(header.file_size) {
            if declared <= view.window().len() {
                if let Some(trimmed) = prc::relative_child(view, 0, declared) {
                    return trimmed;
                }
            }
        }
    }
    view
}

fn matches_prc_payload_prefix(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    body_start: usize,
    filter: &PdfFilter,
) -> Result<bool, CodecError> {
    let bytes = view.window();
    let Some(rest) = bytes.get(body_start..) else {
        return Ok(false);
    };
    match filter {
        PdfFilter::None => Ok(prc::looks_like_prc_header(rest)),
        PdfFilter::FlateDecode => {
            if !is_zlib_header(rest) {
                return Ok(false);
            }
            let Some(slice) = prc::relative_child(view, body_start, bytes.len()) else {
                return Ok(false);
            };
            let Some(inflated) = ctx.inflate_probe(slice, MAX_PDF_PROBE_BYTES, true)? else {
                return Ok(false);
            };
            Ok(prc::looks_like_prc_header(&inflated))
        }
        PdfFilter::Unsupported(_) => Ok(false),
    }
}

fn matches_u3d_prefix(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    body_start: usize,
    filter: &PdfFilter,
) -> bool {
    let bytes = view.window();
    let Some(rest) = bytes.get(body_start..) else {
        return false;
    };
    match filter {
        PdfFilter::None => rest.starts_with(U3D_SIGNATURE),
        PdfFilter::FlateDecode => {
            if !is_zlib_header(rest) {
                return false;
            }
            let Some(slice) = prc::relative_child(view, body_start, bytes.len()) else {
                return false;
            };
            matches!(
                ctx.inflate_probe(slice, MAX_PDF_PROBE_BYTES, true),
                Ok(Some(inflated)) if inflated.starts_with(U3D_SIGNATURE)
            )
        }
        PdfFilter::Unsupported(_) => false,
    }
}

fn is_zlib_header(bytes: &[u8]) -> bool {
    let Some(&[cmf, flg]) = bytes.get(..2) else {
        return false;
    };
    (cmf & 0x0f) == 8
        && (cmf >> 4) <= 7
        && ((u16::from(cmf) << 8) | u16::from(flg)).is_multiple_of(31)
}

fn stream_body_start(bytes: &[u8], kw_pos: usize) -> Option<usize> {
    // Reject `endstream` or identifiers ending in `stream`.
    if let Some(&prev) = bytes.get(..kw_pos).and_then(<[u8]>::last) {
        if !is_pdf_whitespace(prev) && prev != b'>' {
            return None;
        }
    }
    let after = kw_pos.checked_add(6)?;
    let tail = bytes.get(after..)?;
    if tail.starts_with(b"\r\n") {
        after.checked_add(2)
    } else if tail.starts_with(b"\n") || tail.starts_with(b"\r") {
        after.checked_add(1)
    } else {
        None
    }
}

fn advance_past_stream(bytes: &[u8], body_start: usize, declared_len: Option<usize>) -> usize {
    if let Some(len) = declared_len {
        let Some(after_body) = body_start.checked_add(len) else {
            return bytes.len();
        };
        let Some(tail) = bytes.get(after_body..) else {
            return bytes.len();
        };
        let scan_len = tail.len().min(32);
        let scan = tail.get(..scan_len).unwrap_or(tail);
        if let Some(rel) = memmem::find(scan, b"endstream") {
            return after_body
                .checked_add(rel)
                .and_then(|pos| pos.checked_add(9))
                .unwrap_or(bytes.len());
        }
        return after_body;
    }
    if let Some(rest) = bytes.get(body_start..) {
        if let Some(rel) = memmem::find(rest, b"endstream") {
            return body_start
                .checked_add(rel)
                .and_then(|pos| pos.checked_add(9))
                .unwrap_or(bytes.len());
        }
    }
    bytes.len()
}

/// Finds the balanced `<< ... >>` dictionary immediately preceding `stream`.
fn find_preceding_dictionary(bytes: &[u8], kw_pos: usize) -> Option<(usize, usize)> {
    let mut end = kw_pos;
    while let Some((&last, rest)) = bytes.get(..end).and_then(<[u8]>::split_last) {
        if !is_pdf_whitespace(last) {
            break;
        }
        end = rest.len();
    }
    let before_close = bytes.get(..end)?.strip_suffix(b">>")?;
    let window_start = window_floor(end, MAX_PDF_DICT_BYTES);
    let mut pos = before_close.len();
    let mut depth = 1_usize;
    let mut paren_depth = 0_usize;

    while pos > window_start {
        let next_pos = pos.checked_sub(1)?;
        pos = next_pos;
        let ch = *bytes.get(pos)?;
        // Track unescaped literal string parentheses in reverse so `<<` or `>>`
        // inside a PDF string does not corrupt dictionary depth.
        if ch == b')' && !is_escaped_in_reverse(bytes, pos) {
            paren_depth = paren_depth.checked_add(1)?;
            continue;
        }
        if ch == b'(' && !is_escaped_in_reverse(bytes, pos) {
            if let Some(next) = paren_depth.checked_sub(1) {
                paren_depth = next;
            }
            continue;
        }
        if paren_depth > 0 {
            continue;
        }
        if pos > window_start {
            let prev_pos = pos.checked_sub(1)?;
            let prev = *bytes.get(prev_pos)?;
            if prev == b'>' && ch == b'>' {
                depth = depth.checked_add(1)?;
                if depth > MAX_PDF_DICT_DEPTH {
                    return None;
                }
                pos = prev_pos;
            } else if prev == b'<' && ch == b'<' {
                depth = depth.checked_sub(1)?;
                pos = prev_pos;
                if depth == 0 {
                    return Some((pos, end));
                }
            }
        }
    }
    None
}

fn find_matching_dict_end(bytes: &[u8], dict_start: usize) -> Option<usize> {
    let mut pos = dict_start.checked_add(2)?;
    if bytes.get(dict_start..pos) != Some(b"<<") {
        return None;
    }
    let limit = dict_start
        .checked_add(MAX_PDF_DICT_BYTES)
        .map_or(bytes.len(), |end| bytes.len().min(end));
    let mut depth = 1_usize;
    while pos < limit {
        match *bytes.get(pos)? {
            b'%' => {
                while pos < limit && !matches!(bytes.get(pos), Some(b'\n' | b'\r')) {
                    pos = pos.checked_add(1)?;
                }
            }
            b'(' => pos = skip_pdf_literal_string(bytes, pos).min(limit),
            b'<' if pos
                .checked_add(2)
                .is_some_and(|end| bytes.get(pos..end) == Some(b"<<")) =>
            {
                depth = depth.checked_add(1)?;
                if depth > MAX_PDF_DICT_DEPTH {
                    return None;
                }
                pos = pos.checked_add(2)?;
            }
            b'>' if pos
                .checked_add(2)
                .is_some_and(|end| bytes.get(pos..end) == Some(b">>")) =>
            {
                depth = depth.checked_sub(1)?;
                pos = pos.checked_add(2)?;
                if depth == 0 {
                    return Some(pos);
                }
            }
            b'<' => {
                pos = pos.checked_add(1)?;
                while pos < limit && bytes.get(pos) != Some(&b'>') {
                    pos = pos.checked_add(1)?;
                }
                if pos < limit {
                    pos = pos.checked_add(1)?;
                }
            }
            _ => pos = pos.checked_add(1)?,
        }
    }
    None
}

fn is_escaped_in_reverse(bytes: &[u8], pos: usize) -> bool {
    let mut odd = false;
    let mut idx = pos;
    while let Some((&b'\\', rest)) = bytes.get(..idx).and_then(<[u8]>::split_last) {
        odd = !odd;
        idx = rest.len();
    }
    odd
}

fn window_floor(end: usize, span: usize) -> usize {
    if end >= span {
        end.abs_diff(span)
    } else {
        0
    }
}

fn parse_preceding_object_id(bytes: &[u8], dict_start: usize) -> Option<(u32, u32)> {
    let mut end = dict_start;
    while let Some((&last, rest)) = bytes.get(..end).and_then(<[u8]>::split_last) {
        if !is_pdf_whitespace(last) {
            break;
        }
        end = rest.len();
    }
    let before_keyword = bytes.get(..end)?.strip_suffix(b"obj")?;
    let mut pos = before_keyword.len();
    while let Some((&last, rest)) = bytes.get(..pos).and_then(<[u8]>::split_last) {
        if !is_pdf_whitespace(last) {
            break;
        }
        pos = rest.len();
    }
    let (gen_num, before_gen) = read_ascii_u32_rev(bytes, pos)?;
    pos = before_gen;
    while let Some((&last, rest)) = bytes.get(..pos).and_then(<[u8]>::split_last) {
        if !is_pdf_whitespace(last) {
            break;
        }
        pos = rest.len();
    }
    let (obj_num, before_obj) = read_ascii_u32_rev(bytes, pos)?;
    if let Some(&prev) = bytes.get(..before_obj).and_then(<[u8]>::last) {
        if !is_pdf_whitespace(prev) {
            return None;
        }
    }
    Some((obj_num, gen_num))
}

fn read_ascii_u32_rev(bytes: &[u8], end: usize) -> Option<(u32, usize)> {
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
    let text = std::str::from_utf8(&bytes[start..end]).ok()?;
    Some((text.parse::<u32>().ok()?, start))
}

/// Returns the PDF name bytes for a top-level `/<key> /<name>` entry.
fn top_level_name_value<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let val = extract_top_level_value_slice(dict, key)?;
    if val.first() != Some(&b'/') {
        return None;
    }
    let end = scan_pdf_name_end(val, 1);
    Some(&val[1..end])
}

/// Checks whether a top-level dictionary entry `/<key> /<value>` is present.
fn has_top_level_name_pair(dict: &[u8], key: &[u8], value: &[u8]) -> bool {
    top_level_name_value(dict, key) == Some(value)
}

/// Parses a direct non-negative integer `/Length N` (ignoring indirect `N G R`).
fn parse_direct_length(dict: &[u8]) -> Option<usize> {
    let val = extract_top_level_value_slice(dict, b"Length")?;
    let (first, after_first) = read_ascii_usize(val, 0)?;
    let next_pos = skip_pdf_ws(val, after_first);
    if let Some((_, after_second)) = read_ascii_usize(val, next_pos) {
        let r_pos = skip_pdf_ws(val, after_second);
        if val.get(r_pos) == Some(&b'R') {
            return None;
        }
    }
    Some(first)
}

/// Parses the top-level `/Filter` entry of a PDF stream dictionary.
fn parse_filter(dict: &[u8]) -> PdfFilter {
    let Some(val) = extract_top_level_value_slice(dict, b"Filter") else {
        return PdfFilter::None;
    };
    match val.first() {
        Some(&b'/') => {
            let end = scan_pdf_name_end(val, 1);
            classify_single_filter(val.get(1..end).unwrap_or(&[]))
        }
        Some(&b'[') => {
            let mut cursor: usize = 1;
            let mut filters = Vec::new();
            while cursor < val.len() {
                cursor = skip_pdf_ws(val, cursor);
                match val.get(cursor) {
                    Some(&b']') => break,
                    Some(&b'/') => {
                        let Some(name_start) = cursor.checked_add(1) else {
                            return PdfFilter::Unsupported("invalid filter offset".into());
                        };
                        let end = scan_pdf_name_end(val, name_start);
                        filters.push(val.get(name_start..end).unwrap_or(&[]));
                        cursor = end;
                    }
                    _ => return PdfFilter::Unsupported("non-name filter array".into()),
                }
            }
            match filters.as_slice() {
                [] => PdfFilter::None,
                [single] => classify_single_filter(single),
                many => {
                    let joined = many
                        .iter()
                        .map(|name| String::from_utf8_lossy(name).into_owned())
                        .collect::<Vec<_>>()
                        .join(",");
                    PdfFilter::Unsupported(joined)
                }
            }
        }
        _ => PdfFilter::Unsupported("indirect-or-invalid".into()),
    }
}

fn classify_single_filter(name: &[u8]) -> PdfFilter {
    if name == b"FlateDecode" || name == b"Fl" {
        PdfFilter::FlateDecode
    } else {
        PdfFilter::Unsupported(String::from_utf8_lossy(name).into_owned())
    }
}

/// Finds the byte offset immediately after a top-level `/<key>` token inside
/// `dict` (`<< ... >>`), skipping nested dictionaries, arrays, and strings.
fn find_top_level_key(dict: &[u8], key: &[u8]) -> Option<usize> {
    let inner = dict.strip_prefix(b"<<")?.strip_suffix(b">>")?;
    let mut pos = 0_usize;
    let mut dict_depth = 0_usize;
    let mut array_depth = 0_usize;

    while let Some(&ch) = inner.get(pos) {
        if is_pdf_whitespace(ch) {
            pos = pos.checked_add(1)?;
            continue;
        }
        if ch == b'%' {
            while let Some(&byte) = inner.get(pos) {
                if byte == b'\n' || byte == b'\r' {
                    break;
                }
                pos = pos.checked_add(1)?;
            }
            continue;
        }
        if ch == b'(' {
            pos = skip_pdf_literal_string(inner, pos);
            continue;
        }
        if inner.get(pos..).is_some_and(|tail| tail.starts_with(b"<<")) {
            dict_depth = dict_depth.checked_add(1)?;
            pos = pos.checked_add(2)?;
            continue;
        }
        if inner.get(pos..).is_some_and(|tail| tail.starts_with(b">>")) {
            if let Some(next) = dict_depth.checked_sub(1) {
                dict_depth = next;
            }
            pos = pos.checked_add(2)?;
            continue;
        }
        if ch == b'<' {
            pos = pos.checked_add(1)?;
            while let Some(&byte) = inner.get(pos) {
                if byte == b'>' {
                    pos = pos.checked_add(1)?;
                    break;
                }
                pos = pos.checked_add(1)?;
            }
            continue;
        }
        if ch == b'[' {
            array_depth = array_depth.checked_add(1)?;
            pos = pos.checked_add(1)?;
            continue;
        }
        if ch == b']' {
            if let Some(next) = array_depth.checked_sub(1) {
                array_depth = next;
            }
            pos = pos.checked_add(1)?;
            continue;
        }
        if ch == b'/' {
            let name_start = pos.checked_add(1)?;
            let name_end = scan_pdf_name_end(inner, name_start);
            if dict_depth == 0 && array_depth == 0 && inner.get(name_start..name_end) == Some(key) {
                return name_end.checked_add(2);
            }
            pos = name_end;
            continue;
        }
        pos = pos.checked_add(1)?;
    }
    None
}

/// Extracts the raw value slice (trimmed of leading whitespace) associated with
/// a top-level dictionary key.
fn extract_top_level_value_slice<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let val_start = find_top_level_key(dict, key)?;
    let dict_inner_end = dict.len().checked_sub(2)?;
    let start = skip_pdf_ws(dict, val_start);
    if start >= dict_inner_end {
        return None;
    }
    let slice = &dict[start..dict_inner_end];
    let end = scan_value_end(slice)?;
    Some(&slice[..end])
}

fn scan_value_end(bytes: &[u8]) -> Option<usize> {
    let first = *bytes.first()?;
    match first {
        b'(' => Some(skip_pdf_literal_string(bytes, 0)),
        b'<' if bytes.get(..2) == Some(b"<<") => find_matching_dict_end(bytes, 0),
        b'<' => {
            let rel = memchr::memchr(b'>', bytes)?;
            rel.checked_add(1)
        }
        b'[' => find_matching_array_end(bytes, 0),
        b'/' => Some(scan_pdf_name_end(bytes, 1)),
        _ => {
            // Possibly an indirect reference `N G R`.
            if let Some((_, after_obj)) = read_ascii_usize(bytes, 0) {
                let gen_start = skip_pdf_ws(bytes, after_obj);
                if let Some((_, after_gen)) = read_ascii_usize(bytes, gen_start) {
                    let r_pos = skip_pdf_ws(bytes, after_gen);
                    let after_r = r_pos.checked_add(1)?;
                    if bytes.get(r_pos) == Some(&b'R')
                        && bytes
                            .get(after_r)
                            .is_none_or(|b| is_pdf_whitespace(*b) || is_pdf_delimiter(*b))
                    {
                        return Some(after_r);
                    }
                }
            }
            let mut pos: usize = 0;
            while let Some(&byte) = bytes.get(pos) {
                if is_pdf_whitespace(byte) || is_pdf_delimiter(byte) {
                    break;
                }
                pos = pos.checked_add(1)?;
            }
            (pos > 0).then_some(pos)
        }
    }
}

fn find_matching_array_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let mut pos = start.checked_add(1)?;
    let mut depth = 1_usize;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            b'%' => {
                while let Some(&c) = bytes.get(pos) {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    pos = pos.checked_add(1)?;
                }
            }
            b'(' => pos = skip_pdf_literal_string(bytes, pos),
            b'[' => {
                depth = depth.checked_add(1)?;
                pos = pos.checked_add(1)?;
            }
            b']' => {
                depth = depth.checked_sub(1)?;
                pos = pos.checked_add(1)?;
                if depth == 0 {
                    return Some(pos);
                }
            }
            _ => pos = pos.checked_add(1)?,
        }
    }
    None
}

fn parse_indirect_ref(val: &[u8]) -> Option<(u32, u32)> {
    let val = val.get(skip_pdf_ws(val, 0)..)?;
    let (obj_num, after_obj) = read_ascii_u32(val, 0)?;
    let gen_start = skip_pdf_ws(val, after_obj);
    let (gen_num, after_gen) = read_ascii_u32(val, gen_start)?;
    let r_pos = skip_pdf_ws(val, after_gen);
    if val.get(r_pos) != Some(&b'R') {
        return None;
    }
    let tail = skip_pdf_ws(val, r_pos.checked_add(1)?);
    (tail == val.len()).then_some((obj_num, gen_num))
}

fn parse_array_items(val: &[u8], limit: usize) -> Vec<PdfArrayItem<'_>> {
    let Some(inner) = val.strip_prefix(b"[").and_then(|s| s.strip_suffix(b"]")) else {
        return Vec::new();
    };
    let mut pos: usize = 0;
    let mut items = Vec::new();
    while pos < inner.len() && items.len() < limit {
        pos = skip_pdf_ws(inner, pos);
        let Some(rest) = inner.get(pos..) else {
            break;
        };
        if rest.is_empty() {
            break;
        }
        let Some(len) = scan_value_end(rest) else {
            break;
        };
        let Some(token) = rest.get(..len) else {
            break;
        };
        if token.starts_with(b"<<") {
            items.push(PdfArrayItem::InlineDict(token));
        } else if let Some(target) = parse_indirect_ref(token) {
            items.push(PdfArrayItem::Ref(target));
        } else {
            items.push(PdfArrayItem::Other(token));
        }
        let Some(next) = pos.checked_add(len) else {
            break;
        };
        pos = next;
    }
    items
}

fn parse_fixed_f64_array<const N: usize>(val: &[u8]) -> Option<[f64; N]> {
    let items = parse_array_items(val, N.checked_add(1)?);
    if items.len() != N {
        return None;
    }
    let mut out = [0.0_f64; N];
    for (slot, item) in out.iter_mut().zip(items) {
        let PdfArrayItem::Other(token) = item else {
            return None;
        };
        *slot = parse_pdf_f64(token)?;
    }
    Some(out)
}

fn parse_pdf_f64(val: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(val).ok()?.trim();
    let parsed = text.parse::<f64>().ok()?;
    parsed.is_finite().then_some(parsed)
}

fn parse_pdf_bool(val: &[u8]) -> Option<bool> {
    match val.trim_ascii() {
        b"true" => Some(true),
        b"false" => Some(false),
        _ => None,
    }
}

fn parse_pdf_string(val: &[u8]) -> Option<String> {
    let val = val.trim_ascii();
    if let Some(inner) = val.strip_prefix(b"(").and_then(|s| s.strip_suffix(b")")) {
        let mut out = Vec::with_capacity(inner.len());
        let mut i: usize = 0;
        while let Some(&byte) = inner.get(i) {
            if byte == b'\\' {
                if let Some((&escaped, next_i)) = i
                    .checked_add(1)
                    .and_then(|idx| inner.get(idx).map(|b| (b, idx)))
                {
                    i = next_i;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'(' => out.push(b'('),
                        b')' => out.push(b')'),
                        b'\\' => out.push(b'\\'),
                        b'\n' | b'\r' => {}
                        d if (b'0'..=b'7').contains(&d) => {
                            let mut oct = u16::from(d.checked_sub(b'0')?);
                            let mut consumed: usize = 0;
                            while consumed < 2 {
                                let Some((&next, adv_i)) = i
                                    .checked_add(1)
                                    .and_then(|idx| inner.get(idx).map(|b| (b, idx)))
                                else {
                                    break;
                                };
                                if (b'0'..=b'7').contains(&next) {
                                    oct = oct
                                        .checked_mul(8)?
                                        .checked_add(u16::from(next.checked_sub(b'0')?))?;
                                    i = adv_i;
                                    consumed = consumed.checked_add(1)?;
                                } else {
                                    break;
                                }
                            }
                            if let Ok(byte) = u8::try_from(oct & 0xff) {
                                out.push(byte);
                            }
                        }
                        other => out.push(other),
                    }
                } else {
                    out.push(byte);
                }
            } else {
                out.push(byte);
            }
            i = i.checked_add(1)?;
        }
        return Some(String::from_utf8_lossy(&out).into_owned());
    }
    if let Some(hex) = val.strip_prefix(b"<").and_then(|s| s.strip_suffix(b">")) {
        let digits: Vec<u8> = hex
            .iter()
            .copied()
            .filter(|b| !is_pdf_whitespace(*b))
            .collect();
        let mut out = digits
            .len()
            .checked_sub(1)
            .and_then(|last| (last / 2).checked_add(1))
            .map_or_else(Vec::new, Vec::with_capacity);
        for pair in digits.chunks(2) {
            let hi = hex_digit(*pair.first()?)?;
            let lo = match pair.get(1) {
                Some(&b) => hex_digit(b)?,
                None => 0,
            };
            out.push((hi << 4) | lo);
        }
        if let Some(utf16) = out.strip_prefix(&[0xfe, 0xff]) {
            let units: Vec<u16> = utf16
                .chunks_exact(2)
                .map(|pair| (u16::from(pair[0]) << 8) | u16::from(pair[1]))
                .collect();
            return Some(String::from_utf16_lossy(&units));
        }
        return Some(String::from_utf8_lossy(&out).into_owned());
    }
    None
}

const fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => b.checked_sub(b'0'),
        b'a'..=b'f' => match b.checked_sub(b'a') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        b'A'..=b'F' => match b.checked_sub(b'A') {
            Some(v) => v.checked_add(10),
            None => None,
        },
        _ => None,
    }
}

fn skip_pdf_literal_string(bytes: &[u8], start: usize) -> usize {
    let Some(mut pos) = start.checked_add(1) else {
        return bytes.len();
    };
    let mut depth = 1_usize;
    while depth > 0 {
        let Some(&ch) = bytes.get(pos) else {
            break;
        };
        match ch {
            b'\\' => {
                pos = pos.checked_add(2).unwrap_or(bytes.len()).min(bytes.len());
            }
            b'(' => {
                depth = match depth.checked_add(1) {
                    Some(next) => next,
                    None => return bytes.len(),
                };
                pos = pos.checked_add(1).unwrap_or(bytes.len());
            }
            b')' => {
                if let Some(next) = depth.checked_sub(1) {
                    depth = next;
                } else {
                    break;
                }
                pos = pos.checked_add(1).unwrap_or(bytes.len());
            }
            _ => pos = pos.checked_add(1).unwrap_or(bytes.len()),
        }
    }
    pos
}

fn skip_pdf_ws(bytes: &[u8], pos: usize) -> usize {
    let Some(rest) = bytes.get(pos..) else {
        return bytes.len();
    };
    let delta = rest
        .iter()
        .position(|&byte| !is_pdf_whitespace(byte))
        .unwrap_or(rest.len());
    pos.checked_add(delta).unwrap_or(bytes.len())
}

fn scan_pdf_name_end(bytes: &[u8], pos: usize) -> usize {
    let Some(rest) = bytes.get(pos..) else {
        return bytes.len();
    };
    let delta = rest
        .iter()
        .position(|&byte| is_pdf_whitespace(byte) || is_pdf_delimiter(byte))
        .unwrap_or(rest.len());
    pos.checked_add(delta).unwrap_or(bytes.len())
}

fn read_ascii_usize(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let mut pos = start;
    let mut value = 0_usize;
    let mut has_digit = false;
    while let Some(&byte) = bytes.get(pos) {
        if !byte.is_ascii_digit() {
            break;
        }
        let digit = usize::from(byte.checked_sub(b'0')?);
        value = value.checked_mul(10)?.checked_add(digit)?;
        pos = pos.checked_add(1)?;
        has_digit = true;
    }
    if !has_digit {
        return None;
    }
    Some((value, pos))
}

fn read_ascii_u32(bytes: &[u8], start: usize) -> Option<(u32, usize)> {
    let (value, end) = read_ascii_usize(bytes, start)?;
    let narrowed = u32::try_from(value).ok()?;
    Some((narrowed, end))
}

const fn is_pdf_whitespace(byte: u8) -> bool {
    matches!(byte, 0x00 | 0x09 | 0x0a | 0x0c | 0x0d | 0x20)
}

const fn is_pdf_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
    use cadmpeg_ir::codec::Confidence;

    use super::{detect_pdf, extract_prc_streams_with_budget, parse_pdf_header, PrcEmbedding};
    use crate::loss::PrcLossCode;
    use crate::test_support::{
        build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_embedded_file, build_3d_pdf_u3d_only,
        build_minimal_prc,
    };

    #[test]
    fn rejects_ordinary_2d_pdf_and_u3d_only_3d_pdf() {
        for bytes in [build_2d_pdf(), build_3d_pdf_u3d_only()] {
            assert!(parse_pdf_header(&bytes).is_some());
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(detect_pdf(&ctx, root).unwrap(), Confidence::No);
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn detects_and_extracts_raw_and_flate_3d_pdf_prc_streams() {
        let prc = build_minimal_prc(7094, 15083, "Bracket");
        for compressed in [false, true] {
            let pdf = build_3d_pdf_annotation(&prc, compressed);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(detect_pdf(&ctx, root).unwrap(), Confidence::High);
            let mut losses = Vec::new();
            let doc =
                extract_prc_streams_with_budget(&ctx, root, &WorkBudget::new(64), &mut losses)
                    .unwrap();
            assert!(losses.is_empty(), "{losses:?}");
            assert_eq!(doc.header.version, "1.7");
            assert_eq!(doc.prc_streams.len(), 1);
            assert_eq!(doc.prc_streams[0].embedding, PrcEmbedding::Annotation3d);
            assert_eq!(doc.prc_streams[0].compressed, compressed);
            assert_eq!(doc.prc_streams[0].payload.window(), prc.as_slice());
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn detects_and_extracts_embedded_file_prc_stream_inside_pdf() {
        let prc = build_minimal_prc(8137, 8137, "Sphere");
        let pdf = build_3d_pdf_embedded_file(&prc);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(detect_pdf(&ctx, root).unwrap(), Confidence::High);
        let mut losses = Vec::new();
        let doc =
            extract_prc_streams_with_budget(&ctx, root, &WorkBudget::new(64), &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(doc.prc_streams.len(), 1);
        assert_eq!(doc.prc_streams[0].embedding, PrcEmbedding::EmbeddedFile);
        assert_eq!(doc.prc_streams[0].payload.window(), prc.as_slice());
        ctx.finish_session().unwrap();
    }

    #[test]
    fn reports_pdf_scan_capped_when_work_budget_is_exhausted() {
        let prc = build_minimal_prc(8137, 8137, "Capped");
        let pdf = build_3d_pdf_annotation(&prc, false);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        let mut losses = Vec::new();
        let doc =
            extract_prc_streams_with_budget(&ctx, root, &WorkBudget::new(0), &mut losses).unwrap();
        assert!(doc.prc_streams.is_empty());
        assert!(losses
            .iter()
            .any(|note| PrcLossCode::PdfScanCapped.matches(note)));
        ctx.finish_session().unwrap();
    }
}
