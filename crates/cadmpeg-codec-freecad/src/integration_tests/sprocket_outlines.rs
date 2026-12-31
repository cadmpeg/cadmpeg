// SPDX-License-Identifier: Apache-2.0
//! `SprocketFeature.Sprocket` closed-wire profiles that a `PartDesign` step takes.

use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, Sketch, SketchLoop};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::DecodeResult;

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;

const EPS: f64 = 1e-6;

#[derive(Clone, Copy)]
enum EdgeSpec {
    Line([f64; 2], [f64; 2]),
    Arc {
        start: [f64; 2],
        end: [f64; 2],
        center: [f64; 2],
        radius: f64,
        axis_z: f64,
        first: f64,
        last: f64,
    },
}

fn wire_brep(loops: &[&[EdgeSpec]], height: f64, closed: bool) -> String {
    let mut curves = Vec::new();
    let mut shapes = Vec::<(String, Vec<usize>)>::new();
    let mut wires = Vec::new();

    for edges in loops {
        let vertex_count = if closed { edges.len() } else { edges.len() + 1 };
        let first_vertex = shapes.len() + 1;
        for i in 0..vertex_count {
            let point = if i < edges.len() {
                match edges[i] {
                    EdgeSpec::Line(start, _) | EdgeSpec::Arc { start, .. } => start,
                }
            } else {
                match edges[i - 1] {
                    EdgeSpec::Line(_, end) | EdgeSpec::Arc { end, .. } => end,
                }
            };
            shapes.push((
                format!(
                    "Ve\n0.0000001\n{} {} {height}\n0 0\n\n0101101\n",
                    point[0], point[1]
                ),
                Vec::new(),
            ));
        }
        let mut edge_indices = Vec::new();
        for (i, edge) in edges.iter().enumerate() {
            let next_vertex = if closed {
                first_vertex + (i + 1) % edges.len()
            } else {
                first_vertex + i + 1
            };
            let range = match *edge {
                EdgeSpec::Line(start, end) => {
                    let dx = end[0] - start[0];
                    let dy = end[1] - start[1];
                    let length = f64::hypot(dx, dy);
                    curves.push(format!(
                        "1 {} {} {height} {} {} 0",
                        start[0],
                        start[1],
                        dx / length,
                        dy / length
                    ));
                    (0.0, length)
                }
                EdgeSpec::Arc {
                    center,
                    radius,
                    axis_z,
                    first,
                    last,
                    ..
                } => {
                    curves.push(format!(
                        "2 {} {} {height} 0 0 {axis_z} 1 0 0 0 {} 0 {radius}",
                        center[0],
                        center[1],
                        if axis_z < 0.0 { -1.0 } else { 1.0 }
                    ));
                    (first, last)
                }
            };
            shapes.push((
                format!(
                    "Ed\n 0.0000001 1 1 0\n1  {} 0 {} {}\n0\n\n0101000\n",
                    curves.len(),
                    range.0,
                    range.1
                ),
                vec![first_vertex + i, next_vertex],
            ));
            edge_indices.push(shapes.len());
        }
        shapes.push(("Wi\n\n0101100\n".to_owned(), edge_indices));
        wires.push(shapes.len());
    }

    let root = if wires.len() == 1 {
        wires[0]
    } else {
        shapes.push(("Co\n\n1100000\n".to_owned(), wires));
        shapes.len()
    };
    let total = shapes.len();
    let mut out = format!(
        "\nCASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves {}\n{}\n\
         Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\n\nTShapes {total}\n",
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
    writeln!(out, "\n+{} 0", total + 1 - root).unwrap();
    out
}

fn square_edges(x: f64, y: f64, size: f64) -> [EdgeSpec; 4] {
    let p0 = [x, y];
    let p1 = [x + size, y];
    let p2 = [x + size, y + size];
    let p3 = [x, y + size];
    [
        EdgeSpec::Line(p0, p1),
        EdgeSpec::Line(p1, p2),
        EdgeSpec::Line(p2, p3),
        EdgeSpec::Line(p3, p0),
    ]
}

fn document(members: [&str; 2]) -> String {
    let [first, second] = members;
    format!(
        r#"<?xml version="1.0"?><Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Part2DObjectPython" name="Sprocket"/><Object type="PartDesign::Pad" name="Pad"/><Object type="PartDesign::Body" name="Body"/></Objects>
<ObjectData Count="3">
<Object name="Sprocket"><Properties Count="6">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="eyJUeXBlIjogIlNwcm9ja2V0In0=" encoded="yes" module="SprocketFeature" class="Sprocket"/></Property>
  <Property name="NumberOfTeeth" type="App::PropertyInteger"><Integer value="12"/></Property>
  <Property name="Pitch" type="App::PropertyLength"><Float value="12.7"/></Property>
  <Property name="RollerDiameter" type="App::PropertyLength"><Float value="7.75"/></Property>
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Sprocket.brp"/></Property>
</Properties></Object>
<Object name="Pad"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Sprocket" count="0"/></Property>
  <Property name="Length" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property>
</Properties></Object>
<Object name="Body"><Properties Count="2">
  <Property name="Group" type="App::PropertyLinkList"><LinkList count="2"><Link value="{first}"/><Link value="{second}"/></LinkList></Property>
  <Property name="Tip" type="App::PropertyLink"><Link value="Pad"/></Property>
</Properties></Object>
</ObjectData></Document>"#
    )
}

fn decode(doc: &str, brep: &str) -> DecodeResult {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", doc.as_bytes()),
                ("Sprocket.brp", brep.as_bytes()),
            ])),
            &DecodeOptions::default(),
        )
        .expect("sprocket document decodes");
    assert_valid_document(decoded.ir());
    decoded
}

