// SPDX-License-Identifier: Apache-2.0
//! Axes that a link takes from a sketch line or from an edge.

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

const EPS_AXIS: f64 = 1.0e-9;
const ASSUMED: &str = "feature.axis-line-assumed";
const NOT_TRANSFERRED: &str = "feature.operand-not-transferred";

/// A plane, by a point and its normal.
type Plane = [[f64; 3]; 2];
const X1: Plane = [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
const Y3: Plane = [[0.0, 3.0, 0.0], [0.0, 1.0, 0.0]];
const Z2: Plane = [[0.0, 0.0, 2.0], [0.0, 0.0, 1.0]];
const SEED: [Plane; 3] = [X1, Y3, Z2];
/// Where a shape states no edge of interest.
const EDGE: [[f64; 3]; 2] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];

/// Records 2, 4, and 5 are construction lines, among the drawn lines 1 and 3.
const LINES: [([f64; 4], bool); 5] = [
    ([0.0, 0.0, 10.0, 0.0], false),
    ([0.0, 0.0, 0.0, 10.0], true),
    ([5.0, 5.0, 6.0, 5.0], false),
    ([0.0, 20.0, 10.0, 20.0], true),
    ([1.0, 1.0, 2.0, 2.0], true),
];

/// A solid of plane faces on one wire, whose `Edge1` has the curve `curve`.
fn brep_with(planes: &[Plane], [start, along]: [[f64; 3]; 2], curve: &str) -> String {
    let faces = planes.len();
    let mut text = format!(
        "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 2\n{curve}\n1 {} {} {} {} {} {}\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces {faces}\n",
        start[0] + along[0],
        start[1] + along[1],
        start[2] + along[2],
        -along[0],
        -along[1],
        -along[2],
    );
    for [point, normal] in planes {
        let normal = Vector3::new(normal[0], normal[1], normal[2]);
        let reference = if normal.z.abs() < 0.9 {
            Vector3::new(0.0, 0.0, 1.0)
        } else {
            Vector3::new(1.0, 0.0, 0.0)
        };
        let u = reference.cross(normal).unit().expect("a plane direction");
        let v = normal.cross(u);
        writeln!(
            text,
            "1 {} {} {} {} {} {} {} {} {} {} {} {}",
            point[0],
            point[1],
            point[2],
            normal.x,
            normal.y,
            normal.z,
            u.x,
            u.y,
            u.z,
            v.x,
            v.y,
            v.z
        )
        .expect("write a surface");
    }
    write!(
        text,
        "Triangulations 0\nTShapes {}\nVe 0.001 {} {} {} 0 0 1001000 *\nVe 0.001 {} {} {} 0 0 1001000 *\nEd 0.001 1 1 0 1 1 0 0 1 0 1001000 +{} 0 -{} 0 *\nEd 0.001 1 1 0 1 2 0 0 1 0 1001000 +{} 0 -{} 0 *\nWi 1001000 +{} 0 +{} 0 *\n",
        faces + 7,
        start[0],
        start[1],
        start[2],
        start[0] + along[0],
        start[1] + along[1],
        start[2] + along[2],
        faces + 7,
        faces + 6,
        faces + 6,
        faces + 7,
        faces + 5,
        faces + 4,
    )
    .expect("write the wire");
    for surface in 1..=faces {
        writeln!(text, "Fa 0 0.001 {surface} 0 1001000 +{} 0 *", faces + 3).expect("write a face");
    }
    text.push_str("Sh 1001000");
    for face in (3..faces + 3).rev() {
        write!(text, " +{face} 0").expect("write a shell member");
    }
    text.push_str(" *\nSo 1001000 +2 0 *\n+1 0 *");
    text
}

fn brep(planes: &[Plane], edge: [[f64; 3]; 2]) -> String {
    let [start, along] = edge;
    let line = format!(
        "1 {} {} {} {} {} {}",
        start[0], start[1], start[2], along[0], along[1], along[2]
    );
    brep_with(planes, edge, &line)
}

/// One case: a Body of a sketch, a seed box, and the feature `Run`.
struct Case<'a> {
    kind: &'a str,
    properties: String,
    /// The stored shapes, by object.
    shapes: Vec<(&'a str, String)>,
}

