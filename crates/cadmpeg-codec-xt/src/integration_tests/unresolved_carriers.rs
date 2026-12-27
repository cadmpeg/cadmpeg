// SPDX-License-Identifier: Apache-2.0
//! Carriers that name a carrier which never resolves.

use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_parasolid::test_support::fixed_record::{put_f64, put_ref, record};
use cadmpeg_parasolid::test_support::fixed_streams::{
    link_partition_face, topology_partition_stream, two_support_charted_intersection_curve_stream,
};

use super::decode;
use crate::test_support::transmit_file;

/// Two `OFFSET_SURF` records that name each other.
fn offset_cycle([first, second]: [u16; 2]) -> Vec<u8> {
    [(first, second), (second, first)]
        .map(|(xmt, support)| {
            let mut offset = record(60, 31);
            put_ref(&mut offset, 2, xmt);
            offset[18] = b'+';
            offset[19] = b'V';
            offset[20] = 1;
            put_ref(&mut offset, 21, support);
            put_f64(&mut offset, 23, 0.002_5);
            offset
        })
        .concat()
}

#[test]
fn offsets_that_name_each_other_are_each_given_up() {
    let given_up = |stream: &[u8]| {
        decode(&transmit_file("binary", "\n", stream))
            .unwrap()
            .ir()
            .native_unknowns("xt")
            .unwrap()
            .len()
    };
    let mut stream = topology_partition_stream();
    let before = given_up(&stream);
    stream.extend(offset_cycle([12, 13]));
    assert_eq!(given_up(&stream), before + 2);
}

#[test]
fn an_intersection_names_the_unknown_surface_of_a_face() {
    let mut stream = two_support_charted_intersection_curve_stream();
    link_partition_face(&mut stream, 15);
    let intersection = cadmpeg_core::bytes::find(&stream, &[0, 38, 0, 12]).unwrap();
    put_ref(&mut stream, intersection + 21, 15);
    stream.extend(offset_cycle([15, 16]));
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let supports: Vec<_> = decoded
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .filter_map(|curve| match curve.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => Some(
                context
                    .sides()
                    .each_ref()
                    .map(|side| side.surface.is_some()),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(supports, [[true; 2]]);
}
