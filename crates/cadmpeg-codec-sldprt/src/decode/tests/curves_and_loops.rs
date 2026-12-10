// SPDX-License-Identifier: Apache-2.0
//! Edge-curve decode and rejected-loop topology tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::SldprtLossCode;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::bridge;
use crate::test_support::parasolid::circle_carrier;
use crate::test_support::parasolid::coedge;
use crate::test_support::parasolid::edge_use;
use crate::test_support::parasolid::framed_topology_fin;
use crate::test_support::parasolid::line_carrier;
use crate::test_support::parasolid::loop_head;
use crate::test_support::parasolid::nurbs_curve_carrier;
use crate::test_support::parasolid::plane_carrier;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::typed_nurbs_curve_carrier;
use crate::test_support::parasolid::vertex_use;
use crate::test_support::parasolid::world_point;
use crate::SldprtCodec;

#[test]
fn edge_uses_decoded_line_curve() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut body = Vec::new();
    body.extend(plane_carrier(
        100,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend(line_carrier(70, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    body.extend(bridge(10, 20, 100));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 31, 50, 0, 40, false));
    body.extend(coedge(31, 20, 32, 51, 0, 41, false));
    body.extend(coedge(32, 20, 30, 52, 0, 42, false));
    body.extend(edge_use(40, 70)); // curve = line carrier 70
    body.extend(edge_use(41, 0));
    body.extend(edge_use(42, 0));
    body.extend(vertex_use(50, 60));
    body.extend(vertex_use(51, 61));
    body.extend(vertex_use(52, 62));
    body.extend(world_point(60, [0.0, 0.0, 0.0]));
    body.extend(world_point(61, [1.0, 0.0, 0.0]));
    body.extend(world_point(62, [0.0, 1.0, 0.0]));

    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    let f = sldprt_with_body(&body);
    let mut cur = Cursor::new(f);
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert_eq!(result.ir().geometry.curves.len(), 1);
    match &result.ir().geometry.curves[0].geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let direction = *line_curve.direction().as_raw();
            assert_eq!(direction.x, 1.0);
        }
        other => panic!("expected line, got {other:?}"),
    }
    assert_eq!(
        result
            .ir()
            .geometry
            .edges
            .iter()
            .filter(|e| e.curve().is_some())
            .count(),
        1
    );
    assert_eq!(result.ir().geometry.pcurves.len(), 1);
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .any(|coedge| !coedge.pcurves.is_empty()));
    let report =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}

#[test]
fn a_line_edge_inside_a_wider_wrapper_range_takes_its_vertex_range() {
    let mut body = triangle_body();
    let edge = body
        .windows(2)
        .position(|window| window == [0x00, 0x10])
        .expect("edge-use");
    body[edge + 24..edge + 26].copy_from_slice(&192u16.to_be_bytes());
    body.extend(line_carrier(190, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    body.extend(crate::test_support::parasolid::bounded_curve_wrapper(
        192,
        190,
        [-0.5, 0.0, 0.0],
        [1.5, 0.0, 0.0],
        -0.5,
        1.5,
    ));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let edge = result
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.curve().is_some_and(|id| id.as_str().ends_with("#192")))
        .expect("wrapper edge");
    assert_eq!(
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1000.0])
    );
    let charges = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::GeometryWrapperRangeContainedAssumed.kind())
        .collect::<Vec<_>>();
    let [charge] = charges[..] else {
        panic!("one loss states the assumption: {charges:#?}");
    };
    assert!(
        charge.message.starts_with("1 edge(s) "),
        "{}",
        charge.message
    );
}

