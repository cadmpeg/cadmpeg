// SPDX-License-Identifier: Apache-2.0
//! Container parser tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use cadmpeg_core::container::ContainerRole;

use super::{
    identify_variant, outer_container_declarations, parse_directory_region,
    reconstruct_logical_stream, scan_bytes, summarize, Census, ContainerScan, Descriptor, Extent,
    InnerDir, PointRunSolid, EDGE_DELIMITER, OUTER_MAGIC,
};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, Confidence};

use crate::test_support::test_container::{
    extent_descriptor, external_reference_segment, finjpl_stream, outer_body_catpart,
    outer_directory_catpart, outer_package_catpart, preview_stream, property_sets_stream,
    sample_jpeg, standard_catpart, summary_preview_segment, summary_property_sets,
};
use crate::test_support::test_e5::append_e5_record;
use crate::test_support::test_product;
use crate::variant::Variant;
use crate::CatiaCodec;

mod directories;
mod fbb_variant;
mod record_sources;

fn summarize_service(scan: &ContainerScan<'_>) -> cadmpeg_ir::ContainerSummary {
    crate::test_support::with_service_context(|ctx| summarize(ctx, scan))
        .expect("summarize the inspection")
}

fn brep_service(data: &[u8], dir: &InnerDir) -> Option<Vec<u8>> {
    crate::test_support::with_service_context(|ctx| {
        super::brep_stream(ctx, data, dir).map(|streams| streams.0)
    })
    .expect("parse the B-rep stream")
}

fn main_data_stream_service(data: &[u8], dir: &InnerDir) -> Option<Vec<u8>> {
    crate::test_support::with_service_context(|ctx| super::main_data_stream(ctx, data, dir))
        .expect("parse the main data stream")
}

#[test]
fn logical_stream_bytes_refuse_retained_limit() {
    let descriptor = test_descriptor("MainDataStream", 1, 3);
    let directory = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![test_descriptor("MainDataStream", 1, 3)],
    };
    let limited = crate::test_support::with_retained_limit(2, |ctx| {
        super::main_data_stream(ctx, b"01234", &directory)
    });
    assert!(
        matches!(limited, Err(cadmpeg_core::CodecError::ResourceLimit(limit))
        if limit.operation == "catia_logical_stream_bytes")
    );
    assert_eq!(reconstruct_logical_stream(b"01234", &descriptor, 0), b"123");
}

fn append_e5_test_record(bytes: &mut Vec<u8>, id: u32) {
    append_e5_test_record_with_payload(bytes, id, &[]);
}

fn append_e5_test_record_with_payload(bytes: &mut Vec<u8>, id: u32, payload: &[u8]) {
    bytes.extend_from_slice(super::E5_MARKER);
    bytes.extend_from_slice(&[0xfe, 0x00]);
    bytes.extend_from_slice(
        &(u16::try_from(payload.len()).expect("fixture value fits u16")).to_le_bytes(),
    );
    bytes.extend_from_slice(&[0x00, 0x00]);
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend_from_slice(payload);
}

fn outer_with_preamble(body: &[u8]) -> Vec<u8> {
    let directory_length = 32usize;
    let directory_offset = 512usize;
    let mut bytes = vec![0u8; directory_length];
    bytes[..super::OUTER_MAGIC.len()].copy_from_slice(super::OUTER_MAGIC);
    bytes[8..12].copy_from_slice(
        &(u32::try_from(directory_offset).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes[12..16].copy_from_slice(
        &(u32::try_from(directory_length).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes.extend_from_slice(body);
    bytes.resize(directory_offset + directory_length, 0);
    bytes
}

fn test_descriptor(name: &str, physical_offset: u32, length: u32) -> Descriptor {
    Descriptor {
        name: name.to_string(),
        desc_offset: 0,
        extents: vec![Extent {
            phys_off: physical_offset,
            phys_len: length,
            trailing_word: 0,
        }],
    }
}

fn fbb_only_tables_with_shared_delimiter() -> Vec<u8> {
    let mut bytes = vec![0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2];
    for (kind, handles) in [(1u8, [1u8, 2]), (2, [2, 3])] {
        bytes.extend_from_slice(&[0x01, kind, 0x01, 0x02, 0x02]);
        bytes.extend_from_slice(&handles);
        bytes.extend_from_slice(super::EDGE_DELIMITER.as_slice());
    }
    bytes.extend_from_slice(&[0x01, 0x06, 0x00]);
    bytes
}

#[test]
fn nested_fbb_spine_precedes_a_coherent_e5_stream() {
    let scan = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, standard_catpart()))
        .expect("scan the container");
    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            scan.inner.as_ref(),
            scan.brep.as_deref(),
            scan.main_data_stream(),
            &scan.census,
            true,
            &PointRunSolid::default()
        ))
        .expect("identify the container variant"),
        Variant::StandardNested
    );
}

#[test]
fn coherent_e5_stream_overrides_zero_entity_markers() {
    let census = Census {
        a9_records: 1,
        ..Census::default()
    };
    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            None,
            None,
            None,
            &census,
            true,
            &PointRunSolid::default()
        ))
        .expect("identify the container variant"),
        Variant::E5Stream
    );
}

#[test]
fn scan_selects_a_coherent_e5_walk_over_a_zero_entity_record() {
    let mut body = vec![0xa9, 0x03, 0x10, 0x00, 0, 0, 0, 0, 0, 0, 0, 0];
    for id in 0..10 {
        append_e5_test_record(&mut body, id);
    }
    let scan = crate::test_support::with_service_context(|ctx| {
        scan_bytes(ctx, outer_with_preamble(&body))
    })
    .expect("scan the container");
    assert_eq!(scan.census.a9_records, 1);
    assert_eq!(scan.variant, Variant::E5Stream);
}

#[test]
fn coherent_e5_stream_overrides_an_inner_body_without_brep_streams() {
    let inner = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: Vec::new(),
    };
    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            Some(&inner),
            None,
            None,
            &Census::default(),
            true,
            &PointRunSolid::default()
        ))
        .expect("identify the container variant"),
        Variant::E5Stream
    );
}

#[test]
fn fbb_only_grammar_wins_when_its_delimiter_is_shared_with_standard() {
    let inner = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: Vec::new(),
    };
    let brep = fbb_only_tables_with_shared_delimiter();
    let census = Census {
        fbb_runs: 1,
        edge_delimiters: 2,
        ..Census::default()
    };

    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            crate::families::standard::fbb::standard_edge_count(ctx, &brep)
        })
        .expect("compute the standard edge count"),
        None
    );
    assert_eq!(
        crate::families::standard::fbb::fbb_only_edge_count(&brep),
        Some(2)
    );
    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            Some(&inner),
            Some(&brep),
            Some(&brep),
            &census,
            false,
            &PointRunSolid::default()
        ))
        .expect("identify the container variant"),
        Variant::FbbOnly
    );
}

#[test]
fn an_unadmitted_fbb_region_leaves_the_object_stream_as_the_topology() {
    let inner = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: Vec::new(),
    };
    let mut brep = vec![0x30, 0x04, 0x04, 0xff, 0, 0, 0, 0];
    brep.extend_from_slice(EDGE_DELIMITER.as_slice());
    let census = Census {
        fbb_runs: 1,
        edge_delimiters: 1,
        ..Census::default()
    };

    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            crate::families::standard::fbb::standard_edge_count(ctx, &brep)
        })
        .expect("compute the standard edge count"),
        None
    );
    assert_eq!(
        crate::families::standard::fbb::fbb_only_edge_count(&brep),
        None
    );
    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            Some(&inner),
            Some(&brep),
            Some(&brep),
            &census,
            false,
            &PointRunSolid::default()
        ))
        .expect("identify the container variant"),
        Variant::FloatPackedInnerNoFbb
    );

    let no_vertex_brep = vec![0x30, 0x04, 0x04, 0xff, 0, 0, 0, 0];
    let no_vertex_census = Census {
        fbb_runs: 1,
        ..Census::default()
    };
    for (coherent_e5, variant) in [
        (false, Variant::FloatPackedInnerNoFbb),
        (true, Variant::E5Stream),
    ] {
        assert_eq!(
            crate::test_support::with_service_context(|ctx| identify_variant(
                ctx,
                Some(&inner),
                Some(&no_vertex_brep),
                Some(&no_vertex_brep),
                &no_vertex_census,
                coherent_e5,
                &PointRunSolid::default()
            ))
            .expect("service resource budget"),
            variant
        );
    }
}

