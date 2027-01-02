// SPDX-License-Identifier: Apache-2.0
//! Bounds-checked bit-stream parsers for `looks`-owned `AutoCAD` `.dwg`
//! records (R13 through R2018+).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use crate::bits::{BitError, BitReader, DwgColor};
use crate::ids::ObjectKey;
use crate::looks::types::{
    BackgroundObject, CameraObject, DbColorObject, ImageDefObject, ImageDefReactorObject,
    LightListObject, LightObject, LtypeExtras, MaterialColor, MaterialMap, MaterialObject,
    OleObject, PointCloudDefObject, PointCloudObject, RasterImageObject, RasterVariablesObject,
    RenderEntryObject, RenderEnvironmentObject, RenderGlobalObject, RenderSettingsCommon,
    RenderSettingsObject, ShapeObject, SunObject, UnderlayDefObject, UnderlayKind, UnderlayObject,
    VisualStyleObject, WipeoutVariablesObject, LIGHT_FLAG_CAST_SHADOWS, LIGHT_FLAG_PLOT_GLYPH,
    LIGHT_FLAG_STATUS, LIGHT_FLAG_USE_ATTENUATION_LIMITS, RS_FLAG_BACKFACES_ENABLED,
    RS_FLAG_MATERIALS_ENABLED, RS_FLAG_SHADOWS_ENABLED, RS_FLAG_TEXTURE_SAMPLING,
};
use crate::model::{LtypeDash, LtypeEntry, ObjectPayload};
use crate::record::RecordStreams;

/// Maximum recursion depth allowed for procedural material texture maps.
// resource-cap: MAX_MAT_MAP_DEPTH = 1
const MAX_MAT_MAP_DEPTH: usize = 4;

/// Maximum dashes admitted inside a single `LTYPE` record.
// resource-cap: MAX_LTYPE_DASHES = 1
const MAX_LTYPE_DASHES: usize = 1024;

/// Maximum clip vertices admitted on a single image, wipeout, or underlay.
// resource-cap: MAX_CLIP_VERTS = 1
const MAX_CLIP_VERTS: usize = 8192;

/// Maximum entries admitted inside a `LIGHTLIST`, `UCS` orthopts, or ramp list.
// resource-cap: MAX_LOOKS_LIST_LEN = 1
const MAX_LOOKS_LIST_LEN: usize = 4096;

/// Maximum payload bytes admitted inside an `OLEFRAME` or `OLE2FRAME` record.
// resource-cap: MAX_OLE_BYTES = 2
const MAX_OLE_BYTES: usize = 32 * 1024 * 1024;

/// Byte length of the geometry/extent header prepended to `OLE2FRAME` data.
const OLE2_HEADER_BYTES: usize = 128;

/// Slice-owned wrapper carrying any `looks` object stored in
/// [`ObjectPayload::Slice`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LooksObject {
    Material(Box<MaterialObject>),
    VisualStyle(Box<VisualStyleObject>),
    Light(Box<LightObject>),
    LightList(Box<LightListObject>),
    Sun(Box<SunObject>),
    SunStudy {
        class_version: u32,
        setup_name: String,
        description: String,
        output_type: u32,
        date_count: usize,
        hour_count: usize,
        handles: Vec<u64>,
    },
    Camera(CameraObject),
    DbColor(Box<DbColorObject>),
    RasterImage(Box<RasterImageObject>),
    ImageDef(Box<ImageDefObject>),
    ImageDefReactor(ImageDefReactorObject),
    RasterVariables(RasterVariablesObject),
    WipeoutVariables(WipeoutVariablesObject),
    UnderlayDef(Box<UnderlayDefObject>),
    Underlay(Box<UnderlayObject>),
    Ole(Box<OleObject>),
    Shape(Box<ShapeObject>),
    PointCloud(Box<PointCloudObject>),
    PointCloudDef(Box<PointCloudDefObject>),
    PointCloudReactor {
        is_ex: bool,
        class_version: u32,
    },
    PointCloudColorMap {
        class_version: u16,
        defaults: [String; 3],
        ramp_count: usize,
        classification_ramp_count: usize,
    },
    RenderSettings(Box<RenderSettingsObject>),
    RenderEnvironment(Box<RenderEnvironmentObject>),
    RenderGlobal(Box<RenderGlobalObject>),
    RenderEntry(Box<RenderEntryObject>),
    Background(Box<BackgroundObject>),
    GeoMapImage {
        class_version: u32,
        origin: [f64; 3],
        width: f64,
        height: f64,
        map_type: u8,
        pixel_size: [u32; 2],
        image_bytes: usize,
    },
    NavisworksModel {
        class_version: u16,
        definition_handle: Option<u64>,
        transform: [f64; 16],
        unit_scale: f64,
    },
    NavisworksModelDef {
        class_version: u16,
        source_file_name: String,
        loaded: bool,
        min_extent: [f64; 3],
        max_extent: [f64; 3],
    },
}

fn wrap(obj: LooksObject) -> ObjectPayload {
    ObjectPayload::Slice(Box::new(obj))
}

fn read_opt_handle(rec: &mut RecordStreams<'_>) -> Result<Option<u64>, BitError> {
    if rec.handles.remaining() < 8 {
        return Ok(None);
    }
    let h = rec.read_handle()?;
    Ok((h != 0).then_some(h))
}

/// Parses `COMMON_TABLE_FLAGS` for R13+ table records (`LTYPE`, `VIEW`, `UCS`).
fn parse_common_table_flags(rec: &mut RecordStreams<'_>) -> Result<(String, u16, bool), BitError> {
    let name = rec.read_string()?;
    let (is_xref_resolved, is_xref_dep) = if rec.version.is_at_least_r2007() {
        let resolved = rec.data.read_bs()?;
        (resolved, resolved == 256)
    } else {
        let _is_xref_ref = rec.data.read_b()?;
        let resolved = rec.data.read_bs()?;
        let dep = rec.data.read_b()?;
        (resolved, dep)
    };
    let _xref_handle = read_opt_handle(rec)?;
    Ok((name, is_xref_resolved, is_xref_dep))
}

/// Parses an `LTYPE` table record (`0x39`), returning [`ObjectPayload::Ltype`].
///
/// Dash style handles and text strings are read cleanly to consume the full
/// record; call [`parse_ltype_extras`] if the caller needs them as well.
pub(crate) fn parse_ltype(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let (entry, _extras) = parse_ltype_full(rec)?;
    Ok(ObjectPayload::Ltype(Box::new(entry)))
}

/// Parses an `LTYPE` record along with per-dash style handles and strings.
pub(crate) fn parse_ltype_full(
    rec: &mut RecordStreams<'_>,
) -> Result<(LtypeEntry, LtypeExtras), BitError> {
    let (name, _resolved, _dep) = parse_common_table_flags(rec)?;
    let description = rec.read_string()?;
    let pattern_len = rec.data.read_bd()?;
    let alignment = rec.data.read_rc()?;
    let num_dashes = usize::from(rec.data.read_rc()?);
    if num_dashes > MAX_LTYPE_DASHES {
        return Err(BitError::InvalidLength);
    }

    let mut dashes = Vec::with_capacity(num_dashes.min(32));
    let mut dash_styles = Vec::with_capacity(num_dashes.min(32));
    let mut has_strings = false;

    for _ in 0..num_dashes {
        let length = rec.data.read_bd()?;
        let complex_shapecode = rec.data.read_bs()?;
        let style = read_opt_handle(rec)?;
        let x_offset = rec.data.read_rd()?;
        let y_offset = rec.data.read_rd()?;
        let scale = rec.data.read_bd()?;
        let rotation = rec.data.read_bd()?;
        let shape_flag = rec.data.read_bs()?;
        if (shape_flag & 2) != 0 {
            has_strings = true;
        }
        dashes.push(LtypeDash {
            length,
            complex_shapecode,
            x_offset,
            y_offset,
            scale,
            rotation,
            shape_flag,
            style_handle: style,
            text: None,
        });
        dash_styles.push(style);
    }

    let mut dash_texts = vec![None; dashes.len()];
    if !rec.version.is_at_least_r2007() {
        let raw = rec.data.read_bytes(256)?;
        decode_ltype_strings(
            &mut rec.data,
            &raw,
            false,
            rec.codepage,
            &dashes,
            &mut dash_texts,
        );
    } else if has_strings {
        let raw = rec.data.read_bytes(512)?;
        decode_ltype_strings(
            &mut rec.data,
            &raw,
            true,
            rec.codepage,
            &dashes,
            &mut dash_texts,
        );
    }
    for (dash, txt) in dashes.iter_mut().zip(dash_texts.iter()) {
        dash.text.clone_from(txt);
    }

    let entry = LtypeEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name,
        description,
        pattern_len,
        alignment,
        dashes,
    };
    Ok((
        entry,
        LtypeExtras {
            dash_styles,
            dash_texts,
        },
    ))
}

