// SPDX-License-Identifier: Apache-2.0
//! Segment and shape-element allocation admission.

use cadmpeg_core::decode::{ResourceDimension, View};
use cadmpeg_core::CodecError;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::Write;

use crate::container::{Container, DirEntry, DirEntryBody, Region};

fn compressed_member() -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(b"DisplayJT payload").unwrap();
    encoder.finish().unwrap()
}

#[test]
fn display_jt_cache_charges_each_read_even_for_a_warm_segment() {
    let member = compressed_member();
    let mut data = member.clone();
    data.extend_from_slice(&member);
    let root = View::over_retained(&data);
    let first = root.child(0, member.len()).unwrap();
    let second = root.child(member.len(), data.len()).unwrap();
    let payload = b"DisplayJT payload".as_slice();
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &data,
        |policy| policy.limits.max_decompressed_bytes_total = 51,
        |ctx| {
            let mut cache = super::DisplayJtInflations::default();
            let second_offset = u64::try_from(member.len()).unwrap();
            for (offset, source) in [(0, first), (0, first), (second_offset, second)] {
                assert_eq!(
                    super::inflate_display_jt(&mut cache, offset, ctx, source)
                        .unwrap()
                        .map(|entry| entry.bytes.as_slice()),
                    Some(payload)
                );
            }
            assert_eq!(cache.len(), 2);
            assert!(matches!(
                super::inflate_display_jt(&mut cache, 0, ctx, first),
                Err(CodecError::ResourceLimit(limit))
                    if limit.dimension == ResourceDimension::DecompressedBytes
            ));
            assert_eq!(cache.len(), 2);
        },
    );
}

#[test]
fn display_jt_inflate_propagates_expansion_limit() {
    let member = compressed_member();
    let source = View::over_retained(&member);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| {
            policy.limits.max_decompressed_bytes_total = 16;
        },
        |ctx| {
            let error =
                super::inflate_display_jt(&mut super::DisplayJtInflations::new(), 0, ctx, source)
                    .err()
                    .expect("expansion must be refused");
            assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::DecompressedBytes));
            crate::test_support::with_decode_context(|service| {
                assert_eq!(
                    super::inflate_display_jt(
                        &mut super::DisplayJtInflations::new(),
                        0,
                        service,
                        source
                    )
                    .unwrap()
                    .map(|entry| entry.bytes.as_slice()),
                    Some(b"DisplayJT payload".as_slice())
                );
            });
        },
    );
}

#[test]
fn display_jt_segment_entity_refuses_before_identity_and_record_allocation() {
    let mut container = super::document_admission_tests::one_document();
    let data = container.data.to_mut();
    data[165..181].copy_from_slice(&[2; 16]);
    data[181..185].copy_from_slice(&1_u32.to_le_bytes());
    data[185..189].copy_from_slice(&24_u32.to_le_bytes());

    crate::test_support::with_decode_context(|index_ctx| {
        let indices = super::display_jt_indices(index_ctx, &container).unwrap();
        let documents = super::display_jt_documents(index_ctx, &container, &indices).unwrap();

        cadmpeg_core::decode::test_support::with_decode_context_over(
            &[],
            |policy| {
                policy.limits.max_entities = 0;
            },
            |ctx| {
                let error = super::display_jt_segments(
                    &mut super::DisplayJtInflations::default(),
                    ctx,
                    &container,
                    &documents,
                )
                .unwrap_err();
                assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::Entities
            && limit.operation == "store DisplayJT segment"));
                crate::test_support::with_decode_context(|service| {
                    let segments = super::display_jt_segments(
                        &mut super::DisplayJtInflations::default(),
                        service,
                        &container,
                        &documents,
                    )
                    .unwrap();
                    assert_eq!(segments.len(), 1);
                });
            },
        );
    });
}

#[test]
fn display_jt_shape_element_entity_refuses_before_identity_and_record_allocation() {
    let mut data = Vec::new();
    data.extend_from_slice(&[1; 16]);
    data.extend_from_slice(&7_u32.to_le_bytes());
    data.extend_from_slice(&78_u32.to_le_bytes());
    data.extend_from_slice(&24_u32.to_le_bytes());
    data.extend_from_slice(&[0x5a; 16]);
    data.push(4);
    data.extend_from_slice(&42_u32.to_le_bytes());
    data.extend_from_slice(&[9, 8, 7]);
    data.extend_from_slice(&16_u32.to_le_bytes());
    data.extend_from_slice(&[0xff; 16]);
    data.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(6),
        entries: vec![DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_owned(),
            region: Region::Header,
            body: DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let segment = super::DisplayJtSegment {
        id: "nx:display-jt:segment#0-0".to_owned(),
        document: "document".to_owned(),
        toc_entry: "entry".to_owned(),
        segment_id: [1; 16].into(),
        segment_type: 7,
        segment_byte_len: 78,
        payload_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        compression: None,
        source_offset: 0,
    };

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| {
            policy.limits.max_entities = 0;
        },
        |ctx| {
            let error = super::display_jt_shape_lod_elements(
                ctx,
                &container,
                std::slice::from_ref(&segment),
            )
            .unwrap_err();
            assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::Entities
            && limit.operation == "store DisplayJT shape element"));
            crate::test_support::with_decode_context(|service| {
                let elements =
                    super::display_jt_shape_lod_elements(service, &container, &[segment]).unwrap();
                assert_eq!(elements.len(), 1);
            });
        },
    );
}

#[test]
fn legacy_display_jt_expands_the_logical_container_member() {
    let jt = crate::test_support::test_streams::display_jt_basic_stream();
    let mut file = crate::test_support::test_cfb::legacy_cfb_with_two_streams();
    let name = 512 + 3 * 128;
    file[name..name + 64].fill(0);
    for (index, unit) in "DisplayJT".encode_utf16().enumerate() {
        file[name + index * 2..name + index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    file[name + 64..name + 66].copy_from_slice(&20_u16.to_le_bytes());
    file[512 + 128 + 76..512 + 128 + 80].copy_from_slice(&2_u32.to_le_bytes());
    file[512 + 2 * 128 + 72..512 + 2 * 128 + 76].copy_from_slice(&3_u32.to_le_bytes());
    file[name + 72..name + 76].copy_from_slice(&u32::MAX.to_le_bytes());
    let physical_start = 13 * 512;
    file[physical_start..physical_start + 4096].fill(0);
    file[physical_start..physical_start + jt.len()].copy_from_slice(&jt);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let (container, _) =
                crate::container::scan_legacy(ctx, View::over_retained(&file)).unwrap();
            assert_ne!(
                container.data.view().location().space,
                View::over_retained(&file).location().space
            );
            let indices = super::display_jt_indices(ctx, &container).unwrap();
            let documents = super::display_jt_documents(ctx, &container, &indices).unwrap();
            assert_eq!(documents.len(), 1);
            assert_ne!(
                documents[0].source_offset,
                u64::try_from(physical_start + 28).unwrap()
            );
            let mut cache = super::DisplayJtInflations::default();
            let segments =
                super::display_jt_segments(&mut cache, ctx, &container, &documents).unwrap();
            assert_eq!(cache.len(), 1);
            assert_eq!(segments.len(), 1);
            let (elements, sequences) = super::display_jt_compressed_element_sequences(
                &mut cache, ctx, &container, &segments,
            )
            .unwrap();
            assert_eq!(cache.len(), 1);
            assert_eq!((elements.len(), sequences.len()), (1, 1));
            assert_eq!(elements[0].object_id, 5);
        },
    );
}
