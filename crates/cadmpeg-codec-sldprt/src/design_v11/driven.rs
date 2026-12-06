// SPDX-License-Identifier: Apache-2.0
//! Parameters that a reference dimension measures (§6.1 Dimensions, D11).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::FiniteReal;

use crate::design_read::parameters::{Parameter, ParameterValue as Stored};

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
    let number = source
        .and_then(|source| source.stored(quantity))
        .and_then(|value| match value {
            Stored::Length(length) => FiniteReal::new(length.get()),
            Stored::Angle(angle) => FiniteReal::new(angle.get()),
            Stored::Real(real) => Some(*real),
            Stored::Integer(_) | Stored::Boolean(_) | Stored::String(_) => None,
        });
    DesignParameter {
        id: id.clone(),
        scope: scope.clone(),
        owner: Some(ParameterOwner::Feature(owner.clone())),
        position: None,
        name,
        kind: Some(ValueKind::Quantity(quantity)),
        unit: None,
        definition: ParameterDefinition::Driven,
        value: number.map(ParameterValue::Number),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: source
            .and_then(|source| source.native_ref.clone())
            .and_then(native_record_id),
    }
}