impl Case<'_> {
    fn decode(&self) -> DecodeResult {
        let mut geometry = String::new();
        for (index, ([x0, y0, x1, y1], construction)) in LINES.iter().enumerate() {
            write!(
                geometry,
                r#"<Geometry type="Part::GeomLineSegment" id="{}"><LineSegment StartX="{x0}" StartY="{y0}" StartZ="0" EndX="{x1}" EndY="{y1}" EndZ="0"/><Construction value="{}"/></Geometry>"#,
                index + 1,
                i32::from(*construction)
            )
            .expect("write a sketch line");
        }
        let shape = |object: &str| {
            if self.shapes.iter().any(|(held, _)| *held == object) {
                format!(
                    r#"<Property name="Shape" type="Part::PropertyPartShape"><Part file="{object}.Shape.brp"/></Property>"#
                )
            } else {
                String::new()
            }
        };
        let object = |name: &str, properties: String| {
            format!(
                r#"<Object name="{name}"><Properties Count="{}">{properties}</Properties></Object>"#,
                properties.matches("<Property ").count()
            )
        };
        let objects = [
            object(
                "Sketch",
                format!(
                    r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="{}">{geometry}</GeometryList></Property>{}"#,
                    LINES.len(),
                    shape("Sketch")
                ),
            ),
            object(
                "Seed",
                format!(
                    r#"<Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property>{}"#,
                    shape("Seed")
                ),
            ),
            object("Run", format!("{}{}", self.properties, shape("Run"))),
            object(
                "Body",
                format!(
                    r#"<Property name="Group" type="App::PropertyLinkList"><LinkList count="3"><Link value="Sketch"/><Link value="Seed"/><Link value="Run"/></LinkList></Property>{}"#,
                    shape("Body")
                ),
            ),
        ];
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="4"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/><Object type="Part::Box" name="Seed" id="2"/><Object type="{}" name="Run" id="3"/><Object type="PartDesign::Body" name="Body" id="4"/></Objects><ObjectData Count="4">{}</ObjectData></Document>"#,
            self.kind,
            objects.concat()
        );
        let files = self
            .shapes
            .iter()
            .map(|(object, brep)| (format!("{object}.Shape.brp"), brep))
            .collect::<Vec<_>>();
        let mut entries = vec![("Document.xml", document.as_bytes())];
        entries.extend(
            files
                .iter()
                .map(|(name, brep)| (name.as_str(), brep.as_bytes())),
        );
        FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&entries)),
                &DecodeOptions::default(),
            )
            .expect("decode the case")
    }
}

fn link(name: &str, object: &str, sub: &str) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyLinkSub"><LinkSub value="{object}" count="1"><Sub value="{sub}"/></LinkSub></Property>"#
    )
}

const ORIGINALS: &str = r#"<Property name="Originals" type="App::PropertyLinkList"><LinkList count="1"><Link value="Seed"/></LinkList></Property>"#;

