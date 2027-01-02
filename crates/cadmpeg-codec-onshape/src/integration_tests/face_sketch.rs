// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::indexing_slicing, clippy::panic)]
use cadmpeg_core::serde_erase::json;
use std::io::{Cursor, Write};

use cadmpeg_core::json;
use serde_json::Value;

use super::bundle::{design_kinds, read};
use super::projection::face_sketch_bundle;
use crate::reader::{id, Model};

fn sketch_frame(model: &Model) -> Value {
    let sketch = model
        .ir
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id.as_str() == id("sketch", "side-sketch"))
        .unwrap();
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("expected a placed sketch");
    };
    json::to_value(plane.resolved.as_ref().unwrap()).unwrap()
}

fn with_sketch_matrix(bytes: Vec<u8>, matrix: &Value) -> Vec<u8> {
    let response = json!({"sketches":[{"featureId":"side-sketch","sketchMatrix":matrix}]});
    with_sketches_bytes(bytes, &json::to_vec(&response).unwrap())
}

#[test]
fn face_sketch_takes_its_frame_from_the_response_matrix() {
    for (matrix, expected) in [
        (
            json!([
                0.0, -1.0, 0.0, 0.02, 1.0, 0.0, 0.0, 0.03, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0
            ]),
            json!({"origin":{"x":20.0,"y":30.0,"z":5.0},"z_axis":{"x":0.0,"y":0.0,"z":1.0},
                "x_axis":{"x":0.0,"y":1.0,"z":0.0}}),
        ),
        (
            json!([
                1.0, 0.0, 0.0, -0.01, 0.0, -1.0, 0.0, 0.04, 0.0, 0.0, -1.0, 0.005, 0.0, 0.0, 0.0,
                1.0
            ]),
            json!({"origin":{"x":-10.0,"y":40.0,"z":5.0},"z_axis":{"x":0.0,"y":0.0,"z":-1.0},
                "x_axis":{"x":1.0,"y":0.0,"z":0.0}}),
        ),
    ] {
        let bytes = with_sketch_matrix(face_sketch_bundle([0.0, 0.0, 1.0], true), &matrix);
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "sketch"],
            "{:?}",
            report.losses()
        );
        let frame = sketch_frame(&model);
        for key in ["origin", "x_axis", "z_axis"] {
            assert_eq!(frame[key], expected[key]);
        }
    }
}

const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0,
];

fn with_sketches_bytes(bytes: Vec<u8>, member: &[u8]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    zip.start_file(
        "partstudios/studio/sketches.json",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(member).unwrap();
    zip.finish().unwrap().into_inner()
}

fn assert_native(bytes: &[u8], detail: &str) {
    let (model, report) = read(bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "unresolved:sketch"],
        "{:?}",
        report.losses()
    );
    assert_eq!(model.ir.design.sketches.len(), 1);
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains(detail)),
        "{detail}: {:?}",
        report.losses()
    );
}

#[test]
fn face_sketch_matrix_off_the_face_plane_or_malformed_keeps_the_sketch_native() {
    for (matrix, detail) in [
        (
            json!([
                1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.006, 0.0, 0.0, 0.0, 1.0
            ]),
            "contradicts its planar face",
        ),
        (
            json!([
                1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.005, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0
            ]),
            "contradicts its planar face",
        ),
        (
            json!([
                1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0
            ]),
            "needs an orthonormal rotation",
        ),
    ] {
        let bytes = with_sketch_matrix(face_sketch_bundle([0.0, 0.0, 1.0], true), &matrix);
        assert_native(&bytes, detail);
    }
}

#[test]
fn face_sketch_without_a_usable_attachment_row_keeps_the_sketch_native() {
    let base = || face_sketch_bundle([0.0, 0.0, 1.0], true);
    let unresolved = "attachment translation and rotation unresolved";
    assert_native(&base(), unresolved);
    let other_row = json!({"sketches":[{"featureId":"other","sketchMatrix":IDENTITY}]});
    assert_native(
        &with_sketches_bytes(base(), &json::to_vec(&other_row).unwrap()),
        unresolved,
    );
    let row = json!({"featureId":"side-sketch","sketchMatrix":IDENTITY});
    let repeated = json!({"sketches":[row, row]});
    assert_native(
        &with_sketches_bytes(base(), &json::to_vec(&repeated).unwrap()),
        "attachment identity repeats",
    );
    assert_native(
        &with_sketches_bytes(base(), b"not json"),
        "omitted the member",
    );
}

