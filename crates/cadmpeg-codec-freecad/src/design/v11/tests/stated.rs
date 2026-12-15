// SPDX-License-Identifier: Apache-2.0
//! Operations stated from the operands their properties store.

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::decode;
use crate::test_support::test_archive::{archive_entries, rewrite_entry, CORE_OPERATIONS};

/// A document of objects `(name, type, properties)`, decoded.
fn document(objects: &[(&str, &str, &str)]) -> CadIr {
    document_with(objects, &[])
}

/// A document with side entries.
fn document_with(objects: &[(&str, &str, &str)], lists: &[(&str, &[u8])]) -> CadIr {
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
    let document = format!(
        "<Document SchemaVersion=\"4\" FileVersion=\"1\"><Objects Count=\"{count}\">{declared}</Objects><ObjectData Count=\"{count}\">{stored}</ObjectData></Document>"
    );
    let entries = [&[("Document.xml", document.as_bytes())], lists].concat();
    decode(&archive_entries(&entries), DecodeDepth::Design)
}

/// The entry of a list of `count` members.
fn list_entry(count: u32, values: &[f64]) -> Vec<u8> {
    let mut bytes = count.to_le_bytes().to_vec();
    bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    bytes
}

fn feature<'a>(ir: &'a CadIr, name: &str) -> &'a Feature {
    ir.design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, name))
        .unwrap()
}

/// The operation of feature `name` as its CADIR form.
fn operation(ir: &CadIr, name: &str) -> Value {
    serde_erase::json::to_value(&feature(ir, name).definition.operation).unwrap()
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
    let sweep = operation(&linear, "Pipe");
    assert_eq!(sweep["kind"], json!("sweep"));
    assert_eq!(
        sweep["value"]["source_settings"]["fcstd:Transformation"]["value"]["value"],
        json!(2)
    );
    assert_eq!(feature(&linear, "Pipe").unstated, None);
}

#[test]
fn a_pipe_of_sections_is_whole_with_its_corner_mode_as_an_option() {
    let stored = pipe(1) + &integer("Transition", "Enumeration", 1);
    let ir = document(&[
        SKETCH,
        ("Other", "Sketcher::SketchObject", ""),
        ("Path", "Sketcher::SketchObject", ""),
        ("Pipe", "PartDesign::AdditivePipe", &stored),
    ]);
    assert_eq!(
        operation(&ir, "Pipe")["value"]["native_options"]["fcstd:Transition"]["value"]["value"],
        json!(1)
    );
    assert_eq!(feature(&ir, "Pipe").unstated, None);
}

#[test]
fn a_section_of_a_part_of_an_object_is_not_the_whole_object() {
    let section = |sub: &str| {
        let sections = property(
            "Sections",
            "XLinkSubList",
            &format!(
                "<XLinkSubList count=\"1\"><XLink name=\"Other\" sub=\"{sub}\"/></XLinkSubList>"
            ),
        );
        let ir = document(&[
            SKETCH,
            ("Other", "Sketcher::SketchObject", ""),
            (
                "Loft",
                "PartDesign::AdditiveLoft",
                &[link("Profile", "Sketch"), sections].concat(),
            ),
        ]);
        operation(&ir, "Loft")["value"]["sections"][1].to_string()
    };
    assert!(section("").contains("\"sketch\""));
    for part in ["Vertex1", "Edge1"] {
        let stated = section(part);
        assert!(stated.contains("\"named\""), "{part}: {stated}");
        assert!(stated.contains("\"native\""), "{part}: {stated}");
        assert!(stated.contains(part), "{part}: {stated}");
        assert!(!stated.contains("\"sketch\""), "{part}: {stated}");
    }
}

fn faces(name: &str, object: &str, subelements: &[&str]) -> String {
    let count = subelements.len();
    let subelements = subelements
        .iter()
        .map(|sub| format!("<Sub value=\"{sub}\"/>"))
        .collect::<Vec<_>>()
        .concat();
    property(
        name,
        "LinkSub",
        &format!("<LinkSub value=\"{object}\" count=\"{count}\">{subelements}</LinkSub>"),
    )
}

fn thickness(kind: &str, value: f64, rest: &str) -> Value {
    let ir = document(&[
        ("Box", "Part::Box", ""),
        (
            "Wall",
            kind,
            &[
                float("Value", "Quantity", value),
                integer("Mode", "Enumeration", 2),
                integer("Join", "Enumeration", 1),
                boolean("Intersection", true),
                rest.to_owned(),
            ]
            .concat(),
        ),
    ]);
    let shell = operation(&ir, "Wall");
    assert_eq!(shell["kind"], json!("shell"));
    shell["value"].clone()
}

#[test]
fn a_thickness_states_its_shell() {
    let shell = thickness(
        "PartDesign::Thickness",
        1.5,
        &[
            faces("Base", "Box", &["Face2", "Face5"]),
            boolean("Reversed", true),
        ]
        .concat(),
    );
    let picks = shell["removed"]["picks"]["value"].as_array().unwrap();
    let names = picks
        .iter()
        .map(|pick| pick["native"]["value"]["value"].clone())
        .collect::<Vec<_>>();
    assert_eq!(names, [json!("Face2"), json!("Face5")]);
    assert_eq!(shell["thickness"]["kind"], json!("one_side"));
    assert_eq!(shell["thickness"]["value"]["side"]["kind"], json!("inside"));
    assert_eq!(shell["join"]["kind"], json!("sharp"));
    assert_eq!(shell["face_meeting"], json!("all"));
    assert_eq!(
        shell["source_settings"]["fcstd:Mode"]["value"]["value"],
        json!(2)
    );
    assert_eq!(shell.get("bodies"), None);
}

#[test]
fn a_thickness_grows_to_the_side_its_sign_and_reversal_state() {
    let side = |kind, value, reversed| {
        let faces = faces(
            if kind == "Part::Thickness" {
                "Faces"
            } else {
                "Base"
            },
            "Box",
            &["Face2"],
        );
        let shell = thickness(
            kind,
            value,
            &[faces, boolean("Reversed", reversed)].concat(),
        );
        shell["thickness"]["value"]["side"]["kind"].clone()
    };
    assert_eq!(side("Part::Thickness", 1.0, false), json!("outside"));
    assert_eq!(side("Part::Thickness", -1.0, false), json!("inside"));
    assert_eq!(side("PartDesign::Thickness", 1.0, false), json!("outside"));
    assert_eq!(side("PartDesign::Thickness", 1.0, true), json!("inside"));
    assert_eq!(side("PartDesign::Thickness", -1.0, true), json!("outside"));
}

#[test]
fn a_thickness_of_no_face_leaves_the_opened_faces_unread() {
    let shell = thickness("Part::Thickness", 1.0, &faces("Faces", "Box", &[]));
    assert_eq!(shell["removed"]["picks"]["kind"], json!("unread"));
    assert_eq!(
        shell["bodies"]["picks"]["value"][0]["target"]["kind"],
        json!("feature_result")
    );
}

#[test]
fn a_hole_of_a_cut_no_wider_than_its_bore_stays_native() {
    let hole = |diameter| {
        let ir = document(&[
            SKETCH,
            (
                "Hole",
                "PartDesign::Hole",
                &[
                    link("Profile", "Sketch"),
                    float("Diameter", "Length", 6.0),
                    float("Depth", "Length", 10.0),
                    integer("DrillPoint", "Enumeration", 0),
                    integer("HoleCutType", "Enumeration", 1),
                    float("HoleCutDiameter", "Length", diameter),
                    float("HoleCutDepth", "Length", 2.0),
                ]
                .concat(),
            ),
        ]);
        operation(&ir, "Hole")["kind"].clone()
    };
    assert_eq!(hole(9.0), json!("hole"));
    assert_eq!(hole(6.0), json!("native"));
}

fn linked_list(name: &str, objects: &[&str]) -> String {
    let links = objects
        .iter()
        .map(|object| format!("<Link value=\"{object}\"/>"))
        .collect::<Vec<_>>()
        .concat();
    property(
        name,
        "LinkList",
        &format!("<LinkList count=\"{}\">{links}</LinkList>", objects.len()),
    )
}

fn placed(name: &str, [x, y, z]: [f64; 3]) -> String {
    property(
        name,
        "Placement",
        &format!(
            "<PropertyPlacement Px=\"{x}\" Py=\"{y}\" Pz=\"{z}\" Q0=\"0\" Q1=\"0\" Q2=\"0\" Q3=\"1\"/>"
        ),
    )
}

