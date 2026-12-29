// SPDX-License-Identifier: Apache-2.0
//! Flange feature forms and owner-bound angular dimensions.

use super::dimensions::{has_feature_form, unique_dimension_value};
use crate::container::ContainerScan;
use crate::decode::operation::Operation;
use crate::feature::schema::SchemaClass;
use cadmpeg_ir::scalar::Angle;

pub(in super::super) fn flange_operation(
    scan: &ContainerScan,
    feature_id: u32,
) -> Option<Operation> {
    has_feature_form(scan, feature_id, SchemaClass::Flange, 0).then_some(())?;
    Some(Operation::Flange {
        angle: unique_dimension_value(&scan.features.dimensions, feature_id, 10, |value| {
            Angle::new(value.to_radians())
        }),
    })
}
