// SPDX-License-Identifier: Apache-2.0
//! Browser work planes as datum-plane history features.

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;

use super::node::{Node, NodeKind};
use super::PmDcWorkPlane;
use crate::sketch::read::PlaneFrame;

use crate::units::EPS_FRAME_TIGHT;
pub(crate) const NATIVE_KIND: &str = "WorkPlane";

pub(crate) fn frame(record: &PmDcWorkPlane) -> Option<PlaneFrame> {
    let u = Vector3::from(record.u_axis.map(cadmpeg_ir::scalar::FiniteReal::get));
    let v = Vector3::from(record.v_axis.map(cadmpeg_ir::scalar::FiniteReal::get));
    if (u.norm() - 1.0).abs() > EPS_FRAME_TIGHT
        || (v.norm() - 1.0).abs() > EPS_FRAME_TIGHT
        || u.dot(v).abs() > EPS_FRAME_TIGHT
    {
        return None;
    }
    let origin = super::work_geometry::position(&record.origin)?;
    PlaneFrame::new(origin.get(), u.cross(v), u)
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
