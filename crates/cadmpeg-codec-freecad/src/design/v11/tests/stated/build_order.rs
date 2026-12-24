// SPDX-License-Identifier: Apache-2.0
//! The order of the members of a Body, and the picks that the order admits.

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::{
    attached, document, document_archive, faces, float, integer, link, operation, placed, property,
    vector, FLAT_FACE, SKETCH,
};
use crate::test_support::{decode_without_native, link_list_property};

const END_OFFSET: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../corpus/freecad_fcstd/fixtures/end_offset.FCStd"
));

/// A Body whose `Group` lists `members` in order and whose `Tip` is `tip`.
fn body(tip: &str, members: &[(&str, &str, &str)]) -> CadIr {
    let names = members.iter().map(|(name, _, _)| *name).collect::<Vec<_>>();
    let stored = [link_list_property("Group", &names), link("Tip", tip)].concat();
    let body = ("Body", "PartDesign::Body", stored.as_str());
    document(&[&[body], members].concat())
}

/// The members of the one Body, by object, and the member its rollback is
/// before.
fn members(ir: &CadIr) -> (Vec<&str>, Option<&str>) {
    let name = |member: &Member| match member {
        Member::Feature(feature) => ir
            .design
            .features
            .iter()
            .find(|candidate| candidate.id == *feature)
            .and_then(|candidate| candidate.native_ref.as_ref())
            .and_then(|object| object.as_str().rsplit('#').next())
            .unwrap(),
        Member::Container(_) => panic!("a Body holds features"),
    };
    ir.design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered {
                members, rollback, ..
            } => Some((
                members.iter().map(name).collect(),
                match rollback {
                    Some(Rollback::Before(member)) => Some(name(member)),
                    _ => None,
                },
            )),
            _ => None,
        })
        .unwrap()
}

/// A pad of `profile` up to the whole of `target`.
fn pad(profile: &str, target: &str) -> String {
    [
        link("Profile", profile),
        integer("Type", "Enumeration", 3),
        faces("UpToFace", target, &[""]),
    ]
    .concat()
}

fn blind(profile: &str) -> String {
    [link("Profile", profile), float("Length", "Length", 4.0)].concat()
}

fn end_picks(ir: &CadIr, name: &str) -> Value {
    let operation = operation(ir, name);
    let limit = &operation["value"]["span"]["end"];
    assert_eq!(limit["kind"], json!("to_geometry"));
    limit["value"]["target"]["picks"].clone()
}

/// The plane construction that the end of `name` states.
fn end_plane(ir: &CadIr, name: &str) -> Value {
    let operation = operation(ir, name);
    let limit = &operation["value"]["span"]["end"];
    assert_eq!(limit["kind"], json!("to_plane"), "{limit}");
    limit["value"].clone()
}

/// The target of the one pick of the one input of `plane`.
fn picked_plane(plane: &Value) -> Value {
    plane["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"].clone()
}

fn datum(name: &str) -> Value {
    json!({"kind": "datum", "value": {"feature": format!("fcstd:design:feature#{name}")}})
}

/// A placement at height 12, turned about X by the quaternion `(x, w)`.
fn turned(x: f64, w: f64) -> String {
    property(
        "Placement",
        "Placement",
        &format!(
            "<PropertyPlacement Px=\"0\" Py=\"0\" Pz=\"12\" Q0=\"{x}\" Q1=\"0\" Q2=\"0\" Q3=\"{w}\"/>"
        ),
    )
}

/// A pad up to the datum plane `Plane`, offset by 2.
fn offset_pad() -> String {
    [pad("Sketch", "Plane"), float("Offset", "Length", 2.0)].concat()
}

#[test]
fn a_pad_ends_at_a_datum_plane_listed_after_it() {
    let plane = placed("Placement", [0.0, 0.0, 12.0]);
    let ir = body(
        "Pad",
        &[
            SKETCH,
            ("Pad", "PartDesign::Pad", &pad("Sketch", "Plane")),
            ("Plane", "PartDesign::Plane", &plane),
        ],
    );
    assert_eq!(members(&ir), (vec!["Sketch", "Plane", "Pad"], None));
    let end = end_plane(&ir, "Pad");
    assert_eq!(picked_plane(&end), datum("Plane"));
    assert_eq!(
        end["inputs"][0]["role"]["relation"]["kind"],
        json!("coincident")
    );
    assert_eq!(
        end["resolved"]["origin"],
        json!({"x": 0.0, "y": 0.0, "z": 12.0})
    );
}

#[test]
fn a_pad_ends_at_a_datum_plane_listed_before_it() {
    let plane = placed("Placement", [0.0, 0.0, 12.0]);
    let ir = body(
        "Pad",
        &[
            SKETCH,
            ("Plane", "PartDesign::Plane", &plane),
            ("Pad", "PartDesign::Pad", &pad("Sketch", "Plane")),
        ],
    );
    assert_eq!(picked_plane(&end_plane(&ir, "Pad")), datum("Plane"));
}

