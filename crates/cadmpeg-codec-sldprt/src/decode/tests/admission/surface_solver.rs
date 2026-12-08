// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_VALUE: f64 = 1.0e-12;

fn intersection_surface_source() -> Vec<u8> {
    intersection_surface_source_with_error(0.001)
}

fn intersection_surface_source_with_error(chordal_error: f64) -> Vec<u8> {
    intersection_surface_source_with(&[chordal_error], 0.0, None)
}

fn splice(body: &mut Vec<u8>, old: &[u8], new: Vec<u8>) {
    let at = body
        .windows(old.len())
        .position(|bytes| bytes == old)
        .unwrap();
    body.splice(at..at + old.len(), new);
}

/// The offset of the one record that starts with `head`.
fn record_at(body: &[u8], head: [u8; 8]) -> usize {
    let mut starts = body
        .windows(head.len())
        .enumerate()
        .filter(|(_, bytes)| *bytes == head)
        .map(|(at, _)| at);
    let at = starts.next().expect("record");
    assert!(starts.next().is_none(), "one record starts with {head:?}");
    at
}

fn chart_composite(body: &mut Vec<u8>, attrs: [u16; 4], chordal_error: f64, points: [[f64; 3]; 3]) {
    use crate::test_support::parasolid::{be16, be32, bef64};
    let [composite, chart, start, end] = attrs;
    body.extend_from_slice(&[0, 0x26]);
    be16(body, composite);
    body.extend_from_slice(&[0; 14]);
    body.push(0x2b);
    for reference in [180, 200, chart, start, end] {
        be16(body, reference);
    }
    body.extend_from_slice(&[0, 0x28]);
    be32(body, 3);
    be16(body, chart);
    bef64(body, 0.0);
    bef64(body, 1.0);
    be32(body, 3);
    bef64(body, chordal_error);
    body.extend_from_slice(&[0; 8]);
    for _ in 0..2 {
        bef64(body, -31_415_800_000_000.0);
    }
    for point in points {
        for coordinate in point {
            bef64(body, coordinate);
        }
    }
    for (reference, point) in [(start, points[0]), (end, points[2])] {
        body.extend_from_slice(&[0, 0x29]);
        be32(body, 1);
        be16(body, reference);
        body.extend_from_slice(b"L?");
        for coordinate in point {
            bef64(body, coordinate);
        }
    }
}

/// A triangle whose first edge, and for a second error its second edge, runs
/// on an intersection chart. The shared vertex moves `vertex_offset_m` off the
/// first chart's end and stores `vertex_tolerance_m`.
fn intersection_surface_source_with(
    chordal_errors: &[f64],
    vertex_offset_m: f64,
    vertex_tolerance_m: Option<f64>,
) -> Vec<u8> {
    use crate::test_support::parasolid::{
        edge_use, nurbs_surface_carrier, plane_carrier, triangle_body,
    };
    let mut body = triangle_body();
    let bridge = body
        .windows(2)
        .position(|window| window == [0, 0x0e])
        .unwrap();
    body[bridge + 26..bridge + 28].copy_from_slice(&180_u16.to_be_bytes());
    let edge = body
        .windows(2)
        .position(|window| window == [0, 0x10])
        .unwrap();
    body[edge + 24..edge + 26].copy_from_slice(&190_u16.to_be_bytes());
    if chordal_errors.len() > 1 {
        splice(&mut body, &edge_use(41, 0), edge_use(41, 290));
    }
    if let Some(tolerance) = vertex_tolerance_m {
        let vertex = record_at(&body, [0, 0x12, 0, 51, 0, 0, 0, 0]);
        body[vertex + 18..vertex + 26].copy_from_slice(&tolerance.to_be_bytes());
    }
    let point = record_at(&body, [0, 0x1d, 0, 61, 0, 0, 0, 0]);
    body[point + 24..point + 32].copy_from_slice(&vertex_offset_m.to_be_bytes());
    body.extend(nurbs_surface_carrier(180, 181, 10));
    body.extend(plane_carrier(
        200,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    chart_composite(
        &mut body,
        [190, 194, 195, 196],
        chordal_errors[0],
        [[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]],
    );
    if let Some(&error) = chordal_errors.get(1) {
        chart_composite(
            &mut body,
            [290, 294, 295, 296],
            error,
            [[1.0, 0.0, 0.0], [0.5, 0.5, 0.0], [0.0, 1.0, 0.0]],
        );
    }
    crate::test_support::container::sldprt_with_body(&body)
}

fn decode_service(source: Vec<u8>) -> cadmpeg_test_support::EditableDecodeResult {
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    cadmpeg_test_support::EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut Cursor::new(source), &options)
            .unwrap(),
    )
}