fn messages(decoded: &DecodeResult, code: FreecadLossCode) -> Vec<&str> {
    let code = code.note("").code;
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

fn loop_area(decoded: &DecodeResult, sketch: &Sketch, index: u32) -> (usize, usize, f64) {
    let SketchLoop::Boundary(boundary) = &sketch.loops[usize::try_from(index).unwrap()] else {
        panic!("expected boundary loop")
    };
    let mut lines = 0;
    let mut arcs = 0;
    let mut area = 0.0;
    let mut ends = Vec::new();
    for used in boundary {
        let entity = decoded
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == used.entity)
            .expect("sketch entity");
        let EntityDefinition::Free(curve) = &entity.definition else {
            panic!("expected free curve")
        };
        let side = if used.reversed == Some(true) {
            -1.0
        } else {
            1.0
        };
        let (start, end) = match curve {
            PlanarCurve::Line { start, end } => {
                lines += 1;
                (start.get(), end.get())
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                arcs += 1;
                let turn = end.get() - start.get();
                assert!(turn > 0.0);
                area += side * radius.get().powi(2) * (turn - turn.portable_sin_cos().0) / 2.0;
                let at = |angle: f64| {
                    let (sin, cos) = angle.portable_sin_cos();
                    Point2::new(center.u + radius.get() * cos, center.v + radius.get() * sin)
                };
                (at(start.get()), at(end.get()))
            }
            other => panic!("unexpected curve {other:?}"),
        };
        let (start, end) = if side < 0.0 {
            (end, start)
        } else {
            (start, end)
        };
        area += (start.u * end.v - end.u * start.v) / 2.0;
        ends.push((start, end));
    }
    for (i, (_, end)) in ends.iter().enumerate() {
        let (next, _) = ends[(i + 1) % ends.len()];
        assert!((end.u - next.u).hypot(end.v - next.v) < EPS, "{ends:?}");
    }
    (lines, arcs, area.abs())
}