#[test]
fn coherent_e5_stream_precedes_one_compact_table_of_the_second_kind() {
    let inner = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: Vec::new(),
    };
    for (kind, with_e5) in [(1, Variant::StandardNested), (2, Variant::E5Stream)] {
        let mut brep = vec![0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2];
        brep.extend([0x01, kind, 0x01, 0x02, 0x02, 0x01, 0x02]);
        brep.extend(super::EDGE_DELIMITER);
        brep.extend([0x01, 0x06, 0x00]);
        let census = Census {
            fbb_runs: 1,
            edge_delimiters: 1,
            ..Census::default()
        };
        for (coherent_e5, variant) in [(false, Variant::StandardNested), (true, with_e5)] {
            assert_eq!(
                crate::test_support::with_service_context(|ctx| identify_variant(
                    ctx,
                    Some(&inner),
                    Some(&brep),
                    Some(&brep),
                    &census,
                    coherent_e5,
                    &PointRunSolid::default()
                ))
                .expect("identify the container variant"),
                variant,
                "kind {kind}, E5 walk {coherent_e5}"
            );
        }
    }
}

#[test]
fn coherent_e5_stream_precedes_a_partial_fbb_spine() {
    let inner = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: Vec::new(),
    };
    let brep = fbb_only_tables_with_shared_delimiter();
    let census = Census {
        fbb_runs: 1,
        edge_delimiters: 2,
        ..Census::default()
    };

    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            Some(&inner),
            Some(&brep),
            Some(&brep),
            &census,
            true,
            &PointRunSolid::default()
        ))
        .expect("identify the container variant"),
        Variant::E5Stream
    );
}

#[test]
fn multi_population_classifier_admits_standard_form_layout_in_non_largest_run() {
    let mut main = Vec::new();
    // Larger 3-face FBB run without an edge table.
    for _ in 0..3 {
        main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
    }
    main.push(0x00);
    // Smaller 2-face FBB run with trim packets, standard edge tables, and vertices.
    main.extend_from_slice(&crate::test_support::test_container::main_stream());

    let fbb_ranges = super::fbb_run_ranges(&main);
    assert_eq!(fbb_ranges.len(), 2);
    let inner = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: Vec::new(),
    };
    let census = Census {
        fbb_runs: fbb_ranges.len(),
        fbb_face_rows: 5,
        edge_delimiters: 2,
        vertex_markers: 3,
        ..Census::default()
    };
    assert_eq!(
        crate::test_support::with_service_context(|ctx| identify_variant(
            ctx,
            Some(&inner),
            Some(&main),
            Some(&main),
            &census,
            false,
            &PointRunSolid::default()
        ))
        .expect("identify non-largest standard FBB population"),
        Variant::StandardNested
    );
}

#[test]
fn e5_stream_requires_declared_stride_or_coordinate_rows_between_records() {
    let mut body = Vec::new();
    for id in 0..10 {
        append_e5_test_record(&mut body, id);
        body.push(0x7f);
    }
    assert!(super::e5_record_stream(&outer_with_preamble(&body)).is_none());

    let mut body = Vec::new();
    for id in 0..10 {
        append_e5_test_record(&mut body, id);
        if id != 9 {
            body.extend_from_slice(&[0x05, 0x08, 0x01]);
            body.extend_from_slice(&[0; 12]);
        }
    }
    assert!(super::e5_record_stream(&outer_with_preamble(&body)).is_some());
}

#[test]
fn e5_stream_ignores_markers_inside_framed_payloads() {
    let mut false_record = Vec::new();
    append_e5_test_record(&mut false_record, 100);
    let mut body = Vec::new();
    append_e5_test_record_with_payload(&mut body, 0, &false_record);
    for id in 1..9 {
        append_e5_test_record(&mut body, id);
    }
    assert!(super::e5_record_stream(&outer_with_preamble(&body)).is_none());
}

#[test]
fn e5_stream_and_finjpl_inventory_exclude_the_trailing_directory() {
    let directory_length = 192usize;
    let directory_offset = 512usize;
    let mut bytes = vec![0u8; directory_length];
    bytes[..super::OUTER_MAGIC.len()].copy_from_slice(super::OUTER_MAGIC);
    bytes[8..12].copy_from_slice(
        &(u32::try_from(directory_offset).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes[12..16].copy_from_slice(
        &(u32::try_from(directory_length).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes.resize(directory_offset, 0);

    let mut directory = vec![0u8; super::DIR_MAGIC.len()];
    directory[..super::DIR_MAGIC.len()].copy_from_slice(super::DIR_MAGIC);
    directory.extend_from_slice(super::FINJPL_MARKER);
    directory.extend_from_slice(&0x0000_008eu32.to_be_bytes());
    for id in 0..10 {
        append_e5_test_record(&mut directory, id);
    }
    directory.resize(directory_length, 0);
    bytes.extend_from_slice(&directory);

    assert!(super::e5_record_stream(&bytes).is_none());
    assert_eq!(
        super::outer_preamble_range(&bytes).expect("preamble").start,
        directory_length
    );
    let scan = crate::test_support::with_service_context(|ctx| super::scan_bytes(ctx, bytes))
        .expect("scan the container");
    assert!(scan.finjpl_segments.is_empty());
    assert_eq!(scan.census.e5_markers, 0);
}

#[test]
fn all_e5_record_spans_cross_other_framed_records() {
    let mut body = Vec::new();
    append_e5_test_record(&mut body, 1);
    let interstitial = body.len();
    append_e5_record(&mut body, 0xf4, 44, &[0; 9]);
    body[interstitial + 2] = 0x83;
    append_e5_test_record(&mut body, 2);
    assert_eq!(super::all_e5_record_spans(&body).count(), 2);
}

#[test]
fn record_kinds_enter_the_inventory_and_template_kinds_do_not() {
    for class in [0x00_u8, 0x01, 0x09, 0x96, 0xc8, 0xf4] {
        let mut body = Vec::new();
        for (id, kind) in [
            (1, 0x03),
            (2, 0x13),
            (3, 0x43),
            (4, 0x53),
            (5, 0x83),
            (6, 0xc3),
        ] {
            let at = body.len();
            append_e5_record(&mut body, class, id, &[0x80]);
            body[at + 2] = kind;
        }
        append_e5_test_record(&mut body, 7);
        let ids: Vec<_> = super::all_e5_record_spans(&body)
            .map(|span| cadmpeg_core::decode::View::u32_le_at(&body, span.start + 9))
            .collect();
        assert_eq!(ids, [Some(1), Some(2), Some(3), Some(4), Some(7)]);
    }
}

#[test]
fn kind13_plane_after_a_gap_enters_the_record_inventory() {
    let mut body = Vec::new();
    append_e5_test_record(&mut body, 1);
    body.extend_from_slice(&[0x05, 0x08, 0x01]);
    let mut plane = Vec::new();
    append_e5_record(&mut plane, 0xc8, 9, &[0x80]);
    plane[2] = 0x13;
    body.extend_from_slice(&plane);
    append_e5_test_record(&mut body, 2);
    let ids: Vec<_> = super::all_e5_record_spans(&body)
        .map(|span| cadmpeg_core::decode::View::u32_le_at(&body, span.start + 9))
        .collect();
    assert_eq!(ids, [Some(1), Some(9), Some(2)]);
}

#[test]
fn kind13_pcurve_after_a_gap_hides_a_nested_marker() {
    let mut nested = Vec::new();
    append_e5_test_record(&mut nested, 999);
    let mut pcurve = Vec::new();
    append_e5_record(&mut pcurve, 0x96, 9, &nested);
    pcurve[2] = 0x13;
    let mut body = Vec::new();
    append_e5_test_record(&mut body, 1);
    body.extend_from_slice(&[0x05, 0x08, 0x01]);
    body.extend_from_slice(&pcurve);
    append_e5_test_record(&mut body, 2);
    let ids: Vec<_> = super::all_e5_record_spans(&body)
        .map(|span| cadmpeg_core::decode::View::u32_le_at(&body, span.start + 9))
        .collect();
    assert_eq!(ids, [Some(1), Some(9), Some(2)]);
}

#[test]
fn truncated_e5_markers_do_not_hide_a_later_complete_frame() {
    let mut body = Vec::new();
    for _ in 0..32 {
        body.extend_from_slice(&[0xe5, 0x0d, 0x03, 0xfe, 0x00, 0xff, 0xff, 0x00, 0x00]);
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&[0xe5, 0x0d, 0x13, 0xc8, 0x00, 0xff, 0xff, 0x00, 0x00]);
        body.extend_from_slice(&0_u32.to_le_bytes());
    }
    append_e5_test_record(&mut body, 7);
    let ids: Vec<_> = super::all_e5_record_spans(&body)
        .map(|span| cadmpeg_core::decode::View::u32_le_at(&body, span.start + 9))
        .collect();
    assert_eq!(ids, [Some(7)]);
}

#[test]
fn interstitial_e5_payload_markers_do_not_enter_geometry_inventory() {
    let mut body = Vec::new();
    append_e5_test_record(&mut body, 1);
    let mut nested = Vec::new();
    for id in 999..1009 {
        append_e5_test_record(&mut nested, id);
    }
    for flag in [0x83, 0xc3] {
        let mut interstitial = Vec::new();
        append_e5_record(&mut interstitial, 0xf4, 100, &nested);
        interstitial[2] = flag;
        body.extend_from_slice(&interstitial);
    }
    append_e5_test_record(&mut body, 2);
    let ids: Vec<_> = super::all_e5_record_spans(&body)
        .map(|span| cadmpeg_core::decode::View::u32_le_at(&body, span.start + 9))
        .collect();
    assert_eq!(ids, [Some(1), Some(2)]);
    assert_eq!(
        crate::test_support::with_service_context(|_ctx| {
            super::coherent_e5_record_count(&body)
        }),
        1
    );
}

#[test]
fn equal_unpreferred_e5_segment_walks_are_ambiguous() {
    let mut body = Vec::new();
    for segment in 0..2 {
        body.extend_from_slice(super::FINJPL_MARKER);
        body.extend_from_slice(&0x0000_0080u32.to_be_bytes());
        for id in 0..10 {
            append_e5_test_record(&mut body, segment * 10 + id);
        }
    }
    assert!(super::e5_record_stream(&outer_with_preamble(&body)).is_none());
}

#[test]
fn brep_stream_requires_unique_canonical_descriptors() {
    let data = (0..32u8).collect::<Vec<_>>();
    let tied = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            test_descriptor("MainDataStream", 0, 4),
            test_descriptor("MainDataStream", 4, 4),
            test_descriptor("SurfacicReps", 8, 2),
        ],
    };
    assert!(brep_service(&data, &tied).is_none());

    let noncanonical = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            test_descriptor("MainDataStream", 0, 4),
            test_descriptor("SurfacicRepsAlias", 4, 4),
        ],
    };
    assert!(brep_service(&data, &noncanonical).is_none());

    let unique = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            test_descriptor("MainDataStream", 0, 4),
            test_descriptor("MainDataStream", 4, 5),
            test_descriptor("SurfacicReps", 9, 2),
        ],
    };
    assert_eq!(
        brep_service(&data, &unique),
        Some(data[4..9].iter().chain(&data[9..11]).copied().collect())
    );
    assert_eq!(
        main_data_stream_service(&data, &unique),
        Some(data[4..9].to_vec())
    );
}

