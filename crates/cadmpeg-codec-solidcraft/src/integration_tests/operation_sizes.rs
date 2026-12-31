// SPDX-License-Identifier: Apache-2.0
//! The sizes, tapers and offsets of operations, and the parameters that drive them.

use cadmpeg_core::json;
use serde_json::Value;

use super::sketch_writer::generate;
use super::{bound, features, literal};
use crate::test_support::design_ir;

fn block_with(params: &Value, records: &[Value]) -> Value {
    let mut features = vec![
        json!({"id": 1, "name": "Base", "suppressed": false, "type": "box", "corner": [0, 0, 0],
        "length": "40", "width": "20", "height": "10", "operation": "new_body"}),
    ];
    features.extend_from_slice(records);
    json!({"format": "solidcraft/87", "name": "Sizes", "units": "mm", "params": params,
        "features": features})
}

fn negated(name: &str) -> Value {
    let mut value = bound(name);
    value["kind"] = json!("negated");
    value
}

fn operations(document: &Value) -> Vec<Value> {
    let validation = cadmpeg_check::validate::validate_neutral(&design_ir(document)).unwrap();
    assert!(validation.is_ok(), "{:?}", validation.findings);
    features(&serde_json::to_vec(document).unwrap())
        .into_iter()
        .map(|feature| feature["definition"]["operation"].clone())
        .collect()
}

#[test]
fn a_parameter_that_names_a_size_drives_the_operation() {
    let params = json!([
        {"name": "size", "expr": "2 mm", "unit": "mm", "model": false},
        {"name": "wide", "expr": "6 mm", "unit": "mm", "model": false},
        {"name": "lean", "expr": "30 deg", "unit": "deg", "model": false},
        {"name": "tip", "expr": "118 deg", "unit": "deg", "model": false},
        {"name": "ratio", "expr": "1.5", "unit": "", "model": false}
    ]);
    let edge = json!([[20.0, 0.0, 10.0]]);
    let face = json!([[20.0, 10.0, 10.0]]);
    let hole = |id: u32, treatment: Value| {
        json!({"id": id, "name": "Hole", "suppressed": false, "type": "hole",
            "position": ["10", "10", "10"], "direction": [0.0, 0.0, -1.0], "diameter": "size",
            "depth": "wide", "hole": treatment})
    };
    let document = block_with(
        &params,
        &[
            json!({"id": 2, "name": "Fillet", "suppressed": false, "type": "fillet",
                "edges": edge, "radius": "size"}),
            json!({"id": 3, "name": "Chamfer", "suppressed": false, "type": "chamfer",
                "edges": edge, "distance": "size", "angle": "lean"}),
            json!({"id": 4, "name": "Chamfer2", "suppressed": false, "type": "chamfer",
                "edges": edge, "distance": "size", "distance2": "wide"}),
            json!({"id": 5, "name": "Shell", "suppressed": false, "type": "shell",
                "faces": face, "thickness": "size", "direction": "inside"}),
            hole(6, json!({"type": "drilled", "tip_angle": "tip"})),
            hole(
                7,
                json!({"type": "counterbore", "cb_diameter": "wide", "cb_depth": "size"}),
            ),
            json!({"id": 8, "name": "Raise", "suppressed": false, "type": "offset_face",
                "faces": face, "distance": "-size"}),
            json!({"id": 9, "name": "Move", "suppressed": false, "type": "move",
                "bodies": ["Body1"], "translate": ["size", "-wide", "2 size"],
                "rotate_axis": [0.0, 0.0, 1.0], "origin": [0, 0, 0], "angle": "lean"}),
            json!({"id": 10, "name": "Scale", "suppressed": false, "type": "scale",
                "bodies": ["Body1"], "origin": [0.0, 0.0, 0.0], "factor": "ratio"}),
            json!({"id": 11, "name": "Draft", "suppressed": false, "type": "draft",
                "faces": face, "neutral": "XY", "angle": "lean"}),
            json!({"id": 12, "name": "Coil", "suppressed": false, "type": "coil",
                "axis": [0.0, 0.0, 1.0], "base": [0, 0, 0], "diameter": "wide", "pitch": "size",
                "turns": "ratio", "section_size": "size", "operation": "new_body"}),
            json!({"id": 13, "name": "Cone", "suppressed": false, "type": "cone",
                "base": [0, 0, 0], "axis": [0.0, 0.0, 1.0], "radius": "wide",
                "top_radius": "size", "height": "wide", "operation": "new_body"}),
        ],
    );
    let operations = operations(&document);
    let value = |index: usize| &operations[index]["value"];
    assert_eq!(
        value(1)["sets"][0]["section"]["size"],
        json!({"kind": "radius", "value": bound("size")})
    );
    assert_eq!(
        value(2)["sets"][0]["size"]["value"],
        json!({"distance": bound("size"), "angle": bound("lean")})
    );
    assert_eq!(
        value(3)["sets"][0]["size"]["value"],
        json!({"first": bound("size"), "second": bound("wide")})
    );
    assert_eq!(value(4)["thickness"]["value"]["value"], bound("size"));
    for hole in [5, 6] {
        assert_eq!(value(hole)["shape"]["diameter"], bound("size"));
        assert_eq!(
            value(hole)["extent"],
            json!({"kind": "amount", "value": bound("wide")})
        );
    }
    assert_eq!(value(5)["shape"]["bottom"]["value"]["angle"], bound("tip"));
    assert_eq!(
        value(6)["shape"]["head"]["value"],
        json!({"diameter": bound("wide"), "depth": bound("size")})
    );
    assert_eq!(value(7)["sets"][0]["distance"], negated("size"));
    let steps = &value(8)["transformation"]["steps"];
    assert_eq!(steps[0]["value"]["angle"], bound("lean"));
    assert_eq!(
        steps[1]["value"]["delta"],
        json!([
            bound("size"),
            negated("wide"),
            bound("9%3Alength%202%20size")
        ])
    );
    assert_eq!(
        value(9)["transformation"]["steps"][0]["value"]["factors"]["value"],
        bound("ratio")
    );
    assert_eq!(value(10)["sets"][0]["angle"]["value"], bound("lean"));
    assert_eq!(
        value(11)["helix"]["shape"]["value"]["law"]["value"],
        json!({"pitch": bound("size"), "turns": bound("ratio")})
    );
    assert_eq!(
        value(12)["shape"]["value"]["radii"],
        json!([
            {"kind": "radius", "value": bound("wide")},
            {"kind": "radius", "value": bound("size")}
        ])
    );
}

