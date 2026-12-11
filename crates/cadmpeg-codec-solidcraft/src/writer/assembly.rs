// SPDX-License-Identifier: Apache-2.0
//! Assembly presentation records.

use std::collections::BTreeMap;

use cadmpeg_core::json;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use serde_json::{Map, Value};

pub(super) struct AssemblyPlan {
    pub components: BTreeMap<cadmpeg_ir::ids::ProductDefinitionId, u64>,
    pub occurrences: BTreeMap<cadmpeg_ir::ids::OccurrenceId, u64>,
    pub component_records: Vec<Value>,
    pub occurrence_records: Vec<Value>,
}

impl AssemblyPlan {
    pub(super) fn build(ir: &CadIr) -> Result<Self, cadmpeg_core::CodecError> {
        let root = ir
            .model
            .product_definitions
            .iter()
            .find(|product| product.is_root())
            .map(|product| &product.id)
            .or_else(|| ir.design.scopes.first().map(|scope| &scope.definition))
            .or_else(|| {
                ir.model
                    .product_definitions
                    .first()
                    .map(|product| &product.id)
            });
        let mut components = BTreeMap::new();
        if let Some(root) = root {
            components.insert(root.clone(), 0);
        }
        for product in &ir.model.product_definitions {
            if Some(&product.id) != root {
                components.insert(
                    product.id.clone(),
                    cadmpeg_core::decode::u64_from_index(components.len()),
                );
            }
        }
        let mut owners = BTreeMap::new();
        for product in &ir.model.product_definitions {
            let Some(&owner) = components.get(&product.id) else {
                continue;
            };
            for occurrence in &product.occurrences {
                owners.insert(occurrence.clone(), owner);
            }
        }
        let mut occurrences = BTreeMap::new();
        let mut occurrence_records = Vec::new();
        for occurrence in &ir.model.occurrences {
            if occurrence.suppressed == Some(true)
                || occurrence.visible == Some(false)
                || !occurrence.overrides.is_empty()
            {
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "unsupported occurrence state".into(),
                ));
            }
            let Some(&parent) = owners.get(&occurrence.id) else {
                if Some(&occurrence.prototype) == root {
                    continue;
                }
                return Err(cadmpeg_core::CodecError::NotImplemented(
                    "occurrence has no owner".into(),
                ));
            };
            let component = *components.get(&occurrence.prototype).ok_or_else(|| {
                cadmpeg_core::CodecError::NotImplemented("occurrence prototype missing".into())
            })?;
            let id = cadmpeg_core::decode::u64_from_index(occurrences.len() + 1);
            occurrences.insert(occurrence.id.clone(), id);
            let rows = occurrence.transform.unwrap_or_default().affine_rows();
            let matrix = [0, 1, 2, 3].map(|column| {
                [
                    rows[0][column],
                    rows[1][column],
                    rows[2][column],
                    if column == 3 { 1.0 } else { 0.0 },
                ]
            });
            let grounded = ir
                .design
                .scopes
                .iter()
                .filter_map(|scope| scope.occurrences.get(&occurrence.id))
                .any(|state| state.grounded == Some(true));
            occurrence_records.push(json!({"id": id, "component": component, "parent": parent, "name": occurrence.name.as_deref().unwrap_or("Occurrence"), "transform": matrix, "grounded": grounded}));
        }
        let component_records = ir.model.product_definitions.iter().filter_map(|product| {
            let id = *components.get(&product.id)?;
            if id == 0 { return None; }
            let parent = ir.model.occurrences.iter().find(|occurrence| occurrence.prototype == product.id).and_then(|occurrence| owners.get(&occurrence.id)).copied().unwrap_or(0);
            Some(json!({"id": id, "name": product.label.as_deref().or(product.source_name.as_deref()).unwrap_or("Component"), "parent": parent}))
        }).collect();
        Ok(Self {
            components,
            occurrences,
            component_records,
            occurrence_records,
        })
    }
}

