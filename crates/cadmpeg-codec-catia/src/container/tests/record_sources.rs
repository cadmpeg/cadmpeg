// SPDX-License-Identifier: Apache-2.0
//! The streams that are scanned for consolidated records.

use super::test_descriptor;
use crate::container::{
    consolidated_record_sources, logical_record_streams, ContainerScan, InnerDir,
};
use crate::test_support::test_container::standard_catpart;

#[test]
fn an_outer_stream_that_holds_the_nested_container_is_not_a_record_source() {
    let mut scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, standard_catpart())
    })
    .expect("scan the container");
    let nested_sources = consolidated_record_sources(&scan);
    let nested_streams = |scan: &ContainerScan<'_>| {
        crate::test_support::with_service_context(|ctx| {
            logical_record_streams(ctx, scan)
                .expect("logical sources")
                .iter()
                .map(|stream| stream.to_vec())
                .collect::<Vec<_>>()
        })
    };
    let streams = nested_streams(&scan);
    let nested = scan.inner.as_ref().expect("nested directory").header_offset;
    let length = u32::try_from(scan.data.len()).expect("fixture value fits u32");
    let before = u32::try_from(nested).expect("fixture value fits u32");
    scan.outer = Some(InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            test_descriptor("Data", before - 1, length - before + 1),
            test_descriptor("Metadata", 0, 4),
        ],
        out_of_file: Vec::new(),
    });

    let sources = consolidated_record_sources(&scan);
    assert_eq!(sources[0].len(), 1);
    assert_eq!(sources[0][0].range(), 0..4);
    assert_eq!(sources[1..], nested_sources);
    let with_outer = nested_streams(&scan);
    assert_eq!(with_outer[0], scan.data[..4]);
    assert_eq!(with_outer[1..], streams);
}

#[test]
fn overlapping_logical_record_streams_are_charged_for_what_exceeds_the_file() {
    let mut scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, standard_catpart())
    })
    .expect("scan the container");
    let length = u32::try_from(scan.data.len()).expect("fixture value fits u32");
    let half = length / 2;
    let mut read = |descriptors, limit| {
        scan.inner = None;
        scan.outer = Some(InnerDir {
            inner: 0,
            header_offset: 0,
            descriptors,
            out_of_file: Vec::new(),
        });
        crate::test_support::with_retained_limit(limit, |ctx| {
            logical_record_streams(ctx, &scan).map(|streams| streams.len())
        })
    };
    let disjoint = || {
        vec![
            test_descriptor("First", 0, half),
            test_descriptor("Second", half, length - half),
        ]
    };
    assert_eq!(read(disjoint(), 0).expect("each byte once"), 2);

    let overlapping = || {
        let mut descriptors = disjoint();
        descriptors.push(test_descriptor("Third", 1, half));
        descriptors
    };
    let limit = u64::from(half);
    assert_eq!(read(overlapping(), limit).expect("exact budget"), 3);
    assert!(matches!(
        read(overlapping(), limit - 1),
        Err(cadmpeg_core::CodecError::ResourceLimit(refused))
            if refused.operation == "catia_logical_stream_bytes"
    ));
}

#[test]
fn a_stream_longer_than_the_file_is_not_a_record_source() {
    let mut scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, standard_catpart())
    })
    .expect("scan the container");
    let half = u32::try_from(scan.data.len() / 2).expect("fixture value fits u32");
    let mut repeated = test_descriptor("Repeated", 1, half);
    repeated.extents = vec![repeated.extents[0].clone(); 3];
    scan.inner = None;
    scan.outer = Some(InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![test_descriptor("First", 0, half), repeated],
        out_of_file: Vec::new(),
    });
    let sources = consolidated_record_sources(&scan);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].len(), 1);
}
