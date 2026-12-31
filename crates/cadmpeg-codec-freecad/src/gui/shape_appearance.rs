// SPDX-License-Identifier: Apache-2.0
//! The materials of `ShapeAppearance` on bodies and faces.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceId, Identity, OccurrenceId};
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::report::loss::LossNote;

use super::color::decode_color;
use super::lists::GuiMaterial;
use super::plan::{
    binding_id, object_appearance_id, provider_identity_key, push_body_update,
    shape_material_appearance_id, AppearancePlan, Assignment, Retired,
};
use super::shape_index::{bodies_under, displayed_shape_payload, GuiLookups};
use super::subelements::{Spread, Subelement, Subelements};
use super::{material, property_record_provenance, push_gui_appearance_loss, Graph, GuiSources};
use crate::loss::FreecadLossCode;

pub(super) fn transfer_shape_appearances(
    ir: &CadIr,
    plan: &mut AppearancePlan,
    graph: &Graph,
    material_lists: &HashMap<String, Vec<GuiMaterial>>,
    sources: &GuiSources<'_, '_>,
    lookups: &GuiLookups<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let array_occurrences = array_copy_occurrences(ir, sources);
    let mut shape_appearances = HashMap::new();
    for property in &graph.properties {
        if property.name == "ShapeAppearance" && property.type_name == "App::PropertyMaterialList" {
            shape_appearances
                .entry(property.owner.as_str())
                .or_insert(property);
        }
    }
    let mut retired = Retired::of(plan);
    for provider in &graph.providers {
        let provider_key = provider_identity_key(&provider.name);
        let Some(object_id) = provider
            .object
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str)
        else {
            continue;
        };
        let Some(property) = shape_appearances.get(provider.id.as_str()).copied() else {
            continue;
        };
        let Some(materials) = material_lists.get(&property.id) else {
            continue;
        };
        material::charge_images(
            losses,
            &provider.name,
            &property.name,
            materials
                .iter()
                .filter(|material| !material.image.is_empty() || !material.image_path.is_empty())
                .count(),
            property_record_provenance(property),
        );
        let body_ids = match displayed_shape_payload(object_id, &lookups.shapes)? {
            Some(payload) => bodies_under(
                &lookups.topology.bodies,
                ir,
                std::iter::once(payload.id.as_str()),
            ),
            None => Vec::new(),
        };
        let occurrences = if body_ids.is_empty() {
            array_occurrences.get(object_id).copied().unwrap_or(&[])
        } else {
            &[]
        };
        let has_target = !body_ids.is_empty() || !occurrences.is_empty();
        let faces = Subelements::of(object_id, Subelement::Face, lookups)?;
        let spread = match faces.spread(materials.len()) {
            Spread::Mismatch { mapped, .. }
                if mapped > 0 && is_uniform(materials) && has_target =>
            {
                Spread::Whole
            }
            Spread::NoShape | Spread::Each if !occurrences.is_empty() && is_uniform(materials) => {
                Spread::Whole
            }
            other => other,
        };
        match spread {
            Spread::Whole => retired.retire(object_appearance_id(&provider_key)?),
            Spread::Each => {}
            Spread::NoShape => continue,
            Spread::Mismatch { mapped, slots } => {
                let detail = super::subelements::mismatch_detail(mapped, slots, "Face subelements");
                push_gui_appearance_loss(
                    losses,
                    FreecadLossCode::AppearanceTopologyColorCountMismatch,
                    format_args!(
                        "FCStd provider {} ShapeAppearance material count {} does not match {detail}; native material list retained and neutral face override withheld",
                        provider.name,
                        materials.len()
                    ),
                    property_record_provenance(property),
                );
                continue;
            }
        }
        let materials = if spread == Spread::Whole {
            &materials[..1]
        } else {
            materials.as_slice()
        };
        for (index, material) in materials.iter().enumerate() {
            let appearance_id = shape_material_appearance_id(&provider_key, index)?;
            plan.appearances.push(material_appearance(
                appearance_id.clone(),
                &provider.name,
                index,
                material,
            )?);
            if spread == Spread::Whole {
                if body_ids.is_empty() {
                    for (occ_index, occurrence) in occurrences.iter().enumerate() {
                        let id = binding_id(format_args!(
                            "fcstd:appearance:binding#shape-material:{provider_key}:occ:{occ_index}"
                        ))?;
                        let target = AppearanceTarget::Occurrence(occurrence.clone());
                        plan.bind_outer(id, target, &appearance_id, object_id);
                    }
                } else {
                    for (body_index, body) in body_ids.iter().enumerate() {
                        push_body_update(
                            plan,
                            body,
                            Assignment::Keep,
                            decode_color(material.diffuse, Some(material.transparency.get()))
                                .map(Some),
                        )?;
                        let id = binding_id(format_args!(
                            "fcstd:appearance:binding#shape-material:{provider_key}:{body_index}"
                        ))?;
                        let target = AppearanceTarget::Body(body.clone());
                        plan.bind(id, target, &appearance_id, object_id);
                    }
                }
            } else {
                faces.bind(
                    ir,
                    plan,
                    faces.at(Spread::Each, index),
                    &appearance_id,
                    object_id,
                    |plan, _| {
                        let live = ir
                            .model
                            .appearance_bindings
                            .len()
                            .checked_add(retired.live_bindings(plan))
                            .ok_or_else(|| {
                                CodecError::Malformed(
                                    "GUI shape appearance binding count overflows".into(),
                                )
                            })?;
                        binding_id(format_args!(
                            "fcstd:appearance:binding#shape-material:{provider_key}:{live}"
                        ))
                    },
                )?;
            }
        }
    }
    retired.apply(plan);
    Ok(())
}

