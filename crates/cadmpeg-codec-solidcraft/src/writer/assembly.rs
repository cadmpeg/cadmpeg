// SPDX-License-Identifier: Apache-2.0
//! Assembly presentation records.

use std::collections::BTreeMap;

use cadmpeg_core::json;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use serde_json::{Map, Value};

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
    use cadmpeg_ir::appearance::{Appearance, AppearanceBinding};
    use cadmpeg_ir::topology::Color;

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