/// An object placed by the attachment mode `mode` on `support`.
fn attached(mode: i64, support: &str, offset: [f64; 3], place: [f64; 3]) -> String {
    [
        integer("MapMode", "Enumeration", mode),
        property(
            "Support",
            "LinkSubList",
            &format!("<LinkSubList count=\"1\"><Link obj=\"{support}\" sub=\"\"/></LinkSubList>"),
        ),
        placed("AttachmentOffset", offset),
        placed("Placement", place),
    ]
    .concat()
}

/// The one object of class `kind` beside a box it may link, as a feature.
fn alone(kind: &str, properties: &str) -> Value {
    let ir = document(&[
        ("Box", "Part::Box", &box_sizes()),
        ("Object", kind, properties),
    ]);
    operation(&ir, "Object")
}

fn box_sizes() -> String {
    ["Length", "Width", "Height"]
        .map(|name| float(name, "Length", 10.0))
        .concat()
}

const FLAT_FACE: i64 = 5;
const TRANSLATE: i64 = 1;

#[test]
fn a_datum_plane_is_offset_from_the_plane_it_lies_on() {
    let ir = document(&[
        (
            "Below",
            "PartDesign::Plane",
            &placed("Placement", [0.0, 0.0, 1.0]),
        ),
        (
            "Above",
            "PartDesign::Plane",
            &attached(FLAT_FACE, "Below", [0.0, 0.0, 3.0], [0.0, 0.0, 4.0]),
        ),
        (
            "Moved",
            "PartDesign::Plane",
            &attached(FLAT_FACE, "Below", [2.0, 0.0, 3.0], [2.0, 0.0, 4.0]),
        ),
    ]);
    let plane = |name: &str| operation(&ir, name)["value"]["element"]["value"].clone();
    assert_eq!(
        operation(&ir, "Above")["value"]["element"]["kind"],
        json!("plane")
    );
    let above = plane("Above");
    let input = &above["inputs"][0];
    assert_eq!(input["role"]["relation"]["kind"], json!("offset"));
    assert_eq!(input["value"]["value"]["value"], json!(3.0));
    assert_eq!(
        input["reference"]["value"]["picks"]["value"][0]["target"]["kind"],
        json!("datum")
    );
    assert_eq!(above["after"], json!([]));
    assert_eq!(
        above["resolved"]["origin"],
        json!({"x": 0.0, "y": 0.0, "z": 4.0})
    );
    let moved = plane("Moved");
    assert_eq!(
        moved["inputs"][0]["role"]["relation"]["kind"],
        json!("coincident")
    );
    assert_eq!(moved["after"].as_array().unwrap().len(), 2);
}

#[test]
fn a_datum_line_and_point_take_no_role_from_their_attachment() {
    for (kind, element) in [
        ("PartDesign::Line", "axis"),
        ("PartDesign::Point", "points"),
    ] {
        let ir = document(&[
            ("Below", "PartDesign::Plane", &placed("Placement", [0.0; 3])),
            (
                "Datum",
                kind,
                &attached(FLAT_FACE, "Below", [0.0; 3], [1.0, 2.0, 0.0]),
            ),
        ]);
        let datum = operation(&ir, "Datum")["value"]["element"].clone();
        assert_eq!(datum["kind"], json!(element));
        let built = datum["value"].get(0).unwrap_or(&datum["value"]).clone();
        assert_eq!(built["inputs"][0].get("role"), None);
        assert_eq!(built["mode"]["method"]["value"], json!("FlatFace"));
    }
}

#[test]
fn an_attached_primitive_states_what_places_it() {
    let sizes = box_sizes();
    let ir = document(&[
        ("Datum", "PartDesign::Plane", &placed("Placement", [0.0; 3])),
        (
            "Attached",
            "Part::Box",
            &[
                sizes.clone(),
                attached(TRANSLATE, "Datum", [0.0; 3], [5.0, 0.0, 0.0]),
            ]
            .concat(),
        ),
        (
            "Free",
            "Part::Box",
            &[sizes, attached(0, "Datum", [0.0; 3], [5.0, 0.0, 0.0])].concat(),
        ),
    ]);
    let placement = |name: &str| operation(&ir, name)["value"]["placement"].clone();
    let attached = placement("Attached");
    assert_eq!(attached["mode"]["method"]["value"], json!("Translate"));
    assert_eq!(
        attached["inputs"][0]["reference"]["value"]["picks"]["value"][0]["target"]["kind"],
        json!("datum")
    );
    assert_eq!(attached["resolved"]["origin"]["x"], json!(5.0));
    let free = placement("Free");
    assert_eq!(free["inputs"], json!([]));
    assert_eq!(free.get("mode"), None);
}

#[test]
fn a_part_line_joins_its_two_stored_points() {
    let stored = [
        placed("Placement", [0.0, 0.0, 10.0]),
        ["X1", "Y1", "Z1", "X2", "Y2", "Z2"]
            .iter()
            .zip([0.0, 0.0, 0.0, 3.0, 4.0, 0.0])
            .map(|(name, value)| float(name, "Distance", value))
            .collect(),
    ]
    .concat();
    let line = alone("Part::Line", &stored);
    let built = &line["value"]["definition"]["value"];
    assert_eq!(line["value"]["definition"]["kind"], json!("constructed"));
    assert_eq!(built["inputs"].as_array().unwrap().len(), 2);
    assert_eq!(
        built["inputs"][1]["role"]["relation"]["kind"],
        json!("limit")
    );
    assert_eq!(
        built["resolved"]["end"],
        json!({"x": 3.0, "y": 4.0, "z": 10.0})
    );
}

