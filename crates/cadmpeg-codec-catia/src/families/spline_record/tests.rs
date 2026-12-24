// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

use super::{
    space_spline, space_splines_from_records, ChartSpline, SpaceSpline, SpaceSplineRecord,
};
use crate::nurbs::LaneRefusals;
use crate::wire::records::{consolidated_records, ConsolidatedFamily};

const TOLERANCE: f64 = 1.0e-7;

fn splines(family: ConsolidatedFamily, data: &[u8]) -> Vec<SpaceSplineRecord> {
    space_splines_from_records(
        data,
        &consolidated_records(data),
        family,
        &mut LaneRefusals::new(),
    )
}

fn spline(payload: &[u8]) -> Option<(PcurveGeometry, [f64; 2])> {
    let ChartSpline { nurbs, range, .. } = ChartSpline::read(payload)?;
    Some((PcurveGeometry::Nurbs { nurbs }, range))
}

fn space(payload: &[u8]) -> SpaceSpline {
    space_spline(payload)
        .expect("a class-16 payload")
        .expect("lanes of a curve")
}

/// The fields after the poles of a `u32le` class-`21` record.
fn u32_tail(spans: u32, leading: u32, last_span: f64) -> Vec<u8> {
    let mut tail = vec![0x01, 0x00];
    tail.extend(spans.to_le_bytes());
    tail.extend(leading.to_le_bytes());
    tail.extend([0x00, 0x00]);
    for value in [last_span, 1.0, 0.0] {
        tail.extend(value.to_le_bytes());
    }
    tail.extend([0x00, 0xfe, 0xff]);
    tail
}

