// SPDX-License-Identifier: Apache-2.0
//! Edge-curve decode and rejected-loop topology tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::loop_head;
use crate::test_support::parasolid::nurbs_sketch_body;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

#[test]
fn edge_uses_decoded_line_curve() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    let model = &result.ir().geometry;
    assert_eq!(model.curves.len(), 3);
    assert!(model.curves.iter().all(|curve| matches!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    )));
    assert!(model.curves.iter().any(|curve| matches!(
        &curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) if line.direction().as_raw().x == 1.0
    )));
    assert!(model.edges.iter().all(|edge| edge.curve().is_some()));
}

#[test]
fn edge_uses_decode_nurbs_curve() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nurbs_sketch_body(false))),
            &DecodeOptions::default(),
        )
        .unwrap();

    let nurbs = result
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => Some(nurbs),
            _ => None,
        })
        .expect("NURBS curve");
    assert_eq!(nurbs.degree(), 2);
    assert_eq!(nurbs.control_points().len(), 3);
    assert_eq!(nurbs.knots().as_slice(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
}

#[test]
fn false_later_loop_candidate_does_not_replace_owned_loop() {
    let mut body = triangle_body();
    body.extend(loop_head(20, 30, 999));

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(
        result.ir().geometry.loops[0].id.as_str(),
        "sldprt:brep:loop#20"
    );
}

#[test]
fn decode_removes_edges_and_vertices_from_a_rejected_loop() {
    let mut nodes = crate::test_support::parasolid::triangle_nodes();
    nodes
        .body(903, 3, 904, 905)
        .region(905, 903, 904, (1, 1), b'S')
        .shell(904, 903, 905, 110)
        .face(110, 904, 120, 200, true, (1, 1), 1)
        .loop_(120, 130, 110, 1)
        .plane(200, [2.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .point(160, [2.0, 0.0, 0.0])
        .point(161, [3.0, 0.0, 0.0]);
    for i in 0..3 {
        nodes
            .fin(
                130 + i,
                120,
                130 + (i + 1) % 3,
                130 + (i + 2) % 3,
                150 + i,
                1,
                140 + i,
                true,
            )
            .edge(140 + i, 130 + i, 170 + i)
            .vertex(150 + i, 130 + i, 160 + i);
        crate::test_support::parasolid::triangle_line(&mut nodes, 110, [2.0, 0.0, 0.0], i);
    }
    let body = nodes.stream_body();
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let faces = &result.ir().geometry.faces;
    assert_eq!(faces.len(), 2);
    let [partial] = faces
        .iter()
        .filter(|face| face.loops.is_partial())
        .collect::<Vec<_>>()[..]
    else {
        panic!("the face of the rejected loop stays in partial form");
    };
    assert_eq!(partial.loops.stated().count(), 0);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.points.len(), 3);
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_face_whose_loop_ring_breaks_reports_its_boundary_unresolved() {
    let mut body = triangle_body();
    let fin = body
        .windows(3)
        .position(|window| window == [0x00, 0x11, 0xff])
        .unwrap();
    body[fin + 11..fin + 13].copy_from_slice(&30u16.to_be_bytes());
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.loops.stated().next().is_none()));
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::TopologyNotTransferred.kind()
            && loss.message.contains("FACE 10")
    }));
}

/// The triangle of [`triangle_body`] whose FIN 30 names FIN 31 as its
/// previous FIN, so that the ring of LOOP 20 breaks.
#[test]
fn a_face_whose_loop_ring_breaks_keeps_a_partial_loop_list() {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0]);
    for i in 0..3 {
        let previous = if i == 0 { 31 } else { 30 + (i + 2) % 3 };
        nodes
            .fin(
                30 + i,
                20,
                30 + (i + 1) % 3,
                previous,
                50 + i,
                1,
                40 + i,
                true,
            )
            .edge(40 + i, 30 + i, 70 + i)
            .vertex(50 + i, 30 + i, 60 + i);
        crate::test_support::parasolid::triangle_line(&mut nodes, 10, [0.0; 3], i);
    }
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert!(result.ir().geometry.loops.is_empty());
    let given_up = |record: &str| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
            .filter(|loss| loss.message.starts_with(&format!("record {record} ")))
            .count()
    };
    assert_eq!(given_up(face.id.as_str()), 0);
    assert_eq!(given_up("sldprt:brep:loop#20"), 1);
}

