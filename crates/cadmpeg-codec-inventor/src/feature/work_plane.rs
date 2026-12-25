// SPDX-License-Identifier: Apache-2.0
//! Browser work planes as datum-plane history features.

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::node::{Node, NodeKind};
use super::operation::PlaneFrame;
use super::PmDcWorkPlane;

const EPS_WORK_PLANE_FRAME: f64 = 1.0e-10;

const CENTIMETRE_TO_MILLIMETRE: f64 = 10.0;

pub(crate) const NATIVE_KIND: &str = "WorkPlane";

/// The model-space plane of a work-plane record.
///
/// The stored `u` and `v` axes are orthonormal; the normal is `u × v` and the
/// origin converts from centimetres to millimetres.
pub(crate) fn frame(record: &PmDcWorkPlane) -> Option<PlaneFrame> {
    let u = Vector3::from(record.u_axis.map(cadmpeg_ir::scalar::FiniteReal::get));
    let v = Vector3::from(record.v_axis.map(cadmpeg_ir::scalar::FiniteReal::get));
    if (u.norm() - 1.0).abs() > EPS_WORK_PLANE_FRAME
        || (v.norm() - 1.0).abs() > EPS_WORK_PLANE_FRAME
        || u.dot(v).abs() > EPS_WORK_PLANE_FRAME
    {
        return None;
    }
    let origin = record
        .origin
        .map(|value| value.get() * CENTIMETRE_TO_MILLIMETRE);
    PlaneFrame::new(Point3::new(origin[0], origin[1], origin[2]), u.cross(v), u)
}

pub(crate) fn plane(record: &PmDcWorkPlane) -> Option<PlaneValue> {
    let frame = frame(record)?;
    Some(PlaneValue {
        origin: frame.origin,
        normal: frame.normal,
        x_axis: frame.u_axis,
    })
}

pub(crate) fn native_losses(nodes: &[Node]) -> Vec<LossNote> {
    nodes
        .iter()
        .filter(|node| node.kind == NodeKind::WorkPlane(None))
        .map(|_| {
            crate::loss::InventorLossCode::FeatureWorkPlaneFrameNative.note(
                "A work plane whose stored in-plane axes are not orthonormal remains a native history feature.",
            )
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
