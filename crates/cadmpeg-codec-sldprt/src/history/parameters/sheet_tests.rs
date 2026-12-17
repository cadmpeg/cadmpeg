//! Sheet-metal dimension name and kind tests.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;

use super::{native_parameter_is_length, sheet_thickness_name};
use crate::records::{Feature, FeatureSource};

fn record(kind: &str, class: &str, names: &[&str]) -> Feature {
    Feature {
        id: "sldprt:history:feature#1".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(1),
        ordinal: 1,
        name: "Label A".into(),
        kind: kind.into(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: names
            .iter()
            .map(|name| {
                (
                    NonBlankString::new(*name).expect("a dimension name"),
                    "1.5".to_owned(),
                )
            })
            .collect::<BTreeMap<_, _>>(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

#[test]
fn the_one_unnumbered_dimension_of_sheet_metal_defaults_is_the_thickness() {
    let template = record(
        "Label B",
        "moTemplateSheetMetal_c",
        &["D1", "D2", "Label C"],
    );
    assert_eq!(sheet_thickness_name(&template), Some("Label C"));
    assert!(native_parameter_is_length(
        &template,
        "Label C",
        Some("1.5")
    ));
    let body = record(
        "Label B",
        "moSheetMetal_c",
        &["Thickness", "D1", "D2", "D3", "D6"],
    );
    assert_eq!(sheet_thickness_name(&body), Some("Thickness"));
}

#[test]
fn no_thickness_is_named_without_exactly_one_unnumbered_dimension() {
    let copies = record("Label B", "moSheetMetal_c", &["D1", "D2", "D7", "D1_1"]);
    assert_eq!(sheet_thickness_name(&copies), None);
    let two = record("Label B", "moTemplateSheetMetal_c", &["Label C", "Label D"]);
    assert_eq!(sheet_thickness_name(&two), None);
    let other = record("Label B", "moExtrusion_c", &["Label C", "D1"]);
    assert_eq!(sheet_thickness_name(&other), None);
    assert!(!native_parameter_is_length(&other, "Label C", Some("1.5")));
}

#[test]
fn the_seventh_dimension_of_an_edge_flange_and_its_bend_is_a_length() {
    for class in ["moEdgeFlange_c", "moOneBend_c"] {
        let flange = record("Label B", class, &["D4", "D7", "D8"]);
        assert!(native_parameter_is_length(&flange, "D7", Some("30")));
        assert!(!native_parameter_is_length(&flange, "D8", Some("1")));
    }
    let other = record("Label B", "moSM3dBend_c", &["D7"]);
    assert!(!native_parameter_is_length(&other, "D7", Some("30")));
}
