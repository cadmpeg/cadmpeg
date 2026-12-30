// SPDX-License-Identifier: Apache-2.0
//! Layouts, plot settings, paper-space viewports, named views (`VIEW`), named
//! coordinate systems (`UCS`), tiled viewports (`VPORT`), and geographic data
//! (`GEODATA`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, Placed, Sheet, SheetSize, View};
use cadmpeg_ir::ids::LayerId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::{NativeField, NativeRecord, NativeToken};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FinitePoint3, FiniteVector, NonzeroVector, PositiveLength, PositiveReal, UnitVector3,
};
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};

use crate::bits::BitError;
use crate::dialect::DwgVersion;
use crate::entities::notes::{eed_items, EedItem};
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{
    DwgDatabase, LayoutEntry, ObjectPayload, ObjectRecord, UcsEntry, ViewEntry, VportEntry, VxEntry,
};
use crate::record::{CommonData, RecordStreams};

use super::blocks::push_attr;
use super::{
    charge_native_records, read_2bd_1, read_3bd_1, read_common_table_flags, slice_payload,
    HandleTargets, MAX_NATIVE_STRUCTURE_RECORDS, MAX_STRUCTURE_ITEMS, MIN_AXIS_NORM,
};

/// Maximum `GEODATA` mesh points or faces admitted per record.
// resource-cap: MAX_GEODATA_MESH_ITEMS = 2
const MAX_GEODATA_MESH_ITEMS: usize = 262_144;

/// Maximum `UCS` orthographic preset points admitted per record.
// resource-cap: MAX_UCS_ORTHO_PTS = 2
const MAX_UCS_ORTHO_PTS: usize = 64;

/// Parsed `VIEWPORT` entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ViewportData {
    pub(crate) center: [f64; 3],
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) view_target: [f64; 3],
    pub(crate) view_dir: [f64; 3],
    pub(crate) view_twist: f64,
    pub(crate) view_size: f64,
    pub(crate) lens_length: f64,
    pub(crate) front_z: f64,
    pub(crate) back_z: f64,
    pub(crate) view_center: [f64; 2],
    pub(crate) status_flag: u32,
    pub(crate) style_sheet: String,
    pub(crate) render_mode: u8,
    pub(crate) frozen_layers: Vec<u64>,
    pub(crate) clip_boundary: Option<u64>,
    pub(crate) named_ucs: Option<u64>,
    pub(crate) base_ucs: Option<u64>,
}

/// Parsed `PLOTSETTINGS` record metadata.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlotSettingsData {
    pub(crate) printer_cfg_file: String,
    pub(crate) paper_size: String,
    pub(crate) canonical_media_name: String,
    pub(crate) plot_flags: u16,
    pub(crate) margins_mm: [f64; 4],
    pub(crate) paper_width: f64,
    pub(crate) paper_height: f64,
    pub(crate) plot_paper_unit: u16,
    pub(crate) plot_rotation_mode: u16,
    pub(crate) plot_type: u16,
    pub(crate) stylesheet: String,
    pub(crate) std_scale_type: u16,
    pub(crate) std_scale_factor: f64,
}

/// Parsed `GEODATA` geographic reference metadata.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GeoData {
    pub(crate) class_version: u32,
    pub(crate) host_block: u64,
    pub(crate) coord_type: u16,
    pub(crate) design_point: [f64; 3],
    pub(crate) ref_point: [f64; 3],
    pub(crate) up_dir: [f64; 3],
    pub(crate) units_horiz: u32,
    pub(crate) units_vert: Option<u32>,
    pub(crate) coord_system_def: String,
    pub(crate) geo_rss_tag: String,
    pub(crate) mesh_point_count: usize,
    pub(crate) mesh_face_count: usize,
}

fn read_plotsettings_body(rec: &mut RecordStreams<'_>) -> Result<PlotSettingsData, BitError> {
    let printer_cfg_file = rec.read_string()?;
    let paper_size = rec.read_string()?;
    let plot_flags = rec.data.read_bs()?;
    let left = rec.data.read_bd()?;
    let bottom = rec.data.read_bd()?;
    let right = rec.data.read_bd()?;
    let top = rec.data.read_bd()?;
    let paper_width = rec.data.read_bd()?;
    let paper_height = rec.data.read_bd()?;
    let canonical_media_name = rec.read_string()?;
    let _plot_origin = read_2bd_1(&mut rec.data)?;
    let plot_paper_unit = rec.data.read_bs()?;
    let plot_rotation_mode = rec.data.read_bs()?;
    let plot_type = rec.data.read_bs()?;
    let _window_ll = read_2bd_1(&mut rec.data)?;
    let _window_ur = read_2bd_1(&mut rec.data)?;
    if rec.version.is_at_least_r2004() {
        let _plotview_handle = rec.read_handle()?;
    } else {
        let _plotview_name = rec.read_string()?;
    }
    let _paper_units = rec.data.read_bd()?;
    let _drawing_units = rec.data.read_bd()?;
    let stylesheet = rec.read_string()?;
    let std_scale_type = rec.data.read_bs()?;
    let std_scale_factor = rec.data.read_bd()?;
    let _paper_image_origin = read_2bd_1(&mut rec.data)?;
    if rec.version.is_at_least_r2004() {
        let _shadeplot_type = rec.data.read_bs()?;
        let _shadeplot_reslevel = rec.data.read_bs()?;
        let _shadeplot_customdpi = rec.data.read_bs()?;
    }
    if rec.version.is_at_least_r2007() {
        let _shadeplot = rec.read_handle()?;
    }
    Ok(PlotSettingsData {
        printer_cfg_file,
        paper_size,
        canonical_media_name,
        plot_flags,
        margins_mm: [left, bottom, right, top],
        paper_width,
        paper_height,
        plot_paper_unit,
        plot_rotation_mode,
        plot_type,
        stylesheet,
        std_scale_type,
        std_scale_factor,
    })
}

/// Parses a `PLOTSETTINGS` object.
pub(crate) fn parse_plotsettings(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ps = read_plotsettings_body(rec)?;
    Ok(ObjectPayload::Slice(Box::new(ps)))
}