fn extrude(params: &Value, extent: &Value) -> Value {
    json!({"format": "solidcraft/87", "name": "Prism", "units": "mm", "params": params,
        "features": [
            {"id": 1, "name": "Square", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                    {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [20.0, 0.0]},
                    {"id": "p3", "pos": [20.0, 20.0]}, {"id": "p4", "pos": [0.0, 20.0]}],
                "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2},
                    {"id": "l2", "type": "line", "a": 2, "b": 3},
                    {"id": "l3", "type": "line", "a": 3, "b": 4},
                    {"id": "l4", "type": "line", "a": 4, "b": 1}], "constraints": []}},
            {"id": 2, "name": "Prism", "suppressed": false, "type": "extrude", "sketch": 1,
             "profiles": {"type": "all"}, "operation": "new_body", "extent": extent}]})
}

#[test]
fn a_start_offset_is_along_the_sketch_normal_for_either_direction() {
    let params = json!([{"name": "gap", "expr": "3 mm", "unit": "mm", "model": false}]);
    for (direction, offset, expected) in [
        ("positive", "3 mm", literal(3.0)),
        ("negative", "3 mm", literal(-3.0)),
        ("positive", "gap", bound("gap")),
        ("negative", "gap", negated("gap")),
        ("negative", "-(gap)", bound("gap")),
    ] {
        let source = extrude(
            &params,
            &json!({"distance": "5 mm", "direction": direction, "start_offset": offset}),
        );
        assert_eq!(
            operations(&source)[1]["value"]["origin"],
            json!({"kind": "offset", "value": expected}),
            "{direction} {offset}"
        );
        let mut ir = design_ir(&source);
        ir.source = None;
        let written = generate(&ir);
        assert_eq!(
            operations(&written)[1]["value"]["origin"],
            json!({"kind": "offset", "value": expected}),
            "{direction} {offset}"
        );
    }
}

