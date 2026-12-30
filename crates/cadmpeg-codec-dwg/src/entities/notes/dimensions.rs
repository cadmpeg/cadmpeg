// SPDX-License-Identifier: Apache-2.0
//! Dimensions (`ORDINATE`, `LINEAR`, `ALIGNED`, `ANG3PT`, `ANG2LN`, `RADIUS`,
//! `DIAMETER`, `LARGE_RADIAL_DIMENSION`, `ARC_DIMENSION`), `DIMSTYLE` with
//! `ACAD` `"DSTYLE"` extended-data overrides, and `DIMASSOC` associativity.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::pmi::display::{LineDirections, NumberFormat};
use cadmpeg_ir::pmi::stated::StatedTolerance;
use cadmpeg_ir::pmi::{
    DimensionDisplay, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation,
    PresentationForm,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, FiniteVector, NonzeroVector, PositiveLength};

use crate::bits::{BitError, DwgColor};
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{DimStyleEntry, DimStyleVars, DwgDatabase, ObjectPayload, ObjectRecord};
use crate::record::{CommonData, RecordStreams};
use crate::space::arbitrary_axis_frame;

use super::text::{clean_text, read_common_table_flags, resolve_text_style};
use super::{
    attach_to_layer, eed_items, insert_opt, plane_transform_from_ocs, EedItem, NotesContext,
};

/// Maximum number of `DIMASSOC` object references admitted per record.
// resource-cap: MAX_DIMASSOC_REFS = 1
const MAX_DIMASSOC_REFS: usize = 64;
/// Maximum number of XREF or intersection handles per `DIMASSOC` ref.
// resource-cap: MAX_DIMASSOC_HANDLES = 2
const MAX_DIMASSOC_HANDLES: usize = 4_096;

/// Relative tolerance for comparing computed vs stored dimension measurements.
const MEASURE_TOL_REL: f64 = 1.0e-5;
/// Absolute tolerance floor for comparing computed vs stored dimension measurements.
const MEASURE_TOL_ABS: f64 = 1.0e-5;
/// Minimum vector norm accepted when computing angular dimensions.
const MIN_VECTOR_NORM: f64 = 1.0e-12;
/// Angular inclusion tolerance for choosing minor vs reflex 3-point angle sweep.
const ANGLE_SWEEP_TOL: f64 = 1.0e-9;
/// Minimum 2D cross-product denominator accepted for line intersection.
const MIN_CROSS_DENOM: f64 = 1.0e-12;

/// Parsed fields common to all nine dimension entity types.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DimCommon {
    pub(crate) class_version: Option<u8>,
    pub(crate) extrusion: [f64; 3],
    pub(crate) text_midpt: [f64; 2],
    pub(crate) elevation: f64,
    pub(crate) flag1: u8,
    pub(crate) user_text: String,
    pub(crate) text_rotation: f64,
    pub(crate) horiz_dir: f64,
    pub(crate) ins_scale: [f64; 3],
    pub(crate) ins_rotation: f64,
    pub(crate) attachment: Option<u16>,
    pub(crate) lspace_style: Option<u16>,
    pub(crate) lspace_factor: Option<f64>,
    pub(crate) act_measurement: Option<f64>,
    pub(crate) flip_arrow1: bool,
    pub(crate) flip_arrow2: bool,
    pub(crate) clone_ins_pt: [f64; 2],
    pub(crate) dimstyle_handle: u64,
    pub(crate) block_handle: u64,
}

/// Specific geometry for each of the nine dimension entity types.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DimVariant {
    Ordinate {
        def_pt: [f64; 3],
        feature_pt: [f64; 3],
        leader_endpt: [f64; 3],
        flag2: u8,
    },
    Linear {
        xline1_pt: [f64; 3],
        xline2_pt: [f64; 3],
        def_pt: [f64; 3],
        oblique_angle: f64,
        dim_rotation: f64,
    },
    Aligned {
        xline1_pt: [f64; 3],
        xline2_pt: [f64; 3],
        def_pt: [f64; 3],
        oblique_angle: f64,
    },
    Ang3Pt {
        def_pt: [f64; 3],
        xline1_pt: [f64; 3],
        xline2_pt: [f64; 3],
        center_pt: [f64; 3],
    },
    Ang2Ln {
        arc_pt: [f64; 2],
        xline1_start: [f64; 3],
        xline1_end: [f64; 3],
        xline2_start: [f64; 3],
        def_pt: [f64; 3],
    },
    Radius {
        def_pt: [f64; 3],
        first_arc_pt: [f64; 3],
        leader_len: f64,
    },
    Diameter {
        first_arc_pt: [f64; 3],
        def_pt: [f64; 3],
        leader_len: f64,
    },
    LargeRadial {
        def_pt: [f64; 3],
        chord_pt: [f64; 3],
        jog_angle: f64,
        ovr_center: [f64; 3],
        jog_pt: [f64; 3],
    },
    Arc {
        def_pt: [f64; 3],
        xline1_pt: [f64; 3],
        xline2_pt: [f64; 3],
        center_pt: [f64; 3],
        is_partial: bool,
        arc_start_param: f64,
        arc_end_param: f64,
        has_leader: bool,
        leader1_pt: [f64; 3],
        leader2_pt: [f64; 3],
    },
}

/// Complete parsed dimension entity payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DimensionData {
    pub(crate) common: DimCommon,
    pub(crate) variant: DimVariant,
}

/// One object-snap reference inside a `DIMASSOC` object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DimAssocRef {
    pub(crate) classname: String,
    pub(crate) osnap_type: u8,
    pub(crate) xrefs: Vec<u64>,
    pub(crate) osnap_dist: f64,
    pub(crate) osnap_pt: [f64; 3],
    pub(crate) has_lastpt_ref: bool,
}

/// Parsed `DIMASSOC` associativity object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DimAssocData {
    pub(crate) dimension_handle: u64,
    pub(crate) associativity: u32,
    pub(crate) trans_space: bool,
    pub(crate) rotated_type: u8,
    pub(crate) refs: Vec<DimAssocRef>,
}