#[test]
fn extent_parser_retains_the_raw_trailing_word() {
    let directory = extent_descriptor(8, &[[40, 8, 0, 0xa501_0080]]);
    let extents = super::parse_extents(&directory, 0, 0, 64).expect("complete extent");
    assert_eq!(extents[0].trailing_word, 0xa501_0080);
    assert!(super::parse_extents(&directory, 0, usize::MAX, usize::MAX).is_none());
}

#[test]
fn descriptor_name_is_anchored_to_the_descriptor_tail() {
    let mut directory = vec![0u8; 0x80];
    let ds = 0x40;
    let name = b"MainDataStream";
    let name_start = ds - 3 - name.len() * 2;
    for (index, byte) in name.iter().enumerate() {
        directory[name_start + index * 2] = *byte;
    }
    directory[ds - 3..ds].copy_from_slice(&[0, 0, 0]);

    assert_eq!(super::descriptor_name(&directory, ds), "MainDataStream");
}

#[test]
fn descriptor_name_excludes_a_printable_length_cell() {
    for name in ["4bbc295c_1048_62eb7b6f_1825", "MainDataStream"] {
        let mut directory = vec![0u8; 0x80];
        let ds = 0x60;
        let name_start = ds - 3 - name.len() * 2;
        let cell = u16::try_from(name.len() * 2 + 2).unwrap();
        directory[name_start - 2..name_start].copy_from_slice(&cell.to_le_bytes());
        for (index, byte) in name.bytes().enumerate() {
            directory[name_start + index * 2] = byte;
        }
        assert_eq!(super::descriptor_name(&directory, ds), name);
    }
}

#[test]
fn descriptor_name_ignores_unrelated_utf16_runs_and_requires_the_tail() {
    let mut directory = vec![0u8; 0x80];
    for (index, byte) in b"UNRELATED_LONGER_RUN".iter().enumerate() {
        directory[8 + index * 2] = *byte;
    }
    let ds = 0x40;
    let name = b"Data";
    let name_start = ds - 3 - name.len() * 2;
    for (index, byte) in name.iter().enumerate() {
        directory[name_start + index * 2] = *byte;
    }
    directory[ds - 3..ds].copy_from_slice(&[0, 0, 1]);
    assert!(super::descriptor_name(&directory, ds).is_empty());

    directory[ds - 3..ds].copy_from_slice(&[0, 0, 0]);
    assert_eq!(super::descriptor_name(&directory, ds), "Data");
}

#[test]
fn descriptor_name_accepts_the_legacy_fixed_header_form() {
    let mut directory = vec![0u8; 0x80];
    let ds = 0x10;
    let name = b"RootStorage";
    let name_start = ds + 0x10;
    for (index, byte) in name.iter().enumerate() {
        directory[name_start + index * 2] = *byte;
    }
    directory[name_start + name.len() * 2..name_start + name.len() * 2 + 2]
        .copy_from_slice(&[0, 0]);

    assert_eq!(super::descriptor_name(&directory, ds), "RootStorage");
}

#[test]
fn directory_parser_accepts_a_structurally_bounded_extent_roster_above_64() {
    let descriptor_start = 16;
    let extent_count_offset = descriptor_start + 0x50;
    let extent_count = 65usize;
    let directory_end = extent_count_offset + 4 + extent_count * 20;
    let mut directory = vec![0u8; directory_end];
    directory[..super::DIR_MAGIC.len()].copy_from_slice(super::DIR_MAGIC);
    directory[descriptor_start + 0x0c..descriptor_start + 0x10].copy_from_slice(
        &(u32::try_from(extent_count).expect("fixture value fits u32")).to_be_bytes(),
    );
    directory[extent_count_offset..extent_count_offset + 4].copy_from_slice(
        &(u32::try_from(extent_count).expect("fixture value fits u32")).to_be_bytes(),
    );
    for index in 0..extent_count {
        let extent = extent_count_offset + 4 + index * 20;
        directory[extent..extent + 4].copy_from_slice(
            &(u32::try_from(index).expect("fixture value fits u32")).to_be_bytes(),
        );
        directory[extent + 4..extent + 8].copy_from_slice(&1u32.to_be_bytes());
        directory[extent + 8..extent + 12].copy_from_slice(&1u32.to_be_bytes());
        directory[extent + 12..extent + 16].copy_from_slice(
            &(u32::try_from(index).expect("fixture value fits u32")).to_be_bytes(),
        );
    }

    let parsed =
        parse_directory_region(&directory, 0, 0, directory.len()).expect("bounded extent roster");
    let descriptor = parsed
        .descriptors
        .iter()
        .find(|descriptor| descriptor.desc_offset == descriptor_start)
        .expect("descriptor at synthesized header");
    assert_eq!(
        descriptor.logical_length(),
        cadmpeg_core::decode::u64_from_index(extent_count)
    );
    assert_eq!(descriptor.extents.len(), extent_count);
}

