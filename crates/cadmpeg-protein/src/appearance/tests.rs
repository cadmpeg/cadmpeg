// SPDX-License-Identifier: Apache-2.0

mod catalog;

fn distance_record(unit: u32, value: f64) -> crate::DecodedRecord {
    crate::DecodedRecord {
        ordinal: 0,
        logical_offset: 0,
        schema: "TestSchema".into(),
        guid: String::new(),
        base: String::new(),
        asset_lib_id: String::new(),
        properties: std::collections::BTreeMap::from([(
            "test_Depth".to_owned(),
            crate::property::DecodedProperty {
                value_offset: 0,
                content: crate::property::PropertyContent::Value {
                    value: crate::property::PropertyValue::Distance {
                        unit,
                        value: cadmpeg_ir::scalar::FiniteReal::new(value)
                            .expect("finite source distance"),
                    },
                    connections: Vec::new(),
                },
            },
        )]),
    }
}

/// The three length tags of the Distance quantity class each convert to
/// the IR's millimetres. `0x200e` is millimetre, not centimetre.
#[test]
fn distance_tags_convert_to_millimetres() {
    for (unit, value, expected) in [(0x2016, 1.0, 25.4), (0x200e, 0.5, 0.5), (0x200d, 0.5, 5.0)] {
        let record = distance_record(unit, value);
        assert_eq!(
            super::distance_property(&record, "Depth")
                .map(|value| value.map(cadmpeg_ir::scalar::Length::get)),
            Ok(Some(expected))
        );
    }
}

#[test]
fn unknown_texture_distance_unit_states_no_scale() {
    let mut record = distance_record(0x0002_1008, 7.0);
    record.schema = "UnifiedBitmapSchema".into();
    record.properties = std::collections::BTreeMap::from([(
        "texture_RealWorldScaleX".into(),
        record
            .properties
            .remove("test_Depth")
            .expect("fixture has a distance"),
    )]);
    let super::TextureAssetResult::Usable {
        texture,
        untyped_distances,
    } = super::texture_asset(&record).unwrap()
    else {
        panic!("texture is usable");
    };
    assert_eq!(untyped_distances, 1);
    assert_eq!(texture.mapping.real_world_scale_x, None);
}

fn float_record(schema: &str, suffix: &str, value: f64) -> crate::DecodedRecord {
    let mut record = distance_record(0x200e, 1.0);
    record.schema = schema.into();
    record.properties = std::collections::BTreeMap::from([(
        format!("test_{suffix}"),
        crate::property::DecodedProperty {
            value_offset: 0,
            content: crate::property::PropertyContent::Value {
                value: crate::property::PropertyValue::Float(
                    cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite source float"),
                ),
                connections: Vec::new(),
            },
        },
    )]);
    record
}

#[test]
fn stated_mapping_values_are_marked_inferred() {
    let record = float_record("UnifiedBitmapSchema", "WAngle", 90.0);
    let super::TextureAssetResult::Usable {
        texture: texture, ..
    } = super::texture_asset(&record).unwrap()
    else {
        panic!("texture is usable");
    };
    let mapping = texture.mapping;
    assert!(
        (mapping.rotation.expect("rotation").get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12
    );
    let id = cadmpeg_ir::ids::AppearanceId::mint("test:protein:appearance#0").unwrap();
    let appearance = cadmpeg_ir::appearance::Appearance {
        id: id.clone(),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        properties: std::collections::BTreeMap::new(),
        textures: vec![cadmpeg_ir::appearance::TextureRef::new(
            cadmpeg_ir::appearance::TextureAssetId::Guid(cadmpeg_core::nonblank_literal!("guid")),
            "generic_diffuse".into(),
            "UnifiedBitmapSchema".into(),
            mapping,
        )],
    };
    let mut builder = cadmpeg_ir::AnnotationBuilder::new();
    super::mark_mappings_inferred(&mut builder, &appearance).unwrap();
    let annotations = builder.build();
    let fields = annotations.exactness()[id.as_str()].fields();
    assert_eq!(
        fields
            .iter()
            .map(|(field, exactness)| (field.as_str(), *exactness))
            .collect::<Vec<_>>(),
        [(
            "textures[0].mapping.rotation",
            cadmpeg_ir::Exactness::Inferred
        )]
    );
}

#[test]
fn a_texture_keeps_its_readable_values_when_one_distance_unit_is_unknown() {
    let mut texture = distance_record(0x0002_1008, 7.0);
    texture.schema = "UnifiedBitmapSchema".into();
    texture.guid = "texture".into();
    let distance = texture.properties.remove("test_Depth").unwrap();
    texture
        .properties
        .insert("texture_RealWorldOffsetX".into(), distance);
    let mut asset = float_record("GenericSchema", "Glossiness", 0.5);
    asset.guid = "asset".into();
    asset.properties.insert(
        "generic_diffuse".into(),
        crate::property::DecodedProperty {
            value_offset: 0,
            content: crate::property::PropertyContent::Value {
                value: crate::property::PropertyValue::Float(
                    cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                ),
                connections: vec!["texture".into()],
            },
        },
    );
    let records = [texture, asset];
    let catalog =
        super::appearance_catalog(records.iter().map(|record| ((), record)), |(), record| {
            Ok(cadmpeg_ir::ids::AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("test", "protein", "appearance"),
                cadmpeg_ir::ids::IdentityKey::encode_key_text(&record.guid),
            ))
        })
        .unwrap();
    assert_eq!(catalog.untyped_distances, 1);
    assert_eq!(catalog.appearances[0].textures.len(), 1);
}