/// Parses a `DIMSTYLE` (`0x45`) table record with all dimension variables.
pub(crate) fn parse_dimstyle(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let (name, _xr, _xres, _xdep) = read_common_table_flags(rec)?;
    let mut vars = DimStyleVars::default();
    let (dimpost, dimscale, dimasz, dimtxt, dimlfac, dimgap, dimtxsty) =
        if rec.version.is_at_least_r2000() {
            let dimpost = rec.read_string()?;
            vars.dimapost = Some(rec.read_string()?);
            let dimscale = rec.data.read_bd()?;
            let dimasz = rec.data.read_bd()?;
            let _dimexo = rec.data.read_bd()?;
            let _dimdli = rec.data.read_bd()?;
            let _dimexe = rec.data.read_bd()?;
            vars.dimrnd = Some(rec.data.read_bd()?);
            let _dimdle = rec.data.read_bd()?;
            vars.dimtp = Some(rec.data.read_bd()?);
            vars.dimtm = Some(rec.data.read_bd()?);
            if rec.version.is_at_least_r2007() {
                let _dimfxl = rec.data.read_bd()?;
                let _dimjogang = rec.data.read_bd()?;
                let _dimtfill = rec.data.read_bs()?;
                let _dimtfillclr: DwgColor = rec.read_cmc()?;
            }
            vars.dimtol = Some(rec.data.read_b()?);
            vars.dimlim = Some(rec.data.read_b()?);
            let _dimtih = rec.data.read_b()?;
            let _dimtoh = rec.data.read_b()?;
            let _dimse1 = rec.data.read_b()?;
            let _dimse2 = rec.data.read_b()?;
            let _dimtad = rec.data.read_bs()?;
            vars.dimzin = Some(rec.data.read_bs()?);
            vars.dimazin = Some(rec.data.read_bs()?);
            if rec.version.is_at_least_r2007() {
                let _dimarcsym = rec.data.read_bs()?;
            }
            let dimtxt = rec.data.read_bd()?;
            let _dimcen = rec.data.read_bd()?;
            let _dimtsz = rec.data.read_bd()?;
            let _dimaltf = rec.data.read_bd()?;
            let dimlfac = rec.data.read_bd()?;
            let _dimtvp = rec.data.read_bd()?;
            vars.dimtfac = Some(rec.data.read_bd()?);
            let dimgap = rec.data.read_bd()?;
            let _dimaltrnd = rec.data.read_bd()?;
            vars.dimalt = Some(rec.data.read_b()?);
            let _dimaltd = rec.data.read_bs()?;
            let _dimtofl = rec.data.read_b()?;
            let _dimsah = rec.data.read_b()?;
            let _dimtix = rec.data.read_b()?;
            let _dimsoxd = rec.data.read_b()?;
            let _clrd = rec.read_cmc()?;
            let _clre = rec.read_cmc()?;
            let _clrt = rec.read_cmc()?;
            vars.dimadec = Some(rec.data.read_bs()?);
            vars.dimdec = Some(rec.data.read_bs()?);
            vars.dimtdec = Some(rec.data.read_bs()?);
            let _dimaltu = rec.data.read_bs()?;
            let _dimalttd = rec.data.read_bs()?;
            vars.dimaunit = Some(rec.data.read_bs()?);
            let _dimfrac = rec.data.read_bs()?;
            vars.dimlunit = Some(rec.data.read_bs()?);
            let _dimdsep = rec.data.read_bs()?;
            let _dimtmove = rec.data.read_bs()?;
            let _dimjust = rec.data.read_bs()?;
            let _dimsd1 = rec.data.read_b()?;
            let _dimsd2 = rec.data.read_b()?;
            let _dimtolj = rec.data.read_bs()?;
            vars.dimtzin = Some(rec.data.read_bs()?);
            let _dimaltz = rec.data.read_bs()?;
            let _dimalttz = rec.data.read_bs()?;
            let _dimupt = rec.data.read_b()?;
            let _dimatfit = rec.data.read_bs()?;
            if rec.version.is_at_least_r2007() {
                let _dimfxlon = rec.data.read_b()?;
            }
            if rec.version.is_at_least_r2010() {
                let _dimtxtdirection = rec.data.read_b()?;
                let _dimaltmzf = rec.data.read_bd()?;
                let _dimaltmzs = rec.read_string()?;
                let _dimmzf = rec.data.read_bd()?;
                let _dimmzs = rec.read_string()?;
            }
            let _dimlwd = rec.data.read_bs()?;
            let _dimlwe = rec.data.read_bs()?;
            let _flag0 = rec.data.read_b()?;
            let _xref_dep = rec.read_handle()?;
            let dimtxsty = rec.read_handle()?;
            let _dimldrblk = rec.read_handle()?;
            let _dimblk = rec.read_handle()?;
            let _dimblk1 = rec.read_handle()?;
            let _dimblk2 = rec.read_handle()?;
            if rec.version.is_at_least_r2007() {
                let _dimltype = rec.read_handle()?;
                let _dimltex1 = rec.read_handle()?;
                let _dimltex2 = rec.read_handle()?;
            }
            (dimpost, dimscale, dimasz, dimtxt, dimlfac, dimgap, dimtxsty)
        } else {
            vars.dimtol = Some(rec.data.read_b()?);
            vars.dimlim = Some(rec.data.read_b()?);
            let _dimtih = rec.data.read_b()?;
            let _dimtoh = rec.data.read_b()?;
            let _dimse1 = rec.data.read_b()?;
            let _dimse2 = rec.data.read_b()?;
            vars.dimalt = Some(rec.data.read_b()?);
            let _dimtofl = rec.data.read_b()?;
            let _dimsah = rec.data.read_b()?;
            let _dimtix = rec.data.read_b()?;
            let _dimsoxd = rec.data.read_b()?;
            let _dimaltd = rec.data.read_rc()?;
            vars.dimzin = Some(u16::from(rec.data.read_rc()?));
            let _dimsd1 = rec.data.read_b()?;
            let _dimsd2 = rec.data.read_b()?;
            let _dimtolj = rec.data.read_rc()?;
            let _dimjust = rec.data.read_rc()?;
            let _dimfit = rec.data.read_rc()?;
            let _dimupt = rec.data.read_b()?;
            vars.dimtzin = Some(u16::from(rec.data.read_rc()?));
            let _dimaltz = rec.data.read_rc()?;
            let _dimalttz = rec.data.read_rc()?;
            let _dimtad = rec.data.read_rc()?;
            let _dimunit = rec.data.read_bs()?;
            vars.dimaunit = Some(rec.data.read_bs()?);
            vars.dimdec = Some(rec.data.read_bs()?);
            vars.dimtdec = Some(rec.data.read_bs()?);
            let _dimaltu = rec.data.read_bs()?;
            let _dimalttd = rec.data.read_bs()?;
            let dimscale = rec.data.read_bd()?;
            let dimasz = rec.data.read_bd()?;
            let _dimexo = rec.data.read_bd()?;
            let _dimdli = rec.data.read_bd()?;
            let _dimexe = rec.data.read_bd()?;
            vars.dimrnd = Some(rec.data.read_bd()?);
            let _dimdle = rec.data.read_bd()?;
            vars.dimtp = Some(rec.data.read_bd()?);
            vars.dimtm = Some(rec.data.read_bd()?);
            let dimtxt = rec.data.read_bd()?;
            let _dimcen = rec.data.read_bd()?;
            let _dimtsz = rec.data.read_bd()?;
            let _dimaltf = rec.data.read_bd()?;
            let dimlfac = rec.data.read_bd()?;
            let _dimtvp = rec.data.read_bd()?;
            vars.dimtfac = Some(rec.data.read_bd()?);
            let dimgap = rec.data.read_bd()?;
            let dimpost = rec.data.read_tv()?;
            vars.dimapost = Some(rec.data.read_tv()?);
            let _blk = rec.data.read_tv()?;
            let _blk1 = rec.data.read_tv()?;
            let _blk2 = rec.data.read_tv()?;
            let _clrd = rec.read_cmc()?;
            let _clre = rec.read_cmc()?;
            let _clrt = rec.read_cmc()?;
            let _flag0 = rec.data.read_b()?;
            let _xref_dep = rec.read_handle()?;
            let dimtxsty = rec.read_handle()?;
            (dimpost, dimscale, dimasz, dimtxt, dimlfac, dimgap, dimtxsty)
        };

    Ok(ObjectPayload::DimStyle(Box::new(DimStyleEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name,
        dimscale: Some(dimscale),
        dimasz: Some(dimasz),
        dimtxt: Some(dimtxt),
        dimlfac: Some(dimlfac),
        dimgap: Some(dimgap),
        dimpost: Some(dimpost),
        dimtxsty: Some(dimtxsty),
        extra: Some(Box::new(vars)),
    })))
}