/// Parses a `LAYOUT` object (`0x52`).
pub(crate) fn parse_layout(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let ps = read_plotsettings_body(rec)?;
    let name = rec.read_string()?;
    let tab_order = i32::from(rec.data.read_bs()?);
    let flags = rec.data.read_bs()?;
    let _insbase = rec.data.read_3bd()?;
    let _limmin = rec.data.read_2rd()?;
    let _limmax = rec.data.read_2rd()?;
    let _ucsorg = rec.data.read_3bd()?;
    let _ucsxdir = rec.data.read_3bd()?;
    let _ucsydir = rec.data.read_3bd()?;
    let _ucs_elevation = rec.data.read_bd()?;
    let _ucs_ortho_view = rec.data.read_bs()?;
    let _extmin = rec.data.read_3bd()?;
    let _extmax = rec.data.read_3bd()?;
    let num_viewports = if rec.version.is_at_least_r2004() {
        let count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if count > MAX_STRUCTURE_ITEMS {
            return Err(BitError::InvalidLength);
        }
        count
    } else {
        0
    };
    let block_header_handle = Some(rec.read_handle()?);
    let active_viewport_handle = Some(rec.read_handle()?);
    let _base_ucs = rec.read_handle()?;
    let _named_ucs = rec.read_handle()?;
    let mut viewport_handles = Vec::with_capacity(num_viewports.min(64));
    for _ in 0..num_viewports {
        viewport_handles.push(rec.read_handle()?);
    }

    // Store plot_rotation_mode in unused upper bits of flags when non-zero (1 or 3 swaps sheet W/H).
    let encoded_flags = flags | ((ps.plot_rotation_mode & 0x03) << 12);
    Ok(ObjectPayload::Layout(Box::new(LayoutEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name,
        tab_order,
        flags: encoded_flags,
        paper_width: Some(ps.paper_width),
        paper_height: Some(ps.paper_height),
        plot_paper_units: Some(ps.plot_paper_unit),
        block_header_handle,
        active_viewport_handle,
        viewport_handles,
    })))
}

/// Parses a `VIEWPORT` entity (`0x22`).
pub(crate) fn parse_viewport(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let center = rec.data.read_3bd()?;
    let width = rec.data.read_bd()?;
    let height = rec.data.read_bd()?;

    let mut view_target = [0.0; 3];
    let mut view_dir = [0.0, 0.0, 1.0];
    let mut view_twist = 0.0;
    let mut view_size = height;
    let mut lens_length = 50.0;
    let mut front_z = 0.0;
    let mut back_z = 0.0;
    let mut view_center = [0.0; 2];
    let mut num_frozen = 0_usize;
    let mut status_flag = 0_u32;
    let mut style_sheet = String::new();
    let mut render_mode = 0_u8;

    if rec.version.is_at_least_r2000() {
        view_target = rec.data.read_3bd()?;
        view_dir = rec.data.read_3bd()?;
        view_twist = rec.data.read_bd()?;
        view_size = rec.data.read_bd()?;
        lens_length = rec.data.read_bd()?;
        front_z = rec.data.read_bd()?;
        back_z = rec.data.read_bd()?;
        let _snap_ang = rec.data.read_bd()?;
        view_center = rec.data.read_2rd()?;
        let _snap_base = rec.data.read_2rd()?;
        let _snap_unit = rec.data.read_2rd()?;
        let _grid_unit = rec.data.read_2rd()?;
        let _circle_zoom = rec.data.read_bs()?;
        if rec.version.is_at_least_r2007() {
            let _grid_major = rec.data.read_bs()?;
        }
        num_frozen = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
        if num_frozen > MAX_STRUCTURE_ITEMS {
            return Err(BitError::InvalidLength);
        }
        status_flag = rec.data.read_bl()?;
        style_sheet = rec.read_string()?;
        render_mode = rec.data.read_rc()?;
        let _ucs_at_origin = rec.data.read_b()?;
        let _ucsvp = rec.data.read_b()?;
        let _ucsorg = rec.data.read_3bd()?;
        let _ucsxdir = rec.data.read_3bd()?;
        let _ucsydir = rec.data.read_3bd()?;
        let _ucs_elevation = rec.data.read_bd()?;
        let _ucs_ortho_view = rec.data.read_bs()?;
        if rec.version.is_at_least_r2004() {
            let _shadeplot_mode = rec.data.read_bs()?;
        }
    }
    if rec.version.is_at_least_r2007() {
        let _default_lights = rec.data.read_b()?;
        let _light_type = rec.data.read_rc()?;
        let _brightness = rec.data.read_bd()?;
        let _contrast = rec.data.read_bd()?;
        let _ambient = rec.read_cmc()?;
    }

    let mut frozen_layers = Vec::new();
    let mut clip_boundary = None;
    let mut named_ucs = None;
    let mut base_ucs = None;
    if rec.version.is_at_least_r2000() {
        frozen_layers.reserve(num_frozen.min(32));
        for _ in 0..num_frozen {
            let h = rec.read_handle()?;
            if h != 0 {
                frozen_layers.push(h);
            }
        }
        let clip = rec.read_handle()?;
        clip_boundary = (clip != 0).then_some(clip);
        if !rec.version.is_at_least_r2004() {
            let _vx = rec.read_handle()?;
        }
        let nucs = rec.read_handle()?;
        named_ucs = (nucs != 0).then_some(nucs);
        let bucs = rec.read_handle()?;
        base_ucs = (bucs != 0).then_some(bucs);
    } else {
        let _vx = rec.read_handle()?;
    }
    if rec.version.is_at_least_r2007() {
        let _bg = rec.read_handle()?;
        let _vs = rec.read_handle()?;
        let _shadeplot = rec.read_handle()?;
        let _sun = rec.read_handle()?;
    }

    Ok(ObjectPayload::Slice(Box::new(ViewportData {
        center,
        width,
        height,
        view_target,
        view_dir,
        view_twist,
        view_size,
        lens_length,
        front_z,
        back_z,
        view_center,
        status_flag,
        style_sheet,
        render_mode,
        frozen_layers,
        clip_boundary,
        named_ucs,
        base_ucs,
    })))
}

