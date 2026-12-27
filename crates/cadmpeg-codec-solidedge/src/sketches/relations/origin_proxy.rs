// SPDX-License-Identifier: Apache-2.0
//! Sketch frame-origin proxy resolution (`docs/formats/solidedge.md` §5.5).
//!
//! Resolves `CLSID_JMTopologyProxy` operands that reference either:
//! - a `CLSID_JMCoordinateSystem` (`0x06 93 C0 02` header, selector `0x40`)
//!   whose world origin projects onto the sketch frame origin `(0, 0)`,
//! - a `CLSID_JMCoordinateSystem` (`0x02 93 43 02` header, selector `0x1`,
//!   standard or extended header with duplicated source slots at `len - 176`
//!   and `len - 148` matching `hdr + 5`) whose world origin projects onto
//!   `(0, 0)` of the sketch frame or, for an unlisted coordinate system at the
//!   world origin, onto the projected principal origin, or
//! - a `ReferencePlaneObject` (`0x04 93 48 00` header, selector `0x20`,
//!   legacy offsets `368`/`396` or standard/extended header with duplicated
//!   source slots at `len - 176` and `len - 148`) perpendicular to the sketch
//!   plane whose stored origin projects onto the sketch frame origin `(0, 0)`.

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar};
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, PrincipalEntity,
};
use cadmpeg_ir::math::Vector3;

use crate::feature_list::{ListedIndex, CSYS_CLASS};
use crate::placement::placement;
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, TypeTable};
use crate::reference_planes;
use crate::slots::typed_one_slot;

const REF_PLANE_CLASS: &str = "ReferencePlaneObject";

const HEADER_OFFSET: usize = 16;
const EXTENDED_HEADER_OFFSET: usize = 20;
const EXTENDED_HEADER_FLAG: u32 = 0x8000_0000;
const CSYS_PROXY_HEADER: [u8; 5] = [0xC8, 0x06, 0x93, 0xC0, 0x02];
const CSYS_AXIS_PROXY_HEADER: [u8; 5] = [0xC8, 0x02, 0x93, 0x43, 0x02];
const REF_PLANE_PROXY_HEADER: [u8; 5] = [0xC8, 0x04, 0x93, 0x48, 0x00];

/// Selector bit for a `CLSID_JMCoordinateSystem` origin proxy (§5.5).
const SEL_CSYS_ORIGIN: u32 = 0x40;
/// Selector bit for a `CLSID_JMCoordinateSystem` start/origin edge proxy (§5.5).
const SEL_CSYS_AXIS_START: u32 = super::SEL_START;
/// Selector bit for a `ReferencePlaneObject` midpoint/origin proxy (§5.5).
const SEL_REF_PLANE_MIDPOINT: u32 = super::SEL_MIDPOINT;

/// Source object reference slots inside `CLSID_JMTopologyProxy`.
const CSYS_SOURCE_FIRST: usize = 384;
const CSYS_SOURCE_SECOND: usize = 412;
const REF_PLANE_SOURCE_FIRST: usize = 368;
const REF_PLANE_SOURCE_SECOND: usize = 396;
/// Distances from the end of a slotted `ReferencePlaneObject` or
/// `CLSID_JMCoordinateSystem` proxy to its duplicated `0x10 0x8000_0000`
/// source-object slot headers.
const REF_PLANE_SLOT_FIRST_FROM_END: usize = 176;
const REF_PLANE_SLOT_SECOND_FROM_END: usize = 148;

/// Distance from the end of a `CLSID_JMCoordinateSystem` object (base or user)
/// to its 13-`f64` world transform (`9 R + 3 t + 1.0`) (§8.2).
const CSYS_TRANSFORM_FROM_END: usize = 111;

const EPS_ORIGIN_MM: f64 = 1e-3;
const EPS_PERP_DOT: f64 = 1e-4;
const EPS_LINE_LEN_MM: f64 = 1e-4;
const EPS_LINE_PARALLEL: f64 = 1e-5;

/// Intersection line of a perpendicular `ReferencePlaneObject` proxy with a
/// planar sketch frame (`nx * u + ny * v = d`, in millimetres).
pub(super) struct RefPlaneLine {
    pub(super) nx: f64,
    pub(super) ny: f64,
    pub(super) d: f64,
    pub(super) operand: Operand<Planar>,
}

