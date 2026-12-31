// SPDX-License-Identifier: Apache-2.0
//! Classic MFC binary `SketchUp` reader (versions 3 through 20).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod archive;
mod convert;
mod objects;
mod sections;

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use cadmpeg_ir::assets::image_media_type_from_bytes;

use crate::loss::SkpLossCode;
use crate::mfc::{read_mfc_utf16_string, MfcStringOutcome};
use crate::model::SkpModel;
use crate::thumbnail::MAX_THUMBNAIL_BYTES;

pub(crate) const VERSION_MAP_MARKER: [u8; 17] = [
    0xFF, 0xFF, 0x00, 0x00, 0x0B, 0x00, b'C', b'V', b'e', b'r', b's', b'i', b'o', b'n', b'M', b'a',
    b'p',
];

pub(crate) const VERSION_MAP_TERMINATOR: &str = "End-Of-Version-Map";

pub(crate) const CDIB_MARKER: [u8; 10] =
    [0xFF, 0xFF, 0x03, 0x00, 0x04, 0x00, b'C', b'D', b'i', b'b'];

const CDIB_FORMAT_JPEG: u32 = 1;
const CDIB_FORMAT_TIFF: u32 = 3;
const CDIB_FORMAT_PNG: u32 = 4;

// resource-cap: MAX_PATH_STRING_CHARS = 2
const MAX_PATH_STRING_CHARS: usize = 4096;

// resource-cap: MAX_CLASS_NAME_CHARS = 2
const MAX_CLASS_NAME_CHARS: usize = 256;