fn decode_ltype_strings(
    data: &mut BitReader<'_>,
    area: &[u8],
    utf16: bool,
    codepage: u16,
    dashes: &[LtypeDash],
    out: &mut [Option<String>],
) {
    let mut cursor = 0_usize;
    for (idx, dash) in dashes.iter().enumerate() {
        if (dash.shape_flag & 2) == 0 {
            continue;
        }
        if utf16 {
            let Some(tail) = area.get(cursor..) else {
                break;
            };
            let mut end = 0_usize;
            let mut units = 0_usize;
            let mut saw_nul = false;
            for chunk in tail.chunks_exact(2) {
                if chunk[0] == 0 && chunk[1] == 0 {
                    saw_nul = true;
                    break;
                }
                let (Some(next_end), Some(next_units)) = (end.checked_add(2), units.checked_add(1))
                else {
                    return;
                };
                end = next_end;
                units = next_units;
            }
            if end > 0 {
                if let Some(bytes) = tail.get(..end) {
                    if let Ok(text) = data.utf16_text(bytes, units) {
                        if let Some(slot) = out.get_mut(idx) {
                            *slot = Some(text);
                        }
                    }
                }
            }
            if !saw_nul {
                break;
            }
            let Some(next_cursor) = end
                .checked_add(2)
                .and_then(|advance| cursor.checked_add(advance))
            else {
                break;
            };
            cursor = next_cursor;
        } else {
            let Some(tail) = area.get(cursor..) else {
                break;
            };
            let nul_pos = tail.iter().position(|&b| b == 0);
            let end = nul_pos.unwrap_or(tail.len());
            if end > 0 {
                if let Some(bytes) = tail.get(..end) {
                    let text = crate::bits::decode_codepage_bytes(bytes, codepage);
                    if let Some(slot) = out.get_mut(idx) {
                        *slot = Some(text);
                    }
                }
            }
            if nul_pos.is_none() {
                break;
            }
            let Some(next_cursor) = end
                .checked_add(1)
                .and_then(|advance| cursor.checked_add(advance))
            else {
                break;
            };
            cursor = next_cursor;
        }
    }
}

/// Parses a `CAMERA` entity referencing a `VIEW` record.
pub(crate) fn parse_camera(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let view_handle = read_opt_handle(rec)?;
    Ok(wrap(LooksObject::Camera(CameraObject { view_handle })))
}

/// Parses a `DBCOLOR` (`AcDbColor`) object.
pub(crate) fn parse_dbcolor(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let color = rec.read_cmc()?;
    Ok(wrap(LooksObject::DbColor(Box::new(DbColorObject {
        color,
    }))))
}

/// Parses a `SHAPE` entity (`0x21`).
pub(crate) fn parse_shape(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ins_pt = rec.data.read_3bd()?;
    let scale = rec.data.read_bd()?;
    let rotation = rec.data.read_bd()?;
    let width_factor = rec.data.read_bd()?;
    let oblique_angle = rec.data.read_bd()?;
    let thickness = rec.data.read_bd()?;
    let style_id = rec.data.read_bs()?;
    let extrusion = rec.data.read_3bd()?;
    let style_handle = read_opt_handle(rec)?;
    Ok(wrap(LooksObject::Shape(Box::new(ShapeObject {
        ins_pt,
        scale,
        rotation,
        width_factor,
        oblique_angle,
        thickness,
        style_id,
        extrusion,
        style_handle,
    }))))
}

/// Parses an `IMAGE` entity.
pub(crate) fn parse_image(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let origin = rec.data.read_3bd()?;
    let uvec = rec.data.read_3bd()?;
    let vvec = rec.data.read_3bd()?;
    let image_size = rec.data.read_2rd()?;
    let imagedef_handle = read_opt_handle(rec)?;
    let display_props = rec.data.read_bs()?;
    let clipping = rec.data.read_b()?;
    let brightness = rec.data.read_rc()?;
    let contrast = rec.data.read_rc()?;
    let fade = rec.data.read_rc()?;
    let reactor_handle = read_opt_handle(rec)?;
    let clip_mode = if rec.version.is_at_least_r2010() {
        rec.data.read_b()?
    } else {
        false
    };
    let clip_boundary_type = rec.data.read_bs()?;
    let nverts = if clip_boundary_type == 1 {
        2_usize
    } else {
        cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?)
    };
    if nverts > MAX_CLIP_VERTS {
        return Err(BitError::InvalidLength);
    }
    let mut clip_verts = Vec::with_capacity(nverts.min(32));
    for _ in 0..nverts {
        clip_verts.push(rec.data.read_2rd()?);
    }
    Ok(wrap(LooksObject::RasterImage(Box::new(
        RasterImageObject {
            is_wipeout: false,
            class_version,
            origin,
            uvec,
            vvec,
            image_size,
            imagedef_handle,
            display_props,
            clipping,
            brightness,
            contrast,
            fade,
            reactor_handle,
            clip_mode,
            clip_boundary_type,
            clip_verts,
        },
    ))))
}

/// Parses an `IMAGEDEF` object.
pub(crate) fn parse_imagedef(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let image_size = rec.data.read_2rd()?;
    let file_path = rec.read_string()?;
    let is_loaded = rec.data.read_b()?;
    let res_units = rec.data.read_rc()?;
    let pixel_size = rec.data.read_2rd()?;
    Ok(wrap(LooksObject::ImageDef(Box::new(ImageDefObject {
        class_version,
        image_size,
        file_path,
        is_loaded,
        res_units,
        pixel_size,
    }))))
}

/// Parses an `IMAGEDEF_REACTOR` object.
pub(crate) fn parse_imagedef_reactor(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    Ok(wrap(LooksObject::ImageDefReactor(ImageDefReactorObject {
        class_version,
    })))
}

/// Parses a `RASTERVARIABLES` object.
pub(crate) fn parse_rastervariables(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let display_frame = rec.data.read_bs()?;
    let display_quality = rec.data.read_bs()?;
    let units = rec.data.read_bs()?;
    Ok(wrap(LooksObject::RasterVariables(RasterVariablesObject {
        class_version,
        display_frame,
        display_quality,
        units,
    })))
}

/// Parses a `WIPEOUTVARIABLES` object.
pub(crate) fn parse_wipeoutvariables(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let display_frame = rec.data.read_bs()?;
    Ok(wrap(LooksObject::WipeoutVariables(
        WipeoutVariablesObject { display_frame },
    )))
}

/// Parses `PDFDEFINITION`.
pub(crate) fn parse_pdfdefinition(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_underlaydef(rec, UnderlayKind::Pdf)
}

/// Parses `DWFDEFINITION`.
pub(crate) fn parse_dwfdefinition(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_underlaydef(rec, UnderlayKind::Dwf)
}

/// Parses `DGNDEFINITION`.
pub(crate) fn parse_dgndefinition(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_underlaydef(rec, UnderlayKind::Dgn)
}

fn parse_underlaydef(
    rec: &mut RecordStreams<'_>,
    kind: UnderlayKind,
) -> Result<ObjectPayload, BitError> {
    let filename = rec.read_string()?;
    let name = rec.read_string()?;
    Ok(wrap(LooksObject::UnderlayDef(Box::new(
        UnderlayDefObject {
            kind,
            filename,
            name,
        },
    ))))
}

/// Parses `PDFUNDERLAY`.
pub(crate) fn parse_pdfunderlay(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_underlay(rec, UnderlayKind::Pdf)
}

/// Parses `DWFUNDERLAY`.
pub(crate) fn parse_dwfunderlay(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_underlay(rec, UnderlayKind::Dwf)
}

/// Parses `DGNUNDERLAY`.
pub(crate) fn parse_dgnunderlay(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_underlay(rec, UnderlayKind::Dgn)
}

