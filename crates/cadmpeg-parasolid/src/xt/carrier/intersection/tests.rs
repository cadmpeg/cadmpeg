// SPDX-License-Identifier: Apache-2.0
//! Intersection-carrier tests over locally built fixed-record fixtures.

#![allow(clippy::unwrap_used)]
#![allow(clippy::default_trait_access)]

mod fixtures;

use crate::test_support::with_decode_context;
use crate::xt::record::RecordStarts;
use crate::xt::XtKind;

use crate::test_support::fixed_streams::{
    blend_bound_charted_intersection_curve_stream,
    charted_intersection_curve_topology_partition_stream,
    charted_intersection_with_edge_endpoint_witnesses_stream,
    ext11_charted_intersection_curve_stream, put_f64, put_ref, put_vec3, record,
    two_support_charted_intersection_curve_stream,
};
use cadmpeg_ir::math::Point3;
use fixtures::FixtureLayout;
use std::collections::BTreeMap;

#[test]
fn intersection_construction_recovers_one_missing_term_from_unique_edge_endpoints() {
    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 25, 1);
    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert_eq!(scan.constructions.len(), 1);
    assert_eq!(scan.curves.len(), 1);
    assert_eq!(scan.rejected, super::RejectionCounts::default());
}

#[test]
fn intersection_construction_rejects_missing_term_without_topology_endpoint_match() {
    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 25, 1);
    let chart = stream
        .windows(8)
        .position(|window| window == [0, 40, 0, 0, 0, 2, 0, 20])
        .expect("chart record");
    put_f64(&mut stream, chart + 60, 0.005);

    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert_eq!(scan.constructions.len(), 1);
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_start_term, 1);
}

/// The scan of `stream` under the host reading that keeps the chart endpoint
/// of an absent LIMIT.
fn scan_keeping_chart_ends(stream: &[u8]) -> super::CurveScan {
    let graph = crate::xt::topology::Graph::parse(stream, &FixtureLayout);
    super::scan_with_graph(
        &FixtureLayout,
        stream,
        &graph,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
        super::AbsentLimit::ChartEnd,
    )
    .unwrap()
}

/// Remove the `len`-byte record that starts with `marker`.
fn remove_record(stream: &mut Vec<u8>, marker: &[u8], len: usize) {
    let start = stream
        .windows(marker.len())
        .position(|window| window == marker)
        .expect("record");
    stream.drain(start..start + len);
}

/// `stream` without its two LIMIT records.
fn without_limit_records(mut stream: Vec<u8>) -> Vec<u8> {
    remove_record(&mut stream, &[0, 41, 0, 0, 0, 1, 0, 21], 34);
    remove_record(&mut stream, &[0, 41, 0, 0, 0, 1, 0, 22], 34);
    stream
}

#[test]
fn an_absent_terminator_keeps_the_chart_endpoint_and_is_a_loss() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 27, 99);

    let scan = scan_keeping_chart_ends(&stream);
    let [curve] = &scan.curves[..] else {
        panic!("one intersection curve");
    };
    assert_eq!(curve.samples.len(), 2);
    assert_eq!(curve.samples.endpoints()[1], Point3::new(10.0, 0.0, 0.0));
    assert!(curve.limit_absent);
    assert_eq!(scan.rejected, super::RejectionCounts::default());

    let refused = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert!(refused.curves.is_empty());
    assert_eq!(refused.rejected.missing_end_term, 1);
}

#[test]
fn a_chart_with_no_terminator_records_keeps_both_chart_endpoints() {
    let stream = without_limit_records(charted_intersection_curve_topology_partition_stream());
    let scan = scan_keeping_chart_ends(&stream);
    let [curve] = &scan.curves[..] else {
        panic!("one intersection curve");
    };
    assert_eq!(curve.samples.endpoints()[0], Point3::new(0.0, 0.0, 0.0));
    assert_eq!(
        scan.curves
            .iter()
            .filter(|curve| curve.limit_absent)
            .count(),
        1
    );
}

#[test]
fn resolved_terminators_give_no_terminator_loss() {
    let scan = scan_keeping_chart_ends(&charted_intersection_curve_topology_partition_stream());
    assert_eq!(scan.curves.len(), 1);
    assert!(scan.curves.iter().all(|curve| !curve.limit_absent));
}

#[test]
fn absent_terminators_do_not_select_a_chart_stride() {
    let mut stream = without_limit_records(charted_intersection_curve_topology_partition_stream());
    let chart_marker = [0, 40, 0, 0, 0, 2, 0, 20];
    let chart = stream
        .windows(chart_marker.len())
        .position(|window| window == chart_marker)
        .expect("chart record");
    let mut second = stream[chart..chart + 108].to_vec();
    put_vec3(&mut second, 84, [0.0105, 0.0, 0.0]);
    stream.extend(second);

    let scan = scan_keeping_chart_ends(&stream);
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_chart, 1);
}

