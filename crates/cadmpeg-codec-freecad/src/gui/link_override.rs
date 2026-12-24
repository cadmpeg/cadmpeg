// SPDX-License-Identifier: Apache-2.0
//! The material that a link's view provider sets over the linked object.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceId, IdentityKey, OccurrenceId};
use cadmpeg_ir::report::loss::LossNote;

use super::material::{charge_images, MaterialElement};
use super::plan::{binding_id, provider_identity_key};
use super::{property_record_provenance, push_gui_appearance_loss, Graph};
use crate::loss::FreecadLossCode;
use crate::native::{parse_bool, GuiPropertyRecord, ObjectRecord};

/// Binds the `ShapeMaterial` of each `App::Link` whose `OverrideMaterial` is
/// true to the occurrences of the link, over what the linked object states.
/// An override of another object, such as an element of a link array or a link
/// group, is a loss.
pub(crate) fn project(
    ir: &mut CadIr,
    gui: &mut Graph,
    objects: &[ObjectRecord],
    parents: &HashMap<OccurrenceId, OccurrenceId>,
    requires_alpha_conversion: bool,
) -> Result<(), CodecError> {
    let types = objects
        .iter()
        .map(|object| (object.id().as_str(), object.type_name.as_str()))
        .collect::<HashMap<_, _>>();
    let mut properties = HashMap::<&str, HashMap<&str, &GuiPropertyRecord>>::new();
    for property in &gui.properties {
        properties
            .entry(property.owner.as_str())
            .or_default()
            .entry(property.name.as_str())
            .or_insert(property);
    }
    let mut losses = Vec::new();
    for provider in &gui.providers {
        let Some(link) = provider
            .object
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str)
        else {
            continue;
        };
        let Some(stored) = properties.get(provider.id.as_str()) else {
            continue;
        };
        charge_element_overrides(&mut losses, &provider.name, stored);
        let Some(switch) = typed(stored, "OverrideMaterial", "App::PropertyBool") else {
            continue;
        };
        if value(switch, "Bool").and_then(parse_bool) != Some(true) {
            continue;
        }
        let mut withhold = |reason: &str| {
            push_gui_appearance_loss(
                &mut losses,
                FreecadLossCode::AppearanceLinkOverrideNotTransferred,
                format_args!(
                    "FCStd object {} overrides the material of its linked object, but {reason}",
                    provider.name
                ),
                property_record_provenance(switch),
            );
        };
        let type_name = types.get(link).copied().unwrap_or_default();
        if type_name != "App::Link" {
            withhold(&format!("its type is {type_name} and not App::Link"));
            continue;
        }
        let Some((property, material)) = typed(stored, "ShapeMaterial", "App::PropertyMaterial")
            .and_then(|property| {
                let element = property
                    .values
                    .first()
                    .filter(|value| value.tag == "PropertyMaterial")?;
                Some((
                    property,
                    MaterialElement::of_record(element, requires_alpha_conversion),
                ))
            })
        else {
            withhold("stores no material");
            continue;
        };
        let Ok(Some(color)) = material.base_color() else {
            withhold("its material states no color in the color domain");
            continue;
        };
        let targets = ir
            .model
            .occurrences
            .iter()
            .filter(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .is_some_and(|object| object.as_str() == link)
                    && !crate::product::is_array_copy(occurrence, parents)
            })
            .map(|occurrence| occurrence.id.clone())
            .collect::<Vec<_>>();
        if targets.is_empty() {
            withhold("the product structure places no occurrence of the link");
            continue;
        }
        charge_images(
            &mut losses,
            &provider.name,
            "ShapeMaterial",
            usize::from(material.has_image()),
            property_record_provenance(property),
        );
        let provider_key = provider_identity_key(&provider.name);
        let appearance = override_appearance_id(&provider_key)?;
        ir.model.appearances.push(Appearance {
            id: appearance.clone(),
            name: Some(format!("{} link material", provider.name)),
            asset_guid: material.uuid(),
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: Some("FCStd ViewProviderLink ShapeMaterial".into()),
            category: None,
            base_color: Some(color),
            textures: Vec::new(),
            properties: material.properties(),
        });
        for (index, occurrence) in targets.into_iter().enumerate() {
            ir.model.appearance_bindings.push(AppearanceBinding {
                id: binding_id(format_args!(
                    "fcstd:appearance:binding#link-material:{provider_key}:{index}"
                ))?,
                target: AppearanceTarget::Occurrence(occurrence).into(),
                appearance: appearance.clone(),
                precedence: Some(AppearancePrecedence::Outer),
                source_entity_id: Some(link.to_owned()),
                visible: None,
                channels: BTreeMap::new(),
                native_ref: None,
            });
        }
    }
    gui.losses.extend(losses);
    Ok(())
}

/// Reports an override of single elements of a link: a true entry of
/// `OverrideMaterialList`, or a stored `OverrideColorList`.
fn charge_element_overrides(
    losses: &mut Vec<LossNote>,
    provider_name: &str,
    stored: &HashMap<&str, &GuiPropertyRecord>,
) {
    let materials = typed(stored, "OverrideMaterialList", "App::PropertyBoolList")
        .filter(|property| value(property, "BoolList").is_some_and(|bits| bits.contains('1')));
    let colors = typed(stored, "OverrideColorList", "App::PropertyColorList")
        .filter(|property| !property.side_entries.is_empty());
    for property in [materials, colors].into_iter().flatten() {
        push_gui_appearance_loss(
            losses,
            FreecadLossCode::AppearanceLinkOverrideNotTransferred,
            format_args!(
                "FCStd object {provider_name} {} overrides single elements of its linked object; the list stays native",
                property.name
            ),
            property_record_provenance(property),
        );
    }
}

fn typed<'g>(
    stored: &HashMap<&str, &'g GuiPropertyRecord>,
    name: &str,
    type_name: &str,
) -> Option<&'g GuiPropertyRecord> {
    stored
        .get(name)
        .copied()
        .filter(|property| property.type_name == type_name)
}

fn value<'g>(property: &'g GuiPropertyRecord, tag: &str) -> Option<&'g str> {
    property
        .values
        .first()
        .filter(|value| value.tag == tag)?
        .attributes
        .get("value")
        .map(String::as_str)
}

fn override_appearance_id(provider: &IdentityKey) -> Result<AppearanceId, CodecError> {
    AppearanceId::mint(format!("fcstd:appearance:link-material#{provider}"))
        .map_err(CodecError::malformed)
}
