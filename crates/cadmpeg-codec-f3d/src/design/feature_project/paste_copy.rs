// SPDX-License-Identifier: Apache-2.0
//! Project a paste of copies within one component as a body move, and a
//! paste into another component as inserted bodies.

use crate::records::feature::scope::DesignParameterScope;

/// The name of the timeline item of the paste or body-to-component object that
/// owns `scope`: its custom label, or its stored kind and family-local ordinal.
pub(crate) fn timeline_name(scope: &DesignParameterScope) -> Option<String> {
    let name = scope.base_feature_construction()?.owner_timeline_name()?;
    Some(name.label.as_ref().map_or_else(
        || format!("{}{}", name.kind.value, name.ordinal.value),
        |label| label.value.clone(),
    ))
}

/// Whether a paste or body-to-component object owns `scope`.
pub(crate) fn owned(scope: &DesignParameterScope) -> bool {
    scope
        .base_feature_construction()
        .is_some_and(|construction| construction.timeline_owner().is_some())
}

#[cfg(test)]
pub(crate) mod tests;