#[test]
fn a_part_circle_is_an_arc_between_its_stored_angles() {
    let circle = |end: f64| {
        let stored = [
            float("Radius", "Length", 2.0),
            float("Angle1", "Angle", 0.0),
            float("Angle2", "Angle", end),
        ]
        .concat();
        alone("Part::Circle", &stored)["value"]["definition"]["value"].clone()
    };
    let whole = circle(360.0);
    assert_eq!(whole["resolved"]["kind"], json!("circle"));
    let limits = |built: &Value| {
        built["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|input| input["role"]["relation"]["kind"] == json!("limit"))
            .map(|input| input["value"]["value"]["value"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        limits(&whole),
        [json!(0.0), json!("fcstd:design:parameter#Object:Angle2")]
    );
    let arc = circle(90.0);
    assert_eq!(arc["resolved"]["kind"], json!("arc"));
    assert_eq!(
        arc["resolved"]["start"],
        json!({"x": 2.0, "y": 0.0, "z": 0.0})
    );
}

#[test]
fn a_part_vertex_and_a_regular_polygon_state_their_values() {
    let vertex = [("X", 1.0), ("Y", 2.0), ("Z", 3.0)]
        .map(|(name, value)| float(name, "Distance", value))
        .concat();
    let point = alone("Part::Vertex", &vertex)["value"]["definition"].clone();
    assert_eq!(point["kind"], json!("point"));
    assert_eq!(
        point["value"]["resolved"],
        json!({"x": 1.0, "y": 2.0, "z": 3.0})
    );
    let stored = [
        integer("Polygon", "IntegerConstraint", 6),
        float("Circumradius", "Length", 4.0),
    ]
    .concat();
    let polygon = alone("Part::RegularPolygon", &stored)["value"]["definition"]["value"].clone();
    assert_eq!(polygon["sides"]["value"], json!(6));
    assert_eq!(polygon["circumradius"]["value"], json!(4.0));
}

#[test]
fn an_ellipse_and_a_polyline_have_their_operands_as_options() {
    let stored = [
        float("MajorRadius", "Length", 4.0),
        float("MinorRadius", "Length", 2.0),
        float("Angle1", "Angle", 0.0),
        float("Angle2", "Angle", 90.0),
    ]
    .concat();
    let ellipse = alone("Part::Ellipse", &stored);
    assert_eq!(ellipse["kind"], json!("unresolved"));
    assert_eq!(ellipse["value"]["family"], json!("curve"));
    let options = ellipse["value"]["native_options"].as_object().unwrap();
    assert_eq!(
        options.keys().collect::<Vec<_>>(),
        [
            "fcstd:Angle1",
            "fcstd:Angle2",
            "fcstd:MajorRadius",
            "fcstd:MinorRadius"
        ]
    );
    assert_eq!(options["fcstd:MinorRadius"]["kind"], json!("length"));
    let stored = [
        property("Nodes", "VectorList", "<VectorList file=\"Nodes\"/>"),
        boolean("Close", false),
    ]
    .concat();
    let nodes = list_entry(2, &[0.0, 0.0, 0.0, 1.0, 2.0, 0.0]);
    let ir = document_with(
        &[("Polyline", "Part::Polygon", &stored)],
        &[("Nodes", &nodes)],
    );
    let polyline = operation(&ir, "Polyline");
    assert_eq!(polyline["kind"], json!("unresolved"));
    let points = &polyline["value"]["native_options"]["fcstd:Nodes"]["value"];
    assert_eq!(points.as_array().unwrap().len(), 2);
    assert_eq!(points[1]["value"], json!({"x": 1.0, "y": 2.0, "z": 0.0}));
}

#[test]
fn a_part_helix_states_its_hand_and_its_cone() {
    let stored = [
        float("Radius", "Length", 5.0),
        float("Pitch", "Length", 2.0),
        float("Height", "Length", 8.0),
        float("Angle", "Angle", 10.0),
        integer("LocalCoord", "Enumeration", 1),
    ]
    .concat();
    let helix = alone("Part::Helix", &stored)["value"]["definition"]["value"].clone();
    assert_eq!(helix["hand"]["value"], json!("left"));
    assert_eq!(helix["shape"]["value"]["taper"]["kind"], json!("angle"));
    assert_eq!(
        helix["shape"]["value"]["law"]["value"]["pitch"]["value"],
        json!(2.0)
    );
}

#[test]
fn a_spiral_of_no_growth_leaves_its_pitch_unstated() {
    let spiral = |growth| {
        let ir = document(&[(
            "Spiral",
            "Part::Spiral",
            &[
                float("Radius", "Length", 5.0),
                float("Growth", "Length", growth),
                float("Rotations", "QuantityConstraint", 2.0),
            ]
            .concat(),
        )]);
        assert_eq!(operation(&ir, "Spiral")["kind"], json!("curve"));
        feature(&ir, "Spiral").unstated.is_some()
    };
    assert!(!spiral(1.0));
    assert!(spiral(0.0));
}

#[test]
fn a_scale_states_its_factors_and_a_reflection_has_none() {
    let scale = |factors: &str| {
        alone(
            "Part::Scale",
            &[link("Base", "Box"), factors.to_owned()].concat(),
        )
    };
    let uniform = scale(&float("UniformScale", "Float", 2.0));
    let step = &uniform["value"]["transformation"]["steps"][0];
    assert_eq!(uniform["kind"], json!("transform_bodies"));
    assert_eq!(step["value"]["factors"]["kind"], json!("uniform"));
    let axes = |x: f64| {
        [
            boolean("Uniform", false),
            float("XScale", "Float", x),
            float("YScale", "Float", 1.0),
            float("ZScale", "Float", 1.0),
        ]
        .concat()
    };
    assert_eq!(scale(&axes(2.0))["kind"], json!("transform_bodies"));
    let reflection = scale(&axes(-1.0));
    assert_eq!(reflection["kind"], json!("unresolved"));
    let options = &reflection["value"]["native_options"];
    assert_eq!(options["fcstd:XScale"]["value"]["value"], json!(-1.0));
    assert_eq!(
        options["fcstd:Base"]["value"]["picks"]["value"][0]["target"]["kind"],
        json!("feature_result")
    );
}

#[test]
fn a_mirroring_repeats_its_source_across_its_plane() {
    let stored = [
        link("Source", "Box"),
        vector("Base", [0.0, 0.0, 5.0]),
        vector("Normal", [0.0, 0.0, 2.0]),
    ]
    .concat();
    let mirror = alone("Part::Mirroring", &stored);
    assert_eq!(mirror["value"]["seeds"]["kind"], json!("bodies"));
    let plane = &mirror["value"]["layout"]["value"]["plane"]["resolved"];
    assert_eq!(plane["origin"], json!({"x": 0.0, "y": 0.0, "z": 5.0}));
    assert_eq!(plane["normal"], json!({"x": 0.0, "y": 0.0, "z": 1.0}));
}

#[test]
fn an_offset_copies_faces_and_a_planar_one_has_no_typed_offset() {
    let stored = [
        link("Source", "Box"),
        float("Value", "Float", -2.0),
        integer("Mode", "Enumeration", 0),
        integer("Join", "Enumeration", 0),
        boolean("Fill", true),
    ]
    .concat();
    let offset = alone("Part::Offset", &stored);
    assert_eq!(offset["kind"], json!("offset"));
    assert_eq!(
        offset["value"]["sets"][0]["distance"]["value"],
        json!("fcstd:design:parameter#Object:Value")
    );
    assert_eq!(
        offset["value"]["native_options"]["fcstd:Fill"]["value"]["value"],
        json!(true)
    );
    let planar = alone("Part::Offset2D", &stored);
    assert_eq!(planar["kind"], json!("unresolved"));
    let options = planar["value"]["native_options"].as_object().unwrap();
    assert_eq!(
        options.keys().collect::<Vec<_>>(),
        [
            "fcstd:Fill",
            "fcstd:Join",
            "fcstd:Mode",
            "fcstd:Source",
            "fcstd:Value"
        ]
    );
}

#[test]
fn a_ruled_surface_flips_its_second_curve_where_it_is_stored() {
    let flip = |orientation| {
        let stored = [
            faces("Curve1", "Box", &["Edge1"]),
            faces("Curve2", "Box", &["Edge3"]),
            integer("Orientation", "Enumeration", orientation),
        ]
        .concat();
        let ruled = alone("Part::RuledSurface", &stored);
        assert_eq!(ruled["kind"], json!("loft"));
        ruled["value"]["sections"][1].get("flip").cloned()
    };
    assert_eq!(flip(0), None);
    assert_eq!(flip(1).unwrap()["value"], json!(false));
    assert_eq!(flip(2).unwrap()["value"], json!(true));
}

#[test]
fn a_section_and_a_face_state_the_shapes_they_read() {
    let section = alone(
        "Part::Section",
        &[link("Base", "Box"), link("Tool", "Box")].concat(),
    );
    let definition = &section["value"]["definition"];
    assert_eq!(definition["kind"], json!("intersection"));
    for side in ["first", "second"] {
        assert_eq!(
            definition["value"][side]["picks"]["value"][0]["target"]["kind"],
            json!("feature_result")
        );
    }
    let face = alone(
        "Part::Face",
        &[
            linked_list("Sources", &["Box"]),
            property(
                "FaceMakerClass",
                "String",
                "<String value=\"Part::FaceMakerBullseye\"/>",
            ),
        ]
        .concat(),
    );
    assert_eq!(face["kind"], json!("patch"));
    assert_eq!(face["value"]["bounds"]["kind"], json!("profile"));
    assert!(face["value"]["bounds"].to_string().contains("named"));
}

#[test]
fn a_projection_states_its_direction() {
    let stored = [
        property(
            "Projection",
            "LinkSubList",
            "<LinkSubList count=\"1\"><Link obj=\"Box\" sub=\"Edge1\"/></LinkSubList>",
        ),
        faces("SupportFace", "Box", &["Face1"]),
        vector("Direction", [0.0, 0.0, 3.0]),
    ]
    .concat();
    let projection = alone("Part::ProjectOnSurface", &stored);
    let definition = &projection["value"]["definition"];
    assert_eq!(definition["kind"], json!("projection"));
    assert_eq!(
        definition["value"]["direction"]["value"]["resolved"],
        json!({"x": 0.0, "y": 0.0, "z": 1.0})
    );
}

#[test]
fn a_part_plane_is_a_rectangle_at_its_placement() {
    let stored = [
        float("Length", "Length", 4.0),
        float("Width", "Length", 3.0),
        placed("Placement", [0.0, 0.0, 2.0]),
    ]
    .concat();
    let plane = alone("Part::Plane", &stored);
    assert_eq!(plane["kind"], json!("primitive"));
    assert_eq!(plane["value"]["shape"]["kind"], json!("plane"));
    assert_eq!(plane["value"]["output"]["body"]["kind"], json!("sheet"));
}

#[test]
fn a_boolean_marks_the_link_it_does_not_state() {
    let boolean = |shapes: &str| {
        let ir = document(&[
            ("First", "Part::Box", &box_sizes()),
            ("Second", "Part::Box", &box_sizes()),
            (
                "Fused",
                "Part::MultiFuse",
                &property("Shapes", "LinkList", shapes),
            ),
        ]);
        let named = operation(&ir, "Fused")["value"]["tools"]["picks"]["value"].clone();
        (
            named.as_array().map_or(0, Vec::len),
            feature(&ir, "Fused").unstated.is_some(),
        )
    };
    assert_eq!(
        boolean("<LinkList count=\"2\"><Link value=\"First\"/><Link value=\"Second\"/></LinkList>"),
        (2, false)
    );
    assert_eq!(
        boolean("<LinkList count=\"2\"><Link value=\"First\"/><Link value=\"\"/></LinkList>"),
        (1, true)
    );
}

fn pattern(kind: &str, properties: &str) -> Value {
    let sizes = box_sizes();
    let ir = document(&[
        (
            "Body",
            "PartDesign::Body",
            &linked_list("Group", &["Seed", "Pattern"]),
        ),
        ("Seed", "PartDesign::AdditiveBox", &sizes),
        (
            "Pattern",
            kind,
            &[linked_list("Originals", &["Seed"]), properties.to_owned()].concat(),
        ),
    ]);
    operation(&ir, "Pattern")
}

#[test]
fn a_linear_pattern_states_the_spacing_its_mode_stores() {
    let linear = |mode| {
        let pattern = pattern(
            "PartDesign::LinearPattern",
            &[
                vector("Direction", [2.0, 0.0, 0.0]),
                integer("Mode", "Enumeration", mode),
                float("Length", "Length", 30.0),
                float("Offset", "Length", 10.0),
                integer("Occurrences", "IntegerConstraint", 4),
            ]
            .concat(),
        );
        assert_eq!(
            pattern["value"]["seeds"]["features"]["at"],
            json!({"kind": "input"})
        );
        pattern["value"]["layout"]["value"]["first"].clone()
    };
    let span = linear(0);
    assert_eq!(
        span["direction"]["resolved"],
        json!({"x": 1.0, "y": 0.0, "z": 0.0})
    );
    assert_eq!(span["run"]["spacing"]["kind"], json!("span"));
    let pitch = linear(1);
    assert_eq!(pitch["run"]["spacing"]["kind"], json!("pitch"));
}

#[test]
fn a_mirrored_pattern_of_a_vertical_plane_states_its_layout() {
    let mirrored = pattern(
        "PartDesign::Mirrored",
        &faces("MirrorPlane", "Seed", &["Face1"]),
    );
    assert_eq!(mirrored["value"]["layout"]["kind"], json!("mirror"));
    let picks =
        &mirrored["value"]["layout"]["value"]["plane"]["inputs"][0]["reference"]["value"]["picks"];
    assert_eq!(picks["kind"], json!("named"));
    assert_eq!(picks["value"][0]["target"]["kind"], json!("native"));
    assert_eq!(
        picks["value"][0]["native"]["value"]["value"],
        json!("Face1")
    );
}

#[test]
fn a_multi_transform_of_one_stage_states_that_stage() {
    let sizes = box_sizes();
    let stage = [
        integer("Occurrences", "Integer", 3),
        float("Factor", "Float", 2.0),
    ]
    .concat();
    let layout = |stages: &[&str]| {
        let ir = document(&[
            ("Seed", "PartDesign::AdditiveBox", &sizes),
            ("First", "PartDesign::Scaled", &stage),
            ("Second", "PartDesign::Scaled", &stage),
            (
                "Multi",
                "PartDesign::MultiTransform",
                &[
                    linked_list("Originals", &["Seed"]),
                    linked_list("Transformations", stages),
                ]
                .concat(),
            ),
        ]);
        operation(&ir, "Multi")["value"]["layout"]["kind"].clone()
    };
    assert_eq!(layout(&["First"]), json!("scale"));
    assert_eq!(layout(&["First", "Second"]), json!("composite"));
}

#[test]
fn a_revolution_keeps_its_fuse_order_as_an_option() {
    let stored = [
        link("Profile", "Sketch"),
        vector("Base", [0.0, 0.0, 0.0]),
        vector("Axis", [0.0, 1.0, 0.0]),
        integer("Type", "Enumeration", 0),
        float("Angle", "Angle", 90.0),
        integer("FuseOrder", "Enumeration", 1),
    ]
    .concat();
    let ir = document(&[SKETCH, ("Turned", "PartDesign::Revolution", &stored)]);
    assert_eq!(
        operation(&ir, "Turned")["value"]["native_options"]["fcstd:FuseOrder"]["value"]["value"],
        json!(1)
    );
    assert_eq!(feature(&ir, "Turned").unstated, None);
}

#[test]
fn a_face_maker_kept_as_an_option_does_not_mark_the_feature() {
    let maker = property(
        "FaceMakerClass",
        "String",
        "<String value=\"Part::FaceMakerOther\"/>",
    );
    let turned = [
        link("Source", "Sketch"),
        vector("Base", [0.0, 0.0, 0.0]),
        vector("Axis", [0.0, 1.0, 0.0]),
        float("Angle", "FloatConstraint", 90.0),
        boolean("Solid", true),
        maker.clone(),
    ]
    .concat();
    let pulled = [
        link("Base", "Sketch"),
        vector("Dir", [0.0, 0.0, 1.0]),
        integer("DirMode", "Enumeration", 0),
        float("LengthFwd", "Distance", 5.0),
        float("LengthRev", "Distance", 0.0),
        boolean("Solid", true),
        maker,
    ]
    .concat();
    let ir = document(&[
        SKETCH,
        ("Turned", "Part::Revolution", &turned),
        ("Pulled", "Part::Extrusion", &pulled),
    ]);
    for name in ["Turned", "Pulled"] {
        assert_eq!(
            operation(&ir, name)["value"]["native_options"]["fcstd:FaceMakerClass"]["value"]
                ["value"],
            json!("Part::FaceMakerOther"),
            "{name}"
        );
        assert_eq!(feature(&ir, name).unstated, None, "{name}");
    }
}

/// The run of a polar pattern in a Body, and its `Spacings`.
fn polar(mode: i64, occurrences: i64, spacings: &[f64]) -> Value {
    let stored = [
        linked_list("Originals", &["Seed"]),
        vector("Axis", [0.0, 0.0, 1.0]),
        integer("Mode", "Enumeration", mode),
        float("Angle", "Angle", 360.0),
        float("Offset", "Angle", 90.0),
        integer("Occurrences", "IntegerConstraint", occurrences),
        property("Spacings", "FloatList", "<FloatList file=\"Spacings\"/>"),
    ]
    .concat();
    let ir = document_with(
        &[
            ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
            ("Pattern", "PartDesign::PolarPattern", &stored),
        ],
        &[(
            "Spacings",
            &list_entry(u32::try_from(spacings.len()).unwrap(), spacings),
        )],
    );
    operation(&ir, "Pattern")["value"]["layout"]["value"]["angular"]["spacing"].clone()
}

#[test]
fn a_whole_turn_is_divided_as_it_is_stored() {
    let spacing = polar(0, 15, &[-1.0; 14]);
    assert_eq!(spacing["kind"], json!("span"));
    for (name, stored) in [("count", "Occurrences"), ("span", "Angle")] {
        assert_eq!(
            spacing["value"][name]["value"],
            json!(format!("fcstd:design:parameter#Pattern:{stored}"))
        );
    }
}

#[test]
fn a_polar_pattern_by_spacing_states_no_span() {
    let even = polar(1, 5, &[-1.0; 4]);
    assert_eq!(even["kind"], json!("pitch"));
    assert_eq!(
        even["value"]["pitch"]["value"],
        json!("fcstd:design:parameter#Pattern:Offset")
    );
    let uneven = polar(1, 4, &[-1.0, 30.0, -1.0]);
    assert_eq!(uneven["kind"], json!("list"));
    let gaps = uneven["value"].as_array().unwrap();
    assert_eq!(gaps.len(), 3);
    for gap in [&gaps[0], &gaps[2]] {
        assert_eq!(gap["value"], json!("fcstd:design:parameter#Pattern:Offset"));
    }
    assert_eq!(gaps[1]["value"], json!(30.0_f64.to_radians()));
}

fn linear(occurrences: i64, rest: &str) -> String {
    [
        vector("Direction", [1.0, 0.0, 0.0]),
        float("Length", "Length", 30.0),
        integer("Occurrences", "IntegerConstraint", occurrences),
        rest.to_owned(),
    ]
    .concat()
}

#[test]
fn a_pattern_of_one_instance_is_typed() {
    let one = pattern("PartDesign::LinearPattern", &linear(1, ""));
    assert_eq!(one["kind"], json!("pattern"));
    let spacing = &one["value"]["layout"]["value"]["first"]["run"]["spacing"];
    assert_eq!(spacing["kind"], json!("span"));
    assert_eq!(
        spacing["value"]["count"]["value"],
        json!("fcstd:design:parameter#Pattern:Occurrences")
    );
}

#[test]
fn a_pattern_of_one_instance_with_no_spacing_is_marked() {
    let stored = [
        linked_list("Originals", &["Seed"]),
        vector("Axis", [0.0, 0.0, 1.0]),
        integer("Occurrences", "IntegerConstraint", 1),
    ]
    .concat();
    let sizes = box_sizes();
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &sizes),
        ("Pattern", "PartDesign::PolarPattern", &stored),
    ]);
    let angular = &operation(&ir, "Pattern")["value"]["layout"]["value"]["angular"];
    assert_eq!(angular["spacing"]["kind"], json!("span"));
    assert!(feature(&ir, "Pattern").unstated.is_some());
}