#[test]
fn intersection_auxiliaries_reject_duplicate_identities() {
    fn append_record(stream: &mut Vec<u8>, marker: &[u8], len: usize) {
        let start = stream
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("auxiliary record");
        let duplicate = stream[start..start + len].to_vec();
        stream.extend(duplicate);
    }

    let mut chart = charted_intersection_curve_topology_partition_stream();
    append_record(&mut chart, &[0, 40, 0, 0, 0, 2, 0, 20], 108);
    let scan = super::scan(
        &FixtureLayout,
        &chart,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_chart, 1);

    let base_term = charted_intersection_curve_topology_partition_stream();
    let mut term = base_term.clone();
    append_record(&mut term, &[0, 41, 0, 0, 0, 1, 0, 21], 34);
    assert_eq!(
        with_decode_context(|_ctx| super::term_use_records(&term, super::ChartPointLayout::Xyz3))
            .len(),
        3
    );
    let scan = with_decode_context(|_ctx| {
        super::scan(
            &FixtureLayout,
            &term,
            XtKind::Partition,
            super::ChartPointLayout::Xyz3,
        )
    })
    .unwrap();
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_start_term, 1);

    let mut uv = charted_intersection_curve_topology_partition_stream();
    append_record(&mut uv, &[0, 204, 0, 0, 0, 4, 0, 23], 41);
    assert!(super::support_uv_records(&uv).is_empty());
    let [curve] = super::scan(
        &FixtureLayout,
        &uv,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap()
    .curves
    .try_into()
    .unwrap();
    assert_eq!(curve.support_uv, [None, None]);

    let mut blend_bound = blend_bound_charted_intersection_curve_stream();
    append_record(&mut blend_bound, &[0, 59, 0, 14], 24);
    assert!(super::blend_bounds(&blend_bound).is_empty());
}

#[test]
fn intersection_rejection_census_requires_resolved_supports() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 19, 998);
    put_ref(&mut stream, intersection + 21, 999);
    put_ref(&mut stream, intersection + 23, 997);

    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert!(scan.constructions.is_empty());
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected, super::RejectionCounts::default());
}

#[test]
fn intersection_chart_rejects_unresolved_support_relation() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 19, 998);

    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert!(scan.constructions.is_empty());
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.missing_support, 1);
    assert_eq!(scan.rejected.total(), 1);
}

#[test]
fn declared_intersection_read_by_the_graph_at_its_offset_is_one_record() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .unwrap();
    let payload = stream[construction + 2..construction + 31].to_vec();
    let declared_at = stream.len();
    stream.extend_from_slice(crate::xt::layout_profile::TYPE_38_SCHEMA_HEADER);
    stream.extend_from_slice(&payload);
    let [declared] =
        crate::xt::topology::declared_composite_curves(&stream, &FixtureLayout, XtKind::Partition)
            [..]
    else {
        panic!("one declared construction");
    };
    assert_eq!(declared.pos, declared_at);

    let mut framed = vec![declared];
    super::append_declared_composite_curves(
        &stream,
        &FixtureLayout,
        XtKind::Partition,
        &mut framed,
    );
    assert_eq!(framed.len(), 1);

    let elsewhere = crate::xt::topology::CompositeCurve {
        pos: construction,
        ..declared
    };
    let mut framed = vec![elsewhere];
    super::append_declared_composite_curves(
        &stream,
        &FixtureLayout,
        XtKind::Partition,
        &mut framed,
    );
    assert_eq!(
        framed.iter().map(|curve| curve.pos).collect::<Vec<_>>(),
        [construction, declared_at]
    );

    let other = crate::xmt::XmtTarget::from_wire(99);
    let mut header_references = declared.header_references;
    header_references[1] = other;
    let mut references = declared.references;
    references[5] = other;
    for contradictory in [
        crate::xt::topology::CompositeCurve {
            xmt: declared.xmt + 1,
            ..declared
        },
        crate::xt::topology::CompositeCurve {
            header_references,
            ..declared
        },
        crate::xt::topology::CompositeCurve {
            sense: !declared.sense,
            ..declared
        },
        crate::xt::topology::CompositeCurve {
            references,
            ..declared
        },
    ] {
        let mut framed = vec![contradictory];
        super::append_declared_composite_curves(
            &stream,
            &FixtureLayout,
            XtKind::Partition,
            &mut framed,
        );
        assert_eq!(framed.len(), 2);
        assert!(framed.iter().all(|curve| curve.pos == declared_at));
    }
}

#[test]
fn intersection_rejects_duplicate_xmt_states_atomically() {
    let construction = |pos| crate::xt::topology::CompositeCurve {
        xmt: 12,
        header_references: [None; 5],
        sense: true,
        references: [6, 7, 20, 21, 22, 23].map(crate::xmt::XmtTarget::from_wire),
        pos,
        end: pos + 8,
    };
    let scan = with_decode_context(|_ctx| {
        super::scan_with_auxiliaries(
            super::AuxiliaryMaps {
                charts: &BTreeMap::new(),
                terms: &BTreeMap::new(),
                uv: &BTreeMap::new(),
                bridges: &BTreeMap::new(),
            },
            &crate::xt::topology::Graph::default(),
            vec![construction(10), construction(20)],
            super::AbsentLimit::Refused,
        )
    })
    .unwrap();

    assert!(scan.source_constructions.is_empty());
    assert!(scan.constructions.is_empty());
    assert!(scan.curves.is_empty());
    assert_eq!(scan.duplicates.len(), 2);
    assert_eq!(scan.rejected.total(), 0);
}

#[test]
fn intersection_keeps_one_record_framed_twice_at_one_offset() {
    let construction = crate::xt::topology::CompositeCurve {
        xmt: 12,
        header_references: [None; 5],
        sense: true,
        references: [6, 7, 20, 21, 22, 23].map(crate::xmt::XmtTarget::from_wire),
        pos: 10,
        end: 18,
    };
    let scan = with_decode_context(|_ctx| {
        super::scan_with_auxiliaries(
            super::AuxiliaryMaps {
                charts: &BTreeMap::new(),
                terms: &BTreeMap::new(),
                uv: &BTreeMap::new(),
                bridges: &BTreeMap::new(),
            },
            &crate::xt::topology::Graph::default(),
            vec![construction, construction],
            super::AbsentLimit::Refused,
        )
    })
    .unwrap();

    assert_eq!(scan.source_constructions.len(), 1);
    assert!(scan.duplicates.is_empty());
}

