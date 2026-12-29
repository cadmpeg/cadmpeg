// SPDX-License-Identifier: Apache-2.0
//! Bit-stream parsers for DWG curve, polyline, helix, multiline, and wipeout entities.

use crate::bits::{BitError, BitReader};
use crate::model::ObjectPayload;
use crate::record::RecordStreams;

use super::{
    ArcEntity, CircleEntity, EllipseEntity, HelixEntity, LineEntity, LwPolylineEntity, MlineEntity,
    MlineLineParams, MlineVertex, OwnedVertices, PointEntity, Polyline2dEntity, Polyline3dEntity,
    RayEntity, SplineData, SplineEntity, Vertex2dEntity, Vertex3dEntity, WipeoutEntity,
    XlineEntity,
};

/// Maximum vertices admitted in a single polyline, spline, or wipeout entity.
// resource-cap: MAX_CURVE_POINTS = 2
const MAX_CURVE_POINTS: usize = 1_048_576;

/// Maximum knots admitted in a single spline entity.
// resource-cap: MAX_SPLINE_KNOTS = 2
const MAX_SPLINE_KNOTS: usize = 1_048_576;

/// Maximum owned handles admitted on a single polyline header.
// resource-cap: MAX_POLYLINE_OWNED = 2
const MAX_POLYLINE_OWNED: usize = 1_048_576;

/// Maximum parameter count admitted on one multiline segment parameter array.
// resource-cap: MAX_MLINE_PARAMS = 2
const MAX_MLINE_PARAMS: usize = 8_192;

fn read_2dd(r: &mut BitReader<'_>, default: [f64; 2]) -> Result<[f64; 2], BitError> {
    Ok([r.read_dd(default[0])?, r.read_dd(default[1])?])
}

pub(crate) fn read_3dd(r: &mut BitReader<'_>, default: [f64; 3]) -> Result<[f64; 3], BitError> {
    Ok([
        r.read_dd(default[0])?,
        r.read_dd(default[1])?,
        r.read_dd(default[2])?,
    ])
}

pub(crate) fn check_count_bits(
    count_u32: u32,
    max_cap: usize,
    min_bits_each: usize,
    rem_bits: usize,
) -> Result<usize, BitError> {
    let count = cadmpeg_core::decode::index_from_u32(count_u32);
    if count > max_cap {
        return Err(BitError::InvalidLength);
    }
    if min_bits_each > 0
        && count
            .checked_mul(min_bits_each)
            .is_none_or(|bits| bits > rem_bits)
    {
        return Err(BitError::Eof);
    }
    Ok(count)
}

pub(crate) fn read_owned_vertices(rec: &mut RecordStreams<'_>) -> Result<OwnedVertices, BitError> {
    if rec.version.is_at_least_r2004() {
        let num_owned = check_count_bits(
            rec.data.read_bl()?,
            MAX_POLYLINE_OWNED,
            8,
            rec.handles.remaining(),
        )?;
        let mut handles = Vec::with_capacity(num_owned.min(64));
        for _ in 0..num_owned {
            handles.push(rec.read_handle()?);
        }
        let seqend = rec.read_handle()?;
        Ok(OwnedVertices::List { handles, seqend })
    } else {
        let first = rec.read_handle()?;
        let last = rec.read_handle()?;
        let seqend = rec.read_handle()?;
        Ok(OwnedVertices::Chain {
            first,
            last,
            seqend,
        })
    }
}

pub(crate) fn parse_line(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let (start, end) = if rec.version.is_at_least_r2000() {
        let z_is_zero = rec.data.read_b()?;
        let sx = rec.data.read_rd()?;
        let ex = rec.data.read_dd(sx)?;
        let sy = rec.data.read_rd()?;
        let ey = rec.data.read_dd(sy)?;
        let (sz, ez) = if z_is_zero {
            (0.0, 0.0)
        } else {
            let z0 = rec.data.read_rd()?;
            (z0, rec.data.read_dd(z0)?)
        };
        ([sx, sy, sz], [ex, ey, ez])
    } else {
        (rec.data.read_3bd()?, rec.data.read_3bd()?)
    };
    let thickness = rec.data.read_bt()?;
    let extrusion = rec.data.read_be()?;
    Ok(ObjectPayload::Slice(Box::new(LineEntity {
        start,
        end,
        thickness,
        extrusion,
    })))
}

pub(crate) fn parse_point(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let position = rec.data.read_3bd()?;
    let thickness = rec.data.read_bt()?;
    let extrusion = rec.data.read_be()?;
    let x_angle = rec.data.read_bd()?;
    Ok(ObjectPayload::Slice(Box::new(PointEntity {
        position,
        thickness,
        extrusion,
        x_angle,
    })))
}

