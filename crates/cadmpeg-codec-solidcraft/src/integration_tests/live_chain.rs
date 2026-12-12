// SPDX-License-Identifier: Apache-2.0
//! Live parameter bindings, face names, and the pattern-method contract.
//!
//! Volumes come from solidcraft-cli 0.60.2. A blind cut is copied as a rigid
//! tool. A hole is drilled again on the model from before the pattern. A
//! stated method that is not that replay is refused.

use std::io::Cursor;
use std::path::PathBuf;
use std::process::Command;

use cadmpeg_core::json;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{AdjustAgainst, PatternMethod, PatternSeeds};
use cadmpeg_ir::document::CadIr;
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

use crate::SolidcraftCodec;

fn decode(document: &Value) -> EditableDecodeResult {
    EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(document).unwrap()),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    )
}

fn write_back(ir: &CadIr) -> Result<Value, String> {
    let mut copy = ir.clone();
    copy.source = None;
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&copy, None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)
        .map_err(|error| error.to_string())?;
    cadmpeg_core::serde_erase::json::from_slice(&bytes).map_err(|error| error.to_string())
}

fn feature<'a>(document: &'a Value, name: &str) -> &'a Value {
    document["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == name)
        .unwrap_or_else(|| panic!("missing {name}"))
}

fn saved(ir: &CadIr, name: &str) -> Value {
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing {name}"));
    cadmpeg_core::serde_erase::json::to_value(feature).unwrap()
}

fn parameter(ir: &CadIr, name: &str) -> Value {
    let parameter = ir
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|item| item.as_str() == name)
        })
        .unwrap_or_else(|| panic!("missing {name}"));
    cadmpeg_core::serde_erase::json::to_value(parameter).unwrap()
}

fn set_method(ir: &mut CadIr, method: Option<PatternMethod>) {
    let feature = ir
        .design
        .features
        .iter_mut()
        .find(|feature| matches!(feature.definition.operation, FeatureOperation::Pattern(_)))
        .expect("pattern");
    let FeatureOperation::Pattern(pattern) = &mut feature.definition.operation else {
        unreachable!("pattern");
    };
    let PatternSeeds::Features { method: slot, .. } = &mut pattern.seeds else {
        panic!("pattern seeds are not features");
    };
    *slot = method;
}

fn solidcraft_cli() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("SOLIDCRAFT_CLI") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "SOLIDCRAFT_CLI not found: {}",
            path.display()
        );
        return Some(path);
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/bin/solidcraft-cli"))
        .filter(|path| path.is_file())
}

