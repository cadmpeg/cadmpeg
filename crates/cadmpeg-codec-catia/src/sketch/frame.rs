// SPDX-License-Identifier: Apache-2.0
//! The placement that the support record of a sketch stores.

use cadmpeg_ir::math::{Point3, Vector3};

use super::SketchRecords;
use crate::design_feature::DesignFeatureTransfer;
use crate::native::named_records::NamedRecord;
use crate::sketch_record::SketchFrame;

const AXIS_EPS: f64 = 1e-6;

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

pub(crate) fn frame_of(reals: &[f64]) -> Option<SketchFrame> {
    let &[hx, hy, hz, vx, vy, vz, x, y, z] = reals else {
        return None;
    };
    let horizontal = Vector3::new(hx, hy, hz);
    let vertical = Vector3::new(vx, vy, vz);
    let unit = |axis: Vector3| (axis.dot(axis) - 1.0).abs() <= AXIS_EPS;
    if !unit(horizontal) || !unit(vertical) || horizontal.dot(vertical).abs() > AXIS_EPS {
        return None;
    }
    Some(SketchFrame {
        origin: Point3::new(x, y, z),
        normal: horizontal.cross(vertical),
        u_axis: horizontal,
    })
}

#[cfg(test)]
mod tests;
