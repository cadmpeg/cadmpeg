// SPDX-License-Identifier: Apache-2.0
//! Complete `tab_cyl` rows whose directrix is a cubic with four control points.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use super::fillet::{read_scalars_with, ScalarLane};
use super::row_prefix::positional_body_start;
use super::ruled_arc_z::consume_entity_id;
use super::spline_rows::field;
use super::{rows_within, surface_array_frames, ExtrusionVariant, SurfaceKind, SurfaceRow};
use crate::psb;
use crate::scalar;
use crate::vecmath;

const TABULATED_CYLINDER: SurfaceKind = SurfaceKind::Extrusion(ExtrusionVariant::TabulatedCylinder);
const B_SPLINE_TYPE: u8 = 19;

/// A `tab_cyl` row that states its placement and a cubic Bezier directrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ControlPointRow {
    /// The interval of the directrix parameter that the surface uses.
    pub(crate) u_range: [f64; 2],
    /// The interval of the distance from the directrix along `axis`.
    pub(crate) v_range: [f64; 2],
    /// The two model-space corners of the box of the surface.
    pub(crate) corners: [[f64; 3]; 2],
    /// The model-space control points of the directrix, at `v = 0`.
    pub(crate) controls: [[f64; 3]; 4],
    /// The unit model-space sweep direction.
    pub(crate) axis: [f64; 3],
}

/// The rows of `payload` that [`ControlPointRow`] describes.
pub(crate) fn control_point_rows<'a>(
    payload: &[u8],
    rows: &'a [SurfaceRow],
) -> Vec<(&'a SurfaceRow, ControlPointRow)> {
    surface_array_frames(payload)
        .flat_map(|frame| {
            let rows = rows_within(rows, &frame.span);
            let limits = rows
                .iter()
                .skip(1)
                .map(|next| next.offset)
                .chain([frame.span.end]);
            rows.iter().zip(limits).filter_map(move |(row, limit)| {
                (row.kind == TABULATED_CYLINDER).then_some(())?;
                let body = payload.get(positional_body_start(payload, row)?..limit)?;
                Some((row, read_row(body)?))
            })
        })
        .collect()
}

/// Reads one row body. The first instance of a structure names its fields, and
/// the later instances state the same fields in the same order without names.
fn read_row(body: &[u8]) -> Option<ControlPointRow> {
    let (envelope, end) = read_scalars_with(body, 0, 10, ScalarLane::SurfaceRow)?;
    let &[u0, v0, u1, v1, ax, ay, az, bx, by, bz] = envelope.as_slice() else {
        return None;
    };
    let cursor = psb::skip_entity_ref(body, end)?;
    let named = body.get(cursor) == Some(&psb::token::NAMED_RECORD);
    let cursor = field(body, cursor, "srf_prim_ptr(tab_cyl)", named)?;
    let cursor = literal(body, cursor, &[psb::token::COMPOUND_CLOSE])?;
    let cursor = field(body, cursor, "local_sys", named)?;
    let cursor = array_opener(body, cursor, named, &[0xf9, 4, 3])?;
    let frame = scalar::decode_rigid_frame_prefix(body.get(cursor..)?)?;
    (!frame.mirrored).then_some(())?;
    let [x, y, axis, origin] = vecmath::local_system_lanes(frame.lanes.get());
    let local = read_directrix(body, cursor.checked_add(frame.length)?)?;
    let controls = local.map(|[along_x, along_y, along_z]| {
        [(x, along_x), (y, along_y), (axis, along_z)]
            .into_iter()
            .fold(origin, |point, (direction, along)| {
                vecmath::add(point, vecmath::scale(direction, along))
            })
    });
    Some(ControlPointRow {
        u_range: [u0, u1],
        v_range: [v0, v1],
        corners: [[ax, ay, az], [bx, by, bz]],
        controls,
        axis,
    })
}

