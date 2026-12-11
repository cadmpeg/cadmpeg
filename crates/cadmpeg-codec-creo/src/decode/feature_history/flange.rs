// SPDX-License-Identifier: Apache-2.0
//! Flange feature forms and owner-bound angular dimensions.

use crate::container::ContainerScan;
use crate::decode::operation::Operation;
use cadmpeg_ir::scalar::Angle;

/// Read an agreed flange form and its consensus owner-bound angular dimension.
pub(in super::super) fn flange_operation(
    scan: &ContainerScan,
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
        row.root_schema_class
            .is_some_and(|class| class.code() == 952)
            && row.feature_form() == Some(0)
    }) {
        return None;
    }
    let angle = (|| {
        let mut value = None;
        for dimension in scan
            .features
            .dimensions
            .iter()
            .filter(|row| row.feature_id == Some(feature_id) && row.dim_type == 10)
        {
            let candidate = Angle::new(dimension.value?.to_radians())?;
            if value.is_some_and(|previous| previous != candidate) {
                return None;
            }
            value = Some(candidate);
        }
        value
    })();
    Some(Operation::Flange { angle })
}

#[cfg(test)]
mod tests;
