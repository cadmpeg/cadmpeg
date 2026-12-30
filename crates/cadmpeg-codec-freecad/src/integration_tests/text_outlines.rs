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

type Side = ([f64; 2], Option<[f64; 2]>);

fn brep(faces: &[&[&[Side]]], height: f64) -> String {
    let mut curves = Vec::new();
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

fn letters() -> String {
    let hole = square(3.0, 3.0, 2.0);
    let mut outer = square(0.0, 0.0, 10.0);
    outer[1].1 = Some([12.0, 5.0]);
    let second = square(20.0, 0.0, 5.0);
    brep(&[&[&hole, &outer], &[&second]], 0.0)
}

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

fn messages(result: &cadmpeg_ir::DecodeResult, code: FreecadLossCode) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(&result.report().losses, &code.note("").code)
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

fn brep_with_arc_hole(radius: f64, center_y: f64, half_chord: f64) -> String {
    let dy = (radius * radius - half_chord * half_chord).sqrt();
    let y_end = center_y + dy;
    let first = dy.atan2(half_chord);
    let last = dy.atan2(-half_chord);
    let ring_hole = [
        [1.0, 2.0],
        [9.0, 2.0],
        [5.0 + half_chord, y_end],
        [5.0 - half_chord, y_end],
    ];
    let ring_outer = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let mut curves = Vec::new();
    let mut shapes = Vec::<(String, Vec<usize>)>::new();
    let mut wires = Vec::new();
    for (ring, arc_edge) in [(ring_hole, Some(2usize)), (ring_outer, None)] {
        let first_vertex = shapes.len() + 1;
        for [x, y] in ring {
            shapes.push((
                format!("Ve\n0.0000001\n{x} {y} 0\n0 0\n\n0101101\n"),
                Vec::new(),
            ));
        }
        let mut edges = Vec::new();
        for (index, start) in ring.iter().enumerate() {
            let next = (index + 1) % ring.len();
            let end = ring[next];
            let (param_first, param_last) = if arc_edge == Some(index) {
                curves.push(format!("2 5 {center_y} 0 0 0 1 1 0 0 0 1 0 {radius}"));
                (first, last)
            } else {
                let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
                let length = f64::hypot(dx, dy);
                curves.push(format!(
                    "1 {} {} 0 {} {} 0",
                    start[0],
                    start[1],
                    dx / length,
                    dy / length
                ));
                (0.0, length)
            };
            shapes.push((
                format!(
                    "Ed\n 0.0000001 1 1 0\n1  {} 0 {param_first} {param_last}\n0\n\n0101000\n",
                    curves.len()
                ),
                vec![first_vertex + index, first_vertex + next],
            ));
            edges.push(shapes.len());
        }
        shapes.push(("Wi\n\n0101100\n".to_owned(), edges));
        wires.push(shapes.len());
    }
    shapes.push(("Fa\n0  0.0000001 1 0\n\n0101000\n".to_owned(), wires));
    let face = shapes.len();
    shapes.push(("Co\n\n1100000\n".to_owned(), vec![face]));
    let total = shapes.len();
    let mut out = format!(
        "\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 1\n1\n1 0 0 3\n0 1 0 4\n0 0 1 5\nCurve2ds 0\nCurves {}\n{}\n\
         Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n1 0 0 0 0 0 1 1 0 0 0 1 0\n\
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

fn assert_outer_square_and_hole(shape: &str) {
    let result = decode(&body_document(["Label", "Raised"]), shape);
    let ir = result.ir();
    assert_valid_document(ir);
    assert!(
        messages(&result, FreecadLossCode::DesignTextOutlineUnstated).is_empty(),
        "unstated: {:?}",
        messages(&result, FreecadLossCode::DesignTextOutlineUnstated)
    );
    let FeatureOperation::Sketch(id) = operation(ir, "Label") else {
        panic!("the text is a sketch");
    };
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch");
    };
    let outer_has_origin = |loop_index: usize| {
        let SketchLoop::Boundary(uses) = &sketch.loops[loop_index] else {
            return false;
        };
        uses.iter().any(|boundary| {
            ir.design.sketch_entities.iter().any(|entity| {
                entity.id == boundary.entity
                    && matches!(
                        entity.definition,
                        EntityDefinition::Free(PlanarCurve::Line { start, .. })
                            if start.u == 0.0 && start.v == 0.0
                    )
            })
        })
    };
    assert!(outer_has_origin(0), "region 0 must be the outer square");
    let FeatureOperation::Extrude(pad) = operation(ir, "Raised") else {
        panic!("the pad is an extrusion");
    };
    let Picks::Named(picks) = &pad.profile.picks else {
        panic!("the profile is stated");
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::SketchLoopRegion {
            sketch: id.clone(),
            outer: 0,
            holes: vec![1],
        }
    );
}

#[test]
fn a_hole_with_a_large_radius_arc_stays_inside_its_outer_square() {
    assert_outer_square_and_hole(&brep_with_arc_hole(50.0, -40.0, 4.0));
}

#[test]
fn a_diamond_hole_sharing_the_outer_box_still_picks_the_square() {
    let diamond: [Side; 4] = [
        ([5.0, 0.0], None),
        ([10.0, 5.0], None),
        ([5.0, 10.0], None),
        ([0.0, 5.0], None),
    ];
    let outer = square(0.0, 0.0, 10.0);
    assert_outer_square_and_hole(&brep(&[&[&diamond, &outer]], 0.0));
}

#[derive(Clone, Copy)]
enum TestEdge {
    Line,
    Spline([f64; 2]),
    Arc {
        center: [f64; 2],
        radius: f64,
        first: f64,
        last: f64,
    },
}

fn brep_rings(rings: &[&[([f64; 2], TestEdge)]]) -> String {
    let mut curves = Vec::new();
    let mut shapes = Vec::<(String, Vec<usize>)>::new();
    let mut wires = Vec::new();
    for ring in rings {
        let first_vertex = shapes.len() + 1;
        for ([x, y], _) in *ring {
            shapes.push((
                format!("Ve\n0.0000001\n{x} {y} 0\n0 0\n\n0101101\n"),
                Vec::new(),
            ));
        }
        let mut edges = Vec::new();
        for (index, (start, kind)) in ring.iter().enumerate() {
            let next = (index + 1) % ring.len();
            let end = ring[next].0;
            let (param_first, param_last) = match *kind {
                TestEdge::Line => {
                    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
                    let length = f64::hypot(dx, dy);
                    curves.push(format!(
                        "1 {} {} 0 {} {} 0",
                        start[0],
                        start[1],
                        dx / length,
                        dy / length
                    ));
                    (0.0, length)
                }
                TestEdge::Spline([mx, my]) => {
                    curves.push(format!(
                        "7 0 0  2 3 2  {} {} 0  {mx} {my} 0  {} {} 0\n 0 3 1 3",
                        start[0], start[1], end[0], end[1]
                    ));
                    (0.0, 1.0)
                }
                TestEdge::Arc {
                    center: [cx, cy],
                    radius,
                    first,
                    last,
                } => {
                    curves.push(format!("2 {cx} {cy} 0 0 0 1 1 0 0 0 1 0 {radius}"));
                    (first, last)
                }
            };
            shapes.push((
                format!(
                    "Ed\n 0.0000001 1 1 0\n1  {} 0 {param_first} {param_last}\n0\n\n0101000\n",
                    curves.len()
                ),
                vec![first_vertex + index, first_vertex + next],
            ));
            edges.push(shapes.len());
        }
        shapes.push(("Wi\n\n0101100\n".to_owned(), edges));
        wires.push(shapes.len());
    }
    shapes.push(("Fa\n0  0.0000001 1 0\n\n0101000\n".to_owned(), wires));
    let face = shapes.len();
    shapes.push(("Co\n\n1100000\n".to_owned(), vec![face]));
    let total = shapes.len();
    let mut out = format!(
        "\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 1\n1\n1 0 0 3\n0 1 0 4\n0 0 1 5\nCurve2ds 0\nCurves {}\n{}\n\
         Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n1 0 0 0 0 0 1 1 0 0 0 1 0\n\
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

fn assert_region_zero_matches(shape: &str, outer_vertex: [f64; 2]) {
    let result = decode(&body_document(["Label", "Raised"]), shape);
    let ir = result.ir();
    assert_valid_document(ir);
    assert!(
        messages(&result, FreecadLossCode::DesignTextOutlineUnstated).is_empty(),
        "unstated: {:?}",
        messages(&result, FreecadLossCode::DesignTextOutlineUnstated)
    );
    let [sketch] = ir.design.sketches.as_slice() else {
        panic!("one sketch");
    };
    let SketchLoop::Boundary(uses) = &sketch.loops[0] else {
        panic!("boundary loop");
    };
    let has_vertex = uses.iter().any(|boundary| {
        ir.design.sketch_entities.iter().any(|entity| {
            entity.id == boundary.entity
                && match &entity.definition {
                    EntityDefinition::Free(PlanarCurve::Line { start, end }) => {
                        let tol = 1e-6;
                        (start.u - outer_vertex[0]).abs() < tol
                            && (start.v - outer_vertex[1]).abs() < tol
                            || (end.u - outer_vertex[0]).abs() < tol
                                && (end.v - outer_vertex[1]).abs() < tol
                    }
                    EntityDefinition::Free(PlanarCurve::Circle { radius, .. }) => {
                        (radius.get() - outer_vertex[0]).abs() < 1e-6
                    }
                    _ => false,
                }
        })
    });
    assert!(has_vertex, "region 0 did not match expected outer loop");
}

#[test]
fn a_spline_hole_with_an_outside_control_point_stays_inside_its_outer_square() {
    let hole = [
        ([2.0, 2.0], TestEdge::Line),
        ([8.0, 2.0], TestEdge::Line),
        ([8.0, 8.0], TestEdge::Spline([5.0, 11.6])),
        ([2.0, 8.0], TestEdge::Line),
    ];
    let outer = [
        ([0.0, 0.0], TestEdge::Line),
        ([10.0, 0.0], TestEdge::Line),
        ([10.0, 10.0], TestEdge::Line),
        ([0.0, 10.0], TestEdge::Line),
    ];
    assert_outer_square_and_hole(&brep_rings(&[&hole, &outer]));
}

#[test]
fn close_concentric_circles_with_shifted_starts_pick_the_outer_circle() {
    let shift = std::f64::consts::FRAC_PI_8 / 2.0;
    let outer_start = [5.0 + 10.0 * shift.cos(), 5.0 + 10.0 * shift.sin()];
    let inner = [(
        [14.9, 5.0],
        TestEdge::Arc {
            center: [5.0, 5.0],
            radius: 9.9,
            first: 0.0,
            last: std::f64::consts::TAU,
        },
    )];
    let outer = [(
        outer_start,
        TestEdge::Arc {
            center: [5.0, 5.0],
            radius: 10.0,
            first: shift,
            last: shift + std::f64::consts::TAU,
        },
    )];
    assert_region_zero_matches(&brep_rings(&[&inner, &outer]), [10.0, 0.0]);
}

#[test]
fn a_hole_inside_a_non_cardinal_large_radius_arc_picks_the_outer_loop() {
    let first = 0.5_f64.to_radians();
    let last = 89.5_f64.to_radians();
    let mid = 22.75_f64.to_radians();
    let [cx, cy] = [48.0 * mid.cos(), 48.0 * mid.sin()];
    let hole = [
        ([cx - 0.25, cy - 0.25], TestEdge::Line),
        ([cx + 0.25, cy - 0.25], TestEdge::Line),
        ([cx + 0.25, cy + 0.25], TestEdge::Line),
        ([cx - 0.25, cy + 0.25], TestEdge::Line),
    ];
    let outer = [
        ([0.0, 0.0], TestEdge::Line),
        (
            [50.0 * first.cos(), 50.0 * first.sin()],
            TestEdge::Arc {
                center: [0.0, 0.0],
                radius: 50.0,
                first,
                last,
            },
        ),
        ([50.0 * last.cos(), 50.0 * last.sin()], TestEdge::Line),
    ];
    assert_region_zero_matches(&brep_rings(&[&hole, &outer]), [0.0, 0.0]);
}

#[test]
fn a_ring_crossing_outward_between_its_ends_and_midpoint_stays_uncertain() {
    let notched = [
        ([0.0, 0.0], TestEdge::Line),
        ([10.0, 0.0], TestEdge::Line),
        ([10.0, 10.0], TestEdge::Line),
        ([6.6, 10.0], TestEdge::Line),
        ([6.6, 6.0], TestEdge::Line),
        ([6.4, 6.0], TestEdge::Line),
        ([6.4, 10.0], TestEdge::Line),
        ([3.6, 10.0], TestEdge::Line),
        ([3.6, 6.0], TestEdge::Line),
        ([3.4, 6.0], TestEdge::Line),
        ([3.4, 10.0], TestEdge::Line),
        ([0.0, 10.0], TestEdge::Line),
    ];
    let crossing = [
        ([2.0, 2.0], TestEdge::Line),
        ([8.0, 2.0], TestEdge::Line),
        ([8.0, 8.0], TestEdge::Line),
        ([2.0, 8.0], TestEdge::Line),
    ];
    let result = decode(
        &body_document(["Label", "Raised"]),
        &brep_rings(&[&notched, &crossing]),
    );
    assert_valid_document(result.ir());
    let unstated = messages(&result, FreecadLossCode::DesignTextOutlineUnstated);
    assert_eq!(unstated.len(), 1, "{unstated:?}");
    assert!(unstated[0].contains("outer loop"), "{}", unstated[0]);
    assert!(result.ir().design.sketches.is_empty());
}
