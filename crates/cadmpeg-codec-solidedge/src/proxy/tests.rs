// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use super::{edge_line, vertex_point, EdgeLine};

/// Agreement of a computed millimetre value with the hand-computed one.
const EPS_MM: f64 = 1e-9;

/// A proxy of `len` bytes whose geometry record is a straight edge with the
/// fields in metres. The geometry class identifier ends at offset 104 + 16.
fn proxy(len: usize, start: [f64; 3], direction: [f64; 3], length: f64) -> Vec<u8> {
    const IDENTIFIER_AT: usize = 104;
    let tail = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
    let mut bytes = vec![0_u8; len];
    bytes[IDENTIFIER_AT + 6..IDENTIFIER_AT + 16].copy_from_slice(&tail);
    bytes[IDENTIFIER_AT + 16] = 3;
    let mut put = |at: usize, values: &[f64]| {
        for (index, value) in values.iter().enumerate() {
            let start = at + index * 8;
            bytes[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
    };
    put(121, &start);
    put(145, &direction);
    put(177, &[length]);
    bytes
}

#[test]
fn a_straight_edge_reads_in_millimetres() {
    let bytes = proxy(559, [0.010, 0.020, 0.030], [0.0, 1.0, 0.0], 0.040);
    let line = edge_line(&bytes).unwrap();
    assert!((line.start.x - 10.0).abs() <= EPS_MM);
    assert!((line.start.y - 20.0).abs() <= EPS_MM);
    assert!((line.start.z - 30.0).abs() <= EPS_MM);
    assert!((line.length - 40.0).abs() <= EPS_MM);
    let end = line.end();
    assert!((end.x - 10.0).abs() <= EPS_MM);
    assert!((end.y - 60.0).abs() <= EPS_MM);
    assert!((end.z - 30.0).abs() <= EPS_MM);
}

#[test]
fn a_proxy_of_another_size_reads_by_its_geometry_record() {
    // The geometry record, not the object length, selects the reader (§7.6).
    let bytes = proxy(560, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    let line = edge_line(&bytes).unwrap();
    assert!((line.length - 10.0).abs() <= EPS_MM);
}

#[test]
fn a_proxy_without_a_geometry_class_identifier_is_not_an_edge() {
    assert_eq!(edge_line(&[0_u8; 559]), None);
}

#[test]
fn a_proxy_that_ends_inside_its_edge_record_is_not_an_edge() {
    let bytes = proxy(559, [0.010, 0.020, 0.030], [0.0, 1.0, 0.0], 0.040);
    assert_eq!(edge_line(&bytes[..177]), None);
}

#[test]
fn a_vertex_proxy_reads_its_point_in_millimetres() {
    let mut bytes = vec![0_u8; 40];
    bytes[6..16].copy_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    for (index, value) in [0.001_f64, 0.002, 0.003].iter().enumerate() {
        let at = 16 + index * 8;
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }
    let point = vertex_point(&bytes).unwrap();
    assert!((point.x - 1.0).abs() <= EPS_MM);
    assert!((point.y - 2.0).abs() <= EPS_MM);
    assert!((point.z - 3.0).abs() <= EPS_MM);
}

#[test]
fn a_direction_that_is_not_a_unit_vector_is_not_an_edge() {
    let bytes = proxy(559, [0.0; 3], [2.0, 0.0, 0.0], 0.010);
    assert_eq!(edge_line(&bytes), None);
}

#[test]
fn a_zero_length_is_not_an_edge() {
    let bytes = proxy(559, [0.0; 3], [1.0, 0.0, 0.0], 0.0);
    assert_eq!(edge_line(&bytes), None::<EdgeLine>);
}

/// A proxy of `len` bytes whose geometry record starts at `len` - 439.
fn tailed_proxy(len: usize, start: [f64; 3], direction: [f64; 3], length: f64) -> Vec<u8> {
    let tail = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
    let mut bytes = vec![0_u8; len];
    let base = len - 438;
    bytes[base - 11..base - 1].copy_from_slice(&tail);
    bytes[base - 1] = 3;
    let mut put = |at: usize, values: &[f64]| {
        for (index, value) in values.iter().enumerate() {
            let start = at + index * 8;
            bytes[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
    };
    put(base, &start);
    put(base + 24, &direction);
    put(base + 56, &[length]);
    bytes
}

#[test]
fn proxies_of_563_and_575_bytes_read_by_their_geometry_record() {
    for len in [563, 575] {
        let bytes = tailed_proxy(len, [0.010, 0.020, 0.030], [-1.0, 0.0, 0.0], 0.040);
        let line = edge_line(&bytes).unwrap();
        assert!((line.start.y - 20.0).abs() <= EPS_MM);
        assert!((line.direction.x + 1.0).abs() <= EPS_MM);
        assert!((line.length - 40.0).abs() <= EPS_MM);
    }
}

#[test]
fn key_point_requires_the_vertex_geometry_class() {
    let mut bytes = vec![0_u8; 40];
    bytes[..16].copy_from_slice(&[
        0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a, 0xce, 0x11, 0x9a, 0x5e, 0x08, 0, 0x36, 0x9b, 0x41, 2,
    ]);
    assert!(super::key_point(&bytes).is_some());
    bytes[0] = 0x74;
    assert!(super::key_point(&bytes).is_none());
}

fn analytic(kind: u8) -> Vec<u8> {
    let mut bytes = vec![0; 113];
    bytes[6..16].copy_from_slice(&super::GEOMETRY_TAIL);
    bytes[..6].copy_from_slice(&match kind {
        15 => [0x92, 0xda, 0x66, 0x66, 0x16, 0x3a],
        16 => [0x16, 0x66, 0x43, 0x6b, 0x16, 0x3a],
        14 => [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a],
        _ => [0xbe, 0xda, 0xbe, 0x91, 0x16, 0x3a],
    });
    bytes[16] = kind;
    for (offset, values) in [
        (17, [0.01_f64, 0.02, 0.03]),
        (41, [0.0, 0.0, 1.0]),
        (65, [0.005, 0.0, 0.0]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            let at = offset + index * 8;
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes[89..97].copy_from_slice(&1.0_f64.to_le_bytes());
    bytes[105..113].copy_from_slice(&std::f64::consts::FRAC_PI_2.to_le_bytes());
    bytes
}

#[test]
fn circular_edge_states_a_circle_without_endpoints() {
    let witness = super::edge_witness(&analytic(15), 16).unwrap();
    assert!(
        matches!(&witness.curves[..], [cadmpeg_ir::geometry::InlineCurve::Circle(circle)] if (circle.radius().get() - 5.0).abs() < EPS_MM)
    );
    assert!(witness.endpoints.is_none());
}

#[test]
fn arc_states_a_circle_and_both_endpoints() {
    let witness = super::edge_witness(&analytic(16), 16).unwrap();
    assert_eq!(witness.curves.len(), 1);
    let endpoints = witness.endpoints.unwrap();
    assert!((endpoints[0].get().x - 15.0).abs() < EPS_MM);
    assert!((endpoints[1].get().y - 25.0).abs() < EPS_MM);
}

#[test]
fn planar_face_states_a_plane() {
    let mut bytes = analytic(14);
    bytes[65..73].copy_from_slice(&1.0_f64.to_le_bytes());
    assert!(matches!(
        super::face_witness(&bytes).unwrap().surface,
        Some(cadmpeg_ir::geometry::InlineSurface::Plane(_))
    ));
}

#[test]
fn cylindrical_face_states_a_cylinder() {
    assert!(matches!(
        super::face_witness(&analytic(23)).unwrap().surface,
        Some(cadmpeg_ir::geometry::InlineSurface::Cylinder(_))
    ));
}

#[test]
fn absent_geometry_keeps_the_pick_unread() {
    let object = crate::psm::Object {
        id: 1,
        form: 0,
        flags: 0,
        bytes: &[0; 20],
    };
    let (selection, read) =
        super::edge_selection::<cadmpeg_ir::design::selection::Ordered>(&object);
    assert!(!read);
    assert!(matches!(
        selection.picks,
        cadmpeg_ir::design::selection::Picks::Unread
    ));
    assert!(super::face_witness(object.bytes).is_none());
}

#[test]
fn unknown_edge_geometry_stays_unread() {
    assert!(super::edge_witness(&analytic(17), 16).is_none());
}

#[test]
fn invalid_circle_frame_stays_unread() {
    let mut bytes = analytic(15);
    bytes[57..65].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(super::edge_witness(&bytes, 16).is_none());
}

fn picks_of(bytes: &[u8]) -> (Vec<cadmpeg_ir::design::selection::Picked>, bool) {
    let object = crate::psm::Object {
        id: 1,
        form: 0,
        flags: 0,
        bytes,
    };
    let (selection, read) =
        super::edge_selection::<cadmpeg_ir::design::selection::Ordered>(&object);
    let cadmpeg_ir::design::selection::Picks::Named(picks) = selection.picks else {
        panic!("expected named picks");
    };
    (picks.into_vec(), read)
}

#[test]
fn each_geometry_record_of_an_edge_proxy_is_one_pick() {
    let mut bytes = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    bytes.extend(&proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..]);
    bytes.extend(analytic(16));
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    let ends: Vec<_> = picks
        .iter()
        .map(|pick| pick.witness.as_ref().unwrap().endpoints.unwrap()[1].get())
        .collect();
    assert_eq!(ends.len(), 3);
    assert!((ends[0].x - 10.0).abs() < EPS_MM);
    assert!((ends[1].y - 20.0).abs() < EPS_MM);
    assert!((ends[2].y - 25.0).abs() < EPS_MM);
}

#[test]
fn each_edge_record_that_does_not_read_is_a_named_pick() {
    let mut bytes = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    bytes.extend(analytic(17));
    bytes.extend(analytic(17));
    let (picks, read) = picks_of(&bytes);
    assert!(!read);
    let names: Vec<_> = picks
        .iter()
        .map(|pick| pick.native.as_ref().map(|name| name.value.clone()))
        .collect();
    let named = |index| {
        Some(cadmpeg_ir::design::names::NativeNameValue::Integers(vec![
            1, index,
        ]))
    };
    assert_eq!(names, [None, named(1), named(2)]);
    assert!(picks[0].witness.is_some());
}

#[test]
fn a_repeated_edge_record_is_one_pick() {
    let record = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    let (picks, read) = picks_of(&[record.clone(), record].concat());
    assert!(read);
    assert_eq!(picks.len(), 1);
}

/// A spline face of 3 by 2 poles, of degree 2 in u and 1 in v, with its
/// geometry class identifier. Pole (u, v) is at (10u, 20v, 0) mm.
fn spline_face(flag: u32, weights: &[f64]) -> Vec<u8> {
    let mut bytes = vec![0xa0, 0x09, 0x1d, 0x96, 0x16, 0x3a];
    bytes.extend(super::GEOMETRY_TAIL);
    bytes.push(24);
    let reals = |bytes: &mut Vec<u8>, values: &[f64]| {
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
    };
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(2_u32.to_le_bytes());
    for v in [0.0, 0.02] {
        for u in [0.0, 0.01, 0.02] {
            reals(&mut bytes, &[u, v, 0.0]);
        }
    }
    bytes.extend(flag.to_le_bytes());
    reals(&mut bytes, weights);
    bytes.extend(6_u32.to_le_bytes());
    reals(&mut bytes, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    bytes.extend(4_u32.to_le_bytes());
    reals(&mut bytes, &[0.0, 0.0, 1.0, 1.0]);
    bytes
}

fn spline_of(bytes: &[u8]) -> cadmpeg_ir::geometry::nurbs::NurbsSurface {
    match super::face_witness(bytes).unwrap().surface {
        Some(cadmpeg_ir::geometry::InlineSurface::Nurbs(surface)) => surface,
        other => panic!("expected a spline surface, found {other:?}"),
    }
}

#[test]
fn a_spline_face_states_its_poles_with_u_fastest() {
    let surface = spline_of(&spline_face(0, &[]));
    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert!(surface.weights().is_none());
    let pole = surface.pole(2, 1).unwrap().get();
    assert!((pole.x - 20.0).abs() < EPS_MM);
    assert!((pole.y - 20.0).abs() < EPS_MM);
}

#[test]
fn a_rational_spline_face_states_weights_in_pole_order() {
    let surface = spline_of(&spline_face(1, &[1.0, 0.5, 1.0, 1.0, 0.25, 1.0]));
    let weights = surface.weights().unwrap();
    assert_eq!(weights[1][0].get(), 0.5);
    assert_eq!(weights[1][1].get(), 0.25);
    let pole = surface.pole(1, 1).unwrap().get();
    assert!((pole.x - 10.0).abs() < EPS_MM);
    assert!((pole.y - 20.0).abs() < EPS_MM);
}

#[test]
fn an_invalid_spline_face_states_no_surface() {
    assert!(super::face_witness(&spline_face(2, &[])).is_none());
    assert!(super::face_witness(&spline_face(1, &[1.0, 0.0, 1.0, 1.0, 1.0, 1.0])).is_none());
    let whole = spline_face(0, &[]);
    assert!(super::face_witness(&whole[..whole.len() - 1]).is_none());
    for (at, count) in [(17, 0_u32), (17, u32::MAX), (21, 3), (173, 5)] {
        let mut bytes = whole.clone();
        bytes[at..at + 4].copy_from_slice(&count.to_le_bytes());
        assert!(super::face_witness(&bytes).is_none(), "{at} {count}");
    }
}

fn faces_of(count: u32, records: &[u8]) -> (usize, bool) {
    let bytes = crate::test_support::topology_proxy(10, 1, count, records);
    let object = crate::psm::Object {
        id: 1,
        form: 0,
        flags: 0,
        bytes: &bytes,
    };
    let (selection, complete) =
        super::face_selection::<cadmpeg_ir::design::selection::Unordered>(&object);
    let picks = match selection.picks {
        cadmpeg_ir::design::selection::Picks::Named(picks) => picks.into_vec().len(),
        _ => 0,
    };
    (picks, complete)
}

#[test]
fn a_face_selection_is_complete_when_each_stated_record_reads() {
    let cylinder = analytic(23);
    let spline = spline_face(0, &[]);
    let both = [cylinder.clone(), spline].concat();
    assert_eq!(faces_of(2, &both), (2, true));
    assert_eq!(faces_of(3, &both), (2, false));
    let unread = [cylinder, analytic(17)].concat();
    assert_eq!(faces_of(2, &unread), (2, false));
    assert_eq!(faces_of(0, &[]), (0, false));
}

#[test]
fn two_faces_on_one_cylinder_are_two_picks() {
    let both = [analytic(23), analytic(23)].concat();
    assert_eq!(faces_of(2, &both), (2, true));
}

#[test]
fn a_record_of_an_edge_leaves_a_face_selection_unread() {
    let mixed = [analytic(23), analytic(16)].concat();
    assert_eq!(faces_of(2, &mixed), (0, false));
}

#[test]
fn a_whole_body_proxy_states_its_body_identifier() {
    let body = crate::test_support::topology_proxy(15, 7, 0, &[]);
    assert_eq!(super::picked_body(&body), Some(7));
    for (at, value) in [(16, 0), (17, 1), (30, 1)] {
        let mut other = body.clone();
        other[at] = value;
        assert_eq!(super::picked_body(&other), None);
    }
    assert_eq!(super::picked_body(&body[..24]), None);
}

/// The poles of a cubic edge from (10, 0, 0) mm to (40, 0, 0) mm.
const CUBIC: [[f64; 3]; 4] = [
    [0.010, 0.0, 0.0],
    [0.020, 0.005, 0.0],
    [0.030, 0.005, 0.0],
    [0.040, 0.0, 0.0],
];
const CUBIC_KNOTS: [f64; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

fn spline_edge_of(
    witness: &cadmpeg_ir::design::selection::Witness,
) -> &cadmpeg_ir::geometry::nurbs::NurbsCurve {
    match witness.curves.as_slice() {
        [cadmpeg_ir::geometry::InlineCurve::Nurbs(curve)] => curve,
        other => panic!("expected one spline curve, found {other:?}"),
    }
}

#[test]
fn a_spline_edge_states_its_curve_and_its_ends_in_millimetres() {
    let bytes = crate::test_support::spline_edge_record(0, &CUBIC, &CUBIC_KNOTS);
    let witness = super::edge_witness(&bytes, 16).unwrap();
    let curve = spline_edge_of(&witness);
    assert_eq!((curve.degree(), curve.pole_count()), (3, 4));
    let [start, end] = witness.endpoints.unwrap();
    let (start, end) = (start.get(), end.get());
    assert!((start.x - 10.0).abs() < EPS_MM && start.y.abs() < EPS_MM);
    assert!((end.x - 40.0).abs() < EPS_MM && end.y.abs() < EPS_MM);
}

#[test]
fn a_spline_edge_can_start_at_a_nonzero_knot() {
    // The edge is a part of a longer curve; its knots keep their values.
    let knots = [0.25, 0.25, 0.25, 0.25, 0.75, 0.75, 0.75, 0.75];
    let bytes = crate::test_support::spline_edge_record(0, &CUBIC, &knots);
    assert!(super::edge_witness(&bytes, 16).unwrap().endpoints.is_some());
}

#[test]
fn a_spline_edge_without_known_ends_states_its_curve_only() {
    let unclamped = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
    let closed = [CUBIC[0], CUBIC[1], CUBIC[2], CUBIC[0]];
    for (poles, knots) in [(&CUBIC, &unclamped), (&closed, &CUBIC_KNOTS)] {
        let bytes = crate::test_support::spline_edge_record(0, poles, knots);
        let witness = super::edge_witness(&bytes, 16).unwrap();
        assert_eq!(spline_edge_of(&witness).pole_count(), 4);
        assert!(witness.endpoints.is_none());
    }
}

#[test]
fn an_invalid_spline_edge_stays_unread() {
    let whole = crate::test_support::spline_edge_record(0, &CUBIC, &CUBIC_KNOTS);
    // The geometry class, the pole count, the flag and the knot count.
    for (at, value) in [
        (0, 0),
        (17, 0),
        (17, u32::MAX),
        (117, 1),
        (121, 4),
        (121, u32::MAX),
    ] {
        let mut bytes = whole.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(super::edge_witness(&bytes, 16).is_none(), "{at} {value}");
    }
    assert!(super::edge_witness(&whole[..whole.len() - 14], 16).is_none());
    let falling = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.5];
    let bytes = crate::test_support::spline_edge_record(0, &CUBIC, &falling);
    assert!(super::edge_witness(&bytes, 16).is_none());
}

#[test]
fn a_chain_of_a_line_and_two_spline_edges_is_three_picks() {
    let mut bytes = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010);
    bytes.extend(crate::test_support::spline_edge_record(
        0,
        &CUBIC,
        &CUBIC_KNOTS,
    ));
    bytes.extend(crate::test_support::spline_edge_record(
        0,
        &[[0.040, 0.0, 0.0], [0.040, 0.010, 0.0]],
        &[0.0, 0.0, 1.0, 1.0],
    ));
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    let ends: Vec<_> = picks
        .iter()
        .map(|pick| pick.witness.as_ref().unwrap().endpoints.unwrap())
        .collect();
    assert_eq!(ends.len(), 3);
    for pair in ends.windows(2) {
        assert!((pair[0][1].get().x - pair[1][0].get().x).abs() < EPS_MM);
    }
}

#[test]
fn circular_edge_ends_at_offset_85_and_ignores_following_bytes() {
    let mut bytes = analytic(15);
    bytes[97..101].copy_from_slice(&0_u32.to_le_bytes());
    bytes[101..105].copy_from_slice(&0x92da_6666_u32.to_le_bytes());
    let witness = super::edge_witness(&bytes, 16).unwrap();
    assert!(
        matches!(&witness.curves[..], [cadmpeg_ir::geometry::InlineCurve::Circle(circle)] if (circle.radius().get() - 5.0).abs() < EPS_MM)
    );
    assert!(witness.endpoints.is_none());
    bytes[97..101].copy_from_slice(&1_u32.to_le_bytes());
    assert!(super::edge_witness(&bytes, 16).is_none());
}

#[test]
fn arc_uses_its_stored_start_angle_and_supports_wrap_around() {
    let mut bytes = analytic(16);
    bytes[97..105].copy_from_slice(&std::f64::consts::FRAC_PI_2.to_le_bytes());
    bytes[105..113].copy_from_slice(&std::f64::consts::PI.to_le_bytes());
    let witness = super::edge_witness(&bytes, 16).unwrap();
    let [start, end] = witness.endpoints.unwrap();
    assert!((start.get().x - 10.0).abs() < EPS_MM);
    assert!((start.get().y - 25.0).abs() < EPS_MM);
    assert!((end.get().x - 5.0).abs() < EPS_MM);
    assert!((end.get().y - 20.0).abs() < EPS_MM);

    bytes[97..105].copy_from_slice(&(3.0 * std::f64::consts::FRAC_PI_2).to_le_bytes());
    bytes[105..113].copy_from_slice(&0.0_f64.to_le_bytes());
    let [start, end] = super::edge_witness(&bytes, 16).unwrap().endpoints.unwrap();
    assert!((start.get().x - 10.0).abs() < EPS_MM);
    assert!((start.get().y - 15.0).abs() < EPS_MM);
    assert!((end.get().x - 15.0).abs() < EPS_MM);
    assert!((end.get().y - 20.0).abs() < EPS_MM);

    for bad in [f64::NAN, f64::INFINITY] {
        let mut invalid = bytes.clone();
        invalid[97..105].copy_from_slice(&bad.to_le_bytes());
        assert!(super::edge_witness(&invalid, 16).is_none());
        let mut invalid_end = bytes.clone();
        invalid_end[105..113].copy_from_slice(&bad.to_le_bytes());
        assert!(super::edge_witness(&invalid_end, 16).is_none());
    }
}

fn edge_moniker(
    tag: u8,
    guids: &[[u8; 16]],
    side0: &[(u32, u32)],
    side1: &[(u32, u32)],
) -> Vec<u8> {
    let mut out = vec![0x02, 0x93, tag, 0x02];
    out.extend(1_u32.to_le_bytes());
    out.extend([0xff; 4]);
    out.push(0x02);
    out.extend(u32::try_from(guids.len()).unwrap().to_le_bytes());
    for guid in guids {
        out.extend(guid);
    }
    for side in [side0, side1] {
        out.extend(u32::try_from(side.len()).unwrap().to_le_bytes());
        for &(gi, fi) in side {
            out.extend(gi.to_le_bytes());
            out.extend(fi.to_le_bytes());
        }
    }
    out
}

fn with_stated_count(header: &[u8], count: u32, geometry: &[u8]) -> Vec<u8> {
    let mut bytes = header.to_vec();
    bytes.extend(count.to_le_bytes());
    bytes.extend([0_u8; 5]);
    bytes.extend(geometry);
    bytes
}

#[test]
fn edge_picks_preserve_matching_monikers_verbatim() {
    let g0 = [0x11_u8; 16];
    let g1 = [0x22_u8; 16];
    let m0 = edge_moniker(0x42, &[g0, g1], &[(0, 2), (1, 0)], &[(0, 1)]);
    let m1 = edge_moniker(0x42, &[g0], &[(0, 3)], &[(0, 4)]);
    let mut header = vec![0_u8; 20];
    header.extend(&m0);
    header.extend(&[0xaa, 0xbb]);
    header.extend(&m1);
    let geometry = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let bytes = with_stated_count(&header, 2, &geometry);
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    assert_eq!(picks.len(), 2);
    let stored: Vec<_> = picks
        .iter()
        .map(|pick| match &pick.native.as_ref().unwrap().value {
            cadmpeg_ir::design::names::NativeNameValue::Bytes(raw) => raw.0.clone(),
            other => panic!("expected bytes, found {other:?}"),
        })
        .collect();
    assert_eq!(stored, vec![m0, m1]);
}

#[test]
fn edge_picks_omit_monikers_when_counts_tags_or_indices_disagree() {
    let g0 = [0x33_u8; 16];
    let m0 = edge_moniker(0x42, &[g0], &[(0, 1)], &[(0, 2)]);
    let m_other_43 = edge_moniker(0x43, &[g0], &[(0, 1)], &[(0, 2)]);
    let m_compound = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    let m_no_guid = edge_moniker(0x42, &[], &[(0, 1)], &[(0, 2)]);
    let m_bad_guid = edge_moniker(0x42, &[g0], &[(1, 1)], &[(0, 2)]);
    let m_empty_side = edge_moniker(0x42, &[g0], &[], &[(0, 2)]);
    let geom_two = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    for (stated, header) in [
        (2, m0.clone()),
        (2, [m0.clone(), m0.clone(), m0.clone()].concat()),
        (3, [m0.clone(), m0.clone()].concat()),
        (2, [m0.clone(), m_other_43].concat()),
        (2, [m0.clone(), m_compound].concat()),
        (2, [m0.clone(), m_no_guid].concat()),
        (2, [m0.clone(), m_bad_guid].concat()),
        (2, [m0, m_empty_side].concat()),
    ] {
        let bytes = with_stated_count(&header, stated, &geom_two);
        let (picks, read) = picks_of(&bytes);
        assert!(read);
        assert_eq!(picks.len(), 2);
        assert!(picks.iter().all(|pick| pick.native.is_none()));
    }
}

#[test]
fn repeated_edge_records_with_identical_monikers_emit_one_pick() {
    let g0 = [0x44_u8; 16];
    let m0 = edge_moniker(0x42, &[g0], &[(0, 1)], &[(0, 2)]);
    let geom = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec();
    let bytes = with_stated_count(
        &[m0.clone(), m0].concat(),
        2,
        &[geom.clone(), geom].concat(),
    );
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    assert_eq!(picks.len(), 1);
    assert!(picks[0].native.is_some());
}
