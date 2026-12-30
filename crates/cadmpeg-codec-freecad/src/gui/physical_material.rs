// SPDX-License-Identifier: Apache-2.0
//! The physical material that an object names beside its appearance.

use std::collections::HashMap;

use super::plan::{provider_identity_key, shape_appearance_provider, AppearancePlan};
use super::Graph;
use crate::native::PropertyRecord;

/// Puts the material UUID of each object on the shape appearances of its view
/// provider.
pub(super) fn assign(plan: &mut AppearancePlan, graph: &Graph, properties: &[PropertyRecord]) {
    let materials = properties
        .iter()
        .filter(|property| {
            property.name == "ShapeMaterial" && property.type_name == "Materials::PropertyMaterial"
        })
        .filter_map(|property| {
            let uuid = property
                .values()
                .first()
                .filter(|value| value.tag == "PropertyMaterial")?
                .attributes
                .get("uuid")
                .filter(|uuid| !uuid.is_empty())?;
            Some((property.owner.as_str(), uuid.as_str()))
        })
        .collect::<HashMap<_, _>>();
    if materials.is_empty() {
        return;
    }
    let by_provider = graph
        .providers
        .iter()
        .filter_map(|provider| {
            let material = materials.get(provider.object.as_ref()?.as_str())?;
            Some((provider_identity_key(&provider.name).to_string(), *material))
        })
        .collect::<HashMap<_, _>>();
    for appearance in &mut plan.appearances {
        if let Some(material) =
            shape_appearance_provider(&appearance.id).and_then(|provider| by_provider.get(provider))
        {
            appearance.physical_token = Some((*material).to_owned());
        }
    }
}
