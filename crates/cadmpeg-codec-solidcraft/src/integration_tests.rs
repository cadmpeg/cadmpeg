// SPDX-License-Identifier: Apache-2.0
//! Codec-wide inspect and decode over code-built designs.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_test_support::appearance::{shown_color, stated_color};
use cadmpeg_test_support::zip_fixture::{archive, RawEntry};
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::{blob_name, box_document, container, import_container, STEP_TEXT};
use crate::SolidcraftCodec;

fn literal(value: impl serde::Serialize) -> serde_json::Value {
    json!({"kind": "literal", "value": value})
}

fn bound(name: &str) -> serde_json::Value {
    json!({"kind": "parameter", "value": format!("solidcraft:design:parameter#{name}")})
}

fn loss_codes(bytes: &[u8]) -> Vec<String> {
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect()
}

fn dialect(bytes: &[u8]) -> String {
    let summary = SolidcraftCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .unwrap();
    cadmpeg_core::serde_erase::json::to_value(&summary).unwrap()["identity"]["dialects"]["primary"]
        ["dialect"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn plain_json_and_container_designs_classify_by_encoding_and_format() {
    let json87 = serde_json::to_vec(&box_document("solidcraft/87")).unwrap();
    assert_eq!(dialect(&json87), "solidcraft:json-v87");
    assert_eq!(
        dialect(&container(&box_document("solidcraft/87"), &[])),
        "solidcraft:container-1-v87"
    );
    let json57 = serde_json::to_vec(&box_document("solidcraft/57")).unwrap();
    let json13 = serde_json::to_vec(&box_document("solvecraft/13")).unwrap();
    assert_eq!(dialect(&json57), "solidcraft:json-v57");
    assert_eq!(dialect(&json13), "solidcraft:json-v1-56");
    assert_eq!(
        dialect(&container(&box_document("solidcraft/57"), &[])),
        "solidcraft:container-1-v57"
    );
    assert_eq!(
        dialect(&container(&box_document("solidcraft/20"), &[])),
        "solidcraft:container-1-v1-56"
    );
    assert_eq!(
        dialect(&container(&box_document("solidcraft/58"), &[])),
        "solidcraft:container-1-v58-86"
    );
}

#[test]
fn cli_saved_cache_transfers_a_body() {
    let bytes = include_bytes!("../tests/fixtures/cli-saved.sc");
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
}

#[test]
fn a_verified_blob_reports_no_integrity_loss() {
    let codes = loss_codes(&import_container());
    assert!(
        codes.iter().all(|code| !code.contains("container.blob")),
        "{codes:?}"
    );
    assert!(codes.contains(&"solidcraft/blob.payload-undecoded".to_owned()));
    assert!(codes.contains(&"solidcraft/cache.model-absent".to_owned()));
}

#[test]
fn blob_digest_missing_malformed_and_unreferenced_blobs_are_charged() {
    let wrong = blob_name(b"other bytes", "step");
    let stray = blob_name(b"stray", "png");
    let mut document = crate::test_support::import_document(&wrong);
    document["features"][0]["mesh_blob"] = json!("blobs/short.mesh");
    document["features"][0]["texture_blob"] = json!(blob_name(b"absent", "texture"));
    let bytes = container(&document, &[(&wrong, STEP_TEXT), (&stray, b"png")]);
    let codes = loss_codes(&bytes);
    for code in [
        "solidcraft/container.blob-digest-mismatch",
        "solidcraft/container.blob-reference-malformed",
        "solidcraft/container.blob-missing",
        "solidcraft/container.blob-unreferenced",
    ] {
        assert!(codes.contains(&code.to_owned()), "{code} in {codes:?}");
    }
}

#[test]
fn a_document_name_loses_its_control_characters_with_a_charge() {
    let mut document = box_document("solidcraft/57");
    document["name"] = json!("Hinge\u{7}plate");
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(container(&document, &[])),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(
        result.ir().source.as_ref().unwrap().attributes["document_name"],
        "Hingeplate"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::SolidcraftLossCode::HeaderControlsOmitted.kind()));
}

#[test]
fn every_member_survives_as_a_retained_record() {
    let bytes = container(
        &box_document("solidcraft/57"),
        &[
            ("cache/thumbnail.png", b"\x89PNG"),
            ("plugins/io.example/x", b"data"),
        ],
    );
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let unknowns = result
        .ir()
        .native
        .namespace_any("solidcraft")
        .and_then(|namespace| namespace.arenas().get("unknowns"))
        .map_or(0, Vec::len);
    assert_eq!(unknowns, 5);
}

#[test]
fn a_drawing_container_is_its_own_row() {
    let bytes = archive(&[
        RawEntry::stored("drawing.json", br#"{"format":"solidcraft-drawing/3"}"#),
        RawEntry::stored(
            "container.json",
            br#"{"format":"solidcraft-container/1","content":"drawing"}"#,
        ),
    ]);
    assert_eq!(dialect(&bytes), "solidcraft:drawing-container-1");
    assert!(loss_codes(&bytes).contains(&"solidcraft/document.drawing-undecoded".to_owned()));
}

#[test]
fn an_unreadable_container_document_is_residual_and_charged() {
    let bytes = archive(&[
        RawEntry::stored("document.json", b"{not json"),
        RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
    ]);
    assert_eq!(dialect(&bytes), "solidcraft:unknown");
    let codes = loss_codes(&bytes);
    assert!(codes.contains(&"solidcraft/document.unreadable".to_owned()));
    assert!(codes.contains(&"solidcraft/source.dialect-unverified".to_owned()));
}

#[test]
fn the_final_cached_state_decodes_into_one_closed_body() {
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(crate::test_support::CACHED_DESIGN),
            &DecodeOptions::default(),
        )
        .unwrap();
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(
        geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
    assert_eq!(geometry.bodies[0].name.as_deref(), Some("Body1"));
    assert_eq!(geometry.faces.len(), 8);
    assert_eq!(geometry.edges.len(), 18);
    assert_eq!(geometry.vertices.len(), 12);
    assert_eq!(geometry.coedges.len(), 36);
    let codes: Vec<String> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    assert!(
        codes.iter().all(|code| !code.contains("cache.body")),
        "{codes:?}"
    );
    assert!(
        codes
            .iter()
            .all(|code| !code.ends_with("cache.model-undecoded")),
        "{codes:?}"
    );
    assert_eq!(result.ir().design.evaluations.len(), 2);

    let model_only = SolidcraftCodec
        .decode(
            &mut Cursor::new(crate::test_support::CACHED_DESIGN),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert!(model_only
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string().ends_with("cache.model-undecoded")));
}

fn loss_codes_after_append(member: &str, byte: u8) -> Vec<String> {
    let mut content = crate::test_support::members(crate::test_support::CACHED_DESIGN)
        .into_iter()
        .find(|(name, _)| name == member)
        .unwrap()
        .1;
    content.push(byte);
    loss_codes(&crate::test_support::cached_design_with(&[(
        member, &content,
    )]))
}

#[test]
fn a_cache_of_another_document_is_stale() {
    let codes = loss_codes_after_append("document.json", b'\n');
    assert!(
        codes.iter().any(|code| code.ends_with("cache.model-stale")),
        "{codes:?}"
    );
}

#[test]
fn a_payload_that_its_digest_does_not_pin_is_malformed() {
    let codes = loss_codes_after_append("cache/bodies.bin", 0);
    assert!(
        codes
            .iter()
            .any(|code| code.ends_with("cache.model-malformed")),
        "{codes:?}"
    );
}

fn features(bytes: &[u8]) -> Vec<serde_json::Value> {
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    timeline(result.ir())
        .into_iter()
        .map(|feature| cadmpeg_core::serde_erase::json::to_value(feature).unwrap())
        .collect()
}

fn timeline(ir: &CadIr) -> Vec<&Feature> {
    ir.design
        .containers
        .iter()
        .filter_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            _ => None,
        })
        .flatten()
        .map(|member| {
            ir.design
                .features
                .iter()
                .find(|feature| *member == Member::Feature(feature.id.clone()))
                .unwrap()
        })
        .collect()
}