fn read_dim_common(rec: &mut RecordStreams<'_>) -> Result<DimCommon, BitError> {
    let class_version = if rec.version.is_at_least_r2010() {
        Some(rec.data.read_rc()?)
    } else {
        None
    };
    let extrusion = rec.data.read_3bd()?;
    let text_midpt = rec.data.read_2rd()?;
    let elevation = rec.data.read_bd()?;
    let flag1 = rec.data.read_rc()?;
    let user_text = rec.read_string()?;
    let text_rotation = rec.data.read_bd()?;
    let horiz_dir = rec.data.read_bd()?;
    let ins_scale = rec.data.read_3bd()?;
    let ins_rotation = rec.data.read_bd()?;
    let (attachment, lspace_style, lspace_factor, act_measurement) =
        if rec.version.is_at_least_r2000() {
            (
                Some(rec.data.read_bs()?),
                Some(rec.data.read_bs()?),
                Some(rec.data.read_bd()?),
                Some(rec.data.read_bd()?),
            )
        } else {
            (None, None, None, None)
        };
    let (flip_arrow1, flip_arrow2) = if rec.version.is_at_least_r2007() {
        let _unk73 = rec.data.read_b()?;
        (rec.data.read_b()?, rec.data.read_b()?)
    } else {
        (false, false)
    };
    let clone_ins_pt = rec.data.read_2rd()?;
    Ok(DimCommon {
        class_version,
        extrusion,
        text_midpt,
        elevation,
        flag1,
        user_text,
        text_rotation,
        horiz_dir,
        ins_scale,
        ins_rotation,
        attachment,
        lspace_style,
        lspace_factor,
        act_measurement,
        flip_arrow1,
        flip_arrow2,
        clone_ins_pt,
        dimstyle_handle: 0,
        block_handle: 0,
    })
}

fn finish_dim(
    rec: &mut RecordStreams<'_>,
    mut common: DimCommon,
    variant: DimVariant,
) -> Result<ObjectPayload, BitError> {
    common.dimstyle_handle = rec.read_handle()?;
    common.block_handle = rec.read_handle()?;
    Ok(ObjectPayload::Slice(Box::new(DimensionData {
        common,
        variant,
    })))
}

pub(crate) fn parse_dimension_ordinate(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let def_pt = rec.data.read_3bd()?;
    let feature_pt = rec.data.read_3bd()?;
    let leader_endpt = rec.data.read_3bd()?;
    let flag2 = rec.data.read_rc()?;
    finish_dim(
        rec,
        common,
        DimVariant::Ordinate {
            def_pt,
            feature_pt,
            leader_endpt,
            flag2,
        },
    )
}

pub(crate) fn parse_dimension_linear(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let xline1_pt = rec.data.read_3bd()?;
    let xline2_pt = rec.data.read_3bd()?;
    let def_pt = rec.data.read_3bd()?;
    let oblique_angle = rec.data.read_bd()?;
    let dim_rotation = rec.data.read_bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Linear {
            xline1_pt,
            xline2_pt,
            def_pt,
            oblique_angle,
            dim_rotation,
        },
    )
}

pub(crate) fn parse_dimension_aligned(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let xline1_pt = rec.data.read_3bd()?;
    let xline2_pt = rec.data.read_3bd()?;
    let def_pt = rec.data.read_3bd()?;
    let oblique_angle = rec.data.read_bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Aligned {
            xline1_pt,
            xline2_pt,
            def_pt,
            oblique_angle,
        },
    )
}

pub(crate) fn parse_dimension_ang3pt(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let def_pt = rec.data.read_3bd()?;
    let xline1_pt = rec.data.read_3bd()?;
    let xline2_pt = rec.data.read_3bd()?;
    let center_pt = rec.data.read_3bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Ang3Pt {
            def_pt,
            xline1_pt,
            xline2_pt,
            center_pt,
        },
    )
}

pub(crate) fn parse_dimension_ang2ln(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let arc_pt = rec.data.read_2rd()?;
    let xline1_start = rec.data.read_3bd()?;
    let xline1_end = rec.data.read_3bd()?;
    let xline2_start = rec.data.read_3bd()?;
    let def_pt = rec.data.read_3bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Ang2Ln {
            arc_pt,
            xline1_start,
            xline1_end,
            xline2_start,
            def_pt,
        },
    )
}

pub(crate) fn parse_dimension_radius(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let def_pt = rec.data.read_3bd()?;
    let first_arc_pt = rec.data.read_3bd()?;
    let leader_len = rec.data.read_bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Radius {
            def_pt,
            first_arc_pt,
            leader_len,
        },
    )
}

pub(crate) fn parse_dimension_diameter(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let first_arc_pt = rec.data.read_3bd()?;
    let def_pt = rec.data.read_3bd()?;
    let leader_len = rec.data.read_bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Diameter {
            first_arc_pt,
            def_pt,
            leader_len,
        },
    )
}