fn evaluate(cli: &std::path::Path, name: &str, document: &Value) -> Value {
    let path = std::env::temp_dir().join(format!("solidcraft-{name}-{}.sc", std::process::id()));
    let report_path =
        std::env::temp_dir().join(format!("solidcraft-{name}-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_vec(document).unwrap()).unwrap();
    let output = Command::new(cli)
        .args([
            "eval",
            &path.to_string_lossy(),
            "--json-out",
            &report_path.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name} eval failed {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    cadmpeg_core::serde_erase::json::from_slice(&std::fs::read(&report_path).unwrap())
        .unwrap_or_else(|_| {
            panic!(
                "{name} report was not json\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        })
}

fn volume(report: &Value) -> f64 {
    for item in report["timeline"].as_array().expect("timeline") {
        assert!(item["error"].is_null(), "{item}");
        assert_eq!(item["rolled_back"], false, "{item}");
    }
    report["bodies"]
        .as_array()
        .expect("bodies")
        .iter()
        .map(|body| body["volume_mm3"].as_f64().unwrap())
        .sum()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 0.05,
        "actual {actual} expected {expected}"
    );
}

fn document(name: &str, params: Value, features: Vec<Value>) -> Value {
    let mut document = json!({
        "format": "solidcraft/87",
        "name": name,
        "units": "mm"
    });
    document["params"] = params;
    document["features"] = Value::Array(features);
    document
}

fn origin(name: &str) -> Value {
    json!({"type": "origin", "name": name})
}

fn rectangle(id: u64, name: &str, plane: Value, corners: [[f64; 2]; 4]) -> Value {
    let mut feature = json!({
        "id": id,
        "name": name,
        "suppressed": false,
        "type": "sketch",
        "sketch": {
            "points": [
                {"id": "origin", "pos": [0.0, 0.0]},
                {"id": "p1", "pos": corners[0]},
                {"id": "p2", "pos": corners[1]},
                {"id": "p3", "pos": corners[2]},
                {"id": "p4", "pos": corners[3]}
            ],
            "curves": [
                {"id": "c1", "type": "line", "a": 1, "b": 2},
                {"id": "c2", "type": "line", "a": 2, "b": 3},
                {"id": "c3", "type": "line", "a": 3, "b": 4},
                {"id": "c4", "type": "line", "a": 4, "b": 1}
            ],
            "constraints": []
        }
    });
    feature["plane"] = plane;
    feature
}

fn plate(width: f64, depth: f64, height: &str) -> Vec<Value> {
    vec![
        rectangle(
            1,
            "SketchBase",
            origin("XY"),
            [[0.0, 0.0], [width, 0.0], [width, depth], [0.0, depth]],
        ),
        json!({
            "id": 2, "name": "Base", "suppressed": false, "type": "extrude",
            "sketch": 1, "profiles": {"type": "all"}, "operation": "new_body",
            "extent": {"distance": height, "direction": "positive"}
        }),
    ]
}

fn circle_union(radius: f64, distance: f64, depth: f64) -> f64 {
    let intersection = 2.0 * radius * radius * (distance / (2.0 * radius)).acos()
        - (distance / 2.0) * (4.0 * radius * radius - distance * distance).sqrt();
    (2.0 * std::f64::consts::PI * radius * radius - intersection) * depth
}

#[test]
fn split_face_chain_keeps_live_parameters_and_the_face_role() {
    let face = "F2:top#[F4:split:+]";
    let document = document(
        "chain",
        json!([
            {"name": "plate_h", "expr": "10 mm", "unit": "mm", "model": false},
            {"name": "cut_depth", "expr": "4 mm", "unit": "mm", "model": false},
            {"name": "split_x", "expr": "10 mm", "unit": "mm", "model": false},
            {"name": "pat_count", "expr": "2", "unit": "", "model": false},
            {"name": "pat_spacing", "expr": "15 mm", "unit": "mm", "model": false},
            {"name": "unused", "expr": "7", "unit": "", "model": false},
            {"name": "w", "expr": "pat_count * 15 mm", "unit": "mm", "model": false}
        ]),
        vec![
            rectangle(
                1,
                "Sketch1",
                origin("XY"),
                [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]],
            ),
            json!({
                "id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude",
                "sketch": 1, "profiles": {"type": "all"}, "operation": "new_body",
                "body_names": ["Body2"],
                "extent": {"distance": "plate_h", "direction": "positive"}
            }),
            json!({
                "id": 3, "name": "SplitPlane", "suppressed": false, "type": "construction_plane",
                "plane": {"type": "offset", "base": {"type": "origin", "name": "XZ"}, "distance": "split_x"}
            }),
            json!({
                "id": 4, "name": "SplitFace1", "suppressed": false, "type": "split_face",
                "body": "Body2", "faces": [[20.0, 15.0, 10.0]], "face_names": ["F2:top"],
                "plane": {"type": "construction", "feature": 3}
            }),
            rectangle(
                5,
                "Sketch2",
                json!({
                    "type": "face",
                    "plane": {
                        "origin": [20.0, 25.0, 10.0],
                        "x_dir": [1.0, 0.0, 0.0],
                        "y_dir": [0.0, 1.0, 0.0]
                    },
                    "at": [20.0, 25.0, 10.0],
                    "name": face,
                    "anchor": {
                        "target": {
                            "body": "Body2",
                            "origin_feature": 2,
                            "name": face,
                            "point": [20.0, 25.0, 10.0],
                            "certificate": {"kind": "lineage"}
                        },
                        "component": 0,
                        "path": [],
                        "author_path": [],
                        "coordinates": [20.0, 25.0],
                        "x_axis": [1.0, 0.0]
                    }
                }),
                [[-5.0, -3.0], [5.0, -3.0], [5.0, 3.0], [-5.0, 3.0]],
            ),
            json!({
                "id": 6, "name": "Cut1", "suppressed": false, "type": "extrude",
                "sketch": 5, "profiles": {"type": "all"}, "operation": "cut",
                "participants": ["Body2"],
                "extent": {"distance": "cut_depth", "direction": "negative"}
            }),
            json!({
                "id": 7, "name": "Pattern1", "suppressed": false, "type": "pattern",
                "features": [6],
                "pattern": {
                    "type": "rectangular",
                    "dir1": [1.0, 0.0, 0.0],
                    "count1": "pat_count",
                    "spacing1": "pat_spacing"
                }
            }),
            rectangle(
                8,
                "Sketch3",
                origin("XY"),
                [[100.0, 0.0], [108.0, 0.0], [108.0, 8.0], [100.0, 8.0]],
            ),
            json!({
                "id": 9, "name": "Extrude2", "suppressed": false, "type": "extrude",
                "sketch": 8, "profiles": {"type": "all"}, "operation": "new_body",
                "extent": {"distance": "8 mm", "direction": "positive"}
            }),
        ],
    );
    let decoded = decode(&document);
    let validation = cadmpeg_ir::validate::validate_neutral(decoded.ir()).unwrap();
    assert_eq!(validation.error_count(), 0, "{:?}", validation.findings);
    assert_eq!(validation.warning_count(), 0, "{:?}", validation.findings);
    for (name, parameter_name) in [
        ("Extrude1", "plate_h"),
        ("SplitPlane", "split_x"),
        ("Cut1", "cut_depth"),
        ("Pattern1", "pat_count"),
        ("Pattern1", "pat_spacing"),
    ] {
        let text = saved(decoded.ir(), name).to_string();
        assert!(
            text.contains(&format!("parameter#{parameter_name}")),
            "{name} dropped {parameter_name}: {text}"
        );
    }
    assert_eq!(
        saved(decoded.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]["method"]
            ["kind"],
        "identical"
    );
    assert_eq!(
        parameter(decoded.ir(), "pat_count")["kind"]["kind"],
        "integer"
    );
    assert_eq!(parameter(decoded.ir(), "pat_count")["value"]["value"], 2);
    assert_eq!(
        parameter(decoded.ir(), "unused")["kind"]["kind"],
        "quantity"
    );
    assert!(parameter(decoded.ir(), "w")
        .to_string()
        .contains("pat_count"));
    let sketch_text =
        cadmpeg_core::serde_erase::json::to_value(&decoded.ir().design.sketches).unwrap();
    assert!(sketch_text.to_string().contains("split"), "{sketch_text}");

    let written = write_back(decoded.ir()).expect("chain writes");
    assert_eq!(
        feature(&written, "Extrude1")["extent"]["distance"],
        "plate_h"
    );
    assert_eq!(
        feature(&written, "SplitPlane")["plane"]["distance"],
        "split_x"
    );
    assert_eq!(feature(&written, "Cut1")["targets"], json!(["Body1"]));
    assert_eq!(feature(&written, "Cut1")["extent"]["distance"], "cut_depth");
    assert_eq!(feature(&written, "Cut1")["extent"]["direction"], "negative");
    assert_eq!(feature(&written, "Sketch2")["plane"]["name"], face);
    assert_eq!(
        feature(&written, "Pattern1")["pattern"]["count1"],
        "pat_count"
    );
    assert_eq!(
        feature(&written, "Pattern1")["pattern"]["spacing1"],
        "pat_spacing"
    );
    assert_eq!(feature(&written, "Pattern1")["features"], json!([6]));
    assert_eq!(feature(&written, "Extrude2")["operation"], "new_body");
    assert_eq!(written["features"].as_array().unwrap().len(), 9);
    assert!(written["features"]
        .as_array()
        .unwrap()
        .iter()
        .all(|feature| feature["type"] != "import"));
    let again = write_back(decode(&written).ir()).expect("synthesized chain writes again");
    assert_eq!(again["features"].as_array().unwrap().len(), 9);
    assert!(again["features"]
        .as_array()
        .unwrap()
        .iter()
        .all(|feature| feature["type"] != "import"));
    assert_eq!(feature(&again, "Extrude2")["operation"], "new_body");
    if let Some(cli) = solidcraft_cli() {
        let version = Command::new(&cli).arg("--version").output().unwrap();
        let version_text = format!(
            "{}{}",
            String::from_utf8_lossy(&version.stdout),
            String::from_utf8_lossy(&version.stderr)
        );
        assert!(version_text.contains("0.60.2"), "{version_text}");
        let expected = volume(&evaluate(&cli, "chain-in", &document));
        close(volume(&evaluate(&cli, "chain-out", &written)), expected);
        close(volume(&evaluate(&cli, "chain-again", &again)), expected);
    }
}

#[test]
fn pattern_method_follows_the_seed_and_a_mismatch_is_refused() {
    let blind = blind_cut_pattern();
    let hole = hole_pattern("hole-method", 20.0, "10", "15 mm");
    let through = through_all_pattern();
    let decoded_blind = decode(&blind);
    let decoded_hole = decode(&hole);
    let decoded_through = decode(&through);
    assert_eq!(
        saved(decoded_blind.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]
            ["method"]["kind"],
        "identical"
    );
    assert_eq!(
        saved(decoded_hole.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]["method"],
        json!({"kind": "adjust", "value": {"against": "model_before"}})
    );
    assert!(
        saved(decoded_through.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]
            .get("method")
            .is_none()
    );
    write_back(decoded_blind.ir()).expect("blind identical writes");
    write_back(decoded_hole.ir()).expect("hole adjust writes");
    write_back(decoded_through.ir()).expect("unstated through-all writes");
    for (ir, method) in [
        (
            decoded_blind.ir().clone(),
            Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelBefore),
            }),
        ),
        (
            decoded_blind.ir().clone(),
            Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelSoFar),
            }),
        ),
        (decoded_hole.ir().clone(), Some(PatternMethod::Identical)),
        (
            decoded_hole.ir().clone(),
            Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelSoFar),
            }),
        ),
        (
            decoded_hole.ir().clone(),
            Some(PatternMethod::Adjust { against: None }),
        ),
        (decoded_through.ir().clone(), Some(PatternMethod::Identical)),
        (
            decoded_through.ir().clone(),
            Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelBefore),
            }),
        ),
        (
            decoded_through.ir().clone(),
            Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelSoFar),
            }),
        ),
    ] {
        let mut changed = ir;
        set_method(&mut changed, method);
        assert!(
            write_back(&changed).is_err(),
            "mismatched method was accepted"
        );
    }
}

