// SPDX-License-Identifier: Apache-2.0
//! Saved views, material data, and the welds, routes, motions, contact sets,
//! and rules of a design: encode, decode, and the round trip.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json::from_value;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::physics::PhysicalMaterial;
use cadmpeg_ir::unknown::part::gives_up;
use cadmpeg_ir::views::{SavedView, ViewProjection};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use crate::loss::UsdLossCode;
use crate::test_support::{decode, decode_bytes, encode};

/// A part with one parameter and one feature. The layer unit is 10 mm.
const PART: &str = r#"#usda 1.0
(
    defaultPrim = "Part"
    metersPerUnit = 0.01
    upAxis = "Z"
)
def Xform "Part"
{
    def Cube "Blank"
    {
        double size = 2
    }
    def CadmpegDesign "Design"
    {
        rel cadmpeg:design:histories = </Part/Design/Timeline>
        def Scope "Parameters"
        {
            def CadmpegParameter "Width"
            {
                double cadmpeg:parameter:value = 2.5
                uniform int4 cadmpeg:parameter:dimension = (1, 0, 0, 0)
                uniform token cadmpeg:parameter:kind = "quantity"
                uniform token cadmpeg:parameter:definition = "driven"
            }
        }
        def CadmpegHistory "Timeline"
        {
            uniform token cadmpeg:history:order = "ordered"
            uniform token cadmpeg:history:role = "timeline"
            rel cadmpeg:history:members = </Part/Design/Profile>
        }
        def CadmpegSketch "Sketch"
        {
            uniform token cadmpeg:sketch:space = "planar"
            custom rel cadmpeg:op:_references = </Part/Design/Profile>
            custom uniform int64 cadmpeg:op:owner:_ref = 0
            custom uniform int64 cadmpeg:op:plane:after:_count = 0
            custom uniform int64 cadmpeg:op:plane:inputs:_count = 0
            custom uniform string cadmpeg:op:plane:kind = "placed"
            custom uniform bool cadmpeg:op:plane:resolvedIn:_empty = true
            custom uniform string cadmpeg:op:solve:status = "current"
        }
        def CadmpegFeature "Profile"
        {
            uniform token cadmpeg:feature:operation = "sketch"
            custom rel cadmpeg:op:_references = </Part/Design/Sketch>
            custom uniform int64 cadmpeg:op:operation:_ref = 0
        }
    }
}
"#;

/// The part, and the identities of its definition, parameter, feature, and
/// sketch.
fn part() -> (CadIr, [String; 4]) {
    let ir = decode(PART).ir().clone();
    let names = [
        ir.design.scopes[0].definition.to_string(),
        ir.design.parameters[0].id.to_string(),
        ir.design.features[0].id.to_string(),
        ir.design.sketches[0].id.to_string(),
    ];
    (ir, names)
}

fn round_trip(ir: &CadIr) -> (String, CadIr) {
    let (text, report) = encode(ir);
    let unwritten = UsdLossCode::ExportDesignNotWritten.kind();
    assert!(
        report.losses.iter().all(|loss| loss.code != unwritten),
        "{:?}",
        report.losses
    );
    let back = decode_bytes(text.as_bytes());
    let given_up: Vec<&str> = back
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(given_up, Vec::<&str>::new(), "{text}");
    let unread = UsdLossCode::PropertyNotTransferred.kind();
    let mut losses = back.report().losses.iter();
    let unread = losses.find(|loss| loss.code == unread);
    assert!(unread.is_none(), "{unread:?}");
    (text, back.ir().clone())
}

fn picked(kind: &str, feature: &str) -> Value {
    json!({
        "kind": kind,
        "at": { "kind": "current" },
        "picks": { "kind": "named", "value": [{ "target": { "kind": "entity", "value": {
            "kind": "generated", "value": { "kind": "body", "feature": feature },
        } } }] },
    })
}

