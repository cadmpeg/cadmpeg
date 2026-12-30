// SPDX-License-Identifier: Apache-2.0
//! An Assembly states its design scope: its mates are `Joint` features and
//! its fixed occurrences are grounded (§5.1, §6.7).
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::reader::id;
use crate::test_support::assembly::{bundle, definition, grounded_ids, mate, nested};
use crate::test_support::review::{cadir_round_trip, omitted, validate};

fn decode(definition: serde_json::Value) -> cadmpeg_ir::codec::DecodeResult {
    crate::test_support::codec()
        .decode(
            &mut std::io::Cursor::new(bundle(definition)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

#[test]
fn shallow_assembly_omits_design_and_reports_it_at_geometry_depth() {
    let mut root = definition();
    root["rootAssembly"]["features"] = json!([mate("hinge", "REVOLUTE")]);
    for depth in [DecodeDepth::Container, DecodeDepth::Geometry] {
        let result = crate::test_support::codec()
            .decode(
                &mut std::io::Cursor::new(bundle(root.clone())),
                &DecodeOptions {
                    demand: depth.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap();
        assert!(result.ir().design.features.is_empty());
        assert!(result.ir().design.scopes.is_empty());
        if depth == DecodeDepth::Geometry {
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "depth.not-delivered"));
        }
        validate(result);
    }
}

fn joint(result: &cadmpeg_ir::codec::DecodeResult, key: &str) -> serde_json::Value {
    let wire = cadmpeg_core::serde_erase::json::to_value(result.ir()).unwrap();
    wire["design"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["id"] == id("joint", key))
        .unwrap_or_else(|| panic!("{key}: {:?}", result.report().losses))
        .clone()
}

#[test]
fn a_mate_is_a_joint_feature_of_the_assembly_scope() {
    let mut root = definition();
    root["rootAssembly"]["features"] = json!([mate("hinge", "REVOLUTE")]);
    let result = decode(root);
    let hinge = joint(&result, "[]:hinge");
    let operation = &hinge["definition"]["operation"]["value"];
    assert_eq!(
        operation["kind"],
        json!({"kind":"motion","value":{"motion":{"kind":"revolute","value":{"axis":"z"}},
            "offset":{},"limits":[],"drives":[]}})
    );
    assert_eq!(operation["alignment"], json!({"kind":"aligned"}));
    assert_eq!(hinge["suppressed"], json!({"kind":"literal","value":false}));
    let first = &operation["connectors"][0];
    assert_eq!(first["kind"], "frame");
    let pick = &first["inputs"][0]["reference"]["value"]["picks"]["value"][0];
    assert_eq!(pick["target"], json!({"kind":"component"}));
    assert_eq!(
        pick["context"]["value"],
        json!([{"occurrence":{"kind":"occurrence","value":id("occurrence", "[\"first\"]")}}])
    );
    assert_eq!(
        first["resolved"]["origin"],
        json!({"x":1.0,"y":2.0,"z":3.0})
    );
    let ir = result.ir();
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| {
            ir.model.product_definitions.iter().any(|definition| {
                definition.id == scope.definition && !definition.occurrences.is_empty()
            })
        })
        .unwrap();
    let grounded: Vec<_> = scope
        .occurrences
        .iter()
        .filter(|(_, design)| design.grounded == Some(true))
        .map(|(occurrence, _)| occurrence.as_str())
        .collect();
    assert_eq!(grounded, [id("occurrence", "[\"first\"]")]);
    validate(result);
}

#[test]
fn a_mate_a_sub_assembly_lists_names_it_and_starts_its_paths_there() {
    let result = decode(nested());
    let hinge = joint(&result, "[\"sub\"]:nestedMate");
    assert!(hinge["component"].is_string(), "{hinge}");
    let pick = &hinge["definition"]["operation"]["value"]["connectors"][1]["inputs"][0]
        ["reference"]["value"]["picks"]["value"][0];
    assert_eq!(
        pick["context"]["value"],
        json!([{"occurrence":{"kind":"occurrence","value":id("occurrence", "[\"sub\",\"second\"]")}}])
    );
    validate(result);
}

#[test]
fn a_cadir_write_carries_the_mates() {
    let mut root = definition();
    root["rootAssembly"]["features"] = json!([mate("hinge", "REVOLUTE")]);
    let result = decode(root);
    let (written, losses) = cadir_round_trip(&result);
    assert_eq!(written.design.features, result.ir().design.features);
    assert!(omitted(&losses, &id("joint", "fixed:[\"first\"]")).is_empty());
    assert_eq!(grounded_ids(result.ir()), [id("occurrence", "[\"first\"]")]);
    assert!(
        omitted(&losses, &id("joint", "[]:hinge")).is_empty(),
        "{losses:#?}"
    );
}

fn with_second_z(kind: &str, z: [f64; 3]) -> serde_json::Value {
    let mut root = definition();
    let mut joint = mate("joint", kind);
    let [x, y] = if z[2] == 0.0 {
        [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    } else {
        [[1.0, 0.0, 0.0], [0.0, z[2], 0.0]]
    };
    let frame = &mut joint["featureData"]["matedEntities"][1]["matedCS"];
    frame["xAxis"] = json!(x);
    frame["yAxis"] = json!(y);
    frame["zAxis"] = json!(z);
    root["rootAssembly"]["features"] = json!([joint]);
    root
}

fn unresolved_frames(result: &cadmpeg_ir::codec::DecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| crate::loss::OnshapeLossCode::MateFrameUnresolved.matches(loss))
        .count()
}

#[test]
fn a_ball_mate_states_no_axis_sense_in_any_pose() {
    for z in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]] {
        let result = decode(with_second_z("BALL", z));
        let ball = joint(&result, "[]:joint");
        let operation = &ball["definition"]["operation"]["value"];
        assert_eq!(operation["kind"]["value"]["motion"]["kind"], "ball");
        assert!(operation["alignment"].is_null(), "{z:?}: {operation}");
        assert_eq!(unresolved_frames(&result), 0, "{z:?}");
        validate(result);
    }
    let square = decode(with_second_z("REVOLUTE", [1.0, 0.0, 0.0]));
    assert_eq!(unresolved_frames(&square), 1);
}