pub(crate) fn parse_large_radial_dimension(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let def_pt = rec.data.read_3bd()?;
    let chord_pt = rec.data.read_3bd()?;
    let jog_angle = rec.data.read_bd()?;
    let ovr_center = rec.data.read_3bd()?;
    let jog_pt = rec.data.read_3bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::LargeRadial {
            def_pt,
            chord_pt,
            jog_angle,
            ovr_center,
            jog_pt,
        },
    )
}

pub(crate) fn parse_arc_dimension(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_dim_common(rec)?;
    let def_pt = rec.data.read_3bd()?;
    let xline1_pt = rec.data.read_3bd()?;
    let xline2_pt = rec.data.read_3bd()?;
    let center_pt = rec.data.read_3bd()?;
    let is_partial = rec.data.read_b()?;
    let arc_start_param = rec.data.read_bd()?;
    let arc_end_param = rec.data.read_bd()?;
    let has_leader = rec.data.read_b()?;
    let leader1_pt = rec.data.read_3bd()?;
    let leader2_pt = rec.data.read_3bd()?;
    finish_dim(
        rec,
        common,
        DimVariant::Arc {
            def_pt,
            xline1_pt,
            xline2_pt,
            center_pt,
            is_partial,
            arc_start_param,
            arc_end_param,
            has_leader,
            leader1_pt,
            leader2_pt,
        },
    )
}

/// Parses a `DIMASSOC` associativity object record.
pub(crate) fn parse_dimassoc(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let dimension_handle = rec.read_handle()?;
    let associativity = rec.data.read_bl()?;
    let trans_space = rec.data.read_b()?;
    let rotated_type = rec.data.read_rc()?;
    let target_bits = (associativity & 0x3F).count_ones();
    let mut refs = Vec::new();
    let mut consumed = 0_u32;
    for i in 0..MAX_DIMASSOC_REFS {
        let prev_last = i > 0 && refs.last().is_some_and(|r: &DimAssocRef| r.has_lastpt_ref);
        if !prev_last && consumed >= target_bits {
            break;
        }
        if !prev_last {
            consumed = consumed.checked_add(1).ok_or(BitError::LengthOverflow)?;
        }
        let classname = rec.read_string()?;
        let osnap_type = rec.data.read_rc()?;
        let n_xrefs = usize::from(rec.data.read_bs()?);
        if n_xrefs > MAX_DIMASSOC_HANDLES {
            return Err(BitError::InvalidLength);
        }
        let mut xrefs = Vec::with_capacity(n_xrefs.min(16));
        for _ in 0..n_xrefs {
            xrefs.push(rec.read_handle()?);
        }
        if n_xrefs > 0 {
            let _main_subent_type = rec.data.read_bs()?;
            let _main_gsmarker = rec.data.read_bl()?;
            let n_xp = usize::from(rec.data.read_bs()?);
            if n_xp > MAX_DIMASSOC_HANDLES {
                return Err(BitError::InvalidLength);
            }
            for _ in 0..n_xp {
                rec.read_string()?;
            }
        }
        let osnap_dist = rec.data.read_bd()?;
        let osnap_pt = rec.data.read_3bd()?;
        if matches!(osnap_type, 6 | 11) {
            let ni = cadmpeg_core::decode::index_from_u32(rec.data.read_bl()?);
            if ni > MAX_DIMASSOC_HANDLES {
                return Err(BitError::InvalidLength);
            }
            for _ in 0..ni {
                rec.read_handle()?;
            }
            if ni > 0 {
                let _int_subent_type = rec.data.read_bs()?;
                let _int_gsmarker = rec.data.read_bl()?;
                let nip = usize::from(rec.data.read_bs()?);
                if nip > MAX_DIMASSOC_HANDLES {
                    return Err(BitError::InvalidLength);
                }
                for _ in 0..nip {
                    rec.read_string()?;
                }
            }
        }
        let has_lastpt_ref = rec.data.read_b()?;
        refs.push(DimAssocRef {
            classname,
            osnap_type,
            xrefs,
            osnap_dist,
            osnap_pt,
            has_lastpt_ref,
        });
    }
    Ok(ObjectPayload::Slice(Box::new(DimAssocData {
        dimension_handle,
        associativity,
        trans_space,
        rotated_type,
        refs,
    })))
}

/// Effective dimension-style settings merged with `ACAD` `"DSTYLE"` overrides.
#[derive(Debug, Clone, Default)]
pub(crate) struct EffectiveDimStyle {
    pub(crate) name: Option<String>,
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimlfac: Option<f64>,
    pub(crate) dimpost: Option<String>,
    pub(crate) dimtxsty: Option<u64>,
    pub(crate) dimtol: Option<bool>,
    pub(crate) dimlim: Option<bool>,
    pub(crate) dimtp: Option<f64>,
    pub(crate) dimtm: Option<f64>,
    pub(crate) dimdec: Option<u16>,
    pub(crate) dimadec: Option<u16>,
    pub(crate) dimzin: Option<u16>,
    pub(crate) dimazin: Option<u16>,
    pub(crate) dimrnd: Option<f64>,
    pub(crate) override_count: usize,
}

fn effective_dimstyle(
    rec: &ObjectRecord,
    base: Option<&DimStyleEntry>,
    db: &DwgDatabase,
    app_names: &HashMap<u64, String>,
) -> EffectiveDimStyle {
    let mut eff = EffectiveDimStyle::default();
    if let Some(ds) = base {
        eff.name = Some(ds.name.clone());
        eff.dimscale = ds.dimscale;
        eff.dimtxt = ds.dimtxt;
        eff.dimlfac = ds.dimlfac;
        eff.dimpost.clone_from(&ds.dimpost);
        eff.dimtxsty = ds.dimtxsty;
        if let Some(v) = &ds.extra {
            eff.dimtol = v.dimtol;
            eff.dimlim = v.dimlim;
            eff.dimtp = v.dimtp;
            eff.dimtm = v.dimtm;
            eff.dimdec = v.dimdec;
            eff.dimadec = v.dimadec;
            eff.dimzin = v.dimzin;
            eff.dimazin = v.dimazin;
            eff.dimrnd = v.dimrnd;
        }
    }
    let Some(ver) = db.version else {
        return eff;
    };
    let eed = match &rec.common {
        CommonData::Entity(e) => &e.eed,
        CommonData::Object(o) => &o.eed,
    };
    for chunk in eed {
        let app_h = chunk.app_handle.resolve(rec.handle);
        if !app_names
            .get(&app_h)
            .is_some_and(|n| n.eq_ignore_ascii_case("ACAD"))
        {
            continue;
        }
        let items = eed_items(&chunk.bytes, ver, db.codepage);
        let mut idx: usize = 0;
        while let Some(item) = items.get(idx) {
            let is_dstyle = matches!(item, EedItem::String(s) if s.eq_ignore_ascii_case("DSTYLE"));
            let Some(next_idx) = idx.checked_add(1) else {
                break;
            };
            idx = next_idx;
            if !is_dstyle {
                continue;
            }
            if !matches!(items.get(idx), Some(EedItem::Control(0))) {
                continue;
            }
            let Some(body_idx) = idx.checked_add(1) else {
                break;
            };
            idx = body_idx;
            while let Some(val_idx) = idx.checked_add(1) {
                let (Some(cur), Some(val)) = (items.get(idx), items.get(val_idx)) else {
                    break;
                };
                if matches!(cur, EedItem::Control(1)) {
                    idx = val_idx;
                    break;
                }
                let EedItem::Int16(code) = *cur else {
                    idx = val_idx;
                    continue;
                };
                if let Some(next_count) = eff.override_count.checked_add(1) {
                    eff.override_count = next_count;
                }
                apply_dstyle_override(&mut eff, code, val);
                let Some(after_idx) = val_idx.checked_add(1) else {
                    idx = items.len();
                    break;
                };
                idx = after_idx;
            }
        }
    }
    eff
}

