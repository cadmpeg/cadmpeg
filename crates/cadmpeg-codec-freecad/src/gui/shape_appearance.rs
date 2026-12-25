// SPDX-License-Identifier: Apache-2.0
//! The materials of `ShapeAppearance` on bodies and faces.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceId, IdentityKey};
use cadmpeg_ir::report::loss::LossNote;

use super::color::decode_color;
use super::lists::GuiMaterial;
use super::plan::{
    binding_id, object_appearance_id, provider_identity_key, push_body_update,
    shape_material_appearance_id, AppearancePlan, Assignment, Retired,
};
use super::shape_index::{
    bodies_under, displayed_shape_payload, displayed_shape_topology, GuiLookups, TopologyIndex,
};
use super::{material, property_record_provenance, push_gui_appearance_loss, Graph};
use crate::loss::FreecadLossCode;

pub(super) fn transfer_shape_appearances(
    ir: &CadIr,
    plan: &mut AppearancePlan,
    graph: &Graph,
    material_lists: &HashMap<String, Vec<GuiMaterial>>,
    lookups: &GuiLookups<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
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
        let group = displayed_shape_topology(object_id, &lookups.shapes, "Face")?;
        let mapped_count = group.len().max(lookups.unbound_count(object_id, "Face"));
        if materials.len() == 1 {
            retired.retire(object_appearance_id(&provider_key)?);
        } else {
            if mapped_count == 0
                && (materials.is_empty() || !lookups.shapes.holds_payload(object_id)?)
            {
                continue;
            }
            if materials.len() != mapped_count {
                push_gui_appearance_loss(
                    losses,
                    FreecadLossCode::AppearanceTopologyColorCountMismatch,
                    format_args!(
                        "FCStd provider {} ShapeAppearance material count {} does not match {} mapped Face subelements; native material list retained and neutral face override withheld",
                        provider.name,
                        materials.len(),
                        mapped_count
                    ),
                    property_record_provenance(property),
                );
                continue;
            }
        }
        for (index, material) in materials.iter().enumerate() {
            let appearance_id = shape_material_appearance_id(&provider_key, index)?;
            plan.appearances.push(material_appearance(
                appearance_id.clone(),
                &provider.name,
                index,
                material,
            )?);
            if materials.len() == 1 {
                for (body_index, body) in body_ids.iter().enumerate() {
                    push_body_update(
                        plan,
                        body,
                        Assignment::Keep,
                        decode_color(material.diffuse, Some(material.transparency.get())).map(Some),
                    )?;
                    plan.bindings.push(AppearanceBinding {
                        id: binding_id(format_args!(
                            "fcstd:appearance:binding#shape-material:{provider_key}:{body_index}"
                        ))?,
                        target: AppearanceTarget::Body(body.clone()).into(),
                        appearance: appearance_id.clone(),
                        precedence: None,
                        source_entity_id: Some(object_id.to_owned()),
                        visible: None,
                        channels: BTreeMap::new(),
                        native_ref: None,
                    });
                }
            } else if let Some(faces) = group.get(index) {
                bind_material_faces(
                    ir,
                    &lookups.topology,
                    plan,
                    &retired,
                    faces,
                    &appearance_id,
                    (&provider_key, object_id),
                )?;
            }
        }
    }
    retired.apply(plan);
    Ok(())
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
    Ok(Appearance {
        id,
        name: Some(format!("{provider_name} face {} material", index + 1)),
        asset_guid: (!material.uuid.is_empty()).then(|| material.uuid.clone()),
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: Some("FCStd ShapeAppearance".into()),
        category: None,
        base_color: Some(decode_color(
            material.diffuse,
            Some(material.transparency.get()),
        )?),
        textures: Vec::new(),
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
    })
}

fn bind_material_faces(
    ir: &CadIr,
    topology: &TopologyIndex<'_>,
    plan: &mut AppearancePlan,
    retired: &Retired,
    topology_ids: &[&str],
    appearance_id: &AppearanceId,
    provider: (&IdentityKey, &str),
) -> Result<(), CodecError> {
    let (provider_key, object_id) = provider;
    let mut bound = HashSet::new();
    for &topology_id in topology_ids {
        if !bound.insert(topology_id) {
            continue;
        }
        let Some(index) = topology.faces.position(topology_id) else {
            continue;
        };
        let face = ir.geometry.faces[index].id.clone();
        let binding_index = ir.model.appearance_bindings.len() + retired.live_bindings(plan);
        plan.bindings.push(AppearanceBinding {
            id: binding_id(format_args!(
                "fcstd:appearance:binding#shape-material:{provider_key}:{binding_index}"
            ))?,
            target: AppearanceTarget::Face(face).into(),
            appearance: appearance_id.clone(),
            precedence: None,
            source_entity_id: Some(object_id.to_owned()),
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });
    }
    Ok(())
}
