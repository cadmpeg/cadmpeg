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

/// A triangle whose second edge, and for a second error its third edge, runs
/// on an intersection chart. The shared vertex moves `vertex_offset_m` off the
/// first chart's end and stores `vertex_tolerance_m`.
fn intersection_surface_source_with(
    chordal_errors: &[f64],
    vertex_offset_m: f64,
    vertex_tolerance_m: Option<f64>,
) -> Vec<u8> {
    use crate::test_support::parasolid::{triangle_line, triangle_sheet, Triangle};
    let origin = [0.0; 3];
    let two_charts = chordal_errors.len() > 1;
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).on_surface(180).with_curves([
        70,
        190,
        if two_charts { 290 } else { 72 },
    ])]);
    triangle_line(&mut nodes, 10, origin, 0);
    if !two_charts {
        triangle_line(&mut nodes, 10, origin, 2);
    }
    nodes
        .nurbs_surface(
            180,
            181,
            ([1, 1], [2, 2]),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.5],
            ],
            [&[0.0, 1.0], &[0.0, 1.0]],
            [&[2, 2], &[2, 2]],
        )
        .plane(200, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .intersection(190, [180, 200], 194, (195, 196))
        .chart(
            194,
            (0.0, 1.0),
            chordal_errors[0],
            &[[0.0, 0.0, 0.0], [0.5, 0.0, 0.0], [1.0, 0.0, 0.0]],
        )
        .limit(195, b'L', [0.0, 0.0, 0.0])
        .limit(196, b'L', [1.0, 0.0, 0.0]);
    if let Some(&error) = chordal_errors.get(1) {
        nodes
            .intersection(290, [180, 200], 294, (295, 296))
            .chart(
                294,
                (0.0, 1.0),
                error,
                &[[1.0, 0.0, 0.0], [0.5, 0.5, 0.0], [0.0, 1.0, 0.0]],
            )
            .limit(295, b'L', [1.0, 0.0, 0.0])
            .limit(296, b'L', [0.0, 1.0, 0.0]);
    }
    let mut body = nodes.stream_body();
    if let Some(tolerance) = vertex_tolerance_m {
        let vertex = record_at(&body, [0, 0x12, 0, 51, 0, 0, 0, 0]);
        body[vertex + 18..vertex + 26].copy_from_slice(&tolerance.to_be_bytes());
    }
    let point = record_at(&body, [0, 0x1d, 0, 61, 0, 0, 0, 0]);
    body[point + 24..point + 32].copy_from_slice(&vertex_offset_m.to_be_bytes());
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
                && loss.message.contains("use approximate carriers")
        })
        .map(|loss| loss.message.clone())
        .collect()
}

/// The parameter range and tolerance in mm of the edge on the intersection
/// curve of chart 190.
fn chart_edge(
    decoded: &cadmpeg_test_support::EditableDecodeResult,
) -> (Option<[f64; 2]>, Option<f64>) {
    let edge = decoded
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| {
            edge.curve()
                .is_some_and(|curve| curve.as_str().contains(":intersection-crv#"))
        })
        .expect("edge on the chart");
    (
        edge.param_range().map(cadmpeg_ir::units::FiniteVector::get),
        edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
    )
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
    let model = &decoded.ir().geometry;
    assert!(model
        .coedges
        .iter()
        .filter(|coedge| coedge.edge.as_str().ends_with("edge#41"))
        .all(|coedge| !coedge.pcurves.is_empty()));
    assert!(!model.pcurves.is_empty());
}

#[test]
fn exact_native_carriers_have_no_approximation_loss() {
    let source = crate::test_support::container::sldprt_with_body(
        &crate::test_support::parasolid::nurbs_sketch_body(false),
    );
    let decoded = crate::SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.ir().geometry.curves.is_empty());
    assert!(!decoded.ir().geometry.surfaces.is_empty());
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::GeometryCarrierApproximated.kind()
    }));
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

/// A triangle whose second edge runs on a closed intersection chart: a
/// rectangle whose seam lies between the edge's two vertices. The stored senses
/// run the edge from `(0, 0, 0)` to `(1, 0, 0)` in the chart's direction,
/// through the seam.
fn closed_chart_source() -> Vec<u8> {
    use crate::test_support::parasolid::{triangle_line, triangle_sheet, Triangle};
    let origin = [0.0; 3];
    let seam = [0.5, 0.0, 0.0];
    let mut nodes = triangle_sheet(&[Triangle::at(10, origin).with_curves([70, 190, 72])]);
    triangle_line(&mut nodes, 10, origin, 0);
    triangle_line(&mut nodes, 10, origin, 2);
    nodes
        .plane(200, origin, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .intersection(190, [100, 200], 194, (195, 196))
        .chart(
            194,
            (0.0, 1.0),
            0.0,
            &[
                seam,
                [1.0, 0.0, 0.0],
                [1.0, -1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 0.0],
                seam,
            ],
        )
        .limit(195, b'L', seam)
        .limit(196, b'L', seam);
    crate::test_support::container::sldprt_with_body(&nodes.stream_body())
}

#[test]
fn an_edge_through_the_seam_of_a_closed_chart_keeps_the_arc_of_its_senses() {
    let decoded = decode_service(closed_chart_source());
    let (range, _) = chart_edge(&decoded);
    // The other arc between the vertices has the range [0.5, 3.5].
    let [low, high] = range.expect("edge range");
    assert!((low - 3.5).abs() <= EPS_VALUE, "{low}");
    assert!((high - 4.5).abs() <= EPS_VALUE, "{high}");
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::GeometryCarrierAssumed.kind()
            && loss
                .message
                .contains("closed chart whose edge runs through its seam")
    }));
}
