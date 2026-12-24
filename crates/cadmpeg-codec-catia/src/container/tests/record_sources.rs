// SPDX-License-Identifier: Apache-2.0
//! The streams that are scanned for consolidated records.

use super::test_descriptor;
use crate::container::{
    consolidated_record_ranges, consolidated_record_sources, logical_record_streams, ContainerScan,
    InnerDir,
};
use crate::test_support::test_container::standard_catpart;

#[test]
fn consolidated_record_sources_follow_physical_stream_extents() {
    let scan = crate::test_support::scan_service(standard_catpart());
    let inner = scan.inner.as_ref().expect("inner stream directory");
    let expected = inner
        .descriptors
        .iter()
        .flat_map(|descriptor| {
            descriptor.extents.iter().map(|extent| {
                let start = inner.inner + cadmpeg_core::decode::index_from_u32(extent.phys_off);
                start..start + cadmpeg_core::decode::index_from_u32(extent.phys_len)
            })
        })
        .collect::<Vec<_>>();
    let expected_sources = inner
        .descriptors
        .iter()
        .map(|descriptor| {
            descriptor
                .extents
                .iter()
                .map(|extent| {
                    let start = inner.inner + cadmpeg_core::decode::index_from_u32(extent.phys_off);
                    start..start + cadmpeg_core::decode::index_from_u32(extent.phys_len)
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(consolidated_record_ranges(&scan), expected);
    assert_eq!(
        consolidated_record_sources(&scan)
            .into_iter()
            .map(|source| source
                .into_iter()
                .map(|extent| extent.range())
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        expected_sources
    );
    assert!(consolidated_record_ranges(&scan)
        .iter()
        .all(|range| !range.contains(&inner.inner)));
}

#[test]
fn an_outer_stream_that_holds_the_nested_container_is_not_a_record_source() {
    let mut scan = crate::test_support::scan_service(standard_catpart());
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
    });

    let sources = consolidated_record_sources(&scan);
    assert_eq!(sources[0].len(), 1);
    assert_eq!(sources[0][0].range(), 0..4);
    assert_eq!(sources[1..], nested_sources);
    let with_outer = nested_streams(&scan);
    assert_eq!(with_outer[0], scan.data[..4]);
    assert_eq!(with_outer[1..], streams);
}