// resource-cap: MAX_VERSION_MAP_ENTRIES = 4
pub(crate) const MAX_VERSION_MAP_ENTRIES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassicHeader {
    pub(crate) model_guid: [u8; 16],
    pub(crate) saved_path: String,
    pub(crate) saved_timestamp: u32,
    pub(crate) version_map_offset: usize,
    pub(crate) version_map_entries_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VersionMapSummary {
    pub(crate) entry_count: usize,
    pub(crate) byte_len: usize,
    pub(crate) terminated: bool,
    pub(crate) capped: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum ClassicThumbnail<'a> {
    Absent,
    Image { view: View<'a>, mime: &'static str },
    Unreadable(&'static str),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ClassicStructure<'a> {
    pub(crate) version_map: VersionMapSummary,
    pub(crate) thumbnail: ClassicThumbnail<'a>,
    pub(crate) model_offset: usize,
}

pub(crate) fn detect_prefix(after_preamble: View<'_>) -> Confidence {
    let mut cursor = after_preamble;
    if cursor.array::<16>().is_none() {
        return Confidence::Medium;
    }
    match read_mfc_utf16_string(&mut cursor, MAX_PATH_STRING_CHARS) {
        MfcStringOutcome::Ok(_) => {}
        MfcStringOutcome::Truncated => return Confidence::Medium,
        MfcStringOutcome::Malformed => return Confidence::No,
    }
    if cursor.u32_le().is_none() {
        return Confidence::Medium;
    }
    let remaining = cursor.unread();
    if remaining.len() < VERSION_MAP_MARKER.len() {
        if VERSION_MAP_MARKER.starts_with(remaining) {
            return Confidence::Medium;
        }
        return Confidence::No;
    }
    if remaining.starts_with(&VERSION_MAP_MARKER) {
        Confidence::High
    } else {
        Confidence::No
    }
}

pub(crate) fn parse_header(after_preamble: View<'_>) -> Option<ClassicHeader> {
    let mut cursor = after_preamble;
    let model_guid = cursor.array::<16>()?;
    let saved_path = match read_mfc_utf16_string(&mut cursor, MAX_PATH_STRING_CHARS) {
        MfcStringOutcome::Ok(path) => path,
        MfcStringOutcome::Truncated | MfcStringOutcome::Malformed => return None,
    };
    let saved_timestamp = cursor.u32_le()?;
    let version_map_offset = cursor.position();
    let marker = cursor.array::<17>()?;
    if marker != VERSION_MAP_MARKER {
        return None;
    }
    let version_map_entries_offset = cursor.position();
    Some(ClassicHeader {
        model_guid,
        saved_path,
        saved_timestamp,
        version_map_offset,
        version_map_entries_offset,
    })
}

pub(crate) fn scan_structure<'a>(root: View<'a>, header: &ClassicHeader) -> ClassicStructure<'a> {
    let Some(mut cursor) = root.child(header.version_map_entries_offset, root.end()) else {
        return ClassicStructure {
            version_map: VersionMapSummary {
                entry_count: 0,
                byte_len: 0,
                terminated: false,
                capped: false,
            },
            thumbnail: ClassicThumbnail::Absent,
            model_offset: header.version_map_entries_offset,
        };
    };

    let budget = WorkBudget::new(MAX_VERSION_MAP_ENTRIES);
    let mut entry_count = 0usize;
    let mut terminated = false;
    let mut capped = false;

    loop {
        if !budget.charge() {
            capped = true;
            break;
        }
        let class_name = match read_mfc_utf16_string(&mut cursor, MAX_CLASS_NAME_CHARS) {
            MfcStringOutcome::Ok(name) => name,
            MfcStringOutcome::Truncated | MfcStringOutcome::Malformed => break,
        };
        if cursor.u32_le().is_none() {
            break;
        }
        if class_name == VERSION_MAP_TERMINATOR {
            terminated = true;
            break;
        }
        let Some(next) = entry_count.checked_add(1) else {
            capped = true;
            break;
        };
        entry_count = next;
    }

    let after_cvm = cursor.position();
    let Some(byte_len) = after_cvm.checked_sub(header.version_map_offset) else {
        return ClassicStructure {
            version_map: VersionMapSummary {
                entry_count: 0,
                byte_len: 0,
                terminated: false,
                capped: false,
            },
            thumbnail: ClassicThumbnail::Absent,
            model_offset: header.version_map_entries_offset,
        };
    };
    let version_map = VersionMapSummary {
        entry_count,
        byte_len,
        terminated,
        capped,
    };

    if !terminated {
        return ClassicStructure {
            version_map,
            thumbnail: ClassicThumbnail::Absent,
            model_offset: after_cvm,
        };
    }

    let (thumbnail, model_offset) = probe_cdib_thumbnail(root, after_cvm);
    ClassicStructure {
        version_map,
        thumbnail,
        model_offset,
    }
}

/// Decodes a classic MFC `SketchUp` stream into [`SkpModel`], retaining all
/// objects parsed before any stop error and emitting one precise loss note.
pub(crate) fn read_model(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    header: &ClassicHeader,
    version_text: &str,
    losses: &mut Vec<LossNote>,
) -> Result<SkpModel, CodecError> {
    let mut parsed = sections::parse_classic(ctx, root, header, version_text)?;
    if let Some(reason) = &parsed.stop_reason {
        losses.push(SkpLossCode::ModelStreamUnreadable.note(reason.clone()));
    }
    let skipped = std::mem::take(&mut parsed.skipped);
    let model = convert::to_model(ctx, parsed, losses)?;
    emit_skipped_losses(&skipped, losses);
    Ok(model)
}

fn emit_skipped_losses(skipped: &objects::SkippedCounts, losses: &mut Vec<LossNote>) {
    let emit = |count: u64, code: SkpLossCode, label: &str, losses: &mut Vec<LossNote>| {
        if count > 0 {
            losses.push(code.note(format!("{count} {label}")));
        }
    };
    emit(
        skipped.polylines,
        SkpLossCode::PolylineSkipped,
        "classic CPolyline3d entities skipped",
        losses,
    );
    emit(
        skipped.background_images,
        SkpLossCode::BackgroundImageSkipped,
        "classic CBackgroundImage records skipped",
        losses,
    );
    emit(
        skipped.watermarks,
        SkpLossCode::WatermarkSkipped,
        "classic CWatermark records skipped",
        losses,
    );
    emit(
        skipped.component_thumbnails,
        SkpLossCode::ComponentThumbnailsSkipped,
        "classic CThumbnail records skipped",
        losses,
    );
    emit(
        skipped.layer_textures,
        SkpLossCode::LayerTextureSkipped,
        "classic CLayer texture blocks skipped",
        losses,
    );
    emit(
        skipped.relationships,
        SkpLossCode::RelationshipSkipped,
        "classic CRelationship records skipped",
        losses,
    );
    emit(
        skipped.scene_axes,
        SkpLossCode::SceneAxesSkipped,
        "classic CViewPage axes blocks skipped",
        losses,
    );
    emit(
        skipped.scene_thumbnails,
        SkpLossCode::SceneThumbnailSkipped,
        "classic CViewPage embedded PNG thumbnails skipped",
        losses,
    );
    emit(
        skipped.style_sketchy,
        SkpLossCode::StyleSketchySkipped,
        "classic CSkpStyle sketchy-edge item 1013 records skipped",
        losses,
    );
    emit(
        skipped.schema_payloads,
        SkpLossCode::SchemaPayloadSkipped,
        "classic CSchemaZipFile archive payloads skipped (metadata kept)",
        losses,
    );
    emit(
        skipped.conn_path2,
        SkpLossCode::ConnectionPathSkipped,
        "classic connection secondary instance-path refs skipped",
        losses,
    );
    emit(
        skipped.text_path1,
        SkpLossCode::ConnectionPathSkipped,
        "classic CText instance-path refs skipped",
        losses,
    );
    emit(
        skipped.scene_extra_active_sections,
        SkpLossCode::ConnectionPathSkipped,
        "classic CViewPage extra active section refs skipped",
        losses,
    );
    emit(
        skipped.unverified_behaviour,
        SkpLossCode::BehaviourUnverified,
        "classic CComponentDefinition records carry unverified behaviour flags (is_2d, shadows_face_sun, or no_scale_mask)",
        losses,
    );
    emit(
        skipped.rare_attr_values,
        SkpLossCode::RecordUnsupported,
        "classic CAttributeNamed rare scalar values (tags 0x02, 0x03, 0x05, 0x08) decoded with unverified layout",
        losses,
    );
}

fn probe_cdib_thumbnail(root: View<'_>, after_cvm: usize) -> (ClassicThumbnail<'_>, usize) {
    let Some(mut cursor) = root.child(after_cvm, root.end()) else {
        return (ClassicThumbnail::Absent, after_cvm);
    };
    if cursor.u32_le().is_none() || cursor.u32_le().is_none() || cursor.u32_le().is_none() {
        return (ClassicThumbnail::Absent, after_cvm);
    }
    let mut candidate = cursor;
    let found_marker = (candidate.unread().starts_with(&CDIB_MARKER)
        || (candidate.u64_le().is_some() && candidate.unread().starts_with(&CDIB_MARKER)))
        && candidate.skip(CDIB_MARKER.len()).is_some();
    let (found_marker, mut candidate) = if found_marker {
        (true, candidate)
    } else {
        // Pre-v6 streams omit w2, so CDib can follow directly after w1 and codepage.
        let mut early = root.child(after_cvm, root.end()).unwrap_or(cursor);
        let ok = early.u32_le().is_some()
            && early.u32_le().is_some()
            && early.unread().starts_with(&CDIB_MARKER)
            && early.skip(CDIB_MARKER.len()).is_some();
        (ok, early)
    };
    if !found_marker {
        return (ClassicThumbnail::Absent, cursor.position());
    }

    let Some(image_format) = candidate.u32_le() else {
        return (
            ClassicThumbnail::Unreadable("classic CDib header truncated before image format"),
            cursor.position(),
        );
    };
    let Some(image_len_u32) = candidate.u32_le() else {
        return (
            ClassicThumbnail::Unreadable("classic CDib header truncated before image byte length"),
            cursor.position(),
        );
    };
    let declared_mime = match image_format {
        CDIB_FORMAT_JPEG => Some("image/jpeg"),
        CDIB_FORMAT_TIFF => Some("image/tiff"),
        CDIB_FORMAT_PNG => Some("image/png"),
        _ => None,
    };
    if u64::from(image_len_u32) > MAX_THUMBNAIL_BYTES {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview exceeds maximum thumbnail size"),
            cursor.position(),
        );
    }
    let image_len = index_from_u32(image_len_u32);
    let start = candidate.position();
    let Some(end) = start.checked_add(image_len) else {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview length overflows stream position"),
            cursor.position(),
        );
    };
    let Some(img_view) = root.child(start, end) else {
        return (
            ClassicThumbnail::Unreadable("classic CDib preview extends past end of file"),
            cursor.position(),
        );
    };
    let Some(mime) = image_media_type_from_bytes(img_view.window()).or(declared_mime) else {
        return (
            ClassicThumbnail::Unreadable(
                "classic CDib preview payload has an unrecognized image format",
            ),
            end,
        );
    };
    (
        ClassicThumbnail::Image {
            view: img_view,
            mime,
        },
        end,
    )
}

#[cfg(test)]
pub(crate) mod tests;
