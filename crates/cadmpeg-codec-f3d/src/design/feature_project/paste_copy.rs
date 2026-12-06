// SPDX-License-Identifier: Apache-2.0
//! Project a paste of copies within one component as a body move, and a
//! paste into another component as inserted bodies.

use crate::records::feature::scope::DesignParameterScope;

/// The name of the timeline item of the paste object that owns `scope`: its
/// stored kind and family-local ordinal.
pub(crate) fn timeline_name(scope: &DesignParameterScope) -> Option<String> {
    let name = scope.base_feature_construction()?.owner_timeline_name()?;
    Some(format!("{}{}", name.kind.value, name.ordinal.value))
}

#[cfg(test)]
pub(crate) mod tests;