#[test]
fn stepped_plate_distinguishes_a_rigid_cut_from_a_hole() {
    let blind = stepped_blind_cut();
    let hole = stepped_hole();
    let decoded_blind = decode(&blind);
    let decoded_hole = decode(&hole);
    assert_eq!(
        saved(decoded_blind.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]
            ["method"]["kind"],
        "identical"
    );
    assert_eq!(
        saved(decoded_hole.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]["method"]
            ["value"]["against"],
        "model_before"
    );
    let written_blind = write_back(decoded_blind.ir()).expect("blind pattern writes");
    let written_hole = write_back(decoded_hole.ir()).expect("hole pattern writes");
    if let Some(cli) = solidcraft_cli() {
        let blind_volume = volume(&evaluate(&cli, "step-blind", &blind));
        let hole_volume = volume(&evaluate(&cli, "step-hole", &hole));
        close(blind_volume, 46_720.0);
        close(hole_volume, 48_000.0 - 400.0 * std::f64::consts::PI);
        assert!((hole_volume - (48_000.0 - 320.0 * std::f64::consts::PI)).abs() > 1.0);
        close(
            volume(&evaluate(&cli, "step-blind-out", &written_blind)),
            blind_volume,
        );
        close(
            volume(&evaluate(&cli, "step-hole-out", &written_hole)),
            hole_volume,
        );
    }
}