#[test]
fn logical_stream_reconstruction_is_atomic_over_its_extent_roster() {
    let descriptor = Descriptor {
        name: "MAIN".to_string(),
        desc_offset: 0,
        extents: vec![
            Extent {
                phys_off: 1,
                phys_len: 2,
                trailing_word: 0,
            },
            Extent {
                phys_off: 7,
                phys_len: 2,
                trailing_word: 0,
            },
        ],
    };
    assert_eq!(
        reconstruct_logical_stream(b"0123456789", &descriptor, 0),
        b"1278"
    );

    let mut outside = descriptor.clone();
    outside.extents[1].phys_off = 9;
    assert!(reconstruct_logical_stream(b"0123456789", &outside, 0).is_empty());
}

#[test]
fn extent_trailing_words_do_not_change_logical_reconstruction() {
    for words in [[0, 0], [1, 2], [0xa501_0080, 7]] {
        let directory = extent_descriptor(3, &[[7, 2, 0, words[0]], [1, 1, 2, words[1]]]);
        let extents = super::parse_extents(&directory, 0, 0, 10).expect("complete extent roster");
        assert_eq!(extents[0].trailing_word, words[0]);
        assert_eq!(extents[1].trailing_word, words[1]);
        let descriptor = Descriptor {
            name: "MainDataStream".to_string(),
            desc_offset: 0,
            extents,
        };
        assert_eq!(
            reconstruct_logical_stream(b"0123456789", &descriptor, 0),
            b"781"
        );
    }
}

#[test]
fn logical_stream_reconstruction_rejects_overflowing_physical_offsets() {
    let descriptor = Descriptor {
        name: "MAIN".to_string(),
        desc_offset: 0,
        extents: vec![Extent {
            phys_off: 1,
            phys_len: 1,
            trailing_word: 0,
        }],
    };
    assert!(reconstruct_logical_stream(&[0], &descriptor, usize::MAX).is_empty());
}

#[test]
fn container_summary_exposes_extent_words_in_logical_order() {
    let scan = ContainerScan {
        data: Vec::new().into(),
        outer_dir_offset: 0,
        outer_dir_length: 0,
        outer: Some(InnerDir {
            inner: 0,
            header_offset: 0,
            descriptors: vec![Descriptor {
                name: "MAIN".to_string(),
                desc_offset: 16,
                extents: vec![
                    Extent {
                        phys_off: 40,
                        phys_len: 4,
                        trailing_word: 0xa501_0080,
                    },
                    Extent {
                        phys_off: 80,
                        phys_len: 8,
                        trailing_word: 0,
                    },
                ],
            }],
        }),
        inner: None,
        brep: None,
        main_data_stream: None,
        e5_records: None,
        preview: None,
        summary: None,
        external_references: Vec::new(),
        document_name: None,
        finjpl_segments: Vec::new(),
        outer_container_declarations: Vec::new(),
        has_outer_container_declarations: false,
        census: Census::default(),
        variant: Variant::Unknown,
        document_kind: crate::V5DocumentKind::UnknownV5,
        edge_blocks: crate::families::consolidated::records::EdgeBlockCache::default(),
        visualization_tables: std::sync::OnceLock::new(),
        point_run: PointRunSolid::default(),
    };
    let summary = summarize_service(&scan);
    assert_eq!(
        summary.entries[0].attributes["extent_words"],
        "0xa5010080,0x00000000"
    );
}

#[test]
fn truncated_uuid_without_metadata_does_not_assign_graph_ownership() {
    let mut data = crate::test_support::test_container::framed_container_declaration(
        [0x01, 0x00, 0x03, 0x00],
        2,
        "CATPrtCont",
        "CATProdCont",
        [0x4bbc_295c, 0x0000_1048, 0x62eb_7b6f, 0x0000_1825],
    );
    let data_len = u32::try_from(data.len()).expect("bounded declaration");
    let outer = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            Descriptor {
                name: "Data".to_string(),
                desc_offset: 10,
                extents: vec![Extent {
                    phys_off: 0,
                    phys_len: data_len,
                    trailing_word: 0,
                }],
            },
            Descriptor {
                name: "1048_62eb7b6f_1825".to_string(),
                desc_offset: 20,
                extents: vec![Extent {
                    phys_off: data_len,
                    phys_len: 1,
                    trailing_word: 0,
                }],
            },
        ],
    };
    data.push(0);

    // Preserve the original truncated UUID and absent metadata table as a negative.
    let inventory = super::outer_container_inventory(&data, &outer);
    assert!(inventory.has_declarations);
    assert!(inventory.resolved.is_empty());
    let mut prefixed_outer = outer.clone();
    prefixed_outer.descriptors[1].name = "_1048_62eb7b6f_1825".to_owned();
    assert!(outer_container_declarations(&data, &prefixed_outer).is_empty());

    let incomplete = super::parse_outer_container_declarations(
        &data[..usize::try_from(data_len).expect("bounded declaration") - 1],
        |_| Some("content".to_owned()),
    );
    assert!(!incomplete.has_declarations);
    let duplicated = data[..usize::try_from(data_len).expect("bounded declaration")].repeat(2);
    let duplicated =
        super::parse_outer_container_declarations(&duplicated, |_| Some("content".to_owned()));
    assert!(duplicated.has_declarations);
    assert!(duplicated.resolved.is_empty());
}

#[test]
fn outer_data_declaration_uses_the_terminal_marker_after_long_class_names() {
    let long_class = "C".repeat(193);
    let mut data = crate::test_support::test_container::framed_container_declaration(
        [0x01, 0x00, 0x03, 0x00],
        2,
        &long_class,
        "CATProdCont",
        [0x4bbc_295c, 0x0000_1048, 0x62eb_7b6f, 0x0000_1825],
    );
    let data_len = u32::try_from(data.len()).expect("bounded declaration");
    let outer = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            Descriptor {
                name: "Data".to_string(),
                desc_offset: 10,
                extents: vec![Extent {
                    phys_off: 0,
                    phys_len: data_len,
                    trailing_word: 0,
                }],
            },
            Descriptor {
                name: "1048_62eb7b6f_1825".to_string(),
                desc_offset: 20,
                extents: vec![Extent {
                    phys_off: data_len,
                    phys_len: 1,
                    trailing_word: 0,
                }],
            },
        ],
    };
    data.push(0);

    assert!(outer_container_declarations(&data, &outer).is_empty());
    let declarations = super::parse_outer_container_declarations(&data, |name| {
        assert_eq!(name, "4bbc295c_1048_62eb7b6f_1825");
        Some("resolved-content".to_owned())
    })
    .resolved;

    assert_eq!(declarations.len(), 1);
    assert_eq!(declarations[0].class_name, long_class);
    assert_eq!(declarations[0].base_class, "CATProdCont");
}

#[test]
fn detect_high_on_outer_magic() {
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CatiaCodec, OUTER_MAGIC),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CatiaCodec, &standard_catpart()),
        Confidence::High
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CatiaCodec, b"PK\x03\x04 not catia"),
        Confidence::No
    );
}