fn b2_nurbs_curve_stream(weights: [f64; 4]) -> Vec<u8> {
    let knot_end = 41.693_759_535_8_f64;
    let mut payload = vec![0x0d, 0x09, 0x0c];
    payload.extend_from_slice(&0.0f64.to_le_bytes());
    payload.extend_from_slice(&knot_end.to_le_bytes());
    payload.push(0x05);
    for point in [
        [11.0, 23.0, 37.0],
        [15.0, 31.0, 41.0],
        [24.0, 17.0, 43.0],
        [31.0, 29.0, 37.0],
    ] {
        for coordinate in point {
            payload.extend_from_slice(&f64::to_le_bytes(coordinate));
        }
    }
    for weight in weights {
        payload.extend_from_slice(&weight.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x05]);
    for value in [0.0, knot_end, 1.0, 0.0] {
        payload.extend_from_slice(&f64::to_le_bytes(value));
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    assert_eq!(payload.len(), 184);
    let mut record = vec![0xb2, 0x03, 0x16, 184, 0x19];
    record.extend(payload);
    record
}

#[test]
fn b2_nurbs_curve_parser_preserves_asymmetric_weights_in_source_order() {
    let curves = splines(
        ConsolidatedFamily::B,
        &b2_nurbs_curve_stream([1.0, 0.72, 1.31, 0.93]),
    );
    let [curve] = curves.as_slice() else {
        panic!("one rational curve");
    };
    assert_eq!(curve.spline.nurbs.degree(), 3);
    assert_eq!(curve.spline.nurbs.control_points().len(), 4);
    let weights = curve.spline.nurbs.pole_rows().weights();
    assert_eq!(weights, Some(vec![1.0, 0.72, 1.31, 0.93]));
    assert_eq!(curve.spline.nurbs.knots().len(), 8);
    assert_eq!(curve.spline.nurbs.knots()[..4], [0.0; 4]);
    assert_eq!(curve.spline.nurbs.knots()[4..], [41.693_759_535_8; 4]);
    assert_eq!(curve.spline.range, Some([0.0, 41.693_759_535_8]));
}

#[test]
fn b2_nurbs_curve_parser_rejects_broken_frame_invariants() {
    let valid = b2_nurbs_curve_stream([1.0, 0.72, 1.31, 0.93]);
    for offset in [6, 7, 24, 153, 154, 171, 179, 187, 188] {
        let mut broken = valid.clone();
        broken[offset] ^= 1;
        assert!(
            splines(ConsolidatedFamily::B, &broken).is_empty(),
            "offset {offset}"
        );
    }
    let mut nonpositive_weight = valid;
    nonpositive_weight[5 + 3 + 16 + 1 + 4 * 24..5 + 3 + 16 + 1 + 4 * 24 + 8]
        .copy_from_slice(&0.0f64.to_le_bytes());
    assert!(splines(ConsolidatedFamily::B, &nonpositive_weight).is_empty());
}

#[test]
fn b2_nurbs_curve_parser_rejects_nonfinite_knots_poles_and_weights() {
    let mut nonfinite_knot = b2_nurbs_curve_stream([1.0, 0.72, 1.31, 0.93]);
    nonfinite_knot[8..16].copy_from_slice(&f64::NAN.to_le_bytes());
    nonfinite_knot[155..163].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(splines(ConsolidatedFamily::B, &nonfinite_knot).is_empty());

    let mut nonfinite_pole = b2_nurbs_curve_stream([1.0, 0.72, 1.31, 0.93]);
    nonfinite_pole[25..33].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(splines(ConsolidatedFamily::B, &nonfinite_pole).is_empty());

    let mut infinite_weight = b2_nurbs_curve_stream([1.0, 0.72, 1.31, 0.93]);
    infinite_weight[121..129].copy_from_slice(&f64::INFINITY.to_le_bytes());
    assert!(splines(ConsolidatedFamily::B, &infinite_weight).is_empty());
}

fn a5_nurbs_curve_stream() -> Vec<u8> {
    let knots = [-2.220_264_955_47_f64, 0.0, 2.220_264_955_47];
    let points = [
        [25.024_609_677_8, 20.779_735_044_5, 13.0],
        [24.316_927_644_1, 21.223_788_035_6, 13.0],
        [23.708_153_935, 21.667_841_026_7, 13.0],
        [23.236_619_670_7, 22.111_894_017_8, 13.0],
        [22.763_380_329_3, 23.0, 13.0],
        [23.236_619_670_7, 23.888_105_982_2, 13.0],
        [23.708_153_935, 24.332_158_973_3, 13.0],
        [24.316_927_644_1, 24.776_211_964_4, 13.0],
        [25.024_609_677_8, 25.220_264_955_5, 13.0],
    ];
    let mut payload = vec![0x15, 0x0d, 0x0c];
    for knot in knots {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x01);
    for point in points {
        for coordinate in point {
            payload.extend_from_slice(&f64::to_le_bytes(coordinate));
        }
    }
    payload.extend_from_slice(&[0x05, 0x09]);
    for value in [0.0, knots[2], 1.0, 0.0] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    assert_eq!(payload.len(), 280);
    let mut record = vec![0xa5, 0x13, 0x16];
    record.extend_from_slice(
        &(u32::try_from(payload.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    record.push(0x0d);
    record.extend(payload);
    record
}

fn a5_nurbs_curve_stream_with_knot_count(knot_count: usize) -> Vec<u8> {
    assert_eq!(knot_count, 8193);
    let mut payload = vec![0x15, 0x08, 0x01, 0x20, 0x0c];
    for knot in 0..knot_count {
        payload.extend_from_slice(&f64::from(u32::try_from(knot).unwrap()).to_le_bytes());
    }
    payload.push(0x01);
    for _ in 0..(3 * knot_count) {
        for _ in 0..3 {
            payload.extend_from_slice(&0.0f64.to_le_bytes());
        }
    }
    payload.extend_from_slice(&[0x05, 0x09]);
    for value in [
        0.0,
        f64::from(u32::try_from(knot_count - 2).unwrap()),
        1.0,
        0.0,
    ] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    let mut record = vec![0xa5, 0x13, 0x16];
    record.extend_from_slice(
        &(u32::try_from(payload.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    record.push(0x0d);
    record.extend(payload);
    record
}

#[test]
fn a5_nurbs_curve_parser_expands_the_degree_five_knot_multiplicities() {
    let curves = splines(ConsolidatedFamily::A, &a5_nurbs_curve_stream());
    let [curve] = curves.as_slice() else {
        panic!("one degree-five curve");
    };
    assert_eq!(curve.spline.nurbs.degree(), 5);
    assert_eq!(curve.spline.nurbs.control_points().len(), 9);
    assert_eq!(curve.spline.nurbs.knots().len(), 15);
    assert_eq!(curve.spline.nurbs.knots()[..6], [-2.220_264_955_47; 6]);
    assert_eq!(curve.spline.nurbs.knots()[6..9], [0.0; 3]);
    assert_eq!(curve.spline.nurbs.knots()[9..], [2.220_264_955_47; 6]);
    assert!(curve.spline.nurbs.weights().is_none());
    assert_eq!(
        curve.spline.range,
        Some([-2.220_264_955_47, 2.220_264_955_47])
    );
}

#[test]
fn a5_nurbs_curve_parser_accepts_frame_bounded_knot_count() {
    let curves = splines(
        ConsolidatedFamily::A,
        &a5_nurbs_curve_stream_with_knot_count(8193),
    );
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].spline.nurbs.control_points().len(), 24_579);
    assert_eq!(curves[0].spline.nurbs.knots().len(), 24_585);
    assert_eq!(curves[0].spline.range, Some([0.0, 8192.0]));
}

#[test]
fn a5_nurbs_curve_parser_rejects_nonfinite_knots_and_control_points() {
    let mut nonfinite_knot = a5_nurbs_curve_stream();
    nonfinite_knot[11..19].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(splines(ConsolidatedFamily::A, &nonfinite_knot).is_empty());

    let mut nonfinite_control_point = a5_nurbs_curve_stream();
    nonfinite_control_point[36..44].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(splines(ConsolidatedFamily::A, &nonfinite_control_point).is_empty());
}

#[test]
fn a5_nurbs_curve_parser_rejects_broken_frame_invariants() {
    let valid = a5_nurbs_curve_stream();
    for offset in [8, 9, 10, 35, 252, 253, 270, 278, 286, 287] {
        let mut broken = valid.clone();
        broken[offset] ^= 1;
        assert!(
            splines(ConsolidatedFamily::A, &broken).is_empty(),
            "offset {offset}"
        );
    }
}

#[test]
fn explicit_domain_cubic_uses_the_stored_interval() {
    let mut bytes = vec![5, 0x0e];
    for value in [2.0_f64, 5.0, 3.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0x0d, 0x09, 0x0e]);
    for value in [3.0_f64, 5.0, 0.0, 2.0, 1.0, 2.0, 2.0, 2.0, 3.0, 2.0] {
        bytes.extend(value.to_le_bytes());
    }
    let (curve, range) = spline(&bytes).unwrap();
    assert_eq!(range, [3.0, 5.0]);
    let midpoint = pcurve_uv(EvaluationAdmission::Standard, &curve, 4.0)
        .unwrap()
        .get();
    assert!((midpoint.u - 1.5).abs() < TOLERANCE);
    assert!((midpoint.v - 2.0).abs() < TOLERANCE);

    let mut wrong_span = bytes.clone();
    wrong_span[2..10].copy_from_slice(&2.5_f64.to_le_bytes());
    assert!(spline(&wrong_span).is_none());

    bytes.push(0);
    assert!(spline(&bytes).is_none());
}

#[test]
fn extended_spline_keeps_poles_outside_the_active_trim() {
    for (header, marker, knots, suffix, active) in [
        (
            &b"\x3a\x09"[..],
            &b"\x08\x05"[..],
            &[-2.0_f64, 0.0, 0.5, 1.5, 3.0][..],
            &b"\x05"[..],
            [0.0, 1.5],
        ),
        (
            &b"\x3e"[..],
            &b"\x0c"[..],
            &[0.0_f64, 1.0, 3.0][..],
            &b"\x05"[..],
            [0.0, 1.0],
        ),
        (
            &b"\x7e"[..],
            &b"\x08\x09"[..],
            &[-3.0, -1.0, 0.0, 1.0][..],
            &b"\x01\x05"[..],
            [0.0, 1.0],
        ),
    ] {
        let mut bytes = vec![5];
        bytes.extend(header);
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend([21, u8::try_from(4 * knots.len() + 1).unwrap()]);
        bytes.extend(marker);
        for knot in knots {
            bytes.extend(knot.to_le_bytes());
        }
        for index in 0..6 + 3 * (knots.len() - 2) {
            bytes.extend(f64::from(u32::try_from(index).unwrap()).to_le_bytes());
            bytes.extend(0.0_f64.to_le_bytes());
        }
        bytes.extend(suffix);
        let (curve, range) = spline(&bytes).expect("extended trim");
        assert_eq!(range, active);
        let mut wrong_span = bytes.clone();
        wrong_span[1 + header.len()..][..8].copy_from_slice(&1.25_f64.to_le_bytes());
        assert!(spline(&wrong_span).is_none());
        for endpoint in [knots[0], knots[knots.len() - 1]] {
            assert!(pcurve_uv(EvaluationAdmission::Standard, &curve, endpoint).is_ok());
        }
    }
}

#[test]
fn extended_single_span_requires_its_terminal_control() {
    let mut bytes = vec![5, 0x7e];
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([21, 9, 0x0c]);
    for knot in [0.0_f64, 1.0] {
        bytes.extend(knot.to_le_bytes());
    }
    for index in 0..6 {
        bytes.extend(f64::from(index).to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
    }
    bytes.extend([1, 5]);
    assert!(spline(&bytes).is_some());
    for control in [1, 9, 0xfd] {
        *bytes.last_mut().expect("terminal control") = control;
        assert!(spline(&bytes).is_none());
    }
    bytes.pop();
    assert!(spline(&bytes).is_none());
}

#[test]
fn uncompressed_spline_decodes_uniform_and_explicit_multiplicities() {
    for explicit_mults in [false, true] {
        let mut bytes = vec![0x05, 0x00, 0x00];
        bytes.extend(3_u32.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.push(0x04);
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend(2.0_f64.to_le_bytes());
        if explicit_mults {
            bytes.push(0x00);
            bytes.extend(4_u32.to_le_bytes());
            bytes.extend(4_u32.to_le_bytes());
        } else {
            bytes.push(0x01);
        }
        for i in 0..4 {
            bytes.extend(f64::from(i).to_le_bytes());
            bytes.extend(1.0_f64.to_le_bytes());
        }
        bytes.extend([0x01, 0x00]);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend([0x00, 0x00]);
        bytes.extend(2.0_f64.to_le_bytes());
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend([0x00, 0xfe, 0xff]);
        let (curve, range) = spline(&bytes).expect("uncompressed spline");
        assert_eq!(range, [0.0, 2.0]);
        let mid = pcurve_uv(EvaluationAdmission::Standard, &curve, 1.0)
            .expect("midpoint")
            .get();
        assert!((mid.u - 1.5).abs() < TOLERANCE);
        assert!((mid.v - 1.0).abs() < TOLERANCE);
    }
}

#[test]
fn compact_multi_span_cubic_spline_uses_interior_multiplicity_one() {
    let mut bytes = vec![0x05, 0x1a, 0x0d];
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0x0d, 0x11, 0x0c]);
    for knot in [0.0_f64, 1.0, 2.0, 3.0] {
        bytes.extend(knot.to_le_bytes());
    }
    for i in 0..6 {
        bytes.extend(f64::from(i).to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
    }
    let (curve, range) = spline(&bytes).expect("compact cubic spline");
    assert_eq!(range, [0.0, 3.0]);
    let mid = pcurve_uv(EvaluationAdmission::Standard, &curve, 1.5)
        .expect("midpoint")
        .get();
    assert!(mid.u.is_finite() && (mid.v - 0.0).abs() < TOLERANCE);
}

#[test]
fn class21_spline_uses_the_stored_knot_origin() {
    let mut bytes = vec![0x05, 0x1e];
    bytes.extend(3.0_f64.to_le_bytes());
    bytes.extend([0x05, 0x09, 0x0c]);
    for value in [-1.0_f64, 2.0, 0.0, 0.0, 1.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    let (_, range) = spline(&bytes).expect("valid fixture trim");
    assert_eq!(range, [-1.0, 2.0]);
}

#[test]
fn single_span_cubic_spline_decodes_exact_bezier_pcurve() {
    let mut bytes = vec![0x05, 0x1e];
    bytes.extend(2.0_f64.to_le_bytes());
    bytes.extend([0x0d, 0x09, 0x0c]); // degree 3, 2 distinct knots, uniform marker
    for value in [1.0_f64, 3.0, 0.0, 2.0, 1.0, 2.0, 2.0, 2.0, 3.0, 2.0] {
        bytes.extend(value.to_le_bytes());
    }
    let (curve, range) = spline(&bytes).expect("cubic single-span pcurve");
    assert_eq!(range, [1.0, 3.0]);
    let mid = pcurve_uv(EvaluationAdmission::Standard, &curve, 2.0)
        .expect("midpoint")
        .get();
    assert!((mid.u - 1.5).abs() < TOLERANCE);
    assert!((mid.v - 2.0).abs() < TOLERANCE);
}

#[test]
fn explicit_multiplicity_spline_decodes_0x1a_and_extended_0x3a() {
    // Form 0x1a: 2 spans, degree 5, 3 distinct knots, explicit multiplicities [6, 2, 6] => 8 poles.
    let mut bytes = vec![0x05, 0x1a, 0x09];
    bytes.extend(1.5_f64.to_le_bytes());
    bytes.extend([0x15, 0x0d, 0x04]);
    for knot in [0.0_f64, 1.0, 2.5] {
        bytes.extend(knot.to_le_bytes());
    }
    bytes.extend([0x19, 0x09, 0x19]);
    for i in 0..8_u32 {
        bytes.extend(f64::from(i).to_le_bytes());
        bytes.extend(2.0_f64.to_le_bytes());
    }
    let (curve, range) = spline(&bytes).expect("explicit multiplicity 0x1a");
    assert_eq!(range, [0.0, 2.5]);
    let mid = pcurve_uv(EvaluationAdmission::Standard, &curve, 1.0)
        .expect("interior evaluation")
        .get();
    assert!((mid.v - 2.0).abs() < TOLERANCE);

    // Reject invalid interior multiplicity (> degree).
    let mut bad = bytes.clone();
    bad[14 + 24 + 1] = 0x19;
    assert!(spline(&bad).is_none());

    // Extended 0x3a with marker 0x00 (leading=1) and explicit multiplicities [6, 2, 3, 6] => 11 poles.
    let mut ext = vec![0x05, 0x3a, 0x05];
    ext.extend(2.0_f64.to_le_bytes());
    ext.extend([0x15, 0x11, 0x00, 0x05]);
    for knot in [-1.0_f64, 0.0, 2.0, 4.0] {
        ext.extend(knot.to_le_bytes());
    }
    ext.extend([0x19, 0x09, 0x0d, 0x19]);
    for i in 0..11_u32 {
        ext.extend(f64::from(i).to_le_bytes());
        ext.extend((-1.0_f64).to_le_bytes());
    }
    ext.push(0x05); // trailing = 1
    let (_, ext_range) = spline(&ext).expect("extended explicit multiplicity 0x3a");
    assert_eq!(ext_range, [0.0, 2.0]);
}

#[test]
fn spline_decodes_multibyte_compact_int_counts() {
    let count = 65_usize;
    let spans = count - 1;
    let mut bytes = vec![0x05, 0x1a, 0x04, u8::try_from(spans).expect("span count")];
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0x15, 0x04, u8::try_from(count).expect("knot count"), 0x0c]);
    for i in 0..count {
        let knot = f64::from(u32::try_from(i).expect("knot index"));
        bytes.extend(knot.to_le_bytes());
    }
    let pole_count = 6 + 3 * (count - 2);
    for i in 0..pole_count {
        let coord = f64::from(u32::try_from(i).expect("pole index"));
        bytes.extend(coord.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
    }
    let (_, range) = spline(&bytes).expect("multibyte compact_int spline");
    assert_eq!(range, [0.0, 64.0]);
}

#[test]
fn u32_chart_spline_reads_a_quintic_span() {
    const TEST_TOLERANCE: f64 = 1.0e-12;
    let mut payload = vec![0x05, 0x00, 0x00];
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&2_u32.to_le_bytes());
    payload.push(0x04);
    for knot in [0.0_f64, 2.0_f64] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x01);
    for i in 0..6 {
        payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        payload.extend_from_slice(&(f64::from(i) * 2.0).to_le_bytes());
    }
    payload.extend(u32_tail(1, 0, 2.0));
    let ChartSpline {
        support,
        nurbs,
        range,
        ..
    } = ChartSpline::read(&payload).expect("decoded 0x21 pcurve");
    assert_eq!(support.value, 1);
    assert_eq!(nurbs.degree(), 5);
    assert_eq!(nurbs.control_points().len(), 6);
    assert!((range[0] - 0.0).abs() < TEST_TOLERANCE);
    assert!((range[1] - 2.0).abs() < TEST_TOLERANCE);
}

#[test]
fn compact_space_spline_reads_one_and_several_spans() {
    // Single-span degree-5 B_16 curve with shifted knots [10.0, 25.0] and terminal-span tail [0.0, 15.0].
    let mut payload = vec![0x15, 0x09, 0x0c];
    for k in [10.0_f64, 25.0] {
        payload.extend_from_slice(&k.to_le_bytes());
    }
    payload.push(0x01);
    for i in 0..6 {
        payload.extend_from_slice(&(f64::from(i) * 3.0).to_le_bytes());
        payload.extend_from_slice(&0.0_f64.to_le_bytes());
        payload.extend_from_slice(&5.0_f64.to_le_bytes());
    }
    payload.extend_from_slice(&[0x05, 0x05]);
    for v in [0.0_f64, 15.0, 1.0, 0.0] {
        payload.extend_from_slice(&v.to_le_bytes());
    }
    payload.extend_from_slice(&[0x00, 0x07]);
    let curve = space(&payload);
    assert_eq!(curve.nurbs.degree(), 5);
    assert_eq!(curve.nurbs.control_points().len(), 6);
    assert_eq!(curve.range, Some([10.0, 25.0]));

    // Multi-span degree-5 A_16 curve with 4 knots [0, 10, 20, 22] and terminal-span tail [0.0, 2.0].
    let mut a_payload = vec![0x15, 0x11, 0x0c];
    for k in [0.0_f64, 10.0, 20.0, 22.0] {
        a_payload.extend_from_slice(&k.to_le_bytes());
    }
    a_payload.push(0x01);
    for i in 0..12 {
        a_payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        a_payload.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
        a_payload.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    a_payload.extend_from_slice(&[0x05, 0x0d]);
    for v in [0.0_f64, 2.0, 1.0, 0.0] {
        a_payload.extend_from_slice(&v.to_le_bytes());
    }
    a_payload.extend_from_slice(&[0x00, 0x07]);
    let a_curve = space(&a_payload);
    assert_eq!(a_curve.nurbs.degree(), 5);
    assert_eq!(a_curve.nurbs.control_points().len(), 12);
    assert_eq!(a_curve.range, Some([0.0, 22.0]));
}

#[test]
fn u32_chart_spline_reads_the_00_marker_and_stored_multiplicities() {
    const TOL: f64 = 1.0e-12;
    let mut payload = vec![0x05, 0x00, 0x00];
    payload.extend_from_slice(&3_u32.to_le_bytes()); // degree 3
    payload.extend_from_slice(&3_u32.to_le_bytes()); // 3 distinct knots
    payload.push(0x00);
    payload.extend_from_slice(&0_u32.to_le_bytes()); // no leading span
    for knot in [0.0_f64, 1.0, 2.0] {
        payload.extend_from_slice(&knot.to_le_bytes());
    }
    payload.push(0x00); // explicit multiplicities [4, 2, 4] -> 10 - 4 = 6 poles
    for mult in [4_u32, 2, 4] {
        payload.extend_from_slice(&mult.to_le_bytes());
    }
    for i in 0..6 {
        payload.extend_from_slice(&(f64::from(i)).to_le_bytes());
        payload.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
    }
    payload.extend(u32_tail(2, 0, 1.0));
    let ChartSpline {
        support,
        nurbs,
        range,
        ..
    } = ChartSpline::read(&payload).expect("0x21 explicit mults");
    assert_eq!(support.value, 1);
    assert_eq!(nurbs.degree(), 3);
    assert_eq!(nurbs.control_points().len(), 6);
    assert!((range[0] - 0.0).abs() < TOL);
    assert!((range[1] - 2.0).abs() < TOL);
}

#[test]
fn compact_chart_spline_reads_forms_1a_3a_and_1e() {
    // 0x1a form: 1 span, degree 1, 2 knots, 2 poles
    let mut p1a = vec![0x05, 0x1a, 0x05];
    p1a.extend_from_slice(&1.0_f64.to_le_bytes());
    p1a.extend_from_slice(&[0x05, 0x09, 0x0c]);
    for v in [0.0_f64, 1.0, 0.0, 0.0, 1.0, 2.0] {
        p1a.extend_from_slice(&v.to_le_bytes());
    }
    let ChartSpline {
        support: sref,
        nurbs,
        range,
        ..
    } = ChartSpline::read(&p1a).expect("0x1a pcurve");
    assert_eq!(sref.value, 1);
    assert_eq!(nurbs.degree(), 1);
    assert_eq!(nurbs.control_points().len(), 2);
    assert!((range[1] - 1.0).abs() < 1.0e-12);

    // 0x3a form with explicit multiplicities (0x04): 3 knots, mults [2, 1, 2] -> 3 poles
    let mut p3a = vec![0x05, 0x3a, 0x05];
    p3a.extend_from_slice(&1.0_f64.to_le_bytes());
    p3a.extend_from_slice(&[0x05, 0x0d, 0x04]);
    for k in [0.0_f64, 1.0, 2.0] {
        p3a.extend_from_slice(&k.to_le_bytes());
    }
    // Explicit compact-int multiplicities: 2 (0x09), 1 (0x05), 2 (0x09)
    p3a.extend_from_slice(&[0x09, 0x05, 0x09]);
    for v in [0.0_f64, 0.0, 1.0, 1.0, 2.0, 0.0] {
        p3a.extend_from_slice(&v.to_le_bytes());
    }
    p3a.push(0x05); // one trailing span
    let ChartSpline {
        nurbs: nurbs3a,
        range: range3a,
        ..
    } = ChartSpline::read(&p3a).expect("0x3a explicit pcurve");
    assert_eq!(nurbs3a.degree(), 1);
    assert_eq!(nurbs3a.control_points().len(), 3);
    assert_eq!(range3a, [0.0, 1.0]);

    // 0x1a form with explicit multiplicities (0x04): degree 5, 4 knots, mults [6, 2, 3, 6] -> 11 poles
    let mut p1a_explicit = vec![0x05, 0x1a, 0x0d];
    p1a_explicit.extend_from_slice(&1.0_f64.to_le_bytes());
    p1a_explicit.extend_from_slice(&[0x15, 0x11, 0x04]);
    for k in [0.0_f64, 1.0, 2.0, 3.0] {
        p1a_explicit.extend_from_slice(&k.to_le_bytes());
    }
    // Multiplicities [6, 2, 3, 6] encoded as compact_uint (4n+1): 0x19, 0x09, 0x0d, 0x19
    p1a_explicit.extend_from_slice(&[0x19, 0x09, 0x0d, 0x19]);
    for i in 0..11 {
        p1a_explicit.extend_from_slice(&(f64::from(i)).to_le_bytes());
        p1a_explicit.extend_from_slice(&(f64::from(i) * 0.25).to_le_bytes());
    }
    let ChartSpline {
        nurbs: nurbs1a_exp,
        range: range1a_exp,
        ..
    } = ChartSpline::read(&p1a_explicit).expect("0x1a explicit pcurve");
    assert_eq!(nurbs1a_exp.degree(), 5);
    assert_eq!(nurbs1a_exp.control_points().len(), 11);
    assert_eq!(nurbs1a_exp.knots().len(), 17);
    assert!((range1a_exp[1] - 3.0).abs() < 1.0e-12);

    // 0x1e single-span cubic pcurve (no explicit span_count byte)
    let mut p1e = vec![0x05, 0x1e];
    p1e.extend_from_slice(&2.0_f64.to_le_bytes());
    p1e.extend_from_slice(&[0x0d, 0x09, 0x0c]);
    for k in [0.0_f64, 2.0] {
        p1e.extend_from_slice(&k.to_le_bytes());
    }
    for i in 0..4 {
        p1e.extend_from_slice(&(f64::from(i)).to_le_bytes());
        p1e.extend_from_slice(&(f64::from(i) * 0.5).to_le_bytes());
    }
    let ChartSpline {
        nurbs: nurbs1e,
        range: range1e,
        ..
    } = ChartSpline::read(&p1e).expect("0x1e cubic pcurve");
    assert_eq!(nurbs1e.degree(), 3);
    assert_eq!(nurbs1e.control_points().len(), 4);
    assert!((range1e[1] - 2.0).abs() < 1.0e-12);

    // 0x1e single-span degree-2 and degree-4 pcurves decode; non-extended 0x1e rejects >2 knots.
    for deg in [2u32, 4u32] {
        let mut p1e_deg = vec![0x05, 0x1e];
        p1e_deg.extend_from_slice(&1.0_f64.to_le_bytes());
        p1e_deg.extend_from_slice(&[u8::try_from(deg * 4 + 1).expect("deg"), 0x09, 0x0c]);
        for k in [0.0_f64, 1.0] {
            p1e_deg.extend_from_slice(&k.to_le_bytes());
        }
        for i in 0..=deg {
            p1e_deg.extend_from_slice(&f64::from(i).to_le_bytes());
            p1e_deg.extend_from_slice(&0.5_f64.to_le_bytes());
        }
        let ChartSpline {
            nurbs: nurbs_deg, ..
        } = ChartSpline::read(&p1e_deg).expect("0x1e single-span degree 2/4");
        assert_eq!(nurbs_deg.degree(), deg);
        assert_eq!(
            nurbs_deg.control_points().len(),
            usize::try_from(deg + 1).expect("poles")
        );
    }
    let mut p1e_three_knots = vec![0x05, 0x1e];
    p1e_three_knots.extend_from_slice(&2.0_f64.to_le_bytes());
    p1e_three_knots.extend_from_slice(&[0x0d, 0x0d, 0x0c]);
    for k in [0.0_f64, 1.0, 2.0] {
        p1e_three_knots.extend_from_slice(&k.to_le_bytes());
    }
    for i in 0..5 {
        p1e_three_knots.extend_from_slice(&f64::from(i).to_le_bytes());
        p1e_three_knots.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    assert!(ChartSpline::read(&p1e_three_knots).is_none());
}

fn build_spline_payload(
    degree: u8,
    knots: &[f64],
    mults: Option<&[u8]>,
    points: &[[f64; 3]],
) -> Vec<u8> {
    let mut pl = Vec::new();
    pl.push(degree * 4 + 1);
    pl.push(u8::try_from(knots.len()).expect("knots") * 4 + 1);
    pl.push(if mults.is_some() { 0x04 } else { 0x0c });
    for &k in knots {
        pl.extend(k.to_le_bytes());
    }
    if let Some(mults) = mults {
        for &m in mults {
            pl.push(m * 4 + 1);
        }
    }
    pl.push(0x01); // non-rational
    for pt in points {
        for c in pt {
            pl.extend(c.to_le_bytes());
        }
    }
    pl.push(0x05);
    pl.push(u8::try_from(knots.len() - 1).expect("spans") * 4 + 1);
    for v in [
        0.0_f64,
        knots[knots.len() - 1] - knots[knots.len() - 2],
        1.0,
        0.0,
    ] {
        pl.extend(v.to_le_bytes());
    }
    pl.extend([0x00, 0x07]);
    pl
}

#[test]
fn decodes_clamped_and_multispan_nonrational_wire_splines() {
    let single = build_spline_payload(
        2,
        &[1.0, 4.0],
        None,
        &[[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]],
    );
    let curve = space(&single);
    assert_eq!(curve.nurbs.degree(), 2);
    assert_eq!(curve.range, Some([1.0, 4.0]));
    assert_eq!(curve.nurbs.control_points().len(), 3);

    let hostile = [0x05, 0x08, 0x00, 0x00, 0x00, 0x40, 0x04, 0, 0, 0, 0, 0];
    assert!(space_spline(&hostile).is_none());

    let multi = build_spline_payload(
        2,
        &[0.0, 2.0, 5.0],
        Some(&[3, 1, 3]),
        &[
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, 1.0, 0.0],
            [3.0, 0.0, 0.0],
        ],
    );
    let multi_curve = space(&multi);
    assert_eq!(multi_curve.nurbs.degree(), 2);
    assert_eq!(multi_curve.range, Some([0.0, 5.0]));
    assert_eq!(multi_curve.nurbs.control_points().len(), 4);
}

#[test]
fn u32_space_spline_reads_one_span() {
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
    let decoded = space(&curve);
    assert_eq!(decoded.nurbs.degree(), 5);
    assert_eq!(decoded.nurbs.pole_count(), 6);
    assert_eq!(decoded.range, Some([0.0, 10.0]));
}

/// A degree-1 class-`16` payload over the knots 0, 1, 3, and 6.
fn polyline(marker: &[u8], multiplicities: &[u8], ordinals: [u8; 2], limits: [f64; 2]) -> Vec<u8> {
    let mut payload = [&[0x05, 0x11][..], marker].concat();
    payload.extend([0.0_f64, 1.0, 3.0, 6.0].map(f64::to_le_bytes).concat());
    payload.extend(multiplicities);
    payload.push(0x01);
    for pole in 0..4 {
        payload.extend([f64::from(pole), 0.0, 0.0].map(f64::to_le_bytes).concat());
    }
    payload.extend(ordinals.map(|ordinal| 4 * ordinal + 1));
    payload.extend(
        [limits[0], limits[1], 1.0, 0.0]
            .map(f64::to_le_bytes)
            .concat(),
    );
    payload.extend([0x00, 0x07]);
    payload
}

#[test]
fn a_space_spline_is_active_between_its_stored_limits() {
    let stored = &[0x09, 0x05, 0x05, 0x09][..];
    for (marker, multiplicities, ordinals, limits, range) in [
        (&[0x0c][..], &[][..], [1, 3], [0.0, 3.0], Some([0.0, 6.0])),
        (&[0x0c], &[], [1, 2], [0.25, 0.5], Some([0.25, 1.5])),
        (&[0x04], stored, [2, 3], [0.0, 1.0], Some([1.0, 4.0])),
        // One leading knot: ordinal 1 selects the second knot.
        (&[0x08, 0x05], &[], [1, 1], [0.0, 2.0], Some([1.0, 3.0])),
        (&[0x00, 0x05], stored, [1, 2], [0.0, 1.0], Some([1.0, 4.0])),
        // The limits pass the last knot, name no knot, or do not increase.
        (&[0x0c], &[], [1, 3], [0.0, 6.0], None),
        (&[0x08, 0x05], &[], [1, 4], [0.0, 0.0], None),
        (&[0x0c], &[], [2, 1], [0.0, 0.0], None),
    ] {
        let spline = space(&polyline(marker, multiplicities, ordinals, limits));
        assert_eq!(spline.range, range, "{marker:?} {ordinals:?} {limits:?}");
        assert_eq!(
            spline.nurbs.knots()[..],
            [0.0, 0.0, 1.0, 3.0, 6.0, 6.0],
            "the curve keeps the knots outside its limits"
        );
    }
}

#[test]
fn a_space_spline_with_unclamped_ends_is_given_up() {
    for multiplicities in [[0x05, 0x09, 0x05, 0x09], [0x09, 0x05, 0x09, 0x05]] {
        let payload = polyline(&[0x04], &multiplicities, [1, 3], [0.0, 3.0]);
        assert!(space_spline(&payload).expect("a class-16 payload").is_err());
        let length = u8::try_from(payload.len()).expect("a short record");
        let record = [&[0xb2, 0x03, 0x16, length, 0x05][..], &payload].concat();
        let mut refusal = LaneRefusals::new();
        let curves = space_splines_from_records(
            &record,
            &consolidated_records(&record),
            ConsolidatedFamily::B,
            &mut refusal,
        );
        assert!(curves.is_empty());
        assert!(refusal.holds("b2-nurbs-curve", 0));
    }
}

#[test]
fn u32_space_spline_refuses_a_knot_count_that_its_bytes_cannot_hold() {
    let mut curve = Vec::new();
    curve.extend(5_u32.to_le_bytes());
    curve.extend(0x4000_0000_u32.to_le_bytes());
    curve.extend([0x04, 0x00]);
    assert!(space_spline(&curve).is_none());

    let mut oversized = Vec::new();
    oversized.extend_from_slice(&64_u32.to_le_bytes());
    oversized.extend_from_slice(&2_000_000_u32.to_le_bytes());
    assert!(space_spline(&oversized).is_none());
}

/// The implicit interior multiplicity does not depend on the integer width.
#[test]
fn implicit_interior_knots_follow_the_degree_in_both_widths() {
    for (degree, multiplicity) in [(1_u32, 1_u32), (2, 1), (3, 1), (5, 3)] {
        let poles = degree + 1 + multiplicity;
        let lanes = |payload: &mut Vec<u8>| {
            for pole in 0..poles {
                payload.extend(f64::from(pole).to_le_bytes());
                payload.extend(1.0_f64.to_le_bytes());
            }
        };
        let knots = [0.0_f64, 1.0, 3.0].map(f64::to_le_bytes).concat();
        let mut wide = vec![0x05, 0x00, 0x00];
        wide.extend(degree.to_le_bytes());
        wide.extend(3_u32.to_le_bytes());
        wide.push(0x04);
        wide.extend(&knots);
        wide.push(0x01);
        lanes(&mut wide);
        wide.extend(u32_tail(2, 0, 2.0));
        let mut compact = vec![0x05, 0x1a, 0x09];
        compact.extend(2.0_f64.to_le_bytes());
        compact.extend([u8::try_from(4 * degree + 1).unwrap(), 0x0d, 0x0c]);
        compact.extend(&knots);
        lanes(&mut compact);
        let wide = ChartSpline::read(&wide).expect("a u32 record");
        assert_eq!(Some(&wide), ChartSpline::read(&compact).as_ref());
        assert_eq!(wide.range, [0.0, 3.0]);
        assert_eq!(
            wide.nurbs.control_points().len(),
            usize::try_from(poles).unwrap()
        );
    }
}