/// Parses a `VIEW` table record (`0x3D`).
pub(crate) fn parse_view(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let height = rec.data.read_bd()?;
    let width = rec.data.read_bd()?;
    let center = rec.data.read_2rd()?;
    let target = rec.data.read_3bd()?;
    let direction = rec.data.read_3bd()?;
    let twist = rec.data.read_bd()?;
    let lens_length = rec.data.read_bd()?;
    let _front_z = rec.data.read_bd()?;
    let _back_z = rec.data.read_bd()?;
    let view_mode = u16::from(rec.data.read_4bits()?);
    if rec.version.is_at_least_r2000() {
        let _render_mode = rec.data.read_rc()?;
    }
    if rec.version.is_at_least_r2007() {
        let _use_default_lights = rec.data.read_b()?;
        let _lighting_type = rec.data.read_rc()?;
        let _brightness = rec.data.read_bd()?;
        let _contrast = rec.data.read_bd()?;
        let _ambient = rec.read_cmc()?;
        let _bg = rec.read_handle()?;
        let _vs = rec.read_handle()?;
        let _sun = rec.read_handle()?;
    }
    let is_pspace = rec.data.read_b()?;
    if rec.version.is_at_least_r2000() && rec.data.read_b()? {
        let _uorg = rec.data.read_3bd()?;
        let _ux = rec.data.read_3bd()?;
        let _uy = rec.data.read_3bd()?;
        let _uelev = rec.data.read_bd()?;
        let _uortho = rec.data.read_bs()?;
        let _base_ucs = rec.read_handle()?;
        let _named_ucs = rec.read_handle()?;
    }
    if rec.version.is_at_least_r2007() {
        let _camera_plottable = rec.data.read_b()?;
        let _livesection = rec.read_handle()?;
    }
    Ok(ObjectPayload::View(Box::new(ViewEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
        height,
        width,
        center,
        target,
        direction,
        twist,
        lens_length,
        view_mode,
        is_pspace,
    })))
}

/// Parses a `UCS` table record (`0x3F`).
pub(crate) fn parse_ucs(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let origin = rec.data.read_3bd()?;
    let x_dir = rec.data.read_3bd()?;
    let y_dir = rec.data.read_3bd()?;
    if rec.version.is_at_least_r2000() {
        let _elevation = rec.data.read_bd()?;
        let _ortho_view = rec.data.read_bs()?;
        let num_ortho = usize::from(rec.data.read_bs()?);
        if num_ortho > MAX_UCS_ORTHO_PTS {
            return Err(BitError::InvalidLength);
        }
        for _ in 0..num_ortho {
            let _ty = rec.data.read_bs()?;
            let _pt = rec.data.read_3bd()?;
        }
        let _base_ucs = rec.read_handle()?;
        let _named_ucs = rec.read_handle()?;
    }
    Ok(ObjectPayload::Ucs(Box::new(UcsEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
        origin,
        x_dir,
        y_dir,
    })))
}

/// Parses a `VPORT` table record (`0x41`).
pub(crate) fn parse_vport(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let height = rec.data.read_bd()?;
    let width = rec.data.read_bd()?;
    let aspect_ratio = if height != 0.0 && height.is_finite() && width.is_finite() {
        width / height
    } else {
        0.0
    };
    let center = rec.data.read_2rd()?;
    let target = rec.data.read_3bd()?;
    let direction = rec.data.read_3bd()?;
    let twist = rec.data.read_bd()?;
    let lens_length = rec.data.read_bd()?;
    let _front_z = rec.data.read_bd()?;
    let _back_z = rec.data.read_bd()?;
    let view_mode = u16::from(rec.data.read_4bits()?);
    if rec.version.is_at_least_r2000() {
        let _render_mode = rec.data.read_rc()?;
    }
    if rec.version.is_at_least_r2007() {
        let _bg = rec.read_handle()?;
        let _vs = rec.read_handle()?;
        let _sun = rec.read_handle()?;
        let _use_default_lights = rec.data.read_b()?;
        let _lighting_type = rec.data.read_rc()?;
        let _brightness = rec.data.read_bd()?;
        let _contrast = rec.data.read_bd()?;
        let _ambient = rec.read_cmc()?;
    }
    let lower_left = rec.data.read_2rd()?;
    let upper_right = rec.data.read_2rd()?;
    let _ucsfollow = rec.data.read_b()?;
    let _circle_zoom = rec.data.read_bs()?;
    let _fastzoom = rec.data.read_b()?;
    let _ucsicon = rec.data.read_bb()?;
    let _gridmode = rec.data.read_b()?;
    let _gridunit = rec.data.read_2rd()?;
    let _snapmode = rec.data.read_b()?;
    let _snapstyle = rec.data.read_b()?;
    let _snapisopair = rec.data.read_bs()?;
    let _snapang = rec.data.read_bd()?;
    let _snapbase = rec.data.read_2rd()?;
    let _snapunit = rec.data.read_2rd()?;
    if rec.version.is_at_least_r2000() {
        let _ucs_at_origin = rec.data.read_b()?;
        let _ucsvp = rec.data.read_b()?;
        let _ucsorg = rec.data.read_3bd()?;
        let _ucsxdir = rec.data.read_3bd()?;
        let _ucsydir = rec.data.read_3bd()?;
        let _ucs_elevation = rec.data.read_bd()?;
        let _ucs_ortho_view = rec.data.read_bs()?;
        let _named_ucs = rec.read_handle()?;
        let _base_ucs = rec.read_handle()?;
    }
    if rec.version.is_at_least_r2007() {
        let _grid_flags = rec.data.read_bs()?;
        let _grid_major = rec.data.read_bs()?;
    }
    Ok(ObjectPayload::Vport(Box::new(VportEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
        height,
        aspect_ratio,
        center,
        target,
        direction,
        twist,
        lens_length,
        view_mode,
        lower_left,
        upper_right,
    })))
}

/// Parses a `VX_TABLE_RECORD` (`0x47`) entry used by older releases to name
/// paper-space viewports (`"1"` marks the overall sheet frame).
pub(crate) fn parse_vx(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let flags = u8::try_from(common.dxf_flags()).unwrap_or(0);
    let is_on = rec.data.read_b()?;
    let viewport_raw = rec.read_handle()?;
    let _prev_vx = rec.read_handle()?;
    Ok(ObjectPayload::Vx(Box::new(VxEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
        flags,
        is_on,
        viewport_handle: (viewport_raw != 0).then_some(viewport_raw),
    })))
}

