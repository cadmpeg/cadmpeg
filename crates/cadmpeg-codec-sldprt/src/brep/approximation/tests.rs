// SPDX-License-Identifier: Apache-2.0

use super::*;

/// An intersection chart curve with the stored fit tolerance `tolerance`.
fn chart(tolerance: Option<f64>) -> ApproximationEvent {
    ApproximationEvent::Intersection(tolerance)
}

#[test]
fn approximation_losses_aggregate_counts_and_maxima_by_kind() {
    let mut counts = ApproximationCounts::default();
    for tolerance in [0.25, 0.5, 0.125] {
        counts.record(chart(Some(tolerance)));
        counts.surface_curve(tolerance);
        counts.blend(tolerance);
        counts.inverse_boundary(tolerance);
    }
    counts.record(chart(None));
    counts.record(chart(None));
    let notes = counts.take_notes();
    assert_eq!(notes.len(), 5);
    assert!(notes
        .iter()
        .all(|note| note.code == SldprtLossCode::GeometryCarrierApproximated.kind()));
    assert_eq!(notes.iter().map(|note| note.message.as_str()).collect::<Vec<_>>(), [
        "3 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.5 mm.",
        "3 fitted surface-parameter curve(s) use approximate carriers; largest sampled fit tolerance 0.5 mm.",
        "3 fitted blend surface(s) use approximate carriers; largest fit tolerance 0.5 mm.",
        "3 inverse NURBS boundary cache(s) use approximate carriers; largest sampled maximum distance 0.5 mm.",
        "2 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
    ]);
    assert!(counts.take_notes().is_empty());
}

#[test]
fn approximation_losses_keep_stream_counts_separate_and_exact_carriers_add_nothing() {
    let mut first = ApproximationCounts::default();
    assert!(first.take_notes().is_empty());
    first.record(chart(Some(0.125)));
    first.record(chart(Some(0.5)));
    let mut second = ApproximationCounts::default();
    second.record(chart(Some(0.25)));
    assert_eq!(
        first.take_notes()[0].message,
        "2 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.5 mm."
    );
    assert_eq!(
        second.take_notes()[0].message,
        "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.25 mm."
    );
}

#[test]
fn approximation_losses_keep_null_charts_out_of_the_largest_tolerance() {
    let mut counts = ApproximationCounts::default();
    counts.record(chart(Some(0.25)));
    counts.record(chart(None));
    let notes = counts.take_notes();
    assert_eq!(notes.iter().map(|note| note.message.as_str()).collect::<Vec<_>>(), [
        "1 intersection chart curve(s) use approximate carriers; largest fit tolerance 0.25 mm.",
        "1 intersection chart curve(s) use approximate carriers with absent source tolerance; largest fit tolerance unavailable.",
    ]);
}

#[test]
fn approximation_losses_count_no_zero_error_chart() {
    let mut counts = ApproximationCounts::default();
    counts.record(chart(Some(0.0)));
    assert!(counts.take_notes().is_empty());
}

#[test]
fn a_chart_seam_crossing_charges_the_seam_crossing_assumption() {
    let mut counts = ApproximationCounts::default();
    counts.record(ApproximationEvent::ChartSeamCrossing);
    counts.record(ApproximationEvent::ChartSeamCrossing);
    let notes = counts.take_notes();
    let [note] = notes.as_slice() else {
        panic!("one note");
    };
    assert_eq!(
        note.code,
        SldprtLossCode::GeometryChartSeamCrossingAssumed.kind()
    );
    assert!(
        note.message
            .starts_with("2 bounded intersection curve(s) state a parameter"),
        "{}",
        note.message
    );
}

use cadmpeg_ir::math::Point3;

fn test_curve() -> cadmpeg_ir::geometry::CurveGeometry {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, CurveGeometry, SolvedCurveGeometry};
    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial {
                points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            },
            false,
        )
        .unwrap(),
    ))
}

#[test]
fn chart_support_projection_measures_deviation_without_moving_the_surface() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Vector3;
    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.01),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let original = plane.clone();
    let curve = test_curve();
    let measured = support_deviation(&curve, &plane).unwrap();
    assert!(measured.complete);
    assert!((measured.maximum - 0.01).abs() < 1.0e-9);
    assert_eq!(plane, original);
}

#[test]
fn rational_patch_support_projection_measures_normal_offset() {
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let poles = (0..4)
        .map(|u| {
            (0..3)
                .map(|v| Point3::new(f64::from(u) / 3.0, f64::from(v) / 2.0, 0.01))
                .collect()
        })
        .collect();
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsPoleGrid::from_lanes(poles, Some(vec![vec![1.0; 3]; 4])).unwrap(),
            false,
        )
        .unwrap(),
    ));
    let curve = test_curve();
    let measured = support_deviation(&curve, &surface).unwrap();
    assert!(measured.complete);
    assert!((measured.maximum - 0.01).abs() < 1.0e-9);
}