#[test]
fn outer_catpreview_extracts_exact_jpeg_and_ignores_finjpl_or_invalid_streams() {
    let jpeg = sample_jpeg();
    let preview = preview_stream(&jpeg);
    let file = outer_package_catpart(&[("CATPreview", &preview)]);
    let scan = crate::test_support::scan_service(file.as_slice());
    let preview_image = scan.preview.as_ref().expect("preview image");
    assert_eq!(preview_image.width, 640);
    assert_eq!(preview_image.height, 288);
    assert_eq!(preview_image.components, 1);
    assert_eq!(preview_image.data, jpeg);
    assert_eq!(preview_image.file_offset, Some(20));
    let summary = summarize_service(&scan);
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.role == ContainerRole::Preview && entry.name == "CATPreview#0"));

    // Fragmented two-extent CATPreview with a gap between extents.
    let split = preview.len() / 2;
    let first = &preview[..split];
    let second = &preview[split..];
    let mut body = first.to_vec();
    body.extend_from_slice(&[0xfe, 0xfe, 0xfe]);
    let second_off = 16 + body.len();
    body.extend_from_slice(second);
    let mut dir = super::DIR_MAGIC.to_vec();
    let name = "CATPreview";
    dir.extend_from_slice(&u16::try_from(name.len() * 2 + 2).unwrap().to_le_bytes());
    for unit in name.encode_utf16() {
        dir.extend_from_slice(&unit.to_le_bytes());
    }
    dir.extend_from_slice(&[0, 0, 0]);
    let mut frame = vec![0u8; 0x50];
    frame[0x0c..0x10].copy_from_slice(&u32::try_from(preview.len()).unwrap().to_be_bytes());
    frame.extend_from_slice(&2u32.to_be_bytes());
    for (phys, len, log) in [
        (16u32, u32::try_from(first.len()).unwrap(), 0u32),
        (
            u32::try_from(second_off).unwrap(),
            u32::try_from(second.len()).unwrap(),
            u32::try_from(first.len()).unwrap(),
        ),
    ] {
        for word in [phys, len, len, log, 0] {
            frame.extend_from_slice(&word.to_be_bytes());
        }
    }
    dir.extend(frame);
    dir.extend_from_slice(b"CB__END");
    let frag_file = crate::test_support::test_container::outer_catpart(&body, &dir);
    let frag_scan = crate::test_support::scan_service(frag_file.as_slice());
    let frag_preview = frag_scan.preview.as_ref().expect("fragmented preview");
    assert_eq!(frag_preview.file_offset, None);
    assert_eq!(frag_preview.data, jpeg);

    // Trailing bytes after EOI are ignored.
    let mut with_tail = preview.clone();
    with_tail.extend_from_slice(&[0xd9, 0xd9]);
    let tail_scan =
        crate::test_support::scan_service(outer_package_catpart(&[("CATPreview", &with_tail)]));
    let tail_preview = tail_scan.preview.as_ref().expect("preview with tail");
    assert_eq!(tail_preview.data, jpeg);

    // Empty 4-byte zero stream, truncated JPEG, zero height, and bad component count
    // emit no preview and charge no preview loss.
    let mut truncated = preview.clone();
    truncated.truncate(preview.len() - 1);
    let sof = preview
        .windows(2)
        .position(|bytes| bytes == [0xff, 0xc0])
        .expect("SOF marker");
    let mut zero_height = preview.clone();
    zero_height[sof + 5..sof + 7].copy_from_slice(&0u16.to_be_bytes());
    let mut bad_components = preview;
    bad_components[sof + 9] = 2;
    for invalid in [
        [0u8; 4].as_slice(),
        &truncated,
        &zero_height,
        &bad_components,
    ] {
        let decoded =
            crate::test_support::decode_catpart(outer_package_catpart(&[("CATPreview", invalid)]));
        assert!(decoded.ir().model.assets.is_empty());
        assert!(crate::test_support::load_native(&decoded)
            .preview_images
            .is_empty());
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code().contains("preview")));
    }

    // Legacy FINJPL 0x01010003 segment without outer streams is ignored.
    let finjpl_only = outer_body_catpart(&summary_preview_segment());
    let finjpl_scan = crate::test_support::scan_service(finjpl_only);
    assert!(finjpl_scan.preview.is_none());
    assert!(finjpl_scan.summary.is_none());
}

#[test]
fn outer_catpropertysets_prefers_summary_over_larger_container_set_and_rejects_conflict() {
    let summary_bytes = summary_property_sets(true);
    let large_payload = vec![0xaa; summary_bytes.len() + 64];
    let mut list = Vec::new();
    list.extend_from_slice(&1u32.to_le_bytes());
    list.extend_from_slice(&13u32.to_le_bytes());
    list.extend_from_slice(&u32::try_from(large_payload.len()).unwrap().to_le_bytes());
    list.extend_from_slice(&large_payload);
    let container_bytes = property_sets_stream(
        false,
        &[("CATProjectFlags", &[("ProjectFlags", 12, &list)])],
    );
    assert!(container_bytes.len() > summary_bytes.len());

    let mixed = outer_package_catpart(&[
        ("CATPropertySets", &container_bytes),
        ("CATPropertySets", &summary_bytes),
    ]);
    let scan = crate::test_support::scan_service(mixed);
    let summary = scan
        .summary
        .expect("document summary wins over larger container set");
    assert_eq!(
        summary
            .last_save_version
            .as_ref()
            .map(super::property_sets::SaveVersion::summary)
            .as_deref(),
        Some("V5R27 SP2 HF0")
    );

    let duplicate = outer_package_catpart(&[
        ("CATPropertySets", &summary_bytes),
        ("CATPropertySets", &summary_bytes),
    ]);
    assert!(crate::test_support::scan_service(duplicate)
        .summary
        .is_some());

    let other_bytes = summary_property_sets(false);
    let conflicting = outer_package_catpart(&[
        ("CATPropertySets", &summary_bytes),
        ("CATPropertySets", &other_bytes),
    ]);
    assert!(crate::test_support::scan_service(conflicting)
        .summary
        .is_none());
}

#[test]
fn product_package_emits_preview_asset_and_save_attributes() {
    let data_payload = b"CATProdCont\0ASMPRODUCT\0instance-tree";
    let jpeg = sample_jpeg();
    let preview = preview_stream(&jpeg);
    let props = summary_property_sets(true);
    let file = outer_package_catpart(&[
        ("Data", data_payload),
        ("CATPreview", &preview),
        ("CATPropertySets", &props),
    ]);
    let decoded = crate::test_support::decode_catpart(file);
    let [asset] = decoded.ir().model.assets.as_slice() else {
        panic!("product preview asset");
    };
    let cadmpeg_ir::assets::AssetContent::Embedded { data } = &asset.content else {
        panic!("embedded asset");
    };
    assert_eq!(data.as_bytes(), jpeg.as_slice());
    let attrs = &decoded.ir().source.as_ref().expect("source").attributes;
    assert_eq!(attrs["last_save_version"], "V5R27 SP2 HF0");
    assert_eq!(attrs["last_saved_unix_seconds"], "1500000000");
    assert_eq!(
        crate::test_support::load_native(&decoded)
            .preview_images
            .len(),
        1
    );
}

#[test]
fn scan_parses_directory_and_identifies_standard() {
    let f = standard_catpart();
    let scan = crate::test_support::scan_service(f);
    assert_eq!(scan.variant, Variant::StandardNested);
    let dir = scan.inner.expect("inner directory");
    assert!(dir.descriptors.iter().any(|d| d.name == "MainDataStream"));
    assert!(dir.descriptors.iter().any(|d| d.name == "SurfacicReps"));
    let brep = scan.brep.expect("reconstructed brep stream");
    // The BREP stream is MainDataStream followed by SurfacicReps.
    assert!(brep.windows(3).any(|w| w == [0x05, 0x08, 0x01]));
    assert!(brep.windows(3).any(|w| w == [0x00, 0x33, 0x33]));
    assert_eq!(scan.census.fbb_runs, 1);
    assert_eq!(scan.census.fbb_face_rows, 2);
    assert!(scan.census.edge_delimiters >= 1);
    assert_eq!(scan.census.vertex_markers, 3);
}

#[test]
fn scan_parses_outer_directory_with_absolute_extents() {
    let bytes = outer_directory_catpart();
    let directory_offset =
        usize::try_from(u32::from_be_bytes(bytes[8..12].try_into().unwrap())).unwrap();
    assert_eq!(
        crate::container::outer_stream_directory_range(&bytes),
        Some(directory_offset..bytes.len())
    );
    let scan = crate::test_support::scan_service(bytes.clone());
    let outer = scan.outer.as_ref().expect("outer directory");
    assert_eq!(outer.inner, 0);
    assert_eq!(outer.descriptors.len(), 1);
    let descriptor = &outer.descriptors[0];
    assert_eq!(descriptor.name, "RootStorage");
    assert_eq!(
        reconstruct_logical_stream(&bytes, descriptor, outer.inner),
        b"outer logical stream"
    );

    let summary = summarize_service(&scan);
    let entry = summary
        .entries
        .iter()
        .find(|entry| entry.name == "RootStorage")
        .expect("outer stream summary");
    assert_eq!(entry.attributes["directory"], "outer");
}

