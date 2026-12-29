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
        (&[0x08, 0x05], &[], [1, 1], [0.0, 2.0], Some([1.0, 3.0])),
        (&[0x00, 0x05], stored, [1, 2], [0.0, 1.0], Some([1.0, 4.0])),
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

#[test]
fn degree_four_compact_spline_with_implied_multiplicities_reads() {
    let mut payload = vec![0x01, 0x04, 0x0c, 0x01, 0x03];
    for knot in [0.0_f64, 1.0, 2.0] {
        payload.extend(knot.to_le_bytes());
    }
    payload.push(0x00);
    // degree 4, 3 knots (1 interior with implied multiplicity 2, ends 5+5): 12 - 5 = 7 poles
    for i in 0..7 {
        for c in [f64::from(i), 0.0_f64, 0.0] {
            payload.extend(c.to_le_bytes());
        }
    }
    payload.extend([0x01, 0x02]);
    for scalar in [0.0_f64, 2.0, 1.0, 0.0] {
        payload.extend(scalar.to_le_bytes());
    }
    payload.extend([0x00, 0x07]);
    assert!(
        space_spline(&payload).is_some(),
        "inferred degree-4 class-16 spline must decode"
    );
}

#[test]
fn unreferenced_refused_b2_class_16_is_reported() {
    let mut payload = vec![0x01, 0x01, 0x00, 0x01, 0x02];
    for knot in [2.0_f64, 1.0] {
        payload.extend(knot.to_le_bytes());
    }
    payload.extend([0x02, 0x02, 0x00]);
    for _ in 0..2 {
        for c in [0.0_f64, 0.0, 0.0] {
            payload.extend(c.to_le_bytes());
        }
    }
    payload.extend([0x01, 0x01]);
    for scalar in [1.0_f64, 2.0, 1.0, 0.0] {
        payload.extend(scalar.to_le_bytes());
    }
    payload.extend([0x00, 0x07]);
    let mut frame = vec![0xb2, 0x03, 0x16, u8::try_from(payload.len()).expect("len")];
    frame.extend(1_u32.to_le_bytes());
    frame.extend(payload);
    let records = consolidated_records(&frame);
    let mut refusal = LaneRefusals::new();
    super::report_unreferenced_refusals(&frame, &[], &records, ConsolidatedFamily::B, &mut refusal);
    let given_up =
        crate::test_support::with_service_context(|ctx| refusal.take_given_up(ctx, None))
            .expect("take given up");
    assert_eq!(
        given_up.len(),
        1,
        "refused class-16 record must be reported"
    );
}