fn apply_dstyle_override(eff: &mut EffectiveDimStyle, code: i16, val: &EedItem) {
    let as_f64 = |v: &EedItem| match *v {
        EedItem::Real(r) => Some(r),
        _ => None,
    };
    let as_u16 = |v: &EedItem| match *v {
        EedItem::Int16(i) => u16::try_from(i).ok(),
        EedItem::Int32(i) => u16::try_from(i).ok(),
        _ => None,
    };
    let as_bool = |v: &EedItem| match *v {
        EedItem::Int16(i) => Some(i != 0),
        EedItem::Int32(i) => Some(i != 0),
        _ => None,
    };
    match code {
        3 => {
            if let EedItem::String(s) = val {
                eff.dimpost = Some(s.clone());
            }
        }
        40 => {
            eff.dimscale = as_f64(val).or(eff.dimscale);
        }
        45 => {
            eff.dimrnd = as_f64(val).or(eff.dimrnd);
        }
        47 => {
            eff.dimtp = as_f64(val).or(eff.dimtp);
        }
        48 => {
            eff.dimtm = as_f64(val).or(eff.dimtm);
        }
        71 => {
            eff.dimtol = as_bool(val).or(eff.dimtol);
        }
        72 => {
            eff.dimlim = as_bool(val).or(eff.dimlim);
        }
        78 => {
            eff.dimzin = as_u16(val).or(eff.dimzin);
        }
        79 => {
            eff.dimazin = as_u16(val).or(eff.dimazin);
        }
        140 => {
            eff.dimtxt = as_f64(val).or(eff.dimtxt);
        }
        144 => {
            eff.dimlfac = as_f64(val).or(eff.dimlfac);
        }
        179 => {
            eff.dimadec = as_u16(val).or(eff.dimadec);
        }
        271 => {
            eff.dimdec = as_u16(val).or(eff.dimdec);
        }
        340 => {
            if let EedItem::Handle(h) = val {
                eff.dimtxsty = Some(*h);
            }
        }
        _ => {}
    }
}

/// Projects a 3D WCS point into the 2D plane defined by `extrusion`.
fn wcs_to_ocs_2d(pt: [f64; 3], extrusion: [f64; 3]) -> [f64; 2] {
    let (ax, ay, _az) = arbitrary_axis_frame(extrusion);
    [
        pt[0] * ax[0] + pt[1] * ax[1] + pt[2] * ax[2],
        pt[0] * ay[0] + pt[1] * ay[1] + pt[2] * ay[2],
    ]
}

/// Computes the exact geometric measurement from a dimension's definition points
/// (length in drawing units, or angle in radians) in the dimension's OCS plane.
pub(crate) fn compute_measurement(variant: &DimVariant, extrusion: [f64; 3]) -> Option<f64> {
    let hypot2 = |dx: f64, dy: f64| libm::sqrt(dx * dx + dy * dy);
    let p2 = |p: [f64; 3]| wcs_to_ocs_2d(p, extrusion);
    match *variant {
        DimVariant::Ordinate {
            def_pt,
            feature_pt,
            flag2,
            ..
        } => {
            let d = p2(def_pt);
            let f = p2(feature_pt);
            let is_x = (flag2 & 0x01) != 0;
            Some(if is_x {
                (f[0] - d[0]).abs()
            } else {
                (f[1] - d[1]).abs()
            })
        }
        DimVariant::Linear {
            xline1_pt,
            xline2_pt,
            dim_rotation,
            ..
        } => {
            let p1 = p2(xline1_pt);
            let p2_pt = p2(xline2_pt);
            let dx = p2_pt[0] - p1[0];
            let dy = p2_pt[1] - p1[1];
            Some((dx * libm::cos(dim_rotation) + dy * libm::sin(dim_rotation)).abs())
        }
        DimVariant::Aligned {
            xline1_pt,
            xline2_pt,
            ..
        } => {
            let p1 = p2(xline1_pt);
            let p2_pt = p2(xline2_pt);
            Some(hypot2(p2_pt[0] - p1[0], p2_pt[1] - p1[1]))
        }
        DimVariant::Ang3Pt {
            def_pt,
            xline1_pt,
            xline2_pt,
            center_pt,
        } => {
            let c = p2(center_pt);
            let a = p2(xline1_pt);
            let b = p2(xline2_pt);
            let d = p2(def_pt);
            let v1 = [a[0] - c[0], a[1] - c[1]];
            let v2 = [b[0] - c[0], b[1] - c[1]];
            let vd = [d[0] - c[0], d[1] - c[1]];
            let n1 = hypot2(v1[0], v1[1]);
            let n2 = hypot2(v2[0], v2[1]);
            let nd = hypot2(vd[0], vd[1]);
            if n1 < MIN_VECTOR_NORM || n2 < MIN_VECTOR_NORM || !n1.is_finite() || !n2.is_finite() {
                return None;
            }
            if nd >= MIN_VECTOR_NORM && nd.is_finite() {
                let t1 = libm::atan2(v1[1], v1[0]);
                let t2 = libm::atan2(v2[1], v2[0]);
                let td = libm::atan2(vd[1], vd[0]);
                let span = f64::rem_euclid(t2 - t1, core::f64::consts::TAU);
                let dp = f64::rem_euclid(td - t1, core::f64::consts::TAU);
                if dp <= span + ANGLE_SWEEP_TOL {
                    Some(span)
                } else {
                    Some(core::f64::consts::TAU - span)
                }
            } else {
                angle_between_2d(v1, v2)
            }
        }
        DimVariant::Ang2Ln {
            arc_pt,
            xline1_start,
            xline1_end,
            xline2_start,
            def_pt,
        } => {
            let a1 = p2(xline1_start);
            let a2 = p2(xline1_end);
            let b1 = p2(xline2_start);
            let b2 = p2(def_pt);
            let d1 = [a2[0] - a1[0], a2[1] - a1[1]];
            let d2 = [b2[0] - b1[0], b2[1] - b1[1]];
            let center = line_intersect_2d(a1, d1, b1, d2)?;
            let ref_v = [arc_pt[0] - center[0], arc_pt[1] - center[1]];
            let s1 = if d1[0] * ref_v[0] + d1[1] * ref_v[1] >= 0.0 {
                d1
            } else {
                [-d1[0], -d1[1]]
            };
            let s2 = if d2[0] * ref_v[0] + d2[1] * ref_v[1] >= 0.0 {
                d2
            } else {
                [-d2[0], -d2[1]]
            };
            angle_between_2d(s1, s2)
        }
        DimVariant::Radius {
            def_pt,
            first_arc_pt,
            ..
        } => {
            let d = p2(def_pt);
            let f = p2(first_arc_pt);
            Some(hypot2(f[0] - d[0], f[1] - d[1]))
        }
        DimVariant::Diameter {
            first_arc_pt,
            def_pt,
            ..
        } => {
            let d = p2(def_pt);
            let f = p2(first_arc_pt);
            Some(hypot2(f[0] - d[0], f[1] - d[1]))
        }
        DimVariant::LargeRadial {
            def_pt, chord_pt, ..
        } => {
            let d = p2(def_pt);
            let c = p2(chord_pt);
            Some(hypot2(c[0] - d[0], c[1] - d[1]))
        }
        DimVariant::Arc {
            xline1_pt,
            xline2_pt,
            center_pt,
            arc_start_param,
            arc_end_param,
            ..
        } => {
            let c = p2(center_pt);
            let a = p2(xline1_pt);
            let b = p2(xline2_pt);
            let r = hypot2(a[0] - c[0], a[1] - c[1]);
            let raw_sweep = arc_end_param - arc_start_param;
            if raw_sweep.is_finite() && raw_sweep.abs() > MIN_VECTOR_NORM {
                let mut sweep = raw_sweep % core::f64::consts::TAU;
                if sweep < 0.0 {
                    sweep += core::f64::consts::TAU;
                }
                Some(r * sweep)
            } else {
                Some(r * angle_between_2d([a[0] - c[0], a[1] - c[1]], [b[0] - c[0], b[1] - c[1]])?)
            }
        }
    }
}