#[test]
fn a_hole_pattern_inside_the_seed_removes_both_cylinders() {
    let overlap = hole_pattern("overlap-5", 20.0, "10", "5 mm");
    let apart = hole_pattern("overlap-15", 20.0, "10", "15 mm");
    let pair = two_holes();
    if let Some(cli) = solidcraft_cli() {
        let plate = 80.0 * 40.0 * 20.0;
        let overlap_removed = plate - volume(&evaluate(&cli, "overlap-5", &overlap));
        let apart_removed = plate - volume(&evaluate(&cli, "overlap-15", &apart));
        let pair_removed = plate - volume(&evaluate(&cli, "two-holes", &pair));
        close(overlap_removed, 2_000.0 * std::f64::consts::PI);
        close(apart_removed, circle_union(10.0, 15.0, 10.0));
        close(pair_removed, circle_union(10.0, 5.0, 10.0));
        assert!((overlap_removed - pair_removed).abs() > 1.0);
    }
    let decoded = decode(&overlap);
    assert_eq!(
        saved(decoded.ir(), "Pattern1")["definition"]["operation"]["value"]["seeds"]["method"]
            ["value"]["against"],
        "model_before"
    );
    let mut changed = decoded.ir().clone();
    set_method(
        &mut changed,
        Some(PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelSoFar),
        }),
    );
    assert!(write_back(&changed).is_err());
}

