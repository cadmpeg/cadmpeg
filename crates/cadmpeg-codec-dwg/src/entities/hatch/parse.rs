// SPDX-License-Identifier: Apache-2.0
//! Bit-stream parsers for DWG `HATCH` (`0x4E`) and `MPOLYGON` entities.

use crate::bits::BitError;
use crate::entities::curves::parse::check_count_bits;
use crate::model::ObjectPayload;
use crate::record::RecordStreams;

use super::{
    HatchDefLine, HatchEdge, HatchEntity, HatchGradient, HatchGradientColor, HatchPath,
    HatchPathKind, HatchPolylineVertex, MPolygonEntity, MPolygonLoop,
};

/// Maximum boundary paths or loops admitted in one `HATCH` or `MPOLYGON`.
// resource-cap: MAX_HATCH_PATHS = 2
const MAX_HATCH_PATHS: usize = 65_536;

/// Maximum segments, vertices, knots, or seeds admitted in one hatch path/entity.
// resource-cap: MAX_HATCH_ITEMS = 2
const MAX_HATCH_ITEMS: usize = 1_048_576;

/// Maximum gradient color stops admitted in one hatch gradient definition.
// resource-cap: MAX_GRADIENT_COLORS = 2
const MAX_GRADIENT_COLORS: usize = 1_024;

/// Maximum pattern definition lines admitted on one hatch.
// resource-cap: MAX_HATCH_DEFLINES = 2
const MAX_HATCH_DEFLINES: usize = 16_384;

/// Maximum dashes admitted in one hatch pattern definition line.
// resource-cap: MAX_HATCH_DASHES = 2
const MAX_HATCH_DASHES: usize = 4_096;

fn parse_gradient(rec: &mut RecordStreams<'_>) -> Result<HatchGradient, BitError> {
    let is_gradient_fill = rec.data.read_bl()? != 0;
    let _reserved = rec.data.read_bl()?;
    let angle = rec.data.read_bd()?;
    let shift = rec.data.read_bd()?;
    let single_color = rec.data.read_bl()? != 0;
    let tint = rec.data.read_bd()?;
    let num_colors = check_count_bits(
        rec.data.read_bl()?,
        MAX_GRADIENT_COLORS,
        4,
        rec.data.remaining(),
    )?;
    let mut colors = Vec::with_capacity(num_colors.min(8));
    for _ in 0..num_colors {
        let shift_value = rec.data.read_bd()?;
        let color = rec.read_cmc()?;
        colors.push(HatchGradientColor { shift_value, color });
    }
    let name = rec.read_string()?;
    Ok(HatchGradient {
        is_gradient_fill,
        angle,
        shift,
        single_color,
        tint,
        colors,
        name,
    })
}

fn parse_deflines(rec: &mut RecordStreams<'_>) -> Result<Vec<HatchDefLine>, BitError> {
    let num_deflines = check_count_bits(
        u32::from(rec.data.read_bs()?),
        MAX_HATCH_DEFLINES,
        8,
        rec.data.remaining(),
    )?;
    let mut def_lines = Vec::with_capacity(num_deflines.min(16));
    for _ in 0..num_deflines {
        let angle = rec.data.read_bd()?;
        let base_point = rec.data.read_2bd()?;
        let offset = rec.data.read_2bd()?;
        let num_dashes = check_count_bits(
            u32::from(rec.data.read_bs()?),
            MAX_HATCH_DASHES,
            2,
            rec.data.remaining(),
        )?;
        let mut dashes = Vec::with_capacity(num_dashes.min(16));
        for _ in 0..num_dashes {
            dashes.push(rec.data.read_bd()?);
        }
        def_lines.push(HatchDefLine {
            angle,
            base_point,
            offset,
            dashes,
        });
    }
    Ok(def_lines)
}

