// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode::nurbs_surface_point};

fn extrusion(bounds: [[f64; 2]; 2]) -> Extrusion {
    let mut bytes = vec![5];
    for value in [
        0.0_f64,
        0.0,
        1.0,
        bounds[1][0],
        bounds[1][1],
        1.0,
        0.0,
        0.0,
        0.0,
    ] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([5, 5]);
    Extrusion::read(&bytes, bounds).expect("extrusion chart")
}
fn offset_bytes(from: [f64; 2], result: [f64; 2], distance: f64) -> Vec<u8> {
    let mut bytes = vec![5];
    for value in from {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(5);
    for value in [distance, 0.0, 0.0, 1.0, result[0], result[1]] {
        bytes.extend(value.to_le_bytes());
    }
    bytes
}
#[test]
fn offset_extrusion_maps_the_result_interval_to_the_source_interval() {
    let chart = extrusion([[-0.2, 0.8], [0.0, 2.0]]);
    for distance in [-0.25, 0.25] {
        let (_, offset) = chart
            .offset(&offset_bytes([0.0, 1.0], [-0.2, 0.8], distance))
            .expect("extended result");
        let surface = chart
            .surface(&offset, [-1.0, 2.0], |t| {
                assert!((-1.0..=2.0).contains(&t));
                Some(Point3::new(t, 0.0, 0.0))
            })
            .expect("offset surface");
        for u in [-0.2, 0.1, 0.8] {
            for v in [0.0, 1.0, 2.0] {
                let point = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, v)
                    .expect("surface point");
                assert!(point.get().distance(Point3::new(u + 0.2, -distance, v)) < 1e-9);
            }
        }
    }
}
#[test]
fn offset_extrusion_rejects_oversized_and_out_of_knot_results() {
    let chart = extrusion([[-0.2, 0.8], [0.0, 2.0]]);
    assert!(chart
        .offset(&offset_bytes([0.0, 0.5], [-0.2, 0.8], 0.25))
        .is_none());
    let (_, offset) = chart
        .offset(&offset_bytes([0.0, 1.0], [-0.2, 0.8], 0.25))
        .expect("result interval");
    assert!(chart
        .surface(&offset, [0.1, 2.0], |t| Some(Point3::new(t, 0.0, 0.0)))
        .is_none());
    assert!(chart
        .offset(&offset_bytes([0.0, 1.0], [-0.2, 0.7], 0.25))
        .is_none());
    assert!(chart
        .offset(&offset_bytes([0.0, 1.0], [-0.2, 0.8], 0.0))
        .is_none());
}
#[test]
fn extrusion_ring_bounds_keep_the_directrix_and_linear_axis() {
    let original = extrusion([[0.0, 1.0], [0.0, 2.0]]);
    let (_, offset) = original
        .offset(&offset_bytes([0.0, 1.0], [0.0, 1.0], 0.25))
        .expect("offset");
    let extended = original.expanded_to_include([[-0.25, 1.25], [0.2, 1.8]]);
    assert_eq!(extended.directrix, original.directrix);
    assert_eq!(extended.bounds, [[-0.25, 1.25], [0.0, 2.0]]);
    assert!(extended.extends_source(&offset));
    let surface = extended
        .surface(&offset, [-1.0, 2.0], |t| Some(Point3::new(t, 0.0, 0.0)))
        .expect("ring interval");
    let point =
        nurbs_surface_point(EvaluationAdmission::Standard, &surface, -0.25, 1.8).expect("boundary");
    assert!(point.get().distance(Point3::new(-0.25, -0.25, 1.8)) < 1e-9);
}

#[test]
fn curved_offset_extrusion_maps_shifted_and_scaled_result_coordinates() {
    for result in [[-0.2, 0.8], [2.0, 2.5]] {
        let chart = extrusion([result, [0.0, 2.0]]);
        let (_, offset) = chart
            .offset(&offset_bytes([0.0, 1.0], result, 0.25))
            .expect("mapped offset");
        let surface = chart
            .surface(&offset, [0.0, 1.0], |t| {
                assert!((0.0..=1.0).contains(&t));
                Some(Point3::new(t, t * t, 0.0))
            })
            .expect("curved offset surface");
        for fraction in [0.1_f64, 0.4, 0.7] {
            let u = result[0] + fraction * (result[1] - result[0]);
            let normal_length = (4.0 * fraction * fraction + 1.0).sqrt();
            let expected = Point3::new(
                fraction + 0.5 * fraction / normal_length,
                fraction * fraction - 0.25 / normal_length,
                1.0,
            );
            let point = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, 1.0)
                .expect("mapped point")
                .get();
            assert!(
                point.distance(expected) < 0.0005,
                "{point:?} vs {expected:?}"
            );
        }
    }
}

