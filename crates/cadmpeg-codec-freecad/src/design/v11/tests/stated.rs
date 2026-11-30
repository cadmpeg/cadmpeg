// SPDX-License-Identifier: Apache-2.0
//! Operations stated from the operands their properties store.

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::document::CadIr;
use serde_json::{json, Value};

use super::decode;
use crate::test_support::test_archive::archive;

/// A document of objects `(name, type, properties)`, decoded.
fn document(objects: &[(&str, &str, &str)]) -> CadIr {
    let declared = objects
        .iter()
        .map(|(name, kind, _)| format!("<Object type=\"{kind}\" name=\"{name}\"/>"))
        .collect::<Vec<_>>()
        .concat();
    let stored = objects
        .iter()
        .map(|(name, _, properties)| {
            let count = properties.matches("<Property ").count();
            format!(
                "<Object name=\"{name}\"><Properties Count=\"{count}\">{properties}</Properties></Object>"
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let count = objects.len();
    decode(
        &archive(&format!(
            "<Document SchemaVersion=\"4\" FileVersion=\"1\"><Objects Count=\"{count}\">{declared}</Objects><ObjectData Count=\"{count}\">{stored}</ObjectData></Document>"
        )),
        DecodeDepth::Design,
    )
}

fn feature<'a>(ir: &'a CadIr, name: &str) -> &'a Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

/// The operation of feature `name` as its CADIR form.
fn operation(ir: &CadIr, name: &str) -> Value {
    json::to_value(&feature(ir, name).definition.operation).unwrap()
}

const SKETCH: (&str, &str, &str) = ("Sketch", "Sketcher::SketchObject", "");

fn property(name: &str, kind: &str, body: &str) -> String {
    format!("<Property name=\"{name}\" type=\"App::Property{kind}\">{body}</Property>")
}

fn float(name: &str, kind: &str, value: f64) -> String {
    property(name, kind, &format!("<Float value=\"{value}\"/>"))
}

fn integer(name: &str, kind: &str, value: i64) -> String {
    property(name, kind, &format!("<Integer value=\"{value}\"/>"))
}

fn boolean(name: &str, value: bool) -> String {
    property(name, "Bool", &format!("<Bool value=\"{value}\"/>"))
}

fn vector(name: &str, [x, y, z]: [f64; 3]) -> String {
    property(
        name,
        "Vector",
        &format!("<PropertyVector valueX=\"{x}\" valueY=\"{y}\" valueZ=\"{z}\"/>"),
    )
}

fn link(name: &str, object: &str) -> String {
    property(name, "Link", &format!("<Link value=\"{object}\"/>"))
}

fn helix(mode: i64, height: f64, rest: &str) -> String {
    [
        link("Profile", "Sketch"),
        vector("Base", [1.0, 2.0, 3.0]),
        vector("Axis", [0.0, 0.0, 1.0]),
        integer("Mode", "Enumeration", mode),
        float("Pitch", "Length", 4.0),
        float("Height", "Length", height),
        float("Turns", "FloatConstraint", 2.5),
        float("Growth", "Distance", 2.0),
        float("Angle", "Angle", 0.0),
        rest.to_owned(),
    ]
    .concat()
}

#[test]
fn a_helix_states_the_values_its_mode_drives() {
    let law = |mode, height| {
        let ir = document(&[
            SKETCH,
            (
                "Spring",
                "PartDesign::AdditiveHelix",
                &helix(mode, height, ""),
            ),
        ]);
        assert_eq!(feature(&ir, "Spring").unstated, None);
        operation(&ir, "Spring")["value"]["helix"]["shape"].clone()
    };
    let names = |value: &Value| {
        let law = &value["value"]["law"];
        let stated = law["value"].as_object().or(law.as_object()).unwrap();
        stated
            .keys()
            .filter(|key| *key != "kind")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&law(0, 10.0)), ["height", "pitch"]);
    assert_eq!(names(&law(1, 10.0)), ["pitch", "turns"]);
    assert_eq!(names(&law(2, 10.0)), ["height", "turns"]);
    let growth = law(3, 10.0);
    assert_eq!(names(&growth), ["height", "turns"]);
    assert_eq!(growth["value"]["taper"]["kind"], json!("growth"));
    let flat = law(3, 0.0);
    assert_eq!(flat["kind"], json!("spiral"));
    assert_eq!(names(&flat), ["pitch", "turns"]);
}

#[test]
fn a_reversed_helix_advances_against_its_axis_and_keeps_its_hand() {
    let rest = boolean("Reversed", true) + &boolean("LeftHanded", true);
    let ir = document(&[
        SKETCH,
        (
            "Spring",
            "PartDesign::AdditiveHelix",
            &helix(0, 10.0, &rest),
        ),
    ]);
    let helix = &operation(&ir, "Spring")["value"]["helix"];
    assert_eq!(
        helix["placement"]["resolved"]["z_axis"],
        json!({"x": 0.0, "y": 0.0, "z": -1.0})
    );
    assert_eq!(helix["placement"]["after"][0]["kind"], json!("flip"));
    assert_eq!(helix["hand"]["value"], json!("left"));
    assert!(helix.get("start").is_none());
}

#[test]
fn an_outside_cut_helix_intersects_the_body() {
    let ir = document(&[
        SKETCH,
        (
            "Cut",
            "PartDesign::SubtractiveHelix",
            &helix(0, 10.0, &boolean("Outside", true)),
        ),
    ]);
    assert_eq!(
        operation(&ir, "Cut")["value"]["output"]["boolean"]["op"],
        json!({"kind": "intersect"})
    );
}

#[test]
fn a_helix_law_value_that_is_no_length_marks_the_feature() {
    let ir = document(&[
        SKETCH,
        ("Spring", "PartDesign::AdditiveHelix", &helix(0, 0.0, "")),
    ]);
    assert!(feature(&ir, "Spring").unstated.is_some());
    assert_eq!(operation(&ir, "Spring")["kind"], json!("helical_sweep"));
}

fn pipe(transformation: i64) -> String {
    [
        link("Profile", "Sketch"),
        property(
            "Sections",
            "XLinkSubList",
            "<XLinkSubList count=\"1\"><XLink name=\"Other\" sub=\"\"/></XLinkSubList>",
        ),
        link("Spine", "Path"),
        integer("Transformation", "Enumeration", transformation),
    ]
    .concat()
}

#[test]
fn a_pipe_uses_its_sections_only_where_its_transformation_does() {
    let pipe = |transformation| {
        document(&[
            SKETCH,
            ("Other", "Sketcher::SketchObject", ""),
            ("Path", "Sketcher::SketchObject", ""),
            ("Pipe", "PartDesign::AdditivePipe", &pipe(transformation)),
        ])
    };
    let constant = pipe(0);
    assert_eq!(operation(&constant, "Pipe")["kind"], json!("sweep"));
    assert!(operation(&constant, "Pipe")["value"]["source_settings"]
        .get("fcstd:Sections")
        .is_some());
    assert_eq!(feature(&constant, "Pipe").unstated, None);
    let multisection = pipe(1);
    let loft = operation(&multisection, "Pipe");
    assert_eq!(loft["kind"], json!("loft"));
    assert_eq!(loft["value"]["sections"].as_array().unwrap().len(), 2);
    assert_eq!(loft["value"]["spine"]["kind"], json!("path"));
    let linear = pipe(2);
    assert_eq!(operation(&linear, "Pipe")["kind"], json!("sweep"));
    assert!(feature(&linear, "Pipe").unstated.is_some());
}