#[test]
fn the_records_of_a_scope_round_trip() {
    let (mut ir, [scope, parameter, feature, sketch]) = part();
    let turn = json!({ "kind": "rotation", "axis": "z" });
    let text = |text: &str| json!({ "kind": "neutral", "value": { "text": text, "refs": [], "measures": [] } });
    let none = json!({});
    let design = &mut ir.design;
    design.welds = vec![from_value(json!({
        "id": "test:design:weld#1", "scope": scope, "name": "Frame", "number": 3, "position": 0,
        "suppressed": false,
        "operands": [{ "role": "test:line", "points": [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]] }],
        "arrow_side": {
            "kind": { "kind": "groove", "value": { "kind": "double_v" } },
            "penetration": { "kind": "partial" },
            "size": { "depth": 4.0, "by_leg": false },
        },
        "other_side": { "kind": { "kind": "fillet" }, "size": { "throat": 3.0, "by_leg": false } },
        "preparation": { "root": { "kind": "backing_run" }, "root_gap": 1.0, "angle": 1.0 },
        "run": { "intermittent": { "count": 4, "length": 20.0, "pitch": 50.0, "staggered": true } },
        "passes": [1, 2],
        "symbol": { "all_around": false, "field_weld": true, "standard": "ISO 2553" },
        "procedure": { "process": "135", "low_hydrogen": true, "examinations": [] },
        "bodies": [feature], "native_options": none, "source_settings": none,
    }))
    .expect("a weld")];
    design.cable_routes = vec![from_value(json!({
        "id": "test:design:cable-route#1", "scope": scope, "name": "Supply",
        "section": { "kind": "ribbon", "width": 12.0, "thickness": 1.0 },
        "anchors": [
            { "path": [], "point": [0.0, 0.0, 0.0], "rounded": false, "sliding": false,
              "direction": [0.0, 0.0, 1.0], "native_options": none },
            { "path": [], "point": [50.0, 0.0, 0.0], "bend_radius": 5.0, "rounded": true,
              "sliding": true, "native_options": none },
        ],
        "span_lengths": [60.0],
        "installed": {
            "spans": [{ "length": 60.0, "points": [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0]] }],
            "anchors": [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0]],
            "directions": [[0.0, 0.0, 1.0], null],
        },
        "native_options": none, "source_settings": none,
    }))
    .expect("a cable route")];
    design.motion_studies = vec![from_value(json!({
        "id": "test:design:motion-study#1", "scope": scope, "name": "Open", "steps": 20,
        "step_duration": 0.05,
        "joints": [{
            "joint": feature, "axis": turn,
            "keys": [
                { "step": 0.0, "value": 0.0 },
                { "step": 10.0, "value": 1.5, "expression": text("90[deg]") },
                { "step": 10.0, "value": 2.0 },
            ],
            "segments": [{ "kind": "ease_in_out" }, { "kind": "hold" }],
        }],
        "configurations": [],
        "parameters": [{ "step": 5, "parameter": parameter, "value": text("12[mm]") }],
        "native_options": none,
    }))
    .expect("a motion study")];
    design.motion_traces = vec![from_value(json!({
        "id": "test:design:motion-trace#1", "scope": scope, "sketch": sketch,
        "curve": "wire", "path": [], "point": picked("entity", &feature),
        "motion": { "kind": "joint", "joint": feature, "axis": turn, "from": 0.0, "to": 1.0 },
        "samples": 24, "positions": [[0.0, 0.0, 0.0], [0.0, 8.0, 0.0]],
        "native_options": none,
    }))
    .expect("a motion trace")];
    design.contact_sets = vec![from_value(json!({
        "id": "test:design:contact-set#1", "scope": scope, "purpose": "intended",
        "members": picked("selected", &feature), "active": true,
        "reason": "press fit", "native_options": none,
    }))
    .expect("a contact set")];
    design.configuration_rules = vec![from_value(json!({
        "id": "test:design:configuration-rules#1", "scope": scope,
        "rules": [
            { "name": "Long", "active": true, "enforcement": "edit",
              "condition": { "kind": "all", "conditions": [
                { "kind": "compare", "parameter": parameter, "operator": "greater",
                  "value": text("10[mm]") },
                { "kind": "not", "condition":
                    { "kind": "suppression", "feature": feature, "suppressed": true } },
              ] },
              "effect": { "kind": "range", "parameter": parameter, "minimum": text("1[mm]") },
              "native_options": none },
            { "active": false, "enforcement": "activation", "condition": { "kind": "always" },
              "effect": { "kind": "set_suppression", "feature": feature, "suppressed": false },
              "native_options": none },
        ],
    }))
    .expect("configuration rules")];

    let (text, back) = round_trip(&ir);
    let mut expected = ir.design;
    macro_rules! same {
        ($($arena:ident)*) => {$(
            assert_eq!(back.design.$arena.len(), 1, "{}: {text}", stringify!($arena));
            expected.$arena[0].id = back.design.$arena[0].id.clone();
            assert_eq!(back.design.$arena, expected.$arena, "{text}");
        )*};
    }
    same!(welds cable_routes motion_studies motion_traces contact_sets configuration_rules);
    // The cable is 12 mm wide, and the layer unit is the metre.
    assert_eq!(text.matches("def BasisCurves").count(), 2, "{text}");
    assert!(text.contains("float[] widths = [0.012]"), "{text}");
}