#[test]
fn inspect_enumerates_streams_and_names_variant() {
    let f = standard_catpart();
    let mut cur = Cursor::new(f);
    let summary = CatiaCodec
        .inspect(&mut cur, &cadmpeg_core::decode::InspectOptions::default())
        .unwrap();
    assert_eq!(summary.format(), "catia");
    assert_eq!(summary.container_kind, "v5-cfv2");
    assert!(summary.entries.iter().any(|e| e.name == "MainDataStream"));
    assert!(summary.entries.iter().any(|e| e.name == "SurfacicReps"));
    assert!(summary.notes.iter().any(|n| n.contains("standard nested")));
}

#[test]
fn finjpl_parser_splits_segments_and_classifies_type_words() {
    use crate::container::FinjplKind;

    let bytes = finjpl_stream();
    let segments = super::finjpl_segments(&crate::container::BodyExtent::whole(&bytes));
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].kind(), FinjplKind::Storage);
    assert_eq!(segments[0].type_word, 0x0000_008e);
    assert_eq!(segments[0].range, 2..17);
    assert_eq!(segments[1].kind(), FinjplKind::ProjectFlags);
}

#[test]
fn e5_stream_selection_prefers_coherent_storage_segment_over_stray_preamble_marker() {
    let mut bytes = vec![0u8; 32];
    bytes[..8].copy_from_slice(OUTER_MAGIC);
    bytes[8..12].copy_from_slice(&512u32.to_be_bytes());
    bytes[12..16].copy_from_slice(&32u32.to_be_bytes());
    append_e5_record(&mut bytes, 0xfe, 1, &[]);
    bytes.extend_from_slice(b"FINJPL  ");
    bytes.extend_from_slice(&0x0000_0080u32.to_be_bytes());
    for id in 10..21 {
        append_e5_record(&mut bytes, 0xfe, id, &[]);
    }
    bytes.extend_from_slice(b"FINJPL  ");
    bytes.extend_from_slice(&0x0000_008eu32.to_be_bytes());
    let expected_start = bytes.len() - 12;
    for id in 30..41 {
        append_e5_record(&mut bytes, 0xfe, id, &[]);
    }
    bytes.resize(544, 0);

    let range = crate::container::e5_record_stream(&bytes).expect("coherent E5 stream");
    assert_eq!(range.start, expected_start);
    assert_eq!(&bytes[range.start..range.start + 8], b"FINJPL  ");
}

#[test]
fn flagged_fbb_marker_is_structural() {
    assert!(crate::container::is_fbb_row(&[
        0xb0, 0x04, 0x04, 0xff, 0x99, 0x1f, 0x1a, 0xd1,
    ]));
    assert!(!crate::container::is_fbb_row(&[
        0x20, 0x04, 0x04, 0xff, 0xff, 0xc4, 0xb2, 0xaa,
    ]));
}

#[test]
fn fbb_census_separates_groups_from_face_rows() {
    let row = [0x30, 0x04, 0x04, 0xff, 0, 1, 2, 3];
    let mut body = row.to_vec();
    body.extend_from_slice(&row);
    body.extend_from_slice(&[0xaa; 8]);
    body.extend_from_slice(&row);

    let ranges = crate::container::fbb_run_ranges(&body);
    assert_eq!(ranges, vec![0..16, 24..32]);
    let scan = crate::test_support::scan_service(standard_catpart());
    assert_eq!(scan.census.fbb_runs, 1);
    assert_eq!(scan.census.fbb_face_rows, 2);
}

#[test]
fn brep_surface_extents_append_directly_to_the_retained_destination() {
    let data = [1_u8, 2, 3, 4, 5, 6];
    let directory = InnerDir {
        inner: 0,
        header_offset: 0,
        descriptors: vec![
            test_descriptor("MainDataStream", 0, 4),
            test_descriptor("SurfacicReps", 4, 2),
        ],
    };
    crate::test_support::with_retained_limit(8, |ctx| {
        assert_eq!(
            super::brep_stream(ctx, &data, &directory)
                .expect("eight retained vector capacity bytes")
                .0,
            Some(data.to_vec())
        );
    });
}

#[test]
fn container_scan_rejects_wrong_magic_and_truncated_header() {
    for bytes in [&[][..], &b"garbage!"[..]] {
        let result = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, bytes));
        assert!(matches!(
            result,
            Err(cadmpeg_core::CodecError::WrongFormat(_))
        ));
    }
    for length in 8..16 {
        let mut bytes = super::OUTER_MAGIC.to_vec();
        bytes.resize(length, 0);
        let result = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, bytes));
        assert!(matches!(
            result,
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
}

#[test]
fn main_stream_is_the_shared_brep_prefix() {
    let scan = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, standard_catpart()))
        .expect("synthetic container admission");
    let main = scan.main_data_stream().expect("main stream");
    let brep = scan.brep.as_deref().expect("BREP stream");
    assert_eq!(main.as_ptr(), brep.as_ptr());
    assert!(main.len() < brep.len());
}

#[test]
fn contiguous_logical_streams_borrow_the_source_image() {
    let scan =
        crate::test_support::with_service_context(|ctx| scan_bytes(ctx, outer_directory_catpart()))
            .expect("synthetic outer directory admission");
    let streams =
        crate::test_support::with_service_context(|ctx| super::logical_record_streams(ctx, &scan))
            .expect("split the logical record streams");
    assert_eq!(streams.len(), 1);
    assert!(matches!(streams[0], std::borrow::Cow::Borrowed(_)));
}

#[test]
fn adjacent_descriptor_extents_borrow_one_root_window() {
    let mut scan =
        crate::test_support::with_service_context(|ctx| scan_bytes(ctx, outer_directory_catpart()))
            .expect("synthetic directory admission");
    let descriptor = &mut scan.outer.as_mut().expect("outer directory").descriptors[0];
    let extent = descriptor.extents[0].clone();
    let half = extent.phys_len / 2;
    assert!(half > 0);
    descriptor.extents = vec![
        Extent {
            phys_len: half,
            ..extent.clone()
        },
        Extent {
            phys_off: extent.phys_off + half,
            phys_len: extent.phys_len - half,
            ..extent
        },
    ];
    let streams =
        crate::test_support::with_service_context(|ctx| super::logical_record_streams(ctx, &scan))
            .expect("split the logical record streams");
    assert_eq!(streams.len(), 1);
    assert!(matches!(streams[0], std::borrow::Cow::Borrowed(_)));
}

#[test]
fn descriptor_adjacency_stops_at_the_first_gap() {
    let mut scan =
        crate::test_support::with_service_context(|ctx| scan_bytes(ctx, outer_directory_catpart()))
            .expect("synthetic directory admission");
    let directory = scan.outer.as_mut().expect("outer directory");
    let descriptor = &mut directory.descriptors[0];
    let extent = descriptor.extents[0].clone();
    descriptor.extents = vec![extent; 4_096];
    assert!(
        super::contiguous_descriptor_range(descriptor, directory.inner, scan.data.len()).is_none()
    );
}

#[test]
fn canonical_record_streams_reuse_the_brep_storage() {
    let scan = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, standard_catpart()))
        .expect("synthetic directory admission");
    let streams =
        crate::test_support::with_service_context(|ctx| super::logical_record_streams(ctx, &scan))
            .expect("logical sources");
    let main = scan.main_data_stream().expect("canonical main source");
    let brep = scan.brep.as_deref().expect("BREP storage");
    assert!(streams
        .iter()
        .any(|stream| stream.as_ptr() == main.as_ptr() && stream.len() == main.len()));
    assert!(streams
        .iter()
        .any(|stream| stream.as_ptr() == brep[main.len()..].as_ptr()
            && stream.len() == brep.len() - main.len()));
}

#[test]
fn fbb_run_ranges_cover_one_complete_run() {
    let bytes = [0x30, 0x04, 0x04, 0xff, 0, 0, 0, 0];
    let ranges = super::fbb_run_ranges(&bytes);
    assert_eq!(ranges, vec![0..8]);
}

#[test]
fn standard_catpart_scan_reports_notes() {
    let scan = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, standard_catpart()))
        .expect("scan the container");
    let notes = super::notes(&scan);
    assert!(!notes.is_empty());
}