pub(crate) fn parse_ray(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let origin = rec.data.read_3bd()?;
    let direction = rec.data.read_3bd()?;
    Ok(ObjectPayload::Slice(Box::new(RayEntity {
        origin,
        direction,
    })))
}

pub(crate) fn parse_xline(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let origin = rec.data.read_3bd()?;
    let direction = rec.data.read_3bd()?;
    Ok(ObjectPayload::Slice(Box::new(XlineEntity {
        origin,
        direction,
    })))
}

pub(crate) fn parse_circle(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let center_ocs = rec.data.read_3bd()?;
    let radius = rec.data.read_bd()?;
    let thickness = rec.data.read_bt()?;
    let extrusion = rec.data.read_be()?;
    Ok(ObjectPayload::Slice(Box::new(CircleEntity {
        center_ocs,
        radius,
        thickness,
        extrusion,
    })))
}

pub(crate) fn parse_arc(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let center_ocs = rec.data.read_3bd()?;
    let radius = rec.data.read_bd()?;
    let thickness = rec.data.read_bt()?;
    let extrusion = rec.data.read_be()?;
    let start_angle = rec.data.read_bd()?;
    let end_angle = rec.data.read_bd()?;
    Ok(ObjectPayload::Slice(Box::new(ArcEntity {
        center_ocs,
        radius,
        thickness,
        extrusion,
        start_angle,
        end_angle,
    })))
}

pub(crate) fn parse_ellipse(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let center = rec.data.read_3bd()?;
    let major_axis = rec.data.read_3bd()?;
    let extrusion = rec.data.read_3bd()?;
    let axis_ratio = rec.data.read_bd()?;
    let start_param = rec.data.read_bd()?;
    let end_param = rec.data.read_bd()?;
    Ok(ObjectPayload::Slice(Box::new(EllipseEntity {
        center,
        major_axis,
        extrusion,
        axis_ratio,
        start_param,
        end_param,
    })))
}

pub(crate) fn parse_spline_data(rec: &mut RecordStreams<'_>) -> Result<SplineData, BitError> {
    let mut scenario = rec.data.read_bl()?;
    let mut spline_flags = 0_u32;
    let mut knot_param = 0_u32;
    if rec.version.is_at_least_r2013() {
        spline_flags = rec.data.read_bl()?;
        knot_param = rec.data.read_bl()?;
        if (spline_flags & 1) != 0 {
            scenario = 2;
        }
        if knot_param == 15 {
            scenario = 1;
        }
    }
    let degree = rec.data.read_bl()?;
    if (scenario & 1) != 0 {
        let rational = rec.data.read_b()?;
        let closed = rec.data.read_b()?;
        let periodic = rec.data.read_b()?;
        let knot_tol = rec.data.read_bd()?;
        let ctrl_tol = rec.data.read_bd()?;
        let num_knots = check_count_bits(
            rec.data.read_bl()?,
            MAX_SPLINE_KNOTS,
            2,
            rec.data.remaining(),
        )?;
        let num_ctrl = check_count_bits(
            rec.data.read_bl()?,
            MAX_CURVE_POINTS,
            6,
            rec.data.remaining(),
        )?;
        let weighted = rec.data.read_b()?;
        let mut knots = Vec::with_capacity(num_knots.min(64));
        for _ in 0..num_knots {
            knots.push(rec.data.read_bd()?);
        }
        let mut ctrl_pts = Vec::with_capacity(num_ctrl.min(64));
        let mut weights = weighted.then(|| Vec::with_capacity(num_ctrl.min(64)));
        for _ in 0..num_ctrl {
            ctrl_pts.push(rec.data.read_3bd()?);
            if let Some(ref mut ws) = weights {
                ws.push(rec.data.read_bd()?);
            }
        }
        Ok(SplineData::Control {
            degree,
            rational,
            closed,
            periodic,
            knot_tol,
            ctrl_tol,
            knots,
            ctrl_pts,
            weights,
        })
    } else {
        let fit_tol = rec.data.read_bd()?;
        let beg_tangent = rec.data.read_3bd()?;
        let end_tangent = rec.data.read_3bd()?;
        let num_fit = check_count_bits(
            rec.data.read_bl()?,
            MAX_CURVE_POINTS,
            6,
            rec.data.remaining(),
        )?;
        let mut fit_pts = Vec::with_capacity(num_fit.min(64));
        for _ in 0..num_fit {
            fit_pts.push(rec.data.read_3bd()?);
        }
        Ok(SplineData::Fit {
            degree,
            knot_param,
            spline_flags,
            fit_tol,
            beg_tangent,
            end_tangent,
            fit_pts,
        })
    }
}

pub(crate) fn parse_spline(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let data = parse_spline_data(rec)?;
    Ok(ObjectPayload::Slice(Box::new(SplineEntity { data })))
}

