// SPDX-License-Identifier: Apache-2.0
//! Browser work axes, work points, and user coordinate systems as datum
//! history features.

use std::collections::HashMap;

use cadmpeg_ir::design::construction::{AxisValue, FrameValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::node::{Node, NodeKind};
use super::{PmDcFeatureLabel, PmDcFeatureProperty, PmDcFeaturePropertyKind};

/// Unit-length and orthogonality bound of a stored work-geometry frame.
const EPS_WORK_GEOMETRY_FRAME: f64 = 1.0e-10;

/// Internal centimetres to model millimetres.
const CENTIMETRE_TO_MILLIMETRE: f64 = 10.0;

/// Native family of a work axis whose stored span admits no direction.
pub(crate) const AXIS_NATIVE_KIND: &str = "WorkAxis";
/// Native family of a work point whose stored origin is not finite.
pub(crate) const POINT_NATIVE_KIND: &str = "WorkPoint";
/// Native family of a user coordinate system whose stored axes admit no frame.
pub(crate) const FRAME_NATIVE_KIND: &str = "UserCoordinateSystem";

/// The model-space position of a stored centimetre triple.
fn position(origin: &[FiniteReal; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(
        origin[0].get() * CENTIMETRE_TO_MILLIMETRE,
        origin[1].get() * CENTIMETRE_TO_MILLIMETRE,
        origin[2].get() * CENTIMETRE_TO_MILLIMETRE,
    ))
}

/// The model-space axis of a work-axis record: the line through `origin`
/// along `span`, converted from centimetres to millimetres. A zero span
/// admits no direction.
pub(crate) fn axis(origin: &[FiniteReal; 3], span: &[FiniteReal; 3]) -> Option<AxisValue> {
    let direction = UnitVector3::normalized(Vector3::from(span.map(FiniteReal::get)))?;
    Some(AxisValue {
        origin: position(origin)?,
        direction,
    })
}

/// The model-space position of a work-point record.
pub(crate) fn point(origin: &[FiniteReal; 3]) -> Option<FinitePoint3> {
    position(origin)
}

/// The model-space frame of a user coordinate system: the position of its
/// work point and the directions of its three work axes in label order. The
/// label lists three work planes, three work axes, and a work point; the
/// planes state no frame field. The axes must form a right-handed
/// orthonormal frame.
pub(crate) fn frame<'a>(
    label: Option<&PmDcFeatureLabel>,
    token: &str,
    properties: &HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
) -> Option<FrameValue> {
    let label = label?;
    let mut axes = Vec::new();
    let mut points = Vec::new();
    for reference in label.participants.references() {
        let Some(ordinal) = reference.record_ordinal() else {
            continue;
        };
        let Some(property) = properties.get(&(token, ordinal)).copied().flatten() else {
            continue;
        };
        match &property.kind {
            PmDcFeaturePropertyKind::WorkAxis {
                origin: axis_origin,
                span,
                ..
            } => axes.push(axis(axis_origin, span)?),
            PmDcFeaturePropertyKind::WorkPoint {
                origin: point_origin,
                ..
            } => points.push(point(point_origin)?),
            _ => {}
        }
    }
    if axes.len() != 3 || points.len() != 1 {
        return None;
    }
    let [x, y, z] = [axes[0].direction, axes[1].direction, axes[2].direction];
    let (xv, yv, zv) = (Vector3::from(x), Vector3::from(y), Vector3::from(z));
    if xv.dot(yv).abs() > EPS_WORK_GEOMETRY_FRAME
        || yv.dot(zv).abs() > EPS_WORK_GEOMETRY_FRAME
        || zv.dot(xv).abs() > EPS_WORK_GEOMETRY_FRAME
        || xv.cross(yv).dot(zv) < 1.0 - EPS_WORK_GEOMETRY_FRAME
    {
        return None;
    }
    Some(FrameValue {
        origin: points[0],
        x_axis: x,
        y_axis: y,
        z_axis: z,
    })
}

/// One loss per history work axis, work point, or user coordinate system
/// that stays native.
pub(crate) fn native_losses(nodes: &[Node]) -> Vec<LossNote> {
    nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::WorkAxis(None) => Some(
                crate::loss::InventorLossCode::FeatureWorkAxisSpanNative.note(
                    "A work axis whose stored span is zero remains a native history feature.",
                ),
            ),
            NodeKind::WorkPoint(None) => Some(
                crate::loss::InventorLossCode::FeatureWorkPointOriginNative.note(
                    "A work point whose stored origin is not finite remains a native history feature.",
                ),
            ),
            NodeKind::WorkFrame(None) => Some(
                crate::loss::InventorLossCode::FeatureWorkFrameAxesNative.note(
                    "A user coordinate system whose stored axes are not a right-handed orthonormal frame remains a native history feature.",
                ),
            ),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests;
