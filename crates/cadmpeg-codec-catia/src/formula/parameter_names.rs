// SPDX-License-Identifier: Apache-2.0
//! Unique names for document-scoped typed parameters.

use cadmpeg_ir::codec::taken_names::TakenNames;

use super::record::Parameter;

/// Preserve source names and reserve them before suffixing collisions.
pub(super) fn normalize(parameters: &mut [Parameter]) {
    let mut taken = TakenNames::default();
    for parameter in &*parameters {
        taken.keep(&parameter.name);
    }
    for parameter in parameters {
        parameter.name = if parameter.name.is_empty() {
            taken.number("Parameter", "#", 1)
        } else {
            taken.unique(&parameter.name, "#", 1)
        };
    }
}

#[cfg(test)]
mod tests;