#[test]
fn circular_parameters_write_their_names() {
    let full = circular("pat_count", "360 deg", "full-turn");
    let turn = circular("pat_count", "turn", "named-angle");
    let full_written = write_back(decode(&full).ir()).unwrap();
    let turn_written = write_back(decode(&turn).ir()).unwrap();
    assert_eq!(
        feature(&full_written, "Pattern1")["pattern"]["count"],
        "pat_count"
    );
    assert_eq!(
        feature(&full_written, "Pattern1")["pattern"]["angle"],
        "360 deg"
    );
    assert_eq!(
        feature(&turn_written, "Pattern1")["pattern"]["count"],
        "pat_count"
    );
    assert_eq!(
        feature(&turn_written, "Pattern1")["pattern"]["angle"],
        "turn"
    );
}

fn blind_cut_pattern() -> Value {
    let mut features = plate(40.0, 30.0, "10 mm");
    features.push(rectangle(
        3,
        "SketchCut",
        origin("XY"),
        [[10.0, 10.0], [18.0, 10.0], [18.0, 18.0], [10.0, 18.0]],
    ));
    features.push(json!({
        "id": 4, "name": "Cut1", "suppressed": false, "type": "extrude",
        "sketch": 3, "profiles": {"type": "all"}, "operation": "cut",
        "participants": ["Body1"],
        "extent": {"distance": "4 mm", "direction": "negative"}
    }));
    features.push(json!({
        "id": 5, "name": "Pattern1", "suppressed": false, "type": "pattern",
        "features": [4],
        "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "12 mm"}
    }));
    document("blind", json!([]), features)
}

fn through_all_pattern() -> Value {
    let mut features = plate(40.0, 30.0, "10 mm");
    features.push(rectangle(
        3,
        "SketchCut",
        origin("XY"),
        [[10.0, 10.0], [18.0, 10.0], [18.0, 18.0], [10.0, 18.0]],
    ));
    features.push(json!({
        "id": 4, "name": "Cut1", "suppressed": false, "type": "extrude",
        "sketch": 3, "profiles": {"type": "all"}, "operation": "cut",
        "participants": ["Body1"],
        "extent": {"distance": "1 mm", "direction": "negative", "through_all": true}
    }));
    features.push(json!({
        "id": 5, "name": "Pattern1", "suppressed": false, "type": "pattern",
        "features": [4],
        "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "12 mm"}
    }));
    document("through", json!([]), features)
}

fn hole_pattern(name: &str, diameter: f64, depth: &str, spacing: &str) -> Value {
    let mut features = plate(80.0, 40.0, "20 mm");
    features.push(json!({
        "id": 3, "name": "Hole1", "suppressed": false, "type": "hole",
        "position": [30.0, 20.0, 20.0], "direction": [0.0, 0.0, -1.0],
        "diameter": diameter.to_string(), "depth": depth, "hole": {"type": "simple"}
    }));
    features.push(json!({
        "id": 4, "name": "Pattern1", "suppressed": false, "type": "pattern",
        "features": [3],
        "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": spacing}
    }));
    document(name, json!([]), features)
}