impl RefPlaneLine {
    pub(super) fn signed_distance(&self, (u, v): (f64, f64)) -> f64 {
        self.nx * u + self.ny * v - self.d
    }

    pub(super) fn line_parallel(&self, (u0, v0): (f64, f64), (u1, v1): (f64, f64)) -> bool {
        let (dx, dy) = (u1 - u0, v1 - v0);
        let len = dx.hypot(dy);
        len > EPS_LINE_LEN_MM && ((dx * self.nx + dy * self.ny) / len).abs() <= EPS_LINE_PARALLEL
    }
}

/// Projected sketch coordinates and neutral operand for a resolved origin proxy.
pub(super) struct OriginPoint {
    pub(super) u: f64,
    pub(super) v: f64,
    pub(super) operand: Operand<Planar>,
}

fn header_offset(bytes: &[u8]) -> Option<usize> {
    let flags = View::u32_le_at(bytes, 8)?;
    Some(if flags & EXTENDED_HEADER_FLAG != 0 {
        EXTENDED_HEADER_OFFSET
    } else {
        HEADER_OFFSET
    })
}

fn slotted_source_id(bytes: &[u8], expected_header: [u8; 5]) -> Option<(usize, u32)> {
    let hdr_off = header_offset(bytes)?;
    if bytes.get(hdr_off..hdr_off + expected_header.len())? != expected_header {
        return None;
    }
    if bytes.len() >= REF_PLANE_SLOT_FIRST_FROM_END {
        let slot1 = bytes.len() - REF_PLANE_SLOT_FIRST_FROM_END;
        let slot2 = bytes.len() - REF_PLANE_SLOT_SECOND_FROM_END;
        if let (Some(first), Some(second)) =
            (typed_one_slot(bytes, slot1), typed_one_slot(bytes, slot2))
        {
            if first != 0 && first == second {
                return Some((hdr_off, first));
            }
        }
    }
    None
}

fn ref_plane_source_id(bytes: &[u8]) -> Option<u32> {
    slotted_source_id(bytes, REF_PLANE_PROXY_HEADER).map(|(_, id)| id)
}

pub(super) fn resolve_ref_plane_line(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    owner_object: u32,
    frame: &FrameValue,
    member_id: u32,
) -> Option<RefPlaneLine> {
    let proxy = cluster.object_of_class(types, member_id, PROXY_CLASS)?;
    let rp_id = ref_plane_source_id(proxy.bytes)?;
    let (target, rp_plane, _) =
        reference_planes::plane_pick_target(cluster, types, listed_index, owner_object, rp_id)?;
    let rp_n = *rp_plane.normal.as_raw();
    if rp_n.dot(*frame.z_axis.as_raw()).abs() > EPS_PERP_DOT {
        return None;
    }
    let raw_nx = rp_n.dot(*frame.x_axis.as_raw());
    let raw_ny = rp_n.dot(*frame.y_axis.as_raw());
    let norm = raw_nx.hypot(raw_ny);
    if (norm - 1.0).abs() > EPS_PERP_DOT {
        return None;
    }
    let (nx, ny) = (raw_nx / norm, raw_ny / norm);
    let rp_o = rp_plane.origin.get();
    let sk_o = frame.origin.get();
    let delta = Vector3::new(rp_o.x - sk_o.x, rp_o.y - sk_o.y, rp_o.z - sk_o.z);
    let d = delta.dot(rp_n);
    if !d.is_finite() {
        return None;
    }
    let operand = if d.abs() <= EPS_ORIGIN_MM && nx.abs() <= EPS_PERP_DOT {
        Operand::Frame(PrincipalEntity::XAxis)
    } else if d.abs() <= EPS_ORIGIN_MM && ny.abs() <= EPS_PERP_DOT {
        Operand::Frame(PrincipalEntity::YAxis)
    } else {
        Operand::Model(Box::new(OrderedSelection::one(
            Anchor::Input,
            Picked::new(target),
        )))
    };
    Some(RefPlaneLine { nx, ny, d, operand })
}

fn project_to_sketch(frame: &FrameValue, world_point_mm: Vector3) -> (f64, f64) {
    let origin = frame.origin.get();
    let delta = Vector3::new(
        world_point_mm.x - origin.x,
        world_point_mm.y - origin.y,
        world_point_mm.z - origin.z,
    );
    (
        delta.dot(*frame.x_axis.as_raw()),
        delta.dot(*frame.y_axis.as_raw()),
    )
}