pub(crate) fn parse_hatch(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let gradient = if rec.version.is_at_least_r2004() {
        Some(parse_gradient(rec)?)
    } else {
        None
    };
    let elevation = rec.data.read_bd()?;
    let extrusion = rec.data.read_3bd()?;
    let name = rec.read_string()?;
    let is_solid_fill = rec.data.read_b()?;
    let is_associative = rec.data.read_b()?;
    let num_paths = check_count_bits(
        rec.data.read_bl()?,
        MAX_HATCH_PATHS,
        8,
        rec.data.remaining(),
    )?;
    let mut has_derived = false;
    let mut paths = Vec::with_capacity(num_paths.min(16));
    for _ in 0..num_paths {
        let flags = rec.data.read_bl()?;
        if (flags & 4) != 0 {
            has_derived = true;
        }
        let kind = if (flags & 2) == 0 {
            let num_segs = check_count_bits(
                rec.data.read_bl()?,
                MAX_HATCH_ITEMS,
                8,
                rec.data.remaining(),
            )?;
            let mut segs = Vec::with_capacity(num_segs.min(32));
            for _ in 0..num_segs {
                let curve_type = rec.data.read_rc()?;
                let edge = match curve_type {
                    1 => HatchEdge::Line {
                        start: rec.data.read_2rd()?,
                        end: rec.data.read_2rd()?,
                    },
                    2 => HatchEdge::CircularArc {
                        center: rec.data.read_2rd()?,
                        radius: rec.data.read_bd()?,
                        start_angle: rec.data.read_bd()?,
                        end_angle: rec.data.read_bd()?,
                        ccw: rec.data.read_b()?,
                    },
                    3 => HatchEdge::EllipticalArc {
                        center: rec.data.read_2rd()?,
                        major_endpoint: rec.data.read_2rd()?,
                        minor_major_ratio: rec.data.read_bd()?,
                        start_param: rec.data.read_bd()?,
                        end_param: rec.data.read_bd()?,
                        ccw: rec.data.read_b()?,
                    },
                    4 => {
                        let degree = rec.data.read_bl()?;
                        let rational = rec.data.read_b()?;
                        let periodic = rec.data.read_b()?;
                        let num_knots = check_count_bits(
                            rec.data.read_bl()?,
                            MAX_HATCH_ITEMS,
                            2,
                            rec.data.remaining(),
                        )?;
                        let num_ctrl = check_count_bits(
                            rec.data.read_bl()?,
                            MAX_HATCH_ITEMS,
                            128,
                            rec.data.remaining(),
                        )?;
                        let mut knots = Vec::with_capacity(num_knots.min(32));
                        for _ in 0..num_knots {
                            knots.push(rec.data.read_bd()?);
                        }
                        let mut ctrl_pts = Vec::with_capacity(num_ctrl.min(32));
                        let mut weights = rational.then(|| Vec::with_capacity(num_ctrl.min(32)));
                        for _ in 0..num_ctrl {
                            ctrl_pts.push(rec.data.read_2rd()?);
                            if let Some(ref mut ws) = weights {
                                ws.push(rec.data.read_bd()?);
                            }
                        }
                        let (fit_pts, start_tangent, end_tangent) =
                            if rec.version.is_at_least_r2010() {
                                let num_fit = check_count_bits(
                                    rec.data.read_bl()?,
                                    MAX_HATCH_ITEMS,
                                    128,
                                    rec.data.remaining(),
                                )?;
                                if num_fit > 0 {
                                    let mut fps = Vec::with_capacity(num_fit.min(32));
                                    for _ in 0..num_fit {
                                        fps.push(rec.data.read_2rd()?);
                                    }
                                    let st = rec.data.read_2rd()?;
                                    let et = rec.data.read_2rd()?;
                                    (fps, Some(st), Some(et))
                                } else {
                                    (Vec::new(), None, None)
                                }
                            } else {
                                (Vec::new(), None, None)
                            };
                        HatchEdge::Spline {
                            degree,
                            rational,
                            periodic,
                            knots,
                            ctrl_pts,
                            weights,
                            fit_pts,
                            start_tangent,
                            end_tangent,
                        }
                    }
                    _ => return Err(BitError::InvalidCode),
                };
                segs.push(edge);
            }
            HatchPathKind::Edges(segs)
        } else {
            let has_bulges = rec.data.read_b()?;
            let closed = rec.data.read_b()?;
            let num_verts = check_count_bits(
                rec.data.read_bl()?,
                MAX_HATCH_ITEMS,
                128,
                rec.data.remaining(),
            )?;
            let mut vertices = Vec::with_capacity(num_verts.min(32));
            for _ in 0..num_verts {
                let point = rec.data.read_2rd()?;
                let bulge = if has_bulges { rec.data.read_bd()? } else { 0.0 };
                vertices.push(HatchPolylineVertex { point, bulge });
            }
            HatchPathKind::Polyline {
                has_bulges,
                closed,
                vertices,
            }
        };
        let num_bh = check_count_bits(
            rec.data.read_bl()?,
            MAX_HATCH_ITEMS,
            8,
            rec.handles.remaining(),
        )?;
        let mut boundary_handles = Vec::with_capacity(num_bh.min(16));
        for _ in 0..num_bh {
            boundary_handles.push(rec.read_handle()?);
        }
        paths.push(HatchPath {
            flags,
            kind,
            boundary_handles,
        });
    }

    let style = rec.data.read_bs()?;
    let pattern_type = rec.data.read_bs()?;
    let (angle, scale_spacing, double_flag, def_lines) = if is_solid_fill {
        (0.0, 1.0, false, Vec::new())
    } else {
        let a = rec.data.read_bd()?;
        let s = rec.data.read_bd()?;
        let d = rec.data.read_b()?;
        let dl = parse_deflines(rec)?;
        (a, s, d, dl)
    };
    let pixel_size = if has_derived {
        Some(rec.data.read_bd()?)
    } else {
        None
    };
    let num_seeds = check_count_bits(
        rec.data.read_bl()?,
        MAX_HATCH_ITEMS,
        128,
        rec.data.remaining(),
    )?;
    let mut seeds = Vec::with_capacity(num_seeds.min(16));
    for _ in 0..num_seeds {
        seeds.push(rec.data.read_2rd()?);
    }

    Ok(ObjectPayload::Slice(Box::new(HatchEntity {
        gradient,
        elevation,
        extrusion,
        name,
        is_solid_fill,
        is_associative,
        paths,
        style,
        pattern_type,
        angle,
        scale_spacing,
        double_flag,
        def_lines,
        pixel_size,
        seeds,
    })))
}