fn intersection_chart_losses(decoded: &cadmpeg_test_support::EditableDecodeResult) -> Vec<String> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind()
                && loss.message.contains("intersection chart")
        })
        .map(|loss| loss.message.clone())
        .collect()
}

/// The parameter range and tolerance in mm of the edge on chart 190.
fn chart_edge(
    decoded: &cadmpeg_test_support::EditableDecodeResult,
) -> (Option<[f64; 2]>, Option<f64>) {
    let curve = cadmpeg_ir::ids::CurveId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "brep", "curve"),
        190_u32,
    );
    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.curve() == Some(&curve))
        .expect("edge on the chart");
    (
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
        edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
    )
}

#[test]
fn intersection_chart_edge_tolerance_is_the_chordal_error() {
    let source = intersection_surface_source();
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut Cursor::new(&source), &options)
            .unwrap(),
    );
    let tolerances: Vec<f64> = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.tolerance)
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .collect();
    let approximations: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind())
        .collect();
    assert_eq!(approximations.len(), 1);
    assert_eq!(
        approximations[0].message,
        "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 1 mm."
    );
    assert_eq!(tolerances.len(), 1);
    assert!((tolerances[0] - 1.0).abs() <= EPS_VALUE);
}

#[test]
fn intersection_chart_zero_error_is_exact_and_null_error_reports_an_absent_bound() {
    for (error, expected) in [
        (0.0, vec![]),
        (
            -31_415_800_000_000.0,
            vec!["1 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.".to_owned()],
        ),
    ] {
        let decoded = decode_service(intersection_surface_source_with_error(error));
        assert_eq!(intersection_chart_losses(&decoded), expected, "chordal error {error}");
        assert!(!decoded.ir().geometry.curves.is_empty());
    }
}

#[test]
fn intersection_chart_vertex_gap_reaches_the_edge_tolerance_for_every_chordal_error() {
    let null = -31_415_800_000_000.0;
    for (error, offset_m, vertex_tolerance_m, expected_mm) in [
        (null, 1.0e-9, None, 1.0e-6),
        (0.0, 1.0e-9, None, 1.0e-6),
        (null, 5.0e-7, Some(1.0e-6), 5.0e-4),
        (0.0, 5.0e-7, Some(1.0e-6), 5.0e-4),
        (0.001, 5.0e-7, Some(1.0e-6), 1.0),
    ] {
        let decoded = decode_service(intersection_surface_source_with(
            &[error],
            offset_m,
            vertex_tolerance_m,
        ));
        let (range, tolerance) = chart_edge(&decoded);
        let [low, high] = range.unwrap_or_else(|| panic!("edge range for chordal error {error}"));
        assert!(low < high, "chordal error {error}");
        let tolerance =
            tolerance.unwrap_or_else(|| panic!("edge tolerance for chordal error {error}"));
        assert!(
            (tolerance - expected_mm).abs() <= 1.0e-9 + 1.0e-6 * expected_mm,
            "chordal error {error}: tolerance {tolerance} mm"
        );
    }
}

#[test]
fn intersection_charts_with_numeric_and_null_errors_report_separately() {
    let decoded = decode_service(intersection_surface_source_with(
        &[0.001, -31_415_800_000_000.0],
        0.0,
        None,
    ));
    assert_eq!(
        intersection_chart_losses(&decoded),
        [
            "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 1 mm.",
            "1 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
        ]
    );
}

#[test]
fn geometry_surface_solver_derives_intersection_pcurve() {
    let source = intersection_surface_source();
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(
        crate::SldprtCodec
            .decode(&mut Cursor::new(&source), &options)
            .unwrap(),
    );
    assert!(decoded.ir().geometry.pcurves.iter().any(|pcurve| {
        pcurve.id.as_str().contains("#intersection:")
            && !decoded
                .source_fidelity()
                .annotations
                .provenance
                .contains_key(pcurve.id.as_str())
    }));
}

#[test]
fn exact_native_carriers_have_no_approximation_loss() {
    use crate::test_support::parasolid::{edge_use, linear_nurbs_curve_carrier, triangle_body};
    let mut body = triangle_body();
    let old_edge = edge_use(40, 0);
    let at = body
        .windows(old_edge.len())
        .position(|bytes| bytes == old_edge)
        .unwrap();
    body.splice(at..at + old_edge.len(), edge_use(40, 70));
    body.extend(linear_nurbs_curve_carrier(70, 80));
    let source = crate::test_support::container::sldprt_with_body(&body);
    let decoded = crate::SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.ir().geometry.curves.is_empty());
    assert!(!decoded.ir().geometry.surfaces.is_empty());
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind()
    }));
}