#[test]
fn an_offset_from_a_datum_plane_is_measured_along_its_normal() {
    // The pad runs along +Z. A half turn about X faces the plane against it.
    for (placement, binding) in [
        (turned(0.0, 1.0), "parameter"),
        (turned(1.0, 0.0), "negated"),
    ] {
        let ir = body(
            "Pad",
            &[
                SKETCH,
                ("Pad", "PartDesign::Pad", &offset_pad()),
                ("Plane", "PartDesign::Plane", &placement),
            ],
        );
        let end = end_plane(&ir, "Pad");
        let input = &end["inputs"][0];
        assert_eq!(input["role"]["relation"]["kind"], json!("offset"));
        assert_eq!(
            input["value"]["value"],
            json!({"kind": binding, "value": "fcstd:design:parameter#Pad:Offset"})
        );
        assert_eq!(end["resolved"]["origin"]["z"], json!(14.0));
    }
}

/// The author script of the fixture checks each end height against the solid
/// that `FreeCAD` builds.
#[test]
fn an_offset_moves_an_end_plane_along_the_side_as_freecad_builds_it() {
    let ir = super::decode(END_OFFSET, DecodeDepth::Design);
    for (name, side, height, parameter, binding) in [
        ("Along", "end", 23.0, "Offset", "parameter"),
        ("Against", "end", 23.0, "Offset", "negated"),
        ("Shortened", "end", 17.0, "Offset", "parameter"),
        ("Downward", "end", -23.0, "Offset", "negated"),
        ("Pocket", "end", 7.0, "Offset", "negated"),
        ("ToOrigin", "end", -3.0, "Offset", "negated"),
        ("Second", "start", -23.0, "Offset2", "negated"),
    ] {
        let operation = operation(&ir, name);
        let limit = &operation["value"]["span"][side];
        assert_eq!(limit["kind"], json!("to_plane"), "{name}: {limit}");
        let plane = &limit["value"];
        let input = &plane["inputs"][0];
        assert_eq!(
            input["role"]["relation"]["kind"],
            json!("offset"),
            "{name}: {plane}"
        );
        assert_eq!(
            input["value"]["value"],
            json!({"kind": binding, "value": format!("fcstd:design:parameter#{name}:{parameter}")}),
            "{name}"
        );
        let resolved = plane["resolved"]["origin"]["z"].as_f64().unwrap();
        assert!((resolved - height).abs() < 1e-9, "{name}: {resolved}");
    }
    // The plane rises by 1 mm for each 1 mm along Y, and the pad is 10 mm deep.
    let tilted = end_plane(&ir, "Tilted");
    let origin = &tilted["resolved"]["origin"];
    let [y, z] = ["y", "z"].map(|axis| origin[axis].as_f64().unwrap());
    assert!((z + 10.0 - y - 33.0).abs() < 1e-9, "{origin}");
}

#[test]
fn an_offset_from_a_tilted_datum_plane_is_its_share_along_the_normal() {
    // An eighth of a turn about X.
    let plane = turned(0.382_683_432_365_089_8, 0.923_879_532_511_286_7);
    let pad = offset_pad();
    let objects = [
        SKETCH,
        ("Pad", "PartDesign::Pad", pad.as_str()),
        ("Plane", "PartDesign::Plane", plane.as_str()),
    ];
    let ir = document(&objects);
    let end = end_plane(&ir, "Pad");
    let input = &end["inputs"][0];
    assert_eq!(input["role"]["relation"]["kind"], json!("offset"));
    assert_eq!(input["value"]["value"]["kind"], json!("literal"));
    let along = input["value"]["value"]["value"].as_f64().unwrap();
    assert!((along - 2.0_f64.sqrt()).abs() < 1e-9, "{along}");
    let origin = &end["resolved"]["origin"];
    let [y, z] = ["y", "z"].map(|axis| origin[axis].as_f64().unwrap());
    assert!(
        (y + 1.0).abs() < 1e-9 && (z - 13.0).abs() < 1e-9,
        "{origin}"
    );
    let decoded = decode_without_native(&document_archive(&objects, &[]));
    assert!(decoded.report().losses.iter().any(|loss| loss
        .message
        .contains("drives the offset from a tilted plane")));
}

#[test]
fn an_offset_from_a_plane_that_holds_the_direction_is_not_stated() {
    // A quarter of a turn about X.
    let plane = turned(
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    );
    let pad = offset_pad();
    let objects = [
        SKETCH,
        ("Pad", "PartDesign::Pad", pad.as_str()),
        ("Plane", "PartDesign::Plane", plane.as_str()),
    ];
    let end = end_plane(&document(&objects), "Pad");
    assert_eq!(
        end["inputs"][0]["role"]["relation"]["kind"],
        json!("coincident")
    );
    let decoded = decode_without_native(&document_archive(&objects, &[]));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("termination offset")));
}

