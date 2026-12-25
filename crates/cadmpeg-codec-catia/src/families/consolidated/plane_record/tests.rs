// SPDX-License-Identifier: Apache-2.0

use super::{explicit_v_a0, plane_record};
use cadmpeg_ir::geometry::{analytic::PlaneSurface, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;

fn at(plane: (PlaneSurface, Option<[[f64; 2]; 2]>), [u, v]: [f64; 2]) -> Option<Point3> {
    cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane.0)),
        u,
        v,
    )
    .ok()
    .map(cadmpeg_ir::units::FinitePoint3::get)
}

fn payload(control: u16, origin: [f64; 3], u: Option<f64>, v: [f64; 2]) -> Vec<u8> {
    let mut bytes = vec![0x08];
    bytes.extend_from_slice(&control.to_le_bytes());
    for value in origin {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(value) = u {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in v {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn packed_plane_controls_preserve_the_origin_and_both_parameter_axes() {
    let cases = [
        (0x1968, None, Point3::new(9.0, 9.6, 13.8)),
        (0x1960, Some(-1.0), Point3::new(-5.0, 9.6, 13.8)),
        (0x1c38, None, Point3::new(8.6, 11.8, 12.0)),
        (0x1c30, Some(-1.0), Point3::new(8.6, 11.8, -2.0)),
    ];
    for (control, u, expected) in cases {
        let bytes = payload(control, [2.0, 3.0, 5.0], u, [0.6, 0.8]);
        let plane = plane_record(&bytes).expect("complete packed plane");
        assert_eq!(plane.0.origin().get(), Point3::new(2.0, 3.0, 5.0));
        let point = at(plane, [7.0, 11.0]).expect("plane chart point");
        assert!(point.distance(expected) < 1.0e-12);
    }
}

#[test]
fn packed_plane_requires_a_complete_recognized_payload() {
    let complete = payload(0x1968, [2.0, 3.0, 5.0], None, [0.6, 0.8]);
    for length in 0..complete.len() {
        assert!(plane_record(&complete[..length]).is_none());
    }
    let mut extra = complete.clone();
    extra.push(0);
    assert!(plane_record(&extra).is_none());
    let mut wrong_marker = complete;
    wrong_marker[0] = 0xb4;
    assert!(plane_record(&wrong_marker).is_none());
    assert!(plane_record(&payload(0x1969, [2.0, 3.0, 5.0], None, [0.6, 0.8],)).is_none());
    assert!(plane_record(&payload(0x1960, [2.0, 3.0, 5.0], None, [0.6, 0.8],)).is_none());
}

#[test]
fn packed_plane_requires_finite_coordinates_and_unit_directions() {
    for origin in [[f64::NAN, 3.0, 5.0], [2.0, f64::INFINITY, 5.0]] {
        assert!(plane_record(&payload(0x1968, origin, None, [0.6, 0.8])).is_none());
    }
    for u in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        assert!(plane_record(&payload(0x1960, [2.0, 3.0, 5.0], Some(u), [0.6, 0.8],)).is_none());
    }
    for v in [
        [0.0, 0.0],
        [0.5, 0.8],
        [f64::NAN, 0.8],
        [0.6, f64::INFINITY],
    ] {
        assert!(plane_record(&payload(0x1968, [2.0, 3.0, 5.0], None, v)).is_none());
    }
}

/// A plane record: `prefix` followed by each value as a little-endian double.
fn frame_bytes(prefix: &[u8], values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    let mut bytes = prefix.to_vec();
    bytes.extend(values.into_iter().flat_map(f64::to_le_bytes));
    bytes
}

#[test]
fn spatial_plane_retains_the_mirrored_chart_direction() {
    let mut bytes = frame_bytes(
        &[0xb4, 0xd0],
        [3.0_f64, 4.0, 5.0, -1.0, -2.0, 3.0, 0.0, 4.0],
    );
    let plane = plane_record(&bytes).expect("bounded mirrored plane");
    assert_eq!(plane.1, Some([[-2.0, 3.0], [0.0, 4.0]]));
    assert_eq!(at(plane, [2.0, 3.0]), Some(Point3::new(3.0, 2.0, 8.0)));
    bytes.push(0);
    assert!(plane_record(&bytes).is_none());
}

#[test]
fn bounded_plane_decodes_compact_offset_result_frames() {
    for (prefix, frame, point) in [
        ([0xb4, 0xde], &[3.0_f64][..], Point3::new(3.0, 2.0, 3.0)),
        (
            [0xb4, 0x50],
            &[3.0, 4.0, 5.0, -1.0, 1.0][..],
            Point3::new(3.0, 2.0, 8.0),
        ),
        (
            [0xe4, 0x58],
            &[3.0, 4.0, 5.0, 1.0][..],
            Point3::new(6.0, 6.0, 5.0),
        ),
        (
            [0xd4, 0xe8],
            &[3.0, 4.0, 5.0][..],
            Point3::new(5.0, 7.0, 5.0),
        ),
        (
            [0xd4, 0x68],
            &[3.0, 4.0, 5.0, -1.0][..],
            Point3::new(5.0, 1.0, 5.0),
        ),
        (
            [0xa4, 0x00],
            &[3.0, 4.0, 5.0, 0.0, 1.0, 0.0, 0.6, 0.8][..],
            Point3::new(4.8, 6.0, 7.4),
        ),
    ] {
        let mut bytes = frame_bytes(&prefix, frame.iter().copied().chain([-4.0, 4.0, -6.0, 6.0]));
        let plane = plane_record(&bytes).expect("bounded offset result");
        assert_eq!(plane.1, Some([[-4.0, 4.0], [-6.0, 6.0]]));
        assert!(at(plane, [2.0, 3.0]).expect("plane point").distance(point) < 1e-12);
        bytes.pop();
        assert!(plane_record(&bytes).is_none());
    }
}

#[test]
fn unrestricted_plane_retains_the_signed_v_axis() {
    for (mask, sign) in [(0xe8, 1.0), (0x68, -1.0), (0x68, 1.0)] {
        let mut bytes = frame_bytes(&[0x08, mask, 0x1d], [3.0_f64, 4.0, 5.0]);
        if mask == 0x68 {
            bytes.extend(f64::to_le_bytes(sign));
        }
        let plane = plane_record(&bytes).expect("implicit-axis plane");
        assert_eq!(plane.1, None);
        assert_eq!(
            at(plane, [2.0, 3.0]),
            Some(Point3::new(5.0, 4.0 + 3.0 * sign, 5.0))
        );
        bytes.push(0);
        assert!(plane_record(&bytes).is_none());
    }
    for sign in [0.0_f64, 2.0, f64::NAN] {
        let bytes = frame_bytes(&[0x08, 0x68, 0x1d], [3.0, 4.0, 5.0, sign]);
        assert!(plane_record(&bytes).is_none());
    }
}

#[test]
fn bounded_plane_retains_implicit_and_explicit_v_components() {
    for (mask, sign) in [(0xa0, 1.0), (0x20, -1.0), (0x20, 1.0)] {
        let mut bytes = frame_bytes(&[0xd4, mask], [3.0_f64, 4.0, 5.0, -1.0, 0.0]);
        if mask == 0x20 {
            bytes.extend(f64::to_le_bytes(sign));
        }
        for value in [0.0_f64, 20.0, -10.0, 10.0] {
            bytes.extend(value.to_le_bytes());
        }
        let plane = plane_record(&bytes).expect("bounded signed-axis plane");
        assert_eq!(plane.1, Some([[0.0, 20.0], [-10.0, 10.0]]));
        assert_eq!(
            at(plane, [2.0, 3.0]),
            Some(Point3::new(1.0, 4.0 + 3.0 * sign, 5.0))
        );
        bytes.push(0);
        assert!(plane_record(&bytes).is_none());
    }
}

#[test]
fn packed_plane_omits_the_zero_x_component_of_v() {
    let bytes = frame_bytes(
        &[0x08, 0x00, 0x19],
        [3.0_f64, 4.0, 5.0, 1.0, 0.0, 0.0, 0.6, 0.8],
    );
    let plane = plane_record(&bytes).expect("packed plane");
    let point = at(plane, [2.0, 5.0]).expect("chart point");
    assert!(point.distance(Point3::new(5.0, 7.0, 9.0)) < 1e-12);
}

#[test]
fn bounded_plane_refuses_trailing_data_for_compact_selectors() {
    for (prefix, frame) in [
        ([0xb4, 0xde], &[3.0_f64][..]),
        ([0xb4, 0x50], &[3.0, 4.0, 5.0, -1.0, 1.0][..]),
        ([0xe4, 0x58], &[3.0, 4.0, 5.0, 1.0][..]),
        ([0xd4, 0x68], &[3.0, 4.0, 5.0, -1.0][..]),
        ([0xd4, 0xe8], &[3.0, 4.0, 5.0][..]),
        ([0xa4, 0x00], &[3.0, 4.0, 5.0, 0.0, 1.0, 0.0, 0.6, 0.8][..]),
    ] {
        let mut bytes = frame_bytes(&prefix, frame.iter().copied().chain([-4.0, 4.0, -6.0, 6.0]));
        bytes.push(0);
        assert!(plane_record(&bytes).is_none(), "prefix {prefix:02x?}");
    }
}

#[test]
fn bounded_plane_preserves_the_82_byte_a0_frame_and_its_signed_v_axis() {
    for sign in [-1.0_f64, 1.0] {
        let mut bytes = frame_bytes(
            &[0xd4, 0xa0],
            [3.0_f64, 4.0, 5.0, -1.0, 0.0, sign, 0.0, 20.0, -10.0, 10.0],
        );
        assert_eq!(bytes.len(), explicit_v_a0::LEN);
        let plane = plane_record(&bytes).expect("legacy explicit V frame");
        assert_eq!(plane.1, Some([[0.0, 20.0], [-10.0, 10.0]]));
        assert_eq!(
            at(plane, [2.0, 3.0]),
            Some(Point3::new(1.0, 4.0 + 3.0 * sign, 5.0))
        );
        bytes.push(0);
        assert!(plane_record(&bytes).is_none());
        bytes.truncate(explicit_v_a0::LEN - 1);
        assert!(plane_record(&bytes).is_none());
    }
}

#[test]
fn unrestricted_plane_selectors_distinguish_stored_and_implicit_directions() {
    for (prefix, axes, expected) in [
        (
            [8, 0, 0x18],
            &[-1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0][..],
            Point3::new(1.0, 7.0, 5.0),
        ),
        ([8, 0xe8, 0x1d], &[][..], Point3::new(5.0, 7.0, 5.0)),
    ] {
        let mut bytes = frame_bytes(
            &prefix,
            [3.0_f64, 4.0, 5.0].into_iter().chain(axes.iter().copied()),
        );
        let plane = plane_record(&bytes).expect("unrestricted plane");
        assert!(plane.1.is_none());
        let point = at(plane, [2.0, 3.0]).expect("plane point");
        assert!(point.distance(expected) < 1e-12);
        let mut truncated = bytes.clone();
        truncated.pop();
        assert!(plane_record(&truncated).is_none());
        for value in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        assert!(plane_record(&bytes).is_none());
    }
}

#[test]
fn unbounded_plane_decodes_compact_direction_frames() {
    for (prefix, axes, expected) in [
        (
            [8, 0, 0x1a],
            &[0.0_f64, 1.0, 0.0, 1.0, 0.0][..],
            Point3::new(6.0, 6.0, 5.0),
        ),
        (
            [8, 0x40, 0x1b],
            &[1.0, 0.0, 1.0][..],
            Point3::new(5.0, 4.0, 8.0),
        ),
        (
            [8, 0x50, 0x1b],
            &[-1.0, 1.0][..],
            Point3::new(3.0, 2.0, 8.0),
        ),
        ([8, 0x58, 0x1b], &[-1.0][..], Point3::new(3.0, 6.0, 2.0)),
        ([8, 0xd0, 0x1b], &[-1.0][..], Point3::new(3.0, 2.0, 8.0)),
        ([8, 0xd8, 0x1b], &[][..], Point3::new(3.0, 6.0, 8.0)),
    ] {
        let mut bytes = frame_bytes(
            &prefix,
            [3.0_f64, 4.0, 5.0].into_iter().chain(axes.iter().copied()),
        );
        let plane = plane_record(&bytes).expect("unbounded compact frame");
        assert!(plane.1.is_none());
        let point = at(plane, [2.0, 3.0]).expect("plane point");
        assert!(point.distance(expected) < 1e-12, "selector {prefix:02x?}");
        bytes.push(0);
        assert!(plane_record(&bytes).is_none());
    }
}

#[test]
fn packed_plane_refuses_trailing_data_for_compact_frames() {
    for (prefix, axes) in [
        ([0x08, 0x00, 0x1a], vec![1.0_f64, 0.0, 0.0, 0.0, 1.0]),
        ([0x08, 0x40, 0x1b], vec![0.0, 1.0, 1.0]),
        ([0x08, 0x50, 0x1b], vec![1.0, 1.0]),
        ([0x08, 0x58, 0x1b], vec![1.0]),
        ([0x08, 0xd0, 0x1b], vec![1.0]),
        ([0x08, 0xd8, 0x1b], vec![]),
    ] {
        let mut bytes = frame_bytes(&prefix, [3.0_f64, 4.0, 5.0].into_iter().chain(axes));
        bytes.push(0);
        assert!(plane_record(&bytes).is_none(), "prefix {prefix:02x?}");
    }
}

#[test]
fn uncompressed_plane_reads_its_bounds() {
    // Uncompressed bounded plane: origin=(1,2,3), mask=0x40 (bounded), U=(1,0,0), V=(0,1,0), bounds.
    let mut plane_bytes = Vec::new();
    for f in [1.0_f64, 2.0, 3.0] {
        plane_bytes.extend(f.to_le_bytes());
    }
    plane_bytes.push(0x40);
    for f in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, -5.0, 5.0, -2.0, 4.0] {
        plane_bytes.extend(f.to_le_bytes());
    }
    let plane = plane_record(&plane_bytes).expect("uncompressed plane");
    assert_eq!(plane.1, Some([[-5.0, 5.0], [-2.0, 4.0]]));
    assert_eq!(at(plane, [2.0, 3.0]), Some(Point3::new(3.0, 5.0, 3.0)));
}

#[test]
fn bitmask_plane_decodes_canonical_and_omitted_origin_layouts() {
    const TEST_TOLERANCE: f64 = 1.0e-12;
    let (xy, _) = plane_record(&[0x08, 0xef, 0x1d]).expect("canonical XY plane");
    assert!((xy.origin().get().distance(Point3::new(0.0, 0.0, 0.0))) < TEST_TOLERANCE);
    assert!((xy.frame().axis().as_raw().z - 1.0).abs() < TEST_TOLERANCE);

    let (yz, _) = plane_record(&[0x08, 0xdf, 0x1b]).expect("canonical YZ plane");
    assert!((yz.frame().axis().as_raw().x - 1.0).abs() < TEST_TOLERANCE);

    let mut bounded = vec![0xe4, 0x31];
    for value in [10.0_f64, 20.0, 1.0, 1.0, -5.0, 5.0, -10.0, 10.0] {
        bounded.extend_from_slice(&value.to_le_bytes());
    }
    let (plane, _) = plane_record(&bounded).expect("bounded omitted-x plane");
    assert!((plane.origin().get().x).abs() < TEST_TOLERANCE);
    assert!((plane.origin().get().y - 10.0).abs() < TEST_TOLERANCE);
    assert!((plane.origin().get().z - 20.0).abs() < TEST_TOLERANCE);
    assert!((plane.frame().axis().as_raw().y - 1.0).abs() < TEST_TOLERANCE);
}

#[test]
fn uncompressed_axis_mask_plane_decodes_full_and_elided_zero_axes() {
    const TOL: f64 = 1.0e-12;
    // Full 73-byte plane (mask 0xc0): u=(1,0,0), v=(0,1,0) -> normal +Z.
    let mut full = Vec::new();
    for v in [10.0_f64, 20.0, 30.0] {
        full.extend_from_slice(&v.to_le_bytes());
    }
    full.push(0xc0);
    for v in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0] {
        full.extend_from_slice(&v.to_le_bytes());
    }
    let (plane, _) = plane_record(&full).expect("73-byte plane");
    assert!(plane.origin().get().distance(Point3::new(10.0, 20.0, 30.0)) < TOL);
    assert!((plane.frame().axis().as_raw().z - 1.0).abs() < TOL);

    // Elided 49-byte plane (mask 0xf1: ux, vy, vz omitted): u=(0, 0.6, -0.8), v=(-1, 0, 0).
    let mut elided = Vec::new();
    for v in [1.0_f64, 2.0, 3.0] {
        elided.extend_from_slice(&v.to_le_bytes());
    }
    elided.push(0xf1);
    for v in [0.6_f64, -0.8, -1.0] {
        elided.extend_from_slice(&v.to_le_bytes());
    }
    let (plane2, _) = plane_record(&elided).expect("49-byte plane");
    let n = plane2.frame().axis().as_raw();
    assert!(n.x.abs() < TOL);
    assert!((n.y - 0.8).abs() < TOL);
    assert!((n.z - 0.6).abs() < TOL);

    // Bounded 105-byte plane (mask 0x40: all 6 axis components + 4 UV bounds).
    let mut bounded = full.clone();
    bounded[24] = 0x40;
    for b in [0.0_f64, 100.0, 0.0, 50.0] {
        bounded.extend_from_slice(&b.to_le_bytes());
    }
    assert_eq!(bounded.len(), 105);
    let (plane3, _) = plane_record(&bounded).expect("105-byte plane");
    assert!(
        plane3
            .origin()
            .get()
            .distance(Point3::new(10.0, 20.0, 30.0))
            < TOL
    );
    assert!((plane3.frame().axis().as_raw().z - 1.0).abs() < TOL);
}