fn view(definition: Option<&str>, name: &str) -> SavedView {
    let mut view: SavedView = from_value(json!({
        "id": format!("test:model:saved-view#{name}"), "name": name, "home": false,
        "camera": {
            "eye": [0.0, -100.0, 20.0], "target": [0.0, 0.0, 20.0], "up": [0.0, 0.0, 1.0],
            "projection": { "kind": "perspective", "field_of_view": 0.75 },
        },
        "section": {
            "planes": [{ "origin": [1.0, 0.0, 0.0], "normal": [1.0, 0.0, 0.0], "active": true }],
            "hatched": true,
        },
    }))
    .expect("a saved view");
    view.definition = definition.map(|id| from_value(json!(id)).expect("a definition identity"));
    view
}

#[test]
fn a_saved_view_is_a_camera_of_the_stage() {
    let (mut ir, [definition, ..]) = part();
    ir.model.saved_views = vec![view(Some(&definition), "Front")];
    let (text, back) = round_trip(&ir);
    assert!(text.contains("def Camera"), "{text}");
    assert!(!text.contains("cadmpeg:op:camera"), "{text}");
    let [read] = back.model.saved_views.as_slice() else {
        panic!("{text}");
    };
    let source = &ir.model.saved_views[0];
    assert_eq!(read.name, source.name);
    assert_eq!(read.definition, source.definition);
    assert_eq!(read.home, source.home);
    assert_eq!(read.section, source.section);
    // A Camera states its values in binary32.
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-4, "{a} {b}\n{text}");
    let (read, source) = (
        read.camera.as_ref().expect("a camera"),
        source.camera.as_ref().expect("a camera"),
    );
    for (a, b) in [(read.eye, source.eye), (read.target, source.target)] {
        let (a, b) = (a.get(), b.get());
        near(a.x, b.x);
        near(a.y, b.y);
        near(a.z, b.z);
    }
    let ViewProjection::Perspective { field_of_view } = read.projection else {
        panic!("{read:?}");
    };
    near(field_of_view.get(), 0.75);
}

/// The coordinates of the view are not those of a prim that holds records.
#[test]
fn a_view_of_a_part_that_no_root_shows_keeps_its_camera_in_the_record() {
    let (mut ir, [definition, ..]) = part();
    ir.model.occurrences[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("a placement"),
    );
    ir.model.saved_views = vec![view(None, "Document"), view(Some(&definition), "Part")];
    let (text, back) = round_trip(&ir);
    assert_eq!(text.matches("def Camera").count(), 1, "{text}");
    let read = back
        .model
        .saved_views
        .iter()
        .find(|view| view.name.as_deref() == Some("Document"))
        .expect("the view of the document");
    assert_eq!(read.camera, ir.model.saved_views[0].camera);
}

#[test]
fn the_data_of_a_material_that_no_collider_binds_round_trips() {
    let (mut ir, _) = part();
    let material: PhysicalMaterial = from_value(json!({
        "id": "test:model:physical-material#1", "name": "Beech", "density": 7.2e-7,
        "data": {
            "designation": "D40", "family": "wood", "description": "Dried \"beech\"",
            "other_designations": ["LH40"], "similar_to": [],
            "sources": [{ "key": "en338", "title": "EN 338", "kind": "public_reference" }],
            "properties": [
                { "value": { "kind": "elasticity", "model": {
                    "kind": "orthotropic", "axes": "wood_grain",
                    "young_moduli": [1.3e10, 8.6e8, 8.6e8],
                    "shear_moduli": [8.1e8, 8.1e7, 8.1e8],
                    "poisson_ratios": [0.4, 0.5, 0.03] } },
                  "conditions": { "temperature": 293.15, "moisture": 0.12,
                                  "thickness": [18.0, null] },
                  "basis": "characteristic", "source": "en338" },
                { "value": { "kind": "density", "density": 7.2e-7 }, "conditions": { "thickness": [null, null] } },
            ],
        },
    }))
    .expect("a material");
    ir.model.physical_materials = vec![material];
    let (text, back) = round_trip(&ir);
    let [read] = back.model.physical_materials.as_slice() else {
        panic!("{text}");
    };
    assert_eq!(read.data, ir.model.physical_materials[0].data, "{text}");
    assert_eq!(read.name.as_deref(), Some("Beech"));
}

