// SPDX-License-Identifier: Apache-2.0
//! Axes that a link takes from a sketch line or from an edge.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::{ConstructionInput, InputReference, Relation};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks};
use cadmpeg_ir::math::{Point3, Vector3};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::test_support::test_archive::{assert_valid_document, decode_entries};
use crate::test_support::{cached_full_decode, feature_of, link_list_property};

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
                    "{}{}",
                    link_list_property("Group", &["Sketch", "Seed", "Run"]),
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
        decode_entries(&entries).expect("decode the case")
    }
}

fn link(name: &str, object: &str, sub: &str) -> String {
    format!(
        r#"<Property name="{name}" type="App::PropertyLinkSub"><LinkSub value="{object}" count="1"><Sub value="{sub}"/></LinkSub></Property>"#
    )
}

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
        properties: format!(
            "{}{}{extent}{count}",
            link_list_property("Originals", &["Seed"]),
            link(carrier, object, sub)
        ),
        shapes,
    }
}

fn operation<'a>(result: &'a DecodeResult, name: &str) -> &'a FeatureOperation {
    &feature_of(result.ir(), name).definition.operation
}

/// A resolved origin, where the layout has one, and direction.
type Resolved = (Option<Point3>, Vector3);

/// The input of the axis of the feature `name`, and its resolved origin and
/// direction. A linear run has no origin, and the direction of a mirror is the
/// normal of its plane.
fn axis(result: &DecodeResult, name: &str) -> (ConstructionInput, Option<Resolved>) {
    match operation(result, name) {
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
fn a_construction_line_that_is_not_the_first_is_the_axis_of_a_pattern() {
    for (kind, direction) in [
        ("PartDesign::LinearPattern", [1.0, 0.0, 0.0]),
        ("PartDesign::PolarPattern", [1.0, 0.0, 0.0]),
        ("PartDesign::Mirrored", [0.0, 1.0, 0.0]),
    ] {
        let result = pattern(kind, "Sketch", "Axis1", Vec::new()).decode();
        assert_valid_document(result.ir());
        let (input, resolved) = axis(&result, "Run");
        assert_eq!(picked_record(&input, "Axis1"), Some(4), "{kind}");
        let (origin, read) = resolved.expect("a resolved axis");
        assert_vector(read, direction);
        if let Some(origin) = origin {
            assert_eq!(origin, Point3::new(0.0, 20.0, 0.0), "{kind}");
        }
        assert!(messages(&result, ASSUMED).is_empty(), "{kind}");
        assert!(messages(&result, NOT_TRANSFERRED).is_empty(), "{kind}");
    }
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
            // The stored axis is on another line than the named one.
            ([0.0, 7.0, 0.0], [0.0, 1.0, 0.0], false, None, None),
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
            let (input, resolved) = axis(&result, "Run");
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
    let seed = || vec![("Seed", brep(&SEED, upward))];
    let linear = "PartDesign::LinearPattern";
    let result = pattern(linear, "Seed", "Edge1", seed()).decode();
    let (input, resolved) = axis(&result, "Run");
    assert_eq!(picked_record(&input, "Edge1"), None);
    assert_vector(resolved.expect("a direction").1, [0.0, 0.0, 1.0]);
    assert!(messages(&result, ASSUMED).is_empty());

    let polar = "PartDesign::PolarPattern";
    let result = pattern(polar, "Seed", "Edge1", seed()).decode();
    let (origin, direction) = axis(&result, "Run").1.expect("an axis");
    assert_eq!(origin, Some(Point3::new(7.0, 0.0, 0.0)));
    assert_vector(direction, [0.0, 0.0, 1.0]);
}

/// The relation that `input` states to the line it selects.
fn relation(input: &ConstructionInput) -> Option<Relation> {
    input.role.as_ref().map(|role| role.relation.clone())
}

/// A circle of radius 5 about +Z through the origin.
const CIRCLE: &str = "2 0 0 0 0 0 1 1 0 0 0 1 0 5";

#[test]
fn a_circle_edge_is_the_axis_of_a_polar_pattern_only() {
    let seed = || vec![("Seed", brep_with(&SEED, EDGE, CIRCLE))];
    let polar = "PartDesign::PolarPattern";
    let result = pattern(polar, "Seed", "Edge1", seed()).decode();
    let (input, resolved) = axis(&result, "Run");
    assert_eq!(relation(&input), Some(Relation::AxisOf));
    let (origin, direction) = resolved.expect("an axis");
    assert_eq!(origin, Some(Point3::new(0.0, 0.0, 0.0)));
    assert_vector(direction, [0.0, 0.0, 1.0]);

    let linear = "PartDesign::LinearPattern";
    let result = pattern(linear, "Seed", "Edge1", seed()).decode();
    assert!(axis(&result, "Run").1.is_none());
}

#[test]
fn an_edge_of_a_sketch_is_the_drawn_line_it_lies_on() {
    let edge = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let shapes = vec![("Sketch", brep(&[Z2], edge))];
    let result = pattern("PartDesign::LinearPattern", "Sketch", "Edge1", shapes).decode();
    let (input, resolved) = axis(&result, "Run");
    assert_eq!(picked_record(&input, "Edge1"), Some(1));
    assert_vector(resolved.expect("a direction").1, [1.0, 0.0, 0.0]);
}

#[test]
fn a_selection_with_no_line_stays_unread() {
    let unread = [
        // An edge that the shape does not hold, and a later state.
        ("Seed", "Edge9", vec![("Seed", brep(&SEED, EDGE))]),
        ("Body", "Edge1", vec![("Body", brep(&SEED, EDGE))]),
        // The sketch has three construction lines.
        ("Sketch", "Axis3", Vec::new()),
        ("Seed", "Axis0", Vec::new()),
    ];
    for (object, sub, shapes) in unread {
        let result = pattern("PartDesign::LinearPattern", object, sub, shapes).decode();
        let (_, resolved) = axis(&result, "Run");
        assert!(resolved.is_none(), "{object}.{sub}: {resolved:?}");
        assert!(
            messages(&result, NOT_TRANSFERRED)
                .iter()
                .any(|message| message.contains("pattern direction")),
            "{object}.{sub}"
        );
    }
}

#[test]
fn a_mirror_plane_is_not_read_from_an_edge() {
    let shapes = vec![("Sketch", brep(&[Z2], EDGE))];
    let result = pattern("PartDesign::Mirrored", "Sketch", "Edge1", shapes).decode();
    let (input, resolved) = axis(&result, "Run");
    assert!(resolved.is_none(), "{resolved:?}");
    assert_eq!(picked_record(&input, "Edge1"), None);
    assert!(messages(&result, NOT_TRANSFERRED)
        .iter()
        .any(|message| message.contains("axis line selection")));
}

#[test]
fn a_draft_pull_along_a_selected_line_states_that_the_reading_is_assumed() {
    let case = Case {
        kind: "PartDesign::Draft",
        properties: format!(
            r#"{}{}{}<Property name="Angle" type="App::PropertyAngle"><Float value="5"/></Property>"#,
            link("Base", "Seed", "Face1"),
            link("NeutralPlane", "Seed", "Face2"),
            link("PullDirection", "Sketch", "Axis1")
        ),
        shapes: Vec::new(),
    };
    let result = case.decode();
    assert_valid_document(result.ir());
    let assumed = messages(&result, ASSUMED);
    assert_eq!(assumed.len(), 1, "{assumed:?}");
}

/// The decoded fixture with these `bytes`.
fn fixture(bytes: &[u8]) -> Arc<DecodeResult> {
    cached_full_decode(bytes).expect("decode the fixture")
}

/// The start and the length along each axis of the construction lines A, B,
/// and C of the fixture sketches.
const AUTHORED: [([f64; 2], [f64; 2]); 3] = [
    ([-9.0, -3.0], [15.0, 8.0]),
    ([-2.0, -6.0], [5.0, 13.0]),
    ([-8.0, 4.0], [17.0, -6.0]),
];

/// The sketch records of A, B, and C: in a sketch with its drawn lines, and in
/// a sketch with a profile instead.
const RECORDS: [usize; 3] = [2, 7, 8];
const PROFILE_RECORDS: [usize; 3] = [1, 5, 6];

fn along(number: usize) -> [f64; 3] {
    let [u, v] = AUTHORED[number].1;
    let length = u.hypot(v);
    [u / length, v / length, 0.0]
}

/// Asserts the pick and the resolved axis of the feature `name`.
#[track_caller]
fn assert_axis(
    result: &DecodeResult,
    name: &str,
    (sub, record): (&str, Option<usize>),
    origin: Option<[f64; 3]>,
    direction: [f64; 3],
) {
    let (input, resolved) = axis(result, name);
    assert_eq!(picked_record(&input, sub), record, "{name}");
    let (read_origin, read) = resolved.unwrap_or_else(|| panic!("{name}: no axis"));
    assert_vector(read, direction);
    if let (Some(read), Some([x, y, z])) = (read_origin, origin) {
        assert_vector(Vector3::new(read.x, read.y, read.z), [x, y, z]);
    }
}

#[test]
fn the_fixtures_count_construction_lines_from_zero_in_stored_order() {
    let polar = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_polar.FCStd"
    ));
    let linear = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_linear.FCStd"
    ));
    let mirrored = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_mirrored.FCStd"
    ));
    let turns = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_turns.FCStd"
    ));
    let origin = |number: usize| {
        let [x, y] = AUTHORED[number].0;
        Some([x, y, 0.0])
    };
    for (result, name, sub, number, records) in [
        (&polar, "PolarPattern1", "Axis1", 1, RECORDS),
        (&linear, "LinearPattern2", "Axis2", 2, RECORDS),
        (&turns, "Revolution1", "Axis1", 1, PROFILE_RECORDS),
        (&turns, "Groove2", "Axis2", 2, PROFILE_RECORDS),
    ] {
        let pick = (sub, Some(records[number]));
        assert_axis(result, name, pick, origin(number), along(number));
    }
    // The plane holds the line and the sketch normal.
    let [u, v, _] = along(0);
    let pick = ("Axis0", Some(RECORDS[0]));
    assert_axis(&mirrored, "Mirrored0", pick, origin(0), [-v, u, 0.0]);
    for result in [&polar, &linear, &mirrored, &turns] {
        assert!(messages(result, ASSUMED).is_empty());
    }
}

