// SPDX-License-Identifier: Apache-2.0
//! The parameters of the stages of a multi-transform.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterOwner};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::{
    box_sizes, document, document_with, faces, feature, float, integer, linear, list_entry,
    operation, property, vector,
};
use crate::test_support::link_list_property;

const PARAMETER: &str = "fcstd:design:parameter#";

fn parameter<'a>(ir: &'a CadIr, key: &str) -> &'a DesignParameter {
    let id = format!("{PARAMETER}{key}");
    let mut found = ir
        .design
        .parameters
        .iter()
        .filter(|parameter| parameter.id.as_str() == id);
    let parameter = found.next().unwrap_or_else(|| panic!("{id}"));
    assert!(found.next().is_none(), "{id}");
    parameter
}

/// The parameter `key` is listed under the feature of `owner` as `name`.
fn assert_listed(ir: &CadIr, key: &str, owner: &str, name: &str) {
    let parameter = parameter(ir, key);
    assert_eq!(
        parameter.name.as_ref().map(NonBlankString::as_str),
        Some(name)
    );
    assert_eq!(
        parameter.owner,
        Some(ParameterOwner::Feature(feature(ir, owner).id.clone())),
        "{key}"
    );
}

/// The wire form of a dimension that the parameter `key` holds.
fn bound(key: &str) -> Value {
    json!({"kind": "parameter", "value": format!("{PARAMETER}{key}")})
}

fn multi(stages: &[&str]) -> String {
    [
        link_list_property("Originals", &["Seed"]),
        link_list_property("Transformations", stages),
    ]
    .concat()
}

/// The layout of the pattern of `name`.
fn layout(ir: &CadIr, name: &str) -> Value {
    operation(ir, name)["value"]["layout"].clone()
}

#[test]
fn two_stages_of_one_direction_name_their_own_parameters() {
    let ir = document(&[
        (
            "Body",
            "PartDesign::Body",
            &link_list_property("Group", &["Seed", "Across", "Along", "Multi"]),
        ),
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Across", "PartDesign::LinearPattern", &linear(3, "")),
        ("Along", "PartDesign::LinearPattern", &linear(2, "")),
        (
            "Multi",
            "PartDesign::MultiTransform",
            &multi(&["Across", "Along"]),
        ),
    ]);
    let stages = layout(&ir, "Multi")["value"].clone();
    for (at, stage) in ["Across", "Along"].into_iter().enumerate() {
        let spacing = &stages[at]["value"]["first"]["run"]["spacing"]["value"];
        assert_eq!(spacing["count"], bound(&format!("{stage}:Occurrences")));
        assert_eq!(spacing["span"], bound(&format!("{stage}:Length")));
        for name in ["Occurrences", "Length"] {
            let key = format!("{stage}:{name}");
            assert_listed(&ir, &key, "Multi", &format!("{stage}.{name}"));
            // The two objects list their properties apart.
            assert_eq!(parameter(&ir, &key).position, None);
        }
    }
}

#[test]
fn a_stage_of_two_directions_names_the_parameters_of_each() {
    let grid = [
        vector("Direction", [1.0, 0.0, 0.0]),
        integer("Mode", "Enumeration", 0),
        float("Length", "Length", 30.0),
        float("Offset", "Length", 7.0),
        integer("Occurrences", "IntegerConstraint", 4),
        vector("Direction2", [0.0, 1.0, 0.0]),
        integer("Mode2", "Enumeration", 1),
        float("Length2", "Length", 9.0),
        float("Offset2", "Length", 5.0),
        integer("Occurrences2", "IntegerConstraint", 2),
    ]
    .concat();
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Grid", "PartDesign::LinearPattern", &grid),
        ("Multi", "PartDesign::MultiTransform", &multi(&["Grid"])),
    ]);
    let stated = layout(&ir, "Multi");
    assert_eq!(stated["kind"], json!("linear"));
    let first = &stated["value"]["first"]["run"]["spacing"];
    assert_eq!(first["kind"], json!("span"));
    assert_eq!(first["value"]["count"], bound("Grid:Occurrences"));
    assert_eq!(first["value"]["span"], bound("Grid:Length"));
    let second = &stated["value"]["second"]["run"]["spacing"];
    assert_eq!(second["kind"], json!("pitch"));
    assert_eq!(second["value"]["count"], bound("Grid:Occurrences2"));
    assert_eq!(second["value"]["pitch"], bound("Grid:Offset2"));
    // The length that a mode does not read keeps its stored value, and no
    // relation to the others is stated.
    for (name, value, text) in [("Offset", 7.0, "7[mm]"), ("Length2", 9.0, "9[mm]")] {
        let key = format!("Grid:{name}");
        assert_listed(&ir, &key, "Multi", &format!("Grid.{name}"));
        let wire = serde_erase::json::to_value(parameter(&ir, &key)).unwrap();
        assert_eq!(wire["value"]["value"], json!(value));
        assert_eq!(wire["definition"]["value"]["value"]["text"], json!(text));
    }
}

