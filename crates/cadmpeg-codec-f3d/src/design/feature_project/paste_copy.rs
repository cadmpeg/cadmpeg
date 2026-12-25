// SPDX-License-Identifier: Apache-2.0
//! Project a paste of copies within one component as a body move, and a
//! paste into another component as inserted bodies.

use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;

pub(crate) fn timeline_name(scope: &DesignParameterScope) -> Option<String> {
    let name = scope.base_feature_construction()?.owner_timeline_name()?;
    Some(name.label.as_ref().map_or_else(
        || format!("{}{}", name.kind.value, name.ordinal.value),
        |label| label.value.clone(),
    ))
}

pub(crate) fn owned(scope: &DesignParameterScope) -> bool {
    scope
        .base_feature_construction()
        .is_some_and(|construction| construction.timeline_owner().is_some())
}

#[cfg(test)]
pub(crate) mod tests;
