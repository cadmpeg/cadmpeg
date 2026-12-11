// SPDX-License-Identifier: Apache-2.0
//! Flat-wall feature forms and owner-bound thickness dimensions.

use crate::container::ContainerScan;
use crate::decode::operation::Operation;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::decode::uniqueness::unique_feature_profile_ref;
use crate::feature::dimensions::ModelDimension;
use crate::feature::schema::SchemaClass;
use cadmpeg_ir::scalar::NonZeroLength;

/// Read a flat wall when every row of its owner states the flat-wall form.
pub(in super::super) fn wall_operation(
    scan: &ContainerScan,
    carriers: &SourceUnitCarriers,
    feature_id: u32,
) -> Option<Operation> {
    let mut rows = scan
        .features
        .rows
        .iter()
        .filter(|row| row.feature_id == feature_id)
        .peekable();
    rows.peek()?;
    if !rows.all(|row| {
        row.root_schema_class == Some(SchemaClass::Surface) && row.feature_form() == Some(1024)
    }) {
        return None;
    }
    Some(Operation::Wall {
        profile: unique_feature_profile_ref(scan, carriers, feature_id),
        thickness: signed_thickness(&scan.features.dimensions, feature_id),
    })
}

fn signed_thickness(dimensions: &[ModelDimension], feature_id: u32) -> Option<NonZeroLength> {
    let mut value = None;
    for dimension in dimensions
        .iter()
        .filter(|row| row.feature_id == Some(feature_id) && row.dim_type == 9)
    {
        let candidate = NonZeroLength::new(dimension.value?)?;
        if value.is_some_and(|previous| previous != candidate) {
            return None;
        }
        value = Some(candidate);
    }
    value
}

#[cfg(test)]
mod tests;