/// Parses a `GEODATA` geographic reference object.
pub(crate) fn parse_geodata(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    if class_version > 10 {
        return Err(BitError::InvalidCode);
    }
    let host_block = rec.read_handle()?;
    let coord_type = rec.data.read_bs()?;
    let (design_point, ref_point, up_dir, units_horiz, units_vert, coord_system_def, geo_rss_tag) =
        if rec.version.is_at_least_r2010() {
            let des_pt = rec.data.read_3bd()?;
            let ref_pt = rec.data.read_3bd()?;
            let _uh_scale = rec.data.read_bd()?;
            let uh = rec.data.read_bl()?;
            let _uv_scale = rec.data.read_bd()?;
            let uv = rec.data.read_bl()?;
            let up = rec.data.read_3bd()?;
            let _north_dir = rec.data.read_2rd()?;
            let _scale_est = rec.data.read_bl()?;
            let _user_scale = rec.data.read_bd()?;
            let _sea_level_corr = rec.data.read_b()?;
            let _sea_level_elev = rec.data.read_bd()?;
            let _proj_radius = rec.data.read_bd()?;
            let csd = rec.read_string()?;
            let rss = rec.read_string()?;
            (des_pt, ref_pt, up, uh, Some(uv), csd, rss)
        } else {
            let ref_pt = read_3bd_1(&mut rec.data)?;
            let uh = rec.data.read_bl()?;
            let des_pt = rec.data.read_3bd()?;
            let _obs_pt = rec.data.read_3bd()?;
            let up = rec.data.read_3bd()?;
            let _north_rad = rec.data.read_bd()?;
            let _scale_vec = read_3bd_1(&mut rec.data)?;
            let csd = rec.read_string()?;
            let rss = rec.read_string()?;
            let _unit_scale = rec.data.read_bd()?;
            let _datum = rec.read_string()?;
            let _wkt = rec.read_string()?;
            (des_pt, ref_pt, up, uh, None, csd, rss)
        };
    let _obs_from = rec.read_string()?;
    let _obs_to = rec.read_string()?;
    let _obs_cov = rec.read_string()?;
    let mesh_point_count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if mesh_point_count > MAX_GEODATA_MESH_ITEMS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..mesh_point_count {
        let _src = rec.data.read_2rd()?;
        let _dst = rec.data.read_2rd()?;
    }
    let mesh_face_count = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
    if mesh_face_count > MAX_GEODATA_MESH_ITEMS {
        return Err(BitError::InvalidLength);
    }
    for _ in 0..mesh_face_count {
        let _a = rec.data.read_bl()?;
        let _b = rec.data.read_bl()?;
        let _c = rec.data.read_bl()?;
    }
    if !rec.version.is_at_least_r2010() {
        let _has_civil = rec.data.read_b()?;
        let _obs_false = rec.data.read_b()?;
        let _ref1 = rec.data.read_2rd()?;
        let _ref2 = rec.data.read_2rd()?;
        let _u1 = rec.data.read_bl()?;
        let _u2 = rec.data.read_bl()?;
        let _z1 = rec.data.read_2rd()?;
        let _z2 = rec.data.read_2rd()?;
        let _ub = rec.data.read_b()?;
        let _ndeg = rec.data.read_bd()?;
        let _nrad = rec.data.read_bd()?;
        let _scale_est = rec.data.read_bl()?;
        let _user_scale = rec.data.read_bd()?;
        let _sea_level_corr = rec.data.read_b()?;
        let _sea_level_elev = rec.data.read_bd()?;
        let _proj_radius = rec.data.read_bd()?;
    }
    Ok(ObjectPayload::Slice(Box::new(GeoData {
        class_version,
        host_block,
        coord_type,
        design_point,
        ref_point,
        up_dir,
        units_horiz,
        units_vert,
        coord_system_def,
        geo_rss_tag,
        mesh_point_count,
        mesh_face_count,
    })))
}

/// Relative tolerance for comparing a viewport's paper-space rectangle against
/// its model-space camera when identifying the overall sheet frame.
const SHEET_FRAME_REL_TOL: f64 = 1.0e-6;

fn approx_eq(a: f64, b: f64) -> bool {
    a.is_finite()
        && b.is_finite()
        && (a - b).abs() <= SHEET_FRAME_REL_TOL * a.abs().max(b.abs()).max(1.0)
}

struct ViewportCamera {
    view_target: [f64; 3],
    view_dir: [f64; 3],
    view_twist: f64,
    view_size: f64,
    view_center: [f64; 2],
    perspective: bool,
}

/// Reads the camera parameters stored in `ACAD` / `MVIEW` extended data on a
/// pre-`AC1015` `VIEWPORT` record.
fn viewport_camera_from_mview_eed(
    rec: &ObjectRecord,
    version: DwgVersion,
    codepage: u16,
    app_names: &BTreeMap<u64, &str>,
) -> Option<ViewportCamera> {
    let eed = match &rec.common {
        CommonData::Entity(e) => &e.eed,
        CommonData::Object(o) => &o.eed,
    };
    for chunk in eed {
        let app_h = chunk.app_handle.resolve(rec.handle);
        if !app_names
            .get(&app_h)
            .is_some_and(|name| name.eq_ignore_ascii_case("ACAD"))
        {
            continue;
        }
        let items = eed_items(&chunk.bytes, version, codepage);
        if items.len() < 13 {
            continue;
        }
        let (
            EedItem::String(marker),
            EedItem::Control(0),
            EedItem::Int16(_ver),
            EedItem::Point(view_target),
            EedItem::Point(view_dir),
            EedItem::Real(view_twist),
            EedItem::Real(view_size),
            EedItem::Real(vcx),
            EedItem::Real(vcy),
            EedItem::Real(_lens_len),
            EedItem::Real(_front_z),
            EedItem::Real(_back_z),
            EedItem::Int16(view_mode),
        ) = (
            &items[0], &items[1], &items[2], &items[3], &items[4], &items[5], &items[6], &items[7],
            &items[8], &items[9], &items[10], &items[11], &items[12],
        )
        else {
            continue;
        };
        if !marker.eq_ignore_ascii_case("MVIEW") {
            continue;
        }
        return Some(ViewportCamera {
            view_target: *view_target,
            view_dir: *view_dir,
            view_twist: *view_twist,
            view_size: *view_size,
            view_center: [*vcx, *vcy],
            perspective: (*view_mode & 0x01) != 0,
        });
    }
    None
}

/// Returns `true` when a viewport's camera matches the overall sheet frame
/// when neither `LAYOUT.viewport_handles` nor `VX_TABLE_RECORD` covers the
/// sheet.
fn is_sheet_frame_camera(vp: &ViewportData, cam: &ViewportCamera, is_active_vp: bool) -> bool {
    let centered = (approx_eq(cam.view_center[0], vp.center[0])
        && approx_eq(cam.view_center[1], vp.center[1]))
        || (is_active_vp && approx_eq(vp.center[0], 0.0) && approx_eq(vp.center[1], 0.0));
    vp.height.is_finite()
        && vp.height > 0.0
        && approx_eq(cam.view_size, vp.height)
        && centered
        && approx_eq(cam.view_target[0], 0.0)
        && approx_eq(cam.view_target[1], 0.0)
        && approx_eq(cam.view_target[2], 0.0)
        && approx_eq(cam.view_dir[0], 0.0)
        && approx_eq(cam.view_dir[1], 0.0)
        && approx_eq(cam.view_dir[2], 1.0)
        && approx_eq(cam.view_twist, 0.0)
        && !cam.perspective
        && vp.clip_boundary.is_none()
}