pub(crate) fn parse_helix(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let spline = parse_spline_data(rec)?;
    let major_version = rec.data.read_bl()?;
    let maint_version = rec.data.read_bl()?;
    let axis_base_pt = rec.data.read_3bd()?;
    let start_pt = rec.data.read_3bd()?;
    let axis_vector = rec.data.read_3bd()?;
    let top_radius = rec.data.read_bd()?;
    let turns = rec.data.read_bd()?;
    let turn_height = rec.data.read_bd()?;
    let handedness = rec.data.read_b()?;
    let constraint_type = rec.data.read_rc()?;
    Ok(ObjectPayload::Slice(Box::new(HelixEntity {
        spline,
        major_version,
        maint_version,
        axis_base_pt,
        start_pt,
        axis_vector,
        top_radius,
        turns,
        turn_height,
        handedness,
        constraint_type,
    })))
}

pub(crate) fn parse_lwpolyline(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_bs()?;
    let const_width = if (flags & 4) != 0 {
        rec.data.read_bd()?
    } else {
        0.0
    };
    let elevation = if (flags & 8) != 0 {
        rec.data.read_bd()?
    } else {
        0.0
    };
    let thickness = if (flags & 2) != 0 {
        rec.data.read_bd()?
    } else {
        0.0
    };
    let extrusion = if (flags & 1) != 0 {
        rec.data.read_3bd()?
    } else {
        [0.0, 0.0, 1.0]
    };
    let num_points = check_count_bits(
        rec.data.read_bl()?,
        MAX_CURVE_POINTS,
        4,
        rec.data.remaining(),
    )?;
    let num_bulges = if (flags & 16) != 0 {
        check_count_bits(
            rec.data.read_bl()?,
            MAX_CURVE_POINTS,
            2,
            rec.data.remaining(),
        )?
    } else {
        0
    };
    let num_vertex_ids = if rec.version.is_at_least_r2010() && (flags & 1024) != 0 {
        check_count_bits(
            rec.data.read_bl()?,
            MAX_CURVE_POINTS,
            2,
            rec.data.remaining(),
        )?
    } else {
        0
    };
    let num_widths = if (flags & 32) != 0 {
        check_count_bits(
            rec.data.read_bl()?,
            MAX_CURVE_POINTS,
            4,
            rec.data.remaining(),
        )?
    } else {
        0
    };
    let mut points = Vec::with_capacity(num_points.min(256));
    if rec.version.is_at_least_r2000() {
        if num_points > 0 {
            let mut cur = rec.data.read_2rd()?;
            points.push(cur);
            for _ in 1..num_points {
                cur = read_2dd(&mut rec.data, cur)?;
                points.push(cur);
            }
        }
    } else {
        for _ in 0..num_points {
            points.push(rec.data.read_2rd()?);
        }
    }
    let mut bulges = Vec::with_capacity(num_bulges.min(64));
    for _ in 0..num_bulges {
        bulges.push(rec.data.read_bd()?);
    }
    let mut vertex_ids = Vec::with_capacity(num_vertex_ids.min(64));
    for _ in 0..num_vertex_ids {
        vertex_ids.push(rec.data.read_bl()?);
    }
    let mut widths = Vec::with_capacity(num_widths.min(64));
    for _ in 0..num_widths {
        widths.push([rec.data.read_bd()?, rec.data.read_bd()?]);
    }
    Ok(ObjectPayload::Slice(Box::new(LwPolylineEntity {
        flags,
        const_width,
        elevation,
        thickness,
        extrusion,
        points,
        bulges,
        vertex_ids,
        widths,
    })))
}

pub(crate) fn parse_polyline_2d(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_bs()?;
    let curve_type = rec.data.read_bs()?;
    let start_width = rec.data.read_bd()?;
    let end_width = rec.data.read_bd()?;
    let thickness = rec.data.read_bt()?;
    let elevation = rec.data.read_bd()?;
    let extrusion = rec.data.read_be()?;
    let vertices = read_owned_vertices(rec)?;
    Ok(ObjectPayload::Slice(Box::new(Polyline2dEntity {
        flags,
        curve_type,
        start_width,
        end_width,
        thickness,
        elevation,
        extrusion,
        vertices,
    })))
}

pub(crate) fn parse_vertex_2d(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_rc()?;
    let point_ocs = rec.data.read_3bd()?;
    let raw_start = rec.data.read_bd()?;
    let (start_width, end_width) = if raw_start < 0.0 {
        let w = -raw_start;
        (w, w)
    } else {
        (raw_start, rec.data.read_bd()?)
    };
    let bulge = rec.data.read_bd()?;
    let id = if rec.version.is_at_least_r2010() {
        rec.data.read_bl()?
    } else {
        0
    };
    let tangent_dir = rec.data.read_bd()?;
    Ok(ObjectPayload::Slice(Box::new(Vertex2dEntity {
        flags,
        point_ocs,
        start_width,
        end_width,
        bulge,
        id,
        tangent_dir,
    })))
}