/// The control points of a complete `curve(b_spline)` record, in the local
/// system of its surface.
fn read_directrix(body: &[u8], start: usize) -> Option<[[f64; 3]; 4]> {
    let named = body.get(start) == Some(&psb::token::NAMED_RECORD);
    let cursor = field(body, start, "curve(b_spline)", named)?;
    let cursor = literal(body, cursor, &[psb::token::COMPOUND_CLOSE])?;
    let cursor = consume_entity_id(body, field(body, cursor, "id", named)?)?;
    let cursor = literal(body, field(body, cursor, "type", named)?, &[B_SPLINE_TYPE])?;
    let cursor = literal(body, field(body, cursor, "gen_info", named)?, &[0xe2])?;
    let cursor = cubic_header(body, cursor, named).or_else(|| {
        let color = field(body, cursor, "color", named)?;
        let (_, after_color) = psb::compact_int(body, color)?;
        cubic_header(body, after_color, named)
    })?;
    let cursor = literal(body, cursor, &[0xf8, 4, psb::token::ENTITY_REF])?;
    let (first, cursor) = psb::reference_id(body, cursor).ok()?;
    let cursor = literal(body, cursor, &[0xfb, 0xe2])?;
    let cursor = if named {
        let cursor = field(body, cursor, "dum_array", named)?;
        literal(body, cursor, &[0xf8, 3])?
    } else {
        psb::entity_ref(body, cursor)?.1
    };
    let (controls, cursor) = control_points(body, cursor, first)?;
    let cursor = if named {
        let cursor = field(body, cursor, "max_deg_fast_eval", named)?;
        let cursor = literal(body, cursor, &[0xf2, 0xf6, 0xf2])?;
        psb::entity_ref(body, cursor)?.1
    } else {
        let (_, cursor) = psb::entity_ref(body, literal(body, cursor, &[0xf2])?)?;
        literal(body, cursor, &[0xf6])?
    };
    literal(body, cursor, &[psb::token::COMPOUND_CLOSE])?;
    Some(controls)
}

/// Reads `flip`, `tan_cond`, `degree`, and `params` of a cubic that has one
/// Bezier span over `[0, 1]`, and the name of `c_pnts`.
fn cubic_header(body: &[u8], start: usize, named: bool) -> Option<usize> {
    let cursor = field(body, start, "flip", named)?;
    let cursor = if named {
        literal(body, cursor, &[0xf1])?
    } else {
        cursor
    };
    let cursor = literal(body, cursor, &[1])?;
    let cursor = literal(body, field(body, cursor, "tan_cond", named)?, &[0])?;
    let cursor = literal(body, field(body, cursor, "degree", named)?, &[3])?;
    let cursor = array_opener(
        body,
        field(body, cursor, "params", named)?,
        named,
        &[0xf8, 8],
    )?;
    let cursor = literal(body, cursor, &[0x18, 0xe6, 0x0f, 0xe6])?;
    field(body, cursor, "c_pnts", named)
}

/// Reads `<P0> f1 f7 <first> e2 <P1> e2 <P2> e2 <P3>`.
pub(super) fn control_points(
    body: &[u8],
    start: usize,
    first: u32,
) -> Option<([[f64; 3]; 4], usize)> {
    let mut view = View::over_retained(body);
    view.seek(start)?;
    let mut points = [[0.0_f64; 3]; 4];
    for (index, point) in points.iter_mut().enumerate() {
        if index == 1 {
            let after_opener = literal(body, view.read_len(), &[0xf1, psb::token::ENTITY_REF])?;
            let (stated, after_reference) = psb::compact_int(body, after_opener)?;
            (stated == first).then_some(())?;
            view.seek(after_reference)?;
        }
        if index > 0 {
            (view.u8()? == 0xe2).then_some(())?;
        }
        for slot in point {
            let head = view.u8()?;
            *slot = scalar::frame_scalar(head, &mut view)?;
        }
    }
    Some((points, view.read_len()))
}

fn literal(body: &[u8], start: usize, bytes: &[u8]) -> Option<usize> {
    body.get(start..)?.starts_with(bytes).then_some(())?;
    start.checked_add(bytes.len())
}

/// The extents of an array, which only the first instance states.
fn array_opener(body: &[u8], start: usize, named: bool, opener: &[u8]) -> Option<usize> {
    if named {
        literal(body, start, opener)
    } else {
        Some(start)
    }
}

#[cfg(test)]
mod tests;