/// Identifies at most one overall sheet-frame viewport for a paper-space
/// layout:
/// 1. First entry of `LAYOUT.viewport_handles` when that list is non-empty
///    (`AC1018+`).
/// 2. The viewport linked to a `VX_TABLE_RECORD` named `"1"` when any viewport
///    on the sheet is referenced by the `VX` table (`AC1012`–`AC1015`).
/// 3. The unique viewport whose camera (from the record on `AC1015+`, or from
///    `ACAD` `MVIEW` extended data on earlier releases) matches the sheet
///    frame when neither structure names the sheet's viewports.
fn sheet_frame_viewport_handle(
    layout: &LayoutEntry,
    vps: &[(u64, &ViewportData)],
    vx_by_viewport: &BTreeMap<u64, &VxEntry>,
    vp_records: &BTreeMap<u64, &ObjectRecord>,
    app_names: &BTreeMap<u64, &str>,
    version: Option<DwgVersion>,
    codepage: u16,
) -> Option<u64> {
    if !layout.viewport_handles.is_empty() {
        return layout
            .viewport_handles
            .first()
            .copied()
            .filter(|&h| h != 0 && vps.iter().any(|&(vh, _)| vh == h));
    }
    if vps.iter().any(|&(vh, _)| vx_by_viewport.contains_key(&vh)) {
        return vps
            .iter()
            .find(|&&(vh, _)| vx_by_viewport.get(&vh).is_some_and(|vx| vx.name == "1"))
            .map(|&(vh, _)| vh);
    }
    let is_r2000_plus = version.is_some_and(DwgVersion::is_at_least_r2000);
    let mut matched = None;
    for &(vh, vp) in vps {
        let cam = if is_r2000_plus {
            Some(ViewportCamera {
                view_target: vp.view_target,
                view_dir: vp.view_dir,
                view_twist: vp.view_twist,
                view_size: vp.view_size,
                view_center: vp.view_center,
                perspective: (vp.status_flag & 0x01) != 0,
            })
        } else {
            version.and_then(|ver| {
                vp_records
                    .get(&vh)
                    .and_then(|rec| viewport_camera_from_mview_eed(rec, ver, codepage, app_names))
            })
        };
        if let Some(cam) = cam {
            if is_sheet_frame_camera(vp, &cam, layout.active_viewport_handle == Some(vh)) {
                if matched.is_some() {
                    return None;
                }
                matched = Some(vh);
            }
        }
    }
    matched
}

