// SPDX-License-Identifier: Apache-2.0
//! Sketch frame-origin proxy resolution (`docs/formats/solidedge.md` §5.5).
//!
//! Resolves `CLSID_JMTopologyProxy` operands that reference either:
//! - a `CLSID_JMCoordinateSystem` (`0x06 93 C0 02` header, selector `0x40`)
//!   whose world origin projects onto the sketch frame origin `(0, 0)`, or
//! - a `ReferencePlaneObject` (`0x04 93 48 00` header, selector `0x20`)
//!   perpendicular to the sketch plane whose stored origin projects onto the
//!   sketch frame origin `(0, 0)`.

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::math::Vector3;

use crate::assembly::placement;
use crate::coord_system::CSYS_CLASS;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, TypeTable};
use crate::reference_planes;

const REF_PLANE_CLASS: &str = "ReferencePlaneObject";

const HEADER_OFFSET: usize = 16;
const CSYS_PROXY_HEADER: [u8; 5] = [0xC8, 0x06, 0x93, 0xC0, 0x02];
const REF_PLANE_PROXY_HEADER: [u8; 5] = [0xC8, 0x04, 0x93, 0x48, 0x00];

/// Selector bit for a `CLSID_JMCoordinateSystem` origin proxy (§5.5).
const SEL_CSYS_ORIGIN: u32 = 0x40;
/// Selector bit for a `ReferencePlaneObject` midpoint/origin proxy (§5.5).
const SEL_REF_PLANE_MIDPOINT: u32 = super::SEL_MIDPOINT;

/// Source object reference slots inside `CLSID_JMTopologyProxy`.
const CSYS_SOURCE_FIRST: usize = 384;
const CSYS_SOURCE_SECOND: usize = 412;
const REF_PLANE_SOURCE_FIRST: usize = 368;
const REF_PLANE_SOURCE_SECOND: usize = 396;

/// Distance from the end of a `CLSID_JMCoordinateSystem` object (base or user)
/// to its 13-`f64` world transform (`9 R + 3 t + 1.0`) (§8.2).
const CSYS_TRANSFORM_FROM_END: usize = 111;

const EPS_ORIGIN_MM: f64 = 1e-3;
const EPS_PERP_DOT: f64 = 1e-4;

fn projects_to_sketch_origin(frame: &FrameValue, world_point_mm: Vector3) -> bool {
    let origin = frame.origin.get();
    let delta = Vector3::new(
        world_point_mm.x - origin.x,
        world_point_mm.y - origin.y,
        world_point_mm.z - origin.z,
    );
    delta.dot(*frame.x_axis.as_raw()).abs() <= EPS_ORIGIN_MM
        && delta.dot(*frame.y_axis.as_raw()).abs() <= EPS_ORIGIN_MM
}

fn csys_origin_mm(bytes: &[u8]) -> Option<Vector3> {
    let base = bytes.len().checked_sub(CSYS_TRANSFORM_FROM_END)?;
    let stored = placement(bytes, base, base + 72, base + 96).ok()?;
    Some(stored.translation().get())
}

pub(super) fn resolves_to_frame_origin(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    frame: &FrameValue,
    member_id: u32,
    selector: u32,
) -> bool {
    let Some(proxy) = cluster.object(member_id) else {
        return false;
    };
    if types.class_name(proxy.form, proxy.flags) != Some(PROXY_CLASS) {
        return false;
    }
    let bytes = proxy.bytes;
    let Some(header) = bytes.get(HEADER_OFFSET..HEADER_OFFSET + 5) else {
        return false;
    };
    if selector == SEL_CSYS_ORIGIN && header == CSYS_PROXY_HEADER {
        let (Some(first), Some(second)) = (
            View::u32_le_at(bytes, CSYS_SOURCE_FIRST),
            View::u32_le_at(bytes, CSYS_SOURCE_SECOND),
        ) else {
            return false;
        };
        if first == 0 || first != second {
            return false;
        }
        let Some(csys) = cluster.object(first) else {
            return false;
        };
        if types.class_name(csys.form, csys.flags) != Some(CSYS_CLASS) {
            return false;
        }
        let Some(origin) = csys_origin_mm(csys.bytes) else {
            return false;
        };
        return projects_to_sketch_origin(frame, origin);
    }
    if selector == SEL_REF_PLANE_MIDPOINT && header == REF_PLANE_PROXY_HEADER {
        let (Some(first), Some(second)) = (
            View::u32_le_at(bytes, REF_PLANE_SOURCE_FIRST),
            View::u32_le_at(bytes, REF_PLANE_SOURCE_SECOND),
        ) else {
            return false;
        };
        if first == 0 || first != second {
            return false;
        }
        let Some(plane_obj) = cluster.object(first) else {
            return false;
        };
        if types.class_name(plane_obj.form, plane_obj.flags) != Some(REF_PLANE_CLASS) {
            return false;
        }
        let Ok(construction) = reference_planes::plane(&plane_obj) else {
            return false;
        };
        let Some(resolved) = construction.resolved else {
            return false;
        };
        if resolved.normal.as_raw().dot(*frame.z_axis.as_raw()).abs() > EPS_PERP_DOT {
            return false;
        }
        let pt = resolved.origin.get();
        return projects_to_sketch_origin(frame, Vector3::new(pt.x, pt.y, pt.z));
    }
    false
}

#[cfg(test)]
mod tests;
