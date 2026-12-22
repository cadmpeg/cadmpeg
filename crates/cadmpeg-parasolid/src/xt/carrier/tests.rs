// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
#![allow(clippy::default_trait_access)]

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;

/// Fixed lengths of the analytic fixtures; every fixture is a compact record.
struct FixtureLayout;

impl FixedLayout for FixtureLayout {
    fn kind(&self, tag: u8) -> Option<u16> {
        NodeKind::try_from(tag)
            .ok()
            .map(|kind| u16::from(kind.code()))
    }

    fn fixed_len(&self, kind: u16) -> Option<usize> {
        Some(match u8::try_from(kind).ok()? {
            29 => 40,
            30 => 67,
            31 => 99,
            32 => 107,
            50 => 91,
            51 => 99,
            52 => 115,
            53 => 99,
            54 => 107,
            _ => return None,
        })
    }

    fn payload_shift(
        &self,
        _stream: &[u8],
        _at: usize,
        _kind: u16,
        _header_shift: usize,
    ) -> Option<usize> {
        Some(0)
    }

    fn record_base(&self, _kind: u16) -> Option<usize> {
        None
    }

    fn analytic_base(&self) -> usize {
        8
    }

    fn nurbs(&self) -> NurbsLayout {
        NurbsLayout::default()
    }

    fn chart(&self) -> ChartLayout {
        ChartLayout::default()
    }
}

fn analytic_points(stream: &[u8]) -> Vec<cadmpeg_ir::units::FinitePoint3> {
    super::points(&FixtureLayout, stream)
}

fn analytic_surfaces(stream: &[u8]) -> Vec<SurfaceGeometry> {
    super::surfaces(&FixtureLayout, stream)
}

fn analytic_curves(stream: &[u8]) -> Vec<cadmpeg_ir::geometry::CurveGeometry> {
    super::curves(&FixtureLayout, stream)
}

fn be_f64(v: f64) -> [u8; 8] {
    v.to_be_bytes()
}

fn put_vec3(rec: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (i, v) in xyz.iter().enumerate() {
        rec[at + 8 * i..at + 8 * i + 8].copy_from_slice(&be_f64(*v));
    }
}

fn put_f64(rec: &mut [u8], at: usize, v: f64) {
    rec[at..at + 8].copy_from_slice(&be_f64(v));
}

