// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::Color;

use super::{bind, NamedOccurrences, OccurrenceAppearance, OccurrenceAppearances, Unstated};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const CARRIER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#1";
const MATERIAL: &str = "11111111-2222-3333-4444-555555555555";
const RED: &str = "00000000-2222-3333-4444-555555555555";

fn appearance(visual: &str, red: f64) -> Appearance {
    Appearance {
        id: AppearanceId::mint(format!("test:model:appearance#{visual}"))
            .expect("identity grammar"),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: Some(visual.into()),
        physical_token: None,
        schema: None,
        category: None,
        base_color: Color::new(red, 0.25, 0.25, 1.0),
        properties: BTreeMap::default(),
        textures: Vec::new(),
    }
}

/// The binding that replaces that of the material keeps what identifies the
/// body, and the body takes the colour of the occurrence.
#[test]
fn a_binding_for_every_instance_keeps_the_source_entity_and_channels() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("synthetic cube");
    let body = ir.geometry.bodies[0].id.clone();
    let (material, red) = (appearance(MATERIAL, 0.5), appearance(RED, 1.0));
    ir.geometry.bodies[0].color = material.base_color;
    let channels = BTreeMap::from([(
        cadmpeg_core::nonblank_literal!("Appearance"),
        "channel".to_owned(),
    )]);
    ir.model.appearance_bindings = vec![AppearanceBinding {
        id: "test:model:appearance-binding#1"
            .to_owned()
            .try_into()
            .expect("identity grammar"),
        target: AppearanceTarget::Body(body.clone()).into(),
        appearance: material.id.clone(),
        precedence: None,
        source_entity_id: Some("0_985".to_owned()),
        visible: None,
        channels: channels.clone(),
        native_ref: None,
    }];
    ir.model.appearances = vec![material, red.clone()];
    let component =
        ProductDefinitionId::mint("test:model:product-definition#component").expect("identity");
    let mut definition = ProductDefinition::new(component.clone(), Storage::Embedded);
    definition.bodies.push(body.clone());
    ir.model.product_definitions = vec![definition];
    let mut occurrence = Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#1").expect("identity"),
        component,
        None,
    );
    occurrence.native_ref =
        Some(cadmpeg_ir::ids::Identity::new(CARRIER.to_owned()).expect("identity"));
    ir.model.occurrences = vec![occurrence];

    let appearances = OccurrenceAppearances {
        set: vec![OccurrenceAppearance {
            stream: STREAM.to_owned(),
            entity: 600,
            occurrences: NamedOccurrences::Path(vec![1]),
            visual: RED.to_owned().try_into().expect("visual token"),
        }],
        ..OccurrenceAppearances::default()
    };
    let unstated = crate::test_support::with_decode_context(|ctx| {
        bind(
            ctx,
            &mut ir,
            &BTreeMap::new(),
            &HashMap::from([(CARRIER, (STREAM, 1))]),
            &appearances,
        )
    })
    .expect("bind the occurrence appearance");

    assert_eq!(unstated, Unstated::default());
    let [binding] = ir.model.appearance_bindings.as_slice() else {
        panic!("one binding")
    };
    assert_eq!(binding.target, AppearanceTarget::Body(body).into());
    assert_eq!(binding.appearance, red.id);
    assert_eq!(binding.source_entity_id.as_deref(), Some("0_985"));
    assert_eq!(binding.channels, channels);
    assert_eq!(ir.geometry.bodies[0].color, red.base_color);
}