fn parse_underlay(
    rec: &mut RecordStreams<'_>,
    kind: UnderlayKind,
) -> Result<ObjectPayload, BitError> {
    let definition_handle = read_opt_handle(rec)?;
    let extrusion = rec.data.read_3bd()?;
    let ins_pt = rec.data.read_3bd()?;
    let angle = rec.data.read_bd()?;
    let scale = rec.data.read_3bd()?;
    let flag = rec.data.read_rc()?;
    let contrast = rec.data.read_rc()?;
    let fade = rec.data.read_rc()?;
    let nclip = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if nclip > MAX_CLIP_VERTS {
        return Err(BitError::InvalidLength);
    }
    let mut clip_verts = Vec::with_capacity(nclip.min(32));
    for _ in 0..nclip {
        clip_verts.push(rec.data.read_2rd()?);
    }
    // Some R2004/AC1018 writers set bit 16 on `flag` without emitting an inverted
    // clip vertex array; only read it when remaining data bits can hold a count.
    let mut clip_inverts = Vec::new();
    if (flag & 16) != 0 && rec.data.remaining() >= 16 {
        let ninv = usize::from(rec.data.read_bs()?);
        if ninv > MAX_CLIP_VERTS {
            return Err(BitError::InvalidLength);
        }
        clip_inverts.reserve(ninv.min(32));
        for _ in 0..ninv {
            clip_inverts.push(rec.data.read_2rd()?);
        }
    }
    Ok(wrap(LooksObject::Underlay(Box::new(UnderlayObject {
        kind,
        definition_handle,
        extrusion,
        ins_pt,
        angle,
        scale,
        flag,
        contrast,
        fade,
        clip_verts,
        clip_inverts,
    }))))
}

/// Parses an `OLEFRAME` entity (`0x2B`).
pub(crate) fn parse_oleframe(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ole_type = rec.data.read_bs()?;
    let mode = if rec.version.is_at_least_r2000() {
        rec.data.read_bs()?
    } else {
        0
    };
    let data_size = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if data_size > rec.raw_bytes.len() || data_size > MAX_OLE_BYTES {
        return Err(BitError::InvalidLength);
    }
    let payload = rec.data.read_bytes(data_size)?;
    Ok(wrap(LooksObject::Ole(Box::new(OleObject {
        is_ole2: false,
        ole_type,
        mode,
        lock_aspect: 0,
        corners: None,
        data_size,
        payload,
    }))))
}

/// Parses an `OLE2FRAME` entity (`0x4A`), separating its 128-byte corner header
/// from the embedded Compound File Binary payload when present.
pub(crate) fn parse_ole2frame(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ole_type = rec.data.read_bs()?;
    let mode = if rec.version.is_at_least_r2000() {
        rec.data.read_bs()?
    } else {
        0
    };
    let data_size = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if data_size > rec.raw_bytes.len() || data_size > MAX_OLE_BYTES {
        return Err(BitError::InvalidLength);
    }
    let raw = rec.data.read_bytes(data_size)?;
    let lock_aspect = if rec.version.is_at_least_r2000() {
        rec.data.read_rc()?
    } else {
        0
    };

    let (corners, payload) = if raw.len() >= OLE2_HEADER_BYTES {
        let p_ul = read_f64x3_le(&raw[2..26]);
        let p_ur = read_f64x3_le(&raw[26..50]);
        let p_lr = read_f64x3_le(&raw[50..74]);
        let p_ll = read_f64x3_le(&raw[74..98]);
        // endian-exception: reconstructed-scalar
        let cfb_len = u32::from_le_bytes([raw[124], raw[125], raw[126], raw[127]]);
        let tail = raw.get(OLE2_HEADER_BYTES..).unwrap_or_default();
        let cfb_len_usize = cadmpeg_core::decode::index_from_u32(cfb_len);
        let body = if cfb_len_usize > 0 {
            tail.get(..cfb_len_usize).unwrap_or(tail).to_vec()
        } else {
            tail.to_vec()
        };
        (Some([p_ul, p_ur, p_lr, p_ll]), body)
    } else {
        (None, raw)
    };

    Ok(wrap(LooksObject::Ole(Box::new(OleObject {
        is_ole2: true,
        ole_type,
        mode,
        lock_aspect,
        corners,
        data_size,
        payload,
    }))))
}

fn read_f64x3_le(bytes: &[u8]) -> [f64; 3] {
    let mut out = [0.0; 3];
    for (chunk, slot) in bytes.chunks_exact(8).zip(out.iter_mut()) {
        if let Ok(arr) = <[u8; 8]>::try_from(chunk) {
            // endian-exception: reconstructed-scalar
            *slot = f64::from_le_bytes(arr);
        }
    }
    out
}

/// Parses a `LIGHT` entity.
pub(crate) fn parse_light(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let name = rec.read_string()?;
    let light_type = rec.data.read_bl()?;
    let status = rec.data.read_b()?;
    let color = rec.read_cmc()?;
    let plot_glyph = rec.data.read_b()?;
    let intensity = rec.data.read_bd()?;
    let position = rec.data.read_3bd()?;
    let target = rec.data.read_3bd()?;
    let attenuation_type = rec.data.read_bl()?;
    let use_attenuation_limits = rec.data.read_b()?;
    let attenuation_start = rec.data.read_bd()?;
    let attenuation_end = rec.data.read_bd()?;
    let hotspot_angle = rec.data.read_bd()?;
    let falloff_angle = rec.data.read_bd()?;
    let cast_shadows = rec.data.read_b()?;
    let shadow_type = rec.data.read_bl()?;
    let shadow_map_size = rec.data.read_bs()?;
    let shadow_map_softness = rec.data.read_rc()?;
    let mut web_file = None;
    let mut physical_intensity = None;
    let mut lamp_color_temp = None;
    if rec.version.is_at_least_r2010() && rec.data.remaining() >= 16 {
        let _glyph_display = rec.data.read_bl()?;
        physical_intensity = Some(rec.data.read_bd()?);
        let _web_intensity = rec.data.read_bd()?;
        let _lamp_color_type = rec.data.read_bl()?;
        lamp_color_temp = Some(rec.data.read_bd()?);
        let _lamp_color_preset = rec.data.read_bl()?;
        let _has_target = rec.data.read_b()?;
        web_file = Some(rec.read_string()?);
        if rec.data.remaining() >= 24 {
            let _web_rot = rec.data.read_3bd()?;
            let _is_target_grip = rec.data.read_b()?;
        }
    }
    let mut flags = 0_u8;
    if status {
        flags |= LIGHT_FLAG_STATUS;
    }
    if plot_glyph {
        flags |= LIGHT_FLAG_PLOT_GLYPH;
    }
    if use_attenuation_limits {
        flags |= LIGHT_FLAG_USE_ATTENUATION_LIMITS;
    }
    if cast_shadows {
        flags |= LIGHT_FLAG_CAST_SHADOWS;
    }
    Ok(wrap(LooksObject::Light(Box::new(LightObject {
        class_version,
        name,
        light_type,
        flags,
        color,
        intensity,
        position,
        target,
        attenuation_type,
        attenuation_start,
        attenuation_end,
        hotspot_angle,
        falloff_angle,
        shadow_type,
        shadow_map_size,
        shadow_map_softness,
        web_file,
        physical_intensity,
        lamp_color_temp,
    }))))
}

/// Parses a `LIGHTLIST` object.
pub(crate) fn parse_lightlist(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let num_lights = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_lights > MAX_LOOKS_LIST_LEN {
        return Err(BitError::InvalidLength);
    }
    let mut lights = Vec::with_capacity(num_lights.min(32));
    for _ in 0..num_lights {
        let h = rec.data.read_h()?.resolve(rec.common.handle());
        let name = rec.read_string()?;
        lights.push((h, name));
    }
    Ok(wrap(LooksObject::LightList(Box::new(LightListObject {
        class_version,
        lights,
    }))))
}

/// Parses a `SUN` object.
pub(crate) fn parse_sun(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let is_on = rec.data.read_b()?;
    let color = rec.read_cmc()?;
    let intensity = rec.data.read_bd()?;
    let has_shadow = rec.data.read_b()?;
    let julian_day = rec.data.read_bl()?;
    let msecs = rec.data.read_bl()?;
    let is_dst = rec.data.read_b()?;
    let shadow_type = rec.data.read_bl()?;
    let shadow_map_size = rec.data.read_bs()?;
    let shadow_softness = rec.data.read_rc()?;
    Ok(wrap(LooksObject::Sun(Box::new(SunObject {
        class_version,
        is_on,
        color,
        intensity,
        has_shadow,
        julian_day,
        msecs,
        is_dst,
        shadow_type,
        shadow_map_size,
        shadow_softness,
    }))))
}