/// A FACE that stores no loop covers its whole sphere, in the FACE's sense,
/// bounded by a one-vertex loop at each pole (`parasolid.md`).
#[test]
fn a_face_that_stores_no_loop_covers_its_sphere() {
    use cadmpeg_ir::topology::Sense;

    for (forward, sense) in [(true, Sense::Forward), (false, Sense::Reversed)] {
        let mut nodes = XtNodes::new();
        nodes
            .body(900, 3, 901, 902)
            .region(902, 900, 901, (1, 1), b'S')
            .shell(901, 900, 902, 10)
            .face(10, 901, 1, 100, forward, (1, 1), 1)
            .sphere(100, [0.0; 3], 1.0, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let result = SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
                &DecodeOptions::default(),
            )
            .unwrap();
        let faces = &result.ir().geometry.faces;
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].loops.stated().count(), 2);
        assert_eq!(faces[0].sense, sense);
    }
}

#[test]
fn dummy_partner_recovers_sheet_boundary_edge() {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 1, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 32, 50, 33, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .fin(33, 1, 1, 1, 52, 30, 40, false)
        .edge(40, 33, 70)
        .edge(41, 31, 71)
        .edge(42, 32, 72)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .line(70, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(71, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .line(
            72,
            [1.0, 0.0, 0.0],
            [
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ],
        )
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "topology.fin-partner-unresolved"));
    assert!(cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn edge_uses_decode_typed_reference_nurbs_curve() {
    use crate::test_support::parasolid::{triangle_line, triangle_sheet, Triangle};
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let origin = [0.0; 3];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).with_curves([170, 71, 72])]);
    triangle_line(&mut nodes, 10, origin, 1);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes.nurbs_curve(
        170,
        171,
        2,
        &[[0.0, 1.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.0]],
        &[0.0, 1.0],
        &[3, 3],
    );

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    let nurbs = result
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => Some(nurbs),
            _ => None,
        })
        .expect("NURBS curve");
    assert_eq!(nurbs.degree(), 2);
    assert_eq!(nurbs.control_points().len(), 3);
}

#[test]
fn tolerant_edge_without_its_fin_curve_is_a_tolerant_edge_loss() {
    use crate::loss::SldprtLossCode;
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 3, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 32, 50, 1, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .tolerant_edge(40, 30, 2e-8)
        .edge(41, 31, 1)
        .edge(42, 32, 1)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&nodes.stream_body())),
            &DecodeOptions::default(),
        )
        .unwrap();

    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.edges.len(), 3);
    assert!(geometry.edges.iter().all(|edge| edge.curve().is_none()));
    let tolerant: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::GeometryTolerantEdgeCurveUnread.kind())
        .collect();
    assert_eq!(tolerant.len(), 1);
    assert!(tolerant[0].message.starts_with("1 tolerant edge(s)"));
}