#[test]
fn unanchored_delta_payload_does_not_replace_partition_intersection() {
    let base = charted_intersection_curve_topology_partition_stream();
    let scan = super::scan(
        &FixtureLayout,
        &base,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    let [construction] = scan.source_constructions.as_slice() else {
        panic!("one partition construction");
    };
    assert_eq!(construction.xmt, 12);
    assert_eq!(
        construction.pos,
        base.windows(4).position(|w| w == [0, 38, 0, 12]).unwrap()
    );
    assert_eq!(scan.curves.len(), 1);
    assert_eq!(scan.rejected, super::RejectionCounts::default());
}

#[test]
fn uncharted_intersection_requires_exact_topology_bounds() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    for offset in [23, 25, 27] {
        put_ref(&mut stream, intersection + offset, 1);
    }

    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    let [uncharted] = scan.uncharted.as_slice() else {
        panic!("one bounded uncharted intersection");
    };
    assert!(uncharted
        .supports
        .references()
        .iter()
        .all(|support| u32::from(*support) > 1));
    assert_ne!(
        uncharted.supports.references()[0],
        uncharted.supports.references()[1]
    );
    assert!(uncharted.tolerance.get().is_finite() && uncharted.tolerance.get() > 0.0);

    let edge = stream
        .windows(4)
        .position(|window| window == [0, 16, 0, 8])
        .expect("edge record");
    stream[edge + 10..edge + 18].copy_from_slice(&f64::NAN.to_be_bytes());
    assert!(super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3
    )
    .unwrap()
    .uncharted
    .is_empty());
}

#[test]
fn intersection_chart_accepts_encoded_count_without_arbitrary_ceiling() {
    let count = 1025usize;
    let mut chart = record(40, 60 + count * 24);
    chart[2..6]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_ref(&mut chart, 6, 20);
    put_f64(&mut chart, 8, 0.0);
    put_f64(&mut chart, 16, 1.0);
    chart[24..28]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_f64(&mut chart, 28, 0.00001);
    put_f64(&mut chart, 36, 0.001);
    put_f64(&mut chart, 44, -31_415_800_000_000.0);
    put_f64(&mut chart, 52, -31_415_800_000_000.0);
    for index in 0..count {
        put_vec3(
            &mut chart,
            60 + index * 24,
            [
                cadmpeg_core::convert::f64_from_index(index)
                    .expect("fixture integer is exactly representable")
                    * 0.001,
                0.0,
                0.0,
            ],
        );
    }

    let [chart] =
        { super::chart_source_records(&FixtureLayout, &chart, super::ChartPointLayout::Xyz3) }
            .try_into()
            .expect("one wide chart");
    assert_eq!(
        chart.data.count(),
        u32::try_from(count).expect("fixture value fits u32")
    );
    assert_eq!(chart.data.points().len(), count);
}

/// A three-row `xyz3` chart record whose preamble states `chart_count`
/// rows and `chordal_error`.
fn three_row_chart(chart_count: u32, chordal_error: f64) -> Vec<u8> {
    let mut chart = record(40, 60 + 3 * 24);
    chart[2..6].copy_from_slice(&3u32.to_be_bytes());
    put_ref(&mut chart, 6, 20);
    put_f64(&mut chart, 8, 0.0);
    put_f64(&mut chart, 16, 1.0);
    chart[24..28].copy_from_slice(&chart_count.to_be_bytes());
    put_f64(&mut chart, 28, chordal_error);
    put_f64(&mut chart, 36, 0.0);
    put_f64(&mut chart, 44, -31_415_800_000_000.0);
    put_f64(&mut chart, 52, -31_415_800_000_000.0);
    put_vec3(&mut chart, 60, [0.0, 0.0, 0.0]);
    put_vec3(&mut chart, 84, [0.001, 0.0, 0.0]);
    put_vec3(&mut chart, 108, [0.5, 0.25, 0.125]);
    chart
}

#[test]
fn intersection_chart_reads_its_chart_count_rows_of_a_longer_hvec_array() {
    let bytes = three_row_chart(2, 0.000_01);
    let [chart] =
        { super::chart_source_records(&FixtureLayout, &bytes, super::ChartPointLayout::Xyz3) }
            .try_into()
            .expect("one chart");
    assert_eq!(chart.data.points().len(), 2);
    assert_eq!(chart.rows_after_chart, 1);
    assert!(
        super::chart_source_records(
            &FixtureLayout,
            &three_row_chart(4, 0.000_01),
            super::ChartPointLayout::Xyz3
        )
        .is_empty(),
        "a chart_count above the row count states no chart"
    );
}

#[test]
fn intersection_chart_admits_a_zero_chordal_error() {
    let bytes = three_row_chart(3, 0.0);
    let [chart] =
        { super::chart_source_records(&FixtureLayout, &bytes, super::ChartPointLayout::Xyz3) }
            .try_into()
            .expect("one exact chart");
    assert_eq!(
        chart
            .preamble
            .chordal_error()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(0.0)
    );
    assert_eq!(chart.rows_after_chart, 0);
}

