// SPDX-License-Identifier: Apache-2.0
//! The dimensions, limits and targets that feature records state.

use cadmpeg_core::json;
use cadmpeg_ir::document::CadIr;
use cadmpeg_test_support::losses::charged_kind;
use serde_json::Value;

use super::{bound, literal, loss_codes};
use crate::loss::SolidcraftLossCode;
use crate::test_support::design_ir;

fn tree<T: serde::Serialize>(value: &T) -> Value {
    cadmpeg_core::serde_erase::json::to_value(value).unwrap()
}

/// The design of `records` with the parameters `w` (40 mm) and `turn` (30 deg),
/// after a rectangle on XY from (0, 0) to (20, 10) as sketch 1 and a line up Z
/// as sketch 2.
fn design(records: &[Value]) -> Value {
    let sketch = |id: u64, plane: &str, points: Value, curves: Value| {
        json!({"id": id, "name": format!("Sketch{id}"), "suppressed": false, "type": "sketch",
            "plane": {"type": "origin", "name": plane},
            "sketch": {"points": points, "curves": curves, "constraints": []}})
    };
    let mut features = vec![
        sketch(
            1,
            "XY",
            json!([{"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [20.0, 0.0]},
                {"id": "p3", "pos": [20.0, 10.0]}, {"id": "p4", "pos": [0.0, 10.0]}]),
            json!([{"id": "c1", "type": "line", "a": 0, "b": 1},
                {"id": "c2", "type": "line", "a": 1, "b": 2},
                {"id": "c3", "type": "line", "a": 2, "b": 3},
                {"id": "c4", "type": "line", "a": 3, "b": 0}]),
        ),
        sketch(
            2,
            "XZ",
            json!([{"id": "a", "pos": [0.0, 0.0]}, {"id": "b", "pos": [0.0, 30.0]}]),
            json!([{"id": "l1", "type": "line", "a": 0, "b": 1}]),
        ),
    ];
    features.extend_from_slice(records);
    json!({"format": "solidcraft/87", "name": "Links", "units": "mm",
        "params": [{"name": "w", "expr": "40 mm", "unit": "mm", "model": false},
            {"name": "turn", "expr": "30 deg", "unit": "deg", "model": false}],
        "features": features})
}

fn operation(ir: &CadIr, index: usize) -> Value {
    tree(&ir.design.features[index].definition.operation)
}

/// The value of the parameter that `dimension` names, which `feature` owns.
#[track_caller]
fn owned(ir: &CadIr, dimension: &Value, feature: u64) -> f64 {
    assert_eq!(dimension["kind"], "parameter", "{dimension}");
    let parameters = tree(&ir.design.parameters);
    let parameter = parameters
        .as_array()
        .unwrap()
        .iter()
        .find(|parameter| parameter["id"] == dimension["value"])
        .unwrap();
    let owner = format!("solidcraft:design:feature#{feature}");
    assert!(
        parameter["owner"].to_string().contains(&owner),
        "{parameter}"
    );
    parameter["value"]["value"].as_f64().unwrap()
}

fn extrude(extent: Value) -> Value {
    json!({"id": 3, "name": "Extrude", "suppressed": false, "type": "extrude", "sketch": 1,
        "profiles": {"type": "all"}, "extent": extent, "operation": "new_body"})
}

fn valid(ir: &CadIr) {
    let validation = cadmpeg_ir::validate::validate_neutral(ir).unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
}

#[test]
fn an_expression_of_a_dimension_becomes_a_parameter_of_its_feature() {
    let ir = design_ir(&design(&[
        extrude(json!({"type": "distance", "distance": "w / 2", "direction": "positive"})),
        json!({"id": 4, "name": "Sweep", "suppressed": false, "type": "sweep", "sketch": 1,
            "profiles": {"type": "all"}, "path_sketch": 2, "path": ["l1"],
            "twist": "turn * 2", "operation": "new_body"}),
    ]));
    valid(&ir);
    let distance = &operation(&ir, 2)["value"]["span"]["end"]["value"];
    assert!((owned(&ir, distance, 3) - 20.0).abs() < 1.0e-9);
    let twist = &operation(&ir, 3)["value"]["controls"]["twist"]["value"];
    assert!((owned(&ir, twist, 4) - 60.0_f64.to_radians()).abs() < 1.0e-9);
}

#[test]
fn a_bound_spacing_against_its_direction_stays_bound() {
    let ir = design_ir(&design(&[
        extrude(json!({"type": "distance", "distance": "5 mm", "direction": "positive"})),
        json!({"id": 4, "name": "Row", "suppressed": false, "type": "pattern", "features": [3],
            "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3",
                "spacing1": "-w"}}),
    ]));
    valid(&ir);
    let run = &operation(&ir, 3)["value"]["layout"]["value"];
    let run = if run["first"].is_null() {
        run
    } else {
        &run["first"]
    };
    assert_eq!(run["direction"]["resolved"]["x"], -1.0, "{run}");
    assert!(
        run["run"]["spacing"].to_string().contains("parameter#w"),
        "{run}"
    );
}