#[test]
fn a_stage_of_two_directions_is_typed() {
    let second = [
        vector("Direction2", [0.0, 1.0, 0.0]),
        float("Length2", "Length", 20.0),
        integer("Occurrences2", "IntegerConstraint", 2),
    ]
    .concat();
    let stored = [
        linked_list("Originals", &["Seed"]),
        linked_list("Transformations", &["Grid", "Grow"]),
    ]
    .concat();
    let grow = [
        integer("Occurrences", "Integer", 2),
        float("Factor", "Float", 2.0),
    ]
    .concat();
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Grid", "PartDesign::LinearPattern", &linear(3, &second)),
        ("Grow", "PartDesign::Scaled", &grow),
        ("Multi", "PartDesign::MultiTransform", &stored),
    ]);
    let multi = operation(&ir, "Multi");
    assert_eq!(multi["value"]["layout"]["kind"], json!("composite"));
    let grid = &multi["value"]["layout"]["value"][0]["value"];
    for run in ["first", "second"] {
        assert_eq!(grid[run]["run"]["spacing"]["kind"], json!("span"), "{run}");
    }
}

#[test]
fn a_pattern_of_the_whole_shape_repeats_the_body_before_it() {
    let whole = integer("TransformMode", "Enumeration", 1);
    let linear = pattern("PartDesign::LinearPattern", &linear(3, &whole));
    let seeds = &linear["value"]["seeds"];
    assert_eq!(seeds["kind"], json!("bodies"));
    assert_eq!(seeds["join"], json!(true));
    assert_eq!(
        seeds["bodies"]["picks"]["value"][0]["target"]["kind"],
        json!("feature_result")
    );
    let scaled = [
        whole,
        integer("Occurrences", "Integer", 2),
        float("Factor", "Float", 2.0),
    ]
    .concat();
    let scaled = pattern("PartDesign::Scaled", &scaled);
    assert_eq!(
        scaled["value"]["layout"]["value"]["center"]["resolved"],
        json!({"x": 0.0, "y": 0.0, "z": 0.0})
    );
}