fn angle_between_2d(v1: [f64; 2], v2: [f64; 2]) -> Option<f64> {
    let n1 = libm::sqrt(v1[0] * v1[0] + v1[1] * v1[1]);
    let n2 = libm::sqrt(v2[0] * v2[0] + v2[1] * v2[1]);
    if n1 < MIN_VECTOR_NORM || n2 < MIN_VECTOR_NORM || !n1.is_finite() || !n2.is_finite() {
        return None;
    }
    let dot = (v1[0] * v2[0] + v1[1] * v2[1]) / (n1 * n2);
    Some(libm::acos(dot.clamp(-1.0, 1.0)))
}

fn line_intersect_2d(p1: [f64; 2], d1: [f64; 2], p2: [f64; 2], d2: [f64; 2]) -> Option<[f64; 2]> {
    let denom = d1[0] * d2[1] - d1[1] * d2[0];
    if denom.abs() < MIN_CROSS_DENOM || !denom.is_finite() {
        return None;
    }
    let dx = p2[0] - p1[0];
    let dy = p2[1] - p1[1];
    let t = (dx * d2[1] - dy * d2[0]) / denom;
    Some([p1[0] + t * d1[0], p1[1] + t * d1[1]])
}

fn split_affixes(template: &str) -> (Option<String>, Option<String>) {
    let Some((pre, post)) = template.split_once("<>") else {
        return (None, None);
    };
    let prefix = (!pre.is_empty()).then(|| pre.to_owned());
    let suffix = (!post.is_empty()).then(|| post.to_owned());
    (prefix, suffix)
}

fn dim_kind_and_quantity(variant: &DimVariant) -> (PmiDimensionKind, PmiQuantity, &'static str) {
    match variant {
        DimVariant::Ordinate { .. } => {
            (PmiDimensionKind::Ordinate, PmiQuantity::Length, "ORDINATE")
        }
        DimVariant::Linear { .. } => (PmiDimensionKind::Linear, PmiQuantity::Length, "LINEAR"),
        DimVariant::Aligned { .. } => (PmiDimensionKind::Linear, PmiQuantity::Length, "ALIGNED"),
        DimVariant::Ang3Pt { .. } => (PmiDimensionKind::Angular, PmiQuantity::Angle, "ANG3PT"),
        DimVariant::Ang2Ln { .. } => (PmiDimensionKind::Angular, PmiQuantity::Angle, "ANG2LN"),
        DimVariant::Radius { .. } => (PmiDimensionKind::Radius, PmiQuantity::Length, "RADIUS"),
        DimVariant::Diameter { .. } => {
            (PmiDimensionKind::Diameter, PmiQuantity::Length, "DIAMETER")
        }
        DimVariant::LargeRadial { .. } => (
            PmiDimensionKind::Radius,
            PmiQuantity::Length,
            "LARGE_RADIAL",
        ),
        DimVariant::Arc { .. } => (
            PmiDimensionKind::CurveLength { path: Vec::new() },
            PmiQuantity::Length,
            "ARC",
        ),
    }
}

