// SPDX-License-Identifier: Apache-2.0
//! The coordinate system that places a sketch.

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::units::Tolerances;

use crate::native::operation::{DatumKind, Definition, Operation};

/// `datum`, where it is a coordinate system earlier in the history and `plane`
/// is its frame.
pub(super) fn placing_frame(
    datum: Option<&FeatureId>,
    plane: Option<&FrameValue>,
    earlier: &[Operation],
    tolerances: &Tolerances,
) -> Option<FeatureId> {
    let (datum, plane) = (datum?, plane?);
    let operation = earlier.iter().find(|operation| operation.id == *datum)?;
    let Definition::Datum(DatumKind::CoordinateSystem(Some(frame))) = &operation.definition else {
        return None;
    };
    let same = [
        (plane.x_axis, frame.x_axis),
        (plane.y_axis, frame.y_axis),
        (plane.z_axis, frame.z_axis),
    ]
    .iter()
    .all(|(axis, other)| axis == other)
        && plane.origin.get().distance(frame.origin.get()) <= tolerances.linear.get();
    same.then(|| datum.clone())
}