/// Computes orthonormal `(dir, x_dir, up)` camera vectors from `view_dir` and
/// `twist` (radians). Returns `None` if `view_dir` is zero or non-finite.
fn camera_basis(view_dir: [f64; 3], twist: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let len = libm::sqrt(
        view_dir[0] * view_dir[0] + view_dir[1] * view_dir[1] + view_dir[2] * view_dir[2],
    );
    if !len.is_finite() || len < MIN_AXIS_NORM || !twist.is_finite() {
        return None;
    }
    let z = [view_dir[0] / len, view_dir[1] / len, view_dir[2] / len];
    let world_up = if z[0].abs() < 1.0e-3 && z[1].abs() < 1.0e-3 {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let rx = cross(world_up, z);
    let rlen = libm::sqrt(rx[0] * rx[0] + rx[1] * rx[1] + rx[2] * rx[2]);
    if !rlen.is_finite() || rlen < MIN_AXIS_NORM {
        return None;
    }
    let base_x = [rx[0] / rlen, rx[1] / rlen, rx[2] / rlen];
    let base_y = cross(z, base_x);
    let c = libm::cos(-twist);
    let s = libm::sin(-twist);
    let x = [
        c * base_x[0] + s * base_y[0],
        c * base_x[1] + s * base_y[1],
        c * base_x[2] + s * base_y[2],
    ];
    let up = [
        -s * base_x[0] + c * base_y[0],
        -s * base_x[1] + c * base_y[1],
        -s * base_x[2] + c * base_y[2],
    ];
    Some((z, x, up))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Maps layouts, paper-space viewports, named views, UCS records, `VPORT`
/// records, and `GEODATA` into `ir.model.drawings`, `ir.model.saved_views`,
/// `ir.model.attributes`, and `ir.native["dwg"]`.
pub(crate) fn map_layouts_views_and_geo(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    targets: &mut HandleTargets,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (_units, _sys, mm_per_unit, _unstated) = db.resolved_units();
    let mut attrs_out: Vec<SourceAttribute> = Vec::new();
    let mut native_layouts: Vec<NativeRecord> = Vec::new();
    let mut native_ucs: Vec<NativeRecord> = Vec::new();
    let mut native_vports: Vec<NativeRecord> = Vec::new();
    let mut native_geo: Vec<NativeRecord> = Vec::new();
    let layer_ids: BTreeMap<u64, LayerId> = db
        .layers
        .iter()
        .filter_map(|&idx| db.objects.get(idx.index()))
        .filter(|rec| matches!(rec.payload, ObjectPayload::Layer(_)))
        .map(|rec| (rec.handle, ids::layer_id(rec.key)))
        .collect();
    let mut vp_frozen_override_count = 0_usize;

    // Group paper-space VIEWPORT entities by their owning block_header handle
    // in block order (falling back to ascending handle order), and collect
    // APPID names and VX links for frame-viewport identification.
    let mut vps_by_block: BTreeMap<u64, Vec<(u64, &ViewportData)>> = BTreeMap::new();
    let mut vp_records: BTreeMap<u64, &ObjectRecord> = BTreeMap::new();
    let mut app_names: BTreeMap<u64, &str> = BTreeMap::new();
    for rec in &db.objects {
        if let Some(vp) = slice_payload::<ViewportData>(rec) {
            let owner = rec.common.owner().unwrap_or(0);
            vps_by_block
                .entry(owner)
                .or_default()
                .push((rec.handle, vp));
            vp_records.insert(rec.handle, rec);
        } else if let ObjectPayload::AppId(app) = &rec.payload {
            app_names.insert(rec.handle, app.name.as_str());
        }
    }
    let mut vx_by_viewport: BTreeMap<u64, &VxEntry> = BTreeMap::new();
    for &idx in &db.vxs {
        let Some(rec) = db.objects.get(idx.index()) else {
            continue;
        };
        let ObjectPayload::Vx(vx) = &rec.payload else {
            continue;
        };
        if let Some(vp_h) = vx.viewport_handle.filter(|&h| h != 0) {
            vx_by_viewport
                .entry(vp_h)
                .and_modify(|cur| {
                    if cur.name != "1" && vx.name == "1" {
                        *cur = vx;
                    }
                })
                .or_insert(vx);
        }
    }
    let mut block_entity_pos: BTreeMap<(u64, u64), usize> = BTreeMap::new();
    for &idx in &db.blocks {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::BlockHeader(bh) = &rec.payload {
            for (pos, &ent_idx) in bh.entities.iter().enumerate() {
                if let Some(ent_rec) = db.objects.get(ent_idx.index()) {
                    block_entity_pos.insert((rec.handle, ent_rec.handle), pos);
                }
            }
        }
    }
    for (&owner, vps) in &mut vps_by_block {
        vps.sort_by_key(|(h, _)| {
            let pos = block_entity_pos.get(&(owner, *h)).copied();
            (pos.is_none(), pos, *h)
        });
    }

    // Sort layouts deterministically by (tab_order, handle).
    let mut sorted_layouts: Vec<(u64, &LayoutEntry)> = Vec::new();
    for &idx in &db.layouts {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::Layout(entry) = &rec.payload {
            sorted_layouts.push((rec.handle, entry));
        }
    }
    sorted_layouts.sort_by_key(|(h, l)| (l.tab_order, *h));

    for (lh, layout) in sorted_layouts {
        let key = db.object_key(lh);
        let rot_mode = (layout.flags >> 12) & 0x03;
        let is_model = layout.name.eq_ignore_ascii_case("MODEL");
        let mut layout_native_ref = None;
        if native_layouts.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("layout", key) {
                layout_native_ref = Some(nid.clone());
                native_layouts.push(NativeRecord::from_identity(
                    nid,
                    [
                        ("name".to_owned(), NativeField::Text(layout.name.clone())),
                        (
                            "tab_order".to_owned(),
                            NativeField::Text(layout.tab_order.to_string()),
                        ),
                        (
                            "is_model".to_owned(),
                            NativeField::Text(is_model.to_string()),
                        ),
                        (
                            "paper_width_mm".to_owned(),
                            NativeField::Text(
                                layout
                                    .paper_width
                                    .map_or_else(String::new, |v| v.to_string()),
                            ),
                        ),
                        (
                            "paper_height_mm".to_owned(),
                            NativeField::Text(
                                layout
                                    .paper_height
                                    .map_or_else(String::new, |v| v.to_string()),
                            ),
                        ),
                        (
                            "plot_paper_unit".to_owned(),
                            NativeField::Text(
                                layout
                                    .plot_paper_units
                                    .map_or_else(String::new, |v| v.to_string()),
                            ),
                        ),
                        (
                            "plot_rotation_mode".to_owned(),
                            NativeField::Text(rot_mode.to_string()),
                        ),
                    ],
                ));
            }
        }
        if is_model {
            continue;
        }

        let sheet_id = ids::drawing_sheet_id(key);
        targets.drawings.insert(lh, sheet_id.clone());
        let mut sheet_items = Vec::new();
        if let Some(bh) = layout.block_header_handle {
            if let Some(vps) = vps_by_block.remove(&bh) {
                let frame_vp_handle = sheet_frame_viewport_handle(
                    layout,
                    &vps,
                    &vx_by_viewport,
                    &vp_records,
                    &app_names,
                    db.version,
                    db.codepage,
                );
                for (vp_h, vp) in vps {
                    if frame_vp_handle == Some(vp_h) {
                        continue;
                    }
                    let vp_key = db.object_key(vp_h);
                    let view_id = ids::drawing_view_id(vp_key);
                    targets.drawings.insert(vp_h, view_id.clone());
                    let mut view = View::default();
                    view.shows.push(InstanceTarget::new(PmiTarget::Product {
                        product: ids::root_definition_id(),
                    }));
                    if vp.height.is_finite()
                        && vp.height > 0.0
                        && vp.view_size.is_finite()
                        && vp.view_size > 0.0
                    {
                        let model_h_mm = vp.view_size * mm_per_unit;
                        if model_h_mm.is_finite() && model_h_mm > 0.0 {
                            view.scale = PositiveReal::new(vp.height / model_h_mm);
                        }
                    }
                    if let Some((z, x, up)) = camera_basis(vp.view_dir, vp.view_twist) {
                        view.direction = NonzeroVector::new(z);
                        view.x_direction = NonzeroVector::new(x);
                        let ox = (vp.view_target[0]
                            + vp.view_center[0] * x[0]
                            + vp.view_center[1] * up[0])
                            * mm_per_unit;
                        let oy = (vp.view_target[1]
                            + vp.view_center[0] * x[1]
                            + vp.view_center[1] * up[1])
                            * mm_per_unit;
                        let oz = (vp.view_target[2]
                            + vp.view_center[0] * x[2]
                            + vp.view_center[1] * up[2])
                            * mm_per_unit;
                        view.origin = FinitePoint3::new(Point3::new(ox, oy, oz));
                        if (vp.status_flag & 0x01) != 0
                            && vp.lens_length.is_finite()
                            && vp.lens_length > 0.0
                            && vp.view_size.is_finite()
                            && vp.view_size > 0.0
                        {
                            let model_h_mm = vp.view_size * mm_per_unit;
                            view.perspective =
                                PositiveLength::new(model_h_mm * vp.lens_length / 24.0);
                        }
                    }
                    let mut view_drawing =
                        Drawing::new(view_id.clone(), DrawingDefinition::View(Box::new(view)));
                    view_drawing.visible = Some(true);
                    let resolved_frozen: Vec<&str> = vp
                        .frozen_layers
                        .iter()
                        .filter(|&&h| h != 0)
                        .filter_map(|h| layer_ids.get(h).map(LayerId::as_str))
                        .collect();
                    if !resolved_frozen.is_empty() {
                        if let Some(next) = vp_frozen_override_count.checked_add(1) {
                            vp_frozen_override_count = next;
                        }
                    }
                    if vp.clip_boundary.is_some() || !resolved_frozen.is_empty() {
                        let mut vals = vec![
                            AttributeValue::float(vp.width),
                            AttributeValue::float(vp.height),
                            AttributeValue::float(vp.view_twist),
                        ];
                        if let Some(cb) = vp.clip_boundary {
                            vals.push(Some(AttributeValue::Reference(format!("0x{cb:x}"))));
                        }
                        if !resolved_frozen.is_empty() {
                            vals.push(Some(AttributeValue::String(resolved_frozen.join(","))));
                        }
                        push_attr(
                            ctx,
                            &mut attrs_out,
                            vp_key,
                            AttributeTarget::Drawing(view_id.clone()),
                            "dwg.viewport.details",
                            vals,
                        )?;
                    }
                    ctx.charge_entities(1, "dwg drawing viewport")?;
                    ir.model.drawings.push(view_drawing);

                    let mut placed = Placed::new(view_id);
                    placed.position = FiniteVector::new([vp.center[0], vp.center[1]]);
                    sheet_items.push(placed);
                }
            }
        }

        // Paper width and height are stored in millimetres; swap for 90/270-degree rotation.
        let size = match (layout.paper_width, layout.paper_height) {
            (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
                let (sw, sh) = if rot_mode == 1 || rot_mode == 3 {
                    (h, w)
                } else {
                    (w, h)
                };
                match (PositiveLength::new(sw), PositiveLength::new(sh)) {
                    (Some(width), Some(height)) => Some(SheetSize { width, height }),
                    _ => None,
                }
            }
            _ => None,
        };
        let sheet = Sheet {
            size,
            items: sheet_items,
            ..Sheet::default()
        };
        let mut drawing = Drawing::new(sheet_id.clone(), DrawingDefinition::Sheet(sheet));
        if !layout.name.is_empty() {
            drawing.name = Some(layout.name.clone());
        }
        drawing.native_ref = layout_native_ref;
        push_attr(
            ctx,
            &mut attrs_out,
            key,
            AttributeTarget::Drawing(sheet_id),
            "dwg.layout.tab_order",
            vec![Some(AttributeValue::Integer(i64::from(layout.tab_order)))],
        )?;
        ctx.charge_entities(1, "dwg drawing sheet")?;
        ir.model.drawings.push(drawing);
    }

    if vp_frozen_override_count > 0 {
        losses.push(DwgLossCode::ViewportLayerFreezeNotApplied.note(format!(
            "{vp_frozen_override_count} paper-space viewport(s) carry per-viewport frozen layer overrides not representable as global layer visibility"
        )));
    }

    // Map named VIEW records into SavedView (without claiming home unless no other exists).
    let mut has_home = false;
    for &idx in &db.views {
        let rec = &db.objects[idx.index()];
        let ObjectPayload::View(view) = &rec.payload else {
            continue;
        };
        let key = db.object_key(rec.handle);
        let sv_id = ids::saved_view_id(key);
        targets.saved_views.insert(rec.handle, sv_id.clone());
        let camera = build_saved_camera(
            &SavedCameraInput {
                target_du: view.target,
                view_center_du: view.center,
                view_dir: view.direction,
                twist: view.twist,
                height_du: view.height,
                lens_length: view.lens_length,
                perspective: (view.view_mode & 0x01) != 0,
            },
            mm_per_unit,
        );
        let mut sv = SavedView::new(sv_id, false);
        if !view.name.is_empty() {
            sv.name = Some(view.name.clone());
        }
        sv.camera = camera;
        ctx.charge_entities(1, "dwg saved view")?;
        ir.model.saved_views.push(sv);
    }

    // Map named UCS table records.
    for &idx in &db.ucs {
        let rec = &db.objects[idx.index()];
        let ObjectPayload::Ucs(ucs) = &rec.payload else {
            continue;
        };
        if native_ucs.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("ucs", rec.key) {
                native_ucs.push(NativeRecord::from_identity(
                    nid,
                    [
                        ("name".to_owned(), NativeField::Text(ucs.name.clone())),
                        (
                            "origin".to_owned(),
                            NativeField::Text(format!(
                                "{},{},{}",
                                ucs.origin[0], ucs.origin[1], ucs.origin[2]
                            )),
                        ),
                        (
                            "x_dir".to_owned(),
                            NativeField::Text(format!(
                                "{},{},{}",
                                ucs.x_dir[0], ucs.x_dir[1], ucs.x_dir[2]
                            )),
                        ),
                        (
                            "y_dir".to_owned(),
                            NativeField::Text(format!(
                                "{},{},{}",
                                ucs.y_dir[0], ucs.y_dir[1], ucs.y_dir[2]
                            )),
                        ),
                    ],
                ));
            }
        }
    }

    // Record VPORT table entries; promote the first valid *Active VPORT to home SavedView.
    for &idx in &db.vxs {
        let rec = &db.objects[idx.index()];
        let ObjectPayload::Vx(vx) = &rec.payload else {
            continue;
        };
        if native_vports.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("vx", rec.key) {
                native_vports.push(NativeRecord::from_identity(
                    nid,
                    [
                        ("kind".to_owned(), NativeField::Text("vx".to_owned())),
                        ("name".to_owned(), NativeField::Text(vx.name.clone())),
                        ("flags".to_owned(), NativeField::Text(vx.flags.to_string())),
                        ("is_on".to_owned(), NativeField::Text(vx.is_on.to_string())),
                        (
                            "viewport_handle".to_owned(),
                            NativeField::Text(
                                vx.viewport_handle
                                    .map_or_else(String::new, |h| format!("0x{h:x}")),
                            ),
                        ),
                    ],
                ));
            }
        }
    }
    for &idx in &db.vports {
        let rec = &db.objects[idx.index()];
        let ObjectPayload::Vport(vp) = &rec.payload else {
            continue;
        };
        if !has_home && vp.name.eq_ignore_ascii_case("*ACTIVE") {
            if let Some(camera) = build_saved_camera(
                &SavedCameraInput {
                    target_du: vp.target,
                    view_center_du: vp.center,
                    view_dir: vp.direction,
                    twist: vp.twist,
                    height_du: vp.height,
                    lens_length: vp.lens_length,
                    perspective: (vp.view_mode & 0x01) != 0,
                },
                mm_per_unit,
            ) {
                let sv_id = ids::saved_view_id(rec.key);
                let mut sv = SavedView::new(sv_id.clone(), true);
                sv.name = Some(vp.name.clone());
                sv.camera = Some(camera);
                ctx.charge_entities(1, "dwg active vport saved view")?;
                ir.model.saved_views.push(sv);
                targets.saved_views.insert(rec.handle, sv_id);
                has_home = true;
            }
        }
        if native_vports.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("vport", rec.key) {
                native_vports.push(NativeRecord::from_identity(
                    nid,
                    [
                        ("name".to_owned(), NativeField::Text(vp.name.clone())),
                        (
                            "height".to_owned(),
                            NativeField::Text(vp.height.to_string()),
                        ),
                        (
                            "aspect_ratio".to_owned(),
                            NativeField::Text(vp.aspect_ratio.to_string()),
                        ),
                        ("twist".to_owned(), NativeField::Text(vp.twist.to_string())),
                    ],
                ));
            }
        }
    }

    // Record standalone PLOTSETTINGS entries in the layouts arena.
    for rec in &db.objects {
        let Some(ps) = slice_payload::<PlotSettingsData>(rec) else {
            continue;
        };
        if native_layouts.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("plotsettings", rec.key) {
                native_layouts.push(NativeRecord::from_identity(
                    nid,
                    [
                        (
                            "kind".to_owned(),
                            NativeField::Text("plot_settings".to_owned()),
                        ),
                        (
                            "printer_cfg_file".to_owned(),
                            NativeField::Text(ps.printer_cfg_file.clone()),
                        ),
                        (
                            "paper_size".to_owned(),
                            NativeField::Text(ps.paper_size.clone()),
                        ),
                        (
                            "canonical_media_name".to_owned(),
                            NativeField::Text(ps.canonical_media_name.clone()),
                        ),
                        (
                            "paper_width_mm".to_owned(),
                            NativeField::Text(ps.paper_width.to_string()),
                        ),
                        (
                            "paper_height_mm".to_owned(),
                            NativeField::Text(ps.paper_height.to_string()),
                        ),
                        (
                            "plot_paper_unit".to_owned(),
                            NativeField::Text(ps.plot_paper_unit.to_string()),
                        ),
                        (
                            "plot_rotation_mode".to_owned(),
                            NativeField::Text(ps.plot_rotation_mode.to_string()),
                        ),
                        (
                            "plot_type".to_owned(),
                            NativeField::Text(ps.plot_type.to_string()),
                        ),
                        (
                            "plot_flags".to_owned(),
                            NativeField::Text(ps.plot_flags.to_string()),
                        ),
                        (
                            "stylesheet".to_owned(),
                            NativeField::Text(ps.stylesheet.clone()),
                        ),
                    ],
                ));
            }
        }
    }

    // Record GEODATA entries both as native records and document attributes.
    for rec in &db.objects {
        let Some(geo) = slice_payload::<GeoData>(rec) else {
            continue;
        };
        if native_geo.len() < MAX_NATIVE_STRUCTURE_RECORDS {
            if let Some(nid) = super::native_identity("geodata", rec.key) {
                native_geo.push(NativeRecord::from_identity(
                    nid,
                    [
                        (
                            "coord_type".to_owned(),
                            NativeField::Text(geo.coord_type.to_string()),
                        ),
                        (
                            "design_point".to_owned(),
                            NativeField::Text(format!(
                                "{},{},{}",
                                geo.design_point[0], geo.design_point[1], geo.design_point[2]
                            )),
                        ),
                        (
                            "ref_point".to_owned(),
                            NativeField::Text(format!(
                                "{},{},{}",
                                geo.ref_point[0], geo.ref_point[1], geo.ref_point[2]
                            )),
                        ),
                        (
                            "units_horiz".to_owned(),
                            NativeField::Text(geo.units_horiz.to_string()),
                        ),
                        (
                            "coord_system_def".to_owned(),
                            NativeField::Text(geo.coord_system_def.clone()),
                        ),
                        (
                            "geo_rss_tag".to_owned(),
                            NativeField::Text(geo.geo_rss_tag.clone()),
                        ),
                    ],
                ));
            }
        }
        push_attr(
            ctx,
            &mut attrs_out,
            rec.key,
            AttributeTarget::Document,
            "dwg.geodata",
            vec![
                Some(AttributeValue::Integer(i64::from(geo.coord_type))),
                AttributeValue::vector(geo.design_point),
                AttributeValue::vector(geo.ref_point),
                Some(AttributeValue::String(geo.coord_system_def.clone())),
            ],
        )?;
    }

    ir.model.attributes.extend(attrs_out);
    if !native_layouts.is_empty() {
        charge_native_records(ctx, &native_layouts, "dwg layout records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("layouts", native_layouts)
            .map_err(|e| CodecError::Malformed(format!("failed to store layout records: {e}")))?;
    }
    if !native_ucs.is_empty() {
        charge_native_records(ctx, &native_ucs, "dwg UCS records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("ucs", native_ucs)
            .map_err(|e| CodecError::Malformed(format!("failed to store UCS records: {e}")))?;
    }
    if !native_vports.is_empty() {
        charge_native_records(ctx, &native_vports, "dwg VPORT records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("vports", native_vports)
            .map_err(|e| CodecError::Malformed(format!("failed to store VPORT records: {e}")))?;
    }
    if !native_geo.is_empty() {
        charge_native_records(ctx, &native_geo, "dwg GEODATA records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("geodata", native_geo)
            .map_err(|e| CodecError::Malformed(format!("failed to store GEODATA records: {e}")))?;
    }
    Ok(())
}

struct SavedCameraInput {
    target_du: [f64; 3],
    view_center_du: [f64; 2],
    view_dir: [f64; 3],
    twist: f64,
    height_du: f64,
    lens_length: f64,
    perspective: bool,
}

fn build_saved_camera(input: &SavedCameraInput, mm_per_unit: f64) -> Option<ViewCamera> {
    let SavedCameraInput {
        target_du,
        view_center_du,
        view_dir,
        twist,
        height_du,
        lens_length,
        perspective,
    } = *input;
    let (z, x, up) = camera_basis(view_dir, twist)?;
    let up_unit = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(up[0], up[1], up[2]))?;
    let height_mm = height_du * mm_per_unit;
    let height = PositiveLength::new(height_mm)?;
    let cx = if view_center_du[0].is_finite() {
        view_center_du[0]
    } else {
        0.0
    };
    let cy = if view_center_du[1].is_finite() {
        view_center_du[1]
    } else {
        0.0
    };
    let target = FinitePoint3::new(Point3::new(
        (target_du[0] + cx * x[0] + cy * up[0]) * mm_per_unit,
        (target_du[1] + cx * x[1] + cy * up[1]) * mm_per_unit,
        (target_du[2] + cx * x[2] + cy * up[2]) * mm_per_unit,
    ))?;
    let dist = if perspective && lens_length.is_finite() && lens_length > 0.0 {
        (height_mm * lens_length / 24.0).max(height_mm)
    } else {
        height_mm.max(1.0)
    };
    let eye = FinitePoint3::new(Point3::new(
        target.get().x + z[0] * dist,
        target.get().y + z[1] * dist,
        target.get().z + z[2] * dist,
    ))?;
    let projection = if perspective && lens_length.is_finite() && lens_length > 0.0 {
        let fov = 2.0 * libm::atan(12.0 / lens_length);
        cadmpeg_ir::scalar::InteriorAngle::new(fov)
            .map_or(ViewProjection::Orthographic { height }, |field_of_view| {
                ViewProjection::Perspective { field_of_view }
            })
    } else {
        ViewProjection::Orthographic { height }
    };
    Some(ViewCamera {
        eye,
        target,
        up: up_unit,
        projection,
    })
}
