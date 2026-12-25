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

fn pair_list_bytes(pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut out = u32::try_from(pairs.len()).unwrap().to_le_bytes().to_vec();
    for &(gi, fi) in pairs {
        out.extend(gi.to_le_bytes());
        out.extend(fi.to_le_bytes());
    }
    out
}

fn moniker_head(kind: u8, tag: u8, guids: &[[u8; 16]]) -> Vec<u8> {
    let mut out = vec![kind, 0x93, tag, 0x02];
    out.extend(1_u32.to_le_bytes());
    out.extend([0xff; 4]);
    out.push(0x02);
    out.extend(u32::try_from(guids.len()).unwrap().to_le_bytes());
    for guid in guids {
        out.extend(guid);
    }
    out
}

fn edge_moniker(
    tag: u8,
    guids: &[[u8; 16]],
    side0: &[(u32, u32)],
    side1: &[(u32, u32)],
) -> Vec<u8> {
    let mut out = moniker_head(0x02, tag, guids);
    out.extend(pair_list_bytes(side0));
    out.extend(pair_list_bytes(side1));
    out
}

fn face_moniker(tag: u8, guids: &[[u8; 16]], pairs: &[(u32, u32)]) -> Vec<u8> {
    let mut out = moniker_head(0x01, tag, guids);
    out.extend(pair_list_bytes(pairs));
    out
}

fn wrap_list(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0x01, 0x93, 0x00, 0x00];
    out.extend(u32::try_from(items.len()).unwrap().to_le_bytes());
    for item in items {
        out.extend(item);
    }
    out
}

fn wrap_selector(name: &[u8], child: &[u8]) -> Vec<u8> {
    let mut out = vec![0x07, 0x93, 0x20, 0x00];
    out.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend(name);
    out.extend([0x01, 0x01]);
    out.extend(child);
    out
}

