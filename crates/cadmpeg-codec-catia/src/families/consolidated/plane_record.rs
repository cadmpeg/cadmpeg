// SPDX-License-Identifier: Apache-2.0
//! The payload of a consolidated class-`27` plane.

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

use crate::layout::{
    b2_unbounded_bitmask_plane_header as unbounded_header,
    sheet_plane_explicit_v_a0_payload as explicit_v_a0,
};

/// Bit of an axis mask that gives the one component that is not omitted the
/// value `1`.
const UNIT_COMPONENT: u8 = 0x08;

/// The plane of a class-`27` payload and its stored chart bounds
/// `[[u_min, u_max], [v_min, v_max]]`.
pub(in crate::families) fn plane_record(
    payload: &[u8],
) -> Option<(PlaneSurface, Option<[[f64; 2]; 2]>)> {
    packed(payload).or_else(|| uncompressed(payload))
}

/// Read the form that starts with its selector bytes. Bits `0..3` of the mask
/// omit the origin coordinates that are zero. Bits `4..7` omit the zero
/// components of U. The layout byte or the frame byte holds these bits for V.
fn packed(payload: &[u8]) -> Option<(PlaneSurface, Option<[[f64; 2]; 2]>)> {
    let mut view = View::over_retained(payload);
    let layout = view.u8()?;
    let mask = view.u8()?;
    let unit_v = (mask & 0x80) >> 4;
    let (v_mask, bounded) = if layout == unbounded_header::LAYOUT_VALUE {
        let omitted = view.u8()?.checked_sub(0x18).filter(|bits| *bits <= 7)?;
        (omitted << 4 | unit_v, false)
    } else if layout & 0x8f == 0x84 {
        let unit_v = if (layout, mask) == (0xd4, 0xa0) && payload.len() == explicit_v_a0::LEN {
            0
        } else {
            unit_v
        };
        (layout & 0x70 | unit_v, true)
    } else {
        return None;
    };
    let origin = components(&mut view, mask)?;
    let u = packed_axis(&mut view, mask)?;
    let v = packed_axis(&mut view, v_mask)?;
    finish(view, origin, [u, v], bounded)
}

/// Read the form that starts with a complete origin. One mask byte then omits
/// the zero components of both axes and states whether bounds follow them.
fn uncompressed(payload: &[u8]) -> Option<(PlaneSurface, Option<[[f64; 2]; 2]>)> {
    let mut view = View::over_retained(payload);
    let origin = components(&mut view, 0)?;
    let mask = view.u8()?;
    let bounded = match mask >> 6 {
        1 => true,
        3 => false,
        _ => return None,
    };
    let u = components(&mut view, mask)?;
    let v = components(&mut view, mask >> 3)?;
    finish(view, origin, [u, v], bounded)
}

/// Three components. Each of the low three bits of `omitted` stands for a
/// component that is zero and not stored.
fn components(view: &mut View<'_>, omitted: u8) -> Option<[f64; 3]> {
    let mut values = [0.0; 3];
    for (axis, value) in values.iter_mut().enumerate() {
        if omitted >> axis & 1 == 0 {
            *value = view.f64_le()?;
        }
    }
    Some(values)
}

fn packed_axis(view: &mut View<'_>, mask: u8) -> Option<[f64; 3]> {
    let omitted = mask >> 4 & 7;
    if mask & UNIT_COMPONENT == 0 {
        return components(view, omitted);
    }
    match omitted {
        6 => Some([1.0, 0.0, 0.0]),
        5 => Some([0.0, 1.0, 0.0]),
        3 => Some([0.0, 0.0, 1.0]),
        _ => None,
    }
}

fn finish(
    mut view: View<'_>,
    [x, y, z]: [f64; 3],
    axes: [[f64; 3]; 2],
    bounded: bool,
) -> Option<(PlaneSurface, Option<[[f64; 2]; 2]>)> {
    let bounds = if bounded {
        let mut interval = || IncreasingParameterInterval::new([view.f64_le()?, view.f64_le()?]);
        Some([interval()?.endpoints(), interval()?.endpoints()])
    } else {
        None
    };
    if !view.is_empty() {
        return None;
    }
    let [u, v] = axes.map(|[x, y, z]| UnitVector3::new(Vector3::new(x, y, z)));
    let frame = OrthonormalFrame3::completing(u?, v?)?;
    let origin = FinitePoint3::new(Point3::new(x, y, z))?;
    Some((PlaneSurface::new(origin, frame), bounds))
}

#[cfg(test)]
mod tests;