#[test]
fn a_bound_angle_of_a_revolution_stays_bound() {
    let ir = design_ir(&design(&[
        json!({"id": 3, "name": "Revolve", "suppressed": false,
        "type": "revolve", "sketch": 1, "profiles": {"type": "all"},
        "axis": {"type": "sketch_axis", "axis": "x"}, "angle": "turn",
        "operation": "new_body"}),
    ]));
    valid(&ir);
    let revolve = operation(&ir, 2);
    assert_eq!(revolve["kind"], "revolve");
    assert_eq!(revolve["value"]["span"]["end"]["value"], bound("turn"));
}

#[test]
fn a_nearly_full_turn_reads_as_a_full_turn() {
    let ir = design_ir(&design(&[
        json!({"id": 3, "name": "Revolve", "suppressed": false,
        "type": "revolve", "sketch": 1, "profiles": {"type": "all"},
        "axis": {"type": "sketch_axis", "axis": "x"}, "angle": "6.2831853072 rad",
        "operation": "new_body"}),
    ]));
    let revolve = operation(&ir, 2);
    assert_eq!(revolve["kind"], "revolve");
    assert_eq!(
        revolve["value"]["span"]["end"]["value"],
        literal(std::f64::consts::TAU)
    );
}

#[test]
fn a_profile_that_crosses_its_axis_keeps_the_revolution_native() {
    let mut document = design(&[json!({"id": 3, "name": "Revolve", "suppressed": false,
        "type": "revolve", "sketch": 1, "profiles": {"type": "all"},
        "axis": {"type": "sketch_axis", "axis": "x"}, "angle": "90 deg",
        "operation": "new_body"})]);
    let points = &mut document["features"][0]["sketch"]["points"];
    points[0]["pos"] = json!([0.0, -4.0]);
    points[1]["pos"] = json!([20.0, -4.0]);
    assert_eq!(operation(&design_ir(&document), 2)["kind"], "native");
}

#[test]
fn an_extrude_reads_each_field_of_its_extent_or_stays_native() {
    let extent = |field: &str, value: Value| {
        let mut extent = json!({"type": "distance", "distance": "5 mm", "direction": "positive"});
        extent[field] = value;
        operation(&design_ir(&design(&[extrude(extent)])), 2)
    };
    let both = extent("through_all2", json!(true));
    assert_eq!(both["kind"], "extrude");
    assert_eq!(both["value"]["span"]["start"]["kind"], "through_all");
    assert_eq!(both["value"]["span"]["end"]["value"], literal(5.0));
    for (field, unset, set) in [
        ("to2", Value::Null, json!({"type": "origin", "name": "XY"})),
        ("to_offset2", json!("0 mm"), json!("2 mm")),
        ("symmetric_offset", json!(false), json!(true)),
    ] {
        assert_eq!(extent(field, unset)["kind"], "extrude", "{field}");
        assert_eq!(extent(field, set)["kind"], "native", "{field}");
    }
}

