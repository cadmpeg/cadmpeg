// SPDX-License-Identifier: Apache-2.0
//! Draft `ShapeString` texts that a `PartDesign` step takes as its profile.

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, PlanarCurve, SketchEntity, SketchLoop, SketchPlane,
};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::{Angle, Length};

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

/// One curve of a loop, from its start to the start of the next one. A curve
/// with a middle pole is a spline of degree 2.
type Side = ([f64; 2], Option<[f64; 2]>);

/// The text of a shape of flat faces, each a group of loops. The outer loop of
/// a face is not necessarily the first. The faces are at `height` over the
/// plane of the text.
fn brep(faces: &[&[&[Side]]], height: f64) -> String {
    let mut curves = Vec::new();
    // Each shape, and the shapes it uses by their position from one.
    let mut shapes = Vec::<(String, Vec<usize>)>::new();
    let mut made_faces = Vec::new();
    for face in faces {
        let mut wires = Vec::new();
        for ring in *face {
            let first = shapes.len() + 1;
            for ([x, y], _) in *ring {
                shapes.push((
                    format!("Ve\n0.0000001\n{x} {y} {height}\n0 0\n\n0101101\n"),
                    Vec::new(),
                ));
            }
            let mut edges = Vec::new();
            for (index, (start, middle)) in ring.iter().enumerate() {
                let next = (index + 1) % ring.len();
                let end = ring[next].0;
                let last = if let Some([x, y]) = middle {
                    curves.push(format!(
                        "7 0 0  2 3 2  {} {} {height}  {} {} {height}  {} {} {height}\n 0 3 1 3",
                        start[0], start[1], x, y, end[0], end[1]
                    ));
                    1.0
                } else {
                    let (x, y) = (end[0] - start[0], end[1] - start[1]);
                    let length = f64::hypot(x, y);
                    curves.push(format!(
                        "1 {} {} {height} {} {} 0",
                        start[0],
                        start[1],
                        x / length,
                        y / length
                    ));
                    length
                };
                shapes.push((
                    format!(
                        "Ed\n 0.0000001 1 1 0\n1  {} 0 0 {last}\n0\n\n0101000\n",
                        curves.len()
                    ),
                    vec![first + index, first + next],
                ));
                edges.push(shapes.len());
            }
            shapes.push(("Wi\n\n0101100\n".to_owned(), edges));
            wires.push(shapes.len());
        }
        shapes.push(("Fa\n0  0.0000001 1 0\n\n0101000\n".to_owned(), wires));
        made_faces.push(shapes.len());
    }
    shapes.push(("Co\n\n1100000\n".to_owned(), made_faces));
    let total = shapes.len();
    // The root has the location of the object's placement.
    let mut out = format!(
        "\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 1\n1\n1 0 0 3\n0 1 0 4\n0 0 1 5\nCurve2ds 0\nCurves {}\n{}\n\
         Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n1 0 0 {height} 0 0 1 1 0 0 0 1 0\n\
         Triangulations 0\n\nTShapes {total}\n",
        curves.len(),
        curves.join("\n"),
    );
    for (body, uses) in &shapes {
        out.push_str(body);
        for (index, used) in uses.iter().enumerate() {
            let sign = if body.starts_with("Ed") && index == 1 {
                '-'
            } else {
                '+'
            };
            write!(out, "{sign}{} 0 ", total + 1 - used).unwrap();
        }
        out.push_str("*\n");
    }
    out.push_str("\n+1 1\n");
    out
}

fn square(x: f64, y: f64, size: f64) -> [Side; 4] {
    [
        ([x, y], None),
        ([x + size, y], None),
        ([x + size, y + size], None),
        ([x, y + size], None),
    ]
}

/// Two letters: a square with one spline side and a square hole, whose hole is
/// stored first, and a plain square.
fn letters() -> String {
    let hole = square(3.0, 3.0, 2.0);
    let mut outer = square(0.0, 0.0, 10.0);
    outer[1].1 = Some([12.0, 5.0]);
    let second = square(20.0, 0.0, 5.0);
    brep(&[&[&hole, &outer], &[&second]], 0.0)
}