#[test]
fn the_fixtures_read_a_second_direction_a_stage_and_a_helix() {
    let result = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_grid.FCStd"
    ));
    let FeatureOperation::Pattern(grid) = operation(&result, "LinearGrid") else {
        panic!("a pattern")
    };
    let PatternLayout::Linear(layout) = &grid.layout else {
        panic!("{:?}", grid.layout)
    };
    let second = &layout.second.as_ref().expect("a second run").direction;
    assert_eq!(picked_record(&second.inputs[0], "Axis2"), Some(RECORDS[2]));
    assert_vector(*second.resolved.expect("a direction").as_raw(), along(2));

    let result = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_stage.FCStd"
    ));
    let FeatureOperation::Pattern(multi) = operation(&result, "Multi") else {
        panic!("a pattern")
    };
    // A transformation of one stage states the layout of that stage.
    let PatternLayout::Linear(stage) = &multi.layout else {
        panic!("{:?}", multi.layout)
    };
    let direction = &stage.first.direction;
    assert_eq!(
        picked_record(&direction.inputs[0], "Axis1"),
        Some(RECORDS[1])
    );
    assert_vector(*direction.resolved.expect("a direction").as_raw(), along(1));

    let result = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_turns.FCStd"
    ));
    let FeatureOperation::HelicalSweep(helix) = operation(&result, "Helix") else {
        panic!("a helical sweep")
    };
    let placement = &helix.helix.placement;
    let record = picked_record(&placement.inputs[0], "Axis1");
    assert_eq!(record, Some(PROFILE_RECORDS[1]));
}