#[test]
fn a_run_with_uneven_gaps_keeps_its_count_as_an_option() {
    let run = [
        vector("Direction", [1.0, 0.0, 0.0]),
        integer("Mode", "Enumeration", 1),
        float("Offset", "Length", 5.0),
        integer("Occurrences", "IntegerConstraint", 3),
        property("Spacings", "FloatList", "<FloatList file=\"Spacings\"/>"),
        vector("Direction2", [0.0, 1.0, 0.0]),
        integer("Mode2", "Enumeration", 1),
        float("Offset2", "Length", 6.0),
        integer("Occurrences2", "IntegerConstraint", 4),
        property("Spacings2", "FloatList", "<FloatList file=\"Spacings2\"/>"),
    ]
    .concat();
    let alone = link_list_property("Originals", &["Seed"]) + &run;
    let ir = document_with(
        &[
            ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
            ("Alone", "PartDesign::LinearPattern", &alone),
            ("Row", "PartDesign::LinearPattern", &run),
            ("Multi", "PartDesign::MultiTransform", &multi(&["Row"])),
        ],
        &[
            ("Spacings", &list_entry(2, &[-1.0, 9.0])),
            ("Spacings2", &list_entry(3, &[-1.0, -1.0, 8.0])),
        ],
    );
    for (pattern, object, prefix) in [("Alone", "Alone", ""), ("Multi", "Row", "Row.")] {
        let stated = operation(&ir, pattern)["value"].clone();
        let gaps = &stated["layout"]["value"]["first"]["run"]["spacing"];
        assert_eq!(gaps["kind"], json!("list"), "{pattern}");
        assert_eq!(gaps["value"][0], bound(&format!("{object}:Offset")));
        assert_eq!(gaps["value"][1]["value"], json!(9.0));
        for name in ["Occurrences", "Occurrences2"] {
            let option = &stated["native_options"][format!("fcstd:{prefix}{name}")];
            assert_eq!(option["kind"], json!("integer"), "{pattern} {name}");
            assert_eq!(option["value"], bound(&format!("{object}:{name}")));
        }
    }
}

#[test]
fn a_mirrored_stage_states_no_parameter_and_a_whole_turn_names_its_angle() {
    let turn = [
        vector("Axis", [0.0, 0.0, 1.0]),
        integer("Mode", "Enumeration", 0),
        float("Angle", "Angle", 360.0),
        integer("Occurrences", "IntegerConstraint", 6),
    ]
    .concat();
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        (
            "Mirror",
            "PartDesign::Mirrored",
            &faces("MirrorPlane", "Seed", &["Face1"]),
        ),
        ("Turn", "PartDesign::PolarPattern", &turn),
        (
            "Multi",
            "PartDesign::MultiTransform",
            &multi(&["Mirror", "Turn"]),
        ),
    ]);
    let stages = layout(&ir, "Multi")["value"].clone();
    assert_eq!(stages[0]["kind"], json!("mirror"));
    assert!(ir
        .design
        .parameters
        .iter()
        .all(|parameter| !parameter.id.as_str().contains("#Mirror:")));
    let spacing = &stages[1]["value"]["angular"]["spacing"];
    assert_eq!(spacing["kind"], json!("span"));
    assert_eq!(spacing["value"]["count"], bound("Turn:Occurrences"));
    assert_eq!(spacing["value"]["span"], bound("Turn:Angle"));
}