/// These operations have no operand schema and no `UsdPhysics` joint.
#[test]
fn a_hinge_a_plate_joint_and_a_cam_round_trip() {
    let (ir, [_, _, feature, sketch]) = part();
    let none = json!({});
    let picks = |target: Value| json!({ "at": { "kind": "input" }, "picks": { "kind": "named", "value": [{ "target": target }] } });
    let body = json!({ "kind": "entity", "value": {
        "kind": "generated", "value": { "kind": "body", "feature": feature },
    } });
    let operations = [
        json!({ "kind": "living_hinge", "value": {
            "region": picks(json!({ "kind": "sketch", "value": sketch })),
            "slot_length": { "kind": "literal", "value": 12.0 },
            "boundary": "run_out",
            "native_options": none, "source_settings": none,
        } }),
        json!({ "kind": "plate_joint", "value": {
            "kind": { "kind": "finger", "plates": picks(body), "inverted": true },
            "clearance": { "kind": "literal", "value": 0.1 },
            "native_options": none, "source_settings": none,
        } }),
        json!({ "kind": "joint", "value": {
            "connectors": [picked("entity", &feature), picked("entity", &feature)],
            "kind": { "kind": "coupling", "value": { "coupling": { "kind": "cam", "value": {
                "profile": picks(json!({ "kind": "sketch", "value": sketch })),
                "follower": { "kind": "roller", "radius": { "kind": "literal", "value": 4.0 } },
                "axis": { "kind": "translation", "axis": "z" },
                "reversed": false, "lift": [0.0, 2.5, 5.0, 2.5],
            } } } },
            "native_options": none, "source_settings": none,
        } }),
    ];
    for operation in operations {
        let operation: cadmpeg_ir::design::feature::FeatureOperation =
            from_value(operation).expect("an operation");
        let mut ir = ir.clone();
        let mut added = ir.design.features[0].clone();
        added.id = from_value(json!("test:design:feature#added")).expect("a feature identity");
        added.name = None;
        added.definition.operation = operation.clone();
        let Container::Ordered { members, .. } = &mut ir.design.containers[0] else {
            panic!("the history is not ordered");
        };
        members.push(Member::Feature(added.id.clone()));
        ir.design.features.push(added);
        let (text, back) = round_trip(&ir);
        let read = &back.design.features;
        assert!(
            read.iter()
                .any(|feature| feature.definition.operation == operation),
            "{text}\n{read:?}"
        );
    }
}

#[test]
fn malformed_material_data_keeps_the_material() {
    let text = r#"#usda 1.0
(
    metersPerUnit = 0.001
    upAxis = "Z"
)
def Material "Steel" (
    prepend apiSchemas = ["PhysicsMaterialAPI", "CadmpegMaterialDataAPI"]
)
{
    float physics:density = 0.00000785
    uniform token cadmpeg:material:family = "cheese"
}
"#;
    let result = decode(text);
    let [material] = result.ir().model.physical_materials.as_slice() else {
        panic!("{:?}", result.ir().model.physical_materials);
    };
    assert!(material.density.is_some());
    assert!(material.data.is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == UsdLossCode::AttributeValueMalformed.kind()));
}

/// The layer `text` with the prim `child` in the prim that `opening` opens.
fn with_child(text: &str, opening: &str, child: &str) -> String {
    let start = text.find(opening).expect("the prim");
    let body = start + text[start..].find("{\n").expect("its body") + 2;
    format!("{}{child}{}", &text[..body], &text[body..])
}

