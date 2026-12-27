// SPDX-License-Identifier: Apache-2.0
//! The display state an object's bodies and meshes do not hold: the colour,
//! visibility, and name of a curve, surface, or point that no topology uses,
//! and the layer of every object.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::ids::{AppearanceId, IdentityKey, LayerId};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::queries::carrier_display::{CarrierRef, UsedCarriers, WireCarriers};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use super::ObjectDisplay;
use crate::loss::RhinoLossCode;
use crate::presentation::LayerKey;
use crate::settings::LayerRecord;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ObjectPresentation {
    pub(super) display: ObjectDisplay,
    pub(super) layer_index: Option<i32>,
}

/// The presentation of each decoded object under its record key.
pub(super) type ObjectPresentations = HashMap<String, ObjectPresentation>;

/// The presentation of the object that an entity comes from. The key of the
/// entity is the key of the object, or that key and a suffix after a full stop.
fn presentation_of<'p>(
    objects: &'p ObjectPresentations,
    entity: &str,
) -> Option<&'p ObjectPresentation> {
    let (_, mut key) = entity.strip_prefix("rhino:object:")?.split_once('#')?;
    loop {
        if let Some(presentation) = objects.get(key) {
            return Some(presentation);
        }
        key = key.rsplit_once('.')?.0;
    }
}

pub(super) fn state(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    layers: &[LayerRecord],
    objects: &ObjectPresentations,
) -> Result<Vec<LossNote>, CodecError> {
    let mut on_layer: BTreeMap<i32, Vec<PresentationItem>> = BTreeMap::new();
    let mut place = |presentation: &ObjectPresentation, item: PresentationItem| {
        if let Some(index) = presentation.layer_index {
            on_layer.entry(index).or_default().push(item);
        }
    };

    let mut bodies = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<Vec<_>>();
    bodies.sort_unstable();
    for body in bodies {
        if let Some(presentation) = presentation_of(objects, body.as_str()) {
            place(presentation, PresentationItem::Body { body: body.clone() });
        }
    }
    for tessellation in &ir.model.tessellations {
        if matches!(tessellation.of, Meshed::Definition { .. }) {
            if let Some(presentation) = presentation_of(objects, tessellation.id.as_str()) {
                place(
                    presentation,
                    PresentationItem::Tessellation {
                        tessellation: tessellation.id.clone(),
                    },
                );
            }
        }
    }

    let used = UsedCarriers::of(&ir.geometry, WireCarriers::OfTheBody);
    let carriers = CarrierRef::all(&ir.geometry)
        .filter(|(carrier, _)| !used.contains(*carrier))
        .filter_map(|(carrier, _)| {
            let id = match carrier {
                CarrierRef::Curve(id) => id.as_str(),
                CarrierRef::Surface(id) => id.as_str(),
                CarrierRef::Point(id) => id.as_str(),
            };
            Some((carrier, presentation_of(objects, id)?))
        });
    let mut appearances = BTreeMap::new();
    let mut bindings = Vec::new();
    let mut attributes = Vec::new();
    let mut hidden_without_color = 0_usize;
    for (carrier, presentation) in carriers {
        place(presentation, carrier.presentation_item());
        let display = &presentation.display;
        if let Some(name) = &display.name {
            ctx.charge_entities(1, "rhino_object_presentation")?;
            attributes.push(carrier.name_attribute(
                &cadmpeg_ir::identity_namespace!("rhino", "model", "attribute"),
                name,
            ));
        }
        let Some(color) = display.color else {
            if display.visible == Some(false) {
                hidden_without_color += 1;
            }
            continue;
        };
        let appearance = appearance_id(color);
        if !appearances.contains_key(&appearance) {
            ctx.charge_entities(1, "rhino_object_presentation")?;
            appearances.insert(appearance.clone(), color);
        }
        ctx.charge_entities(1, "rhino_object_presentation")?;
        bindings.push(carrier.binding(
            &cadmpeg_ir::identity_namespace!("rhino", "model", "appearance-binding"),
            appearance,
            display.visible,
        ));
    }

    let presentation_layers = presentation_layers(ctx, layers, on_layer)?;
    ir.model.appearances.extend(
        appearances
            .into_iter()
            .map(|(id, color)| Appearance::of_color(id, "rhino_object_color", color)),
    );
    ir.model.appearance_bindings.extend(bindings);
    ir.model.attributes.extend(attributes);
    ir.model.presentation_layers.extend(presentation_layers);

    let mut losses = Vec::new();
    if hidden_without_color > 0 {
        losses.push(RhinoLossCode::FreeGeometryVisibilityNotStated.note(format_args!(
            "{hidden_without_color} hidden curve, surface, or point carrier(s) have no display colour, so no appearance binding states their visibility"
        )));
    }
    Ok(losses)
}

fn presentation_layers(
    ctx: &DecodeContext<'_>,
    layers: &[LayerRecord],
    mut on_layer: BTreeMap<i32, Vec<PresentationItem>>,
) -> Result<Vec<PresentationLayer>, CodecError> {
    let mut index_counts = HashMap::<i32, usize>::new();
    for layer in layers {
        *index_counts.entry(layer.index).or_default() += 1;
    }
    let keys = crate::presentation::layer_keys(layers);
    let layer_id = |key: &LayerKey| {
        LayerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "model", "layer"),
            IdentityKey::encode_key_text(&key.key),
        ))
    };
    let by_uuid = keys
        .iter()
        .filter_map(|key| Some((key.uuid?, layer_id(key))))
        .collect::<HashMap<_, _>>();
    let mut stated = Vec::new();
    for (layer, key) in layers.iter().zip(&keys) {
        ctx.charge_entities(1, "rhino_object_presentation")?;
        let items = if index_counts.get(&layer.index).copied() == Some(1) {
            on_layer.remove(&layer.index).unwrap_or_default()
        } else {
            Vec::new()
        };
        stated.push(PresentationLayer {
            parent: layer
                .hierarchy
                .as_ref()
                .and_then(|hierarchy| by_uuid.get(&hierarchy.parent_id))
                .cloned(),
            description: layer.description.clone(),
            visible: Some(layer.visible),
            items: items.into_iter().map(Into::into).collect(),
            native_ref: cadmpeg_ir::native::native_record_id(key.record_id()),
            ..PresentationLayer::new(layer_id(key), layer.name.clone())
        });
    }
    Ok(stated)
}

fn appearance_id(color: Color) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "model", "appearance"),
        IdentityKey::encode_key_text(&format!(
            "color-{:x}-{:x}-{:x}-{:x}",
            color.r().to_bits(),
            color.g().to_bits(),
            color.b().to_bits(),
            color.a().to_bits()
        )),
    )
}

#[cfg(test)]
mod tests;