#[test]
fn a_stage_keeps_the_expressions_of_its_values() {
    let cells = "<Property name=\"cells\" type=\"Spreadsheet::PropertySheet\"><Cells Count=\"1\"><Cell address=\"A1\" alias=\"n\" content=\"4\"/></Cells></Property>";
    let engine = property(
        "ExpressionEngine",
        "ExpressionEngine",
        "<ExpressionEngine count=\"2\"><Expression path=\"Occurrences\" expression=\"Sheet.n\"/><Expression path=\"Length\" expression=\"(Occurrences - 1) * 10 mm\"/></ExpressionEngine>",
    );
    let ir = document(&[
        ("Sheet", "Spreadsheet::Sheet", cells),
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Row", "PartDesign::LinearPattern", &linear(4, &engine)),
        ("Multi", "PartDesign::MultiTransform", &multi(&["Row"])),
    ]);
    let definition = |key: &str| {
        serde_erase::json::to_value(&parameter(&ir, key).definition)
            .unwrap()
            .to_string()
    };
    assert!(definition("Row:Occurrences").contains(&format!("{PARAMETER}Sheet:cell:")));
    let length = definition("Row:Length");
    assert!(length.contains("neutral"), "{length}");
    assert!(
        length.contains(&format!("{PARAMETER}Row:Occurrences")),
        "{length}"
    );
    let spacing = &layout(&ir, "Multi")["value"]["first"]["run"]["spacing"]["value"];
    assert_eq!(spacing["count"], bound("Row:Occurrences"));
    assert_eq!(spacing["span"], bound("Row:Length"));
}

#[test]
fn a_shared_stage_states_its_parameters_once() {
    let ir = document(&[
        (
            "Body",
            "PartDesign::Body",
            &link_list_property("Group", &["Seed", "Row", "First", "Second"]),
        ),
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Row", "PartDesign::LinearPattern", &linear(3, "")),
        ("First", "PartDesign::MultiTransform", &multi(&["Row"])),
        ("Second", "PartDesign::MultiTransform", &multi(&["Row"])),
    ]);
    for name in ["Occurrences", "Length"] {
        assert_listed(&ir, &format!("Row:{name}"), "First", &format!("Row.{name}"));
    }
    for pattern in ["First", "Second"] {
        let spacing = &layout(&ir, pattern)["value"]["first"]["run"]["spacing"]["value"];
        assert_eq!(spacing["count"], bound("Row:Occurrences"), "{pattern}");
        assert_eq!(spacing["span"], bound("Row:Length"), "{pattern}");
    }
}

#[test]
fn a_stage_of_a_listed_multi_transform_belongs_to_the_one_that_is_a_feature() {
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Row", "PartDesign::LinearPattern", &linear(3, "")),
        ("Inner", "PartDesign::MultiTransform", &multi(&["Row"])),
        ("Outer", "PartDesign::MultiTransform", &multi(&["Inner"])),
    ]);
    assert_listed(&ir, "Row:Occurrences", "Outer", "Row.Occurrences");
    assert_listed(&ir, "Row:Length", "Outer", "Row.Length");
}

#[test]
fn a_stage_that_a_listed_and_a_top_multi_transform_share_belongs_to_the_top_one() {
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Row", "PartDesign::LinearPattern", &linear(3, "")),
        ("Inner", "PartDesign::MultiTransform", &multi(&["Row"])),
        ("Outer", "PartDesign::MultiTransform", &multi(&["Inner"])),
        ("Plain", "PartDesign::MultiTransform", &multi(&["Row"])),
    ]);
    assert_listed(&ir, "Row:Occurrences", "Plain", "Row.Occurrences");
    let spacing = &layout(&ir, "Plain")["value"]["first"]["run"]["spacing"]["value"];
    assert_eq!(spacing["count"], bound("Row:Occurrences"));
}