#[test]
fn intersection_chart_scan_does_not_admit_nested_counted_candidates() {
    let mut nested = record(40, 108);
    nested[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut nested, 6, 20);
    put_f64(&mut nested, 8, 0.0);
    put_f64(&mut nested, 16, 1.0);
    nested[24..28].copy_from_slice(&2u32.to_be_bytes());
    put_f64(&mut nested, 28, 0.000_01);
    put_f64(&mut nested, 36, 0.001);
    put_f64(&mut nested, 44, -31_415_800_000_000.0);
    put_f64(&mut nested, 52, -31_415_800_000_000.0);
    put_vec3(&mut nested, 60, [0.0, 0.0, 0.0]);
    put_vec3(&mut nested, 84, [0.01, 0.0, 0.0]);

    let count = 5;
    let mut outer = record(40, 60 + count * 24);
    outer[2..6]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_ref(&mut outer, 6, 21);
    put_f64(&mut outer, 8, 0.0);
    put_f64(&mut outer, 16, 1.0);
    outer[24..28]
        .copy_from_slice(&(u32::try_from(count).expect("fixture value fits u32")).to_be_bytes());
    put_f64(&mut outer, 28, 0.000_01);
    put_f64(&mut outer, 36, 0.001);
    put_f64(&mut outer, 44, -31_415_800_000_000.0);
    put_f64(&mut outer, 52, -31_415_800_000_000.0);
    outer[60..60 + nested.len()].copy_from_slice(&nested);

    let records =
        { super::chart_source_records(&FixtureLayout, &outer, super::ChartPointLayout::Xyz3) };
    assert_eq!(records.len(), 1);
    assert_eq!(u32::from(records[0].xmt), 21);
    assert_eq!(records[0].data.points().len(), count);
}

#[test]
fn intersection_support_uv_scan_does_not_admit_nested_counted_candidates() {
    let mut nested = record(204, 25);
    nested[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut nested, 6, 24);
    nested[8] = 2;
    put_f64(&mut nested, 9, 0.0);
    put_f64(&mut nested, 17, 0.0);

    let mut outer = record(204, 41);
    outer[2..6].copy_from_slice(&4u32.to_be_bytes());
    put_ref(&mut outer, 6, 23);
    outer[8] = 2;
    outer[9..9 + nested.len()].copy_from_slice(&nested);

    let records = super::support_uv_records(&outer);
    assert_eq!(records.len(), 1);
    assert_eq!(u32::from(records[0].xmt), 23);
    assert_eq!(records[0].values.values().len(), 4);
}

#[test]
fn intersection_chart_rejects_nonfinite_millimeter_tolerance() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let chart = stream
        .windows(2)
        .position(|window| window == [0, 40])
        .expect("chart record");
    put_f64(&mut stream, chart + 28, f64::MAX);
    assert!(super::curves(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3
    )
    .unwrap()
    .is_empty());
}

#[test]
fn intersection_chart_parser_uses_only_the_explicit_row_layout() {
    let ext11 = ext11_charted_intersection_curve_stream();

    with_decode_context(|_ctx| {
        let [chart] =
            super::chart_source_records(&FixtureLayout, &ext11, super::ChartPointLayout::Xyz3)
                .try_into()
                .expect("one physical xyz3 reading");
        assert_eq!(chart.data.point_layout(), super::ChartPointLayout::Xyz3);
        assert_eq!(
            chart.data.points(),
            [cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0); 2].to_vec()
        );
        assert_eq!(chart.data.native_parameters(), None);
        assert!(chart.data.into_samples(chart.preamble).is_none());
    });
    let [chart] = with_decode_context(|_ctx| {
        super::chart_source_records(&FixtureLayout, &ext11, super::ChartPointLayout::Ext11)
    })
    .try_into()
    .expect("one ext11 chart");
    assert_eq!(chart.data.point_layout(), super::ChartPointLayout::Ext11);
    assert_eq!(chart.data.native_parameters(), Some(vec![2.0, 5.0]));
}

#[test]
fn intersection_chart_accepts_finite_model_coordinates_without_magnitude_bound() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let chart = stream
        .windows(2)
        .position(|window| window == [0, 40])
        .expect("chart record");
    put_vec3(&mut stream, chart + 60, [1_000.0, 0.0, 0.0]);
    put_vec3(&mut stream, chart + 84, [1_000.01, 0.0, 0.0]);
    let [chart] =
        { super::chart_source_records(&FixtureLayout, &stream, super::ChartPointLayout::Xyz3) }
            .try_into()
            .expect("one large-coordinate chart");
    assert_eq!(chart.data.points()[0].x, 1_000_000.0);
    assert_eq!(chart.data.points()[1].x, 1_000_010.0);
}

