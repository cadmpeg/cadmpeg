// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of circular patterns: each Compute option, and
//! suppressed instances.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};
use crate::F3dCodec;

/// The IR as JSON and the loss codes of a corpus file, after checking that
/// the neutral model validates.
fn decoded(bytes: &[u8]) -> (serde_json::Value, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let mut codes = Vec::new();
    loss_codes(
        &json::to_value(&result.report().losses).expect("serialize the losses"),
        &mut codes,
    );
    assert!(!codes.is_empty(), "the report names loss codes");
    (wire(result.ir()), codes)
}

/// Every `code` string in a serialized loss list.
fn loss_codes(value: &serde_json::Value, codes: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(code) if key == "code" => codes.push(code.to_owned()),
                    _ => loss_codes(value, codes),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                loss_codes(item, codes);
            }
        }
        _ => {}
    }
}

/// The symmetric byte of every circular-pattern payload.
fn payload_symmetry(ir: &serde_json::Value) -> Vec<bool> {
    ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .filter_map(|scope| scope["circular_pattern_construction"]["symmetric"].as_object())
        .map(|symmetric| symmetric["value"] == true)
        .collect()
}

#[test]
fn every_compute_option_of_a_circular_pattern_reads_its_payload() {
    let files: [(&[u8], f64, bool); 3] = [
        (
            include_bytes!("../../../../corpus/f3d/circular_compute_optimized.f3d"),
            std::f64::consts::TAU,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/circular_compute_identical.f3d"),
            std::f64::consts::TAU,
            false,
        ),
        (
            include_bytes!("../../../../corpus/f3d/circular_symmetric_optimized.f3d"),
            std::f64::consts::FRAC_PI_2,
            true,
        ),
    ];
    for (bytes, angle, symmetric) in files {
        let (ir, _) = decoded(bytes);
        assert_eq!(payload_symmetry(&ir), [symmetric]);
        let (count, span, stated_symmetric) = angular(&ir, circular_pattern(&ir));
        assert_eq!((count, span, stated_symmetric), (4.0, angle, symmetric));
    }
}

/// The circular pattern of the feature named `C-Pattern1`.
fn circular_pattern(ir: &serde_json::Value) -> &serde_json::Value {
    let pattern = operation(feature(ir, "C-Pattern1"), "pattern");
    assert_eq!(pattern["layout"]["kind"], "circular", "{pattern}");
    pattern
}

/// The count, the total angle and the symmetric state of the angular run of a
/// circular pattern.
fn angular(ir: &serde_json::Value, pattern: &serde_json::Value) -> (f64, f64, bool) {
    let run = &pattern["layout"]["value"]["angular"];
    let spacing = &run["spacing"];
    assert_eq!(spacing["kind"], "span", "{pattern}");
    let symmetric = match run["sides"]["kind"].as_str() {
        Some("one") => false,
        Some("symmetric") => true,
        other => panic!("sides {other:?}"),
    };
    (
        scalar(ir, &spacing["value"]["count"]),
        scalar(ir, &spacing["value"]["span"]),
        symmetric,
    )
}

#[test]
fn a_one_sided_circular_pattern_leaves_out_its_suppressed_instances() {
    // The instances at 180 and 300 degrees of six over a full turn are
    // suppressed.
    let (ir, _) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_suppressed.f3d"
    ));
    let pattern = circular_pattern(&ir);
    assert_eq!(
        pattern["layout"]["value"]["axis"]["resolved"]["direction"],
        cadmpeg_core::json!({"x": 0.0, "y": 0.0, "z": 1.0})
    );
    assert_eq!(angular(&ir, pattern), (6.0, std::f64::consts::TAU, false));
    let skipped = rows(&pattern["instances"]["value"])
        .iter()
        .map(|instance| {
            assert_eq!(
                instance["change"],
                cadmpeg_core::json!({"kind": "skipped"}),
                "{pattern}"
            );
            instance["index"].clone()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        cadmpeg_core::json!(skipped),
        cadmpeg_core::json!([[3], [5]])
    );
}