#[test]
fn face_sketch_plane_object_takes_precedence_over_the_response_matrix() {
    let stored = crate::test_support::review::edit(
        &face_sketch_bundle([0.0, 0.0, 1.0], true),
        |path, response| {
            if path.ends_with("features.json") {
                response["features"][2]["plane"] = json!({
                    "origin":{"x":0.04,"y":0.07,"z":0.005},
                    "normal":{"x":0.0,"y":0.0,"z":1.0},
                    "x":{"x":0.0,"y":1.0,"z":0.0}
                });
            }
        },
    );
    let matrix = json!([
        1.0, 0.0, 0.0, -0.01, 0.0, 1.0, 0.0, 0.04, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0
    ]);
    let (model, report) = read(&with_sketch_matrix(stored, &matrix)).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "sketch"],
        "{:?}",
        report.losses()
    );
    let frame = sketch_frame(&model);
    assert_eq!(frame["origin"], json!({"x":40.0,"y":70.0,"z":5.0}));
    assert_eq!(frame["z_axis"], json!({"x":0.0,"y":0.0,"z":1.0}));
    assert_eq!(frame["x_axis"], json!({"x":0.0,"y":1.0,"z":0.0}));
}

const EPS_FRAME_MM: f64 = 1e-9;

fn assert_frame(frame: &Value, origin: [f64; 3], normal: [f64; 3], u_axis: [f64; 3]) {
    for (key, expected) in [("origin", origin), ("z_axis", normal), ("x_axis", u_axis)] {
        for (axis, value) in ["x", "y", "z"].into_iter().zip(expected) {
            let actual = frame[key][axis].as_f64().unwrap();
            assert!(
                (actual - value).abs() < EPS_FRAME_MM,
                "{key}.{axis}: {actual} != {value}"
            );
        }
    }
}

fn as_cap_face(bytes: &[u8]) -> Vec<u8> {
    crate::test_support::review::edit(bytes, |path, response| {
        if path.ends_with("features.json") {
            let producer = response["features"][1]["featureId"]
                .as_str()
                .unwrap()
                .to_owned();
            super::projection::replace_query(
                &mut response["features"][2]["parameters"][0]["queries"][0],
                &json!({"entityType":"FACE","historyType":"CREATION","queryType":"CAP_FACE",
                    "operationId":[format!("{producer}.opExtrude")],"isStart":false}),
            );
        }
    })
}

fn tilted_matrix() -> Value {
    json!([0.0, -0.8, 0.6, 0.034, 1.0, 0.0, 0.0, 0.07, 0.0, 0.6, 0.8, -0.013, 0.0, 0.0, 0.0, 1.0])
}

#[test]
fn face_sketch_places_cap_face_and_tilted_face_from_the_stored_matrix() {
    let flat = json!([
        0.0, -1.0, 0.0, 0.04, 1.0, 0.0, 0.0, 0.07, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0
    ]);
    for cap in [false, true] {
        for (normal, matrix, origin, expected_normal) in [
            ([0.0, 0.0, 1.0], &flat, [40.0, 70.0, 5.0], [0.0, 0.0, 1.0]),
            (
                [0.6, 0.0, 0.8],
                &tilted_matrix(),
                [34.0, 70.0, -13.0],
                [0.6, 0.0, 0.8],
            ),
        ] {
            let mut bytes = face_sketch_bundle(normal, true);
            if cap {
                bytes = as_cap_face(&bytes);
            }
            let (model, report) = read(&with_sketch_matrix(bytes, matrix)).unwrap();
            assert_eq!(
                design_kinds(&model),
                ["sketch", "extrude", "sketch"],
                "cap={cap} normal={normal:?}: {:?}",
                report.losses()
            );
            let frame = sketch_frame(&model);
            assert_frame(&frame, origin, expected_normal, [0.0, 1.0, 0.0]);
        }
    }
}

#[test]
fn face_sketch_attachment_sense_is_the_stored_normal_for_each_face_orientation() {
    let up = json!([
        0.0, -1.0, 0.0, 0.02, 1.0, 0.0, 0.0, 0.03, 0.0, 0.0, 1.0, 0.005, 0.0, 0.0, 0.0, 1.0
    ]);
    let down = json!([
        1.0, 0.0, 0.0, 0.02, 0.0, -1.0, 0.0, 0.03, 0.0, 0.0, -1.0, 0.005, 0.0, 0.0, 0.0, 1.0
    ]);
    for orientation in [true, false] {
        for (matrix, x_axis, z) in [(&up, [0.0, 1.0, 0.0], 1.0), (&down, [1.0, 0.0, 0.0], -1.0)] {
            let bytes = face_sketch_bundle([0.0, 0.0, 1.0], orientation);
            let (model, report) = read(&with_sketch_matrix(bytes, matrix)).unwrap();
            assert_eq!(
                design_kinds(&model),
                ["sketch", "extrude", "sketch"],
                "orientation={orientation} z={z}: {:?}",
                report.losses()
            );
            assert_frame(
                &sketch_frame(&model),
                [20.0, 30.0, 5.0],
                [0.0, 0.0, z],
                x_axis,
            );
        }
    }
}

