// SPDX-License-Identifier: Apache-2.0
//! The order of the members of a Body, and the picks that the order admits.

use cadmpeg_core::json;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::{
    attached, document, faces, float, integer, link, linked_list, operation, placed, vector,
    FLAT_FACE, SKETCH,
};

/// A Body whose `Group` lists `members` in order and whose `Tip` is `tip`.
fn body(tip: &str, members: &[(&str, &str, &str)]) -> CadIr {
    let names = members.iter().map(|(name, _, _)| *name).collect::<Vec<_>>();
    let stored = [linked_list("Group", &names), link("Tip", tip)].concat();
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
    let picks = end_picks(&ir, "Pad");
    assert_eq!(picks["kind"], json!("named"));
    assert_eq!(
        picks["value"][0]["target"],
        json!({"kind": "datum", "value": {"feature": "fcstd:design:feature#Plane"}})
    );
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
    assert_eq!(end_picks(&ir, "Pad")["kind"], json!("named"));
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