/// A Body that holds the text `Label` and the pad `Raised` of it. The members
/// are in the order `members`.
fn body_document(members: [&str; 2]) -> String {
    let [first, second] = members;
    format!(
        r#"<?xml version="1.0"?><Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Part2DObjectPython" name="Label"/><Object type="PartDesign::Pad" name="Raised"/><Object type="PartDesign::Body" name="Body"/></Objects>
<ObjectData Count="3">
<Object name="Label"><Properties Count="4"><Property name="Proxy" type="App::PropertyPythonObject"><Python value="" encoded="yes" module="draftobjects.shapestring" class="ShapeString"/></Property><Property name="String" type="App::PropertyString"><String value="OI"/></Property><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="3" Py="4" Pz="5" Q0="0" Q1="0" Q2="0" Q3="1"/></Property><Property name="Shape" type="Part::PropertyPartShape"><Part file="Label.brp"/></Property></Properties></Object>
<Object name="Raised"><Properties Count="5"><Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Label" count="0"/></Property><Property name="ReferenceAxis" type="App::PropertyLinkSub"><LinkSub value="Label" count="1"><Sub value="N_Axis"/></LinkSub></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property></Properties></Object>
<Object name="Body"><Properties Count="2"><Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="{first}"/><Link value="{second}"/></LinkList></Property><Property name="Tip" type="App::PropertyLink"><Link value="Raised"/></Property></Properties></Object>
</ObjectData></Document>"#
    )
}

fn decode(document: &str, shape: &str) -> cadmpeg_ir::DecodeResult {
    FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document.as_bytes()),
                ("Label.brp", shape.as_bytes()),
            ])),
            &DecodeOptions::default(),
        )
        .expect("a document with a text profile decodes")
}

/// The messages of the losses of `code`.
fn messages(result: &cadmpeg_ir::DecodeResult, code: FreecadLossCode) -> Vec<&str> {
    let code = code.note("").code;
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

fn operation<'a>(ir: &'a CadIr, name: &str) -> &'a FeatureOperation {
    let id = format!("fcstd:design:feature#{name}");
    &ir.design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .expect("the object has a feature")
        .definition
        .operation
}

#[test]
fn a_text_profile_is_a_sketch_with_one_region_per_face() {
    let result = decode(&body_document(["Label", "Raised"]), &letters());
    let ir = result.ir();
    assert_valid_document(ir);

    let FeatureOperation::Sketch(id) = operation(ir, "Label") else {
        panic!("the text is a sketch");
    };
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch");
    };
    assert_eq!(&sketch.id, id);
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("the sketch is placed");
    };
    let frame = plane.resolved.as_ref().expect("the frame is resolved");
    assert_eq!(
        [frame.origin.x, frame.origin.y, frame.origin.z],
        [3.0, 4.0, 5.0]
    );

    assert_eq!(ir.design.sketch_entities.len(), 12);
    let splines = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Nurbs(_))
            )
        })
        .count();
    assert_eq!(splines, 1);

    // Each loop states the square it is, by the lowest corner of its lines.
    let corner = |index: usize| {
        let SketchLoop::Boundary(uses) = &sketch.loops[index] else {
            panic!("the loop is stated");
        };
        uses.iter()
            .filter_map(|boundary| {
                let entity: &SketchEntity<_> = ir
                    .design
                    .sketch_entities
                    .iter()
                    .find(|entity| entity.id == boundary.entity)?;
                match &entity.definition {
                    EntityDefinition::Free(PlanarCurve::Line { start, .. }) => {
                        Some([start.u, start.v])
                    }
                    _ => None,
                }
            })
            .min_by(|a, b| (a[0] + a[1]).total_cmp(&(b[0] + b[1])))
            .expect("the loop has a line")
    };
    assert_eq!(
        [corner(0), corner(1), corner(2)],
        [[0.0, 0.0], [3.0, 3.0], [20.0, 0.0]]
    );

    let FeatureOperation::Extrude(pad) = operation(ir, "Raised") else {
        panic!("the pad is an extrusion");
    };
    let Picks::Named(picks) = &pad.profile.picks else {
        panic!("the profile is stated");
    };
    let targets = picks
        .as_slice()
        .iter()
        .map(|pick| &pick.target)
        .collect::<Vec<_>>();
    let region = |outer, holes| PickTarget::SketchLoopRegion {
        sketch: id.clone(),
        outer,
        holes,
    };
    assert_eq!(targets, [&region(0, vec![1]), &region(2, Vec::new())]);

    let Some(ExtrudeDirection::Along { direction, .. }) = &pad.direction else {
        panic!("the pad has a reference axis");
    };
    let Some(InputReference::Picks(axis)) = &direction.inputs[0].reference else {
        panic!("the axis is a pick");
    };
    let Picks::Named(axis) = &axis.picks else {
        panic!("the axis is stated");
    };
    assert_eq!(
        axis.as_slice()
            .iter()
            .map(|pick| &pick.target)
            .collect::<Vec<_>>(),
        [&PickTarget::SketchFrame {
            sketch: id.clone(),
            entity: PrincipalEntity::ZAxis,
        }]
    );

    let stated = messages(&result, FreecadLossCode::DesignTextOutlineAsCurves);
    assert_eq!(stated.len(), 1);
    assert!(stated[0].contains("not editable as text"));
    assert!(messages(&result, FreecadLossCode::DesignTextOutlineUnstated).is_empty());
    assert!(messages(&result, FreecadLossCode::FeatureNativeKindRetained).is_empty());
}

