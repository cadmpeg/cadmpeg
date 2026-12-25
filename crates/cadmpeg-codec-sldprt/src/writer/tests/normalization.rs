// SPDX-License-Identifier: Apache-2.0
//! Semantic-writer normalization and neutral admission.

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

#[test]
fn normalized_appearance_bindings_remain_admissible_when_target_order_differs() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("valid cube");
    let appearance = mint::<AppearanceId>("sldprt:test:appearance#shared");
    ir.model.appearances.push(Appearance {
        id: appearance.clone(),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        properties: BTreeMap::new(),
        textures: Vec::new(),
    });
    ir.model.appearance_bindings = vec![
        AppearanceBinding {
            id: mint::<AppearanceBindingId>("sldprt:test:binding#a-face"),
            target: AppearanceTarget::Face(ir.geometry.faces[0].id.clone()).into(),
            appearance: appearance.clone(),
            precedence: None,
            source_entity_id: None,
            visible: Some(true),
            channels: BTreeMap::new(),
            native_ref: None,
        },
        AppearanceBinding {
            id: mint::<AppearanceBindingId>("sldprt:test:binding#b-body"),
            target: AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()).into(),
            appearance,
            precedence: None,
            source_entity_id: None,
            visible: Some(false),
            channels: BTreeMap::new(),
            native_ref: None,
        },
    ];
    let before = ir.model.appearance_bindings.clone();
    assert!(cadmpeg_ir::validate_neutral(&ir).unwrap().is_ok());

    crate::writer::sort_arenas(&mut ir);

    assert!(cadmpeg_ir::validate_neutral(&ir).unwrap().is_ok());
    assert_eq!(ir.model.appearance_bindings, before);
}
