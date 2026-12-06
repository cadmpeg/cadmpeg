// SPDX-License-Identifier: Apache-2.0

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

fn texture_for_test(
    record: &crate::DecodedRecord,
) -> Result<super::TextureAssetResult, cadmpeg_core::CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )?;
    super::texture_asset(&ctx, record)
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

/// A Distance whose tag names a quantity other than length has no
/// millimetre reading and must not be silently taken as one.
#[test]
fn a_non_length_distance_tag_yields_no_value() {
    let record = distance_record(0x0002_1008, 1.0);
    assert_eq!(
        super::distance_property(&record, "Depth"),
        Err(super::DistanceError::UnknownUnit(0x0002_1008))
    );
}

#[test]
fn unknown_texture_distance_unit_has_no_usable_texture_or_zero_scale() {
    let mut record = distance_record(0x0002_1008, 7.0);
    record.schema = "UnifiedBitmapSchema".into();
    record.properties = std::collections::BTreeMap::from([(
        "texture_RealWorldScaleX".into(),
        record
            .properties
            .remove("test_Depth")
            .expect("fixture has a distance"),
    )]);
    assert!(matches!(
        texture_for_test(&record),
        Ok(super::TextureAssetResult::UnknownDistanceUnit { count: 1 })
    ));
}

#[test]
fn numerical_audit_distance_conversion_rejects_nonfinite_results() {
    for (unit, value) in [
        (0x2016, 1.0e308),
        (0x200d, f64::MAX),
        (0x200e, f64::INFINITY),
        (0x200e, f64::NAN),
    ] {
        let Some(value) = cadmpeg_ir::scalar::FiniteReal::new(value) else {
            assert!(
                !value.is_finite(),
                "source is refused before constructing a distance"
            );
            continue;
        };
        let record = distance_record(unit, value.get());
        assert_eq!(
            super::distance_property(&record, "Depth"),
            Err(super::DistanceError::NonFinite)
        );
    }
    for schema in ["UnifiedBitmapSchema", "BumpMapSchema"] {
        for suffix in [
            "RealWorldOffsetX",
            "RealWorldOffsetY",
            "RealWorldScaleX",
            "RealWorldScaleY",
            "bumpmap_Depth",
        ] {
            if schema != "BumpMapSchema" && suffix == "bumpmap_Depth" {
                continue;
            }
            let mut record = distance_record(0x2016, 1.0e308);
            record.schema = schema.into();
            let property = record
                .properties
                .remove("test_Depth")
                .expect("the synthetic record carries test_Depth");
            record.properties.insert(suffix.into(), property);
            assert!(texture_for_test(&record).is_err(), "{schema} {suffix}");
        }
    }
}

/// A texture record of `schema` that states the float `value` under `suffix`.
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

/// Mapping and bump floats refuse non-finite source values before construction.
#[test]
fn a_non_finite_texture_float_property_is_refused() {
    for suffix in [
        "UOffset",
        "VOffset",
        "UScale",
        "VScale",
        "WAngle",
        "bumpmap_NormalScale",
    ] {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                cadmpeg_ir::scalar::FiniteReal::new(value).is_none(),
                "{suffix} {value} is refused before constructing the property"
            );
        }
        let finite = float_record("BumpMapSchema", suffix, 0.5);
        assert!(texture_for_test(&finite).is_ok(), "{suffix}");
    }
}

#[test]
fn texture_optional_properties_are_present_only_when_stated() {
    let record = float_record("BumpMapSchema", "bumpmap_NormalScale", 0.0);
    let super::TextureAssetResult::Usable(texture) = texture_for_test(&record).unwrap() else {
        panic!("texture is usable");
    };
    assert_eq!(texture.mapping.map_channel, None);
    assert_eq!(texture.mapping.uvw_source, None);
    assert_eq!(texture.mapping.real_world_offset_x, None);
    assert_eq!(texture.mapping.real_world_scale_x, None);
    assert_eq!(texture.mapping.u_offset, None);
    assert_eq!(texture.mapping.v_scale, None);
    assert_eq!(texture.mapping.rotation, None);
    assert_eq!(texture.mapping.repeat_u, None);
    let bump = texture.bump.unwrap();
    assert_eq!(bump.depth, None);
    assert_eq!(bump.normal_scale.unwrap().get(), 0.0);
}

#[test]
fn stated_mapping_values_are_marked_inferred() {
    let record = float_record("UnifiedBitmapSchema", "WAngle", 90.0);
    let super::TextureAssetResult::Usable(texture) = texture_for_test(&record).unwrap() else {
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
        textures: vec![cadmpeg_ir::appearance::TextureRef {
            asset_guid: cadmpeg_ir::appearance::TextureAssetId::Guid(
                cadmpeg_core::nonblank_literal!("guid"),
            ),
            slot: "generic_diffuse".into(),
            schema: "UnifiedBitmapSchema".into(),
            paths: Vec::new(),
            urn: None,
            mapping,
            bump: None,
        }],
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
