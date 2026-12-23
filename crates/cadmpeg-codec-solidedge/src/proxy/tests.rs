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