fn array_copy_occurrences<'a>(
    ir: &'a CadIr,
    sources: &GuiSources<'_, '_>,
) -> HashMap<&'a str, &'a [OccurrenceId]> {
    let by_owner = crate::native::properties_by_owner(sources.properties);
    let arrays = sources
        .objects
        .iter()
        .filter(|object| {
            let owned = by_owner
                .get(object.id().as_str())
                .map_or(&[][..], Vec::as_slice);
            crate::product::copies::is_draft_array(object, owned)
        })
        .map(|object| object.id().as_str())
        .collect::<HashSet<_>>();
    if arrays.is_empty() {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    for definition in &ir.model.product_definitions {
        if definition.kind != Some(ProductDefinitionKind::LinkGroup)
            || !definition.bodies.is_empty()
            || definition.occurrences.is_empty()
        {
            continue;
        }
        let Some(native_ref) = definition.native_ref.as_ref().map(Identity::as_str) else {
            continue;
        };
        if arrays.contains(native_ref) {
            out.insert(native_ref, definition.occurrences.as_slice());
        }
    }
    out
}

fn is_uniform(materials: &[GuiMaterial]) -> bool {
    let Some(first) = materials.first() else {
        return false;
    };
    materials[1..].iter().all(|material| {
        material.ambient == first.ambient
            && material.diffuse == first.diffuse
            && material.specular == first.specular
            && material.emissive == first.emissive
            && material.shininess.get() == first.shininess.get()
            && material.transparency.get() == first.transparency.get()
            && material.image == first.image
            && material.image_path == first.image_path
            && material.uuid == first.uuid
    })
}

pub(super) fn material_appearance(
    id: AppearanceId,
    provider_name: &str,
    index: usize,
    material: &GuiMaterial,
) -> Result<Appearance, CodecError> {
    let scalar = |name: &str, value: f64| {
        cadmpeg_ir::scalar::FiniteReal::new(value)
            .ok_or_else(|| CodecError::malformed(format_args!("GUI material {name} is non-finite")))
    };
    let face_ordinal = index
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("GUI material face index overflows".into()))?;
    Ok(Appearance {
        name: Some(format!("{provider_name} face {face_ordinal} material")),
        asset_guid: (!material.uuid.is_empty()).then(|| material.uuid.clone()),
        properties: [
            (
                cadmpeg_core::nonblank_literal!("ambient_packed"),
                scalar("ambient_packed", f64::from(material.ambient))?,
            ),
            (
                cadmpeg_core::nonblank_literal!("specular_packed"),
                scalar("specular_packed", f64::from(material.specular))?,
            ),
            (
                cadmpeg_core::nonblank_literal!("emissive_packed"),
                scalar("emissive_packed", f64::from(material.emissive))?,
            ),
            (
                cadmpeg_core::nonblank_literal!("shininess"),
                material.shininess.into(),
            ),
            (
                cadmpeg_core::nonblank_literal!("transparency"),
                material.transparency.into(),
            ),
        ]
        .into(),
        ..Appearance::of_color(
            id,
            "FCStd ShapeAppearance",
            decode_color(material.diffuse, Some(material.transparency.get()))?,
        )
    })
}