#[test]
fn an_attachment_mode_of_a_text_with_no_support_is_stated_once() {
    let document = body_document(["Label", "Raised"]).replace(
        r#"<Object name="Label"><Properties Count="4">"#,
        r#"<Object name="Label"><Properties Count="5"><Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property>"#,
    );
    let result = decode(&document, &letters());
    let ir = result.ir();
    assert_valid_document(ir);
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch");
    };
    let key = cadmpeg_ir::codec_name!("fcstd:MapMode");
    let mode = NonBlankString::new("FlatFace").expect("a mode");
    assert_eq!(
        sketch.source_settings.get(&key),
        Some(&NativeOption::Text(Dimension::Literal(mode)))
    );
    assert!(!sketch.native_options.contains_key(&key));
    // The other values of the text are still native options.
    assert!(sketch
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("fcstd:String")));
    for note in messages(&result, FreecadLossCode::FeatureNativeValueOmitted) {
        assert!(!note.contains("MapMode"), "{note}");
    }
}

#[test]
fn a_text_with_no_certain_outline_stays_native_and_says_why() {
    let plain = square(0.0, 0.0, 10.0);
    let beside = square(20.0, 0.0, 5.0);
    let members = body_document(["Label", "Raised"]);
    let curved = {
        let mut side = plain;
        side[0].1 = Some([5.0, -2.0]);
        brep(&[&[&side]], 0.0)
    };
    for (document, shape, reason) in [
        (members.clone(), brep(&[&[&plain]], 1.0), "not in the plane"),
        (
            members.clone(),
            letters().replace("1 0 0 3\n", "1 0 0 3.5\n"),
            "not at its placement",
        ),
        (
            members.clone(),
            brep(&[&[&plain, &beside]], 0.0),
            "outer loop",
        ),
        (
            members.clone(),
            curved.replace("1  1 0 0 1\n", "1  1 0 0 0.5\n"),
            "not used from end to end",
        ),
        (
            body_document(["Raised", "Label"]),
            brep(&[&[&plain]], 0.0),
            "does not follow it",
        ),
    ] {
        let result = decode(&document, &shape);
        assert_valid_document(result.ir());
        let unstated = messages(&result, FreecadLossCode::DesignTextOutlineUnstated);
        assert_eq!(unstated.len(), 1, "{reason}");
        assert!(unstated[0].contains(reason), "{reason}: {}", unstated[0]);
        assert!(messages(&result, FreecadLossCode::DesignTextOutlineAsCurves).is_empty());
        assert_eq!(
            messages(&result, FreecadLossCode::FeatureNativeKindRetained).len(),
            1,
            "{reason}"
        );
        assert!(matches!(
            operation(result.ir(), "Label"),
            FeatureOperation::Native { .. }
        ));
        assert!(result.ir().design.sketches.is_empty(), "{reason}");
    }
}