fn two_holes() -> Value {
    let mut features = plate(80.0, 40.0, "20 mm");
    features.push(json!({
        "id": 3, "name": "Hole1", "suppressed": false, "type": "hole",
        "position": [30.0, 20.0, 20.0], "direction": [0.0, 0.0, -1.0],
        "diameter": "20", "depth": "10", "hole": {"type": "simple"}
    }));
    features.push(json!({
        "id": 4, "name": "Hole2", "suppressed": false, "type": "hole",
        "position": [35.0, 20.0, 20.0], "direction": [0.0, 0.0, -1.0],
        "diameter": "20", "depth": "10", "hole": {"type": "simple"}
    }));
    document("two-holes", json!([]), features)
}

fn stepped_blind_cut() -> Value {
    let features = vec![
        rectangle(
            1,
            "SketchBase",
            origin("XY"),
            [[0.0, 0.0], [80.0, 0.0], [80.0, 40.0], [0.0, 40.0]],
        ),
        json!({
            "id": 2, "name": "Base", "suppressed": false, "type": "extrude",
            "sketch": 1, "profiles": {"type": "all"}, "operation": "new_body",
            "extent": {"distance": "10 mm", "direction": "positive"}
        }),
        rectangle(
            3,
            "SketchPad",
            origin("XY"),
            [[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]],
        ),
        json!({
            "id": 4, "name": "Pad", "suppressed": false, "type": "extrude",
            "sketch": 3, "profiles": {"type": "all"}, "operation": "join",
            "participants": ["Body1"],
            "extent": {"distance": "10 mm", "start_offset": "10 mm", "direction": "positive"}
        }),
        rectangle(
            5,
            "SketchCut",
            json!({"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "20 mm"}),
            [[6.0, 16.0], [14.0, 16.0], [14.0, 24.0], [6.0, 24.0]],
        ),
        json!({
            "id": 6, "name": "Cut1", "suppressed": false, "type": "extrude",
            "sketch": 5, "profiles": {"type": "all"}, "operation": "cut",
            "participants": ["Body1"],
            "extent": {"distance": "15 mm", "direction": "negative"}
        }),
        json!({
            "id": 7, "name": "Pattern1", "suppressed": false, "type": "pattern",
            "features": [6],
            "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "40 mm"}
        }),
    ];
    document("step-blind", json!([]), features)
}

fn stepped_hole() -> Value {
    let mut features = stepped_blind_cut()["features"].as_array().unwrap().clone();
    features.truncate(4);
    features.push(json!({
        "id": 5, "name": "Hole1", "suppressed": false, "type": "hole",
        "position": [10.0, 20.0, 20.0], "direction": [0.0, 0.0, -1.0],
        "diameter": "8", "depth": "15", "hole": {"type": "simple"}
    }));
    features.push(json!({
        "id": 6, "name": "Pattern1", "suppressed": false, "type": "pattern",
        "features": [5],
        "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "2", "spacing1": "40 mm"}
    }));
    document("step-hole", json!([]), features)
}

fn circular(count: &str, angle: &str, name: &str) -> Value {
    let mut features = plate(20.0, 20.0, "10 mm");
    let params = if angle == "turn" {
        json!([
            {"name": "pat_count", "expr": "4", "unit": "", "model": false},
            {"name": "turn", "expr": "90 deg", "unit": "deg", "model": false}
        ])
    } else {
        json!([{"name": "pat_count", "expr": "4", "unit": "", "model": false}])
    };
    features.push(json!({
        "id": 3, "name": "Pattern1", "suppressed": false, "type": "pattern",
        "features": [2],
        "pattern": {
            "type": "circular",
            "origin": [0.0, 0.0, 0.0],
            "axis": [0.0, 0.0, 1.0],
            "count": count,
            "angle": angle
        }
    }));
    document(name, params, features)
}