#[test]
fn face_sketch_matrix_with_missing_or_non_finite_entries_keeps_the_sketch_native() {
    let element = |index: usize, value: Value| {
        let mut matrix = json!(IDENTITY);
        matrix[index] = value;
        matrix
    };
    for (matrix, detail) in [
        (element(0, json!(0.5)), "needs an orthonormal rotation"),
        (element(3, Value::Null), "needs finite numbers"),
        (element(3, json!("0.04")), "needs finite numbers"),
        (
            element(3, json!(f64::MAX)),
            "geometry exceeds the finite range",
        ),
    ] {
        let bytes = with_sketch_matrix(face_sketch_bundle([0.0, 0.0, 1.0], true), &matrix);
        assert_native(&bytes, detail);
    }
    let row = json!({"sketches":[{"featureId":"side-sketch"}]});
    assert_native(
        &with_sketches_bytes(
            face_sketch_bundle([0.0, 0.0, 1.0], true),
            &json::to_vec(&row).unwrap(),
        ),
        "sketchMatrix is missing or exceeds the row limit",
    );
}

fn without_face_producer() -> Vec<u8> {
    let bytes = face_sketch_bundle([0.0, 0.0, 1.0], true);
    let mut initial = Value::Null;
    let _ = crate::test_support::review::edit(&bytes, |path, response| {
        if path.ends_with("bodydetails/2.json") {
            initial = response.clone();
        }
    });
    assert!(initial.is_object());
    crate::test_support::review::edit(&bytes, |path, response| {
        if path.ends_with("bodydetails/index.json") {
            *response = json!([0, 2]);
        }
        if path.ends_with("bodydetails/0.json") {
            *response = initial.clone();
        }
    })
}

#[test]
fn face_sketch_without_producer_keeps_the_snapshot_plane() {
    for plane in [
        json!({"sketchMatrix":[
            0.0,-1.0,0.0,0.04, 1.0,0.0,0.0,0.07,
            0.0,0.0,1.0,0.005, 0.0,0.0,0.0,1.0
        ]}),
        json!({"origin":{"x":0.04,"y":0.07,"z":0.005},
            "normal":{"x":0.0,"y":0.0,"z":1.0},
            "x":{"x":0.0,"y":1.0,"z":0.0}}),
    ] {
        let snapshot = json!({"schemaVersion":1,"entityIds":[],"entities":[],
            "createdBy":{},"variables":{},"sketchPlanes":{"side-sketch":plane}});
        let bytes = super::snapshot::with_snapshot(&without_face_producer(), snapshot);
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "sketch"],
            "{:?}",
            report.losses()
        );
        assert_frame(
            &sketch_frame(&model),
            [40.0, 70.0, 5.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
        );
        let losses: Vec<_> = report
            .losses()
            .iter()
            .filter(|loss| {
                loss.code.as_deref() == Some("onshape/history.sketch-face-producer-unresolved")
            })
            .collect();
        assert_eq!(losses.len(), 1, "{:?}", report.losses());
        assert!(losses[0].detail.starts_with(
            "the sketch face's producing feature is not resolved; kept the stored sketch plane; placement does not follow edits of that face"
        ));
        assert!(losses[0].detail.contains("subject:"));
    }
}