#[test]
fn a_recorded_text_profile_is_a_sketch_for_each_step_that_takes_it() {
    let data = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/text_profile.FCStd");
    let result = FcstdCodec
        .decode(&mut Cursor::new(data.as_slice()), &DecodeOptions::default())
        .expect("the fixture decodes");
    let ir = result.ir();
    assert_valid_document(ir);

    assert!(messages(&result, FreecadLossCode::DesignTextOutlineUnstated).is_empty());
    assert_eq!(
        messages(&result, FreecadLossCode::DesignTextOutlineAsCurves).len(),
        3
    );
    assert_eq!(ir.design.sketches.len(), 3);
    for text in ["ShapeString", "ShapeString001", "ShapeString002"] {
        assert!(
            matches!(operation(ir, text), FeatureOperation::Sketch(_)),
            "{text}"
        );
    }
    // The sketch keeps each stored scalar of the text.
    let text = &ir.design.sketches[0];
    assert_eq!(text.id.as_str(), "fcstd:design:sketch#ShapeString");
    let options = &text.native_options;
    let words = |value: &str| {
        NativeOption::Text(Dimension::Literal(
            NonBlankString::new(value).expect("a text"),
        ))
    };
    let flag = |value| NativeOption::Bool(Dimension::Literal(value));
    let number = |value| NativeOption::Integer(Dimension::Literal(value));
    for (name, value) in [
        ("String", words("Oi")),
        (
            "FontFile",
            words("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        ),
        (
            "Tracking",
            NativeOption::Length(Dimension::Literal(Length::new(0.0).expect("a length"))),
        ),
        (
            "ObliqueAngle",
            NativeOption::Angle(Dimension::Literal(Angle::new(0.0).expect("an angle"))),
        ),
        ("Justification", number(6)),
        ("JustificationReference", number(0)),
        ("KeepLeftMargin", flag(false)),
        ("ScaleToSize", flag(true)),
        ("MakeFace", flag(true)),
        ("Fuse", flag(false)),
        ("Proxy.class", words("ShapeString")),
        ("Proxy.module", words("draftobjects.shapestring")),
    ] {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name).expect("a name");
        assert_eq!(options.get(&key), Some(&value), "{name}");
    }
    let size = options
        .get(&cadmpeg_ir::codec_name!("fcstd:Size"))
        .expect("the size");
    assert!(
        matches!(size, NativeOption::Length(Dimension::Parameter(id))
            if id.as_str() == "fcstd:design:parameter#ShapeString:Size"),
        "{size:?}"
    );
    // A value that an option cannot hold is named.
    for note in messages(&result, FreecadLossCode::FeatureNativeValueOmitted) {
        for name in ["String", "FontFile", "Size", "Tracking"] {
            assert!(!note.contains(&format!(" {name}")), "{note}");
        }
    }

    let FeatureOperation::Extrude(pad) = operation(ir, "Pad") else {
        panic!("the pad is an extrusion");
    };
    let Picks::Named(picks) = &pad.profile.picks else {
        panic!("the profile is stated");
    };
    // One region for each of the glyph `O`, the stem of `i`, and its dot.
    assert_eq!(picks.as_slice().len(), 3);
    for name in ["AboutV", "AboutH"] {
        let FeatureOperation::Revolve(turn) = operation(ir, name) else {
            panic!("{name} is a revolution");
        };
        assert!(
            matches!(&turn.profile.picks, Picks::Named(picks) if picks.as_slice().len() == 1),
            "{name}"
        );
    }
}