#[test]
fn the_fixtures_read_an_edge_along_its_stored_curve() {
    let linear = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/edge_axis_linear.FCStd"
    ));
    let polar = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/edge_axis_polar.FCStd"
    ));
    for (result, name, sub, y) in [
        (&linear, "LinearPatternForwardEdge", "Edge1", -7.0),
        (&polar, "PolarPatternReversedEdge", "Edge3", 8.0),
    ] {
        let origin = Some([-10.0, y, -12.0]);
        assert_axis(result, name, (sub, None), origin, [0.0, 0.0, 1.0]);
    }
    let [u, v] = [5.0_f64, 2.0];
    let length = u.hypot(v);
    let direction = [u / length, v / length, 0.0];
    let pick = ("Edge1", Some(1));
    let result = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/sketch_axis_edge.FCStd"
    ));
    assert_axis(&result, "LinearPatternSketchEdge", pick, None, direction);
}

#[test]
fn the_fixtures_turn_about_the_axis_of_a_circle_edge() {
    let forward = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/circle_axis_forward.FCStd"
    ));
    let reversed = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/circle_axis_reversed.FCStd"
    ));
    let polar = fixture(include_bytes!(
        "../../../../../corpus/freecad_fcstd/fixtures/edge_axis_polar.FCStd"
    ));
    let (sine, cosine) = 10.0_f64.to_radians().sin_cos();
    for (result, name, sub, height) in [
        (&forward, "PolarForwardCircle", "Edge2", 0.0),
        (&reversed, "PolarReversedCircle", "Edge3", 6.0),
    ] {
        // The disk turns by 10 degrees about X at (3, 2, 0).
        let center = [3.0, 2.0 - height * sine, height * cosine];
        assert_axis(
            result,
            name,
            (sub, None),
            Some(center),
            [0.0, -sine, cosine],
        );
        let (input, _) = axis(result, name);
        assert_eq!(relation(&input), Some(Relation::AxisOf), "{name}");
    }
    let (input, _) = axis(&polar, "PolarPatternReversedEdge");
    assert_eq!(relation(&input), Some(Relation::Coincident));
}