#[test]
fn primitives_carry_their_evaluated_dimensions_and_placement() {
    let features = features(crate::test_support::CACHED_DESIGN);
    assert_eq!(features.len(), 3);
    let block = &features[0]["definition"]["operation"];
    assert_eq!(block["kind"], "primitive");
    assert_eq!(
        block["value"]["shape"],
        json!({"kind": "box", "value": {"size": [literal(20.0), literal(10.0), literal(5.0)]}})
    );
    assert_eq!(block["value"]["output"]["boolean"]["kind"], "new_body");
    let hole = &features[1]["definition"]["operation"]["value"];
    assert_eq!(hole["shape"]["value"]["radius"]["value"], literal(2.0));
    assert_eq!(hole["output"]["boolean"]["op"]["kind"], "cut");
    assert_eq!(hole["placement"]["resolved"]["origin"]["z"], -1.0);
    assert_eq!(features[2]["definition"]["operation"]["kind"], "fillet");
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(crate::test_support::CACHED_DESIGN),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_eq!(result.ir().design.names.entries().len(), 2);
    assert!(result
        .ir()
        .design
        .names
        .entries()
        .keys()
        .any(|entity| { matches!(entity, cadmpeg_ir::design::refs::EntityRef::Body(_)) }));
    assert!(result
        .ir()
        .design
        .names
        .entries()
        .keys()
        .any(|entity| { matches!(entity, cadmpeg_ir::design::refs::EntityRef::Face(_)) }));
}

#[test]
fn a_sketch_and_its_extrude_resolve_through_the_parameters() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Plate",
        "units": "mm",
        "params": [{"name": "width", "expr": "40 mm", "unit": "mm", "model": false}],
        "features": [
            {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XZ"},
             "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                   {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [40.0, 0.0]},
                                   {"id": "c", "pos": [10.0, 10.0]}],
                        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2},
                                   {"id": "c1", "type": "circle", "c": 3, "r": 2.0}],
                        "constraints": []}},
            {"id": 2, "name": "Extrude1", "suppressed": true, "type": "extrude", "sketch": 1,
             "profiles": {"type": "all"},
             "extent": {"distance": "width / 2", "direction": "symmetric", "convention": "legacy_per_side"},
             "operation": "join"}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    assert_eq!(features[1]["suppressed"], literal(true));
    let extrude = &features[1]["definition"]["operation"]["value"];
    assert_eq!(
        extrude["profile"]["picks"]["value"][0]["target"]["value"],
        "solidcraft:design:sketch#1"
    );
    assert_eq!(extrude["span"]["kind"], "symmetric");
    assert_eq!(extrude["span"]["measure"], "per_side");
    assert_eq!(extrude["span"]["amount"]["kind"], "parameter");
    assert_eq!(extrude["output"]["boolean"]["op"]["kind"], "join");
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let sketch =
        cadmpeg_core::serde_erase::json::to_value(&result.ir().design.sketches[0]).unwrap();
    assert_eq!(
        sketch["plane"]["resolved"]["z_axis"],
        json!({"x": 0.0, "y": 1.0, "z": 0.0})
    );
    assert_eq!(result.ir().design.sketch_entities.len(), 5);
}

#[test]
fn sketch_constraints_and_dimensions_drive_the_design_parameters() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Bracket",
        "units": "mm",
        "params": [
            {"name": "width", "expr": "40 mm", "unit": "mm", "model": false},
            {"name": "d1", "expr": "=width", "unit": "mm", "model": true},
            {"name": "d2", "expr": "2 d1 + 1", "unit": "mm", "model": true}
        ],
        "features": [
            {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                   {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [40.0, 0.0]},
                                   {"id": "p3", "pos": [40.0, 10.0]}, {"id": "c", "pos": [20.0, 5.0]}],
                        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2},
                                   {"id": "l2", "type": "line", "a": 2, "b": 3},
                                   {"id": "c1", "type": "circle", "c": 4, "r": 2.0}],
                        "constraints": [
                            {"id": "k1", "type": "coincident", "p": 0, "q": 1},
                            {"id": "k2", "type": "horizontal", "l": 0},
                            {"id": "k3", "type": "perpendicular", "a": 0, "b": 1},
                            {"id": "k4", "type": "length", "l": 0, "value": 40.0, "param": "d1"},
                            {"id": "k5", "type": "radius", "c": 2, "value": 2.0, "driven": true},
                            {"id": "k6", "type": "arc_length", "c": 2, "value": 3.0}
                        ]}},
            {"id": 2, "name": "Extrude1", "suppressed": false, "type": "extrude", "sketch": 1,
             "profiles": {"type": "all"},
             "extent": {"distance": "d2", "direction": "positive"},
             "operation": "new_body"}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let design = cadmpeg_core::serde_erase::json::to_value(&result.ir().design).unwrap();
    let parameter = |name: &str| {
        design["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|parameter| parameter["name"] == name)
            .unwrap()
            .clone()
    };
    let number = |value: f64| json!({"kind": "number", "value": value});
    assert_eq!(parameter("d1")["value"], number(40.0));
    assert_eq!(
        parameter("d1")["owner"]["value"],
        "solidcraft:design:feature#1"
    );
    assert!(parameter("d1")["definition"]
        .to_string()
        .contains("solidcraft:design:parameter#width"));
    assert_eq!(parameter("d2")["value"], number(81.0));
    assert_eq!(
        parameter("d2")["owner"]["value"],
        "solidcraft:design:feature#2"
    );
    assert!(parameter("width").get("owner").is_none());
    assert_eq!(parameter("k5")["value"], number(2.0));
    assert_eq!(parameter("k5")["definition"]["kind"], "driven");
    let row = |arena: &str, id: String| {
        design[arena]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .clone()
    };
    let constraint = |name: &str| {
        row(
            "sketch_constraints",
            format!("solidcraft:design:sketch-constraint#1%3A{name}"),
        )["relation"]
            .clone()
    };
    let entity = |name: &str| format!("solidcraft:design:sketch-entity#1%3A{name}");
    assert_eq!(
        row("sketch_entities", entity("p2"))["roles"],
        json!([
            {"of": entity("l1"), "role": {"kind": "end"}},
            {"of": entity("l2"), "role": {"kind": "start"}},
        ])
    );
    let k1 = constraint("k1").to_string();
    assert!(k1.contains("origin") && k1.contains(&entity("p1")), "{k1}");
    assert_eq!(constraint("k3")["kind"], "perpendicular");
    let k4 = constraint("k4");
    assert_eq!(k4["kind"], "distance");
    assert_eq!(k4["value"]["along"]["kind"], "aligned");
    let k4 = k4.to_string();
    for named in [
        entity("p1"),
        entity("p2"),
        "solidcraft:design:parameter#d1".to_owned(),
    ] {
        assert!(k4.contains(&named), "{k4}");
    }
    assert_eq!(constraint("k6")["kind"], "native");
    assert!(constraint("k6")
        .to_string()
        .contains("solidcraft:arc_length"));
    let codes = loss_codes(&bytes);
    assert!(codes.contains(&"solidcraft/history.sketch-constraint-native".to_owned()));
    assert!(!codes.contains(&"solidcraft/history.parameters-undecoded".to_owned()));
}