fn wrap_virtual_edge(name: &[u8], child: &[u8]) -> Vec<u8> {
    let mut out = vec![0x0e, 0x93, 0x20, 0x00];
    out.extend(1_u32.to_le_bytes());
    out.extend(u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend(name);
    out.push(0x00);
    out.extend([0xaa; 16]);
    out.extend(1_u32.to_le_bytes());
    out.extend([0x01, 0x01]);
    out.extend(child);
    out
}

fn framed_proxy(
    extended: bool,
    body_node: &[u8],
    footer_count: u32,
    footer_flag: u32,
    geometry: &[u8],
) -> Vec<u8> {
    let mut out = vec![0x51, 0x51, 0x18, 0x00];
    out.extend(1_u32.to_le_bytes());
    out.extend((if extended { 0x8000_0000_u32 } else { 0_u32 }).to_le_bytes());
    if extended {
        out.extend(0x2000_u32.to_le_bytes());
    }
    let payload_len = 1 + body_node.len() + 30;
    out.extend(u32::try_from(payload_len).unwrap().to_le_bytes());
    out.push(0xc8);
    out.extend(body_node);
    out.push(0xff);
    out.extend([0x55; 16]);
    out.extend(1_u32.to_le_bytes());
    out.extend(footer_count.to_le_bytes());
    out.extend(footer_flag.to_le_bytes());
    out.push(0x02);
    out.extend(geometry);
    out
}

fn framed_edge_proxy(
    extended: bool,
    body_node: &[u8],
    stated_count: u32,
    geometry: &[u8],
) -> Vec<u8> {
    framed_proxy(extended, body_node, stated_count, 0, geometry)
}

#[test]
fn edge_picks_preserve_matching_monikers_verbatim() {
    let g0 = [0x11_u8; 16];
    let g1 = [0x22_u8; 16];
    let m0 = edge_moniker(0x42, &[g0, g1], &[(0, 2), (1, 0)], &[(0, 1)]);
    let m1 = edge_moniker(0x42, &[g0], &[(0, 3)], &[(0, 4)]);
    let mut seq = vec![0x08, 0x93, 0x20, 0x00];
    seq.extend(wrap_list(&[wrap_selector(b"SEGetRoundableEdgeSeq\0", &m0)]));
    seq.extend(wrap_list(std::slice::from_ref(&m1)));
    let geometry = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let bytes = framed_edge_proxy(true, &seq, 2, &geometry);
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
    let mut m_three_list = edge_moniker(0x43, &[g0], &[(0, 1)], &[(0, 2)]);
    m_three_list.extend(pair_list_bytes(&[(0, 3)]));
    let mut m_compound_k1 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    m_compound_k1.extend(1_u32.to_le_bytes());
    m_compound_k1.extend(1_u32.to_le_bytes());
    m_compound_k1.extend(pair_list_bytes(&[(0, 3)]));
    m_compound_k1.extend(pair_list_bytes(&[(0, 4)]));
    let mut m_compound_k2 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    m_compound_k2.extend(2_u32.to_le_bytes());
    m_compound_k2.extend(1_u32.to_le_bytes());
    m_compound_k2.extend(pair_list_bytes(&[(0, 3)]));
    m_compound_k2.extend(pair_list_bytes(&[(0, 4)]));
    m_compound_k2.extend(pair_list_bytes(&[(0, 5)]));
    let m_no_guid = edge_moniker(0x42, &[], &[(0, 1)], &[(0, 2)]);
    let m_bad_guid = edge_moniker(0x42, &[g0], &[(1, 1)], &[(0, 2)]);
    let m_empty_side = edge_moniker(0x42, &[g0], &[], &[(0, 2)]);
    let geom_two = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let seq_two = |a: Vec<u8>, b: Vec<u8>| {
        let mut out = vec![0x08, 0x93, 0x20, 0x00];
        out.extend(wrap_list(&[a, b]));
        out
    };
    for (stated, body) in [
        (2, m0.clone()),
        (
            2,
            seq_two(m0.clone(), m0.clone())
                .into_iter()
                .chain(wrap_list(std::slice::from_ref(&m0)))
                .collect(),
        ),
        (3, seq_two(m0.clone(), m0.clone())),
        (2, seq_two(m0.clone(), m_three_list)),
        (2, seq_two(m0.clone(), m_compound_k1)),
        (2, seq_two(m0.clone(), m_compound_k2)),
        (2, seq_two(m0.clone(), m_no_guid.clone())),
        (2, seq_two(m0.clone(), m_bad_guid)),
        (2, seq_two(m0.clone(), m_empty_side)),
        (
            2,
            wrap_virtual_edge(
                b"SEVirtualEdgeBindingFunction\0",
                &seq_two(m0, face_moniker(0x42, &[g0], &[(0, 1)])),
            ),
        ),
    ] {
        let bytes = framed_edge_proxy(false, &body, stated, &geom_two);
        let (picks, read) = picks_of(&bytes);
        assert!(read);
        assert_eq!(picks.len(), 2);
        assert!(picks.iter().all(|pick| pick.native.is_none()));
    }
    let mut bad_footer = framed_edge_proxy(false, &m_no_guid, 1, &geom_two[..geom_two.len() / 2]);
    let foot_end = bad_footer.len() - geom_two.len() / 2;
    bad_footer[foot_end - 1] = 0x03;
    let (picks, _) = picks_of(&bad_footer);
    assert!(picks.iter().all(|pick| pick.native.is_none()));
}

#[test]
fn repeated_edge_records_with_identical_monikers_emit_one_pick() {
    let g0 = [0x44_u8; 16];
    let m0 = edge_moniker(0x42, &[g0], &[(0, 1)], &[(0, 2)]);
    let mut seq = vec![0x08, 0x93, 0x20, 0x00];
    seq.extend(wrap_list(&[m0.clone(), m0]));
    let geom = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec();
    let bytes = framed_edge_proxy(false, &seq, 2, &[geom.clone(), geom].concat());
    let (picks, read) = picks_of(&bytes);
    assert!(read);
    assert_eq!(picks.len(), 1);
    assert!(picks[0].native.is_some());
}

#[test]
fn face_monikers_preserve_single_face_records_and_reject_compound_tags() {
    let g0 = [0x55_u8; 16];
    let f0 = face_moniker(0x42, &[g0], &[(0, 7)]);
    let wrapped = wrap_selector(b"JMGetSmoothFaceSeq\0", &f0);
    let mut plane = analytic(14);
    plane[65..73].copy_from_slice(&1.0_f64.to_le_bytes());
    let bytes = framed_proxy(true, &wrapped, 1, 1, &plane);
    assert_eq!(super::single_face_moniker(&bytes), Some(f0.as_slice()));
    let object = crate::psm::Object {
        id: 42,
        form: 0,
        flags: 0,
        bytes: &bytes,
    };
    let (sel, complete) =
        super::face_selection::<cadmpeg_ir::design::selection::Unordered>(&object);
    assert!(complete);
    let cadmpeg_ir::design::selection::Picks::Named(members) = sel.picks else {
        panic!("expected named picks");
    };
    assert_eq!(
        members.as_slice()[0].native.as_ref().unwrap().value,
        cadmpeg_ir::design::names::NativeNameValue::Bytes(cadmpeg_ir::design::names::Base64Bytes(
            f0
        ))
    );

    let mut f_compound = face_moniker(0x46, &[g0], &[(0, 1)]);
    f_compound.extend(2_u32.to_le_bytes());
    f_compound.extend(pair_list_bytes(&[(0, 2)]));
    f_compound.extend(pair_list_bytes(&[(0, 3)]));
    let compound_bytes = framed_proxy(false, &f_compound, 1, 0, &plane);
    assert_eq!(super::single_face_moniker(&compound_bytes), None);
}

#[test]
fn moniker_header_walks_three_list_compound_and_other_records_strictly() {
    let g0 = [0x66_u8; 16];
    let mut e43 = edge_moniker(0x43, &[g0], &[(0, 5)], &[(0, 0)]);
    e43.extend(pair_list_bytes(&[(0, 2)]));
    let mut e46 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    e46.extend(1_u32.to_le_bytes());
    e46.extend(1_u32.to_le_bytes());
    e46.extend(pair_list_bytes(&[(0, 3)]));
    e46.extend(pair_list_bytes(&[(0, 4)]));
    let mut e46_k12 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    e46_k12.extend(1_u32.to_le_bytes());
    e46_k12.extend(2_u32.to_le_bytes());
    e46_k12.extend(pair_list_bytes(&[(0, 3)]));
    e46_k12.extend(pair_list_bytes(&[(0, 4)]));
    e46_k12.extend(pair_list_bytes(&[(0, 5)]));
    let mut e46_k22 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    e46_k22.extend(2_u32.to_le_bytes());
    e46_k22.extend(2_u32.to_le_bytes());
    e46_k22.extend(pair_list_bytes(&[(0, 3)]));
    e46_k22.extend(pair_list_bytes(&[(0, 4)]));
    e46_k22.extend(pair_list_bytes(&[(0, 5)]));
    e46_k22.extend(pair_list_bytes(&[(0, 6)]));
    let mut other_49 = vec![0x04, 0x93, 0x49, 0x02];
    other_49.extend(0x13f_u32.to_le_bytes());
    other_49.extend(1_u32.to_le_bytes());
    other_49.push(0x02);
    other_49.extend(1_u32.to_le_bytes());
    other_49.extend(g0);
    other_49.extend(pair_list_bytes(&[(0, 0)]));
    let mut other_41 = other_49.clone();
    other_41[2] = 0x41;
    other_41[3] = 0x06;
    let geom = proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec();
    for rec in [e43, e46, e46_k12, e46_k22, other_49, other_41] {
        let bytes = framed_edge_proxy(false, &rec, 1, &geom);
        let first_class_at = super::geometry_at(&bytes).unwrap() - super::GEOMETRY_CLASS_BYTES;
        assert!(super::monikers::edge_monikers(&bytes, first_class_at, 1).is_none());
    }
}

#[test]
fn guid_ascii_round_trips_in_mixed_endian_order() {
    let text = "{23f3dcc5-ff10-49ee-b6c8-7c961d9168ed}\0";
    let binary = super::monikers::parse_guid_ascii(text.as_bytes()).unwrap();
    assert_eq!(
        binary,
        [
            0xc5, 0xdc, 0xf3, 0x23, 0x10, 0xff, 0xee, 0x49, 0xb6, 0xc8, 0x7c, 0x96, 0x1d, 0x91,
            0x68, 0xed
        ]
    );
    assert_eq!(
        cadmpeg_core::text::stored_guid_text(binary),
        "23f3dcc5-ff10-49ee-b6c8-7c961d9168ed"
    );
    assert!(super::monikers::parse_guid_ascii(b"not-a-guid").is_none());
}

#[test]
fn dressup_edge_selection_emits_g1_rule_for_smooth_edge_seq_and_keeps_others_named() {
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::selection::{Continuity, Picks, Propagation, SelectionRule};
    let g0 = [0x77_u8; 16];
    let m0 = edge_moniker(0x42, &[g0], &[(0, 1)], &[(0, 2)]);
    let f0 = face_moniker(0x42, &[g0], &[(0, 5)]);
    let geom_two = [
        proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..].to_vec(),
        proxy(185, [0.010, 0.0, 0.0], [0.0, 1.0, 0.0], 0.020)[104..].to_vec(),
    ]
    .concat();
    let run = |node: Vec<u8>| {
        let bytes = framed_edge_proxy(false, &node, 2, &geom_two);
        let obj = crate::psm::Object {
            id: 9,
            form: 0,
            flags: 0,
            bytes: &bytes,
        };
        super::dressup_edge_selection::<cadmpeg_ir::design::selection::Unordered>(&obj)
    };

    let (rule_sel, ok) = run(wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0));
    assert!(ok);
    let Picks::Rule {
        terms,
        excluded,
        resolved,
    } = rule_sel.picks
    else {
        panic!("expected rule selection for SEGetSmoothEdgeSeq");
    };
    assert!(excluded.is_empty());
    assert_eq!(terms.len(), 1);
    assert_eq!(terms[0].rule, SelectionRule::Explicit);
    assert_eq!(
        terms[0].propagation,
        Some(Propagation::Connected {
            continuity: Some(Continuity::G1),
            angle: None,
            gap: None,
        })
    );
    assert_eq!(terms[0].seeds.as_slice().len(), 1);
    assert_eq!(
        terms[0].seeds.as_slice()[0].native.as_ref().unwrap().value,
        NativeNameValue::Bytes(cadmpeg_ir::design::names::Base64Bytes(m0.clone()))
    );
    let witnesses = resolved.unwrap();
    assert_eq!(witnesses.as_slice().len(), 2);
    assert!(witnesses
        .as_slice()
        .iter()
        .all(|pick| pick.native.is_none() && pick.witness.is_some()));

    let one_edge = framed_edge_proxy(
        false,
        &wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0),
        1,
        &proxy(185, [0.0; 3], [1.0, 0.0, 0.0], 0.010)[104..],
    );
    let first_class_at = super::geometry_at(&one_edge)
        .unwrap()
        .checked_sub(super::GEOMETRY_CLASS_BYTES)
        .unwrap();
    assert!(super::monikers::smooth_edge_seq_monikers(&one_edge, first_class_at, 1).is_none());

    let mut bad_flags = wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0);
    let flag_pos = 4 + 4 + b"SEGetSmoothEdgeSeq\0".len();
    bad_flags[flag_pos] = 0x00;

    let mut e46 = edge_moniker(0x46, &[g0], &[(0, 1)], &[(0, 2)]);
    e46.extend(1_u32.to_le_bytes());
    e46.extend(1_u32.to_le_bytes());
    e46.extend(pair_list_bytes(&[(0, 3)]));
    e46.extend(pair_list_bytes(&[(0, 4)]));
    let mut mixed = vec![0x08, 0x93, 0x20, 0x00];
    mixed.extend(wrap_list(&[
        wrap_selector(b"SEGetSmoothEdgeSeq\0", &m0),
        wrap_selector(b"SEGetSmoothEdgeSeq\0", &e46),
    ]));

    for node in [
        wrap_selector(b"SEGetRoundableEdgeSeq\0", &m0),
        wrap_selector(b"JMGetRoundableEdgesOfFace2\0", &f0),
        bad_flags,
        mixed,
    ] {
        let (sel, complete) = run(node);
        assert!(complete);
        let Picks::Named(members) = sel.picks else {
            panic!("expected named selection to remain unchanged");
        };
        assert_eq!(members.as_slice().len(), 2);
        assert!(members
            .as_slice()
            .iter()
            .all(|pick| pick.native.is_none() && pick.witness.is_some()));
    }
}