#[test]
fn a_symmetric_circular_pattern_leaves_out_its_suppressed_instances() {
    let (ir, codes) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_suppressed_symmetric.f3d"
    ));
    let suppressed = ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .find_map(|scope| scope["circular_pattern_construction"]["suppressed"]["value"].as_array())
        .expect("suppressed keys");
    assert_eq!(
        suppressed,
        &[cadmpeg_core::json!(2), cadmpeg_core::json!(5)]
    );
    let pattern = circular_pattern(&ir);
    let (count, _, symmetric) = angular(&ir, pattern);
    assert_eq!((count, symmetric), (5.0, true), "{pattern}");
    // The instances at -22.5 and 45 degrees.
    let skipped = rows(&pattern["instances"]["value"])
        .iter()
        .map(|instance| instance["index"].clone())
        .collect::<Vec<_>>();
    assert_eq!(
        cadmpeg_core::json!(skipped),
        cadmpeg_core::json!([[-1], [2]])
    );
    assert!(feature(&ir, "C-Pattern1")["unstated"].is_null());
    assert!(
        codes
            .iter()
            .any(|code| code == "feature.circular-pattern-controls-assumed"),
        "{codes:?}"
    );
}

/// The direction and the origin in millimetres of the axis of a circular
/// pattern.
fn axis(pattern: &serde_json::Value) -> [[f64; 3]; 2] {
    let axis = &pattern["layout"]["value"]["axis"]["resolved"];
    ["direction", "origin"]
        .map(|part| ["x", "y", "z"].map(|lane| axis[part][lane].as_f64().expect("coordinate")))
}

fn assert_near(actual: [[f64; 3]; 2], expected: [[f64; 3]; 2]) {
    for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!((actual - expected).abs() < 1e-9, "{actual} {expected}");
    }
}

/// The axis is the top edge of a 4 mm high boss of 12 mm diameter on the 5 mm
/// plate, centred at (40, 40) mm. The hole at (20, 40) mm repeats at (60, 40).
#[test]
fn a_circular_pattern_about_a_circular_edge_states_its_axis() {
    let (ir, _) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_axis_edge.f3d"
    ));
    let pattern = circular_pattern(&ir);
    assert_near(axis(pattern), [[0.0, 0.0, 1.0], [40.0, 40.0, 9.0]]);
    assert_names_an_axis_of_an_entity(pattern);
    assert_eq!(angular(&ir, pattern), (2.0, std::f64::consts::PI, false));
    assert!(feature(&ir, "C-Pattern1")["unstated"].is_null());
}

/// The axis is that of the cylindrical face of the same boss.
#[test]
fn a_circular_pattern_about_a_cylindrical_face_states_its_axis() {
    let (ir, _) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_axis_face.f3d"
    ));
    let pattern = circular_pattern(&ir);
    assert_near(axis(pattern), [[0.0, 0.0, 1.0], [40.0, 40.0, 5.0]]);
    assert_names_an_axis_of_an_entity(pattern);
    assert_eq!(angular(&ir, pattern), (2.0, std::f64::consts::PI, false));
    assert!(feature(&ir, "C-Pattern1")["unstated"].is_null());
}

/// The one pick of the one input of the axis of `pattern`.
fn sole_axis_pick(pattern: &serde_json::Value) -> &serde_json::Value {
    let inputs = rows(&pattern["layout"]["value"]["axis"]["inputs"]);
    let [input] = inputs else {
        panic!("one axis input: {inputs:?}")
    };
    let [pick] = picks(&input["reference"]["value"]) else {
        panic!("one axis pick: {input}")
    };
    pick
}

/// The one input of the axis of `pattern` takes the axis of its pick, and the
/// pick names a face or an edge or caches its geometry.
fn assert_names_an_axis_of_an_entity(pattern: &serde_json::Value) {
    let input = &pattern["layout"]["value"]["axis"]["inputs"][0];
    assert_eq!(input["role"]["relation"]["kind"], "axis_of", "{input}");
    let pick = sole_axis_pick(pattern);
    assert!(
        pick["target"]["kind"] == "entity"
            || pick["resolved"].is_array()
            || pick["witness"].is_object(),
        "{pick}"
    );
}

