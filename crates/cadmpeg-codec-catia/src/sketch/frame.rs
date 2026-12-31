// SPDX-License-Identifier: Apache-2.0
//! The placement that the support record of a sketch stores.

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::OrthonormalFrame3;

use super::SketchRecords;
use crate::checked::{ExactHypotUnitVector3, UnitFrame3};
use crate::design_feature::DesignFeatureTransfer;
use crate::native::named_records::NamedRecord;
use crate::sketch_record::SketchFrame;

pub(super) fn transfer(
    records: &SketchRecords<'_, '_>,
    feature_transfer: &mut DesignFeatureTransfer,
) {
    for sketch in feature_transfer.sketches_mut() {
        if let Some(record) = records.sketch(sketch) {
            sketch.name = record.alias().map(str::to_owned);
            sketch.frame = records
                .named
                .target(record, "AbsoluteAxis")
                .and_then(placement);
        }
    }
}

fn placement(support: &NamedRecord<'_>) -> Option<SketchFrame> {
    frame_of(&support.properties().reals("DataBloc")?)
}

/// Nine reals are a horizontal unit axis, a vertical unit axis square to it,
/// and the origin. Returns the origin, the frame of the normal and the
/// horizontal axis, and the vertical axis.
pub(crate) fn chart_frame(reals: &[f64]) -> Option<(Point3, OrthonormalFrame3, Vector3)> {
    let &[hx, hy, hz, vx, vy, vz, x, y, z] = reals else {
        return None;
    };
    let horizontal = ExactHypotUnitVector3::new([hx, hy, hz])?;
    let vertical = ExactHypotUnitVector3::new([vx, vy, vz])?;
    let normal = Vector3::from(horizontal.get()).cross(Vector3::from(vertical.get()));
    let normal = ExactHypotUnitVector3::new([normal.x, normal.y, normal.z])?;
    let frame = UnitFrame3::right_handed(normal, horizontal, vertical)?;
    Some((
        Point3::new(x, y, z),
        frame.into(),
        Vector3::from(vertical.get()),
    ))
}

pub(crate) fn frame_of(reals: &[f64]) -> Option<SketchFrame> {
    let (origin, frame, _v_axis) = chart_frame(reals)?;
    Some(SketchFrame {
        origin,
        normal: *frame.axis().as_raw(),
        u_axis: *frame.reference().as_raw(),
    })
}

#[cfg(test)]
mod tests;