fn sketch_on_model(vertex: &str, edge: &str, corner_u: f64) -> Vec<u8> {
    let bytes = crate::test_support::review::edit(
        &face_sketch_bundle([0.0, 0.0, 1.0], true),
        |path, response| {
            if path.ends_with("features.json") {
                let sketch = &mut response["features"][2];
                sketch["entities"].as_array_mut().unwrap().extend([
                    json!({"btType":"BTMSketchPoint-158","entityId":"corner","x":corner_u,"y":0.02}),
                    json!({"btType":"BTMSketchPoint-158","entityId":"middle","x":0.03,"y":0.02}),
                ]);
                sketch["constraints"] = json!([
                    {"constraintType":"COINCIDENT","entityId":"on-vertex","parameters":[
                        {"parameterId":"localFirst","value":"corner"},
                        {"parameterId":"externalSecond","queries":[
                            {"queryString":"","deterministicIds":[vertex]}]}]},
                    {"constraintType":"MIDPOINT","entityId":"on-middle","parameters":[
                        {"parameterId":"localEntity1","value":"middle"},
                        {"parameterId":"externalEntity2","queries":[
                            {"queryString":"","deterministicIds":[edge]}]}]}
                ]);
            } else if path.ends_with("bodydetails/2.json") {
                let at = |x: f64| json!({"x":x,"y":0.02,"z":0.0});
                let body = &mut response["bodies"][0];
                body["vertices"] =
                    json!([{"id":"near","point":at(0.01)},{"id":"far","point":at(0.05)}]);
                let edge = |id: &str, kind: &str| {
                    json!({"id":id,"vertices":["near","far"],
                        "curve":{"type":kind,"direction":{"x":1.0,"y":0.0,"z":0.0},
                            "origin":at(0.03),"normal":{"x":0.0,"y":0.0,"z":1.0}},
                        "geometry":{"startPoint":at(0.01),"midPoint":at(0.03),"endPoint":at(0.05)}})
                };
                let mut round = edge("round", "CIRCLE");
                round["geometry"]["midPoint"] = json!({"x":0.03,"y":0.04,"z":0.0});
                body["edges"] = json!([edge("straight", "LINE"), round]);
            }
        },
    );
    with_sketch_matrix(bytes, &json!(IDENTITY))
}