fn parse_mpolygon_loop(
    rec: &mut RecordStreams<'_>,
    has_extra_flag: bool,
) -> Result<MPolygonLoop, BitError> {
    let closed = rec.data.read_b()?;
    if has_extra_flag {
        let _extra = rec.data.read_b()?;
    }
    let has_bulges = rec.data.read_b()?;
    let num_verts = check_count_bits(
        rec.data.read_bl()?,
        MAX_HATCH_ITEMS,
        128,
        rec.data.remaining(),
    )?;
    let mut vertices = Vec::with_capacity(num_verts.min(32));
    for _ in 0..num_verts {
        let point = rec.data.read_2rd()?;
        let bulge = if has_bulges { rec.data.read_bd()? } else { 0.0 };
        vertices.push(HatchPolylineVertex { point, bulge });
    }
    Ok(MPolygonLoop {
        closed,
        has_bulges,
        vertices,
    })
}

pub(crate) fn parse_mpolygon(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let class_version = rec.data.read_bs()?;
    let gradient = if rec.version.is_at_least_r2004() {
        Some(parse_gradient(rec)?)
    } else {
        None
    };
    let elevation = rec.data.read_bd()?;
    let extrusion = rec.data.read_3bd()?;
    let name = rec.read_string()?;
    let is_solid_fill = rec.data.read_b()?;
    let num_loops = check_count_bits(
        rec.data.read_bl()?,
        MAX_HATCH_PATHS,
        4,
        rec.data.remaining(),
    )?;
    let mut loops = Vec::with_capacity(num_loops.min(16));
    for _ in 0..num_loops {
        loops.push(parse_mpolygon_loop(rec, false)?);
    }
    let pattern_type = rec.data.read_bs()?;
    let (angle, scale_spacing, double_flag, def_lines) = if is_solid_fill {
        (0.0, 1.0, false, Vec::new())
    } else {
        let a = rec.data.read_bd()?;
        let s = rec.data.read_bd()?;
        let d = rec.data.read_b()?;
        let dl = parse_deflines(rec)?;
        (a, s, d, dl)
    };
    let pattern_color = rec.read_cmc()?;
    let offset_vector = rec.data.read_2rd()?;
    let num_deg = check_count_bits(
        rec.data.read_bl()?,
        MAX_HATCH_PATHS,
        4,
        rec.data.remaining(),
    )?;
    let mut degenerate_loops = Vec::with_capacity(num_deg.min(8));
    for _ in 0..num_deg {
        degenerate_loops.push(parse_mpolygon_loop(rec, true)?);
    }
    Ok(ObjectPayload::Slice(Box::new(MPolygonEntity {
        class_version,
        gradient,
        elevation,
        extrusion,
        name,
        is_solid_fill,
        loops,
        pattern_type,
        angle,
        scale_spacing,
        double_flag,
        def_lines,
        pattern_color,
        offset_vector,
        degenerate_loops,
    })))
}
