// SPDX-License-Identifier: Apache-2.0
//! The configurations of the model.

use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::parameters::DesignConfiguration;

use crate::design_read::configurations::Configuration;

/// Fills the configurations of `model` from `read`. A configuration that the
/// model holds keeps its values and feature states.
pub(crate) fn fill(model: &mut Model, read: &[Configuration]) {
    for configuration in read {
        let held = model
            .configurations
            .iter()
            .position(|held| held.id == configuration.id);
        let filled = held.map(|at| model.configurations.remove(at));
        let (parameter_overrides, parameter_values, feature_states) = filled
            .map(|filled| {
                (
                    filled.parameter_overrides,
                    filled.parameter_values,
                    filled.feature_states,
                )
            })
            .unwrap_or_default();
        let at = held.unwrap_or(model.configurations.len());
        model.configurations.insert(
            at,
            DesignConfiguration {
                id: configuration.id.clone(),
                ordinal: configuration.ordinal,
                active: configuration.active,
                source_index: configuration.source_index,
                name: configuration.name.clone(),
                material: configuration.material.clone(),
                properties: configuration.properties.clone(),
                parameter_overrides,
                bodies: configuration.bodies.clone(),
                parameter_values,
                feature_states,
                native_ref: configuration.native_ref.clone(),
            },
        );
    }
}

/// The `id` property and the ordinal of each configuration.
pub(crate) fn slots(
    configurations: &[DesignConfiguration],
) -> impl Iterator<Item = (Option<&str>, u32)> {
    configurations.iter().map(|configuration| {
        let id = configuration.properties.get("id").map(String::as_str);
        (id, configuration.ordinal)
    })
}