#[test]
fn reversed_mate_bounds_give_up_only_their_axis() {
    let mut root = definition();
    let mut slot = mate("slot", "PIN_SLOT");
    slot["parameters"] = json!([
        {"parameterId":"limitsEnabled","value":true},
        {"parameterId":"limitXMin","expression":"20 mm"},
        {"parameterId":"limitXMax","expression":"10 mm"},
        {"parameterId":"limitAxialZMin","expression":"-10 deg"},
        {"parameterId":"limitAxialZMax","expression":"10 deg"}
    ]);
    root["rootAssembly"]["features"] = json!([slot]);
    let result = decode(root);
    let slot = joint(&result, "[]:slot");
    let limits = &slot["definition"]["operation"]["value"]["kind"]["value"]["limits"];
    assert_eq!(limits.as_array().unwrap().len(), 1, "{limits}");
    assert_eq!(limits[0]["kind"], "rotation");
    let unread: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| crate::loss::OnshapeLossCode::MateLimitsUnresolved.matches(loss))
        .collect();
    assert_eq!(unread.len(), 1);
    for name in ["limitXMin", "limitXMax"] {
        assert!(unread[0].message.contains(name), "{}", unread[0].message);
    }
    assert_eq!(result.ir().design.parameters.len(), 2);
    validate(result);
}

#[test]
fn skewed_mate_at_89_degrees_leaves_alignment_unstated() {
    let angle = 89.0_f64.to_radians();
    let z = [angle.sin(), 0.0, angle.cos()];
    let x = [angle.cos(), 0.0, -angle.sin()];
    for kind in ["PLANAR", "REVOLUTE", "BALL"] {
        let mut root = with_second_z(kind, z);
        let frame =
            &mut root["rootAssembly"]["features"][0]["featureData"]["matedEntities"][1]["matedCS"];
        frame["xAxis"] = json!(x);
        frame["yAxis"] = json!([0.0, 1.0, 0.0]);
        let result = decode(root);
        if kind == "PLANAR" {
            assert!(
                result.ir().design.features.is_empty(),
                "skewed PLANAR mate must not project with an assumed axis sense"
            );
            assert_eq!(unresolved_frames(&result), 1);
        } else {
            let entry = joint(&result, "[]:joint");
            let operation = &entry["definition"]["operation"]["value"];
            assert!(operation["alignment"].is_null(), "{kind}: {operation}");
            assert_eq!(unresolved_frames(&result), usize::from(kind != "BALL"));
        }
    }
}
