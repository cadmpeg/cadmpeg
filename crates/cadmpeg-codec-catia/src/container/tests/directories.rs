// SPDX-License-Identifier: Apache-2.0
//! Stream directories and the extents of their descriptors.

use crate::container::{
    outer_body_range, outer_stream_directory_range, parse_directory_region, parse_extents,
    tile_extents, Extent, DIR_MAGIC,
};
use crate::test_support::test_container::{extent_descriptor, outer_directory_catpart};

#[test]
fn extents_in_any_stored_order_tile_the_stream() {
    let roster = |logical_length, extents: &[[u32; 4]]| {
        parse_extents(&extent_descriptor(logical_length, extents), 0, 0, 10)
    };
    let extents = roster(5, &[[1, 3, 2, 0], [7, 2, 0, 0]]).expect("descending roster");
    let starts = extents.iter().map(|extent| extent.phys_off);
    assert_eq!(starts.collect::<Vec<_>>(), [7, 1]);
    assert!(roster(4, &[[1, 3, 2, 0], [7, 2, 0, 0]]).is_none());
    assert!(roster(6, &[[1, 3, 2, 0], [7, 2, 0, 0]]).is_none());
    assert!(roster(5, &[[1, 3, 3, 0], [7, 2, 0, 0]]).is_none());
    assert!(roster(5, &[[1, 3, 1, 0], [7, 2, 0, 0]]).is_none());
    assert!(roster(5, &[[1, 3, 0, 0], [7, 2, 0, 0]]).is_none());
}

/// The second extent passes the logical length, so no later one is read.
#[test]
fn reading_stops_at_the_first_extent_that_passes_the_length() {
    let mut reads = 0;
    let extents = std::iter::repeat_with(|| {
        reads += 1;
        let extent = Extent {
            phys_off: 0,
            phys_len: 8,
            trailing_word: 0,
        };
        (extent, 8, 0)
    })
    .take(1 << 18);
    assert!(tile_extents(extents, 8, 0, 8).is_none());
    assert_eq!(reads, 2);
}

/// Each aligned word is a candidate count that the directory has room for.
#[test]
fn a_directory_of_equal_words_holds_no_descriptor() {
    let mut directory = DIR_MAGIC.to_vec();
    directory.extend(0x2000_u32.to_be_bytes().repeat(1 << 18));
    assert!(parse_directory_region(&directory, 0, 0, directory.len()).is_none());
}

#[test]
fn a_stream_can_follow_the_outer_directory() {
    let mut bytes = outer_directory_catpart();
    let directory = outer_stream_directory_range(&bytes).expect("a directory");
    bytes.extend_from_slice(b"stream");
    assert_eq!(
        outer_stream_directory_range(&bytes),
        Some(directory.clone())
    );
    bytes.truncate(directory.end - 1);
    assert_eq!(outer_stream_directory_range(&bytes), None);
}

#[test]
fn the_outer_body_of_a_file_with_a_trailing_stream_is_scanned() {
    let records = crate::test_support::test_e5::e5_torus_topology_stream();
    let part = crate::test_support::test_container::outer_body_catpart(&records);
    let mut trailing = part.clone();
    trailing.extend_from_slice(b"stream");
    assert_eq!(
        outer_body_range(&trailing).expect("a body").range(),
        outer_body_range(&part).expect("a body").range()
    );
    let stored = |bytes: &[u8]| {
        let scan = crate::test_support::with_service_context(|ctx| {
            crate::container::scan_bytes(ctx, bytes.to_vec())
        })
        .expect("scan the container");
        let records = scan.e5_records.as_ref().expect("a record stream");
        records.bytes(&scan.data).to_vec()
    };
    assert_eq!(stored(&trailing), stored(&part));
}