#[test]
fn intersection_support_order_follows_values_marker_after_first_use_schema() {
    for declared in [false, true] {
        for (marker, duplicate, present, primary) in [
            (2, false, true, 6),
            (3, false, true, 13),
            (4, false, true, 6),
            (3, true, true, 6),
            (3, false, false, 6),
        ] {
            let mut stream = two_support_charted_intersection_curve_stream();
            let uv = stream
                .windows(8)
                .position(|window| window == [0, 204, 0, 0, 0, 8, 0, 23])
                .expect("support UV record");
            if marker != 4 {
                stream[uv + 2..uv + 6].copy_from_slice(&4u32.to_be_bytes());
                stream.drain(uv + 41..uv + 73);
                for (index, value) in [0.0, 0.0, 0.01, 0.0].into_iter().enumerate() {
                    put_f64(&mut stream, uv + 9 + index * 8, value);
                }
            }
            stream[uv + 8] = marker;
            if duplicate {
                let repeated = stream[uv..uv + 41].to_vec();
                stream.extend(repeated);
            }
            let construction = stream
                .windows(4)
                .position(|window| window == [0, 38, 0, 12])
                .expect("construction record");
            if !present {
                put_ref(&mut stream, construction + 29, 1);
            }
            if declared {
                stream.splice(
                    construction..construction + 2,
                    fixtures::TYPE_38_SCHEMA_HEADER.iter().copied(),
                );
            }
            let scan = with_decode_context(|_ctx| {
                super::scan(
                    &FixtureLayout,
                    &stream,
                    XtKind::Partition,
                    super::ChartPointLayout::Xyz3,
                )
            })
            .unwrap();
            let [curve] = scan.curves.as_slice() else {
                panic!("one charted intersection: {declared}, {marker}, {duplicate}, {present}");
            };
            assert_eq!(u32::from(curve.primary_support), primary);
            assert_eq!(
                curve.secondary_support.map(u32::from),
                Some(if primary == 6 { 13 } else { 6 })
            );
            assert_eq!(scan.rejected, super::RejectionCounts::default());
            assert_eq!(curve.support_uv[0].is_some(), present && !duplicate);
            assert_eq!(
                curve.support_uv[1].is_some(),
                present && !duplicate && marker == 4
            );
        }
    }
}

#[test]
fn physical_chart_parser_retains_single_and_coincident_point_lanes() {
    for count in [1_usize, 2] {
        let mut bytes = record(40, 60 + count * 24);
        bytes[2..6].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        put_ref(&mut bytes, 6, 20);
        put_f64(&mut bytes, 8, 0.0);
        put_f64(&mut bytes, 16, 1.0);
        bytes[24..28].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        put_f64(&mut bytes, 28, 0.01);
        put_f64(&mut bytes, 36, 0.0);
        put_f64(&mut bytes, 44, super::MISSING_PARAMETER);
        put_f64(&mut bytes, 52, super::MISSING_PARAMETER);
        for point in 0..count {
            put_vec3(&mut bytes, 60 + point * 24, [1.0, 2.0, 3.0]);
        }
        let records =
            super::chart_source_records(&FixtureLayout, &bytes, super::ChartPointLayout::Xyz3);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].data.count(), u32::try_from(count).unwrap());
        assert_eq!(
            records[0].data.points(),
            [cadmpeg_ir::math::Point3::new(1000.0, 2000.0, 3000.0)].repeat(count)
        );
        assert!(super::chart_records(
            &FixtureLayout,
            &bytes,
            super::ChartPointLayout::Xyz3,
            RecordStarts::Scan
        )
        .is_empty());
    }
}

#[test]
fn physical_support_uv_parser_retains_single_complete_tuples() {
    for marker in [2_u8, 3, 4] {
        let count = if marker == 4 { 4_usize } else { 2 };
        let mut bytes = record(204, 9 + count * 8);
        bytes[2..6].copy_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
        put_ref(&mut bytes, 6, 20);
        bytes[8] = marker;
        let records = super::support_uv_records(&bytes);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].values.count(), u32::try_from(count).unwrap());
        assert_eq!(records[0].values.marker(), marker);
    }
}

#[test]
fn auxiliary_source_parsers_reject_reserved_record_identities() {
    for identity in [0_u16, 1, 2] {
        let mut chart = record(40, 108);
        chart[2..6].copy_from_slice(&2_u32.to_be_bytes());
        put_ref(&mut chart, 6, identity);
        put_f64(&mut chart, 16, 1.0);
        chart[24..28].copy_from_slice(&2_u32.to_be_bytes());
        put_f64(&mut chart, 28, 0.01);
        put_f64(&mut chart, 44, super::MISSING_PARAMETER);
        put_f64(&mut chart, 52, super::MISSING_PARAMETER);
        put_vec3(&mut chart, 84, [1.0, 0.0, 0.0]);
        let mut term = record(41, 58);
        term[2..6].copy_from_slice(&2_u32.to_be_bytes());
        put_ref(&mut term, 6, identity);
        term[8..10].copy_from_slice(b"TF");
        let mut uv = record(204, 41);
        uv[2..6].copy_from_slice(&4_u32.to_be_bytes());
        put_ref(&mut uv, 6, identity);
        uv[8] = 2;
        with_decode_context(|_ctx| {
            assert_eq!(
                super::chart_source_records(&FixtureLayout, &chart, super::ChartPointLayout::Xyz3)
                    .len(),
                usize::from(identity > 1)
            );
            assert_eq!(
                super::term_use_records(&term, super::ChartPointLayout::Xyz3).len(),
                usize::from(identity > 1)
            );
            assert_eq!(
                super::support_uv_records(&uv).len(),
                usize::from(identity > 1)
            );
            assert_eq!(
                super::term_at(
                    &term,
                    2,
                    super::TermUseFraming::DescriptorInline,
                    0,
                    super::ChartPointLayout::Xyz3,
                    true,
                )
                .is_some(),
                identity > 1
            );
            assert_eq!(
                super::uv_at(&uv, 2, super::SupportUvFraming::DescriptorInline, 0).is_some(),
                identity > 1
            );
        });
    }
}