fn put_ref(rec: &mut [u8], at: usize, value: u16) {
    rec[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

fn encoded_xmt(value: u32) -> Vec<u8> {
    let mut out = Vec::new();
    crate::pointer::write(&mut out, value).expect("fixture pointer is in range");
    out
}

/// One fixed-length analytic record: a `00 <tag>` header then zeroed payload the
/// caller fills at the documented offsets.
fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut r = [0u8].repeat(len);
    r[0] = 0x00;
    r[1] = tag;
    r
}

#[test]
fn analytic_scanner_accepts_positive_subnormal_radius() {
    let mut cy = record(0x33, 99);
    put_ref(&mut cy, 2, 2);
    cy[18] = b'+';
    put_vec3(&mut cy, 19, [0.003_175, 0.0, 0.0]);
    put_vec3(&mut cy, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut cy, 67, f64::from_bits(1)); // smallest positive subnormal
    put_vec3(&mut cy, 75, [1.0, 0.0, 0.0]);
    assert_eq!(analytic_surfaces(&cy).len(), 1);
}

#[test]
fn graph_owned_analytic_geometry_has_no_scanner_magnitude_limit() {
    let mut cylinder = record(0x33, 99);
    put_ref(&mut cylinder, 2, 2);
    cylinder[18] = b'+';
    put_vec3(&mut cylinder, 19, [1_001.0, 0.0, 0.0]);
    put_vec3(&mut cylinder, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut cylinder, 67, f64::from_bits(1));
    put_vec3(&mut cylinder, 75, [1.0, 0.0, 0.0]);

    assert_eq!(analytic_surfaces(&cylinder).len(), 1);
    let (geometry, _) = super::decode_surface_record(&cylinder, NodeKind::Cylinder, 0)
        .expect("graph-owned cylinder");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = geometry
    else {
        panic!("cylinder")
    };
    let origin = cylinder_surface.origin();
    let radius = cylinder_surface.radius().get();
    assert_eq!(origin.x, 1_001_000.0);
    assert_eq!(radius, f64::from_bits(1) * 1000.0);

    put_f64(&mut cylinder, 67, f64::INFINITY);
    assert!(super::decode_surface_record(&cylinder, NodeKind::Cylinder, 0).is_err());
}

#[test]
fn ellipse_requires_ordered_serialized_radii() {
    let mut ellipse = record(0x20, 107);
    put_ref(&mut ellipse, 2, 2);
    ellipse[18] = b'+';
    put_vec3(&mut ellipse, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut ellipse, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut ellipse, 67, [1.0, 0.0, 0.0]);
    put_f64(&mut ellipse, 91, 0.01);
    put_f64(&mut ellipse, 99, 0.01 + 5.0e-10);

    assert!(analytic_curves(&ellipse).is_empty());
    assert!(super::decode_curve_record(&ellipse, NodeKind::Ellipse, 0).is_none());

    put_f64(&mut ellipse, 99, 0.01);
    assert_eq!(analytic_curves(&ellipse).len(), 1);
}

#[test]
fn analytic_scanners_refuse_metre_values_that_overflow_in_millimetres() {
    let mut cylinder = record(0x33, 99);
    put_ref(&mut cylinder, 2, 2);
    cylinder[18] = b'+';
    put_vec3(&mut cylinder, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut cylinder, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut cylinder, 67, 0.01);
    put_vec3(&mut cylinder, 75, [1.0, 0.0, 0.0]);
    assert!(super::decode_surface_record(&cylinder, NodeKind::Cylinder, 0).is_ok());

    put_f64(&mut cylinder, 67, f64::MAX);
    assert!(super::decode_surface_record(&cylinder, NodeKind::Cylinder, 0).is_err());

    put_f64(&mut cylinder, 67, 0.01);
    put_vec3(&mut cylinder, 19, [f64::MAX, 0.0, 0.0]);
    assert!(super::decode_surface_record(&cylinder, NodeKind::Cylinder, 0).is_err());
}

#[test]
fn ellipse_order_is_read_from_the_metre_radii() {
    let major = 0.010_000_000_000_000_045_f64;
    let minor = f64::from_bits(major.to_bits() + 1);
    assert_eq!(major * 1000.0, minor * 1000.0);

    let mut ellipse = record(0x20, 107);
    put_ref(&mut ellipse, 2, 2);
    ellipse[18] = b'+';
    put_vec3(&mut ellipse, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut ellipse, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut ellipse, 67, [1.0, 0.0, 0.0]);
    put_f64(&mut ellipse, 91, major);
    put_f64(&mut ellipse, 99, minor);
    assert!(super::decode_curve_record(&ellipse, NodeKind::Ellipse, 0).is_none());

    put_f64(&mut ellipse, 99, major);
    assert!(super::decode_curve_record(&ellipse, NodeKind::Ellipse, 0).is_some());
}

#[test]
fn analytic_frame_gate_rejects_nonorthogonal_reference_direction() {
    let mut plane = record(0x32, 91);
    put_ref(&mut plane, 2, 2);
    plane[18] = b'+';
    put_vec3(&mut plane, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut plane, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut plane, 67, [0.0, 0.0, 1.0]);
    assert!(analytic_surfaces(&plane).is_empty());

    put_vec3(&mut plane, 67, [1.0, 0.0, 0.0]);
    assert_eq!(analytic_surfaces(&plane).len(), 1);
}

#[test]
fn analytic_scanner_does_not_rescan_a_complete_invalid_frame() {
    let mut stream = [0; 91].to_vec();
    stream[1] = 0x32;
    put_ref(&mut stream, 2, 2);
    stream[18] = b'+';

    // A valid LINE-looking record begins inside the complete PLANE frame. The
    // outer plane remains invalid because its normal reads the line origin.
    stream[24] = 0;
    stream[25] = 0x1e;
    put_ref(&mut stream, 26, 3);
    stream[42] = b'+';
    put_vec3(&mut stream, 43, [0.0, 0.0, 0.0]);
    put_vec3(&mut stream, 67, [1.0, 0.0, 0.0]);

    assert!(analytic_surfaces(&stream).is_empty());
    assert!(analytic_curves(&stream).is_empty());
}

#[test]
fn cone_gate_rejects_nonfinite_or_degenerate_half_angle() {
    let mut cone = record(0x34, 115);
    put_ref(&mut cone, 2, 2);
    cone[18] = b'+';
    put_vec3(&mut cone, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut cone, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut cone, 67, 0.0);
    put_f64(&mut cone, 75, std::f64::consts::FRAC_1_SQRT_2);
    put_f64(&mut cone, 83, std::f64::consts::FRAC_1_SQRT_2);
    put_vec3(&mut cone, 91, [1.0, 0.0, 0.0]);
    assert_eq!(analytic_surfaces(&cone).len(), 1);

    for (sine, cosine) in [(f64::NAN, 1.0), (0.0, 1.0), (1.0, 0.0)] {
        put_f64(&mut cone, 75, sine);
        put_f64(&mut cone, 83, cosine);
        assert!(analytic_surfaces(&cone).is_empty());
    }
}

#[test]
fn analytic_scanners_include_extended_reference_shifts_in_record_ownership() {
    let mut surfaces = [0; 184].to_vec();
    surfaces[1] = 0x32;
    surfaces[2..6].copy_from_slice(&encoded_xmt(32_768));
    surfaces[20] = b'+';
    put_vec3(&mut surfaces, 21, [0.0, 0.0, 0.0]);
    put_vec3(&mut surfaces, 45, [0.0, 0.0, 1.0]);
    put_vec3(&mut surfaces, 69, [1.0, 0.0, 0.0]);
    surfaces[93] = 0;
    surfaces[94] = 0x32;
    put_ref(&mut surfaces, 95, 3);
    surfaces[111] = b'+';
    put_vec3(&mut surfaces, 112, [0.0, 0.0, 0.0]);
    put_vec3(&mut surfaces, 136, [0.0, 0.0, 1.0]);
    put_vec3(&mut surfaces, 160, [1.0, 0.0, 0.0]);
    assert_eq!(analytic_surfaces(&surfaces).len(), 2);

    let mut curves = [0; 136].to_vec();
    curves[1] = 0x1e;
    curves[2..6].copy_from_slice(&encoded_xmt(32_768));
    curves[20] = b'+';
    put_vec3(&mut curves, 21, [0.0, 0.0, 0.0]);
    put_vec3(&mut curves, 45, [1.0, 0.0, 0.0]);
    curves[69] = 0;
    curves[70] = 0x1e;
    put_ref(&mut curves, 71, 3);
    curves[87] = b'+';
    put_vec3(&mut curves, 88, [0.0, 0.0, 0.0]);
    put_vec3(&mut curves, 112, [1.0, 0.0, 0.0]);
    assert_eq!(analytic_curves(&curves).len(), 2);
}

#[test]
fn analytic_scanner_resolves_envelope_escape_framing() {
    let mut plane = [0; 92].to_vec();
    plane[1] = 0x32;
    plane[2] = 0xff;
    put_ref(&mut plane, 3, 2);
    plane[19] = b'+';
    put_vec3(&mut plane, 20, [0.0, 0.0, 0.0]);
    put_vec3(&mut plane, 44, [0.0, 0.0, 1.0]);
    put_vec3(&mut plane, 68, [1.0, 0.0, 0.0]);

    assert_eq!(analytic_surfaces(&plane).len(), 1);
}

#[test]
fn analytic_record_ownership_is_shared_across_carrier_families() {
    let mut stream = [0; 158].to_vec();
    stream[1] = 0x1e;
    put_ref(&mut stream, 2, 2);
    stream[18] = b'+';
    put_vec3(&mut stream, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut stream, 43, [1.0, 0.0, 0.0]);

    stream[67] = 0;
    stream[68] = 0x32;
    put_ref(&mut stream, 69, 3);
    stream[85] = b'+';
    put_vec3(&mut stream, 86, [0.0, 0.0, 0.0]);
    put_vec3(&mut stream, 110, [0.0, 0.0, 1.0]);
    put_vec3(&mut stream, 134, [1.0, 0.0, 0.0]);

    assert_eq!(analytic_curves(&stream).len(), 1);
    assert_eq!(analytic_surfaces(&stream).len(), 1);
    assert!(analytic_points(&stream).is_empty());
}

#[test]
fn a_cone_with_a_negative_half_angle_field_has_no_surface() {
    let mut bytes = record(0x34, 115);
    put_ref(&mut bytes, 2, 2);
    bytes[18] = b'+';
    put_vec3(&mut bytes, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut bytes, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut bytes, 67, 1.0);
    put_vec3(&mut bytes, 91, [1.0, 0.0, 0.0]);
    let root_half = std::f64::consts::FRAC_1_SQRT_2;
    put_f64(&mut bytes, 75, root_half);
    put_f64(&mut bytes, 83, root_half);
    let surfaces = analytic_surfaces(&bytes);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) = &surfaces[0] else {
        panic!("cone carrier required");
    };
    assert!((cone.half_angle().get() - std::f64::consts::FRAC_PI_4).abs() <= 4.0 * f64::EPSILON);
    assert_eq!(cone.radius().get(), 1000.0);
    for (sine_sign, cosine_sign) in [(-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        put_f64(&mut bytes, 75, sine_sign * root_half);
        put_f64(&mut bytes, 83, cosine_sign * root_half);
        assert!(analytic_surfaces(&bytes).is_empty());
        assert_eq!(
            super::decode_surface_record(&bytes, NodeKind::Cone, 0),
            Err(super::SurfaceRefusal::Analytic(
                crate::geometry::Refusal::ConeHalfAngleSign
            ))
        );
    }
}

#[test]
fn a_cone_pair_off_the_unit_identity_by_1e7_has_no_nx_surface() {
    let mut bytes = record(0x34, 115);
    put_ref(&mut bytes, 2, 2);
    bytes[18] = b'+';
    put_vec3(&mut bytes, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut bytes, 67, 1.0);
    put_vec3(&mut bytes, 91, [1.0, 0.0, 0.0]);
    let sine = 0.6_f64;
    put_f64(&mut bytes, 75, sine);
    put_f64(&mut bytes, 83, (1.0 + 1.0e-7 - sine * sine).sqrt());
    assert!(analytic_surfaces(&bytes).is_empty());
    assert_eq!(
        super::decode_surface_record(&bytes, NodeKind::Cone, 0),
        Err(super::SurfaceRefusal::Analytic(
            crate::geometry::Refusal::ConeHalfAngleIdentity
        ))
    );
}

#[test]
fn a_torus_with_a_negative_major_radius_transfers_at_its_magnitude() {
    let mut bytes = record(0x36, 107);
    put_ref(&mut bytes, 2, 2);
    bytes[18] = b'+';
    put_vec3(&mut bytes, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut bytes, 43, [0.0, 0.0, 1.0]);
    put_f64(&mut bytes, 75, 0.003);
    put_vec3(&mut bytes, 83, [1.0, 0.0, 0.0]);
    put_f64(&mut bytes, 67, 0.002);
    assert!(matches!(
        analytic_surfaces(&bytes).as_slice(),
        [SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))]
    ));
    put_f64(&mut bytes, 67, -0.002);
    let (geometry, negative_major) =
        super::decode_surface_record(&bytes, NodeKind::Torus, 0).expect("negative-major torus");
    assert!(negative_major);
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) = geometry else {
        panic!("torus")
    };
    assert_eq!(torus.major_radius().get(), 2.0);
    assert!(torus.parameter_frame_reversed());
}