#[test]
fn a_feature_in_a_cycle_is_typed() {
    let linear = |seed: &str| [linked_list("Originals", &[seed]), linear(3, "")].concat();
    let ir = document(&[
        ("First", "PartDesign::LinearPattern", &linear("Second")),
        ("Second", "PartDesign::LinearPattern", &linear("First")),
    ]);
    for name in ["First", "Second"] {
        assert_eq!(operation(&ir, name)["kind"], json!("pattern"), "{name}");
    }
}

#[test]
fn an_operand_that_is_a_body_is_the_result_of_its_container() {
    let body = |member| linked_list("Group", &[member]);
    let cut = [link("Base", "Body"), link("Tool", "Other")].concat();
    let mirror = [
        link("Source", "Body"),
        vector("Base", [0.0, 0.0, 0.0]),
        vector("Normal", [0.0, 0.0, 1.0]),
    ]
    .concat();
    let sizes = box_sizes();
    let ir = document(&[
        ("Body", "PartDesign::Body", &body("Block")),
        ("Block", "PartDesign::AdditiveBox", &sizes),
        ("Other", "PartDesign::Body", &body("Brick")),
        ("Brick", "PartDesign::AdditiveBox", &sizes),
        ("Cut", "Part::Cut", &cut),
        ("Mirror", "Part::Mirroring", &mirror),
    ]);
    let cut = operation(&ir, "Cut");
    let mirror = operation(&ir, "Mirror");
    for selection in [
        &cut["value"]["target"],
        &cut["value"]["tools"],
        &mirror["value"]["seeds"]["bodies"],
    ] {
        assert_eq!(
            selection["picks"]["value"][0]["target"]["kind"],
            json!("container_result")
        );
    }
}

#[test]
fn a_draft_names_its_faces() {
    let stored = [
        faces("Base", "Box", &["Face1", "Face2"]),
        faces("NeutralPlane", "Box", &["Face5"]),
        float("Angle", "Angle", 5.0),
    ]
    .concat();
    let ir = document(&[
        ("Box", "Part::Box", &box_sizes()),
        ("Draft", "PartDesign::Draft", &stored),
    ]);
    let picks = operation(&ir, "Draft")["value"]["sets"][0]["faces"]["picks"]["value"].clone();
    let names = picks
        .as_array()
        .unwrap()
        .iter()
        .map(|pick| pick["native"]["value"]["value"].clone())
        .collect::<Vec<_>>();
    assert_eq!(names, [json!("Face1"), json!("Face2")]);
}

#[test]
fn a_pick_in_the_current_state_has_the_entity_it_resolves_to() {
    let ir = decode(CORE_OPERATIONS, DecodeDepth::Design);
    let fillet = operation(&ir, "PartFillet");
    let edge = fillet["value"]["sets"][0]["edges"]["picks"]["value"][0]["resolved"][0]["value"]
        .as_str()
        .unwrap();
    assert!(ir
        .geometry
        .edges
        .iter()
        .any(|item| item.id.as_str() == edge));
    let thickness = operation(&ir, "Thickness");
    let face = thickness["value"]["removed"]["picks"]["value"][0]["resolved"][0]["value"]
        .as_str()
        .unwrap();
    assert!(ir
        .geometry
        .faces
        .iter()
        .any(|item| item.id.as_str() == face));
    let sweep = operation(&ir, "Sweep");
    let path = sweep["value"]["path"]["picks"]["value"].as_array().unwrap();
    assert!(path.iter().all(|pick| pick["resolved"].is_array()));
    let mirror = operation(&ir, "Mirror");
    assert!(mirror["value"]["seeds"]["bodies"]["picks"]["value"][0]["resolved"].is_array());
}

#[test]
fn a_pick_of_a_sketch_resolves_in_the_current_state_unproduced_body() {
    let spine = "type=\"Part::Feature\" name=\"SweepSpine\"";
    let bytes = rewrite_entry(CORE_OPERATIONS, "Document.xml", |data| {
        let text = std::str::from_utf8(data).unwrap();
        assert!(text.contains(spine));
        let sketch = spine.replace("Part::Feature", "Sketcher::SketchObject");
        text.replace(spine, &sketch).into_bytes()
    });
    let ir = decode(&bytes, DecodeDepth::Design);
    let sweep = operation(&ir, "Sweep");
    let path = sweep["value"]["path"]["picks"]["value"].as_array().unwrap();
    assert_eq!(path.len(), 2);
    assert!(path.iter().all(|pick| {
        pick["resolved"]
            .as_array()
            .is_some_and(|items| items.len() == 1 && items[0]["kind"] == "edge")
    }));
}

#[test]
fn a_pattern_of_an_unread_transform_mode_is_marked() {
    let stored = [
        linked_list("Originals", &["Seed"]),
        linear(3, &integer("TransformMode", "Enumeration", 2)),
    ]
    .concat();
    let sizes = box_sizes();
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &sizes),
        ("Pattern", "PartDesign::LinearPattern", &stored),
    ]);
    assert_eq!(operation(&ir, "Pattern")["kind"], json!("pattern"));
    assert!(feature(&ir, "Pattern").unstated.is_some());
}

#[test]
fn a_whole_shape_scale_with_no_shape_before_it_has_an_unread_center() {
    let stored = [
        float("Factor", "Float", 2.0),
        integer("Occurrences", "Integer", 2),
        integer("TransformMode", "Enumeration", 1),
    ]
    .concat();
    let scaled = alone("PartDesign::Scaled", &stored);
    let center = &scaled["value"]["layout"]["value"]["center"];
    assert_eq!(center["inputs"].as_array().unwrap().len(), 1);
}