#[test]
fn a_limit_without_term_use_reads_its_point_after_the_limit_type() {
    let mut bytes = vec![0, 41];
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(5u16.to_be_bytes());
    bytes.push(b'L');
    for value in [0.5f64, 0.0, 1.0] {
        bytes.extend(value.to_be_bytes());
    }
    with_decode_context(|_ctx| {
        let (term, end) =
            super::term_use_at(&bytes, 0, super::ChartPointLayout::Xyz3, false).unwrap();
        assert_eq!(term.form, super::TermUseForm::L);
        assert_eq!(end, bytes.len());
        let point = term.data.point().get();
        assert_eq!((point[0], point[1], point[2]), (500.0, 0.0, 1000.0));
        let mut followed = bytes.clone();
        followed.extend([0, 29]);
        let tagged = super::term_use_at(&followed, 0, super::ChartPointLayout::Xyz3, true);
        assert!(tagged.is_none_or(|(term, _)| term.form != super::TermUseForm::L));
    });
}

/// A base-schema LIMIT: `type` and one Hvec row.
fn limit(xmt: u16, point: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0, 41];
    bytes.extend(1u32.to_be_bytes());
    bytes.extend(xmt.to_be_bytes());
    bytes.push(b'L');
    for value in point {
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

#[test]
fn a_record_that_ends_before_its_node_end_is_not_read_at_that_node() {
    let mut bytes = limit(5, [0.5, 0.0, 1.0]);
    bytes.push(0);
    let node = 0..bytes.len();
    let starts = RecordStarts::Nodes {
        records: std::slice::from_ref(&node),
        limit_term_use: false,
    };
    with_decode_context(|_ctx| {
        assert!(
            super::term_use_records_from(&bytes, super::ChartPointLayout::Xyz3, starts).is_empty()
        );
    });
}

#[test]
fn a_first_use_instance_framed_by_the_graph_is_one_construction() {
    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("construction record");
    stream.splice(
        construction..construction + 2,
        fixtures::TYPE_38_SCHEMA_HEADER.iter().copied(),
    );
    let [declared] =
        crate::xt::topology::declared_composite_curves(&stream, &FixtureLayout, XtKind::Partition)
            .try_into()
            .expect("one declared construction");
    let mut framed = vec![declared];
    super::append_declared_composite_curves(
        &stream,
        &FixtureLayout,
        XtKind::Partition,
        &mut framed,
    );
    assert_eq!(
        framed
            .iter()
            .map(|curve| (curve.xmt, curve.pos))
            .collect::<Vec<_>>(),
        vec![(declared.xmt, declared.pos)]
    );

    let mut other_record = vec![crate::xt::topology::CompositeCurve {
        pos: declared.pos + 1,
        ..declared
    }];
    super::append_declared_composite_curves(
        &stream,
        &FixtureLayout,
        XtKind::Partition,
        &mut other_record,
    );
    assert_eq!(other_record.len(), 2);
}

#[test]
fn every_limit_type_reads_its_first_row_as_the_endpoint() {
    for (term_use, discriminator, count, form) in [
        (true, &b"L?"[..], 1u32, super::TermUseForm::LQuestion),
        (true, b"H?", 1, super::TermUseForm::HQuestion),
        (true, b"B?", 1, super::TermUseForm::BQuestion),
        (true, b"TF", 2, super::TermUseForm::Tf),
        (true, b"TS", 2, super::TermUseForm::Ts),
        (false, b"L", 1, super::TermUseForm::L),
        (false, b"H", 1, super::TermUseForm::H),
        (false, b"B", 1, super::TermUseForm::B),
        (false, b"T", 2, super::TermUseForm::T),
    ] {
        let mut bytes = vec![0, 41];
        bytes.extend(count.to_be_bytes());
        bytes.extend(5u16.to_be_bytes());
        bytes.extend(discriminator);
        for row in 0..count {
            for value in [0.5f64, f64::from(row), 1.0] {
                bytes.extend(value.to_be_bytes());
            }
        }
        with_decode_context(|_ctx| {
            let (term, end) =
                super::term_use_at(&bytes, 0, super::ChartPointLayout::Xyz3, term_use).unwrap();
            assert_eq!(term.form, form);
            assert_eq!(end, bytes.len());
            let point = term.data.point().get();
            assert_eq!((point[0], point[1], point[2]), (500.0, 0.0, 1000.0));
            let mut miscounted = bytes.clone();
            miscounted[2..6].copy_from_slice(&(3 - count).to_be_bytes());
            assert!(
                super::term_use_at(&miscounted, 0, super::ChartPointLayout::Xyz3, term_use)
                    .is_none()
            );
        });
    }
}

#[test]
fn intersection_support_resolves_a_bridge_in_the_first_slot() {
    let mut stream = blend_bound_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    put_ref(&mut stream, intersection + 19, 14);
    put_ref(&mut stream, intersection + 21, 6);
    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    let [curve] = scan.curves.as_slice() else {
        panic!("one charted intersection")
    };
    assert_eq!(u32::from(curve.primary_support), 13);
    assert_eq!(curve.secondary_support.map(u32::from), Some(6));
}

#[test]
fn intersection_support_admits_swept_and_spun_surfaces() {
    for (tag, len) in [(67_u8, 53_usize), (68, 165)] {
        let mut stream = two_support_charted_intersection_curve_stream();
        let plane = stream
            .windows(4)
            .position(|window| window == [0, 50, 0, 13])
            .expect("second support plane");
        let mut support = record(tag, len);
        put_ref(&mut support, 2, 13);
        support[18] = b'+';
        stream.splice(plane..plane + 91, support);
        let scan = super::scan(
            &FixtureLayout,
            &stream,
            XtKind::Partition,
            super::ChartPointLayout::Xyz3,
        )
        .unwrap();
        let [curve] = scan.curves.as_slice() else {
            panic!("one charted intersection over node type {tag}")
        };
        assert_eq!(curve.secondary_support.map(u32::from), Some(13));
    }
}

#[test]
fn terminator_singularity_beyond_the_chart_extends_it_by_the_chord() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let end = stream
        .windows(8)
        .position(|window| window == [0, 41, 0, 0, 0, 1, 0, 22])
        .expect("end LIMIT");
    let mut terminator = record(41, 58);
    terminator[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut terminator, 6, 22);
    terminator[8..10].copy_from_slice(b"TF");
    put_vec3(&mut terminator, 10, [0.0105, 0.0, 0.0]);
    put_vec3(&mut terminator, 34, [0.01, 0.0, 0.0]);
    stream.splice(end..end + 34, terminator);
    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    let [curve] = scan.curves.as_slice() else {
        panic!("one charted intersection")
    };
    assert_eq!(curve.terminator_extended, [false, true]);
    let points = curve.samples.points();
    assert_eq!(points.len(), 3);
    assert!(Point3::distance(points[2], Point3::new(10.5, 0.0, 0.0)) <= 1e-12);
    let parameters = curve.samples.parameters();
    assert!((parameters[2] - (parameters[1] + 0.0005)).abs() <= 1e-15);
}