#[test]
fn sketch_points_tied_to_the_model_name_its_vertex_and_edge() {
    let relations = |bytes: &[u8]| {
        let result = crate::test_support::review::decode(bytes);
        let wire = crate::test_support::review::wire(&result);
        crate::test_support::review::validate(result);
        let relation = |name: &str| {
            wire["design"]["sketch_constraints"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"].as_str().unwrap().contains(name))
                .unwrap()["relation"]
                .clone()
        };
        [relation("on-vertex"), relation("on-middle")]
    };
    let [vertex, middle] = relations(&sketch_on_model("near", "straight", 0.01));
    assert_eq!(vertex["kind"], "coincident");
    assert_eq!(vertex["value"]["b"]["kind"], "model");
    let pick = &vertex["value"]["b"]["value"]["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], "near");
    let maker = json!({"kind":"feature","value":id("feature", "raised-plate")});
    assert_eq!(pick["target"]["value"]["within"], maker);
    assert_eq!(pick["witness"]["point"], json!({"x":10.0,"y":20.0,"z":0.0}));
    assert_eq!(middle["kind"], "midpoint");
    assert_eq!(middle["value"]["of"]["kind"], "model");
    let pick = &middle["value"]["of"]["value"]["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], "straight");
    assert_eq!(pick["target"]["value"]["within"], maker);
    assert_eq!(pick["witness"]["point"], json!({"x":30.0,"y":20.0,"z":0.0}));
    assert_eq!(pick["witness"]["endpoints"][1]["x"], 50.0);

    // With a later solid feature, the state that the sketch enters is a
    // rolled-back one, and the picks name its vertex and edge.
    let rolled_back = crate::test_support::review::edit(
        &sketch_on_model("near", "straight", 0.01),
        |path, response| {
            if path.ends_with("features.json") {
                let mut later = response["features"][1].clone();
                later["featureId"] = json!("later");
                let features = response["features"].as_array_mut().unwrap();
                features.push(later);
                let bar = features.len();
                response["rollbackIndex"] = json!(bar);
            }
        },
    );
    let [vertex, middle] = relations(&rolled_back);
    for (pick, kind) in [
        (&vertex["value"]["b"], "vertex"),
        (&middle["value"]["of"], "edge"),
    ] {
        let pick = &pick["value"]["picks"]["value"][0];
        assert_eq!(pick["resolved"].as_array().map(Vec::len), Some(1), "{pick}");
        assert_eq!(pick["resolved"][0]["kind"], kind);
    }

    let [vertex, middle] = relations(&sketch_on_model("gone", "round", 0.01));
    assert_eq!(
        (&vertex["kind"], &middle["kind"]),
        (&json!("native"), &json!("native"))
    );
    let [vertex, _] = relations(&sketch_on_model("near", "straight", 0.011));
    assert_eq!(vertex["kind"], "native");
}

#[test]
fn a_snapshot_names_the_maker_of_a_vertex_or_edge_that_its_bodies_share() {
    let bytes = crate::test_support::review::members(
        &sketch_on_model("near", "straight", 0.01),
        |members| {
            members.remove("partstudios/studio/bodydetails/2.json");
            members.insert(
                "partstudios/studio/bodydetails/index.json".into(),
                b"[0, 1]".to_vec(),
            );
        },
    );
    let at = |x: f64| json!({"x":x,"y":0.02,"z":0.0});
    let within = |bodies: Value| {
        let snapshot = json!({"schemaVersion":1,"entityIds":[],"variables":{},"sketchPlanes":{},
        "featureCreations":{"raised-plate":["body", "twin"]},
        "entities":[
            {"entityType":"BODY","ids":bodies},
            {"entityType":"FACE","ids":["side"],"orientation":true,
             "surface":{"type":"PLANE","origin":{"x":0.01,"y":-0.02,"z":0.005},
                "normal":{"x":0.0,"y":0.0,"z":1.0}}},
            {"entityType":"VERTEX","ids":["near"],"point":at(0.01)},
            {"entityType":"VERTEX","ids":["far"],"point":at(0.05)},
            {"entityType":"EDGE","ids":["straight"],"vertices":["near","far"],
             "curve":{"type":"LINE","direction":{"x":1.0,"y":0.0,"z":0.0},"origin":at(0.03)},
             "geometry":{"startPoint":at(0.01),"midPoint":at(0.03),"endPoint":at(0.05)}}
        ]});
        let result =
            crate::test_support::review::decode(&super::snapshot::with_snapshot(&bytes, snapshot));
        let wire = crate::test_support::review::wire(&result);
        crate::test_support::review::validate(result);
        [("on-vertex", "b"), ("on-middle", "of")].map(|(name, operand)| {
            let relation = &wire["design"]["sketch_constraints"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"].as_str().unwrap().contains(name))
                .unwrap()["relation"];
            assert_eq!(relation["value"][operand]["kind"], "model", "{relation}");
            relation["value"][operand]["value"]["picks"]["value"][0]["target"]["value"]["within"]
                .clone()
        })
    };
    let maker = json!({"kind":"feature","value":id("feature", "raised-plate")});
    let made = [maker.clone(), maker];
    assert_eq!(within(json!(["body"])), made);
    assert_eq!(within(json!(["body", "twin"])), made);
    assert_eq!(within(json!(["body", "other"])), [Value::Null, Value::Null]);
}

#[test]
fn a_midpoint_of_a_point_and_a_model_edge_stays_native() {
    for (local, external) in [
        ("localEntity2", "externalEntity1"),
        ("localEntity1", "externalEntity2"),
    ] {
        let decoded = |midpoint: bool| {
            let bytes = sketch_on_model("near", "straight", 0.01);
            crate::test_support::review::decode(&crate::test_support::review::edit(
                &bytes,
                |path, response| {
                    if path.ends_with("features.json") {
                        let mut operands = vec![
                            json!({"parameterId":local,"value":"middle"}),
                            json!({"parameterId":external,"queries":[
                                {"queryString":"","deterministicIds":["straight"]}]}),
                        ];
                        if midpoint {
                            operands.push(json!({"parameterId":"localMidpoint","value":"corner"}));
                        }
                        response["features"][2]["constraints"] = json!([
                            {"constraintType":"MIDPOINT","entityId":"on-middle","parameters":operands}
                        ]);
                    }
                },
            ))
        };
        for (midpoint, kind) in [(false, "midpoint"), (true, "native")] {
            let result = decoded(midpoint);
            let unsupported = result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string() == "onshape/sketch.constraint-not-supported");
            assert_eq!(unsupported, midpoint, "{:?}", result.report().losses);
            let wire = crate::test_support::review::wire(&result);
            let relation = &wire["design"]["sketch_constraints"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"].as_str().unwrap().contains("on-middle"))
                .unwrap()["relation"];
            assert_eq!(relation["kind"], kind, "{external}: {relation}");
            crate::test_support::review::validate(result);
        }
    }
}

#[test]
fn a_sketch_on_a_face_admits_the_normal_that_an_offset_plane_on_it_admits() {
    for (turn, placed) in [(1e-6_f64, true), (1e-3, false)] {
        let (sine, cosine) = turn.sin_cos();
        let bytes = crate::test_support::review::edit(
            &super::projection::stored_attachment(),
            |path, response| {
                if path.ends_with("features.json") {
                    let plane = &mut response["features"][2]["plane"];
                    plane["origin"] = json!({"x":0.01,"y":0.07,"z":0.005});
                    plane["normal"] = json!({"x":sine,"y":0.0,"z":cosine});
                }
            },
        );
        let (model, report) = read(&bytes).unwrap();
        let kind = if placed {
            "sketch"
        } else {
            "unresolved:sketch"
        };
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", kind],
            "{turn}: {:?}",
            report.losses()
        );
    }
}