#[test]
fn a_shape_operand_that_is_a_sketch_is_its_result() {
    let mirror = [
        link("Source", "Sketch"),
        vector("Base", [0.0; 3]),
        vector("Normal", [0.0, 0.0, 1.0]),
    ]
    .concat();
    let scale = [
        link("Base", "Sketch"),
        boolean("Uniform", true),
        float("UniformScale", "Float", 2.0),
    ]
    .concat();
    let ir = document(&[
        SKETCH,
        ("Mirror", "Part::Mirroring", &mirror),
        ("Scale", "Part::Scale", &scale),
    ]);
    let sketch = json!({"kind": "feature_result", "value": "fcstd:design:feature#Sketch"});
    let mirror = operation(&ir, "Mirror");
    let scale = operation(&ir, "Scale");
    assert_eq!(
        mirror["value"]["seeds"]["bodies"]["picks"]["value"][0]["target"],
        sketch
    );
    assert_eq!(
        scale["value"]["bodies"]["picks"]["value"][0]["target"],
        sketch
    );
}

#[test]
fn a_ruled_surface_of_a_body_leaves_that_curve_unread() {
    let ruled = [link("Curve1", "Body"), link("Curve2", "Sketch")].concat();
    let ir = document(&[
        SKETCH,
        ("Body", "PartDesign::Body", &linked_list("Group", &[])),
        ("Ruled", "Part::RuledSurface", &ruled),
    ]);
    let sections = &operation(&ir, "Ruled")["value"]["sections"];
    assert_eq!(sections[0]["form"]["picks"]["kind"], json!("unread"));
    assert_eq!(sections[1]["form"]["picks"]["kind"], json!("named"));
}

#[test]
fn copies_imports_and_binders_are_typed() {
    let body = linked_list("Group", &["Base", "Binder"]);
    let source = link("Source", "Box");
    let import = property("FileName", "String", "<String value=\"part.step\"/>");
    let binder = property(
        "Support",
        "LinkSubListGlobal",
        "<LinkSubList count=\"1\"><Link obj=\"Box\" sub=\"Face1\"/></LinkSubList>",
    );
    let ir = document(&[
        ("Box", "Part::Box", &box_sizes()),
        ("Body", "PartDesign::Body", &body),
        (
            "Base",
            "PartDesign::FeatureBase",
            &link("BaseFeature", "Box"),
        ),
        ("Binder", "PartDesign::ShapeBinder", &binder),
        ("Refined", "Part::Refine", &source),
        ("Reversed", "Part::Reverse", &source),
        ("Imported", "Part::ImportStep", &import),
    ]);
    for name in ["Base", "Refined", "Reversed"] {
        let copy = operation(&ir, name);
        assert_eq!(copy["kind"], json!("extract"), "{name}");
        assert_eq!(
            copy["value"]["source"]["picks"]["value"][0]["target"]["kind"],
            json!("feature_result"),
            "{name}"
        );
        assert_eq!(feature(&ir, name).unstated, None, "{name}");
    }
    assert_eq!(operation(&ir, "Reversed")["value"]["reversed"], json!(true));
    assert_eq!(feature(&ir, "Refined").definition.refine, Some(true));
    let origin = |name: &str| {
        let stored = operation(&ir, name);
        assert_eq!(stored["kind"], json!("stored"), "{name}");
        stored["value"]["origin"].clone()
    };
    assert_eq!(origin("Imported")["kind"], json!("imported"));
    let binder = origin("Binder");
    assert_eq!(binder["kind"], json!("linked"));
    let pick = &binder["source"]["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], json!("Face1"));
    assert_eq!(feature(&ir, "Binder").unstated, None);
}

#[test]
fn a_value_the_file_does_not_store_is_not_stated() {
    let ir = document(&[
        SKETCH,
        ("Spring", "PartDesign::AdditiveHelix", &helix(0, 10.0, "")),
    ]);
    let spring = operation(&ir, "Spring");
    let empty = |value: &Value| value.as_object().is_none_or(serde_json::Map::is_empty);
    for member in ["native_options", "source_settings"] {
        assert!(empty(&spring["value"][member]), "{member}");
    }
    let offset = alone(
        "Part::Offset",
        &[link("Source", "Box"), float("Value", "Float", 2.0)].concat(),
    );
    for member in ["native_options", "source_settings", "face_meeting"] {
        assert!(empty(&offset["value"][member]), "{member}");
    }
    let section = alone(
        "Part::Section",
        &[link("Base", "Box"), link("Tool", "Box")].concat(),
    );
    assert!(empty(&section["value"]["native_options"]));
}

fn body_with_tool_payload(kind: &str, controls: &str, joined: bool) -> CadIr {
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use std::io::{Cursor, Read};

    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut bytes = Vec::new();
    crate::FcstdCodec
        .plan(EncodeInput::new(&cube, None))
        .unwrap()
        .write_to(&mut bytes)
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut brep = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        if entry.name().unwrap().ends_with(".brp") {
            entry.read_to_end(&mut brep).unwrap();
            break;
        }
    }
    assert!(!brep.is_empty());
    let shape = |name, file| {
        property(name, "PartShape", &format!("<Part file=\"{file}\"/>"))
            .replace("App::PropertyPartShape", "Part::PropertyPartShape")
    };
    let body = [
        linked_list(
            "Group",
            if joined {
                &["Sketch", "Seed", "Solid"]
            } else {
                &["Sketch", "Solid"]
            },
        ),
        link("Tip", "Solid"),
        shape("Shape", "Shape.brp"),
    ]
    .concat();
    let solid = [
        controls.to_owned(),
        link("BaseFeature", if joined { "Seed" } else { "" }),
        shape("Shape", "Shape.brp"),
        shape("AddSubShape", "Tool.brp"),
    ]
    .concat();
    let seed = [box_sizes(), shape("Shape", "Shape.brp")].concat();
    let mut objects = vec![
        SKETCH,
        ("Path", "Sketcher::SketchObject", ""),
        ("Other", "Sketcher::SketchObject", ""),
        ("Body", "PartDesign::Body", body.as_str()),
        ("Solid", kind, solid.as_str()),
    ];
    if joined {
        objects.push(("Seed", "PartDesign::AdditiveBox", &seed));
    }
    let ir = document_with(&objects, &[("Shape.brp", &brep), ("Tool.brp", &brep)]);
    use crate::native::EntryFacts;
    let entries = ir
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::EntryRecord<'_>>("entries")
        .unwrap();
    let tool = entries
        .iter()
        .find(|entry| entry.name() == "Tool.brp")
        .unwrap();
    assert_eq!(tool.byte_len(), u64::try_from(brep.len()).unwrap());
    let findings = cadmpeg_ir::validate_neutral(&ir).unwrap().findings;
    assert!(findings.is_empty(), "{findings:#?}");
    ir
}

#[test]
fn a_new_body_helix_keeps_its_tool_payload_native() {
    let ir = body_with_tool_payload("PartDesign::AdditiveHelix", &helix(0, 10.0, ""), false);
    assert_eq!(
        operation(&ir, "Solid")["value"]["output"]["boolean"]["kind"],
        json!("new_body")
    );
    assert!(!ir.design.evaluations.iter().any(|evaluation| matches!(
        &evaluation.of, cadmpeg_ir::design::refs::Evaluated::Tool(id) if id == &feature(&ir, "Solid").id
    )));
}

#[test]
fn a_new_body_pipe_keeps_its_tool_payload_native() {
    let ir = body_with_tool_payload("PartDesign::AdditivePipe", &pipe(0), false);
    assert_eq!(
        operation(&ir, "Solid")["value"]["output"]["boolean"]["kind"],
        json!("new_body")
    );
    assert!(!ir.design.evaluations.iter().any(|evaluation| matches!(
        &evaluation.of, cadmpeg_ir::design::refs::Evaluated::Tool(id) if id == &feature(&ir, "Solid").id
    )));
}

#[test]
fn a_joined_helix_keeps_its_tool_evaluation() {
    let ir = body_with_tool_payload("PartDesign::AdditiveHelix", &helix(0, 10.0, ""), true);
    assert!(ir.design.evaluations.iter().any(|evaluation| matches!(
        &evaluation.of, cadmpeg_ir::design::refs::Evaluated::Tool(id) if id == &feature(&ir, "Solid").id
    )));
}