pub(super) fn joint_record(
    joint: &cadmpeg_ir::design::ops::shared::Joint,
    id: u64,
    name: &str,
    plan: &AssemblyPlan,
) -> Result<Value, cadmpeg_core::CodecError> {
    use cadmpeg_ir::design::construction::{FrameAxis, InputReference};
    use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind, JointMotion};
    use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
    let fail = || cadmpeg_core::CodecError::NotImplemented("unsupported joint".into());
    let JointKind::Motion {
        motion,
        axes,
        limits,
        drives,
        offset,
    } = &joint.kind
    else {
        return Err(fail());
    };
    if axes.is_some() || !limits.is_empty() || !drives.is_empty() {
        return Err(fail());
    }
    let kind = match motion {
        JointMotion::Rigid => "rigid",
        JointMotion::Ball => "ball",
        JointMotion::Revolute { axis: FrameAxis::Z } => "revolute",
        JointMotion::Slider { axis: FrameAxis::Z } => "slider",
        JointMotion::Cylindrical { axis: FrameAxis::Z } => "cylindrical",
        _ => return Err(fail()),
    };
    let length = |v: &Option<
        cadmpeg_ir::design::dimension::Dimension<cadmpeg_ir::scalar::Length>,
    >| match v {
        None => Ok(0.0),
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(v)) => Ok(v.get()),
        _ => Err(fail()),
    };
    let angle = match &offset.angle {
        None => 0.0,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(v)) => v.get(),
        _ => return Err(fail()),
    };
    let connector = |connector: &JointConnector| -> Result<Value, cadmpeg_core::CodecError> {
        let JointConnector::Frame(frame) = connector else {
            return Err(fail());
        };
        let resolved = frame.resolved.as_ref().ok_or_else(fail)?;
        let occurrence = frame
            .inputs
            .iter()
            .find_map(|input| {
                let Some(InputReference::Picks(selection)) = &input.reference else {
                    return None;
                };
                let Picks::Named(picks) = &selection.picks else {
                    return None;
                };
                picks.as_slice().iter().find_map(|pick| {
                    let Some(PickContext::Occurrence(path)) = &pick.context else {
                        return None;
                    };
                    let StepRef::Occurrence(id) = &path.0.last()?.occurrence else {
                        return None;
                    };
                    plan.occurrences.get(id).copied()
                })
            })
            .ok_or_else(fail)?;
        let o = resolved.origin.get();
        let x = cadmpeg_ir::math::Vector3::from(resolved.x_axis);
        let z = cadmpeg_ir::math::Vector3::from(resolved.z_axis);
        Ok(
            json!({"occurrence": occurrence, "snap": {"type": "frame", "origin": [o.x,o.y,o.z], "x": [x.x,x.y,x.z], "z": [z.x,z.y,z.z]}}),
        )
    };
    Ok(
        json!({"id": id, "name": name, "kind": kind, "a": connector(&joint.connectors[0])?, "b": connector(&joint.connectors[1])?, "offset_xy": [length(&offset.x)?, length(&offset.y)?], "offset": length(&offset.z)?, "angle": angle, "flip": matches!(joint.alignment, Some(cadmpeg_ir::design::ops::shared::Alignment::Aligned))}),
    )
}