/// Parses a `SUNSTUDY` object.
pub(crate) fn parse_sunstudy(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let setup_name = rec.read_string()?;
    let description = rec.read_string()?;
    let output_type = rec.data.read_bl()?;
    if output_type == 0 {
        let _sheet_set = rec.read_string()?;
        let _use_subset = rec.data.read_b()?;
        let _sheet_subset = rec.read_string()?;
    }
    let _select_dates = rec.data.read_b()?;
    let num_dates = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_dates > MAX_LOOKS_LIST_LEN {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..num_dates {
        let _jday = rec.data.read_bl()?;
        let _msecs = rec.data.read_bl()?;
    }
    let select_range = rec.data.read_b()?;
    if select_range {
        let _start = rec.data.read_bl()?;
        let _end = rec.data.read_bl()?;
        let _interval = rec.data.read_bl()?;
    }
    let num_hours = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_hours > MAX_LOOKS_LIST_LEN {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..num_hours {
        let _h = rec.data.read_b()?;
    }
    let _shade_plot_type = rec.data.read_bl()?;
    let _num_vports = rec.data.read_bl()?;
    let _num_rows = rec.data.read_bl()?;
    let _num_cols = rec.data.read_bl()?;
    let _spacing = rec.data.read_bd()?;
    let _lock_vports = rec.data.read_b()?;
    let _label_vports = rec.data.read_b()?;
    let mut handles = Vec::new();
    while let Some(h) = read_opt_handle(rec)? {
        handles.push(h);
        if handles.len() >= 16 {
            break;
        }
    }
    Ok(wrap(LooksObject::SunStudy {
        class_version,
        setup_name,
        description,
        output_type,
        date_count: num_dates,
        hour_count: num_hours,
        handles,
    }))
}

fn parse_material_color(data: &mut BitReader<'_>) -> Result<MaterialColor, BitError> {
    let flag = data.read_rc()?;
    let factor = data.read_bd()?;
    let rgb = if flag == 1 { data.read_bl()? } else { 0 };
    Ok(MaterialColor { flag, factor, rgb })
}

fn parse_material_map(rec: &mut RecordStreams<'_>, depth: usize) -> Result<MaterialMap, BitError> {
    let blend_factor = rec.data.read_bd()?;
    let projection = rec.data.read_rc()?;
    let tiling = rec.data.read_rc()?;
    let auto_transform = rec.data.read_rc()?;
    let mut transform = [0.0; 16];
    for slot in &mut transform {
        *slot = rec.data.read_bd()?;
    }
    let source = rec.data.read_rc()?;
    let mut filename = None;
    let mut procedural_mode = None;
    if source == 1 {
        let s = rec.read_string()?;
        if !s.is_empty() {
            filename = Some(s);
        }
    } else if source == 2 {
        if depth >= MAX_MAT_MAP_DEPTH {
            return Err(BitError::InvalidLength);
        }
        let tm = rec.data.read_bs()?;
        procedural_mode = Some(tm);
        match tm {
            0 => {
                let _c1 = parse_material_color(&mut rec.data)?;
                let _c2 = parse_material_color(&mut rec.data)?;
                let _spacing = rec.data.read_bd()?;
                let _width = rec.data.read_bd()?;
                let _height = rec.data.read_bd()?;
            }
            1 => {
                let _c1 = parse_material_color(&mut rec.data)?;
                let _c2 = parse_material_color(&mut rec.data)?;
            }
            2 => {
                let gpt = rec.data.read_bs()?;
                match gpt {
                    1 => {
                        let _b = rec.data.read_b()?;
                    }
                    2 => {
                        let _i = rec.data.read_bs()?;
                    }
                    3 => {
                        let _d = rec.data.read_bd()?;
                    }
                    4 => {
                        let _c = rec.read_cmc()?;
                    }
                    5 => {
                        let _s = rec.read_string()?;
                    }
                    6 => {
                        let count = usize::from(rec.data.read_bs()?);
                        if count > MAX_LOOKS_LIST_LEN {
                            return Err(BitError::InvalidLength);
                        }
                        for _ in 0..count {
                            let _name = rec.read_string()?;
                            let next_depth =
                                depth.checked_add(1).ok_or(BitError::LengthOverflow)?;
                            let _sub = parse_material_map(rec, next_depth)?;
                        }
                        let _flag = rec.data.read_b()?;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(MaterialMap {
        blend_factor,
        projection,
        tiling,
        auto_transform,
        transform,
        source,
        filename,
        procedural_mode,
    })
}

/// Parses a `MATERIAL` object.
pub(crate) fn parse_material(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let name = rec.read_string()?;
    let description = rec.read_string()?;
    let ambient = parse_material_color(&mut rec.data)?;
    let diffuse = parse_material_color(&mut rec.data)?;
    let diffuse_map = parse_material_map(rec, 0)?;
    let specular = parse_material_color(&mut rec.data)?;
    let specular_map = parse_material_map(rec, 0)?;
    let specular_gloss_factor = rec.data.read_bd()?;
    let reflection_map = parse_material_map(rec, 0)?;
    let opacity_percent = rec.data.read_bd()?;
    let opacity_map = parse_material_map(rec, 0)?;
    let bump_map = parse_material_map(rec, 0)?;
    let refraction_index = rec.data.read_bd()?;
    let refraction_map = parse_material_map(rec, 0)?;
    let (translucence, self_illumination, reflectivity, illumination_model, channel_flags, mode) =
        if rec.version.is_at_least_r2007() {
            (
                Some(rec.data.read_bd()?),
                Some(rec.data.read_bd()?),
                Some(rec.data.read_bd()?),
                Some(rec.data.read_bl()?),
                Some(rec.data.read_bl()?),
                Some(rec.data.read_bl()?),
            )
        } else {
            (None, None, None, None, None, None)
        };
    Ok(wrap(LooksObject::Material(Box::new(MaterialObject {
        name,
        description,
        ambient,
        diffuse,
        diffuse_map,
        specular,
        specular_map,
        specular_gloss_factor,
        reflection_map,
        opacity_percent,
        opacity_map,
        bump_map,
        refraction_index,
        refraction_map,
        translucence,
        self_illumination,
        reflectivity,
        illumination_model,
        channel_flags,
        mode,
    }))))
}

/// Parses a `VISUALSTYLE` object across pre-R2010, R2010, and R2013+ layouts.
pub(crate) fn parse_visualstyle(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let description = rec.read_string()?;
    let style_type = rec.data.read_bl()?;
    let mut obj = VisualStyleObject {
        description,
        style_type,
        ..VisualStyleObject::default()
    };
    if rec.version.is_at_least_r2010() {
        let _ext_type = rec.data.read_bs()?;
        obj.internal_only = rec.data.read_b()?;
        obj.face_lighting_model = rec.data.read_bl()?;
        let _f0 = rec.data.read_bs()?;
        obj.face_lighting_quality = rec.data.read_bl()?;
        let _f1 = rec.data.read_bs()?;
        obj.face_color_mode = rec.data.read_bl()?;
        let _f2 = rec.data.read_bs()?;
        obj.face_modifier = u32::from(rec.data.read_bs()?);
        let _f3 = rec.data.read_bs()?;
        obj.face_opacity = rec.data.read_bd()?;
        let _f4 = rec.data.read_bs()?;
        obj.face_specular = rec.data.read_bd()?;
        let _f5 = rec.data.read_bs()?;
        obj.face_mono_color = rec.read_cmc()?;
        let _f6 = rec.data.read_bs()?;
        obj.edge_model = rec.data.read_bl()?;
        let _e0 = rec.data.read_bs()?;
        obj.edge_style = rec.data.read_bl()?;
        let _e1 = rec.data.read_bs()?;
        let _edge_int_color = rec.read_cmc()?;
        let _e2 = rec.data.read_bs()?;
        let _edge_obs_color = rec.read_cmc()?;
        let _e3 = rec.data.read_bs()?;
        let _edge_obs_lt = rec.data.read_bl()?;
        let _e4 = rec.data.read_bs()?;
        let _edge_int_lt = rec.data.read_bl()?;
        let _e5 = rec.data.read_bs()?;
        let _crease_angle = rec.data.read_bd()?;
        let _e6 = rec.data.read_bs()?;
        let _edge_modifier = rec.data.read_bl()?;
        let _e7 = rec.data.read_bs()?;
        obj.edge_color = rec.read_cmc()?;
        let _e8 = rec.data.read_bs()?;
        obj.edge_opacity = rec.data.read_bd()?;
        let _e9 = rec.data.read_bs()?;
        obj.edge_width = rec.data.read_bl()?;
        let _ea = rec.data.read_bs()?;
        obj.edge_overhang = rec.data.read_bl()?;
        let _eb = rec.data.read_bs()?;
        obj.edge_jitter = rec.data.read_bl()?;
        let _ec = rec.data.read_bs()?;
        let _edge_sil_color = rec.read_cmc()?;
        let _ed = rec.data.read_bs()?;
        obj.edge_silhouette_width = rec.data.read_bl()?;
        let _ee = rec.data.read_bs()?;
        let _edge_halo_gap = rec.data.read_bl()?;
        let _ef = rec.data.read_bs()?;
        obj.edge_isolines = rec.data.read_bl()?;
        let _eg = rec.data.read_bs()?;
        let _hide_precision = rec.data.read_b()?;
        let _eh = rec.data.read_bs()?;
        obj.display_settings = rec.data.read_bl()?;
        let _d0 = rec.data.read_bs()?;
        obj.display_brightness = rec.data.read_bd()?;
        let _d1 = rec.data.read_bs()?;
        obj.display_shadow_type = rec.data.read_bl()?;
        let _d2 = rec.data.read_bs()?;

        if rec.version.is_at_least_r2013() && rec.data.remaining() > 16 {
            for _ in 0..9 {
                let _b = rec.data.read_b()?;
                let _f = rec.data.read_bs()?;
            }
            let _i = rec.data.read_bl()?;
            let _f = rec.data.read_bs()?;
            let _d0 = rec.data.read_bd()?;
            let _f = rec.data.read_bs()?;
            let _d1 = rec.data.read_bd()?;
            let _f = rec.data.read_bs()?;
            let _i = rec.data.read_bl()?;
            let _f = rec.data.read_bs()?;
            let _c = rec.read_cmc()?;
            let _f = rec.data.read_bs()?;
            let _i = rec.data.read_bl()?;
            let _f = rec.data.read_bs()?;
            let _i = rec.data.read_bl()?;
            let _f = rec.data.read_bs()?;
            let _c = rec.read_cmc()?;
            let _f = rec.data.read_bs()?;
            let _b = rec.data.read_b()?;
            let _f = rec.data.read_bs()?;
            for _ in 0..3 {
                let _i = rec.data.read_bl()?;
                let _f = rec.data.read_bs()?;
            }
            let _b = rec.data.read_b()?;
            let _f = rec.data.read_bs()?;
            let _i = rec.data.read_bl()?;
            let _f = rec.data.read_bs()?;
            let _c = rec.read_cmc()?;
            let _f = rec.data.read_bs()?;
            let _d = rec.data.read_bd()?;
            let _f = rec.data.read_bs()?;
            let _i = rec.data.read_bl()?;
            let _f = rec.data.read_bs()?;
            let strokes = rec.read_string()?;
            if !strokes.is_empty() {
                obj.strokes = Some(strokes);
            }
            let _f = rec.data.read_bs()?;
            let _b = rec.data.read_b()?;
            let _f = rec.data.read_bs()?;
            let _d = rec.data.read_bd()?;
            let _f = rec.data.read_bs()?;
            let _d = rec.data.read_bd()?;
            let _f = rec.data.read_bs()?;
        }
    } else {
        obj.face_lighting_model = rec.data.read_bl()?;
        obj.face_lighting_quality = rec.data.read_bl()?;
        obj.face_color_mode = rec.data.read_bl()?;
        obj.face_opacity = rec.data.read_bd()?;
        obj.face_specular = rec.data.read_bd()?;
        obj.face_mono_color = rec.read_cmc()?;
        obj.face_modifier = rec.data.read_bl()?;
        obj.edge_model = rec.data.read_bl()?;
        obj.edge_style = rec.data.read_bl()?;
        let _edge_int_color = rec.read_cmc()?;
        let _edge_obs_color = rec.read_cmc()?;
        let _edge_obs_lt = rec.data.read_bl()?;
        let _crease_angle = rec.data.read_bd()?;
        let _edge_modifier = rec.data.read_bl()?;
        obj.edge_color = rec.read_cmc()?;
        obj.edge_opacity = rec.data.read_bd()?;
        obj.edge_width = u32::from(rec.data.read_bs()?);
        obj.edge_overhang = u32::from(rec.data.read_bs()?);
        obj.edge_jitter = rec.data.read_bl()?;
        let _edge_sil_color = rec.read_cmc()?;
        obj.edge_silhouette_width = u32::from(rec.data.read_bs()?);
        let _edge_halo_gap = rec.data.read_rc()?;
        obj.edge_isolines = u32::from(rec.data.read_bs()?);
        let _hide_precision = rec.data.read_b()?;
        let _edge_style_apply = rec.data.read_bs()?;
        let _edge_int_lt = rec.data.read_bs()?;
        obj.display_settings = rec.data.read_bl()?;
        let brightness_bl = rec.data.read_bl()?;
        obj.display_brightness = f64::from(brightness_bl);
        if rec.data.remaining() >= 33 {
            obj.display_shadow_type = rec.data.read_bl()?;
            if rec.version.is_at_least_r2007() {
                obj.display_brightness = rec.data.read_bd()?;
            }
            obj.internal_only = rec.data.read_b()?;
        }
    }
    Ok(wrap(LooksObject::VisualStyle(Box::new(obj))))
}

fn parse_render_settings_common(
    rec: &mut RecordStreams<'_>,
) -> Result<RenderSettingsCommon, BitError> {
    let class_version = rec.data.read_bl()?;
    let name = rec.read_string()?;
    let materials_enabled = rec.data.read_b()?;
    let texture_sampling = rec.data.read_b()?;
    let backfaces_enabled = rec.data.read_b()?;
    let shadows_enabled = rec.data.read_b()?;
    let preview_image_file_name = rec.read_string()?;
    let description = rec.read_string()?;
    let display_index = rec.data.read_bl()?;
    let mut flags = 0_u8;
    if materials_enabled {
        flags |= RS_FLAG_MATERIALS_ENABLED;
    }
    if texture_sampling {
        flags |= RS_FLAG_TEXTURE_SAMPLING;
    }
    if backfaces_enabled {
        flags |= RS_FLAG_BACKFACES_ENABLED;
    }
    if shadows_enabled {
        flags |= RS_FLAG_SHADOWS_ENABLED;
    }
    Ok(RenderSettingsCommon {
        class_version,
        name,
        flags,
        preview_image_file_name,
        description,
        display_index,
    })
}

/// Parses a `RENDERSETTINGS` object.
pub(crate) fn parse_rendersettings(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = parse_render_settings_common(rec)?;
    let is_predefined = if rec.version.is_at_least_r2013() && rec.data.remaining() >= 1 {
        Some(rec.data.read_b()?)
    } else {
        None
    };
    Ok(wrap(LooksObject::RenderSettings(Box::new(
        RenderSettingsObject::Basic {
            common,
            is_predefined,
        },
    ))))
}

/// Parses a `MENTALRAYRENDERSETTINGS` object.
pub(crate) fn parse_mentalray_rendersettings(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = parse_render_settings_common(rec)?;
    let mr_version = rec.data.read_bl()?;
    let sampling_min = rec.data.read_bl()?;
    let sampling_max = rec.data.read_bl()?;
    let _sampling_filter = rec.data.read_bl()?;
    for _ in 0..6 {
        let _d = rec.data.read_bd()?;
    }
    let _shadow_mode = rec.data.read_bl()?;
    let _shadow_map = rec.data.read_b()?;
    let _ray_trace = rec.data.read_b()?;
    for _ in 0..3 {
        let _v = rec.data.read_bl()?;
    }
    let _gi_on = rec.data.read_b()?;
    let _gi_photons = rec.data.read_bl()?;
    let _gi_radius_on = rec.data.read_b()?;
    let _gi_radius = rec.data.read_bd()?;
    for _ in 0..4 {
        let _v = rec.data.read_bl()?;
    }
    let _fg_on = rec.data.read_b()?;
    let _fg_rays = rec.data.read_bl()?;
    for _ in 0..3 {
        let _b = rec.data.read_b()?;
    }
    let _fg_min = rec.data.read_bd()?;
    let _fg_max = rec.data.read_bd()?;
    let _light_luminance_scale = rec.data.read_bd()?;
    let _diag = rec.data.read_bl()?;
    let _diag_grid = rec.data.read_bl()?;
    let _diag_grid_size = rec.data.read_bd()?;
    let _diag_photon = rec.data.read_bl()?;
    let _diag_bsp = rec.data.read_bl()?;
    let _export_mi = rec.data.read_b()?;
    let _mi_filename = rec.read_string()?;
    let tile_size = rec.data.read_bl()?;
    let _tile_order = rec.data.read_bl()?;
    let memory_limit = rec.data.read_bl()?;
    let _use_energy = rec.data.read_b()?;
    let energy_multiplier = rec.data.read_bd()?;
    Ok(wrap(LooksObject::RenderSettings(Box::new(
        RenderSettingsObject::MentalRay {
            common,
            mr_version,
            sampling_min,
            sampling_max,
            tile_size,
            memory_limit,
            energy_multiplier,
        },
    ))))
}

/// Parses a `RAPIDRTRENDERSETTINGS` object.
pub(crate) fn parse_rapidrt_rendersettings(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = parse_render_settings_common(rec)?;
    let rapidrt_version = rec.data.read_bl()?;
    let render_target = rec.data.read_bl()?;
    let render_level = rec.data.read_bl()?;
    let render_time = rec.data.read_bl()?;
    let lighting_model = rec.data.read_bl()?;
    let filter_type = rec.data.read_bl()?;
    let filter_width = rec.data.read_bd()?;
    let filter_height = rec.data.read_bd()?;
    let is_predefined = rec.data.read_b()?;
    Ok(wrap(LooksObject::RenderSettings(Box::new(
        RenderSettingsObject::RapidRt {
            common,
            rapidrt_version,
            render_target,
            render_level,
            render_time,
            lighting_model,
            filter_type,
            filter_width,
            filter_height,
            is_predefined,
        },
    ))))
}

/// Parses a `RENDERENVIRONMENT` object.
pub(crate) fn parse_renderenvironment(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let fog_enabled = rec.data.read_b()?;
    let fog_background_enabled = rec.data.read_b()?;
    let r = rec.data.read_rc()?;
    let g = rec.data.read_rc()?;
    let b = rec.data.read_rc()?;
    let fog_density_near = rec.data.read_bd()?;
    let fog_density_far = rec.data.read_bd()?;
    let fog_distance_near = rec.data.read_bd()?;
    let fog_distance_far = rec.data.read_bd()?;
    let environ_image_enabled = rec.data.read_b()?;
    let environ_image_filename = rec.read_string()?;
    Ok(wrap(LooksObject::RenderEnvironment(Box::new(
        RenderEnvironmentObject {
            class_version,
            fog_enabled,
            fog_background_enabled,
            fog_color_rgb: [r, g, b],
            fog_density_near,
            fog_density_far,
            fog_distance_near,
            fog_distance_far,
            environ_image_enabled,
            environ_image_filename,
        },
    ))))
}

/// Parses a `RENDERGLOBAL` object.
pub(crate) fn parse_renderglobal(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let procedure = rec.data.read_bl()?;
    let destination = rec.data.read_bl()?;
    let save_enabled = rec.data.read_b()?;
    let save_filename = rec.read_string()?;
    let image_width = rec.data.read_bl()?;
    let image_height = rec.data.read_bl()?;
    let predef_presets_first = rec.data.read_b()?;
    let highlevel_info = rec.data.read_b()?;
    Ok(wrap(LooksObject::RenderGlobal(Box::new(
        RenderGlobalObject {
            class_version,
            procedure,
            destination,
            save_enabled,
            save_filename,
            image_width,
            image_height,
            predef_presets_first,
            highlevel_info,
        },
    ))))
}

/// Parses a `RENDERENTRY` object.
pub(crate) fn parse_renderentry(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let image_file_name = rec.read_string()?;
    let preset_name = rec.read_string()?;
    let view_name = rec.read_string()?;
    let dimension_x = rec.data.read_bl()?;
    let dimension_y = rec.data.read_bl()?;
    for _ in 0..14 {
        let _s = rec.data.read_bs()?;
    }
    let render_time = rec.data.read_bd()?;
    let material_count = rec.data.read_bl()?;
    let light_count = rec.data.read_bl()?;
    let triangle_count = rec.data.read_bl()?;
    let display_index = rec.data.read_bl()?;
    let _unk = rec.data.read_bl()?;
    Ok(wrap(LooksObject::RenderEntry(Box::new(
        RenderEntryObject {
            class_version,
            image_file_name,
            preset_name,
            view_name,
            dimension_x,
            dimension_y,
            render_time,
            material_count,
            light_count,
            triangle_count,
            display_index,
        },
    ))))
}

/// Parses `SOLID_BACKGROUND`.
pub(crate) fn parse_solid_background(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let color = rec.data.read_bl()?;
    Ok(wrap(LooksObject::Background(Box::new(
        BackgroundObject::Solid {
            class_version,
            color,
        },
    ))))
}

/// Parses `GRADIENT_BACKGROUND`.
pub(crate) fn parse_gradient_background(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let color_top = rec.data.read_bl()?;
    let color_middle = rec.data.read_bl()?;
    let color_bottom = rec.data.read_bl()?;
    let horizon = rec.data.read_bd()?;
    let height = rec.data.read_bd()?;
    let rotation = rec.data.read_bd()?;
    Ok(wrap(LooksObject::Background(Box::new(
        BackgroundObject::Gradient {
            class_version,
            color_top,
            color_middle,
            color_bottom,
            horizon,
            height,
            rotation,
        },
    ))))
}

/// Parses `IMAGE_BACKGROUND`.
pub(crate) fn parse_image_background(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let filename = rec.read_string()?;
    let fit_to_screen = rec.data.read_b()?;
    let maintain_aspect_ratio = rec.data.read_b()?;
    let use_tiling = rec.data.read_b()?;
    let offset = rec.data.read_2bd()?;
    let scale = rec.data.read_2bd()?;
    Ok(wrap(LooksObject::Background(Box::new(
        BackgroundObject::Image {
            class_version,
            filename,
            fit_to_screen,
            maintain_aspect_ratio,
            use_tiling,
            offset,
            scale,
        },
    ))))
}

/// Parses `GROUND_PLANE_BACKGROUND`.
pub(crate) fn parse_ground_plane_background(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let colors = [
        rec.data.read_bl()?,
        rec.data.read_bl()?,
        rec.data.read_bl()?,
        rec.data.read_bl()?,
        rec.data.read_bl()?,
        rec.data.read_bl()?,
    ];
    Ok(wrap(LooksObject::Background(Box::new(
        BackgroundObject::GroundPlane {
            class_version,
            colors,
        },
    ))))
}

/// Parses `SKYLIGHT_BACKGROUND`.
pub(crate) fn parse_skylight_background(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let sun_handle = read_opt_handle(rec)?;
    Ok(wrap(LooksObject::Background(Box::new(
        BackgroundObject::Skylight {
            class_version,
            sun_handle,
        },
    ))))
}

/// Parses `IBL_BACKGROUND`.
pub(crate) fn parse_ibl_background(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let enable = rec.data.read_b()?;
    let name = rec.read_string()?;
    let rotation = rec.data.read_bd()?;
    let display_image = rec.data.read_b()?;
    let secondary_background = read_opt_handle(rec)?;
    Ok(wrap(LooksObject::Background(Box::new(
        BackgroundObject::Ibl {
            class_version,
            enable,
            name,
            rotation,
            display_image,
            secondary_background,
        },
    ))))
}

/// Parses a `POINTCLOUD` entity (external reference metadata only).
pub(crate) fn parse_pointcloud(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bs()?;
    let origin = rec.data.read_3bd()?;
    let saved_filename = rec.read_string()?;
    let num_source_files = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if num_source_files > MAX_LOOKS_LIST_LEN {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..num_source_files {
        let _sf = rec.read_string()?;
    }
    let extents_min = rec.data.read_3bd()?;
    let extents_max = rec.data.read_3bd()?;
    let num_points = rec.data.read_rll()?;
    let _ucs_name = rec.read_string()?;
    let _ucs_org = rec.data.read_3bd()?;
    let _ucs_x = rec.data.read_3bd()?;
    let _ucs_y = rec.data.read_3bd()?;
    let _ucs_z = rec.data.read_3bd()?;
    let def_handle = if class_version > 1 {
        let h = read_opt_handle(rec)?;
        let _reactor = read_opt_handle(rec)?;
        h
    } else {
        None
    };
    Ok(wrap(LooksObject::PointCloud(Box::new(PointCloudObject {
        is_ex: false,
        class_version,
        name: None,
        saved_filename: (!saved_filename.is_empty()).then_some(saved_filename),
        origin,
        extents_min,
        extents_max,
        num_points,
        def_handle,
    }))))
}

/// Parses a `POINTCLOUDEX` entity (external reference metadata only).
pub(crate) fn parse_pointcloudex(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bs()?;
    let extents_min = rec.data.read_3bd()?;
    let extents_max = rec.data.read_3bd()?;
    let origin = rec.data.read_3bd()?;
    let _ucs_x = rec.data.read_3bd()?;
    let _ucs_y = rec.data.read_3bd()?;
    let _ucs_z = rec.data.read_3bd()?;
    let _is_locked = rec.data.read_b()?;
    let def_handle = read_opt_handle(rec)?;
    let _reactor = read_opt_handle(rec)?;
    let name = rec.read_string()?;
    Ok(wrap(LooksObject::PointCloud(Box::new(PointCloudObject {
        is_ex: true,
        class_version,
        name: (!name.is_empty()).then_some(name),
        saved_filename: None,
        origin,
        extents_min,
        extents_max,
        num_points: 0,
        def_handle,
    }))))
}

/// Parses `POINTCLOUDDEF`.
pub(crate) fn parse_pointclouddef(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_pointclouddef_inner(rec, false)
}

/// Parses `POINTCLOUDDEFEX`.
pub(crate) fn parse_pointclouddefex(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    parse_pointclouddef_inner(rec, true)
}

fn parse_pointclouddef_inner(
    rec: &mut RecordStreams<'_>,
    is_ex: bool,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let source_filename = rec.read_string()?;
    let is_loaded = rec.data.read_b()?;
    let num_points = rec.data.read_rll()?;
    let extents_min = rec.data.read_3bd()?;
    let extents_max = rec.data.read_3bd()?;
    Ok(wrap(LooksObject::PointCloudDef(Box::new(
        PointCloudDefObject {
            is_ex,
            class_version,
            source_filename,
            is_loaded,
            num_points,
            extents_min,
            extents_max,
        },
    ))))
}

/// Parses `POINTCLOUDDEF_REACTOR` and `POINTCLOUDDEF_REACTOR_EX`.
pub(crate) fn parse_pointcloud_reactor(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    Ok(wrap(LooksObject::PointCloudReactor {
        is_ex: rec.type_name.ends_with("_EX"),
        class_version,
    }))
}

/// Parses `POINTCLOUDCOLORMAP`.
pub(crate) fn parse_pointcloud_colormap(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bs()?;
    let defaults = [rec.read_string()?, rec.read_string()?, rec.read_string()?];
    let ramp_count = skip_color_ramps(rec, class_version)?;
    let classification_ramp_count = skip_color_ramps(rec, class_version)?;
    Ok(wrap(LooksObject::PointCloudColorMap {
        class_version,
        defaults,
        ramp_count,
        classification_ramp_count,
    }))
}

fn skip_color_ramps(rec: &mut RecordStreams<'_>, class_version: u16) -> Result<usize, BitError> {
    let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if count > MAX_LOOKS_LIST_LEN {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..count {
        if class_version >= 4 {
            let _guid = rec.read_string()?;
        }
        let _ver = rec.data.read_bs()?;
        let n = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if n > MAX_LOOKS_LIST_LEN {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..n {
            if class_version >= 4 {
                let _color = rec.data.read_bl()?;
                let _vis = rec.data.read_b()?;
            } else {
                let _scheme = rec.read_string()?;
            }
        }
        if class_version >= 4 {
            let _name = rec.read_string()?;
        }
    }
    Ok(count)
}

/// Parses `GEOMAPIMAGE` (raster placement header + map extents summary).
pub(crate) fn parse_geomapimage(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    let origin = rec.data.read_3bd()?;
    let _uvec = rec.data.read_3bd()?;
    let _vvec = rec.data.read_3bd()?;
    let _img_size = rec.data.read_2rd()?;
    let _imagedef = read_opt_handle(rec)?;
    let _disp = rec.data.read_bs()?;
    let _clip = rec.data.read_b()?;
    let _br = rec.data.read_rc()?;
    let _co = rec.data.read_rc()?;
    let _fa = rec.data.read_rc()?;
    let _reactor = read_opt_handle(rec)?;
    if rec.version.is_at_least_r2010() {
        let _cm = rec.data.read_b()?;
    }
    let clip_type = rec.data.read_bs()?;
    let nverts = if clip_type == 1 {
        2_usize
    } else {
        cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?)
    };
    if nverts > MAX_CLIP_VERTS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..nverts {
        let _pt = rec.data.read_2rd()?;
    }
    let _geomap_ver = rec.data.read_bs()?;
    let _viewport = read_opt_handle(rec)?;
    let _bottom_left = rec.data.read_3bd()?;
    let _attr_pt = rec.data.read_3bd()?;
    let width = rec.data.read_bd()?;
    let height = rec.data.read_bd()?;
    let _lod = rec.data.read_rc()?;
    let _res = rec.data.read_rc()?;
    let map_type = rec.data.read_rc()?;
    let _u_px = rec.data.read_3bd()?;
    let _v_px = rec.data.read_3bd()?;
    let _gb = rec.data.read_rc()?;
    let _gc = rec.data.read_rc()?;
    let _gf = rec.data.read_rc()?;
    let _ood = rec.data.read_b()?;
    let (pixel_size, image_bytes) = if rec.data.remaining() >= 96 {
        let w = rec.data.read_bl()?;
        let h = rec.data.read_bl()?;
        let sz = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        ([w, h], sz)
    } else {
        ([0, 0], 0)
    };
    Ok(wrap(LooksObject::GeoMapImage {
        class_version,
        origin,
        width,
        height,
        map_type,
        pixel_size,
        image_bytes,
    }))
}

/// Parses `NAVISWORKSMODEL` (`Coordination Model`).
pub(crate) fn parse_navisworksmodel(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bs()?;
    let definition_handle = read_opt_handle(rec)?;
    let mut transform = [0.0; 16];
    for slot in &mut transform {
        *slot = rec.data.read_bd()?;
    }
    let unit_scale = rec.data.read_bd()?;
    Ok(wrap(LooksObject::NavisworksModel {
        class_version,
        definition_handle,
        transform,
        unit_scale,
    }))
}

/// Parses `NAVISWORKSMODELDEF`.
pub(crate) fn parse_navisworksmodeldef(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bs()?;
    let source_file_name = rec.read_string()?;
    let loaded = rec.data.read_b()?;
    let min_extent = rec.data.read_3bd()?;
    let max_extent = rec.data.read_3bd()?;
    let _visible = rec.data.read_b()?;
    Ok(wrap(LooksObject::NavisworksModelDef {
        class_version,
        source_file_name,
        loaded,
        min_extent,
        max_extent,
    }))
}

/// Collects `DBCOLOR` handle-to-color entries across `db.objects`.
pub(crate) fn collect_dbcolors(objects: &[crate::model::ObjectRecord]) -> BTreeMap<u64, DwgColor> {
    let mut out = BTreeMap::new();
    for rec in objects {
        if let ObjectPayload::Slice(payload) = &rec.payload {
            if let Some(LooksObject::DbColor(c)) = payload.downcast_ref::<LooksObject>() {
                out.insert(rec.handle, c.color.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;
    use crate::dialect::DwgVersion;
    use crate::record::{CommonData, CommonEntityData, CommonObjectData};

    struct TestRecordSpec<'a> {
        data_bytes: Vec<u8>,
        data_bits: usize,
        str_bytes: Option<(Vec<u8>, usize)>,
        hdl_bytes: Vec<u8>,
        version: DwgVersion,
        type_code: u16,
        type_name: &'a str,
        is_entity: bool,
        handle: u64,
    }

    fn make_record(spec: TestRecordSpec<'_>) -> RecordStreams<'static> {
        let TestRecordSpec {
            data_bytes,
            data_bits,
            str_bytes,
            hdl_bytes,
            version,
            type_code,
            type_name,
            is_entity,
            handle,
        } = spec;
        let leaked_data: &'static [u8] = Box::leak(data_bytes.into_boxed_slice());
        let leaked_hdl: &'static [u8] = Box::leak(hdl_bytes.into_boxed_slice());
        let strings = str_bytes.map(|(sb, sbits)| {
            let ls: &'static [u8] = Box::leak(sb.into_boxed_slice());
            BitReader::window(ls, 0, sbits, version, 30).expect("str reader")
        });
        let common = if is_entity {
            CommonData::Entity(Box::new(CommonEntityData {
                handle,
                ..CommonEntityData::default()
            }))
        } else {
            CommonData::Object(Box::new(CommonObjectData {
                handle,
                ..CommonObjectData::default()
            }))
        };
        RecordStreams {
            data: BitReader::window(leaked_data, 0, data_bits, version, 30).expect("data reader"),
            strings,
            handles: BitReader::new(leaked_hdl, version, 30).expect("handle reader"),
            raw_bytes: leaked_data,
            version,
            codepage: 30,
            type_code,
            type_name: type_name.to_owned(),
            is_entity,
            common,
        }
    }

    #[test]
    fn parses_ltype_r2004_and_r2010_with_dash_text() {
        // R2004 single-byte strings_area.
        let mut w = BitWriter::new(DwgVersion::Ac1018);
        w.write_tv("GAS");
        w.write_b(false);
        w.write_bs(0);
        w.write_b(false);
        w.write_tv("Gas line");
        w.write_bd(12.5);
        w.write_rc(b'A');
        w.write_rc(1);
        w.write_bd(5.0);
        w.write_bs(0);
        w.write_rd(0.1);
        w.write_rd(-0.2);
        w.write_bd(1.0);
        w.write_bd(0.0);
        w.write_bs(2);
        let mut sa = [0_u8; 256];
        sa[..3].copy_from_slice(b"GAS");
        w.write_bytes(&sa);
        let dbits = w.bit_len();
        let mut hw = BitWriter::new(DwgVersion::Ac1018);
        hw.write_h(5, 0x10);
        hw.write_h(5, 0x20);
        let mut rec = make_record(TestRecordSpec {
            data_bytes: w.finish(),
            data_bits: dbits,
            str_bytes: None,
            hdl_bytes: hw.finish(),
            version: DwgVersion::Ac1018,
            type_code: 0x39,
            type_name: "LTYPE",
            is_entity: false,
            handle: 0x100,
        });
        let (lt, extras) = parse_ltype_full(&mut rec).expect("ltype r2004");
        assert_eq!(lt.name, "GAS");
        assert_eq!(lt.description, "Gas line");
        assert_eq!(lt.pattern_len, 12.5);
        assert_eq!(lt.dashes.len(), 1);
        assert_eq!(extras.dash_styles, vec![Some(0x20)]);
        assert_eq!(extras.dash_texts, vec![Some("GAS".to_owned())]);
        assert_eq!(lt.dashes[0].style_handle, Some(0x20));
        assert_eq!(lt.dashes[0].text.as_deref(), Some("GAS"));
        assert_eq!(rec.data.remaining(), 0);
    }

    #[test]
    fn parses_pdfunderlay_without_inverted_clip_array() {
        let mut w = BitWriter::new(DwgVersion::Ac1018);
        for v in [0.0, 0.0, 1.0, 1.0, 2.0, 3.0, 0.5, 2.0, 2.0, 1.0] {
            w.write_bd(v);
        }
        w.write_rc(30); // flag & 16 set, no clip_inverts array follows
        w.write_rc(100);
        w.write_rc(0);
        w.write_bl(2);
        for v in [0.0, 0.0, 10.0, 20.0] {
            w.write_rd(v);
        }
        let dbits = w.bit_len();
        let mut hw = BitWriter::new(DwgVersion::Ac1018);
        hw.write_h(5, 0x55);
        let mut rec = make_record(TestRecordSpec {
            data_bytes: w.finish(),
            data_bits: dbits,
            str_bytes: None,
            hdl_bytes: hw.finish(),
            version: DwgVersion::Ac1018,
            type_code: 505,
            type_name: "PDFUNDERLAY",
            is_entity: true,
            handle: 0x60,
        });
        let ObjectPayload::Slice(b) = parse_pdfunderlay(&mut rec).expect("pdfunderlay") else {
            panic!("expected slice");
        };
        let LooksObject::Underlay(u) = b.downcast_ref::<LooksObject>().expect("looks") else {
            panic!("expected underlay");
        };
        assert_eq!(u.definition_handle, Some(0x55));
        assert_eq!(u.ins_pt, [1.0, 2.0, 3.0]);
        assert_eq!(u.scale, [2.0, 2.0, 1.0]);
        assert_eq!(u.clip_verts.len(), 2);
        assert!(u.clip_inverts.is_empty());
        assert_eq!(rec.data.remaining(), 0);
    }

    #[test]
    fn parses_ole2frame_separating_header_and_cfb() {
        let mut payload = vec![0_u8; OLE2_HEADER_BYTES + 8];
        payload[2..10].copy_from_slice(&1.0_f64.to_le_bytes());
        payload[10..18].copy_from_slice(&2.0_f64.to_le_bytes());
        payload[124..128].copy_from_slice(&8_u32.to_le_bytes());
        payload[128..136].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
        let mut w = BitWriter::new(DwgVersion::Ac1015);
        w.write_bs(2);
        w.write_bs(0);
        w.write_bl(u32::try_from(payload.len()).expect("len"));
        w.write_bytes(&payload);
        w.write_rc(1);
        let dbits = w.bit_len();
        let mut rec = make_record(TestRecordSpec {
            data_bytes: w.finish(),
            data_bits: dbits,
            str_bytes: None,
            hdl_bytes: Vec::new(),
            version: DwgVersion::Ac1015,
            type_code: 0x4A,
            type_name: "OLE2FRAME",
            is_entity: true,
            handle: 0x70,
        });
        let ObjectPayload::Slice(b) = parse_ole2frame(&mut rec).expect("ole2frame") else {
            panic!("expected slice");
        };
        let LooksObject::Ole(ole) = b.downcast_ref::<LooksObject>().expect("looks") else {
            panic!("expected ole");
        };
        assert_eq!(ole.corners.expect("corners")[0], [1.0, 2.0, 0.0]);
        assert_eq!(ole.payload.len(), 8);
        assert_eq!(ole.lock_aspect, 1);
    }

    #[test]
    fn parses_mentalray_rendersettings_exact() {
        let mut w = BitWriter::new(DwgVersion::Ac1032);
        let mut sw = BitWriter::new(DwgVersion::Ac1032);
        w.write_bl(2);
        sw.write_tu("Medium");
        for _ in 0..4 {
            w.write_b(true);
        }
        sw.write_tu("");
        sw.write_tu("desc");
        w.write_bl(1);
        for _ in 0..4 {
            w.write_bl(2);
        }
        for _ in 0..6 {
            w.write_bd(1.0);
        }
        w.write_bl(0);
        w.write_b(false);
        w.write_b(true);
        for _ in 0..3 {
            w.write_bl(4);
        }
        w.write_b(false);
        w.write_bl(100);
        w.write_b(false);
        w.write_bd(1.0);
        for _ in 0..4 {
            w.write_bl(1);
        }
        w.write_b(false);
        w.write_bl(50);
        for _ in 0..3 {
            w.write_b(false);
        }
        w.write_bd(0.1);
        w.write_bd(1.0);
        w.write_bd(1500.0); // light_luminance_scale
        w.write_bl(0);
        w.write_bl(0);
        w.write_bd(1.0);
        w.write_bl(0);
        w.write_bl(0);
        w.write_b(false);
        sw.write_tu("");
        w.write_bl(32);
        w.write_bl(0);
        w.write_bl(1048);
        w.write_b(false);
        w.write_bd(1.0);
        let dbits = w.bit_len();
        let sbits = sw.bit_len();
        let mut rec = make_record(TestRecordSpec {
            data_bytes: w.finish(),
            data_bits: dbits,
            str_bytes: Some((sw.finish(), sbits)),
            hdl_bytes: Vec::new(),
            version: DwgVersion::Ac1032,
            type_code: 510,
            type_name: "MENTALRAYRENDERSETTINGS",
            is_entity: false,
            handle: 0x80,
        });
        let ObjectPayload::Slice(b) = parse_mentalray_rendersettings(&mut rec).expect("mr") else {
            panic!("expected slice");
        };
        let LooksObject::RenderSettings(rs) = b.downcast_ref::<LooksObject>().expect("looks")
        else {
            panic!("expected render settings");
        };
        assert!(matches!(
            rs.as_ref(),
            RenderSettingsObject::MentalRay {
                tile_size: 32,
                memory_limit: 1048,
                ..
            }
        ));
        assert_eq!(rec.data.remaining(), 0);
        assert_eq!(rec.strings.expect("sr").remaining(), 0);
    }

    #[test]
    fn decode_ltype_strings_stops_cleanly_on_unterminated_and_empty_entries() {
        let dashes = [
            LtypeDash {
                length: 1.0,
                complex_shapecode: 0,
                x_offset: 0.0,
                y_offset: 0.0,
                scale: 1.0,
                rotation: 0.0,
                shape_flag: 2,
                style_handle: None,
                text: None,
            },
            LtypeDash {
                length: 1.0,
                complex_shapecode: 0,
                x_offset: 0.0,
                y_offset: 0.0,
                scale: 1.0,
                rotation: 0.0,
                shape_flag: 2,
                style_handle: None,
                text: None,
            },
            LtypeDash {
                length: 1.0,
                complex_shapecode: 0,
                x_offset: 0.0,
                y_offset: 0.0,
                scale: 1.0,
                rotation: 0.0,
                shape_flag: 2,
                style_handle: None,
                text: None,
            },
        ];

        // Single-byte: empty string, then unterminated "AB", third stays None.
        let mut out_sb = vec![None; 3];
        let mut reader = BitReader::new(&[], DwgVersion::Ac1021, 30).unwrap();
        decode_ltype_strings(&mut reader, b"\0AB", false, 30, &dashes, &mut out_sb);
        assert_eq!(out_sb, vec![None, Some("AB".to_owned()), None]);

        // UTF-16LE: empty NUL, then unterminated "X" with trailing odd byte.
        let mut out_u16 = vec![None; 3];
        let area = [0x00, 0x00, b'X', 0x00, 0xFF];
        decode_ltype_strings(&mut reader, &area, true, 30, &dashes, &mut out_u16);
        assert_eq!(out_u16, vec![None, Some("X".to_owned()), None]);
    }
}