fn projects_to_sketch_origin(frame: &FrameValue, world_point_mm: Vector3) -> bool {
    let (u, v) = project_to_sketch(frame, world_point_mm);
    u.abs() <= EPS_ORIGIN_MM && v.abs() <= EPS_ORIGIN_MM
}

fn csys_origin_mm(bytes: &[u8]) -> Option<Vector3> {
    let base = bytes.len().checked_sub(CSYS_TRANSFORM_FROM_END)?;
    let stored = placement(bytes, base, base + 72, base + 96).ok()?;
    Some(stored.translation().get())
}

fn frame_origin_point() -> OriginPoint {
    OriginPoint {
        u: 0.0,
        v: 0.0,
        operand: Operand::Frame(PrincipalEntity::Origin),
    }
}

pub(super) fn resolve_origin_point(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    frame: &FrameValue,
    member_id: u32,
    selector: u32,
) -> Option<OriginPoint> {
    let proxy = cluster.object_of_class(types, member_id, PROXY_CLASS)?;
    let bytes = proxy.bytes;
    let hdr_off = header_offset(bytes)?;
    let header = bytes.get(hdr_off..hdr_off + 5)?;
    if selector == SEL_CSYS_ORIGIN && hdr_off == HEADER_OFFSET && header == CSYS_PROXY_HEADER {
        let first = View::u32_le_at(bytes, CSYS_SOURCE_FIRST)?;
        let second = View::u32_le_at(bytes, CSYS_SOURCE_SECOND)?;
        if first == 0 || first != second {
            return None;
        }
        let csys = cluster.object_of_class(types, first, CSYS_CLASS)?;
        let origin = csys_origin_mm(csys.bytes)?;
        return projects_to_sketch_origin(frame, origin).then(frame_origin_point);
    }
    if selector == SEL_CSYS_AXIS_START && header == CSYS_AXIS_PROXY_HEADER {
        let (off, csys_id) = slotted_source_id(bytes, CSYS_AXIS_PROXY_HEADER)?;
        if View::u32_le_at(bytes, off + CSYS_AXIS_PROXY_HEADER.len()) != Some(csys_id) {
            return None;
        }
        let csys = cluster.object_of_class(types, csys_id, CSYS_CLASS)?;
        let origin = csys_origin_mm(csys.bytes)?;
        let (u, v) = project_to_sketch(frame, origin);
        if !u.is_finite() || !v.is_finite() {
            return None;
        }
        if projects_to_sketch_origin(frame, origin) {
            return Some(frame_origin_point());
        }
        if origin.norm() <= EPS_ORIGIN_MM && listed_index.kind(csys_id).is_none() {
            return Some(OriginPoint {
                u,
                v,
                operand: Operand::Model(Box::new(OrderedSelection::one(
                    Anchor::Input,
                    Picked::new(PickTarget::Principal {
                        entity: PrincipalEntity::Origin,
                        container: None,
                    }),
                ))),
            });
        }
        return None;
    }
    if selector == SEL_REF_PLANE_MIDPOINT && header == REF_PLANE_PROXY_HEADER {
        let rp_id = ref_plane_source_id(bytes).or_else(|| {
            if hdr_off != HEADER_OFFSET {
                return None;
            }
            let first = View::u32_le_at(bytes, REF_PLANE_SOURCE_FIRST)?;
            let second = View::u32_le_at(bytes, REF_PLANE_SOURCE_SECOND)?;
            (first != 0 && first == second).then_some(first)
        })?;
        let plane_obj = cluster.object_of_class(types, rp_id, REF_PLANE_CLASS)?;
        let construction = reference_planes::plane(&plane_obj).ok()?;
        let resolved = construction.resolved?;
        if resolved.normal.as_raw().dot(*frame.z_axis.as_raw()).abs() > EPS_PERP_DOT {
            return None;
        }
        let pt = resolved.origin.get();
        return projects_to_sketch_origin(frame, Vector3::new(pt.x, pt.y, pt.z))
            .then(frame_origin_point);
    }
    None
}

#[cfg(test)]
mod tests;