#[test]
fn a_terminator_within_the_chart_allowance_replaces_its_endpoint() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let end = stream
        .windows(8)
        .position(|window| window == [0, 41, 0, 0, 0, 1, 0, 22])
        .expect("end LIMIT");
    let mut terminator = record(41, 58);
    terminator[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut terminator, 6, 22);
    terminator[8..10].copy_from_slice(b"TF");
    put_vec3(&mut terminator, 10, [0.01, 1.0e-9, 0.0]);
    put_vec3(&mut terminator, 34, [0.01, 1.0e-9, 0.0]);
    stream.splice(end..end + 34, terminator);
    let stored = super::scan(
        &FixtureLayout,
        &charted_intersection_curve_topology_partition_stream(),
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    let ([stored], [curve]) = (stored.curves.as_slice(), scan.curves.as_slice()) else {
        panic!("one charted intersection")
    };
    assert_eq!(curve.terminator_extended, [false, false]);
    let points = curve.samples.points();
    assert_eq!(points.len(), stored.samples.points().len());
    let last = points.last().copied().unwrap();
    assert!(Point3::distance(last, Point3::new(10.0, 1.0e-6, 0.0)) <= 1e-15);
    assert_eq!(curve.samples.parameters(), stored.samples.parameters());
}

#[test]
fn terminator_branch_point_off_the_chart_rejects_the_endpoint() {
    let mut stream = charted_intersection_curve_topology_partition_stream();
    let end = stream
        .windows(8)
        .position(|window| window == [0, 41, 0, 0, 0, 1, 0, 22])
        .expect("end LIMIT");
    let mut terminator = record(41, 58);
    terminator[2..6].copy_from_slice(&2u32.to_be_bytes());
    put_ref(&mut terminator, 6, 22);
    terminator[8..10].copy_from_slice(b"TF");
    put_vec3(&mut terminator, 10, [0.0105, 0.0, 0.0]);
    put_vec3(&mut terminator, 34, [0.0102, 0.0, 0.0]);
    stream.splice(end..end + 34, terminator);
    let scan = super::scan(
        &FixtureLayout,
        &stream,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
    )
    .unwrap();
    assert!(scan.curves.is_empty());
    assert_eq!(scan.rejected.endpoint_mismatch, 1);
}

#[test]
fn swept_and_spun_surfaces_are_intersection_supports() {
    let mut nodes = crate::test_support::xt_nodes::XtNodes::new();
    nodes
        .line(70, [0.0; 3], [1.0, 0.0, 0.0])
        .swept_surface(101, 70, [0.0, 0.0, 1.0])
        .spun_surface(102, 70, [0.0; 3], [0.0, 0.0, 1.0]);
    let description = b": TRANSMIT FILE (partition) supports";
    let schema = b"SCH_999_999_13006";
    let mut stream = b"PS".to_vec();
    for field in [&description[..], &schema[..]] {
        stream.extend(u32::try_from(field.len()).unwrap().to_be_bytes());
        stream.extend(field);
    }
    stream.extend(nodes.stream_body());
    let graph = crate::xt::topology::Graph::parse_source(&stream, &FixtureLayout).unwrap();
    assert!(super::is_surface(&graph, 101));
    assert!(super::is_surface(&graph, 102));
    assert!(!super::is_surface(&graph, 70));
}

#[test]
fn blend_bound_in_the_first_support_slot_resolves_to_its_blend_surface() {
    let mut stream = blend_bound_charted_intersection_curve_stream();
    let intersection = stream
        .windows(4)
        .position(|window| window == [0, 38, 0, 12])
        .expect("intersection record");
    let first = cadmpeg_core::decode::View::u16_be_at(&stream, intersection + 19).unwrap();
    put_ref(&mut stream, intersection + 19, 14);
    put_ref(&mut stream, intersection + 21, first);
    put_ref(&mut stream, intersection + 29, 1);

    let graph = crate::xt::topology::Graph::parse(&stream, &FixtureLayout);
    let scan = super::scan_with_graph(
        &FixtureLayout,
        &stream,
        &graph,
        XtKind::Partition,
        super::ChartPointLayout::Xyz3,
        super::AbsentLimit::Refused,
    )
    .unwrap();

    let [curve] = scan.curves.as_slice() else {
        panic!("the intersection has supports through the blend bound");
    };
    assert_eq!(u32::from(curve.primary_support), 13);
    assert_eq!(
        curve.secondary_support.map(u32::from),
        Some(u32::from(first))
    );
}