pub(super) fn body_appearances(ir: &CadIr, bodies: &BTreeMap<BodyId, String>) -> Value {
    let mut looks = Map::new();
    for binding in &ir.model.appearance_bindings {
        let AppearanceTarget::Body(id) = &binding.target.entity else {
            continue;
        };
        if binding.target.path.is_some() || binding.target.state.is_some() {
            continue;
        }
        let Some(name) = bodies.get(id) else { continue };
        let Some(appearance) = ir
            .model
            .appearances
            .iter()
            .find(|a| a.id == binding.appearance)
        else {
            continue;
        };
        let Some(color) = appearance.base_color else {
            continue;
        };
        let channels = [color.r.get(), color.g.get(), color.b.get()]
            .map(|c| cadmpeg_core::convert::truncate_f64_to_u8((c * 255.0).round()));
        let [Some(r), Some(g), Some(b)] = channels else {
            continue;
        };
        looks.insert(name.clone(), json!({"name": appearance.name.as_deref().unwrap_or("Custom"), "color": [r, g, b], "opacity": color.a.get()}));
    }
    json!({"bodies": looks})
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding};
    use cadmpeg_ir::topology::Color;
    use cadmpeg_ir::{codec::Codec, codec::DecodeOptions};
    use cadmpeg_test_support::EditableDecodeResult;
    use std::io::Cursor;

    fn assembly_ir() -> CadIr {
        let document = json!({
            "format": "solidcraft/87", "name": "Assembly", "units": "mm",
            "params": [], "features": [],
            "components": [{"id": 1, "name": "Part", "parent": 0}],
            "occurrences": [
                {"id": 1, "component": 1, "parent": 0},
                {"id": 2, "component": 1, "parent": 0}
            ],
            "assembly": {"joints": [{
                "id": 1, "name": "Joint", "kind": "rigid",
                "a": {"occurrence": 1, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}},
                "b": {"occurrence": 2, "snap": {"type": "frame", "origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, 1]}}
            }]}
        });
        let options = DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        };
        let decoded = crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
                &options,
            )
            .unwrap();
        EditableDecodeResult::from(decoded).ir().clone()
    }

    #[test]
    fn root_product_definition_precedes_scope_order() {
        let mut ir = assembly_ir();
        let root = ir
            .model
            .product_definitions
            .iter()
            .find(|product| product.is_root())
            .unwrap()
            .id
            .clone();
        let component = ir
            .model
            .product_definitions
            .iter()
            .find(|product| !product.is_root())
            .unwrap()
            .id
            .clone();
        let mut component_scope = ir.design.scopes[0].clone();
        component_scope.definition = component.clone();
        ir.design.scopes.insert(0, component_scope);

        let plan = AssemblyPlan::build(&ir).unwrap();
        assert_eq!(plan.components[&root], 0);
        assert_ne!(plan.components[&component], 0);
    }

    #[test]
    fn refuses_suppressed_hidden_and_overridden_occurrences() {
        let mut ir = assembly_ir();
        ir.model.occurrences[0].suppressed = Some(true);
        assert!(matches!(
            AssemblyPlan::build(&ir),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));

        let mut ir = assembly_ir();
        ir.model.occurrences[0].visible = Some(false);
        assert!(matches!(
            AssemblyPlan::build(&ir),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));

        let mut ir = assembly_ir();
        ir.model.occurrences[0]
            .overrides
            .push(cadmpeg_ir::products::NestedOverride {
                path: cadmpeg_ir::design::selection::OccurrencePath(Vec::new()),
                transform: None,
                suppressed: None,
                visible: None,
                representation: None,
            });
        assert!(matches!(
            AssemblyPlan::build(&ir),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn writes_body_color_and_opacity() {
        let mut ir = CadIr::empty();
        let body: BodyId = "test:model:body#1".try_into().unwrap();
        let appearance = "test:model:appearance#1".try_into().unwrap();
        ir.model.appearances.push(Appearance {
            id: appearance,
            name: Some("Red".into()),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: Some(Color::new(1.0, 0.0, 0.5, 0.75).unwrap()),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: "test:model:appearance-binding#1".try_into().unwrap(),
            target: AppearanceTarget::Body(body.clone()).into(),
            appearance: ir.model.appearances[0].id.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });
        assert_eq!(
            body_appearances(&ir, &BTreeMap::from([(body, "Body1".into())])),
            json!({"bodies": {"Body1": {"name": "Red", "color": [255, 0, 128], "opacity": 0.75}}})
        );
    }
}
