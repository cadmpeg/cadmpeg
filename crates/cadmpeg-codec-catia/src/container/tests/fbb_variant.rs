// SPDX-License-Identifier: Apache-2.0
//! Admission of one FBB variant from several face runs.

use crate::container::fbb_run_ranges;
use crate::families::scan::admitted_fbb_variant;
use crate::variant::Variant;

#[test]
fn a_complete_population_outranks_a_run_without_a_trim_chain() {
    let quad = crate::test_support::test_topology::standard_quad_topology_stream();
    let row = [0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2];
    let face = quad
        .windows(row.len())
        .position(|bytes| bytes == row)
        .expect("FBB face row");
    let mut stream = row.to_vec();
    stream.extend_from_slice(&quad[face..]);
    stream.extend(crate::test_support::test_topology::fbb_only_quad_topology_stream());
    let runs = fbb_run_ranges(&stream).len();
    assert_eq!(runs, 2);
    let (standard_rows, variant) = crate::test_support::with_service_context(|ctx| {
        Ok::<_, cadmpeg_core::CodecError>((
            crate::families::standard::fbb::standard_edge_count(ctx, &stream)?,
            admitted_fbb_variant(ctx, &stream, runs)?,
        ))
    })
    .expect("walk both runs");
    assert!(standard_rows.is_some());
    assert_eq!(variant, Some(Variant::FbbOnly));
}
