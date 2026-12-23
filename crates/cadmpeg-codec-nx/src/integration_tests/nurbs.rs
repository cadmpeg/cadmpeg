// SPDX-License-Identifier: Apache-2.0
//! NURBS carrier loss contracts over synthesized NX streams.

#![allow(clippy::unwrap_used)]

use cadmpeg_parasolid::xt::topology::Graph;

use cadmpeg_parasolid::test_support::fixed_streams::bspline_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::{put_f64, put_ref, record};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;

fn dimension_four_rational_curve_stream(weights: [f64; 2]) -> Vec<u8> {
    let mut stream = bspline_partition_stream();
    let descriptor = stream
        .windows(4)
        .position(|window| window == [0, 136, 0, 40])
        .expect("curve descriptor");
    put_ref(&mut stream, descriptor + 10, 4);
    stream[descriptor + 19] = 1;
    let payload = stream
        .windows(4)
        .position(|window| window == [0, 135, 0, 41])
        .expect("curve payload");
    let old_payload_len = 15 + 6 * 8;
    let mut rational_payload = record(135, 15 + 8 * 8);
    put_ref(&mut rational_payload, 2, 41);
    rational_payload[9..13].copy_from_slice(&8u32.to_be_bytes());
    put_ref(&mut rational_payload, 13, 44);
    let [first, second] = weights;
    for (index, value) in [0.0, 0.0, 0.0, first, 0.02 * second, 0.0, 0.0, second]
        .into_iter()
        .enumerate()
    {
        put_f64(&mut rational_payload, 15 + index * 8, value);
    }
    stream.splice(payload..payload + old_payload_len, rational_payload);
    stream
}

/// A scan hit cannot show that its bytes are the record, so the refusal of a
/// scanned carrier is undecoded.
#[test]
fn a_scanned_curve_with_a_negative_weight_is_omitted_with_one_undecoded_loss() {
    let stream = dimension_four_rational_curve_stream([1.0, 2.0]);
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let parsed = cadmpeg_parasolid::xt::carrier::nurbs::parse_with_graph(
        &ParasolidFixedLayout,
        &stream,
        &graph,
    );
    assert_eq!(parsed.curves.len(), 1);
    assert!(parsed.refusals.is_empty());

    let stream = dimension_four_rational_curve_stream([1.0, -2.0]);
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let parsed = cadmpeg_parasolid::xt::carrier::nurbs::parse_with_graph(
        &ParasolidFixedLayout,
        &stream,
        &graph,
    );
    assert!(parsed.curves.is_empty());
    let refusals = parsed.refusals;
    let [refusal] = refusals.as_slice() else {
        panic!("one refusal, got {refusals:?}");
    };
    let (cause, why) = refusal.give_up(0);
    assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Undecoded);
    assert!(why.contains("weight that is zero or negative"), "{why}");
}
