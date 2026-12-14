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