#[test]
fn outer_directory_catpart_yields_one_record_source() {
    let bytes = outer_directory_catpart();
    let scan = crate::test_support::with_service_context(|ctx| scan_bytes(ctx, bytes))
        .expect("scan the container");
    assert_eq!(super::consolidated_record_sources(&scan).len(), 1);
}

#[test]
fn e5_template_marker_away_from_a_record_end_skips_no_bytes() {
    for family in [0x83, 0xc3] {
        let mut inner = Vec::new();
        crate::test_support::test_e5::append_e5_record(
            &mut inner,
            0xff,
            7,
            &[0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f, 0x21],
        );
        let mut stray = Vec::new();
        crate::test_support::test_e5::append_e5_record(&mut stray, 0xc0, 8, &inner);
        stray[2] = family;
        let mut bytes = vec![0x14, 0x27, 0x42];
        let inner_start = bytes.len() + stray.len() - inner.len();
        bytes.extend(stray);
        let inner_end = bytes.len();
        crate::test_support::test_e5::append_e5_record(
            &mut bytes,
            0xff,
            9,
            &[0x85, 0x8d, 0x8a, 0x90, 0x8e, 0x8f, 0x22],
        );
        assert_eq!(
            super::all_e5_record_spans(&bytes).collect::<Vec<_>>(),
            [inner_start..inner_end, inner_end..bytes.len()]
        );
    }
}

#[test]
fn absent_outer_declarations_do_not_create_modeling_scope() {
    let inventory = super::parse_outer_container_declarations(&[0; 80], |_| None);
    assert!(!inventory.has_declarations);
    assert!(inventory.resolved.is_empty());
    let mut class_strings = vec![0; 80];
    class_strings.extend_from_slice(b"CATPrtCont\0CATFeatCont\0");
    let inventory = super::parse_outer_container_declarations(&class_strings, |_| None);
    assert!(!inventory.has_declarations);
    assert!(inventory.resolved.is_empty());
}

fn synthetic_outer_descriptor(name: &str, phys_off: u32, phys_len: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x54];
    b[0x0c..0x10].copy_from_slice(&phys_len.to_be_bytes());
    let mut pos = 0x10;
    for byte in name.bytes() {
        b[pos] = byte;
        b[pos + 1] = 0x00;
        pos += 2;
    }
    b[0x50..0x54].copy_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&phys_off.to_be_bytes());
    b.extend_from_slice(&phys_len.to_be_bytes());
    b.extend_from_slice(&phys_len.to_be_bytes());
    b.extend_from_slice(&0u32.to_be_bytes());
    b.extend_from_slice(&0u32.to_be_bytes());
    b
}

fn synthetic_outer_v5(streams: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut offsets = Vec::new();
    for (name, payload) in streams {
        let off = u32::try_from(16 + body.len()).expect("fixture fits u32");
        let len = u32::try_from(payload.len()).expect("fixture fits u32");
        body.extend_from_slice(payload);
        offsets.push((*name, off, len));
    }
    let mut dir = Vec::new();
    dir.extend_from_slice(super::DIR_MAGIC);
    for (name, off, len) in offsets {
        dir.extend_from_slice(&synthetic_outer_descriptor(name, off, len));
    }
    dir.extend_from_slice(b"CB__END");
    let dir_off = u32::try_from(16 + body.len()).expect("fixture fits u32");
    let dir_len = u32::try_from(dir.len()).expect("fixture fits u32");

    let mut file = Vec::new();
    file.extend_from_slice(OUTER_MAGIC);
    file.extend_from_slice(&dir_off.to_be_bytes());
    file.extend_from_slice(&dir_len.to_be_bytes());
    file.extend_from_slice(&body);
    file.extend_from_slice(&dir);
    file
}

fn framed_declaration_payload(entries: &[(&str, &str, [u32; 4])]) -> Vec<u8> {
    let mut data = Vec::new();
    for (ordinal, (class_name, base_class, uuid)) in entries.iter().enumerate() {
        data.extend(
            crate::test_support::test_container::framed_container_declaration(
                [0x01, 0x00, 0x03, 0x00],
                u32::try_from(ordinal + 1).unwrap(),
                class_name,
                base_class,
                *uuid,
            ),
        );
    }
    data
}

/// A product declaration with a fourth block of the code `code`. The declared
/// length exceeds the blocks by `excess` units.
fn declaration_with_block(code: [u8; 2], excess: u32) -> Vec<u8> {
    let mut data = crate::test_support::test_container::framed_container_declaration(
        [0x01, 0x00, 0x04, 0x00],
        1,
        "CATProdCont",
        "CATFeatCont",
        [1, 2, 3, 4],
    );
    data.extend([0x04, 0x00, code[0], code[1]]);
    data.extend(3_u32.to_le_bytes());
    data.extend([0x55; 16]);
    let units = u32::try_from(data.len() / 8).unwrap() + excess;
    data[4..8].copy_from_slice(&units.to_le_bytes());
    data
}