#[test]
fn duplicate_line_records_keep_the_later_record_and_charge_the_assumption() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut body = Vec::new();
    body.extend(plane_carrier(
        100,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend(line_carrier(70, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]));
    body.extend(line_carrier(70, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    body.extend(bridge(10, 20, 100));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 31, 50, 0, 40, false));
    body.extend(coedge(31, 20, 32, 51, 0, 41, false));
    body.extend(coedge(32, 20, 30, 52, 0, 42, false));
    body.extend(edge_use(40, 70));
    body.extend(edge_use(41, 0));
    body.extend(edge_use(42, 0));
    body.extend(vertex_use(50, 60));
    body.extend(vertex_use(51, 61));
    body.extend(vertex_use(52, 62));
    body.extend(world_point(60, [0.0, 0.0, 0.0]));
    body.extend(world_point(61, [1.0, 0.0, 0.0]));
    body.extend(world_point(62, [0.0, 1.0, 0.0]));
    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [curve] = &result.ir().geometry.curves[..] else {
        panic!("one curve: {:?}", result.ir().geometry.curves);
    };
    match &curve.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            assert_eq!(
                *line_curve.direction().as_raw(),
                cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
            );
        }
        other => panic!("expected line, got {other:?}"),
    }
    let charges = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::GeometryCarrierDuplicateAssumed.kind())
        .collect::<Vec<_>>();
    let [charge] = charges[..] else {
        panic!("one loss states the assumption: {charges:#?}");
    };
    assert!(
        charge.message.starts_with("1 curve or surface "),
        "{}",
        charge.message
    );
}