#[test]
fn a_taper_of_nothing_is_off() {
    let stored = [
        float("Radius", "Length", 5.0),
        float("Pitch", "Length", 2.0),
        float("Height", "Length", 8.0),
        float("Angle", "Angle", 0.0),
    ]
    .concat();
    let helix = alone("Part::Helix", &stored);
    let shape = &helix["value"]["definition"]["value"]["shape"]["value"];
    assert!(shape.get("law").is_some());
    assert_eq!(shape.get("taper"), None);
}

#[test]
fn a_refinement_is_placed_after_it_is_refined() {
    let refine = [link("Source", "Box"), placed("Placement", [7.0, 0.0, 0.0])].concat();
    let ir = document(&[
        ("Box", "Part::Box", &box_sizes()),
        ("Refine", "Part::Refine", &refine),
    ]);
    let refine = feature(&ir, "Refine");
    assert_eq!(refine.definition.refine, Some(true));
    let frame = serde_erase::json::to_value(&refine.placement).unwrap();
    assert_eq!(frame["resolved"]["origin"]["x"], json!(7.0));
}

#[test]
fn a_primitive_is_typed_in_each_attachment_mode() {
    let stored = [
        box_sizes(),
        integer("MapMode", "Enumeration", 2),
        placed("Placement", [1.0, 2.0, 3.0]),
    ]
    .concat();
    let ir = document(&[
        SKETCH,
        (
            "Box",
            "Part::Box",
            &[
                stored,
                property(
                    "AttachmentSupport",
                    "LinkSubList",
                    "<LinkSubList count=\"1\"><Link obj=\"Sketch\" sub=\"\"/></LinkSubList>",
                ),
            ]
            .concat(),
        ),
    ]);
    let primitive = operation(&ir, "Box");
    assert_eq!(primitive["kind"], json!("primitive"));
    assert_eq!(
        primitive["value"]["placement"]["resolved"]["origin"]["z"],
        json!(3.0)
    );
}

/// A document whose only current state is that of an empty Body, so that no
/// state holds an object outside it.
fn beside_a_body(objects: &[(&str, &str, &str)]) -> CadIr {
    let group = linked_list("Group", &[]);
    let body = ("Body", "PartDesign::Body", group.as_str());
    document(&[&[body], objects].concat())
}

#[test]
fn an_operand_with_no_stored_shape_is_read_after_itself() {
    let mirror = [
        link("Source", "Box"),
        vector("Base", [0.0; 3]),
        vector("Normal", [0.0, 0.0, 1.0]),
    ]
    .concat();
    let section = [link("Base", "Box"), link("Tool", "Box")].concat();
    let fillet = [
        property(
            "Base",
            "LinkSub",
            "<LinkSub value=\"Box\" count=\"1\"><Sub value=\"Edge1\"/></LinkSub>",
        ),
        float("Radius", "QuantityConstraint", 1.0),
    ]
    .concat();
    let boxed = box_sizes();
    let ir = beside_a_body(&[
        ("Box", "Part::Box", &boxed),
        ("Mirror", "Part::Mirroring", &mirror),
        ("Section", "Part::Section", &section),
        ("Fillet", "PartDesign::Fillet", &fillet),
    ]);
    let after = json!({
        "kind": "pinned",
        "value": {"kind": "after", "value": {"kind": "feature", "value": "fcstd:design:feature#Box"}}
    });
    let mirror = operation(&ir, "Mirror");
    assert_eq!(mirror["value"]["seeds"]["bodies"]["at"], after);
    let section = operation(&ir, "Section");
    assert_eq!(
        section["value"]["definition"]["value"]["first"]["at"],
        after
    );
    let fillet = operation(&ir, "Fillet");
    assert_eq!(fillet["value"]["sets"][0]["edges"]["at"], after);
}

#[test]
fn operands_with_no_stored_shape_are_picked_by_name() {
    let cut = [link("Base", "First"), link("Tool", "Second")].concat();
    let fuse = property(
        "Shapes",
        "LinkList",
        "<LinkList count=\"2\"><Link value=\"First\"/><Link value=\"Second\"/></LinkList>",
    );
    let seeds = [
        linked_list("Originals", &["First", "Second"]),
        linear(3, ""),
    ]
    .concat();
    let boxed = box_sizes();
    let ir = beside_a_body(&[
        ("First", "Part::Box", &boxed),
        ("Second", "Part::Box", &boxed),
        ("Cut", "Part::Cut", &cut),
        ("Fuse", "Part::MultiFuse", &fuse),
        ("Pattern", "PartDesign::LinearPattern", &seeds),
    ]);
    let cut = operation(&ir, "Cut");
    for role in ["target", "tools"] {
        assert_eq!(cut["value"][role]["at"]["kind"], json!("pinned"), "{role}");
    }
    let fuse = operation(&ir, "Fuse");
    let pattern = operation(&ir, "Pattern");
    for selection in [
        &fuse["value"]["tools"],
        &pattern["value"]["seeds"]["features"],
    ] {
        let picks = selection["picks"]["value"].as_array().unwrap();
        let name = |pick: &Value| pick["native"]["value"]["value"].clone();
        assert_eq!(
            picks.iter().map(name).collect::<Vec<_>>(),
            [
                json!("fcstd:native:object#First"),
                json!("fcstd:native:object#Second"),
            ]
        );
        assert_eq!(selection["at"], json!({"kind": "current"}));
    }
}

#[test]
fn the_angle_of_a_polar_pattern_is_an_angle() {
    let stored = [
        linked_list("Originals", &["Seed"]),
        vector("Axis", [0.0, 0.0, 1.0]),
        float("Angle", "Float", 180.0),
        integer("Occurrences", "IntegerConstraint", 3),
    ]
    .concat();
    let ir = document(&[
        ("Seed", "PartDesign::AdditiveBox", &box_sizes()),
        ("Pattern", "PartDesign::PolarPattern", &stored),
    ]);
    let pattern = operation(&ir, "Pattern");
    assert_eq!(
        pattern["value"]["layout"]["value"]["angular"]["spacing"]["value"]["span"],
        json!({"kind": "parameter", "value": "fcstd:design:parameter#Pattern:Angle"})
    );
}

#[test]
fn the_skew_of_a_cylinder_and_a_prism_is_stated() {
    let skew = |angle| {
        [
            float("Radius", "Length", 1.0),
            float("Circumradius", "Length", 1.0),
            integer("Polygon", "IntegerConstraint", 6),
            float("Height", "Length", 10.0),
            float("Angle", "Angle", 360.0),
            float("FirstAngle", "Angle", angle),
            float("SecondAngle", "Angle", 0.0),
        ]
        .concat()
    };
    for kind in ["Part::Cylinder", "Part::Prism"] {
        let ir = document(&[("Skewed", kind, &skew(20.0)), ("Right", kind, &skew(0.0))]);
        let options = operation(&ir, "Skewed")["value"]["native_options"].clone();
        assert!(options["fcstd:FirstAngle"].is_object(), "{kind}");
        assert!(options["fcstd:SecondAngle"].is_object(), "{kind}");
        assert!(feature(&ir, "Skewed").unstated.is_some(), "{kind}");
        assert_eq!(
            operation(&ir, "Right")["value"]["native_options"],
            json!({}),
            "{kind}"
        );
        assert!(feature(&ir, "Right").unstated.is_none(), "{kind}");
    }
}

const BOX_SUPPORT: &str = "<Property name=\"Support\" type=\"App::PropertyXLinkSubList\">\
    <XLinkSubList count=\"1\"><XLink name=\"Box\" sub=\"\"/></XLinkSubList></Property>";

#[test]
fn the_placement_of_a_sub_shape_binder_moves_its_copy() {
    let binder = |controls: &str, members: &[&str]| {
        let placement = placed("Placement", [5.0, 0.0, 0.0]);
        let stored = [BOX_SUPPORT, &placement, controls].concat();
        let ir = document(&[
            ("Box", "Part::Box", &box_sizes()),
            ("Binder", "PartDesign::SubShapeBinder", &stored),
            ("Body", "PartDesign::Body", &linked_list("Group", members)),
        ]);
        operation(&ir, "Binder")["value"].clone()
    };
    let version = |version| integer("_Version", "Integer", version);
    for (controls, members) in [
        (version(3), &["Binder"][..]),
        (version(3), &[][..]),
        (String::new(), &[][..]),
    ] {
        let value = binder(&controls, members);
        let transform = value["origin"]["transform"].to_string();
        assert!(transform.contains("5.0"), "{controls} {members:?}");
    }
    for controls in [String::new(), version(0)] {
        let value = binder(&controls, &["Binder"]);
        assert!(value["origin"]["transform"].is_null(), "{controls}");
        assert!(value["native_options"]["fcstd:Placement"].is_null());
    }
    let replaced = binder(&[version(3), boolean("Relative", false)].concat(), &[]);
    assert!(replaced["origin"]["transform"].is_null());
    assert_eq!(
        replaced["native_options"]["fcstd:Placement"]["value"]["origin"]["x"],
        json!(5.0)
    );
}