#[test]
fn a_target_that_names_no_feature_keeps_its_name_and_is_counted() {
    let mut record = extrude(json!({"type": "distance", "distance": "5 mm",
        "direction": "positive"}));
    record["operation"] = json!("join");
    record["targets"] = json!(["Body9"]);
    let document = design(&[record]);
    let targets = &operation(&design_ir(&document), 2)["value"]["output"]["boolean"]["targets"];
    assert!(targets.to_string().contains("Body9"), "{targets}");
    let codes = loss_codes(&serde_json::to_vec(&document).unwrap());
    let unread = SolidcraftLossCode::SelectionUnread.kind().to_string();
    assert!(codes.contains(&unread), "{codes:?}");
}

#[test]
fn a_fixed_point_is_fixed_once() {
    let mut document = design(&[]);
    let sketch = &mut document["features"][0]["sketch"];
    sketch["points"][0]["fixed"] = json!(true);
    sketch["points"][2]["fixed"] = json!(true);
    sketch["constraints"] = json!([{"type": "fix", "p": 0}]);
    let ir = design_ir(&document);
    valid(&ir);
    let relations = tree(&ir.design.sketch_constraints);
    let fixed = relations
        .as_array()
        .unwrap()
        .iter()
        .filter(|relation| relation.to_string().contains("\"fixed\""))
        .count();
    assert_eq!(fixed, 2, "{relations}");
}

#[test]
fn a_distance_along_an_axis_runs_from_its_first_point_to_its_second() {
    let relation = |p: u64, q: u64, value: f64| {
        let mut document = design(&[]);
        document["features"][0]["sketch"]["constraints"] =
            json!([{"type": "distance_x", "p": p, "q": q, "value": value}]);
        let ir = design_ir(&document);
        valid(&ir);
        tree(&ir.design.sketch_constraints[0].relation)
    };
    let forward = relation(0, 1, 20.0);
    assert_eq!(forward["value"]["value"], literal(20.0));
    assert_eq!(relation(1, 0, 20.0), forward);
    assert_eq!(relation(1, 0, -20.0)["value"]["value"], literal(-20.0));
}

#[test]
fn a_metric_designation_is_an_m_and_a_size() {
    let thread = |designation: &str| {
        let ir = design_ir(&design(&[
            json!({"id": 3, "name": "Thread", "suppressed": false,
            "type": "thread", "face": [0.0, 0.0, 0.0], "face_names": ["F1:bore"],
            "designation": designation}),
        ]));
        operation(&ir, 2)["value"]["spec"]["standard"]["standard"].clone()
    };
    assert_eq!(thread("M6x1"), "metric");
    assert_eq!(thread("MJ8"), Value::Null);
    assert_eq!(thread("Mystery"), Value::Null);
}

#[test]
fn a_hidden_path_through_an_absent_occurrence_is_reported() {
    let mut document = design(&[]);
    document["components"] = json!([{"id": 1, "name": "Outer", "parent": 0},
        {"id": 2, "name": "Inner", "parent": 1}]);
    document["occurrences"] = json!([
        {"id": 3, "component": 1, "parent": 0, "name": "Outer:1"},
        {"id": 4, "component": 2, "parent": 1, "name": "Inner:1"}]);
    document["visibility"] = json!({"hidden_occurrences": [[3, 4], [3, 9]]});
    let ir = design_ir(&document);
    valid(&ir);
    let overrides: usize = ir
        .model
        .occurrences
        .iter()
        .map(|occurrence| occurrence.overrides.len())
        .sum();
    assert_eq!(overrides, 1);
    let codes = loss_codes(&serde_json::to_vec(&document).unwrap());
    let unplaced = SolidcraftLossCode::AssemblyOccurrenceUnplaced
        .kind()
        .to_string();
    assert!(codes.contains(&unplaced), "{codes:?}");
}

#[test]
fn an_unknown_field_with_a_long_list_is_reported_as_omitted() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let numbers: Vec<u32> = (0..600).collect();
    let document = design(&[json!({"id": 3, "name": "Odd", "suppressed": false,
        "type": "unheard_of", "numbers": numbers})]);
    let result = crate::SolidcraftCodec
        .decode(
            &mut std::io::Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let omitted = charged_kind(
        &result.report().losses,
        &SolidcraftLossCode::NativeValueOmitted.kind(),
    );
    assert_eq!(omitted.len(), 1, "{omitted:?}");
}
