// SPDX-License-Identifier: Apache-2.0

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::tessellation::Meshed;

use crate::brep::ShapePayloadMeta;
use crate::gui::Graph;
use crate::native::{parse_bool, PropertyRecord, ValueRecord};

pub(crate) fn project(
    ir: &mut CadIr,
    gui: &Graph,
    properties: &[PropertyRecord],
    payloads: &[ShapePayloadMeta],
    parents: &HashMap<OccurrenceId, OccurrenceId>,
) {
    let providers = gui
        .providers
        .iter()
        .filter_map(|provider| {
            provider
                .object
                .as_ref()
                .map(|object| (provider.id.as_str(), object.as_str()))
        })
        .collect::<HashMap<_, _>>();
    let mut visible = gui
        .properties
        .iter()
        .filter(|property| {
            property.name == "Visibility" && property.type_name == "App::PropertyBool"
        })
        .filter_map(|property| {
            let object = providers.get(property.owner.as_str())?;
            Some((*object, stored_bool(&property.values)?))
        })
        .collect::<HashMap<_, _>>();
    let hidden_objects = application_hidden(properties, &visible);
    hide_shapes(ir, properties, payloads, &hidden_objects);
    visible.extend(hidden_objects.into_iter().map(|object| (object, false)));

    for occurrence in ir
        .model
        .occurrences
        .iter_mut()
        .filter(|occurrence| !crate::product::is_array_copy(occurrence, parents))
    {
        if occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .and_then(|object| visible.get(object))
            == Some(&false)
        {
            occurrence.visible = Some(false);
        }
    }
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect::<HashMap<_, _>>();
    let mut own_definitions = HashSet::new();
    let mut shown_by_link = HashSet::new();
    let mut own = HashMap::new();
    for occurrence in &ir.model.occurrences {
        let Some(definition) = definitions.get(occurrence.prototype.as_str()) else {
            continue;
        };
        let Some(object) = definition
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
        else {
            continue;
        };
        if occurrence
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            == Some(object)
        {
            own_definitions.insert(definition.id.as_str());
            own.entry(object).or_insert(occurrence.id.as_str());
        } else if occurrence.visible != Some(false) {
            shown_by_link.insert(definition.id.as_str());
        }
    }
    let shared_bodies = own_definitions
        .intersection(&shown_by_link)
        .filter_map(|id| {
            let definition = definitions[id];
            (definition
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .and_then(|object| visible.get(object))
                == Some(&false))
            .then_some(definition)
        })
        .flat_map(|definition| definition.bodies.iter())
        .collect::<HashSet<_>>();
    for body in &mut ir.geometry.bodies {
        if shared_bodies.contains(&body.id) {
            body.visible = None;
        }
    }
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| (occurrence.id.as_str(), occurrence))
        .collect::<HashMap<_, _>>();
    let hidden = |id: &str| {
        let mut current = occurrences.get(id).copied();
        let mut seen = HashSet::new();
        while let Some(occurrence) = current {
            if !seen.insert(&occurrence.id) {
                break;
            }
            if occurrence.visible == Some(false) {
                return true;
            }
            current = parents
                .get(&occurrence.id)
                .and_then(|parent| occurrences.get(parent.as_str()))
                .copied();
        }
        false
    };
    for mesh in &mut ir.model.tessellations {
        let Some(source) = &mesh.source_object else {
            continue;
        };
        let is_hidden = if source.instance_path.is_empty() {
            visible.get(source.object_id.as_str()) == Some(&false)
                || own
                    .get(source.object_id.as_str())
                    .is_some_and(|id| hidden(id))
        } else {
            source.instance_path.first().is_some_and(|id| hidden(id))
                || source.instance_path.iter().skip(1).any(|id| {
                    occurrences
                        .get(id.as_str())
                        .is_some_and(|occurrence| occurrence.visible == Some(false))
                })
        };
        if let Meshed::Definition { visible, .. } = &mut mesh.of {
            if is_hidden {
                *visible = Some(false);
            }
        }
    }
}

fn stored_bool(values: &[ValueRecord]) -> Option<bool> {
    let value = values.first().filter(|value| value.tag == "Bool")?;
    parse_bool(value.attributes.get("value")?)
}

/// The objects that no view provider gives a visibility and whose own
/// `Visibility` property is false.
fn application_hidden<'p>(
    properties: &'p [PropertyRecord],
    provided: &HashMap<&str, bool>,
) -> HashSet<&'p str> {
    properties
        .iter()
        .filter(|property| {
            property.name == "Visibility"
                && property.type_name == "App::PropertyBool"
                && !provided.contains_key(property.owner.as_str())
                && stored_bool(property.values()) == Some(false)
        })
        .map(|property| property.owner.as_str())
        .collect()
}

/// Hides the bodies of the `Shape` of each object in `objects`.
fn hide_shapes(
    ir: &mut CadIr,
    properties: &[PropertyRecord],
    payloads: &[ShapePayloadMeta],
    objects: &HashSet<&str>,
) {
    if objects.is_empty() {
        return;
    }
    let shapes = properties
        .iter()
        .filter(|property| property.name == "Shape" && objects.contains(property.owner.as_str()))
        .map(|property| property.id.as_str())
        .collect::<HashSet<_>>();
    let hidden = crate::gui::shape_index::select_shape_bodies(
        ir,
        payloads
            .iter()
            .filter(|payload| shapes.contains(payload.property.as_str()))
            .map(|payload| payload.id.as_str()),
    )
    .into_iter()
    .collect::<HashSet<_>>();
    for body in &mut ir.geometry.bodies {
        if hidden.contains(&body.id) {
            body.visible = Some(false);
        }
    }
}