/// The axis is that of a sketch circle about the origin whose Sketch has a
/// downward normal. The hole at (30, 0) mm repeats three times over
/// 90 degrees: the last hole lies at (0, -30) mm, a positive quarter turn about
/// the downward axis.
#[test]
fn a_positive_angle_turns_about_the_normal_of_the_sketch_of_a_circle() {
    let (ir, _) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_axis_sketch_circle_down.f3d"
    ));
    let pattern = operation(feature(&ir, "CPattern"), "pattern");
    assert_near(axis(pattern), [[0.0, 0.0, -1.0], [0.0, 0.0, 0.0]]);
    assert_eq!(
        angular(&ir, pattern),
        (3.0, std::f64::consts::FRAC_PI_2, false)
    );
    let input = &pattern["layout"]["value"]["axis"]["inputs"][0];
    assert_eq!(input["role"]["relation"]["kind"], "axis_of", "{input}");
    assert_eq!(input["reversed"], false, "{input}");
    assert!(feature(&ir, "CPattern")["unstated"].is_null());
}

/// The axis is that of the wall of a hole about the origin. Its cylinder has a
/// downward axis, and the face is reversed on it. The axis of the surface gives
/// the sense, and the last hole lies at (0, -30) mm.
#[test]
fn the_axis_of_a_reversed_cylindrical_face_is_that_of_its_surface() {
    let (ir, codes) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_axis_hole_wall.f3d"
    ));
    let pattern = operation(feature(&ir, "CPattern"), "pattern");
    assert_near(axis(pattern), [[0.0, 0.0, -1.0], [0.0, 0.0, 5.0]]);
    assert_eq!(
        angular(&ir, pattern),
        (3.0, std::f64::consts::FRAC_PI_2, false)
    );
    assert_names_an_axis_of_an_entity(pattern);
    let input = &pattern["layout"]["value"]["axis"]["inputs"][0];
    assert_eq!(input["reversed"], false, "{input}");
    assert!(
        codes
            .iter()
            .all(|code| code != "feature.circular-pattern-controls-assumed"),
        "{codes:?}"
    );
    assert!(feature(&ir, "CPattern")["unstated"].is_null());
}

/// The axis is that of a sketch arc about (40, 40) mm on the top face of the
/// 5 mm plate. The hole at (20, 40) mm repeats at (60, 40).
#[test]
fn a_circular_pattern_about_a_sketch_arc_states_its_axis() {
    let (ir, _) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_axis_sketch_arc.f3d"
    ));
    let pattern = circular_pattern(&ir);
    assert_near(axis(pattern), [[0.0, 0.0, 1.0], [40.0, 40.0, 5.0]]);
    assert_eq!(sole_axis_pick(pattern)["target"]["kind"], "sketch_entity");
    assert_eq!(angular(&ir, pattern), (2.0, std::f64::consts::PI, false));
    assert!(feature(&ir, "C-Pattern1")["unstated"].is_null());
}

/// The hole at (20, 40) mm repeats three times over -90 degrees about the
/// upward axis through (40, 40) mm: the last hole lies at (40, 60) mm, a
/// positive quarter turn about the downward axis.
#[test]
fn a_circular_pattern_over_a_negative_angle_turns_about_the_reversed_axis() {
    let (ir, codes) = decoded(include_bytes!(
        "../../../../corpus/f3d/circular_negative_angle.f3d"
    ));
    assert!(
        codes
            .iter()
            .all(|code| code != "feature.circular-pattern-controls-assumed"),
        "{codes:?}"
    );
    let pattern = circular_pattern(&ir);
    assert_eq!(sole_axis_pick(pattern)["target"]["kind"], "datum");
    let [direction, origin] = axis(pattern);
    assert_near(
        [direction, [origin[0], origin[1], 0.0]],
        [[0.0, 0.0, -1.0], [40.0, 40.0, 0.0]],
    );
    let (count, span, symmetric) = angular(&ir, pattern);
    assert_eq!((count, symmetric), (3.0, false));
    assert!((span - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{span}");
    assert!(feature(&ir, "C-Pattern1")["unstated"].is_null());
}