#[test]
fn a_sub_shape_binder_states_its_controls() {
    let context = property("Context", "XLink", "<XLink name=\"Body\" sub=\"Binder.\"/>");
    let stored = |offset: f64, on: bool| {
        [
            BOX_SUPPORT.to_owned(),
            context.clone(),
            float("Offset", "Float", offset),
            integer("OffsetJoinType", "Enumeration", 2),
            integer("BindMode", "Enumeration", 2),
            integer("BindCopyOnChange", "Enumeration", 1),
        ]
        .into_iter()
        .chain(
            [
                "Fuse",
                "MakeFace",
                "Relative",
                "OffsetFill",
                "OffsetOpenResult",
                "OffsetIntersection",
                "ClaimChildren",
                "PartialLoad",
            ]
            .map(|name| boolean(name, on)),
        )
        .collect::<String>()
    };
    for (offset, on) in [(-2.5, true), (0.0, false)] {
        let ir = document(&[
            ("Box", "Part::Box", &box_sizes()),
            ("Binder", "PartDesign::SubShapeBinder", &stored(offset, on)),
            (
                "Body",
                "PartDesign::Body",
                &linked_list("Group", &["Binder"]),
            ),
        ]);
        let value = operation(&ir, "Binder")["value"].clone();
        let options = &value["native_options"];
        for name in [
            "Fuse",
            "MakeFace",
            "Relative",
            "OffsetFill",
            "OffsetOpenResult",
            "OffsetIntersection",
        ] {
            let option = &options[format!("fcstd:{name}")];
            assert_eq!(option["kind"], json!("bool"), "{name}");
            assert_eq!(option["value"]["value"], json!(on), "{name}");
        }
        for (name, number) in [
            ("OffsetJoinType", 2),
            ("BindMode", 2),
            ("BindCopyOnChange", 1),
        ] {
            let option = &options[format!("fcstd:{name}")];
            assert_eq!(option["value"]["value"], json!(number), "{name}");
        }
        assert_eq!(options["fcstd:Offset"]["kind"], json!("length"));
        let context = &options["fcstd:Context"]["value"]["picks"]["value"][0];
        assert_eq!(
            context["native"]["value"]["value"],
            json!("fcstd:native:object#Body.Binder.")
        );
        let settings = value["source_settings"].as_object().unwrap();
        assert_eq!(
            settings.keys().map(String::as_str).collect::<Vec<_>>(),
            ["fcstd:ClaimChildren", "fcstd:PartialLoad"]
        );
        assert!(feature(&ir, "Binder").unstated.is_some());
    }
}

#[test]
fn a_binder_states_no_control_the_file_does_not_store() {
    let ir = document(&[
        ("Box", "Part::Box", &box_sizes()),
        ("Binder", "PartDesign::SubShapeBinder", BOX_SUPPORT),
        (
            "Shape",
            "PartDesign::ShapeBinder",
            &[
                property(
                    "Support",
                    "LinkSubList",
                    "<LinkSubList count=\"1\"><Link obj=\"Box\" sub=\"\"/></LinkSubList>",
                ),
                boolean("TraceSupport", false),
            ]
            .concat(),
        ),
        (
            "Import",
            "Part::ImportStep",
            &property("FileName", "String", "<String value=\"a.step\"/>"),
        ),
    ]);
    let value = |name| operation(&ir, name)["value"].clone();
    assert_eq!(value("Binder")["native_options"], json!({}));
    assert_eq!(value("Binder")["source_settings"], json!({}));
    assert!(feature(&ir, "Binder").unstated.is_none());
    assert_eq!(
        value("Shape")["native_options"]["fcstd:TraceSupport"]["value"]["value"],
        json!(false)
    );
    assert!(feature(&ir, "Shape").unstated.is_none());
    let import = value("Import");
    for (name, text) in [("FileName", "a.step"), ("format", "step")] {
        assert_eq!(
            import["native_options"][format!("fcstd:{name}")]["value"]["value"],
            json!(text)
        );
    }
}

#[test]
fn a_spacing_list_of_another_length_is_padded() {
    let spacing = polar(1, 4, &[-1.0]);
    assert_eq!(spacing["kind"], json!("pitch"));
    let spacing = polar(1, 4, &[10.0]);
    let gaps = spacing["value"].as_array().unwrap();
    assert_eq!(gaps.len(), 3);
    assert_eq!(gaps[0]["kind"], json!("literal"));
    assert_eq!(gaps[1]["kind"], json!("parameter"));
}

#[test]
fn a_polyline_states_the_closure_it_stores() {
    let nodes = property("Nodes", "VectorList", "<VectorList file=\"Nodes\"/>");
    let mut entry = 2_u32.to_le_bytes().to_vec();
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
        entry.extend(value.to_le_bytes());
    }
    let ir = document_with(&[("Line", "Part::Polygon", &nodes)], &[("Nodes", &entry)]);
    let options = operation(&ir, "Line")["value"]["native_options"].clone();
    assert!(options["fcstd:Nodes"].is_object());
    assert!(options.get("fcstd:Close").is_none());
}

#[test]
fn a_cycle_of_parameters_leaves_the_resolved_faces() {
    let bytes = rewrite_entry(CORE_OPERATIONS, "Document.xml", |data| {
        let text = std::str::from_utf8(data).unwrap();
        let (before, object) = text.split_once("<Object name=\"Thickness\">").unwrap();
        let empty = "<ExpressionEngine count=\"0\">";
        let stored = "<Property name=\"Faces\"";
        assert!(object.contains("Count=\"13\"") && object.contains(empty));
        let cycle = "<ExpressionEngine count=\"2\">\
            <Expression path=\"Value\" expression=\"Length\"/>\
            <Expression path=\"Length\" expression=\"Value\"/>";
        let extra = float("Length", "Length", 1.0);
        let object = object
            .replacen("Count=\"13\"", "Count=\"14\"", 1)
            .replacen(empty, cycle, 1)
            .replacen(stored, &format!("{extra}{stored}"), 1);
        format!("{before}<Object name=\"Thickness\">{object}").into_bytes()
    });
    let ir = decode(&bytes, DecodeDepth::Design);
    let removed = &operation(&ir, "Thickness")["value"]["removed"];
    assert!(removed["picks"]["value"][0]["resolved"].is_array());
}

#[test]
fn a_tool_that_is_the_target_is_left_out() {
    let boxed = box_sizes();
    let same = [link("Base", "Box"), link("Tool", "Box")].concat();
    let group = linked_list("Group", &["Box", "Box"]);
    let more = linked_list("Group", &["Other", "Box", "Box"]);
    let cut = |group: &str| [integer("Type", "Enumeration", 1), group.to_owned()].concat();
    let ir = document(&[
        ("Box", "Part::Box", &boxed),
        ("Other", "Part::Box", &boxed),
        ("Cut", "Part::Cut", &same),
        ("Fuse", "Part::Fuse", &same),
        ("Common", "Part::Common", &same),
        ("Group", "PartDesign::Boolean", &group),
        ("Join", "PartDesign::Boolean", &more),
        ("Less", "PartDesign::Boolean", &cut(&more)),
    ]);
    for (name, marked) in [
        ("Cut", true),
        ("Fuse", false),
        ("Common", false),
        ("Group", false),
        ("Join", false),
        ("Less", true),
    ] {
        let combine = operation(&ir, name)["value"].clone();
        assert_eq!(combine["target"]["picks"]["kind"], json!("named"), "{name}");
        let tools = &combine["tools"]["picks"];
        if ["Join", "Less"].contains(&name) {
            assert_eq!(tools["value"].as_array().unwrap().len(), 1, "{name}");
        } else {
            assert_eq!(tools["kind"], json!("unread"), "{name}");
        }
        assert_eq!(feature(&ir, name).unstated.is_some(), marked, "{name}");
    }
}