#[test]
fn a_taper_is_the_draft_of_the_extrude_and_survives_a_write() {
    let params = json!([{"name": "lean", "expr": "4 deg", "unit": "deg", "model": false}]);
    let draft = |end: Value, start: Option<Value>| {
        let mut draft = json!({"end": end, "neutral": "origin", "holes": {"kind": "with_region"}});
        if let Some(start) = start {
            draft["start"] = start;
        }
        draft
    };
    for (extent, expected) in [
        (
            json!({"distance": "5 mm", "taper": "-0.1 rad"}),
            draft(literal(0.1), None),
        ),
        (
            json!({"distance": "5 mm", "direction": "negative", "taper": "0.1 rad"}),
            draft(literal(-0.1), None),
        ),
        (
            json!({"distance": "5 mm", "taper": "lean"}),
            draft(negated("lean"), None),
        ),
        (
            json!({"distance": "5 mm", "taper": "-lean"}),
            draft(bound("lean"), None),
        ),
        (
            json!({"distance": "5 mm", "direction": "symmetric", "convention": "total_distance",
                "taper": "lean"}),
            draft(negated("lean"), None),
        ),
        (
            json!({"distance": "5 mm", "distance2": "3 mm", "taper": "lean", "taper2": "0.2 rad"}),
            draft(negated("lean"), Some(literal(-0.2))),
        ),
        (
            json!({"distance": "5 mm", "distance2": "3 mm", "taper": "lean"}),
            draft(negated("lean"), Some(negated("lean"))),
        ),
    ] {
        let source = extrude(&params, &extent);
        let read = operations(&source)[1]["value"].clone();
        assert_eq!(read["draft"], expected, "{extent}");
        assert_eq!(read["output"]["body"]["kind"], "solid", "{extent}");
        let mut ir = design_ir(&source);
        ir.source = None;
        let written = generate(&ir);
        assert_eq!(
            operations(&written)[1]["value"]["draft"],
            expected,
            "{extent}"
        );
    }
    for taper in ["0", "0 deg"] {
        let extent = json!({"distance": "5 mm", "taper": taper});
        let read = operations(&extrude(&params, &extent))[1]["value"].clone();
        assert!(read["draft"].is_null(), "{extent}");
    }
    let extent = json!({"distance": "5 mm", "taper": "4 deg", "corner": "round"});
    let read = operations(&extrude(&params, &extent))[1]["value"].clone();
    assert_eq!(
        read["native_options"]["solidcraft:corner"]["value"],
        literal("round")
    );
}

#[test]
fn unknown_operation_word_is_not_read_as_new_body() {
    let document = block_with(
        &json!([]),
        &[
            json!({"id": 2, "name": "Other", "suppressed": false, "type": "box",
            "corner": [0, 0, 0], "length": "10", "width": "10", "height": "10",
            "operation": "new_component"}),
        ],
    );
    let result = cadmpeg_ir::codec::Codec::decode(
        &crate::SolidcraftCodec,
        &mut std::io::Cursor::new(serde_json::to_vec(&document).unwrap()),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .unwrap();
    let op = cadmpeg_core::serde_erase::json::to_value(
        &result.ir().design.features[1].definition.operation,
    )
    .unwrap();
    assert_ne!(
        op["value"]["output"]["boolean"],
        json!({"kind": "new_body"}),
        "{op}"
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::SolidcraftLossCode::NativeValueOmitted.kind()
        }),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn a_half_turn_tip_angle_is_a_flat_hole_bottom() {
    let document = block_with(
        &json!([]),
        &[
            json!({"id": 2, "name": "Hole", "suppressed": false, "type": "hole",
            "position": ["10", "10", "10"], "direction": [0.0, 0.0, -1.0], "diameter": "6 mm",
            "depth": "6 mm", "hole": {"type": "drilled", "tip_angle": "180 deg"}}),
        ],
    );
    let operations = operations(&document);
    assert_eq!(operations[1]["kind"], "hole", "{}", operations[1]);
    assert_eq!(operations[1]["value"]["shape"]["bottom"]["kind"], "flat");
}