/// The triangle sheet of [`dummy_partner_recovers_sheet_boundary_edge`]: FIN 30
/// links back to `backward`, and the dummy FIN 33, when `dummy_vertex` is
/// set, ends at that vertex and is the partner and canonical FIN of EDGE 40.
fn partnered_triangle(backward: u16, dummy_vertex: Option<u16>) -> Vec<u8> {
    let mut nodes = XtNodes::new();
    let partner = if dummy_vertex.is_some() { 33 } else { 1 };
    nodes
        .body(900, 1, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, backward, 50, partner, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .fin(32, 20, 30, 31, 52, 1, 42, true);
    if let Some(vertex) = dummy_vertex {
        nodes.fin(33, 1, 1, 1, vertex, 30, 40, false);
    }
    nodes
        .edge(40, if dummy_vertex.is_some() { 33 } else { 30 }, 70)
        .edge(41, 31, 71)
        .edge(42, 32, 72)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .line(70, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(71, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .line(
            72,
            [1.0, 0.0, 0.0],
            [
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ],
        )
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    nodes.stream_body()
}

/// The decode of `body` and the number of its losses that give a record up.
fn give_ups(body: &[u8]) -> (cadmpeg_ir::codec::DecodeResult, usize) {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let count = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .count();
    (result, count)
}

#[test]
fn nonreciprocal_backward_link_withholds_the_ring() {
    let (result, given_up) = give_ups(&partnered_triangle(31, None));
    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert_eq!(given_up, 1);
}

#[test]
fn dummy_partner_null_nose_withholds_the_edge() {
    let (result, given_up) = give_ups(&partnered_triangle(32, Some(1)));
    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert_eq!(given_up, 1);
}

/// The triangle of [`partnered_triangle`] with no dummy FIN, whose FIN 30
/// states the forward link `forward`.
fn relinked_triangle(forward: u16) -> Vec<u8> {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 1, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, forward, 32, 50, 1, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .edge(40, 30, 70)
        .edge(41, 31, 71)
        .edge(42, 32, 72)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .line(70, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(71, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .line(
            72,
            [1.0, 0.0, 0.0],
            [
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ],
        )
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    nodes.stream_body()
}

/// The triangle of [`partnered_triangle`] whose dummy FIN 33 states a null
/// vertex, with VERTEX `vertex` naming `first` as the first FIN of its fin
/// ring for each entry of `rings`. With `through_ring`, VERTEX 52 names FIN 32
/// and FIN 32 names FIN 33 as the next FIN at the vertex.
fn ring_named_dummy(rings: &[(u16, u16)], through_ring: bool) -> Vec<u8> {
    let first = |vertex: u16, own: u16| {
        rings
            .iter()
            .find(|(named, _)| *named == vertex)
            .map_or(own, |(_, first)| *first)
    };
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 1, 901, 902)
        .region(902, 900, 901, (1, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 32, 50, 33, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .fin(32, 20, 30, 31, 52, 1, 42, true);
    if through_ring {
        nodes.byte_at(20, 0).byte_at(21, 33);
    }
    nodes
        .fin(33, 1, 1, 1, 1, 30, 40, false)
        .edge(40, 33, 70)
        .edge(41, 31, 71)
        .edge(42, 32, 72)
        .vertex(50, first(50, 30), 60)
        .vertex(51, first(51, 31), 61)
        .vertex(52, first(52, 32), 62)
        .point(60, [0.0, 0.0, 0.0])
        .point(61, [1.0, 0.0, 0.0])
        .point(62, [0.0, 1.0, 0.0])
        .line(70, [0.0, 1.0, 0.0], [0.0, -1.0, 0.0])
        .line(71, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        .line(
            72,
            [1.0, 0.0, 0.0],
            [
                -std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
                0.0,
            ],
        )
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    nodes.stream_body()
}

#[test]
fn dummy_partner_null_nose_takes_the_vertex_fin_ring() {
    // FIN 30 runs from vertex 52, where FIN 32 ends, to vertex 50, so the
    // dummy runs from 50 to 52. VERTEX 52 names the dummy, directly or
    // through the next FIN at the vertex of FIN 32.
    for (rings, through_ring) in [(&[(52, 33)][..], false), (&[][..], true)] {
        let (result, given_up) = give_ups(&ring_named_dummy(rings, through_ring));

        let [face] = &result.ir().geometry.faces[..] else {
            panic!("the face is kept");
        };
        assert!(!face.loops.is_partial());
        assert_eq!(result.ir().geometry.edges.len(), 3);
        assert_eq!(given_up, 0);
        assert!(cadmpeg_ir::validate_neutral(result.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn dummy_partner_null_nose_on_another_vertex_fin_ring_withholds_the_edge() {
    // Naming the dummy at vertex 50, the partner's end, would end both FINs
    // at one vertex. Two vertex fin rings naming it is ambiguous.
    for rings in [&[(50, 33)][..], &[(50, 33), (52, 33)][..]] {
        let (result, given_up) = give_ups(&ring_named_dummy(rings, false));

        let [face] = &result.ir().geometry.faces[..] else {
            panic!("the face is kept");
        };
        assert!(face.loops.is_partial());
        assert_eq!(given_up, 1);
    }
}

#[test]
fn unpaired_forward_link_keeps_the_ring_and_charges_the_assumption() {
    // FIN 30 names FIN 32, a FIN of the loop that does not name it back, or
    // FIN 99, which no record states.
    for forward in [32, 99] {
        let (result, given_up) = give_ups(&relinked_triangle(forward));
        let [face] = &result.ir().geometry.faces[..] else {
            panic!("the face is kept");
        };
        assert!(!face.loops.is_partial(), "forward link {forward}");
        assert_eq!(face.loops.stated().count(), 1, "forward link {forward}");
        assert_eq!(
            result.ir().geometry.edges.len(),
            3,
            "forward link {forward}"
        );
        let charges = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::SldprtLossCode::TopologyFinLinkUnpairedAssumed.kind()
            })
            .count();
        assert_eq!(charges, 1, "forward link {forward}");
        assert_eq!(given_up, 0, "forward link {forward}");
    }
}