pub(crate) fn parse_polyline_3d(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let curve_type = rec.data.read_rc()?;
    let flags = rec.data.read_rc()?;
    let vertices = read_owned_vertices(rec)?;
    Ok(ObjectPayload::Slice(Box::new(Polyline3dEntity {
        curve_type,
        flags,
        vertices,
    })))
}

pub(crate) fn parse_vertex_3d(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_rc()?;
    let point = rec.data.read_3bd()?;
    Ok(ObjectPayload::Slice(Box::new(Vertex3dEntity {
        flags,
        point,
    })))
}

pub(crate) fn parse_mline(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let scale = rec.data.read_bd()?;
    let justification = rec.data.read_rc()?;
    let base_point = rec.data.read_3bd()?;
    let extrusion = rec.data.read_3bd()?;
    let flags = rec.data.read_bs()?;
    let num_lines = rec.data.read_rc()?;
    let lines_usize = usize::from(num_lines);
    let num_verts = check_count_bits(
        u32::from(rec.data.read_bs()?),
        MAX_CURVE_POINTS,
        18,
        rec.data.remaining(),
    )?;
    let mut vertices = Vec::with_capacity(num_verts.min(64));
    for _ in 0..num_verts {
        let point = rec.data.read_3bd()?;
        let direction = rec.data.read_3bd()?;
        let miter = rec.data.read_3bd()?;
        if lines_usize
            .checked_mul(8)
            .is_none_or(|bits| bits > rec.data.remaining())
        {
            return Err(BitError::Eof);
        }
        let mut lines = Vec::with_capacity(lines_usize.min(32));
        for _ in 0..lines_usize {
            let n_seg = check_count_bits(
                u32::from(rec.data.read_bs()?),
                MAX_MLINE_PARAMS,
                2,
                rec.data.remaining(),
            )?;
            let mut seg_params = Vec::with_capacity(n_seg.min(16));
            for _ in 0..n_seg {
                seg_params.push(rec.data.read_bd()?);
            }
            let n_fill = check_count_bits(
                u32::from(rec.data.read_bs()?),
                MAX_MLINE_PARAMS,
                2,
                rec.data.remaining(),
            )?;
            let mut area_fill_params = Vec::with_capacity(n_fill.min(16));
            for _ in 0..n_fill {
                area_fill_params.push(rec.data.read_bd()?);
            }
            lines.push(MlineLineParams {
                seg_params,
                area_fill_params,
            });
        }
        vertices.push(MlineVertex {
            point,
            direction,
            miter,
            lines,
        });
    }
    let style_handle = if rec.handles.remaining() >= 8 {
        Some(rec.read_handle()?)
    } else {
        None
    };
    Ok(ObjectPayload::Slice(Box::new(MlineEntity {
        scale,
        justification,
        base_point,
        extrusion,
        flags,
        num_lines,
        vertices,
        style_handle,
    })))
}

pub(crate) fn parse_wipeout(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bl()?;
    if class_version > 10 {
        return Err(BitError::InvalidCode);
    }
    let origin = rec.data.read_3bd()?;
    let uvec = rec.data.read_3bd()?;
    let vvec = rec.data.read_3bd()?;
    let image_size = rec.data.read_2rd()?;
    let imagedef_handle = if rec.handles.remaining() >= 8 {
        Some(rec.read_handle()?)
    } else {
        None
    };
    let display_props = rec.data.read_bs()?;
    let clipping = rec.data.read_b()?;
    let brightness = rec.data.read_rc()?;
    let contrast = rec.data.read_rc()?;
    let fade = rec.data.read_rc()?;
    let imagedef_reactor_handle = if rec.handles.remaining() >= 8 {
        Some(rec.read_handle()?)
    } else {
        None
    };
    let clip_mode = if rec.version.is_at_least_r2010() {
        rec.data.read_b()?
    } else {
        false
    };
    let clip_boundary_type = rec.data.read_bs()?;
    let num_clip_verts = if clip_boundary_type == 1 {
        2
    } else {
        check_count_bits(
            rec.data.read_bl()?,
            MAX_CURVE_POINTS,
            128,
            rec.data.remaining(),
        )?
    };
    let mut clip_verts = Vec::with_capacity(num_clip_verts.min(64));
    for _ in 0..num_clip_verts {
        clip_verts.push(rec.data.read_2rd()?);
    }
    Ok(ObjectPayload::Slice(Box::new(WipeoutEntity {
        class_version,
        origin,
        uvec,
        vvec,
        image_size,
        display_props,
        clipping,
        brightness,
        contrast,
        fade,
        clip_mode,
        clip_boundary_type,
        clip_verts,
        imagedef_handle,
        imagedef_reactor_handle,
    })))
}
