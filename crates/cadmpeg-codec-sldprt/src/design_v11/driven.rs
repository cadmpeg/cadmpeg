// SPDX-License-Identifier: Apache-2.0
//! Parameters that a reference dimension measures (§6.1 Dimensions, D11).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;

use crate::design_read::parameters::Parameter;

/// The `Driven` parameter `id` of `quantity` that a dimension of `owner`
/// binds, with the value that its record `source` stores in that quantity.
pub(super) fn parameter(
    id: &ParameterId,
    source: Option<&Parameter>,
    quantity: Quantity,
    scope: &ProductDefinitionId,
    owner: &FeatureId,
    name: Option<NonBlankString>,
) -> DesignParameter {
    let value = source.and_then(|source| source.stored(quantity));
    DesignParameter {
        name,
        native_ref: source
            .and_then(|source| source.native_ref.clone())
            .and_then(native_record_id),
        ..DesignParameter::driven(id.clone(), scope.clone(), owner.clone(), quantity, value)
    }
}