/// Emits a paired semantic `Dimension` + `Presentation` for one DWG dimension.
pub(crate) fn emit_dimension(
    rec: &ObjectRecord,
    data: &DimensionData,
    nctx: &NotesContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    losses: &mut Vec<LossNote>,
) {
    let ds_base = nctx.dimstyles.get(&data.common.dimstyle_handle).copied();
    let eff = effective_dimstyle(rec, ds_base, nctx.db, &nctx.app_names);
    let (kind, quantity, label) = dim_kind_and_quantity(&data.variant);
    let is_angle = matches!(quantity, PmiQuantity::Angle);
    let lfac = if is_angle {
        1.0
    } else {
        eff.dimlfac
            .filter(|v| v.is_finite() && *v != 0.0)
            .unwrap_or(1.0)
    };
    let computed_raw =
        compute_measurement(&data.variant, data.common.extrusion).map(|v| v * lfac.abs());
    // AutoCAD stores negative values (typically -1.0) as an unset sentinel.
    let stored_raw = data
        .common
        .act_measurement
        .filter(|v| v.is_finite() && *v >= 0.0);
    if let (Some(comp), Some(stored)) = (computed_raw, stored_raw) {
        let tol = MEASURE_TOL_ABS.max(stored.abs() * MEASURE_TOL_REL);
        if (comp - stored).abs() > tol {
            losses.push(DwgLossCode::DimensionMeasurementMismatch.note(format!(
                "dimension 0x{:x} ({label}) stored measurement {stored} differs from definition-point value {comp}",
                rec.handle
            )));
        }
    }
    let val_raw = computed_raw.or(stored_raw);
    let unit_scale = if is_angle { 1.0 } else { nctx.scale };
    let nominal = val_raw.and_then(|v| PmiValue::new(v * unit_scale, quantity));

    // Build tolerance from DIMTOL / DIMLIM (note AutoCAD stores DIMTM negated).
    let stated_tol = match (eff.dimtol, eff.dimlim, eff.dimtp, eff.dimtm) {
        (Some(true), _, Some(tp), Some(tm)) if tp.is_finite() && tm.is_finite() => {
            let lower = PmiValue::new(-tm * unit_scale, quantity);
            let upper = PmiValue::new(tp * unit_scale, quantity);
            match (lower, upper) {
                (Some(l), Some(u)) => Some(StatedTolerance::Deviations { lower: l, upper: u }),
                _ => None,
            }
        }
        (_, Some(true), Some(tp), Some(tm)) if tp.is_finite() && tm.is_finite() => nominal
            .and_then(|nom| {
                let lo = PmiValue::new(nom.value.get() - tm * unit_scale, quantity)?;
                let hi = PmiValue::new(nom.value.get() + tp * unit_scale, quantity)?;
                (lo.value.get() <= hi.value.get()).then_some(StatedTolerance::Limits {
                    lower: lo,
                    upper: hi,
                })
            }),
        _ => None,
    };

    let mut dim = match PmiDimension::admit(kind.clone(), nominal, stated_tol) {
        Ok(d) => d,
        Err(_) => {
            let mut fallback = PmiDimension::new(kind);
            fallback.nominal = nominal.map(Dimension::Literal);
            fallback
        }
    };
    dim.measured = Some(MeasuredIn::Model);
    if let DimVariant::Linear { dim_rotation, .. } = data.variant {
        dim.along = NonzeroVector::new([libm::cos(dim_rotation), libm::sin(dim_rotation), 0.0])
            .map(MeasuredAlong::Direction);
    } else if let DimVariant::Ordinate { flag2, .. } = data.variant {
        let dir = if (flag2 & 0x01) != 0 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        dim.along = NonzeroVector::new(dir).map(MeasuredAlong::Direction);
    }

    // Resolve associated targets from DIMASSOC objects.
    let mut targets = Vec::new();
    if let Some(assocs) = nctx.dimassocs.get(&rec.handle) {
        for assoc in assocs {
            for aref in &assoc.refs {
                for &xh in &aref.xrefs {
                    if xh == 0 {
                        continue;
                    }
                    let body_id = ids::body_id(ObjectKey::Handle(xh));
                    let target = if nctx.existing_bodies.contains(&body_id) {
                        PmiTarget::Body { body: body_id }
                    } else if let Some(non_blank) =
                        cadmpeg_core::text::NonBlankString::new(format!("handle:0x{xh:x}"))
                    {
                        PmiTarget::unresolved(cadmpeg_core::codec_id!("dwg"), non_blank)
                    } else {
                        continue;
                    };
                    targets.push(InstanceTarget::new(target));
                }
            }
        }
    }

    if targets.is_empty() {
        targets = super::owner_targets(rec, nctx);
    }

    let dim_id = ids::pmi_id("dim", rec.key);
    let pres_id = ids::pmi_id("dim-pres", rec.key);

    let mut dim_ann = PmiAnnotation::new(dim_id.clone(), targets, PmiDefinition::Dimension(dim));
    dim_ann.name = Some(format!("DIM_{label}"));
    if data.common.block_handle != 0 {
        insert_opt(
            &mut dim_ann.source_settings,
            "dwg:display_block_handle",
            NativeOption::text(format!("0x{:x}", data.common.block_handle)),
        );
    }
    if let Some(name) = &eff.name {
        insert_opt(
            &mut dim_ann.source_settings,
            "dwg:dimstyle",
            NativeOption::text(name.clone()),
        );
    }
    if eff.override_count > 0 {
        insert_opt(
            &mut dim_ann.source_settings,
            "dwg:dstyle_override_count",
            NativeOption::unsigned(u64::try_from(eff.override_count).unwrap_or(0)),
        );
    }
    if lfac != 1.0 {
        if let Some(v) = FiniteReal::new(lfac) {
            insert_opt(
                &mut dim_ann.source_settings,
                "dwg:dimlfac",
                NativeOption::Real(Dimension::Literal(v)),
            );
        }
    }
    if let Some(raw_m) = stored_raw.and_then(FiniteReal::new) {
        insert_opt(
            &mut dim_ann.native_options,
            "dwg:act_measurement",
            NativeOption::Real(Dimension::Literal(raw_m)),
        );
    }
    if !data.common.user_text.is_empty() {
        insert_opt(
            &mut dim_ann.native_options,
            "dwg:user_text",
            NativeOption::text(data.common.user_text.clone()),
        );
    }
    if let Some(dimtp) = eff
        .dimtp
        .filter(|_| eff.dimtol == Some(true) || eff.dimlim == Some(true))
    {
        if let Some(v) = FiniteReal::new(dimtp * unit_scale) {
            insert_opt(
                &mut dim_ann.source_settings,
                "dwg:dimtp",
                NativeOption::Real(Dimension::Literal(v)),
            );
        }
    }
    if let Some(dimtm) = eff
        .dimtm
        .filter(|_| eff.dimtol == Some(true) || eff.dimlim == Some(true))
    {
        if let Some(v) = FiniteReal::new(dimtm * unit_scale) {
            insert_opt(
                &mut dim_ann.source_settings,
                "dwg:dimtm",
                NativeOption::Real(Dimension::Literal(v)),
            );
        }
    }

    // Build presentation text & number format (match sibling codec convention:
    // keep `<>` templates in `dwg:user_text` with prefix/suffix in NumberFormat
    // and `Presentation::text = None`).
    let cleaned_user = clean_text(&data.common.user_text, nctx.db.codepage);
    let trimmed_user = cleaned_user.plain.trim();
    let (pres_text, (prefix, suffix)) = if trimmed_user.is_empty() || trimmed_user == "<>" {
        let affixes = eff.dimpost.as_deref().map_or((None, None), |p| {
            split_affixes(&clean_text(p, nctx.db.codepage).plain)
        });
        (None, affixes)
    } else if trimmed_user.contains("<>") {
        (None, split_affixes(trimmed_user))
    } else {
        (Some(cleaned_user.plain), (None, None))
    };

    let decimals = if is_angle { eff.dimadec } else { eff.dimdec }
        .and_then(|d| u8::try_from(d).ok())
        .filter(|&d| d <= 8);
    let zin = if is_angle { eff.dimazin } else { eff.dimzin };
    let trim_zeros = zin.map(|z| (z & 8) != 0);
    let round_to = eff
        .dimrnd
        .filter(|v| v.is_finite() && *v > 0.0)
        .and_then(|v| FiniteReal::new(v * unit_scale));
    let number_format = (prefix.is_some()
        || suffix.is_some()
        || decimals.is_some()
        || trim_zeros.is_some()
        || round_to.is_some())
    .then_some(NumberFormat {
        prefix,
        suffix,
        decimals,
        trim_zeros,
        round_to,
        ..NumberFormat::new()
    });

    let (anchors, line_at, line_directions) =
        build_display_geometry(&data.variant, data.common.extrusion, nctx.scale);
    let display = DimensionDisplay {
        number_format,
        // Negative DIMLFAC encodes paper-space scaling rather than a negated value.
        negated: None,
        line_directions,
        anchors,
        line_at,
        ..DimensionDisplay::new()
    };

    let origin_ocs = [0.0, 0.0, data.common.elevation];
    let frame = plane_transform_from_ocs(origin_ocs, data.common.extrusion, nctx.scale);
    let placement = frame.map(|plane| Placement::Plane {
        plane,
        at: FiniteVector::new([
            data.common.text_midpt[0] * nctx.scale,
            data.common.text_midpt[1] * nctx.scale,
        ]),
        rotation: Angle::new(data.common.text_rotation),
    });

    let mut pres = Presentation::new(pres_text, placement, vec![dim_id.clone()]);
    pres.form = Some(PresentationForm::Dimension(display));
    let style_h = eff.dimtxsty.unwrap_or(0);
    let style = nctx.styles.get(&style_h).copied();
    let ttf = nctx.style_ttf.get(&style_h);
    let dim_text_h = eff.dimtxt.unwrap_or(0.0) * eff.dimscale.filter(|s| *s > 0.0).unwrap_or(1.0);
    let fallback_h = PositiveLength::new(dim_text_h * nctx.scale).map_or(0.0, PositiveLength::get);
    pres.text_style =
        resolve_text_style(fallback_h, cleaned_user.font_family.as_deref(), style, ttf);

    let mut pres_ann = PmiAnnotation::new(
        pres_id.clone(),
        super::owner_targets(rec, nctx),
        PmiDefinition::Presentation(pres),
    );
    pres_ann.name = Some(format!("DIM_{label}"));
    if !data.common.user_text.is_empty() {
        insert_opt(
            &mut pres_ann.native_options,
            "dwg:user_text",
            NativeOption::text(data.common.user_text.clone()),
        );
    }

    attach_to_layer(rec, &dim_id, nctx, ir);
    attach_to_layer(rec, &pres_id, nctx, ir);
    ir.model.pmi.push(dim_ann);
    ir.model.pmi.push(pres_ann);
}