#[test]
fn classify_v5_document_distinguishes_part_product_cgr_and_shape() {
    let part = standard_catpart();
    assert_eq!(
        crate::classify_v5_document(&part),
        crate::V5DocumentKind::CatPart
    );
    assert!(super::looks_like_catia(&part));
    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            CatiaCodec.detect(ctx, cadmpeg_core::decode::View::over_retained(&part))
        })
        .expect("detect"),
        Confidence::High
    );

    let (part_with_base_prod, _) =
        crate::test_support::test_container::outer_container_catpart(b"part-body-payload");
    assert_eq!(
        crate::classify_v5_document(&part_with_base_prod),
        crate::V5DocumentKind::CatPart
    );
    assert!(super::looks_like_catia(&part_with_base_prod));

    let part_with_external_product_ref =
        outer_body_catpart(&external_reference_segment("subassembly.CATProduct"));
    assert!(super::looks_like_catia(&part_with_external_product_ref));

    // Reference text containing `ASMPRODUCT` or `CATProdCont` must not classify
    // an outer body as a `.CATProduct` or suppress detection.
    let e5_with_asmproduct_ref =
        outer_body_catpart(&external_reference_segment("ASMPRODUCT.CATPart"));
    assert_eq!(
        crate::classify_v5_document(&e5_with_asmproduct_ref),
        crate::V5DocumentKind::UnknownV5
    );
    assert!(super::looks_like_catia(&e5_with_asmproduct_ref));

    let e5_with_catprodcont_ref =
        outer_body_catpart(&external_reference_segment("CATProdCont_ref.CATPart"));
    assert_eq!(
        crate::classify_v5_document(&e5_with_catprodcont_ref),
        crate::V5DocumentKind::UnknownV5
    );

    let product_data = framed_declaration_payload(&[("CATProdCont", "CATFeatCont", [1, 2, 3, 4])]);
    let product = synthetic_outer_v5(&[("Data", &product_data)]);
    assert_eq!(
        crate::classify_v5_document(&product),
        crate::V5DocumentKind::CatProduct
    );
    assert!(super::looks_like_catia(&product));
    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            CatiaCodec.detect(ctx, cadmpeg_core::decode::View::over_retained(&product))
        })
        .expect("detect"),
        Confidence::High
    );
    let product_summary = CatiaCodec
        .inspect(
            &mut Cursor::new(product.as_slice()),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("inspect product container");
    assert!(product_summary
        .notes
        .iter()
        .any(|note| note.contains("document kind: CATProduct")));
    assert!(product_summary
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::CatiaLossCode::SourceNonPartDocumentKind.kind()));
    let decoded_product = CatiaCodec
        .decode(
            &mut Cursor::new(product.as_slice()),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode product fallback");
    assert!(decoded_product
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::CatiaLossCode::SourceNonPartDocumentKind.kind()));

    // Incidental `Data` bytes in a `.cgr` payload do not defeat outer directory CGR detection.
    let cgr = synthetic_outer_v5(&[("Header", b"Data-hdr"), ("SceneGraph", b"sg-bytes")]);
    assert_eq!(
        crate::classify_v5_document(&cgr),
        crate::V5DocumentKind::Cgr
    );
    assert!(super::looks_like_catia(&cgr));

    let cgr_with_part_stream_text = synthetic_outer_v5(&[
        ("Header", b"MainDataStream SurfacicReps"),
        ("SceneGraph", b"sg-bytes"),
    ]);
    assert_eq!(
        crate::classify_v5_document(&cgr_with_part_stream_text),
        crate::V5DocumentKind::Cgr
    );

    let shape_data = framed_declaration_payload(&[("CATShapeCont", "CATFeatCont", [5, 6, 7, 8])]);
    let shape = synthetic_outer_v5(&[("Data", &shape_data)]);
    assert_eq!(
        crate::classify_v5_document(&shape),
        crate::V5DocumentKind::CatShape
    );
    assert!(super::looks_like_catia(&shape));

    let nested_non_brep_inner = synthetic_outer_v5(&[("FreeformPayload", b"surface-bytes")]);
    let nested_shape =
        synthetic_outer_v5(&[("Data", &shape_data), ("Body", &nested_non_brep_inner)]);
    let nested_shape_scan =
        crate::test_support::with_service_context(|ctx| super::scan_bytes(ctx, &nested_shape))
            .expect("scan nested CATShape");
    assert_eq!(
        nested_shape_scan.document_kind,
        crate::V5DocumentKind::CatShape
    );
    assert_eq!(nested_shape_scan.variant, Variant::InnerNoDirectory);
    let nested_shape_decoded = CatiaCodec
        .decode(
            &mut Cursor::new(nested_shape.as_slice()),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode nested CATShape");
    assert!(nested_shape_decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::CatiaLossCode::SourceNonPartDocumentKind.kind()));

    let nested_cgr =
        synthetic_outer_v5(&[("Header", b"hdr"), ("SceneGraph", &nested_non_brep_inner)]);
    let nested_cgr_scan =
        crate::test_support::with_service_context(|ctx| super::scan_bytes(ctx, &nested_cgr))
            .expect("scan nested CGR");
    assert_eq!(nested_cgr_scan.document_kind, crate::V5DocumentKind::Cgr);
    assert_eq!(nested_cgr_scan.variant, Variant::InnerNoDirectory);

    let drawing_data =
        framed_declaration_payload(&[("CATDrwCont", "CATFeatCont", [9, 10, 11, 12])]);
    let drawing = synthetic_outer_v5(&[("Data", &drawing_data)]);
    assert_eq!(
        crate::classify_v5_document(&drawing),
        crate::V5DocumentKind::CatDrawing
    );
    assert!(super::looks_like_catia(&drawing));

    // A declaration that holds the content of its container decides the kind.
    let geometry = framed_declaration_payload(&[("CGMGeom", "CATFeatCont", [5, 6, 7, 8])]);
    let inline_product = declaration_with_block([0xfc, 0x3f], 0);
    let with_inline = [inline_product.as_slice(), &geometry].concat();
    assert_eq!(
        crate::classify_v5_document(&synthetic_outer_v5(&[("Data", &with_inline)])),
        crate::V5DocumentKind::CatProduct
    );
    for unpublished in [
        declaration_with_block([0xc0, 0x20], 0),
        declaration_with_block([0xfc, 0x3f], 1),
    ] {
        let data = [unpublished.as_slice(), &geometry].concat();
        assert_eq!(
            crate::classify_v5_document(&synthetic_outer_v5(&[("Data", &data)])),
            crate::V5DocumentKind::CatPart
        );
    }

    // Prefix above the 128 KiB detection window still admits V5_CFV2 and reads
    // framed declarations from the prefix without the trailing outer directory.
    let large_padding = vec![0u8; 132 * 1024];
    let large_product = synthetic_outer_v5(&[("Data", &product_data), ("Body", &large_padding)]);
    let prefix_128k = &large_product[..128 * 1024];
    assert_eq!(
        crate::classify_v5_document(prefix_128k),
        crate::V5DocumentKind::CatProduct
    );
    assert!(super::looks_like_catia(prefix_128k));

    assert_eq!(
        crate::classify_v5_document(b"NOT_V5_HEADER"),
        crate::V5DocumentKind::NotV5
    );
}

#[test]
fn outer_stream_view_reads_named_and_declared_streams() {
    let data_payload = b"CATProdCont\0ASMPRODUCT\0instance-tree";
    let prop_payload = b"CATDocumentProperty\0locator-table";
    let file = synthetic_outer_v5(&[
        ("Data", data_payload),
        ("CATDocumentProperty", prop_payload),
    ]);

    let view = crate::V5OuterStreamView::parse(&file).expect("valid V5_CFV2 view");
    assert_eq!(view.document_kind(), crate::V5DocumentKind::CatProduct);
    assert_eq!(view.data_stream().as_deref(), Some(data_payload.as_slice()));
    assert_eq!(
        view.stream_bytes("CATDocumentProperty").as_deref(),
        Some(prop_payload.as_slice())
    );
    assert!(crate::V5OuterStreamView::parse(b"plain text").is_none());

    let props = summary_property_sets(true);
    let preview_part = outer_package_catpart(&[("CATPropertySets", &props)]);
    let preview_view = crate::V5OuterStreamView::parse(&preview_part).expect("summary view");
    assert_eq!(
        preview_view.last_save_version().as_deref(),
        Some("V5R27 SP2 HF0")
    );

    let no_hf_props = summary_property_sets(false);
    let no_hf_part = outer_package_catpart(&[("CATPropertySets", &no_hf_props)]);
    let no_hf_view = crate::V5OuterStreamView::parse(&no_hf_part).expect("no-hotfix summary view");
    assert_eq!(no_hf_view.last_save_version().as_deref(), Some("V5R12 SP0"));

    let finjpl_only = outer_body_catpart(&summary_preview_segment());
    let finjpl_view = crate::V5OuterStreamView::parse(&finjpl_only).expect("finjpl-only view");
    assert_eq!(finjpl_view.last_save_version(), None);

    let (see_part, _) =
        crate::test_support::test_container::outer_container_catpart(b"part-body-payload");
    let see_view = crate::V5OuterStreamView::parse(&see_part).expect("declared part view");
    assert_eq!(
        see_view.declared_class_stream("CATPrtCont").as_deref(),
        Some(b"part-body-payload".as_slice())
    );
}

#[test]
fn declared_product_container_wins_over_cgmgeom_and_transfers_instances() {
    let mut product_data = framed_declaration_payload(&[
        ("CGMGeom", "CATFeatCont", [1, 0, 0, 1]),
        ("CATMechProdCont", "CATProdCont", [1, 0, 0, 2]),
    ]);
    product_data.extend(test_product::stream(test_product::frame()));
    let product = synthetic_outer_v5(&[("Data", &product_data)]);
    assert_eq!(
        crate::classify_v5_document(&product),
        crate::V5DocumentKind::CatProduct
    );

    let summary = CatiaCodec
        .inspect(
            &mut Cursor::new(product.as_slice()),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("inspect product");
    assert!(summary.losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::AssemblyInstancePartNumberAssumed.kind()
    }));
    assert!(summary
        .losses
        .iter()
        .all(|loss| loss.code != crate::loss::CatiaLossCode::SourceNonPartDocumentKind.kind()));

    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(product.as_slice()),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode product");
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CatiaLossCode::AssemblyInstancePartNumberAssumed.kind()
    }));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| { loss.code != crate::loss::CatiaLossCode::SourceNonPartDocumentKind.kind() }));
    let ir = decoded.ir();
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("root");
    assert_eq!(
        root.kind,
        Some(cadmpeg_ir::products::ProductDefinitionKind::Assembly)
    );
    assert_eq!(root.source_name.as_deref(), Some("Frame"));
    assert_eq!(root.occurrences.len(), 3);
    assert_eq!(ir.model.occurrences.len(), 4);

    let mut part_data = framed_declaration_payload(&[
        ("CATPrtCont", "CATFeatCont", [2, 0, 0, 1]),
        ("CGMGeom", "CATFeatCont", [2, 0, 0, 2]),
    ]);
    part_data.extend(test_product::stream(test_product::frame()));
    let part = synthetic_outer_v5(&[("Data", &part_data)]);
    assert_eq!(
        crate::classify_v5_document(&part),
        crate::V5DocumentKind::CatPart
    );
    assert_eq!(
        crate::test_support::with_service_context(|ctx| {
            crate::product::admission(ctx, crate::V5DocumentKind::CatPart, &part, None)
        })
        .expect("read the product structure"),
        crate::product::ProductAdmission::NotTransferred
    );
}

mod product_losses;