#[test]
fn a_revolution_ends_at_a_datum_plane() {
    let turned_to = [
        link("Profile", "Sketch"),
        vector("Base", [0.0; 3]),
        vector("Axis", [0.0, 1.0, 0.0]),
        integer("Type", "Enumeration", 3),
        float("Angle", "Angle", 90.0),
        faces("UpToFace", "Plane", &[""]),
    ]
    .concat();
    let ir = body(
        "Turned",
        &[
            SKETCH,
            ("Turned", "PartDesign::Revolution", &turned_to),
            (
                "Plane",
                "PartDesign::Plane",
                &placed("Placement", [0.0, 0.0, 12.0]),
            ),
        ],
    );
    assert_eq!(picked_plane(&end_plane(&ir, "Turned")), datum("Plane"));
}

#[test]
fn a_datum_plane_built_from_the_pad_is_no_end_of_it() {
    let plane = [
        integer("MapMode", "Enumeration", FLAT_FACE),
        faces("Support", "Pad", &["Face1"]),
        placed("Placement", [0.0, 0.0, 12.0]),
    ]
    .concat();
    let ir = body(
        "Pad",
        &[
            SKETCH,
            ("Pad", "PartDesign::Pad", &pad("Sketch", "Plane")),
            ("Plane", "PartDesign::Plane", &plane),
        ],
    );
    assert_eq!(
        members(&ir),
        (vec!["Sketch", "Pad", "Plane"], Some("Plane"))
    );
    assert_eq!(end_picks(&ir, "Pad")["kind"], json!("unread"));
}

#[test]
fn a_datum_plane_built_from_a_later_solid_stays_after_it() {
    let plane = [
        integer("MapMode", "Enumeration", FLAT_FACE),
        faces("Support", "Second", &["Face1"]),
        placed("Placement", [0.0, 0.0, 12.0]),
    ]
    .concat();
    let ir = body(
        "Second",
        &[
            SKETCH,
            ("First", "PartDesign::Pad", &pad("Sketch", "Plane")),
            ("Second", "PartDesign::Pad", &blind("Sketch")),
            ("Plane", "PartDesign::Plane", &plane),
        ],
    );
    assert_eq!(
        members(&ir),
        (vec!["Sketch", "First", "Second", "Plane"], Some("Plane"))
    );
    assert_eq!(end_picks(&ir, "First")["kind"], json!("unread"));
}

#[test]
fn a_datum_plane_moves_with_the_plane_it_lies_on() {
    let above = attached(FLAT_FACE, "Below", [0.0, 0.0, 3.0], [0.0, 0.0, 4.0]);
    let below = placed("Placement", [0.0, 0.0, 1.0]);
    let ir = body(
        "Pad",
        &[
            SKETCH,
            ("Pad", "PartDesign::Pad", &pad("Sketch", "Above")),
            ("Above", "PartDesign::Plane", &above),
            ("Unused", "PartDesign::Plane", &below),
            ("Below", "PartDesign::Plane", &below),
        ],
    );
    assert_eq!(
        members(&ir),
        (
            vec!["Sketch", "Below", "Above", "Pad", "Unused"],
            Some("Unused")
        )
    );
    assert_eq!(picked_plane(&end_plane(&ir, "Pad")), datum("Above"));
}

#[test]
fn a_revolution_turns_about_a_datum_line_listed_after_it() {
    let turned = [
        link("Profile", "Sketch"),
        vector("Base", [0.0; 3]),
        vector("Axis", [0.0, 1.0, 0.0]),
        integer("Type", "Enumeration", 0),
        float("Angle", "Angle", 90.0),
        faces("ReferenceAxis", "Line", &[""]),
    ]
    .concat();
    let ir = body(
        "Turned",
        &[
            SKETCH,
            ("Turned", "PartDesign::Revolution", &turned),
            ("Line", "PartDesign::Line", &placed("Placement", [0.0; 3])),
        ],
    );
    assert_eq!(members(&ir), (vec!["Sketch", "Line", "Turned"], None));
    let axis = operation(&ir, "Turned")["value"]["axis"].clone();
    assert_eq!(
        axis["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"]["kind"],
        json!("datum")
    );
}

#[test]
fn a_pad_extrudes_a_sketch_listed_after_it() {
    let ir = body(
        "Pad",
        &[("Pad", "PartDesign::Pad", &blind("Sketch")), SKETCH],
    );
    assert_eq!(members(&ir), (vec!["Sketch", "Pad"], None));
    assert_eq!(
        operation(&ir, "Pad")["value"]["profile"]["picks"]["value"][0]["target"]["kind"],
        json!("sketch")
    );
}

#[test]
fn a_sketch_lies_on_a_datum_plane_listed_after_it() {
    let sketch = attached(FLAT_FACE, "Plane", [0.0; 3], [0.0, 0.0, 2.0]);
    let ir = body(
        "Pad",
        &[
            ("Sketch", "Sketcher::SketchObject", &sketch),
            ("Pad", "PartDesign::Pad", &blind("Sketch")),
            (
                "Plane",
                "PartDesign::Plane",
                &placed("Placement", [0.0, 0.0, 2.0]),
            ),
        ],
    );
    assert_eq!(members(&ir), (vec!["Plane", "Sketch", "Pad"], None));
    let sketch = cadmpeg_core::serde_erase::json::to_value(&ir.design.sketches[0].plane).unwrap();
    assert_eq!(
        sketch["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"]["kind"],
        json!("datum")
    );
}