#[test]
fn shifted_ring_bounds_preserve_both_ends_of_the_original_chart() {
    let original = extrusion([[0.0, 1.0], [0.0, 2.0]]);
    let (_, offset) = original
        .offset(&offset_bytes([0.0, 1.0], [0.0, 1.0], 0.25))
        .expect("offset");
    let expanded = original.expanded_to_include([[0.2, 1.2], [0.2, 1.8]]);
    assert_eq!(expanded.bounds, [[0.0, 1.2], [0.0, 2.0]]);
    let surface = expanded
        .surface(&offset, [-1.0, 2.0], |t| Some(Point3::new(t, 0.0, 0.0)))
        .expect("expanded chart");
    for u in [0.0, 0.1, 1.0, 1.2] {
        for v in [0.0, 2.0] {
            let p = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, v)
                .expect("retained chart point")
                .get();
            assert!(p.distance(Point3::new(u, -0.25, v)) < 1e-9);
        }
    }
    assert!(expanded
        .surface(&offset, [0.0, 1.1], |t| Some(Point3::new(t, 0.0, 0.0)))
        .is_none());
}

#[test]
fn offset_interval_keeps_the_existing_per_side_tolerance_band() {
    let result = [-0.9e-9, 1.0 + 0.9e-9];
    let chart = extrusion([result, [0.0, 2.0]]);
    let (_, offset) = chart
        .offset(&offset_bytes([0.0, 1.0], result, 0.25))
        .expect("per-side tolerance");
    assert!(chart
        .surface(&offset, [0.0, 1.0], |t| Some(Point3::new(t, 0.0, 0.0)))
        .is_some());
}

#[test]
fn contained_result_retains_the_existing_source_gauge() {
    let result = [0.2, 0.8];
    let chart = extrusion([result, [0.0, 2.0]]);
    let (_, offset) = chart
        .offset(&offset_bytes([0.0, 1.0], result, 0.25))
        .expect("contained result");
    assert!(!offset.maps_result());
    let surface = chart
        .surface(&offset, [0.0, 1.0], |t| Some(Point3::new(t, 0.0, 0.0)))
        .expect("cropped directrix");
    for u in result {
        let p = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, 1.0)
            .expect("crop point")
            .get();
        assert!(p.distance(Point3::new(u, -0.25, 1.0)) < 1e-9);
    }
}

use cadmpeg_ir::math::Point2;

#[test]
fn direct_extrusion_reads_record_wrapper_and_builds_planar_nurbs() {
    let mut bytes = vec![0x05];
    for value in [0.0_f64, 0.0, 1.0, -10.0, 20.0, 1.0, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    let extrusion = DirectExtrusion::read(&bytes).expect("direct extrusion");

    let mut wrapper = vec![0x81, 0x09, 0x0f];
    wrapper.extend(0.0_f64.to_le_bytes());
    wrapper.extend(5.0_f64.to_le_bytes());
    let (pcurve_ref, range) = DirectExtrusion::wrapper_curve(&wrapper).expect("wrapper");
    assert_eq!(pcurve_ref.value, 2);
    assert_eq!(range, [0.0, 5.0]);

    let pcurve = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 5.0, 5.0],
        vec![Point2::new(0.0, 0.0), Point2::new(5.0, 0.0)],
        None,
        false,
    )
    .expect("linear pcurve");
    let surface = extrusion
        .planar_nurbs_surface(&pcurve, |[u, v]| Some(Point3::new(u, v, 0.0)))
        .expect("extruded surface");
    let mid = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface),
        ),
        2.5,
        5.0,
    )
    .expect("evaluated extruded point")
    .get();
    assert!(mid.distance(Point3::new(2.5, 0.0, 5.0)) < 1e-12);
}

