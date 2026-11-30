// SPDX-License-Identifier: Apache-2.0
//! Browser work planes as datum-plane history features.

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::features::geometry::FeatureDatumPlaneFrame;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;

use super::node::{Node, NodeKind};
use super::PmDcWorkPlane;

/// Unit-length and orthogonality bound of the stored in-plane axes.
const EPS_WORK_PLANE_FRAME: f64 = 1.0e-10;

/// Internal centimetres to model millimetres.
const CENTIMETRE_TO_MILLIMETRE: f64 = 10.0;

/// Native family of a work plane whose frame does not admit.
pub(crate) const NATIVE_KIND: &str = "WorkPlane";

/// The model-space plane of a work-plane record.
///
/// The stored `u` and `v` axes are orthonormal; the normal is `u × v` and the
/// origin converts from centimetres to millimetres.
pub(crate) fn frame(record: &PmDcWorkPlane) -> Option<FeatureDatumPlaneFrame> {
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
    FeatureDatumPlaneFrame::new(Point3::new(origin[0], origin[1], origin[2]), u.cross(v), u)
}

/// The plane of a work-plane record, when its frame admits.
pub(super) fn plane(record: &PmDcWorkPlane) -> Option<PlaneValue> {
    let frame = frame(record)?;
    Some(PlaneValue {
        origin: frame.origin(),
        normal: UnitVector3::normalized_nonzero(frame.normal().into())?,
        x_axis: UnitVector3::normalized_nonzero(frame.u_axis().into())?,
    })
}

/// One loss per history work plane that stays native.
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