fn build_display_geometry(
    variant: &DimVariant,
    extrusion: [f64; 3],
    scale: f64,
) -> (
    Vec<FiniteVector<2>>,
    Option<FiniteVector<2>>,
    Option<LineDirections>,
) {
    let pt2 = |p: [f64; 3]| {
        let o = wcs_to_ocs_2d(p, extrusion);
        FiniteVector::new([o[0] * scale, o[1] * scale])
    };
    match *variant {
        DimVariant::Linear {
            xline1_pt,
            xline2_pt,
            def_pt,
            oblique_angle,
            dim_rotation,
        } => {
            let mut anchors = Vec::new();
            if let Some(a) = pt2(xline1_pt) {
                anchors.push(a);
            }
            if let Some(a) = pt2(xline2_pt) {
                anchors.push(a);
            }
            let dirs = match (
                Angle::new(dim_rotation),
                Angle::new(dim_rotation + core::f64::consts::FRAC_PI_2 + oblique_angle),
            ) {
                (Some(dimension_line), Some(extension_lines)) => Some(LineDirections {
                    dimension_line,
                    extension_lines,
                }),
                _ => None,
            };
            (anchors, pt2(def_pt), dirs)
        }
        DimVariant::Aligned {
            xline1_pt,
            xline2_pt,
            def_pt,
            ..
        } => {
            let mut anchors = Vec::new();
            if let Some(a) = pt2(xline1_pt) {
                anchors.push(a);
            }
            if let Some(a) = pt2(xline2_pt) {
                anchors.push(a);
            }
            (anchors, pt2(def_pt), None)
        }
        DimVariant::Ordinate {
            def_pt,
            feature_pt,
            leader_endpt,
            ..
        } => {
            let mut anchors = Vec::new();
            if let Some(a) = pt2(def_pt) {
                anchors.push(a);
            }
            if let Some(a) = pt2(feature_pt) {
                anchors.push(a);
            }
            (anchors, pt2(leader_endpt), None)
        }
        DimVariant::Ang3Pt {
            def_pt,
            xline1_pt,
            xline2_pt,
            ..
        }
        | DimVariant::Arc {
            def_pt,
            xline1_pt,
            xline2_pt,
            ..
        } => {
            let mut anchors = Vec::new();
            if let Some(a) = pt2(xline1_pt) {
                anchors.push(a);
            }
            if let Some(a) = pt2(xline2_pt) {
                anchors.push(a);
            }
            (anchors, pt2(def_pt), None)
        }
        DimVariant::Ang2Ln {
            arc_pt,
            xline1_start,
            xline2_start,
            ..
        } => {
            let mut anchors = Vec::new();
            if let Some(a) = pt2(xline1_start) {
                anchors.push(a);
            }
            if let Some(a) = pt2(xline2_start) {
                anchors.push(a);
            }
            (
                anchors,
                FiniteVector::new([arc_pt[0] * scale, arc_pt[1] * scale]),
                None,
            )
        }
        DimVariant::Radius {
            def_pt,
            first_arc_pt,
            ..
        }
        | DimVariant::Diameter {
            def_pt,
            first_arc_pt,
            ..
        } => (pt2(def_pt).into_iter().collect(), pt2(first_arc_pt), None),
        DimVariant::LargeRadial {
            def_pt, chord_pt, ..
        } => (pt2(def_pt).into_iter().collect(), pt2(chord_pt), None),
    }
}