#[test]
fn the_operation_families_carry_their_semantics() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Families",
        "units": "mm",
        "params": [{"name": "r", "expr": "2", "unit": "mm", "model": true}],
        "features": [
            {"id": 1, "name": "Base", "suppressed": false, "type": "box",
             "corner": [0, 0, 0], "length": "40", "width": "20", "height": "10", "operation": "new_body"},
            {"id": 2, "name": "Fillet1", "suppressed": false, "type": "fillet", "param_names": ["r"],
             "edges": [[20.0, 0.0, 10.0]], "edge_names": ["F1:top|F1:front"], "radius": "r"},
            {"id": 3, "name": "Chamfer1", "suppressed": false, "type": "chamfer",
             "edges": [[20.0, 20.0, 10.0]], "distance": "1", "angle": "30 deg", "flip": true},
            {"id": 4, "name": "Shell1", "suppressed": false, "type": "shell", "body": "Body1",
             "faces": [[20.0, 10.0, 10.0]], "thickness": "1.5", "direction": "outside"},
            {"id": 5, "name": "Pattern1", "suppressed": false, "type": "pattern", "features": [2],
             "pattern": {"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3", "spacing1": "5",
                         "dir2": [0.0, 1.0, 0.0], "count2": "2", "spacing2": "4", "alignment2": "center"}},
            {"id": 6, "name": "Pattern2", "suppressed": false, "type": "pattern", "features": [],
             "bodies": ["Body1"],
             "pattern": {"type": "circular", "origin": [0, 0, 0], "axis": [0.0, 0.0, 1.0],
                         "count": "4", "angle": "360 deg"}},
            {"id": 7, "name": "Plane1", "suppressed": false, "type": "construction_plane",
             "plane": {"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "20"}},
            {"id": 8, "name": "Mirror1", "suppressed": false, "type": "mirror", "features": [1],
             "plane": {"type": "construction", "feature": 7}},
            {"id": 9, "name": "Move1", "suppressed": false, "type": "move", "bodies": ["Body1"],
             "translate": ["1", "2", "3"], "rotate_axis": [0.0, 0.0, 1.0], "origin": [0, 0, 0],
             "angle": "90 deg", "copy": true},
            {"id": 10, "name": "Scale1", "suppressed": false, "type": "scale", "bodies": ["Body1"],
             "origin": [1.0, 2.0, 3.0], "factor": "2"},
            {"id": 11, "name": "Combine1", "suppressed": false, "type": "combine", "target": "Body1",
             "tools": ["Body2"], "operation": "cut", "keep_tools": true},
            {"id": 12, "name": "Remove1", "suppressed": false, "type": "remove", "bodies": ["Body2"]},
            {"id": 13, "name": "Path", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XZ"},
             "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                   {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [0.0, 30.0]}],
                        "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2}], "constraints": []}},
            {"id": 14, "name": "Section", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XY"},
             "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                   {"id": "c", "pos": [0.0, 0.0]}],
                        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 2.0}], "constraints": []}},
            {"id": 15, "name": "Sweep1", "suppressed": false, "type": "sweep", "sketch": 14,
             "profiles": {"type": "all"}, "path_sketch": 13, "path": ["l1"], "operation": "new_body"},
            {"id": 16, "name": "Loft1", "suppressed": false, "type": "loft", "operation": "join",
             "sections": [{"sketch": 14, "profiles": {"type": "all"}}, {"sketch": 13, "profiles": {"type": "all"}}]},
            {"id": 17, "name": "Coil1", "suppressed": false, "type": "coil", "axis": [0.0, 0.0, 1.0],
             "base": [0, 0, 0], "diameter": "10", "pitch": "3", "turns": "5", "section": "square",
             "section_size": "1", "start_angle": "90 deg", "operation": "new_body"},
            {"id": 19, "name": "PathPattern", "suppressed": false, "type": "pattern", "features": [1],
             "pattern": {"type": "path", "path_sketch": 13, "path": ["l1"], "count": "4", "spacing": "30", "extent": true}},
            {"id": 20, "name": "Open", "suppressed": false, "type": "delete_face",
             "faces": [[1.0, 2.0, 3.0]], "face_names": ["F1:top"], "heal": false},
            {"id": 18, "name": "Raise", "suppressed": false, "type": "offset_face",
             "faces": [[7.0, 15.0, 10.0]], "face_names": ["F1:top"], "distance": "2"}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let kinds: Vec<&str> = features
        .iter()
        .map(|feature| feature["definition"]["operation"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "primitive",
            "fillet",
            "chamfer",
            "shell",
            "pattern",
            "pattern",
            "datum",
            "pattern",
            "transform_bodies",
            "transform_bodies",
            "combine",
            "delete_bodies",
            "sketch",
            "sketch",
            "sweep",
            "loft",
            "helical_sweep",
            "pattern",
            "delete_faces",
            "offset"
        ]
    );
    let operation = |index: usize| features[index]["definition"]["operation"]["value"].clone();
    assert_eq!(
        operation(1)["sets"][0]["section"]["size"],
        json!({"kind": "radius", "value": bound("r")})
    );
    assert_eq!(
        operation(4)["layout"]["value"]["second"]["run"]["sides"]["kind"],
        "symmetric"
    );
    assert_eq!(
        operation(5)["layout"]["value"]["angular"]["spacing"]["value"],
        json!({"count": literal(4), "span": literal(std::f64::consts::TAU)})
    );
    // Body1 is the box. The pattern before took the name Body2 for a copy.
    let body = &operation(10)["target"]["picks"];
    assert_eq!(body["kind"], "named");
    assert!(body.to_string().contains("solidcraft:design:feature#1"));
    assert_eq!(operation(10)["tools"]["picks"]["kind"], "unread");
    assert_eq!(operation(11)["bodies"]["picks"]["kind"], "unread");
    let mirror = &operation(7)["layout"]["value"]["plane"];
    assert_eq!(
        mirror["resolved"]["origin"],
        json!({"x": 20.0, "y": 0.0, "z": 0.0})
    );
    assert!(mirror["inputs"]
        .to_string()
        .contains("solidcraft:design:feature#7"));
    assert_eq!(operation(8)["mode"]["count"], literal(1));
    let coil = operation(16)["helix"].clone();
    assert_eq!(coil["hand"], literal("right"));
    assert_eq!(coil["placement"]["resolved"]["x_axis"]["x"], 1.0);
    let start = coil["start"]["angle"]["value"].as_f64().unwrap();
    assert!((start - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert_eq!(
        operation(17)["layout"]["value"]["run"]["spacing"],
        json!({"kind": "span", "value": {"count": literal(4), "span": literal(30.0)}})
    );
}

#[test]
fn a_counterbore_hole_maps_to_the_neutral_hole() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Holes",
        "units": "mm",
        "params": [],
        "features": [
            {"id": 1, "name": "Base", "suppressed": false, "type": "box",
             "corner": [0, 0, 0], "length": "40", "width": "20", "height": "10", "operation": "new_body"},
            {"id": 2, "name": "Counterbore1", "suppressed": false, "type": "hole",
             "position": [20.0, 10.0, 10.0], "direction": [0.0, 0.0, -1.0],
             "diameter": "6", "depth": "8",
             "hole": {"type": "counterbore", "cb_diameter": "10", "cb_depth": "3"}}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let hole = &features[1]["definition"]["operation"];
    assert_eq!(hole["kind"], "hole");
    assert_eq!(hole["value"]["shape"]["diameter"], literal(6.0));
    assert_eq!(hole["value"]["shape"]["head"]["kind"], "counterbore");
    assert_eq!(
        hole["value"]["extent"],
        json!({"kind": "amount", "value": literal(8.0)})
    );
}

#[test]
fn a_split_by_a_construction_plane_maps_to_the_neutral_split() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Splits",
        "units": "mm",
        "params": [],
        "features": [
            {"id": 1, "name": "Base", "suppressed": false, "type": "box",
             "corner": [0, 0, 0], "length": "40", "width": "20", "height": "10", "operation": "new_body"},
            {"id": 2, "name": "Plane1", "suppressed": false, "type": "construction_plane",
             "plane": {"type": "offset", "base": {"type": "origin", "name": "YZ"}, "distance": "20"}},
            {"id": 3, "name": "SplitBody1", "suppressed": false, "type": "split_body",
             "body": "Body1", "plane": {"type": "construction", "feature": 2}},
            {"id": 4, "name": "SplitFace1", "suppressed": false, "type": "split_face",
             "faces": [[20.0, 10.0, 10.0]], "face_names": ["F1:top"],
             "plane": {"type": "construction", "feature": 2}},
            {"id": 5, "name": "SplitBody2", "suppressed": false, "type": "split_body",
             "body": "Body1", "plane": {"type": "origin", "name": "XY"}},
            {"id": 6, "name": "SplitFace2", "suppressed": false, "type": "split_face",
             "faces": [[20.0, 10.0, 10.0]], "face_names": ["F1:top"],
             "plane": {"type": "construction", "feature": 99}}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let kind = |index: usize| features[index]["definition"]["operation"]["kind"].clone();
    assert_eq!(kind(2), "split");
    assert_eq!(kind(3), "split");
    assert_eq!(kind(4), "split");
    assert_eq!(kind(5), "native");
    let split_body = &features[2]["definition"]["operation"]["value"]["mode"];
    let split = &split_body["targets"]["picks"];
    assert_eq!(split["kind"], "named");
    assert!(split.to_string().contains("solidcraft:design:feature#1"));
    assert_eq!(split_body["tools"]["kind"], "plane");
    assert!(split_body["tools"]["inputs"]
        .to_string()
        .contains("solidcraft:design:feature#2"));
    assert_eq!(
        features[3]["definition"]["operation"]["value"]["mode"]["targets"]["picks"]["kind"],
        "unread"
    );
    let origin_split = &features[4]["definition"]["operation"]["value"]["mode"];
    // After the first split the name stands for one of two pieces.
    assert_eq!(origin_split["targets"]["picks"]["kind"], "unread");
    assert_eq!(origin_split["tools"]["kind"], "plane");
    assert_eq!(origin_split["tools"]["inputs"].as_array().unwrap().len(), 1);
    assert!(origin_split["tools"]["inputs"]
        .to_string()
        .contains("xy_plane"));
}

#[test]
fn a_draft_on_an_origin_plane_maps_to_the_neutral_draft() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Drafts",
        "units": "mm",
        "params": [],
        "features": [
            {"id": 1, "name": "Draft1", "suppressed": false, "type": "draft",
             "faces": [[20.0, 10.0, 5.0]], "face_names": ["F1:front"],
             "neutral": "XY", "pull": [0.0, 0.0, 1.0], "angle": "10 deg"},
            {"id": 2, "name": "Draft2", "suppressed": false, "type": "draft",
             "faces": [[20.0, 10.0, 5.0]], "face_names": ["F1:front"],
             "neutral": {"type": "construction", "feature": 1}, "angle": "10 deg"}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let feature = |name: &str| {
        features
            .iter()
            .find(|feature| feature["name"] == name)
            .unwrap()
            .clone()
    };
    let draft = feature("Draft1");
    assert_eq!(draft["definition"]["operation"]["kind"], "draft");
    let operation = &draft["definition"]["operation"]["value"];
    let up = json!({"x": 0.0, "y": 0.0, "z": 1.0});
    assert_eq!(operation["neutral"]["resolved"]["normal"], up);
    assert_eq!(operation["pull"]["resolved"], up);
    let angle = operation["sets"][0]["angle"]["value"]["value"]
        .as_f64()
        .unwrap();
    assert!((angle - 10.0_f64.to_radians()).abs() < 1e-12);
    assert_eq!(
        feature("Draft2")["definition"]["operation"]["kind"],
        "native"
    );
}

#[test]
fn a_thread_maps_to_a_thread_with_its_designation() {
    let document = json!({
        "format": "solidcraft/57",
        "name": "Threads",
        "units": "mm",
        "params": [],
        "features": [
            {"id": 1, "name": "Thread1", "suppressed": false, "type": "thread",
             "face": [20.0, 10.0, 5.0], "face_names": ["F1:bore"],
             "designation": "M6", "continuous_flanks": true},
            {"id": 2, "name": "Thread2", "suppressed": false, "type": "thread",
             "face": [20.0, 10.0, 5.0], "face_names": ["F1:bore"],
             "designation": "1/4-20 UNC"}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let thread = |name: &str| {
        features
            .iter()
            .find(|feature| feature["name"] == name)
            .unwrap()["definition"]["operation"]
            .clone()
    };
    let metric = thread("Thread1");
    assert_eq!(metric["kind"], "thread");
    let spec = &metric["value"]["spec"];
    assert_eq!(spec["standard"]["standard"], "metric");
    assert_eq!(spec["standard"]["size"], literal("M6"));
    for unstated in ["major_diameter", "pitch", "modeled"] {
        assert!(spec.get(unstated).is_none(), "{unstated}: {spec}");
    }
    let other = thread("Thread2");
    assert_eq!(other["kind"], "thread");
    assert!(other["value"]["spec"].get("standard").is_none());
    assert_eq!(
        other["value"]["native_options"]["solidcraft:designation"]["value"],
        literal("1/4-20 UNC")
    );
}

#[test]
fn components_occurrences_and_joints_form_the_product_structure() {
    let identity = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0]
    ]);
    let moved = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [10.0, 20.0, 30.0, 1.0]
    ]);
    let document = json!({
        "format": "solidcraft/57",
        "name": "Hinge",
        "units": "mm",
        "params": [],
        "components": [
            {"id": 1, "name": "Leaf", "parent": 0, "identification_color_index": 0},
            {"id": 5, "name": "Pin", "parent": 1, "identification_color_index": 1}
        ],
        "occurrences": [
            {"id": 2, "component": 1, "parent": 0, "name": "Leaf:1", "transform": identity, "grounded": true},
            {"id": 3, "component": 1, "parent": 0, "name": "Leaf:2", "transform": moved, "grounded": false},
            {"id": 6, "component": 5, "parent": 1, "name": "Pin:1", "transform": moved, "grounded": false}
        ],
        "assembly": {
            "joints": [
                {"id": 1, "name": "Hinge", "kind": "revolute", "a": {"occurrence": 2, "snap":
                    {"type": "frame", "origin": [1.0, 2.0, 3.0], "x": [0.0, 1.0, 0.0], "z": [0.0, 0.0, 1.0]}},
                 "b": {"occurrence": 3, "snap": {"type": "point", "point": [0.0, 0.0, 0.0]}},
                 "values": [0.5], "limits": [[-1.0, 1.0]], "flip": false, "offset": 2.0,
                 "offset_xy": [1.0, 0.0], "angle": 0.0},
                {"id": 2, "name": "Pivot", "kind": "revolute", "a": {"occurrence": 2, "snap":
                    {"type": "circle_center", "pick": [1.0, 37.0, 4.0]}},
                 "b": {"occurrence": 3, "snap": {"type": "point", "point": [0.0, 0.0, 0.0]}},
                 "values": [0.0], "limits": [null], "flip": true, "offset": 0.0, "offset_xy": [0.0, 0.0], "angle": 0.0}
            ],
            "links": [{"a": 1, "b": 2, "ratio": 1.0}]
        },
        "features": [
            {"id": 7, "name": "Block", "suppressed": false, "type": "box", "component": 1,
             "corner": [0, 0, 0], "length": "4", "width": "4", "height": "4", "operation": "new_body"}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let model = cadmpeg_core::serde_erase::json::to_value(&result.ir().model).unwrap();
    let ids = |key: &str| -> Vec<String> {
        model[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row["id"]
                    .as_str()
                    .unwrap()
                    .rsplit('#')
                    .next()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(ids("product_definitions"), ["0", "1", "5"]);
    assert!(result
        .ir()
        .model
        .product_definitions
        .iter()
        .all(|definition| definition.kind.is_none()));
    assert_eq!(ids("occurrences"), ["2", "3", "6"]);
    let owned = |definition: &str| -> Vec<String> {
        let row = model["product_definitions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"].as_str().unwrap().ends_with(definition))
            .unwrap();
        row["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().rsplit('#').next().unwrap().to_owned())
            .collect()
    };
    assert_eq!(owned("#0"), ["2", "3"]);
    assert_eq!(owned("#1"), ["6"]);
    assert!(owned("#5").is_empty());
    let pin = model["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"].as_str().unwrap().ends_with("#6"))
        .unwrap();
    assert_eq!(pin["prototype"], "solidcraft:design:product#5");
    assert_eq!(pin["transform"][0], json!([1.0, 0.0, 0.0, 10.0]));
    assert_eq!(pin["transform"][2], json!([0.0, 0.0, 1.0, 30.0]));
    let design = &result.ir().design;
    let joints: Vec<_> = design
        .features
        .iter()
        .map(|feature| cadmpeg_core::serde_erase::json::to_value(feature).unwrap())
        .filter(|feature| feature["definition"]["operation"]["kind"] == "joint")
        .collect();
    assert_eq!(
        timeline(result.ir())[0]
            .component
            .as_ref()
            .unwrap()
            .as_str(),
        "solidcraft:design:product#1"
    );
    assert_eq!(joints.len(), 1);
    assert_eq!(joints[0]["id"], "solidcraft:design:feature#joint%3A1");
    let grounded: Vec<_> = design.scopes[0]
        .occurrences
        .iter()
        .filter(|(_, occurrence)| occurrence.grounded == Some(true))
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(grounded, ["solidcraft:design:occurrence#2"]);
    let joint = &joints[0]["definition"]["operation"]["value"];
    let motion = &joint["kind"]["value"];
    assert_eq!(motion["motion"]["kind"], "revolute");
    assert_eq!(motion["limits"][0]["limits"]["max"], literal(1.0));
    assert_eq!(joint["alignment"]["kind"], "opposed");
    let first = &joint["connectors"][0]["resolved"];
    assert_eq!(first["origin"], json!({"x": 1.0, "y": 2.0, "z": 3.0}));
    assert_eq!(first["x_axis"], json!({"x": 0.0, "y": 1.0, "z": 0.0}));
    assert_eq!(motion["offset"]["z"], literal(2.0));
    let codes = loss_codes(&bytes);
    assert!(codes.contains(&"solidcraft/assembly.joint-unresolved".to_owned()));
    assert!(codes.contains(&"solidcraft/assembly.motion-undecoded".to_owned()));
}

#[test]
fn a_definition_outside_the_root_span_does_not_assign_a_component() {
    let part = ProductDefinitionId::try_from("solidcraft:design:product#other").unwrap();
    let mut ir = CadIr::empty();
    ir.model
        .product_definitions
        .push(ProductDefinition::new(part.clone(), Storage::Embedded));
    ir.design.scopes.push(DesignScope::new(part));
    let document = json!({
        "format": "solidcraft/57",
        "name": "Box",
        "units": "mm",
        "params": [],
        "features": [{
            "id": 1, "name": "Block", "suppressed": false, "type": "box",
            "corner": [0, 0, 0], "length": "4", "width": "4", "height": "4",
            "operation": "new_body"
        }]
    });
    let object = document.as_object().unwrap();
    crate::test_support::with_context(|ctx| {
        let mut losses = Vec::new();
        let defaults = crate::migrate::MigratedDefaults::default();
        crate::history::decode(
            ctx,
            object,
            &defaults,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut ir,
            &mut losses,
        )
        .unwrap();
    });
    assert!(ir.model.product_definitions.len() > 1);
    assert!(ir.design.features[0].component.is_none());
}

#[test]
fn a_named_view_is_a_camera_and_a_hidden_occurrence_is_hidden() {
    let mut document = box_document("solidcraft/57");
    document["named_views"] = json!([
        {"name": "Front", "target": [1.0, 2.0, 3.0], "yaw": 0.0, "pitch": 0.0, "distance": 10.0, "fov": 0.0}
    ]);
    document["components"] = json!([{"id": 1, "name": "Leaf", "parent": 0}]);
    document["occurrences"] = json!([
        {"id": 2, "component": 1, "parent": 0, "name": "Leaf:1", "grounded": false}
    ]);
    document["visibility"] = json!({"hidden_occurrences": [[2]]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let model = cadmpeg_core::serde_erase::json::to_value(&result.ir().model).unwrap();
    let retained = serde_json::to_string(&result.ir().native).unwrap();
    assert!(
        retained.contains("solidcraft:native:section#named_views"),
        "{retained}"
    );
    let view = &model["saved_views"][0];
    assert_eq!(view["name"], "Front");
    assert_eq!(
        view["camera"]["target"],
        json!({"x": 1.0, "y": 2.0, "z": 3.0})
    );
    let hidden = model["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"].as_str().unwrap().ends_with("#2"))
        .unwrap();
    assert_eq!(hidden["visible"], false);
}

#[test]
fn an_earlier_design_decodes_through_the_upgrade() {
    let document = json!({
        "format": "solidcraft/5",
        "name": "Old",
        "units": "mm",
        "params": [],
        "features": [
            {"id": 1, "name": "S", "suppressed": false, "type": "sketch",
             "plane": {"type": "origin", "name": "XZ"},
             "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                   {"id": "c", "pos": [0.0, 0.0]}],
                        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 2.0}], "constraints": []}},
            {"id": 2, "name": "E", "suppressed": false, "type": "extrude", "sketch": 1,
             "profiles": {"type": "all"}, "operation": "new_body",
             "extent": {"distance": "10", "direction": "negative", "distance2": "4"}}
        ]
    });
    let bytes = serde_json::to_vec(&document).unwrap();
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let sketch =
        cadmpeg_core::serde_erase::json::to_value(&result.ir().design.sketches[0]).unwrap();
    assert_eq!(
        sketch["plane"]["resolved"]["z_axis"],
        json!({"x": 0.0, "y": -1.0, "z": 0.0})
    );
    let features = features(&bytes);
    let extrude = &features[1]["definition"]["operation"]["value"];
    assert_eq!(extrude["direction"]["reversed"], literal(false));
    assert_eq!(
        extrude["span"],
        json!({"kind": "between",
               "start": {"kind": "amount", "value": literal(4.0)},
               "end": {"kind": "amount", "value": literal(10.0)}})
    );
    assert!(!loss_codes(&bytes).contains(&"solidcraft/history.features-undecoded".to_owned()));
    let result = cadmpeg_test_support::EditableDecodeResult::from(result);
    let fidelity = cadmpeg_core::serde_erase::json::to_value(result.source_fidelity()).unwrap();
    assert_eq!(
        fidelity["annotations"]["exactness"]["solidcraft:design:sketch#1"]["fields"]["plane"],
        "derived"
    );
}

#[test]
fn a_current_two_sided_extrude_keeps_the_side_of_each_distance() {
    let extrude = |direction: &str, distance: &str, follows: bool| {
        let mut extent = json!({"distance": distance, "direction": direction, "distance2": "4"});
        if follows {
            extent["second_follows_first"] = json!(true);
        }
        let document = json!({
            "format": "solidcraft/57", "name": "T", "units": "mm", "params": [],
            "features": [
                {"id": 1, "name": "S", "suppressed": false, "type": "sketch",
                 "plane": {"type": "origin", "name": "XY"},
                 "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                       {"id": "c", "pos": [0.0, 0.0]}],
                            "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 2.0}], "constraints": []}},
                {"id": 2, "name": "E", "suppressed": false, "type": "extrude", "sketch": 1,
                 "profiles": {"type": "all"}, "operation": "new_body", "extent": extent}
            ]
        });
        let features = features(&serde_json::to_vec(&document).unwrap());
        features[1]["definition"]["operation"]["value"].clone()
    };
    let negative = extrude("negative", "10", false);
    assert_eq!(negative["direction"]["reversed"], literal(true));
    assert_eq!(negative["span"]["start"]["value"], literal(4.0));
    assert_eq!(
        extrude("positive", "-10", false)["kind"],
        "solidcraft:extrude"
    );
    let follows = extrude("positive", "-10", true);
    assert_eq!(follows["direction"]["reversed"], literal(true));
}

#[test]
fn through_all_extrude_direction_follows_the_saved_format() {
    for (format, by_direction, expected) in [
        ("solidcraft/51", false, false),
        ("solidcraft/52", false, true),
        ("solidcraft/87", true, false),
    ] {
        let document = json!({
            "format": format, "name": "T", "units": "mm", "params": [],
            "features": [
                {"id": 1, "name": "S", "suppressed": false, "type": "sketch",
                 "plane": {"type": "origin", "name": "XY"},
                 "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                                       {"id": "c", "pos": [0.0, 0.0]}],
                            "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 2.0}],
                            "constraints": []}},
                {"id": 2, "name": "E", "suppressed": false, "type": "extrude", "sketch": 1,
                 "profiles": {"type": "all"}, "operation": "new_body",
                 "extent": {"distance": "-10 mm", "direction": "positive", "through_all": true,
                            "through_all_by_direction": by_direction}}
            ]
        });
        let decoded = features(&serde_json::to_vec(&document).unwrap());
        let operation = &decoded[1]["definition"]["operation"]["value"];
        assert_eq!(
            operation["direction"]["reversed"],
            literal(expected),
            "{format}"
        );
    }
}

#[test]
fn a_pending_format_names_only_the_changes_it_does_not_read() {
    let mut document = box_document("solidcraft/58");
    document["format_pending"] = json!(["joint-lateral-offsets", "sketch-3d-relations"]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let codes = loss_codes(&bytes);
    let unread = codes
        .iter()
        .filter(|code| code.as_str() == "solidcraft/document.pending-change-unread")
        .count();
    assert_eq!(unread, 1, "one loss names the unread changes: {codes:?}");
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let report = cadmpeg_core::serde_erase::json::to_value(result.report()).unwrap();
    assert_eq!(
        report["identity"]["dialects"]["primary"]["dialect"],
        "solidcraft:json-v58-pending"
    );
}

#[test]
fn a_null_list_of_pending_changes_lists_none() {
    let mut document = box_document("solidcraft/87");
    document["format_pending"] = json!(null);
    let bytes = serde_json::to_vec(&document).unwrap();
    assert_eq!(dialect(&bytes), "solidcraft:json-v87");
    let codes = loss_codes(&bytes);
    assert!(
        !codes.contains(&"solidcraft/document.pending-change-unread".to_owned()),
        "{codes:?}"
    );
}

#[test]
fn body_and_face_looks_colour_the_cached_body() {
    let bytes = crate::test_support::cached_design_editing(|document| {
        document["appearances"] = json!({
            "bodies": {"Body1": {"name": "Custom", "color": [255, 0, 0], "opacity": 0.5}},
            "faces": [{"body": "Body1", "point": [10.0, 0.0, 2.0], "name": "F2:side",
                       "look": {"name": "Blue", "color": [0, 0, 255], "opacity": 1.0,
                                "pbr": {"metallic": 0.25, "roughness": 0.5, "dielectric_ior": 1.5}}}]
        });
        document["materials"] = json!({"Body1": "Resin"});
        document["user_materials"] = json!([{"name": "Resin", "density": 1.2,
            "appearance": {"name": "Resin", "color": [10, 20, 30], "opacity": 1.0}}]);
        document["visibility"] = json!({"hidden_bodies": ["Body1"]});
    });
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let geometry = &result.ir().geometry;
    let body = shown_color(result.ir(), &geometry.bodies[0].id).unwrap();
    assert_eq!(
        (body.r(), body.g(), body.b(), body.a()),
        (1.0, 0.0, 0.0, 0.5)
    );
    let coloured: Vec<_> = geometry
        .faces
        .iter()
        .filter_map(|face| stated_color(result.ir(), &face.id))
        .collect();
    assert_eq!(coloured.len(), 1);
    assert_eq!((coloured[0].r(), coloured[0].b()), (0.0, 1.0));
    assert_eq!(geometry.bodies[0].visible, Some(false));
    let model = cadmpeg_core::serde_erase::json::to_value(&result.ir().model).unwrap();
    let bindings = model["appearance_bindings"].as_array().unwrap();
    assert_eq!(bindings.len(), 2);
    let body = bindings
        .iter()
        .find(|binding| binding["target"]["entity"]["kind"] == "body")
        .unwrap();
    assert_eq!(body["channels"]["physical_material"], "Resin");
    let face = bindings
        .iter()
        .find(|binding| binding["target"]["entity"]["kind"] == "face")
        .unwrap();
    let look = model["appearances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|look| look["id"] == face["appearance"])
        .unwrap();
    assert_eq!(look["name"], "Blue");
    assert_eq!(look["properties"]["metallic"], 0.25);
    let mass = &model["mass_properties"][0];
    assert_eq!(
        mass["target"]["entity"]["body"],
        json!(geometry.bodies[0].id)
    );
    assert_eq!(mass["material"], model["physical_materials"][0]["id"]);
    let density = model["physical_materials"][0]["density"].as_f64().unwrap();
    assert!((density - 1.2e-6).abs() < 1e-18, "{density}");
}

mod joint_limits;
mod joints;
mod looks;
mod occurrences;
mod parameters;
mod records;
mod repeated_ids;
mod replay;
mod suppressed_body;
mod unread_content;

#[test]
fn a_sweep_carries_its_orientation_twist_and_scale_and_keeps_rails_native() {
    let path = json!({"id": 1, "name": "Path", "suppressed": false, "type": "sketch",
        "plane": {"type": "origin", "name": "XZ"},
        "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                              {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [0.0, 30.0]}],
                   "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2}], "constraints": []}});
    let section = json!({"id": 2, "name": "Section", "suppressed": false, "type": "sketch",
        "plane": {"type": "origin", "name": "XY"},
        "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                              {"id": "c", "pos": [0.0, 0.0]}],
                   "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 2.0}], "constraints": []}});
    let sweep = |id: u64, extra: serde_json::Value| {
        let mut record = json!({"id": id, "name": format!("Sweep{id}"), "suppressed": false,
            "type": "sweep", "sketch": 2, "profiles": {"type": "all"}, "path_sketch": 1,
            "path": ["l1"], "operation": "new_body"});
        for (key, value) in extra.as_object().unwrap() {
            record[key] = value.clone();
        }
        record
    };
    let document = json!({"format": "solidcraft/57", "name": "Sweeps", "units": "mm", "params": [],
        "features": [path, section,
            sweep(3, json!({"twist": "90 deg", "scale": "0.5", "orientation": "parallel"})),
            sweep(4, json!({"rails": [{"sketch": 1, "curves": ["l1"]}]})),
            sweep(5, json!({"orientation": {"direction": [1.0, 0.0, 0.0]}}))]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let value = |index: usize| &features[index]["definition"]["operation"];
    assert_eq!(value(2)["kind"], "sweep");
    let controls = &value(2)["value"]["controls"];
    assert_eq!(controls["orientation"]["kind"], "fixed");
    let twist = controls["twist"]["value"]["value"].as_f64().unwrap();
    assert!((twist - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    assert_eq!(controls["scaling"]["value"]["value"]["end"], literal(0.5));
    assert_eq!(value(3)["kind"], "native");
    assert_eq!(value(4)["kind"], "native");
}

#[test]
fn a_sweep_without_orientation_leaves_it_unstated() {
    let path = json!({"id": 1, "name": "Path", "suppressed": false, "type": "sketch",
        "plane": {"type": "origin", "name": "XZ"},
        "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                              {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [0.0, 30.0]}],
                   "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2}], "constraints": []}});
    let section = json!({"id": 2, "name": "Section", "suppressed": false, "type": "sketch",
        "plane": {"type": "origin", "name": "XY"},
        "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                              {"id": "c", "pos": [0.0, 0.0]}],
                   "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 2.0}], "constraints": []}});
    let document = json!({"format": "solidcraft/57", "name": "Sweeps", "units": "mm", "params": [],
        "features": [path, section,
            {"id": 3, "name": "Sweep3", "suppressed": false,
             "type": "sweep", "sketch": 2, "profiles": {"type": "all"}, "path_sketch": 1,
             "path": ["l1"], "operation": "new_body"}]});
    let features = features(&serde_json::to_vec(&document).unwrap());
    let controls = &features[2]["definition"]["operation"]["value"]["controls"];
    assert!(controls["orientation"].is_null(), "{controls}");
}

#[test]
fn a_loft_carries_its_rails() {
    let line = |id: u64, name: &str, plane: &str, top: f64| {
        json!({"id": id, "name": name,
        "suppressed": false, "type": "sketch", "plane": {"type": "origin", "name": plane},
        "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                              {"id": "p1", "pos": [0.0, 0.0]}, {"id": "p2", "pos": [0.0, top]}],
                   "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2}], "constraints": []}})
    };
    let circle = |id: u64, name: &str, radius: f64| {
        json!({"id": id, "name": name,
        "suppressed": false, "type": "sketch", "plane": {"type": "origin", "name": "XY"},
        "sketch": {"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                              {"id": "c", "pos": [0.0, 0.0]}],
                   "curves": [{"id": "c1", "type": "circle", "c": 1, "r": radius}], "constraints": []}})
    };
    let loft = |id: u64, extra: serde_json::Value| {
        let mut record = json!({"id": id, "name": format!("Loft{id}"), "suppressed": false,
            "type": "loft", "operation": "new_body",
            "sections": [{"sketch": 1, "profiles": {"type": "all"}}, {"sketch": 2, "profiles": {"type": "all"}}]});
        for (key, value) in extra.as_object().unwrap() {
            record[key] = value.clone();
        }
        record
    };
    let document = json!({"format": "solidcraft/57", "name": "Lofts", "units": "mm", "params": [],
        "features": [circle(1, "A", 5.0), circle(2, "B", 3.0), line(3, "Rail", "XZ", 20.0),
            loft(4, json!({"rails": [{"sketch": 3, "curves": ["l1"]}]})),
            loft(5, json!({"rails": [{"sketch": 3, "curves": ["l1"]}], "rail_fit": "stretch"}))]});
    let bytes = serde_json::to_vec(&document).unwrap();
    let features = features(&bytes);
    let value = |index: usize| &features[index]["definition"]["operation"];
    assert_eq!(value(3)["kind"], "loft");
    assert_eq!(value(3)["value"]["guides"].as_array().unwrap().len(), 1);
    assert_eq!(value(4)["kind"], "native");
}

#[test]
fn conics_and_nurbs_splines_become_neutral_nurbs_entities() {
    let document = json!({"format": "solidcraft/57", "name": "Curves", "units": "mm", "params": [],
        "features": [{"id": 1, "name": "S", "suppressed": false, "type": "sketch",
            "plane": {"type": "origin", "name": "XY"},
            "sketch": {"points": [
                {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                {"id": "a", "pos": [0.0, 0.0]}, {"id": "b", "pos": [10.0, 0.0]},
                {"id": "apex", "pos": [5.0, 8.0]},
                {"id": "q1", "pos": [0.0, 20.0]}, {"id": "q2", "pos": [5.0, 30.0]},
                {"id": "q3", "pos": [10.0, 20.0]}],
              "curves": [
                {"id": "k1", "type": "conic", "a": 1, "b": 2, "apex": 3, "rho": 0.5},
                {"id": "s1", "type": "spline", "pts": [4, 5, 6], "control": true, "degree": 2,
                 "nurbs": {"knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0], "weights": [1.0, 2.0, 1.0]}}],
              "constraints": []}}]});
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let entities =
        cadmpeg_core::serde_erase::json::to_value(&decoded.ir().design.sketch_entities).unwrap();
    let entities = entities.as_array().unwrap();
    assert_eq!(entities.len(), 8, "{entities:?}");
    let poles = |name: &str| {
        let id = format!("solidcraft:design:sketch-entity#1%3A{name}");
        let entity = entities.iter().find(|entity| entity["id"] == id).unwrap();
        let curve = &entity["definition"]["value"];
        assert_eq!(curve["kind"], "nurbs", "{entity}");
        curve["value"]["poles"]["points"].clone()
    };
    let weights: Vec<f64> = poles("k1")
        .as_array()
        .unwrap()
        .iter()
        .map(|pole| pole["weight"].as_f64().unwrap())
        .collect();
    assert_eq!(weights, [1.0, 1.0, 1.0]);
    assert_eq!(poles("s1")[1]["weight"], 2.0);
}

#[test]
fn a_point_cloud_decodes_placed_in_the_design() {
    let mut blob = b"SCPNTS01".to_vec();
    blob.extend_from_slice(&2_u64.to_le_bytes());
    blob.extend_from_slice(&1_u64.to_le_bytes());
    for value in [1.0_f32, 0.0, 0.0, 0.0, 2.0, 0.0] {
        blob.extend_from_slice(&value.to_le_bytes());
    }
    blob.extend_from_slice(&[255, 0, 0, 0, 0, 255]);
    let name = blob_name(&blob, "points");
    let mut document = box_document("solidcraft/57");
    document["point_clouds"] = json!([{
        "id": 1, "name": "Scan", "file": "scan.xyz", "origin": [10.0, 0.0, 0.0],
        "points": "", "points_blob": name, "units": "mm",
        "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 5.0], [0.0, 0.0, 1.0, 0.0],
                      [0.0, 0.0, 0.0, 1.0]],
    }]);
    let bytes = container(&document, &[(&name, &blob)]);
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap(),
    );
    let clouds =
        cadmpeg_core::serde_erase::json::to_value(&decoded.ir().model.point_clouds).unwrap();
    let cloud = &clouds[0];
    assert_eq!(cloud["name"], "Scan");
    assert_eq!(
        cloud["positions"][0],
        json!({"x": 11.0, "y": 5.0, "z": 0.0})
    );
    assert_eq!(
        cloud["positions"][1],
        json!({"x": 10.0, "y": 7.0, "z": 0.0})
    );
    assert_eq!(cloud["colors"][1]["b"], 1.0);
}

#[test]
fn a_note_decodes_to_a_pmi_note_at_its_anchor() {
    let mut document = box_document("solidcraft/57");
    document["notes"] = json!([
        {"id": 1, "anchor": [1.0, 2.0, 3.0], "text": "Check clearance\nhere"},
        {"id": 2, "anchor": [0.0, 0.0, 0.0], "text": "Hidden one", "hidden": true},
    ]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap(),
    );
    let notes = cadmpeg_core::serde_erase::json::to_value(&decoded.ir().model.pmi).unwrap();
    let messages: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.clone())
        .collect();
    assert_eq!(notes.as_array().unwrap().len(), 2, "{messages:?}");
    let note = &notes[0]["definition"];
    assert_eq!(note["kind"], "presentation");
    assert_eq!(note["form"]["kind"], "note");
    assert_eq!(note["text"], "Check clearance\nhere");
    assert_eq!(
        note["placement"]["value"],
        json!({"x": 1.0, "y": 2.0, "z": 3.0})
    );
    assert_eq!(notes[1]["visible"], false);
}

#[test]
fn a_canvas_image_decodes_to_an_embedded_asset() {
    let png = b"\x89PNG\r\n\x1a\nimage";
    let name = blob_name(png, "png");
    let mut document = box_document("solidcraft/57");
    document["canvases"] = json!([{
        "id": 1, "name": "Front", "format": "png", "data": "", "image_blob": name,
        "pixels": [2, 2], "plane": {"type": "origin", "name": "XZ"}, "center": [0.0, 0.0],
        "width": 10.0, "angle": 0.0, "opacity": 0.5, "visible": true,
    }]);
    let bytes = container(&document, &[(&name, png)]);
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap(),
    );
    let assets = cadmpeg_core::serde_erase::json::to_value(&decoded.ir().model.assets).unwrap();
    assert_eq!(assets.as_array().unwrap().len(), 1, "{assets}");
    assert_eq!(assets[0]["name"], "Front");
    assert_eq!(assets[0]["media_type"], "image/png");
    assert_eq!(assets[0]["content"]["kind"], "embedded");
}

#[test]
fn an_image_or_point_member_that_does_not_expand_keeps_the_document() {
    let png = b"\x89PNG\r\n\x1a\nimage";
    let (image, points) = (blob_name(png, "png"), blob_name(png, "points"));
    let undecoded = "solidcraft/document.section-undecoded".to_owned();
    for (section, record, name) in [
        (
            "canvases",
            json!([{"id": 1, "format": "png", "image_blob": image}]),
            &image,
        ),
        (
            "point_clouds",
            json!([{"id": 1, "name": "Scan", "origin": [0.0, 0.0, 0.0], "points_blob": points}]),
            &points,
        ),
    ] {
        let mut document = box_document("solidcraft/57");
        document[section] = record;
        let bytes = archive(&[
            RawEntry::compressed(name, 8, b"\xff\xff", png),
            RawEntry::stored("document.json", &serde_json::to_vec(&document).unwrap()),
            RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#),
        ]);
        let codes = loss_codes(&bytes);
        assert!(codes.contains(&undecoded), "{section}: {codes:?}");
    }
}

#[test]
fn a_container_marker_that_does_not_expand_keeps_the_design() {
    let document = serde_json::to_vec(&box_document("solidcraft/57")).unwrap();
    let mut marker = RawEntry::stored("container.json", br#"{"format":"solidcraft-container/1"}"#);
    marker.crc32 ^= 1;
    let bytes = archive(&[RawEntry::stored("document.json", &document), marker]);
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().design.features.len(), 1);
    assert_eq!(result.ir().design.parameters.len(), 1);
    let codes = loss_codes(&bytes);
    assert!(
        codes.contains(&"solidcraft/source.dialect-unverified".to_owned()),
        "{codes:?}"
    );
}

#[test]
fn a_section_record_without_an_id_keeps_apart_from_the_id_that_is_its_place() {
    let mut document = box_document("solidcraft/57");
    document["notes"] = json!([
        {"id": 1, "text": "one", "anchor": [0.0, 0.0, 0.0]},
        {"text": "two", "anchor": [1.0, 0.0, 0.0]}
    ]);
    document["canvases"] = json!([
        {"id": 1, "format": "png", "data": "iVBORw0KGgo="},
        {"format": "png", "data": "iVBORw0KGg=="}
    ]);
    let ir = crate::test_support::design_ir(&document);
    let texts: Vec<_> = ir
        .model
        .pmi
        .iter()
        .map(|note| {
            cadmpeg_core::serde_erase::json::to_value(note)
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts.iter().any(|text| text.contains("\"two\"")),
        "{texts:?}"
    );
    assert_eq!(ir.model.assets.len(), 2);
}

#[test]
fn the_relation_joints_parallel_perpendicular_and_angle_have_neutral_families() {
    let identity = json!([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0]
    ]);
    let snap = json!({"type": "point", "point": [0.0, 0.0, 0.0]});
    let joint = |id: u64, kind: &str, angle: f64| {
        json!({"id": id, "name": kind, "kind": kind,
            "a": {"occurrence": 2, "snap": snap}, "b": {"occurrence": 3, "snap": snap},
            "values": [], "limits": [], "flip": false, "offset": 0.0,
            "offset_xy": [0.0, 0.0], "angle": angle})
    };
    let document = json!({
        "format": "solidcraft/57", "name": "Relations", "units": "mm", "params": [],
        "components": [{"id": 1, "name": "Leaf", "parent": 0, "identification_color_index": 0}],
        "occurrences": [
            {"id": 2, "component": 1, "parent": 0, "name": "A", "transform": identity, "grounded": false},
            {"id": 3, "component": 1, "parent": 0, "name": "B", "transform": identity, "grounded": false}],
        "assembly": {"joints": [
            joint(1, "parallel", 0.0), joint(2, "perpendicular", 0.0), joint(3, "angle", 0.5),
            joint(4, "point_on_plane", 0.0)]},
        "features": []
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let joints: Vec<_> = result
        .ir()
        .design
        .features
        .iter()
        .map(|feature| {
            cadmpeg_core::serde_erase::json::to_value(feature).unwrap()["definition"]["operation"]
                ["value"]
                .clone()
        })
        .collect();
    let kinds: Vec<_> = joints
        .iter()
        .map(|joint| joint["kind"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["parallel", "perpendicular", "angle"]);
    assert_eq!(joints[2]["kind"]["value"]["angle"], literal(0.5));
}

#[test]
fn bare_parameter_reference_expressions_validate_and_write_back() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let mut document = box_document("solidcraft/57");
    document["params"] = json!([
        {"name": "w", "expr": "20 mm", "unit": "mm", "model": false},
        {"name": "n", "expr": "5", "unit": "", "model": false},
        {"name": "d1", "expr": "w", "unit": "mm", "model": true},
        {"name": "d2", "expr": "n", "unit": "mm", "model": true}
    ]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(&bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).unwrap();
    assert!(
        validation.is_ok(),
        "bare parameter references failed IR validation: {:?}",
        validation.findings
    );
    let mut source_less = decoded.ir().clone();
    source_less.source = None;
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(&source_less, None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut generated = Vec::new();
    plan.write_to(&mut generated).unwrap();
    let parsed: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(&generated).unwrap();
    let params = parsed["params"].as_array().unwrap();
    let d1 = params.iter().find(|p| p["name"] == "d1").unwrap();
    assert_eq!(d1["expr"], "w");
    let d2 = params.iter().find(|p| p["name"] == "d2").unwrap();
    assert_eq!(d2["expr"], "n");
}

#[test]
fn generated_primitive_keeps_its_parameter_binding() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    let document = box_document("solidcraft/87");
    let bytes = serde_json::to_vec(&document).unwrap();
    let mut decoded = EditableDecodeResult::from(
        SolidcraftCodec
            .decode(
                &mut Cursor::new(&bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap(),
    );
    let parameter = decoded.ir().design.parameters[0].id.clone();
    {
        let mut ir = decoded.ir_mut();
        let cadmpeg_ir::design::feature::FeatureOperation::Primitive(primitive) =
            &mut ir.design.features[0].definition.operation
        else {
            panic!("expected primitive")
        };
        let cadmpeg_ir::design::ops::swept::PrimitiveShape::Box { size } = &mut primitive.shape
        else {
            panic!("expected box")
        };
        size[0] = Some(cadmpeg_ir::design::dimension::Dimension::Parameter(
            parameter,
        ));
    }
    let plan = crate::test_support::encoder()
        .plan(
            EncodeInput::new(decoded.ir(), None)
                .with_target(TargetRequest::Explicit("solidcraft:json-v87")),
        )
        .unwrap();
    let mut generated = Vec::new();
    plan.write_to(&mut generated).unwrap();
    let result: serde_json::Value =
        cadmpeg_core::serde_erase::json::from_slice(&generated).unwrap();
    assert_eq!(result["features"][0]["length"], "w");
}

#[test]
fn sheet_contour_decodes_to_contour_flange_and_refuses_invalid_inputs() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;

    let sketch = json!({
        "id": 1,
        "name": "Contour",
        "suppressed": false,
        "type": "sketch",
        "plane": {"type": "origin", "name": "XZ"},
        "sketch": {
            "points": [
                {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                {"id": "p1", "pos": [0.0, 0.0], "fixed": false},
                {"id": "p2", "pos": [40.0, 0.0], "fixed": false},
                {"id": "p3", "pos": [40.0, -30.0], "fixed": false}
            ],
            "curves": [
                {"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false},
                {"id": "l2", "type": "line", "a": 2, "b": 3, "construction": false}
            ],
            "constraints": []
        }
    });
    let document = json!({
        "format": "solidcraft/87",
        "name": "Sheet",
        "units": "mm",
        "params": [{"name": "len", "expr": "50 mm", "unit": "mm", "model": false}],
        "features": [
            sketch,
            {
                "id": 2,
                "name": "ContourFlange",
                "suppressed": false,
                "type": "sheet_contour",
                "sketch": 1,
                "curves": ["l1", "l2"],
                "distance": "len",
                "thickness": "2 mm",
                "bend_radius": "1.5 mm"
            }
        ]
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let report = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
        result.ir(),
        result.source_fidelity(),
    )
    .unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
    let FeatureOperation::SheetMetal(sheet) = &result.ir().design.features[1].definition.operation
    else {
        panic!("expected SheetMetal feature");
    };
    let SheetMetalKind::ContourFlange {
        edges,
        extent,
        thickness,
        bend,
        ..
    } = &sheet.kind
    else {
        panic!("expected ContourFlange");
    };
    assert!(edges.is_none());
    assert!(extent.is_some());
    assert!(thickness.is_some());
    assert!(bend.radius.is_some());

    // Unknown field or non-positive distance falls back cleanly to native.
    for bad in [
        json!({"id": 2, "type": "sheet_contour", "sketch": 1, "curves": ["l1"], "distance": "0 mm"}),
        json!({"id": 2, "type": "sheet_contour", "sketch": 1, "curves": ["l1"], "distance": "10 mm", "unknown_option": true}),
    ] {
        let doc = json!({
            "format": "solidcraft/87", "name": "BadSheet", "units": "mm",
            "params": [], "features": [sketch, bad]
        });
        let res = SolidcraftCodec
            .decode(
                &mut Cursor::new(serde_json::to_vec(&doc).unwrap()),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert!(res.report().losses.iter().any(|loss| loss
            .code
            .to_string()
            .ends_with("history.features-undecoded")));
    }
}

#[test]
fn cached_intermediate_states_validate_and_respect_chain_depth_limit() {
    let full = SolidcraftCodec
        .decode(
            &mut Cursor::new(crate::test_support::CACHED_DESIGN),
            &DecodeOptions::default(),
        )
        .unwrap();
    let report = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
        full.ir(),
        full.source_fidelity(),
    )
    .unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
    assert_eq!(full.ir().design.evaluations.len(), 2);

    let mut options = DecodeOptions::default();
    options.policy.limits.max_state_chain_depth = 1;
    let capped = SolidcraftCodec
        .decode(
            &mut Cursor::new(crate::test_support::CACHED_DESIGN),
            &options,
        )
        .unwrap();
    assert_eq!(capped.ir().design.evaluations.len(), 1);
    assert!(capped
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string().ends_with("cache.model-undecoded")));
}

mod live_chain;
mod operation_sizes;
mod part_isolation;
mod patterns;
mod point_clouds;
mod reader_links;
mod selections;
mod sketch_constructs;
mod sketch_points;
pub(crate) mod sketch_writer;

#[test]
fn a_sketch_curve_with_no_mark_states_that_it_bounds_a_profile() {
    let document = json!({
        "format": "solidcraft/87",
        "name": "Marks",
        "units": "mm",
        "features": [{
            "id": 1,
            "name": "Sketch",
            "suppressed": false,
            "type": "sketch",
            "plane": {"type": "origin", "name": "XZ"},
            "sketch": {
                "points": [
                    {"id": "origin", "pos": [0.0, 0.0], "fixed": true},
                    {"id": "p1", "pos": [0.0, 0.0], "fixed": false},
                    {"id": "p2", "pos": [40.0, 0.0], "fixed": false},
                    {"id": "p3", "pos": [40.0, -30.0], "fixed": false}
                ],
                "curves": [
                    {"id": "l1", "type": "line", "a": 1, "b": 2},
                    {"id": "l2", "type": "line", "a": 2, "b": 3, "centerline": true}
                ],
                "constraints": []
            }
        }]
    });
    let result = SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(&document).unwrap()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let entities =
        cadmpeg_core::serde_erase::json::to_value(&result.ir().design.sketch_entities).unwrap();
    let stated: Vec<_> = entities
        .as_array()
        .unwrap()
        .iter()
        .filter(|entity| entity.to_string().contains("\"line\""))
        .map(|entity| entity["construction"].as_bool())
        .collect();
    assert_eq!(stated, [Some(false), Some(true)], "{entities}");
}