#[test]
fn closed_wire_sprocket_becomes_a_sketch_with_reversed_arc() {
    let pi = std::f64::consts::PI;
    // Rectangle [0, 10] x [0, 4] notched on the right by a semicircular arc of radius 2
    // whose stored circle axis points along -Z.
    let profile = [
        EdgeSpec::Line([0.0, 0.0], [10.0, 0.0]),
        EdgeSpec::Arc {
            start: [10.0, 0.0],
            end: [10.0, 4.0],
            center: [10.0, 2.0],
            radius: 2.0,
            axis_z: -1.0,
            first: pi / 2.0,
            last: 3.0 * pi / 2.0,
        },
        EdgeSpec::Line([10.0, 4.0], [0.0, 4.0]),
        EdgeSpec::Line([0.0, 4.0], [0.0, 0.0]),
    ];
    let decoded = decode(
        &document(["Sprocket", "Pad"]),
        &wire_brep(&[&profile], 0.0, true),
    );
    assert!(messages(&decoded, FreecadLossCode::FeatureNativeKindRetained).is_empty());
    assert_eq!(
        messages(&decoded, FreecadLossCode::DesignSprocketOutlineAsCurves).len(),
        1
    );

    let pad = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Pad"))
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &pad.definition.operation else {
        panic!("expected Pad extrude")
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("expected named picks")
    };
    let [pick] = picks.as_slice() else {
        panic!("expected single region pick")
    };
    let PickTarget::SketchLoopRegion {
        sketch: sketch_id,
        outer,
        holes,
    } = &pick.target
    else {
        panic!("expected SketchLoopRegion")
    };
    assert_eq!(*outer, 0);
    assert!(holes.is_empty());

    let sketch = decoded
        .ir()
        .design
        .sketches
        .iter()
        .find(|s| &s.id == sketch_id)
        .unwrap();
    assert_eq!(
        sketch
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:Proxy.class")),
        Some(&NativeOption::text("Sprocket"))
    );
    assert_eq!(
        sketch
            .native_options
            .get(&cadmpeg_ir::codec_name!("fcstd:Proxy.module")),
        Some(&NativeOption::text("SprocketFeature"))
    );
    let (lines, arcs, area) = loop_area(&decoded, sketch, 0);
    assert_eq!((lines, arcs), (3, 1));
    let expected = 10.0 * 4.0 - 0.5 * pi * 4.0;
    assert!((area - expected).abs() < 1e-4, "area {area} vs {expected}");
}

#[test]
fn nested_wire_sprocket_orders_outer_before_hole() {
    let inner = square_edges(3.0, 3.0, 2.0);
    let outer = square_edges(0.0, 0.0, 10.0);
    let decoded = decode(
        &document(["Sprocket", "Pad"]),
        &wire_brep(&[&inner, &outer], 0.0, true),
    );
    assert!(messages(&decoded, FreecadLossCode::FeatureNativeKindRetained).is_empty());
    let pad = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id.as_str().ends_with("#Pad"))
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &pad.definition.operation else {
        panic!("expected Pad extrude")
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("expected named picks")
    };
    let PickTarget::SketchLoopRegion {
        sketch: sketch_id,
        outer,
        holes,
    } = &picks.as_slice()[0].target
    else {
        panic!("expected SketchLoopRegion")
    };
    assert_eq!(*outer, 0);
    assert_eq!(holes, &[1]);
    let sketch = decoded
        .ir()
        .design
        .sketches
        .iter()
        .find(|s| &s.id == sketch_id)
        .unwrap();
    assert!((loop_area(&decoded, sketch, 0).2 - 100.0).abs() < 1e-4);
    assert!((loop_area(&decoded, sketch, 1).2 - 4.0).abs() < 1e-4);
}

#[test]
fn invalid_sprocket_wires_stay_native_with_unstated_loss() {
    let open = square_edges(0.0, 0.0, 10.0);
    let open_decoded = decode(
        &document(["Sprocket", "Pad"]),
        &wire_brep(&[&open[..3]], 0.0, false),
    );
    assert_eq!(
        messages(&open_decoded, FreecadLossCode::FeatureNativeKindRetained).len(),
        1
    );
    let unstated = messages(
        &open_decoded,
        FreecadLossCode::DesignSprocketOutlineUnstated,
    );
    assert!(
        matches!(unstated.as_slice(), [msg] if msg.contains("not closed")),
        "{unstated:?}"
    );

    let out_of_plane = decode(
        &document(["Sprocket", "Pad"]),
        &wire_brep(&[&open], 2.0, true),
    );
    assert_eq!(
        messages(
            &out_of_plane,
            FreecadLossCode::DesignSprocketOutlineUnstated
        )
        .len(),
        1
    );

    let out_of_order = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document(["Pad", "Sprocket"]).as_bytes()),
                ("Sprocket.brp", wire_brep(&[&open], 0.0, true).as_bytes()),
            ])),
            &DecodeOptions::default(),
        )
        .expect("out-of-order sprocket document decodes");
    let order_unstated = messages(
        &out_of_order,
        FreecadLossCode::DesignSprocketOutlineUnstated,
    );
    assert!(
        matches!(order_unstated.as_slice(), [msg] if msg.contains("does not follow it")),
        "{order_unstated:?}"
    );
    assert_eq!(
        messages(&out_of_order, FreecadLossCode::FeatureNativeKindRetained).len(),
        1
    );
}
