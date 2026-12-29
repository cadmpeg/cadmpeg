// SPDX-License-Identifier: Apache-2.0
//! Hand-built welds, routes, motions, contact sets, and rules of one scope,
//! stated in their wire form.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

use crate::document::Design;

fn id(kind: &str, key: &str) -> String {
    format!("test:design:{kind}#{key}")
}

/// A named pick set of the bodies of `features`.
pub fn bodies(features: &[&str]) -> Value {
    let picks = features.iter().map(|feature| {
        json!({"target": {"kind": "entity", "value": {"kind": "generated", "value": {
            "kind": "body", "feature": id("feature", feature)
        }}}})
    });
    json!({"at": {"kind": "current"}, "picks": {"kind": "named", "value": picks.collect::<Vec<_>>()}})
}

fn expression(text: &str) -> Value {
    json!({"kind": "neutral", "value": {"text": text, "refs": [], "measures": []}})
}

/// One record of each arena that a scope's list of welds, routes, motions,
/// contact sets, and rules fills. The scope holds the joint `joint`, the
/// parameter `parameter`, and the sketch `sketch`.
pub fn scope_records(key: &str, joint: &str, parameter: &str, sketch: &str) -> Design {
    let scope = id("definition", key);
    let joint = id("feature", joint);
    let parameter = id("parameter", parameter);
    let turn = json!({"kind": "rotation", "axis": "z"});
    let options = json!({});
    Design {
        welds: vec![json::from_value(json!({
            "id": id("weld", key), "scope": scope, "name": "Frame", "number": 3, "position": 0,
            "suppressed": false,
            "operands": [{"role": "test:line", "points": [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]}],
            "arrow_side": {
                "kind": {"kind": "groove", "value": {"kind": "double_v"}},
                "penetration": {"kind": "partial"}, "contour": {"kind": "convex"},
                "size": {"depth": 4.0, "by_leg": false},
            },
            "other_side": {"kind": {"kind": "fillet"}, "size": {"throat": 3.0, "by_leg": false}},
            "preparation": {"root": {"kind": "backing_run"}, "root_gap": 1.0, "angle": 1.0},
            "run": {
                "intermittent": {"count": 4, "length": 20.0, "pitch": 50.0, "staggered": true},
                "extent": {"start": 5.0, "length": 200.0},
                "corners": {"kind": "wrapped"}, "start": {"kind": "square"}, "end": {"kind": "tapered"},
            },
            "passes": [1, 2],
            "symbol": {"all_around": false, "field_weld": true, "standard": "ISO 2553", "tail": "A"},
            "procedure": {
                "process": "135", "low_hydrogen": true, "density": 7.85e-6,
                "examinations": [{"method": "VT", "extent": 1.0}],
            },
            "bodies": [], "native_options": options, "source_settings": options,
        }))
        .unwrap()],
        cable_routes: vec![json::from_value(json!({
            "id": id("cable-route", key), "scope": scope, "name": "Supply",
            "section": {"kind": "ribbon", "width": 12.0, "thickness": 1.0},
            "anchors": [
                {"path": [], "point": [0.0, 0.0, 0.0], "rounded": false, "sliding": false,
                 "direction": [0.0, 0.0, 1.0], "native_options": options},
                {"path": [], "point": [50.0, 0.0, 0.0], "bend_radius": 5.0, "rounded": true,
                 "sliding": true, "native_options": options},
            ],
            "span_lengths": [60.0],
            "installed": {
                "spans": [{"length": 60.0, "points": [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0]]}],
                "anchors": [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0]],
                "directions": [[0.0, 0.0, 1.0], null],
            },
            "native_options": options, "source_settings": options,
        }))
        .unwrap()],
        motion_studies: vec![json::from_value(json!({
            "id": id("motion-study", key), "scope": scope, "name": "Open", "steps": 20,
            "step_duration": 0.05,
            "joints": [{
                "joint": joint, "axis": turn,
                "keys": [
                    {"step": 0.0, "value": 0.0},
                    {"step": 10.0, "value": 1.5, "expression": expression("90[deg]")},
                    {"step": 10.0, "value": 2.0},
                ],
                "segments": [{"kind": "ease_in_out"}, {"kind": "hold"}],
            }],
            "configurations": [],
            "parameters": [{"step": 5, "parameter": parameter, "value": expression("12[mm]")}],
            "native_options": options,
        }))
        .unwrap()],
        motion_traces: vec![json::from_value(json!({
            "id": id("motion-trace", key), "scope": scope, "sketch": id("sketch", sketch),
            "curve": "wire", "path": [],
            "point": tagged("entity", bodies(&["extrude"])),
            "motion": {"kind": "joint", "joint": joint, "axis": turn, "from": 0.0, "to": 1.0},
            "samples": 24, "positions": [{"x": 1.0, "y": 0.0, "z": 5.0}, {"x": 0.0, "y": 1.0, "z": 5.0}], "native_options": options,
        }))
        .unwrap()],
        contact_sets: vec![json::from_value(json!({
            "id": id("contact-set", key), "scope": scope, "purpose": "intended",
            "members": tagged("selected", bodies(&["extrude", "fillet"])), "active": true,
            "reason": "press fit", "native_options": options,
        }))
        .unwrap()],
        configuration_rules: vec![json::from_value(json!({
            "id": id("configuration-rules", key), "scope": scope,
            "rules": [
                {"name": "Long", "active": true, "enforcement": "edit",
                 "condition": {"kind": "all", "conditions": [
                    {"kind": "compare", "parameter": parameter, "operator": "greater", "value": expression("10[mm]")},
                    {"kind": "not", "condition":
                        {"kind": "suppression", "feature": joint, "suppressed": true}},
                 ]},
                 "effect": {"kind": "range", "parameter": parameter, "minimum": expression("1[mm]")},
                 "native_options": options},
                {"active": false, "enforcement": "activation", "condition": {"kind": "always"},
                 "effect": {"kind": "set_suppression", "feature": joint, "suppressed": false},
                 "native_options": options},
            ],
        }))
        .unwrap()],
        ..Design::default()
    }
}

fn tagged(kind: &str, mut value: Value) -> Value {
    value["kind"] = json!(kind);
    value
}
