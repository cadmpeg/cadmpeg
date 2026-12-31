// SPDX-License-Identifier: Apache-2.0
//! Flat-wall feature forms and owner-bound thickness dimensions.

use super::dimensions::{has_feature_form, unique_dimension_value};
use crate::container::ContainerScan;
use crate::decode::operation::Operation;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::decode::uniqueness::unique_feature_profile_ref;
use crate::feature::schema::SchemaClass;
use cadmpeg_ir::scalar::NonZeroLength;

pub(in super::super) fn wall_operation(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    feature_id: u32,
) -> Option<Operation> {
    has_feature_form(scan, feature_id, SchemaClass::Surface, 1024).then_some(())?;
    Some(Operation::Wall {
        profile: unique_feature_profile_ref(scan, carriers, feature_id),
        thickness: unique_dimension_value(
            &scan.features.dimensions,
            feature_id,
            9,
            NonZeroLength::new,
        ),
    })
}