/// Spec §19.5: only a saved view with no `camera` member takes its child
/// `Camera` prim.
#[test]
fn a_camera_that_no_record_takes_is_not_read() {
    const UNUSABLE: [&str; 2] = [
        "def Camera \"Broken\"\n{\n    float focusDistance = 0\n}\n",
        "def Camera \"Broken\"\n{\n    token focusDistance = \"near\"\n}\n",
    ];
    let given_up = |text: &str| {
        let result = decode(text);
        let losses = result.report().losses.iter();
        losses.filter(|loss| gives_up(&loss.code)).count()
    };
    let (mut ir, [definition, ..]) = part();
    ir.model.occurrences[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("a placement"),
    );
    ir.model.saved_views = vec![view(None, "Document")];
    let (stated, _) = round_trip(&ir);
    assert!(stated.contains("cadmpeg:op:camera"), "{stated}");
    for child in UNUSABLE {
        let text = with_child(&stated, "def CadmpegRecord \"Document\"", child);
        assert_eq!(given_up(&text), 0, "{text}");
        let result = decode(&text);
        let [read] = result.ir().model.saved_views.as_slice() else {
            panic!("{text}");
        };
        assert_eq!(read.camera, ir.model.saved_views[0].camera);
        assert_eq!(read.section, ir.model.saved_views[0].section);

        assert_eq!(given_up(&with_child(PART, "def CadmpegSketch", child)), 0);
    }

    let (mut ir, _) = part();
    ir.model.saved_views = vec![view(Some(&definition), "Front")];
    ir.model.saved_views[0].camera = None;
    let (bare, _) = round_trip(&ir);
    for child in UNUSABLE {
        let text = with_child(&bare, "def CadmpegRecord \"Front\"", child);
        assert_eq!(given_up(&text), 1, "{text}");
    }

    let fisheye = with_child(
        &bare,
        "def CadmpegRecord \"Front\"",
        "def Camera \"Eye\"\n{\n    float focusDistance = 1\n    uniform token projection = \"fisheye\"\n}\n",
    );
    let decoded = decode(&fisheye);
    assert!(
        decoded.report().losses.iter().any(|loss| {
            loss.code == UsdLossCode::PropertyNotTransferred.kind()
                && loss.message.contains("projection (fisheye)")
        }),
        "expected PropertyNotTransferred for unknown projection token: {:#?}",
        decoded.report().losses
    );
}

#[test]
fn a_guide_curve_point_past_a_number_is_left_out_of_the_guide() {
    let (mut ir, [scope, ..]) = part();
    ir.design.cable_routes = vec![from_value(json!({
        "id": "test:design:cable-route#1", "scope": scope,
        "section": { "kind": "round", "diameter": 12.0 },
        "anchors": [
            { "path": [], "point": [0.0, 0.0, 0.0], "rounded": false, "sliding": false, "native_options": {} },
            { "path": [], "point": [50.0, 0.0, 0.0], "rounded": false, "sliding": false, "native_options": {} },
        ],
        "span_lengths": [60.0],
        "installed": {
            "spans": [{ "length": 60.0, "points": [[0.0, 0.0, 0.0], [1e305, 0.0, 0.0]] }],
            "anchors": [[0.0, 0.0, 0.0], [50.0, 0.0, 0.0]],
            "directions": [null, null],
        },
        "native_options": {},
    }))
    .expect("a cable route")];
    let (text, report) = crate::test_support::encode_with(
        &ir,
        cadmpeg_ir::codec::write::SceneOptions {
            meters_per_unit: Some(
                cadmpeg_ir::scalar::PositiveReal::new(1e-9).expect("a positive unit"),
            ),
            ..cadmpeg_ir::codec::write::SceneOptions::DEFAULT
        },
    );
    assert!(text.contains("def BasisCurves"), "{text}");
    assert!(!text.contains("point3f[] points = [(0, 0, 0), ("), "{text}");
    assert!(!text.contains("inf"), "{text}");
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "export/value.unwritable"),
        "{:?}",
        report.losses
    );
}

#[test]
fn no_operation_order_names_a_sketch_transform_that_is_left_out() {
    let (mut ir, _) = part();
    let mut sketch =
        cadmpeg_core::serde_erase::json::to_value(&ir.design.sketches[0]).expect("sketch value");
    sketch["plane"] = json!({ "kind": "placed", "inputs": [], "resolved": {
        "origin": [1e305, 0.0, 0.0], "x_axis": [1.0, 0.0, 0.0],
        "y_axis": [0.0, 1.0, 0.0], "z_axis": [0.0, 0.0, 1.0],
    } });
    ir.design.sketches[0] = from_value(sketch).expect("a placed sketch");
    let (text, _) = crate::test_support::encode_with(
        &ir,
        cadmpeg_ir::codec::write::SceneOptions {
            meters_per_unit: Some(
                cadmpeg_ir::scalar::PositiveReal::new(1e-9).expect("a positive unit"),
            ),
            ..cadmpeg_ir::codec::write::SceneOptions::DEFAULT
        },
    );
    assert!(text.contains("def CadmpegSketch"), "{text}");
    assert!(!text.contains("xformOpOrder"), "{text}");
}
