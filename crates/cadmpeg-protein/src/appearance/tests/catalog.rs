// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;

use super::super::{appearance_catalog, AppearanceCatalog};
use crate::property::{DecodedProperty, PropertyContent, PropertyValue};
use crate::DecodedRecord;

fn property(id: &str, value: PropertyValue) -> (String, DecodedProperty) {
    (
        id.to_owned(),
        DecodedProperty {
            value_offset: 0,
            content: PropertyContent::Value {
                value,
                connections: Vec::new(),
            },
        },
    )
}

fn color(id: &str, components: [f64; 4]) -> (String, DecodedProperty) {
    let components = components.map(|value| FiniteReal::new(value).expect("finite"));
    property(id, PropertyValue::Color(components))
}

fn record(schema: &str, properties: BTreeMap<String, DecodedProperty>) -> DecodedRecord {
    DecodedRecord {
        ordinal: 0,
        logical_offset: 0,
        schema: schema.to_owned(),
        guid: "appearance".to_owned(),
        base: "Prism-001".to_owned(),
        asset_lib_id: String::new(),
        properties,
    }
}

fn catalog(record: &DecodedRecord) -> AppearanceCatalog {
    appearance_catalog([((), record)].into_iter(), |(), _| {
        Ok(AppearanceId::mint("test:protein:appearance#0").expect("valid identity"))
    })
    .expect("the record has named properties")
}

fn base_color(record: &DecodedRecord) -> Option<Color> {
    catalog(record).appearances[0].base_color
}

#[test]
fn schema_primary_colour_wins_over_rival_colour_members() {
    for (schema, primary_id) in [
        ("GenericSchema", "generic_diffuse"),
        ("MetalSchema", "metal_color"),
        ("MetallicPaintSchema", "metallicpaint_base_color"),
        ("PlasticVinylSchema", "plasticvinyl_color"),
        ("PrismLayeredSchema", "layered_diffuse"),
        ("PrismMetalSchema", "metal_f0"),
        ("PrismOpaqueSchema", "opaque_albedo"),
        ("PrismTransparentSchema", "transparent_color"),
        ("PrismWoodSchema", "surface_albedo"),
    ] {
        let mut properties = BTreeMap::from([
            color("common_Tint_color", [0.75, 0.75, 0.75, 1.0]),
            color("surface_albedo", [0.5, 0.5, 0.5, 1.0]),
            property("common_Tint_toggle", PropertyValue::Boolean(false)),
        ]);
        properties.extend([color(primary_id, [0.125, 0.25, 0.375, 1.0])]);
        assert_eq!(
            base_color(&record(schema, properties)).map(Color::g),
            Some(0.25),
            "{schema} selects {primary_id}"
        );
    }
}

#[test]
fn enabled_common_tint_replaces_the_schema_primary_colour() {
    let properties = BTreeMap::from([
        color("opaque_albedo", [0.125, 0.25, 0.375, 1.0]),
        color("surface_albedo", [0.5, 0.5, 0.5, 1.0]),
        color("common_Tint_color", [0.75, 0.625, 0.5, 1.0]),
        property("common_Tint_toggle", PropertyValue::Boolean(true)),
    ]);
    assert_eq!(
        base_color(&record("PrismOpaqueSchema", properties)).map(Color::g),
        Some(0.625)
    );
}

#[test]
fn a_colour_outside_the_unit_interval_is_no_colour() {
    let diffuse = |red| {
        record(
            "GenericSchema",
            [color("generic_diffuse", [red, 0.25, 1.0, 1.0])].into(),
        )
    };
    assert_eq!(base_color(&diffuse(0.0)), Color::new(0.0, 0.25, 1.0, 1.0));
    for invalid in [1.0 + f64::EPSILON, -f64::EPSILON] {
        assert_eq!(base_color(&diffuse(invalid)), None);
    }
}

#[test]
fn a_transparency_outside_the_unit_interval_is_named_and_not_applied() {
    let glass = |transparency| {
        let transparency = FiniteReal::new(transparency).expect("finite");
        record(
            "GenericSchema",
            BTreeMap::from([
                color("generic_diffuse", [0.125, 0.25, 0.375, 1.0]),
                property("generic_transparency", PropertyValue::Float(transparency)),
            ]),
        )
    };
    let stated = catalog(&glass(0.75));
    assert_eq!(stated.appearances[0].base_color.map(Color::a), Some(0.25));
    assert!(stated.invalid_transparencies.is_empty());
    for invalid in [-0.25, 1.25] {
        let refused = catalog(&glass(invalid));
        assert_eq!(refused.appearances[0].base_color.map(Color::a), Some(1.0));
        assert_eq!(refused.invalid_transparencies, ["appearance"]);
    }
}