/// A pattern of two instances whose axis link is `object`.`sub`.
fn pattern<'a>(kind: &'a str, object: &str, sub: &str, shapes: Vec<(&'a str, String)>) -> Case<'a> {
    let (carrier, extent) = match kind {
        "PartDesign::LinearPattern" => (
            "Direction",
            r#"<Property name="Length" type="App::PropertyLength"><Float value="8"/></Property>"#,
        ),
        "PartDesign::PolarPattern" => (
            "Axis",
            r#"<Property name="Angle" type="App::PropertyAngle"><Float value="90"/></Property>"#,
        ),
        _ => ("MirrorPlane", ""),
    };
    let count = if extent.is_empty() {
        ""
    } else {
        r#"<Property name="Occurrences" type="App::PropertyInteger"><Integer value="2"/></Property>"#
    };
    Case {
        kind,
        properties: format!("{ORIGINALS}{}{extent}{count}", link(carrier, object, sub)),
        shapes,
    }
}

/// The shapes of a pattern that adds the planes `added` to its seed.
fn copied(added: &[Plane]) -> Vec<(&'static str, String)> {
    let result = [&SEED[..], added].concat();
    vec![
        ("Seed", brep(&SEED, EDGE)),
        ("Run", brep(&result, EDGE)),
        ("Body", brep(&result, EDGE)),
    ]
}

fn operation(result: &DecodeResult) -> &FeatureOperation {
    &result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Run"))
        .expect("the feature")
        .definition
        .operation
}

/// The input of the axis of `Run`, and its resolved origin and direction. A
/// run has no origin, and the direction of a mirror is the normal of its plane.
fn axis(result: &DecodeResult) -> (ConstructionInput, Option<(Option<Point3>, Vector3)>) {
    match operation(result) {
        FeatureOperation::Revolve(revolve) => {
            let axis = revolve.axis.as_ref().expect("an axis");
            let resolved = axis.resolved.as_ref();
            (
                axis.inputs[0].clone(),
                resolved.map(|axis| (Some(axis.origin.get()), *axis.direction.as_raw())),
            )
        }
        FeatureOperation::Pattern(pattern) => match &pattern.layout {
            PatternLayout::Linear(layout) => {
                let direction = &layout.first.direction;
                (
                    direction.inputs[0].clone(),
                    direction.resolved.map(|axis| (None, *axis.as_raw())),
                )
            }
            PatternLayout::Circular(layout) => (
                layout.axis.inputs[0].clone(),
                layout
                    .axis
                    .resolved
                    .as_ref()
                    .map(|axis| (Some(axis.origin.get()), *axis.direction.as_raw())),
            ),
            PatternLayout::Mirror(layout) => (
                layout.plane.inputs[0].clone(),
                layout
                    .plane
                    .resolved
                    .as_ref()
                    .map(|plane| (Some(plane.origin.get()), *plane.normal.as_raw())),
            ),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

fn only_pick(input: &ConstructionInput) -> &Picked {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("{input:?}")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("{selection:?}")
    };
    let [pick] = picks.as_slice() else {
        panic!("{picks:?}")
    };
    pick
}

/// The number of the sketch record that `input` picks, and `None` for a pick
/// that is no sketch entity. The pick keeps the stored name `sub`.
fn picked_record(input: &ConstructionInput, sub: &str) -> Option<usize> {
    let pick = only_pick(input);
    assert!(
        matches!(&pick.native.as_ref().expect("a stored name").value, NativeNameValue::Text(name) if name.as_str() == sub),
        "{pick:?}"
    );
    match &pick.target {
        PickTarget::SketchEntity(entity) => entity.as_str().rsplit(':').next()?.parse().ok(),
        _ => None,
    }
}

fn messages<'a>(result: &'a DecodeResult, code: &str) -> Vec<&'a str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

fn assert_vector(read: Vector3, expected: [f64; 3]) {
    let [x, y, z] = expected;
    let off = Vector3::new(read.x - x, read.y - y, read.z - z);
    assert!(off.norm() < EPS_AXIS, "{read:?} is not {expected:?}");
}

#[test]
fn a_construction_line_that_is_not_the_first_is_the_assumed_axis_of_a_pattern() {
    for (kind, direction) in [
        ("PartDesign::LinearPattern", [1.0, 0.0, 0.0]),
        ("PartDesign::PolarPattern", [1.0, 0.0, 0.0]),
        ("PartDesign::Mirrored", [0.0, 1.0, 0.0]),
    ] {
        let result = pattern(kind, "Sketch", "Axis1", Vec::new()).decode();
        assert_valid_document(result.ir());
        let (input, resolved) = axis(&result);
        assert_eq!(picked_record(&input, "Axis1"), Some(4), "{kind}");
        let (origin, read) = resolved.expect("a resolved axis");
        assert_vector(read, direction);
        if let Some(origin) = origin {
            assert_eq!(origin, Point3::new(0.0, 20.0, 0.0), "{kind}");
        }
        let assumed = messages(&result, ASSUMED);
        assert_eq!(assumed.len(), 1, "{kind}: {assumed:?}");
        assert!(assumed[0].contains("AxisN is read as construction line N"));
        // A mirror is the same for both directions of its line.
        assert_eq!(
            assumed[0].contains("stored start"),
            kind != "PartDesign::Mirrored",
            "{kind}"
        );
    }
}

#[test]
fn the_stored_copies_prove_the_line_of_a_pattern() {
    // The copies of the seed about record 4, along +X at y = 20.
    let turned = [
        [[0.0, 18.0, 0.0], [0.0, 1.0, 0.0]],
        [[0.0, 0.0, -17.0], [0.0, 0.0, 1.0]],
    ];
    // The copies about the same line, turned the other way.
    let turned_back = [
        [[0.0, 22.0, 0.0], [0.0, 1.0, 0.0]],
        [[0.0, 0.0, 17.0], [0.0, 0.0, 1.0]],
    ];
    let mirrored = [[[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]];
    let polar = "PartDesign::PolarPattern";
    for (kind, sub, added, record, direction, opposite) in [
        (polar, "Axis1", &turned[..], 4, [1.0, 0.0, 0.0], None),
        // The number names record 2 and the copies show record 4.
        (polar, "Axis0", &turned[..], 4, [1.0, 0.0, 0.0], None),
        (
            polar,
            "Axis1",
            &turned_back[..],
            4,
            [-1.0, 0.0, 0.0],
            Some(true),
        ),
        (
            "PartDesign::Mirrored",
            "Axis0",
            &mirrored[..],
            2,
            [-1.0, 0.0, 0.0],
            None,
        ),
    ] {
        let result = pattern(kind, "Sketch", sub, copied(added)).decode();
        let (input, resolved) = axis(&result);
        assert_eq!(picked_record(&input, sub), Some(record), "{kind} {sub}");
        assert_eq!(input.reversed, opposite, "{kind} {sub}");
        assert_vector(resolved.expect("a resolved axis").1, direction);
        assert!(messages(&result, ASSUMED).is_empty(), "{kind} {sub}");
    }
}

#[test]
fn copies_along_parallel_lines_prove_the_direction_and_not_the_line() {
    let run = [[[9.0, 0.0, 0.0], [1.0, 0.0, 0.0]]];
    let kind = "PartDesign::LinearPattern";
    let result = pattern(kind, "Sketch", "Axis1", copied(&run)).decode();
    let (input, resolved) = axis(&result);
    assert_eq!(picked_record(&input, "Axis1"), Some(4));
    assert_vector(resolved.expect("a direction").1, [1.0, 0.0, 0.0]);
    let assumed = messages(&result, ASSUMED);
    assert_eq!(assumed.len(), 1, "{assumed:?}");
    assert!(!assumed[0].contains("stored start"), "{assumed:?}");
}

#[test]
fn copies_that_contradict_the_line_leave_it_unread() {
    // Three parallel lines agree with the copies, and the named line does not.
    let run = [[[9.0, 0.0, 0.0], [1.0, 0.0, 0.0]]];
    let linear = "PartDesign::LinearPattern";
    let result = pattern(linear, "Sketch", "Axis0", copied(&run)).decode();
    let (input, resolved) = axis(&result);
    assert!(resolved.is_none(), "{resolved:?}");
    assert_eq!(picked_record(&input, "Axis0"), None);
    assert!(messages(&result, NOT_TRANSFERRED)
        .iter()
        .any(|message| message.contains("pattern direction")));

    let strange = [[[99.0, 0.0, 0.0], [1.0, 0.0, 0.0]]];
    let mirrored = "PartDesign::Mirrored";
    let result = pattern(mirrored, "Sketch", "Axis0", copied(&strange)).decode();
    let (input, resolved) = axis(&result);
    assert!(resolved.is_none(), "{resolved:?}");
    assert_eq!(picked_record(&input, "Axis0"), None);
    assert!(messages(&result, NOT_TRANSFERRED)
        .iter()
        .any(|message| message.contains("axis line selection")));

    let polar = "PartDesign::PolarPattern";
    let result = pattern(polar, "Sketch", "Axis1", copied(&strange)).decode();
    assert!(matches!(
        operation(&result),
        FeatureOperation::Native { .. }
    ));
}

#[test]
fn the_stored_axis_of_a_revolution_proves_its_line() {
    let vector = |name: &str, [x, y, z]: [f64; 3]| {
        format!(
            r#"<Property name="{name}" type="App::PropertyVector"><PropertyVector valueX="{x}" valueY="{y}" valueZ="{z}"/></Property>"#
        )
    };
    for kind in ["PartDesign::Revolution", "PartDesign::Groove"] {
        for (base, along, reversed, record, opposite) in [
            ([4.0, 20.0, 0.0], [1.0, 0.0, 0.0], false, Some(4), None),
            (
                [4.0, 20.0, 0.0],
                [-1.0, 0.0, 0.0],
                false,
                Some(4),
                Some(true),
            ),
            ([4.0, 20.0, 0.0], [1.0, 0.0, 0.0], true, Some(4), Some(true)),
            // The stored axis is on the first construction line.
            ([0.0, 7.0, 0.0], [0.0, 1.0, 0.0], false, Some(2), None),
            // It is on no line of the sketch.
            ([0.0, 7.0, 0.0], [0.0, 0.0, 1.0], false, None, None),
        ] {
            let case = Case {
                kind,
                properties: format!(
                    r#"<Property name="Profile" type="App::PropertyLink"><Link value="Sketch"/></Property>{}{}<Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property><Property name="Angle" type="App::PropertyAngle"><Float value="180"/></Property><Property name="Reversed" type="App::PropertyBool"><Bool value="{reversed}"/></Property>{}"#,
                    vector("Base", base),
                    vector("Axis", along),
                    link("ReferenceAxis", "Sketch", "Axis1")
                ),
                shapes: Vec::new(),
            };
            let result = case.decode();
            assert_valid_document(result.ir());
            let (input, resolved) = axis(&result);
            assert_eq!(picked_record(&input, "Axis1"), record, "{kind} {base:?}");
            assert_eq!(input.reversed, opposite, "{kind} {base:?} {along:?}");
            let sign = if reversed { -1.0 } else { 1.0 };
            let (origin, direction) = resolved.expect("the stored axis");
            assert_vector(direction, along.map(|part| sign * part));
            assert_eq!(origin, Some(Point3::new(base[0], base[1], base[2])));
            assert!(messages(&result, ASSUMED).is_empty());
            assert_eq!(
                messages(&result, NOT_TRANSFERRED)
                    .iter()
                    .any(|message| message.contains("axis line selection")),
                record.is_none(),
                "{kind} {base:?}"
            );
        }
    }
}

#[test]
fn a_straight_edge_is_the_axis_of_a_pattern() {
    let upward = [[7.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let seed = |shape: String| vec![("Seed", shape)];
    let linear = "PartDesign::LinearPattern";
    let result = pattern(linear, "Seed", "Edge1", seed(brep(&SEED, upward))).decode();
    let (input, resolved) = axis(&result);
    assert_eq!(picked_record(&input, "Edge1"), None);
    assert_vector(resolved.expect("a direction").1, [0.0, 0.0, 1.0]);
    let assumed = messages(&result, ASSUMED);
    assert_eq!(assumed.len(), 1, "{assumed:?}");
    assert!(!assumed[0].contains("AxisN"), "{assumed:?}");

    // The plane z = 2 is copied to z = 10.
    let result_planes = [&SEED[..], &[[[0.0, 0.0, 10.0], [0.0, 0.0, 1.0]]]].concat();
    let shapes = vec![
        ("Seed", brep(&SEED, upward)),
        ("Run", brep(&result_planes, EDGE)),
        ("Body", brep(&result_planes, EDGE)),
    ];
    let result = pattern(linear, "Seed", "Edge1", shapes).decode();
    assert_vector(axis(&result).1.expect("a direction").1, [0.0, 0.0, 1.0]);
    assert!(messages(&result, ASSUMED).is_empty());

    let polar = "PartDesign::PolarPattern";
    let result = pattern(polar, "Seed", "Edge1", seed(brep(&SEED, upward))).decode();
    let (origin, direction) = axis(&result).1.expect("an axis");
    assert_eq!(origin, Some(Point3::new(7.0, 0.0, 0.0)));
    assert_vector(direction, [0.0, 0.0, 1.0]);
}

#[test]
fn an_edge_of_a_sketch_is_the_drawn_line_it_lies_on() {
    let edge = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let shapes = vec![("Sketch", brep(&[Z2], edge))];
    let result = pattern("PartDesign::LinearPattern", "Sketch", "Edge1", shapes).decode();
    let (input, resolved) = axis(&result);
    assert_eq!(picked_record(&input, "Edge1"), Some(1));
    assert_vector(resolved.expect("a direction").1, [1.0, 0.0, 0.0]);
}

#[test]
fn a_selection_with_no_line_stays_unread() {
    let circle = brep_with(&SEED, EDGE, "2 0 0 0 0 0 1 1 0 0 0 1 0 5");
    let unread = [
        // A circle, an edge that the shape does not hold, and a later state.
        ("Seed", "Edge1", vec![("Seed", circle)]),
        ("Seed", "Edge9", vec![("Seed", brep(&SEED, EDGE))]),
        ("Body", "Edge1", vec![("Body", brep(&SEED, EDGE))]),
        // The sketch has three construction lines.
        ("Sketch", "Axis3", Vec::new()),
        ("Seed", "Axis0", Vec::new()),
    ];
    for (object, sub, shapes) in unread {
        let result = pattern("PartDesign::LinearPattern", object, sub, shapes).decode();
        let (_, resolved) = axis(&result);
        assert!(resolved.is_none(), "{object}.{sub}: {resolved:?}");
        assert!(
            messages(&result, NOT_TRANSFERRED)
                .iter()
                .any(|message| message.contains("pattern direction")),
            "{object}.{sub}"
        );
        assert!(messages(&result, ASSUMED).is_empty(), "{object}.{sub}");
    }
}

#[test]
fn a_mirror_plane_is_not_read_from_an_edge() {
    let shapes = vec![("Sketch", brep(&[Z2], EDGE))];
    let result = pattern("PartDesign::Mirrored", "Sketch", "Edge1", shapes).decode();
    let (input, resolved) = axis(&result);
    assert!(resolved.is_none(), "{resolved:?}");
    assert_eq!(picked_record(&input, "Edge1"), None);
    assert!(messages(&result, NOT_TRANSFERRED)
        .iter()
        .any(|message| message.contains("axis line selection")));
}