#[test]
fn a_two_row_limit_without_term_use_reads_the_one_byte_t_form() {
    let mut bytes = vec![0, 41];
    bytes.extend(2u32.to_be_bytes());
    bytes.extend(7u16.to_be_bytes());
    bytes.push(b'T');
    for value in [0.25f64, -0.15, -0.06, 0.2, -0.1, -0.05] {
        bytes.extend(value.to_be_bytes());
    }
    with_decode_context(|_ctx| {
        let (term, end) =
            super::term_use_at(&bytes, 0, super::ChartPointLayout::Xyz3, false).unwrap();
        assert_eq!(term.form, super::TermUseForm::T);
        assert_eq!(end, bytes.len());
        assert_eq!(term.data.point().get(), [250.0, -150.0, -60.0]);
    });
}

#[test]
fn declared_intersection_requires_its_own_complete_schema() {
    // Compact first instance: XMT12, node7, five common references, sense,
    // then six construction references. Z terminates the declaration.
    let mut instance = Vec::new();
    instance.extend_from_slice(&12u16.to_be_bytes());
    instance.extend_from_slice(&7u32.to_be_bytes());
    for reference in [1u16; 5] {
        instance.extend_from_slice(&reference.to_be_bytes());
    }
    instance.push(b'+');
    for reference in [6u16, 7, 20, 21, 22, 23] {
        instance.extend_from_slice(&reference.to_be_bytes());
    }
    let mut source = crate::xt::layout_profile::TYPE_38_SCHEMA_HEADER.to_vec();
    source.extend_from_slice(&instance);
    // A later compact-shaped Z is not a second record.
    source.extend_from_slice(&[0xa5; 100]);
    source.push(b'Z');
    source.extend_from_slice(&instance);
    let curves = with_decode_context(|_ctx| {
        crate::xt::topology::declared_composite_curves(
            &source,
            &crate::xt::layout_profile::ParasolidFixedLayout,
            XtKind::Preview,
        )
    });
    assert_eq!(curves.len(), 1);
    assert_eq!(curves[0].pos, 0);
    assert_eq!(curves[0].xmt, 12);
    assert_eq!(
        curves[0].references.map(crate::xmt::XmtTarget::to_wire),
        [6, 7, 20, 21, 22, 23]
    );
    for at in [
        16,
        crate::xt::layout_profile::TYPE_38_SCHEMA_HEADER.len() - 1,
    ] {
        let mut mutated = source.clone();
        mutated[at] = 0xfe;
        assert!(with_decode_context(|_ctx| {
            crate::xt::topology::declared_composite_curves(
                &mutated,
                &crate::xt::layout_profile::ParasolidFixedLayout,
                XtKind::Preview,
            )
        })
        .is_empty());
    }
    assert!(with_decode_context(|_ctx| {
        crate::xt::topology::declared_composite_curves(
            &crate::test_support::fixed_streams::deltas_intersection_curve_stream(),
            &crate::xt::layout_profile::ParasolidFixedLayout,
            XtKind::Deltas,
        )
    })
    .is_empty());
}

fn profile_graph(stream: &[u8]) -> crate::xt::topology::Graph {
    crate::xt::topology::Graph::parse(stream, &crate::xt::layout_profile::ParasolidFixedLayout)
}

#[test]
fn intersection_record_with_five_references_keeps_its_chart_and_the_next_record() {
    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let modern = profile_graph(&stream).composite_curves();
    let [curve] = modern.as_slice() else {
        panic!("the fixture has one intersection");
    };
    let nodes = profile_graph(&stream).node_count();
    let record = curve.pos;
    let sixth = record + 29;
    stream.drain(sixth..sixth + 2);

    let graph = profile_graph(&stream);
    let older = graph.composite_curves();
    let [older_curve] = older.as_slice() else {
        panic!("the five-reference intersection is still a record");
    };
    assert_eq!(older_curve.xmt, curve.xmt);
    assert_eq!(older_curve.references[..5], curve.references[..5]);
    assert_eq!(older_curve.references[5], None);
    assert_eq!(graph.node_count(), nodes);
}

#[test]
fn a_declared_intersection_keeps_a_sixth_reference_that_reads_as_a_record_tag() {
    use crate::xt::node_kind::NodeKind;

    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let [curve] = profile_graph(&stream).composite_curves()[..] else {
        panic!("the fixture has one intersection");
    };
    let record = curve.pos;
    // The sixth reference spells a REGION tag, and the bytes after the record start no record.
    stream[record + 29..record + 31].copy_from_slice(&[0, NodeKind::Region.code()]);
    stream.splice(record + 31..record + 31, [0, 0x2a]);
    let undeclared = profile_graph(&stream).composite_curves();
    let [undeclared] = undeclared.as_slice() else {
        panic!("the undeclared intersection is still a record");
    };
    assert_eq!(undeclared.references[5], None);

    stream.splice(
        record..record,
        fixtures::TYPE_38_SCHEMA_HEADER.iter().copied(),
    );
    let declared = profile_graph(&stream).composite_curves();
    let [declared] = declared.as_slice() else {
        panic!("the declared intersection is still a record");
    };
    assert_eq!(declared.xmt, curve.xmt);
    assert_eq!(declared.references[..5], curve.references[..5]);
    assert_eq!(
        declared.references[5],
        crate::xmt::XmtTarget::from_wire(u32::from(NodeKind::Region.code()))
    );
}