#[test]
fn direct_extrusion_compact_tail_and_3d_curve_with_explicit_multiplicities() {
    let mut ext_bytes = vec![0x05];
    for value in [0.0_f64, 0.0, 1.0, 0.0, 12.0, 1.0, 0.0, 0.0, 4.0] {
        ext_bytes.extend(value.to_le_bytes());
    }
    ext_bytes.extend([0x05, 0x09]); // compact first_arc=1, last_arc=2
    let ext = DirectExtrusion::read(&ext_bytes).expect("compact direct extrusion");

    // Degree-5 3D curve with 3 distinct knots [10.0, 12.0, 14.0] and explicit mults [6, 2, 6] => 8 poles.
    let mut curve_bytes = vec![0x15, 0x0d, 0x04];
    for knot in [10.0_f64, 12.0, 14.0] {
        curve_bytes.extend(knot.to_le_bytes());
    }
    curve_bytes.extend([0x19, 0x09, 0x19]);
    curve_bytes.push(0x01); // polynomial
    for i in 0..8_u32 {
        let x = f64::from(i);
        for coord in [x, 2.0, 0.0] {
            curve_bytes.extend(coord.to_le_bytes());
        }
    }
    curve_bytes.extend([0x05, 0x09]); // spans 1..=2
    for value in [0.0_f64, 2.0, 1.0, 0.0] {
        curve_bytes.extend(value.to_le_bytes());
    }
    curve_bytes.extend([0x00, 0x07]);
    let curve = compact_3d_curve(&curve_bytes).expect("explicit-mult 3D curve");
    let surface = ext
        .nurbs_curve_surface(&curve)
        .expect("extruded NURBS surface");
    let pt = cadmpeg_ir::eval::decode::surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface),
        ),
        10.0,
        6.0,
    )
    .expect("evaluated point")
    .get();
    assert!(pt.distance(Point3::new(0.0, 2.0, 6.0)) < 1e-12);
}

#[test]
fn identity_continuation_keeps_native_intervals_and_the_directrix_knot_domain() {
    let chart = extrusion([[-0.2, 0.8], [0.0, 2.0]]);
    let (_, offset) = chart
        .offset(&offset_bytes([0.0, 2.0], [-0.2, 0.8], 0.25))
        .expect("offset");
    let point = |t: f64| {
        (-1.0..=1.0)
            .contains(&t)
            .then_some(Point3::new(t, 0.0, 0.0))
    };
    assert!(chart.surface(&offset, [-1.0, 2.0], point).is_none());
    let identity = offset.identity_continuation();
    assert_eq!(identity.from, offset.from);
    assert_eq!(identity.result, offset.result);
    let surface = chart
        .surface(&identity, [-1.0, 2.0], point)
        .expect("identity continuation");
    for u in [-0.2, 0.3, 0.8] {
        let p = nurbs_surface_point(EvaluationAdmission::Standard, &surface, u, 1.0)
            .expect("point")
            .get();
        assert!(p.distance(Point3::new(u, -0.25, 1.0)) < 1e-9);
    }
    assert!(chart.surface(&identity, [0.0, 1.0], point).is_none());
}