#[test]
fn edge_uses_decode_nurbs_curve() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut body = triangle_body();
    body.extend(nurbs_curve_carrier(170, 171));
    let edge = body
        .windows(2)
        .position(|w| w == [0x00, 0x10])
        .expect("edge-use");
    body[edge + 24..edge + 26].copy_from_slice(&170u16.to_be_bytes());
    let f = sldprt_with_body(&body);
    let mut cur = Cursor::new(f);

    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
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
fn edge_uses_decode_typed_reference_nurbs_curve() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    let mut body = triangle_body();
    body.extend(typed_nurbs_curve_carrier(170, 171));
    let edge = body
        .windows(2)
        .position(|window| window == [0x00, 0x10])
        .expect("edge-use");
    body[edge + 24..edge + 26].copy_from_slice(&170u16.to_be_bytes());

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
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
fn reused_carrier_attribute_resolves_by_geometry_kind() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let mut body = triangle_body();
    let bridge = body
        .windows(2)
        .position(|window| window == [0x00, 0x0e])
        .expect("bridge");
    body[bridge + 26..bridge + 28].copy_from_slice(&70u16.to_be_bytes());
    let edge = body
        .windows(2)
        .position(|window| window == [0x00, 0x10])
        .expect("edge-use");
    body[edge + 24..edge + 26].copy_from_slice(&70u16.to_be_bytes());
    body.extend(line_carrier(70, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    body.extend(plane_carrier(
        70,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    assert!(matches!(
        result.ir().geometry.curves[0].geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ));
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    ));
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
fn tolerant_edge_without_its_fin_curve_is_a_tolerant_edge_loss() {
    let mut body = triangle_body();
    let edge = body
        .windows(4)
        .position(|window| window == [0x00, 0x10, 0x00, 40])
        .expect("EDGE 40")
        + 2;
    body[edge + 8..edge + 16].copy_from_slice(&2e-8_f64.to_be_bytes());
    body[edge + 22..edge + 24].copy_from_slice(&1u16.to_be_bytes());

    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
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

#[test]
fn decode_removes_edges_and_vertices_from_a_rejected_loop() {
    let mut body = triangle_body();
    body.extend(plane_carrier(
        200,
        [2.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend(bridge(110, 120, 200));
    body.extend(loop_head(120, 130, 110));
    body.extend(coedge(130, 120, 131, 150, 0, 140, false));
    body.extend(coedge(131, 120, 132, 151, 0, 141, false));
    body.extend(coedge(132, 120, 130, 152, 0, 142, false));
    body.extend(edge_use(140, 0));
    body.extend(edge_use(141, 0));
    body.extend(edge_use(142, 0));
    body.extend(vertex_use(150, 160));
    body.extend(vertex_use(151, 161));
    body.extend(vertex_use(152, 162));
    body.extend(world_point(160, [2.0, 0.0, 0.0]));
    body.extend(world_point(161, [3.0, 0.0, 0.0]));

    crate::test_support::parasolid::complete_fixture_vertex_owners(&mut body);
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

fn patch_fin_ref(body: &mut [u8], attr: u16, slot: usize, value: u16) {
    let id = attr.to_be_bytes();
    let at = body
        .windows(4)
        .position(|window| {
            window[0] == 0x00 && window[1] == 0x11 && window[2] == id[0] && window[3] == id[1]
        })
        .expect("synthetic FIN record");
    let start = at + 4 + 2 * slot;
    body[start..start + 2].copy_from_slice(&value.to_be_bytes());
}

fn patch_edge_use_canonical(body: &mut [u8], attr: u16, canonical: u16) {
    let id = attr.to_be_bytes();
    let at = body
        .windows(4)
        .position(|window| {
            window[0] == 0x00 && window[1] == 0x10 && window[2] == id[0] && window[3] == id[1]
        })
        .expect("synthetic edge-use record");
    body[at + 18..at + 20].copy_from_slice(&canonical.to_be_bytes());
}

/// A boundary dummy FIN: loop and sibling links are null sentinels, the
/// start vertex-use names the sheet edge start, and `other` names the
/// walked reciprocal partner.
fn boundary_dummy_fin(attr: u16, start_vuse: u16, partner: u16, edge: u16) -> Vec<u8> {
    framed_topology_fin(
        attr,
        [0, 0, 0, 0, start_vuse, partner, edge, 0, 0],
        false,
        false,
        false,
    )
}

#[test]
fn dummy_partner_recovers_sheet_boundary_edge() {
    let mut body = triangle_body();
    patch_fin_ref(&mut body, 30, 5, 33);
    patch_edge_use_canonical(&mut body, 40, 33);
    body.extend(boundary_dummy_fin(33, 51, 30, 40));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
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
fn dummy_partner_mismatch_withholds_the_edge() {
    let mut body = triangle_body();
    patch_fin_ref(&mut body, 30, 5, 33);
    patch_edge_use_canonical(&mut body, 40, 33);
    body.extend(boundary_dummy_fin(33, 50, 30, 40));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert_eq!(
        super::given_up(
            &result,
            &[
                crate::brep::graph::FIN_PARTNERS_UNCORROBORATED,
                crate::brep::graph::LOOP_FIN_UNREAD,
            ]
        ),
        1
    );
}

#[test]
fn dummy_partner_null_nose_withholds_the_edge() {
    let mut body = triangle_body();
    patch_fin_ref(&mut body, 30, 5, 33);
    patch_edge_use_canonical(&mut body, 40, 33);
    body.extend(boundary_dummy_fin(33, 1, 30, 40));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert_eq!(
        super::given_up(
            &result,
            &[
                crate::brep::graph::FIN_PARTNERS_UNCORROBORATED,
                crate::brep::graph::LOOP_FIN_UNREAD,
            ]
        ),
        1
    );
}

fn patch_vertex_ref(body: &mut [u8], attr: u16, slot: usize, value: u16) {
    let id = attr.to_be_bytes();
    let at = body
        .windows(4)
        .position(|window| {
            window[0] == 0x00 && window[1] == 0x12 && window[2] == id[0] && window[3] == id[1]
        })
        .expect("synthetic VERTEX record");
    let start = at + 8 + 2 * slot;
    body[start..start + 2].copy_from_slice(&value.to_be_bytes());
}

fn null_nose_dummy_body(ring: &[(u16, u16)]) -> Vec<u8> {
    let mut body = triangle_body();
    patch_fin_ref(&mut body, 30, 5, 33);
    patch_edge_use_canonical(&mut body, 40, 33);
    body.extend(boundary_dummy_fin(33, 1, 30, 40));
    for &(vertex, first_fin) in ring {
        patch_vertex_ref(&mut body, vertex, 1, first_fin);
    }
    body
}

fn decode_body(body: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(body)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

fn uncorroborated(result: &cadmpeg_ir::codec::DecodeResult) -> usize {
    super::given_up(
        result,
        &[
            crate::brep::graph::FIN_PARTNERS_UNCORROBORATED,
            crate::brep::graph::LOOP_FIN_UNREAD,
        ],
    )
}

/// The loop of fins 30, 31 and 32 linked forward: each `refs[2]` is the
/// FIN whose `refs[3]` names it back, so every FIN's `refs[4]` is its end.
fn forward_linked_dummy_body(ring: &[(u16, u16)]) -> Vec<u8> {
    let mut body = null_nose_dummy_body(ring);
    for (fin, forward) in [(30, 32), (31, 30), (32, 31)] {
        patch_fin_ref(&mut body, fin, 2, forward);
    }
    body
}

#[test]
fn dummy_partner_null_nose_takes_the_vertex_fin_ring() {
    // The loop is not forward linked: FIN 30 runs from vertex-use 50 to 51,
    // so the dummy runs from 51 to 50 and ends at 50, the partner's own
    // pointer. Naming the dummy at 50 corroborates it.
    for links in [&[][..], &[(31, 8, 33)][..]] {
        let first = if links.is_empty() { 33 } else { 31 };
        let mut body = null_nose_dummy_body(&[(50, first)]);
        for &(fin, slot, value) in links {
            patch_fin_ref(&mut body, fin, slot, value);
        }
        let result = decode_body(&body);

        let [face] = &result.ir().geometry.faces[..] else {
            panic!("the face is kept");
        };
        assert!(!face.loops.is_partial());
        assert_eq!(result.ir().geometry.edges.len(), 3);
        assert_eq!(uncorroborated(&result), 0);
        assert!(cadmpeg_ir::validate_neutral(result.ir())
            .expect("validate the neutral model")
            .is_ok());
    }
}

#[test]
fn dummy_partner_null_nose_on_another_vertex_fin_ring_withholds_the_edge() {
    // Naming the dummy at 51, the partner's end, would make both FINs end
    // at one vertex-use. Two vertex fin rings naming it is ambiguous.
    for ring in [&[(51, 33)][..], &[(50, 33), (51, 33)][..]] {
        let result = decode_body(&null_nose_dummy_body(ring));

        let [face] = &result.ir().geometry.faces[..] else {
            panic!("the face is kept");
        };
        assert!(face.loops.is_partial());
        assert_eq!(uncorroborated(&result), 1);
    }
}

#[test]
fn stored_dummy_pointer_outside_a_forward_linked_loop_ignores_the_vertex_fin_ring() {
    // The loop is not forward linked, so the dummy's stored pointer 51 is
    // its start, and the fin ring of VERTEX 51 names the FINs that end there.
    // With the partner's ring order supplying no vertex-use, the ring cannot
    // corroborate the pointer.
    let mut body = triangle_body();
    patch_fin_ref(&mut body, 30, 5, 33);
    patch_edge_use_canonical(&mut body, 40, 33);
    body.extend(boundary_dummy_fin(33, 51, 30, 40));
    patch_fin_ref(&mut body, 31, 4, 1);
    patch_vertex_ref(&mut body, 51, 1, 33);
    let result = decode_body(&body);

    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(uncorroborated(&result), 1);
}

#[test]
fn forward_linked_dummy_partner_takes_the_vertex_fin_ring_at_the_partner_start() {
    // The forward-linked ring runs 30, 32, 31. FIN 30 ends at 50 and starts
    // at the end of the previous FIN, 51, so the dummy ends at 51. Naming it
    // at 50 would end both FINs together.
    let admitted = decode_body(&forward_linked_dummy_body(&[(51, 33)]));
    assert_eq!(uncorroborated(&admitted), 0);
    let withheld = decode_body(&forward_linked_dummy_body(&[(50, 33)]));
    assert_eq!(uncorroborated(&withheld), 1);
}

#[test]
fn unpaired_forward_link_keeps_the_ring_and_charges_the_assumption() {
    // FIN 30 names FIN 31, a FIN of the loop that does not name it back, or
    // FIN 99, which no record states.
    for forward in [31, 99] {
        let mut body = triangle_body();
        patch_fin_ref(&mut body, 30, 2, forward);
        let result = SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&body)),
                &DecodeOptions::default(),
            )
            .unwrap();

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
            .filter(|loss| loss.code == SldprtLossCode::TopologyFinLinkUnpairedAssumed.kind())
            .collect::<Vec<_>>();
        let [charge] = charges[..] else {
            panic!("one loss states the assumption: {charges:#?}");
        };
        assert!(
            charge.message.starts_with("1 loop(s) "),
            "{}",
            charge.message
        );
        assert!(
            !result.report().losses.iter().any(|loss| loss.code
                == cadmpeg_ir::unknown::part::record_undecoded_kind()
                && loss.message.contains("loop#20")),
            "forward link {forward}"
        );
    }
}

#[test]
fn vertexless_ring_edge_without_reciprocal_partner_is_withheld() {
    let mut body = Vec::new();
    body.extend(plane_carrier(
        100,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    body.extend(circle_carrier(200, [1.0, 2.0, 0.0], [0.0, 0.0, 1.0], 0.5));
    body.extend(bridge(10, 20, 100));
    body.extend(loop_head(20, 30, 10));
    body.extend(coedge(30, 20, 30, 1, 0, 40, false));
    body.extend(edge_use(40, 200));
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(
        super::given_up(&result, &[crate::brep::graph::RING_EDGE_WITHHELD]),
        1
    );
}

/// FIN 32 has a null backward link, so the ring of the only loop does not
/// close.
#[test]
fn a_face_whose_loop_ring_breaks_keeps_a_partial_loop_list() {
    let mut body = triangle_body();
    patch_fin_ref(&mut body, 32, 3, 0);
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();

    let [face] = &result.ir().geometry.faces[..] else {
        panic!("the face is kept");
    };
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert!(result.ir().geometry.loops.is_empty());
    assert_eq!(
        super::given_up(&result, &[crate::brep::graph::FACE_WITHHELD]),
        0
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
            .filter(|loss| loss.message.starts_with("record sldprt:brep:loop#20 "))
            .count(),
        1
    );
}

/// A FACE that stores no loop covers a whole sphere. Its surface marker
/// reverses its face sense, as its bridge marker does.
#[test]
fn a_face_that_stores_no_loop_covers_its_sphere() {
    use crate::test_support::parasolid::sphere_carrier;
    use cadmpeg_ir::topology::Sense;

    let decode = |surface: Vec<u8>, loop_attr: u16, bridge_marker: u8| {
        let mut face = bridge(10, loop_attr, 100);
        face[28] = bridge_marker;
        let body = [surface, face].concat();
        SldprtCodec
            .decode(
                &mut Cursor::new(sldprt_with_body(&body)),
                &DecodeOptions::default(),
            )
            .unwrap()
    };
    let sphere = |marker: u8| {
        let mut carrier = sphere_carrier(100, [0.0; 3], 1.0);
        carrier[18] = marker;
        carrier
    };
    let withheld = |result: &cadmpeg_ir::codec::DecodeResult| {
        super::given_up(result, &[crate::brep::graph::FACE_WITHHELD]) == 1
    };

    for (bridge_marker, sense) in [(0x2d, Sense::Forward), (0x2b, Sense::Reversed)] {
        let result = decode(sphere(0x2d), 1, bridge_marker);
        let faces = &result.ir().geometry.faces;
        assert_eq!(faces.len(), 1);
        assert!(faces[0].loops.stated().next().is_none());
        assert_eq!(faces[0].sense, sense);
        assert!(!withheld(&result));
    }
    let stored_loop = decode(sphere(0x2b), 20, 0x2b);
    let [face] = &stored_loop.ir().geometry.faces[..] else {
        panic!("the face that names a loop is kept");
    };
    assert!(face.loops.is_partial());
    assert!(!withheld(&stored_loop));
    let plane = decode(
        plane_carrier(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        1,
        0x2b,
    );
    assert!(plane.ir().geometry.faces.is_empty());
    assert!(withheld(&plane));
}