#[test]
fn direct_extrusion_accepts_nonzero_first_arc_and_unbounded_wrappers() {
    let mut bytes = vec![0x05];
    for value in [0.0_f64, 0.0, 1.0, 0.0, 10.0, 1.0, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(12_u32.to_le_bytes());
    assert!(DirectExtrusion::read(&bytes).is_some());

    let mut upper_only = vec![0x81, 0x05, 0x0f, 0x85];
    upper_only.extend(4.0_f64.to_le_bytes());
    let family = crate::wire::records::ConsolidatedFamily::B;
    assert_eq!(
        DirectExtrusion::wrapper_curve_ref(family, &upper_only).map(|(r, range)| (r.value, range)),
        Some((1, None))
    );
    let full = [0x81, 0x05, 0x0f, 0x87];
    assert_eq!(
        DirectExtrusion::wrapper_curve_ref(family, &full).map(|(r, range)| (r.value, range)),
        Some((1, None))
    );
    let mut explicit = vec![0x81, 0x05, 0x0f, 0x84];
    explicit.extend(1.0_f64.to_le_bytes());
    explicit.extend(4.0_f64.to_le_bytes());
    assert_eq!(
        DirectExtrusion::wrapper_curve_ref(family, &explicit).map(|(r, range)| (r.value, range)),
        Some((1, Some([1.0, 4.0])))
    );
    let sampled_a = &crate::test_support::test_class25::sampled_stream()[5..];
    assert_eq!(
        DirectExtrusion::wrapper_curve_ref(crate::wire::records::ConsolidatedFamily::A, sampled_a,)
            .map(|(r, range)| (r.value, range)),
        Some((2, None))
    );
    let mut affine_b = vec![0x82, 0x05, 0x09, 0x0a, 0x87, 0x0d];
    for value in [10.0_f64, 20.0, 0.0, 1.0, 2.0, 10.0, 0.0, 0.0] {
        affine_b.extend(value.to_le_bytes());
    }
    assert_eq!(
        DirectExtrusion::wrapper_curve_ref(family, &affine_b).map(|(r, range)| (r.value, range)),
        Some((1, Some([10.0, 20.0])))
    );
}

#[test]
fn uncompressed_3d_curve_and_jet_decode_to_expected_endpoints() {
    let mut curve = Vec::new();
    curve.extend(5_u32.to_le_bytes());
    curve.extend(2_u32.to_le_bytes());
    curve.push(0x04);
    curve.extend(0.0_f64.to_le_bytes());
    curve.extend(10.0_f64.to_le_bytes());
    curve.push(0x01);
    curve.extend(0_u16.to_le_bytes());
    for i in 0..6 {
        curve.extend((f64::from(i) * 2.0).to_le_bytes());
        curve.extend(1.0_f64.to_le_bytes());
        curve.extend(0.0_f64.to_le_bytes());
    }
    curve.extend(1_u16.to_le_bytes());
    curve.extend(1_u16.to_le_bytes());
    for v in [0.0_f64, 10.0, 1.0, 0.0] {
        curve.extend(v.to_le_bytes());
    }
    curve.extend([0x00, 0xfe, 0xff]);
    let decoded = uncompressed_3d_curve(&curve).expect("uncompressed 3D curve");
    assert_eq!(decoded.degree(), 5);
    assert_eq!(decoded.pole_count(), 6);

    let mut jet = Vec::new();
    jet.extend(5_u32.to_le_bytes());
    jet.extend(2_u32.to_le_bytes());
    jet.push(0x04);
    jet.extend(0.0_f64.to_le_bytes());
    jet.extend(1.0_f64.to_le_bytes());
    jet.push(0x01);
    jet.extend(2_u16.to_le_bytes());
    jet.extend(0_u16.to_le_bytes());
    for v in [
        0.0_f64, 1.0, 0.0, 0.0, 2.0, 2.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        0.0,
    ] {
        jet.extend(v.to_le_bytes());
    }
    jet.extend(0.0_f64.to_le_bytes());
    jet.extend(1.0_f64.to_le_bytes());
    jet.extend([0xfe, 0xff]);
    let decoded_jet = uncompressed_3d_jet(&jet).expect("uncompressed 3D jet");
    let end = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        EvaluationAdmission::Standard,
        &decoded_jet,
        1.0,
    )
    .expect("end")
    .get();
    assert!(end.distance(Point3::new(1.0, 0.0, 2.0)) < 1e-12);

    let mut out_of_range = jet;
    let hi_offset = out_of_range.len() - 10;
    out_of_range[hi_offset..hi_offset + 8].copy_from_slice(&2.0_f64.to_le_bytes());
    assert!(uncompressed_3d_jet(&out_of_range).is_none());
}

#[test]
fn uncompressed_3d_curve_and_jet_reject_hostile_counts() {
    let mut curve = Vec::new();
    curve.extend(5_u32.to_le_bytes());
    curve.extend(0x4000_0000_u32.to_le_bytes());
    curve.extend([0x04, 0x00]);
    assert!(uncompressed_3d_curve(&curve).is_none());

    let mut jet = Vec::new();
    jet.extend(5_u32.to_le_bytes());
    jet.extend(0x4000_0000_u32.to_le_bytes());
    jet.extend([0x04, 0x00]);
    assert!(uncompressed_3d_jet(&jet).is_none());
}
