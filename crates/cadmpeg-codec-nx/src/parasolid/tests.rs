// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::default_trait_access)]

use crate::test_support::decode_prt;
use crate::test_support::test_prt::prt_with_partition;
use cadmpeg_core::bytes::find;
use cadmpeg_core::serde_erase::json;
use cadmpeg_parasolid::test_support::transmit::transmit_header_of;
use cadmpeg_parasolid::xt::attribute::attribute_facts;
use cadmpeg_test_support::bytes::push_fields;

use crate::container;
use crate::parasolid::{self, StreamKind};
use crate::test_support::extract_streams;
use crate::test_support::test_bytes::zlib_compress;
use crate::test_support::test_bytes::zlib_compress_at_level;
use crate::test_support::test_om::segment_stream_payload;
use crate::test_support::test_prt::prt_with_named_payloads;
use crate::test_support::test_prt::prt_with_streams;
use crate::test_support::test_streams::parasolid_entity_records_stream;
use crate::test_support::test_streams::partition_stream;
use crate::test_support::test_streams::primary_point_stream;

fn token(text: &str) -> cadmpeg_parasolid::OwnedSchemaToken {
    cadmpeg_parasolid::OwnedSchemaToken::try_from(text).expect("the fixture text is a schema token")
}

#[test]
fn chart_layout_requires_a_recognized_counted_transmit_description() {
    use cadmpeg_parasolid::xt::carrier::intersection::ChartPointLayout;
    use cadmpeg_parasolid::xt::XtKind;

    for (description, expected) in [
        (
            ": TRANSMIT FILE (partition) created by test",
            Some(ChartPointLayout::Xyz3),
        ),
        (
            ": TRANSMIT FILE (deltas) created by test",
            Some(ChartPointLayout::Ext11),
        ),
        (
            ": TRANSMIT FILE created by test",
            Some(ChartPointLayout::Xyz3),
        ),
        (": MESH FILE created by test", None),
        (": UNKNOWN (deltas) created by test", None),
        (": TRANSMIT FILE (deltas)unknown", None),
    ] {
        let mut bytes = b"PS".to_vec();
        bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
        bytes.extend_from_slice(description.as_bytes());
        bytes.extend_from_slice(b"\0\0\0\x0fSCH_TEST_1_9999\0 (partition) (deltas)");
        let super::StreamBody::Parasolid { subtype, .. } = super::classify(&bytes) else {
            panic!("retained Parasolid payload");
        };
        assert_eq!(
            cadmpeg_parasolid::xt::graph::chart_point_layout(subtype),
            expected,
            "{description}"
        );
        let truncated_count = u32::try_from(bytes.len() + 1).unwrap().to_be_bytes();
        bytes[2..6].copy_from_slice(&truncated_count);
        assert!(matches!(
            super::classify(&bytes),
            super::StreamBody::Parasolid {
                subtype: XtKind::Unresolved,
                ..
            }
        ));
    }
}

#[test]
fn unresolved_chart_descriptions_preserve_bytes_without_admitting_hvecs() {
    let original =
        cadmpeg_parasolid::test_support::fixed_streams::two_support_charted_intersection_curve_stream();
    let description_end =
        6 + usize::try_from(cadmpeg_core::decode::View::u32_be_at(&original, 2).unwrap()).unwrap();
    for description in [": MESH FILE created by test", ": UNKNOWN created by test"] {
        let mut stream = b"PS".to_vec();
        stream.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(description.as_bytes());
        stream.extend_from_slice(&original[description_end..]);
        let bytes = prt_with_partition(&stream);
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &bytes,
            |_| {},
            |ctx| {
                let decoded = crate::decode::decode(
                    ctx,
                    cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                    cadmpeg_core::decode::View::over_retained(&bytes),
                )
                .unwrap();
                let ir = json::to_value(&decoded.ir).unwrap();
                assert!(ir["native"]["nx"].is_object());
                for arena in ["parasolid_chart_records", "parasolid_term_use_records"] {
                    assert!(
                        ir["native"]["nx"][arena]
                            .as_array()
                            .is_none_or(Vec::is_empty),
                        "{description}: {arena}"
                    );
                }
                assert!(!decoded
                    .ir
                    .geometry
                    .procedural_curves
                    .iter()
                    .any(|curve| matches!(
                        curve.definition(),
                        cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection { .. }
                    )));
                assert_eq!(
                    decoded
                        .source_fidelity
                        .retained_record("nx:container:parasolid#0")
                        .unwrap()
                        .data(),
                    Some(stream.as_slice())
                );
            },
        );
    }
}

#[test]
fn legacy_short_sections_are_bounded_by_complete_transmit_headers() {
    let mut bytes = Vec::new();
    let first_description = b": TRANSMIT FILE (partition)";
    bytes.extend_from_slice(b"PS");
    bytes.extend_from_slice(
        &(u32::try_from(first_description.len()).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes.extend_from_slice(first_description);
    let second = bytes.len();
    let second_description = b": TRANSMIT FILE (deltas)";
    bytes.extend_from_slice(b"PS");
    bytes.extend_from_slice(
        &(u32::try_from(second_description.len()).expect("fixture value fits u32")).to_be_bytes(),
    );
    bytes.extend_from_slice(second_description);
    bytes.extend_from_slice(&[0; 64]);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&bytes);

            let streams = super::extract_legacy_streams(ctx, root, &mut Vec::new()).unwrap();

            assert_eq!(streams.len(), 2);
            assert_eq!(streams[0].file_offset, 0);
            assert_eq!(streams[1].file_offset, second);
        },
    );
}

#[test]
fn legacy_part_with_compressed_sections_yields_its_parasolid_streams() {
    let mut bytes = b"prefix".to_vec();
    let member = bytes.len();
    bytes.extend_from_slice(&zlib_compress(&partition_stream()));

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&bytes);

            let streams = super::extract_legacy_streams(ctx, root, &mut Vec::new()).unwrap();

            assert_eq!(streams.len(), 1);
            assert_eq!(streams[0].file_offset, member);
            assert_eq!(streams[0].kind(), StreamKind::Partition);
        },
    );
}

#[test]
fn legacy_part_view_inside_a_larger_file_scans_its_members_without_failing() {
    let mut bytes = b"prefix".to_vec();
    let part_start = bytes.len();
    bytes.extend_from_slice(&[0x78, 0x9c, 0x00, 0x01]);
    let member = bytes.len();
    bytes.extend_from_slice(&zlib_compress(&partition_stream()));

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&bytes);
            let part = root.child(part_start, bytes.len()).unwrap();

            let streams = super::extract_legacy_streams(ctx, part, &mut Vec::new()).unwrap();

            assert_eq!(streams.len(), 1);
            assert_eq!(streams[0].file_offset, member);
        },
    );
}

fn entity_51_record_at_start(
    bytes: &[u8],
) -> Option<cadmpeg_parasolid::xt::attribute::Entity51Record> {
    let mut records = cadmpeg_parasolid::xt::attribute::entity_51_records(bytes);
    assert!(
        records.len() <= 1,
        "fixtures frame at most one entity-51 record"
    );
    let record = records.pop()?;
    assert_eq!(record.offset, 0);
    Some(record)
}

#[test]
fn parasolid_entity_51_definition_uses_extended_xmt_framing() {
    crate::test_support::with_decode_context(|_ctx| {
        let mut bytes = vec![0, 0x51];
        push_fields(&mut bytes, "u32be:1 u16be:10 u32be:2");
        bytes.extend_from_slice(&(-7_233i16).to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        for reference in 3..=8u16 {
            bytes.extend_from_slice(&reference.to_be_bytes());
        }

        let record = entity_51_record_at_start(&bytes).unwrap();
        assert_eq!(record.definition_xmt, 40_000);
        assert_eq!(record.byte_len, 28);
        assert!(entity_51_record_at_start(&bytes[..27]).is_none());
    });
}

#[test]
fn parasolid_entity_51_reference_count_is_five_plus_flags() {
    let reference_xmt = |reference: u32| {
        (u16::try_from(reference).expect("fixture value fits u16") + 0x0503).to_be_bytes()
    };
    crate::test_support::with_decode_context(|_ctx| {
        for flags in 1..=0x20u32 {
            let mut direct = vec![0, 0x51];
            direct.extend_from_slice(&flags.to_be_bytes());
            push_fields(&mut direct, "u16be:10 u32be:2 u16be:0x21");
            for reference in 0..flags + 5 {
                direct.extend_from_slice(&reference_xmt(reference));
            }
            direct.extend_from_slice(&[0xaa, 0xbb]);

            let record = entity_51_record_at_start(&direct).unwrap();
            assert_eq!(record.leading_references.len(), 5);
            assert_eq!(
                record.trailing_references.values().len(),
                usize::try_from(flags).expect("fixture value fits usize")
            );
            assert_eq!(record.byte_len, direct.len() - 2);
            assert!(entity_51_record_at_start(&direct[..direct.len() - 3]).is_none());

            let mut prefixed = vec![0, 0x51];
            prefixed.extend_from_slice(&flags.to_be_bytes());
            push_fields(&mut prefixed, "u16be:10 u32be:2 u16be:0x21");
            for reference in 0..flags + 5 {
                prefixed.push(u8::from(reference % 2 == 0));
                prefixed.extend_from_slice(&reference_xmt(reference));
            }
            prefixed.push(0);
            prefixed.extend_from_slice(&[0xaa, 0xbb]);

            let record = entity_51_record_at_start(&prefixed).unwrap();
            assert_eq!(record.leading_references.len(), 5);
            assert_eq!(
                record.trailing_references.values().len(),
                usize::try_from(flags).expect("fixture value fits usize")
            );
            assert_eq!(record.byte_len, prefixed.len() - 2);
            assert!(entity_51_record_at_start(&prefixed[..prefixed.len() - 3]).is_none());
        }
    });
}

#[test]
fn parasolid_entity_51_rejects_nonzero_upper_flag_bytes() {
    crate::test_support::with_decode_context(|_ctx| {
        let mut bytes = vec![0, 0x51];
        push_fields(&mut bytes, "u32be:0x01000001 u16be:10 u32be:2 u16be:0x21");
        for reference in 3..=8u16 {
            bytes.extend_from_slice(&reference.to_be_bytes());
        }

        assert!(entity_51_record_at_start(&bytes).is_none());
    });
}

#[test]
fn parasolid_field_name_scan_does_not_admit_nested_counted_candidates() {
    let mut bytes = vec![0x00, 0x63];
    push_fields(
        &mut bytes,
        "u32be:6 u16be:10 00 63 ff 00 00 01 01 00 20 00 30 00 00 40",
    );

    let records = cadmpeg_parasolid::xt::attribute::field_names_records(&bytes);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].offset, 0);
    assert_eq!(
        records[0]
            .name_xmts
            .as_slice()
            .iter()
            .copied()
            .map(u32::from)
            .collect::<Vec<_>>(),
        [99, 32_767 + 256, 256, 8192, 12288, 64]
    );
}

#[test]
fn partition_values_require_a_unique_entity_reference() {
    {
        let mut bytes = parasolid_entity_records_stream();
        let owned = cadmpeg_parasolid::xt::attribute::referenced_value_record_offsets(&bytes);
        let candidates = cadmpeg_parasolid::xt::attribute::value_record_candidates(
            &bytes,
            &[100, 101, 102].into_iter().collect(),
        );
        assert_eq!(candidates.len(), 3);
        assert!(
            owned.is_empty(),
            "leading references cannot establish value ownership"
        );

        push_fields(&mut bytes, "00 62 u32be:2 u16be:200");
        bytes.extend_from_slice(&[0, b'N', 0, b'X']);

        assert_eq!(
            cadmpeg_parasolid::xt::attribute::referenced_value_record_offsets(&bytes),
            owned
        );
    };
}

#[test]
fn partition_character_values_can_be_owned_by_a_field_name_list() {
    {
        let mut bytes = parasolid_entity_records_stream();
        let definition_offset = attribute_facts(&bytes).unwrap().classes[0].offset;
        bytes[definition_offset + 24..definition_offset + 26].copy_from_slice(&34u16.to_be_bytes());
        push_fields(&mut bytes, "00 63 u32be:1 u16be:34 u16be:37");
        let unicode_offset = bytes.len();
        push_fields(&mut bytes, "00 62 u32be:2 u16be:37");
        bytes.extend_from_slice(&[0, b'N', 0, b'X']);

        assert!(
            cadmpeg_parasolid::xt::attribute::referenced_value_record_offsets(&bytes)
                .contains(&unicode_offset)
        );
    };
}

#[test]
fn extraction_uses_ug_part_bounds_and_all_standard_zlib_headers() {
    let part = zlib_compress_at_level(&partition_stream(), 6);
    assert_eq!(&part[..2], b"\x78\x9c");

    let mut decoy_stream = partition_stream();
    let schema = b"SCH_TEST_1_9999";
    let decoy = b"SCH_FAKE_1_9999";
    let pos = find(&decoy_stream, schema).unwrap();
    decoy_stream[pos..pos + schema.len()].copy_from_slice(decoy);
    let decoy = zlib_compress(&decoy_stream);

    let file = prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", part),
        ("/Root/FastLoad/JT", decoy),
    ]);

    let streams = extract_streams(&file);
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].schema_token(), Some(&token("SCH_TEST_1_9999")));
}

#[test]
fn extraction_accepts_short_complete_zlib_members_in_ug_part() {
    let inflated = b"PS\0\0SCH_X";
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", zlib_compress(inflated))]);

    let streams = extract_streams(&file);

    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].inflated, inflated);
    assert_eq!(streams[0].kind(), StreamKind::Plain);
    assert_eq!(streams[0].schema_token(), Some(&token("SCH_X")));
}

#[test]
fn extraction_rejects_zlib_members_with_invalid_integrity_trailers() {
    let compressed = zlib_compress(&partition_stream());
    let mut corrupt = compressed.clone();
    *corrupt.last_mut().expect("zlib integrity trailer") ^= 0x01;
    let corrupt = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", corrupt)]);
    assert!(extract_streams(&corrupt).is_empty());

    let truncated = prt_with_named_payloads(&[(
        "/Root/UG_PART/UG_PART",
        compressed[..compressed.len() - 1].to_vec(),
    )]);
    assert!(extract_streams(&truncated).is_empty());

    let mut indexed = segment_stream_payload();
    *indexed.last_mut().expect("indexed zlib integrity trailer") ^= 0x01;
    let indexed = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", indexed)]);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &indexed,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&indexed);

            let container =
                container::scan_bytes(indexed.clone()).expect("test SPLMSSTR container");
            let mut losses = Vec::new();
            let streams = parasolid::extract_streams(ctx, root, &container, &mut losses).unwrap();
            assert!(streams.is_empty());
            assert!(losses
                .iter()
                .any(|loss| loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()));
        },
    );
}

fn indexed_wrapper_payload(leading: &[&[u8]], wrapped: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    for word in [0_u32, 9, 11, 1, 1, 24] {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    for member in leading {
        payload.extend_from_slice(member);
    }
    let wrapper_offset = payload.len();
    payload[0..4].copy_from_slice(
        &u32::try_from(wrapper_offset)
            .expect("synthetic wrapper offset")
            .to_le_bytes(),
    );
    payload.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(wrapped.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(wrapped);
    payload
}

#[test]
fn extraction_uses_ordered_segment_wrappers_in_indexed_payloads() {
    let decoy = zlib_compress(
        b"PS\0\0 (partition) SCH_DECOY_1_9999 unindexed payload with more than sixty-four inflated bytes........",
    );
    let real = zlib_compress(&crate::test_support::test_bytes::transmit_preamble(
        ": TRANSMIT FILE (deltas) created by test indexed payload",
        "SCH_REAL_1_9999",
    ));
    let payload = indexed_wrapper_payload(&[&decoy], &real);

    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    let streams = extract_streams(&file);
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].kind(), StreamKind::Deltas);
    assert_eq!(streams[0].schema_token(), Some(&token("SCH_REAL_1_9999")));
}

#[test]
fn a_mesh_file_joins_the_partition_or_plain_stream_directly_before_it() {
    let partition = b": TRANSMIT FILE (partition) created by test".as_slice();
    let deltas = b": TRANSMIT FILE (deltas) created by test".as_slice();
    let plain = b": TRANSMIT FILE created by test".as_slice();
    let mesh = b": MESH FILE created by test".as_slice();
    for (order, kept, receiver) in [
        (vec![partition, mesh], 1, Some(0)),
        (vec![plain, mesh], 1, Some(0)),
        (vec![partition, plain, mesh], 2, Some(1)),
        (vec![partition, mesh, mesh], 2, Some(0)),
        (vec![partition, deltas, mesh], 3, None),
        (vec![mesh, partition], 2, None),
    ] {
        let members = order
            .iter()
            .map(|description| transmit_header_of(description, b"SCH_999_13006", None))
            .collect::<Vec<_>>();
        let file = prt_with_streams(&members.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let streams = extract_streams(&file);
        let order = order
            .iter()
            .map(|description| String::from_utf8_lossy(description))
            .collect::<Vec<_>>();
        assert_eq!(streams.len(), kept, "{order:?}");
        let receivers = streams
            .iter()
            .enumerate()
            .filter(|(_, stream)| stream.mesh_file.is_some())
            .map(|(at, _)| at)
            .collect::<Vec<_>>();
        assert_eq!(receivers, Vec::from_iter(receiver), "{order:?}");
        assert!(streams.iter().all(|stream| !stream.inflated.is_empty()));
    }
}

fn indexed_member_payload(header: &[u8], member: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    for word in [32_u32, 9, 11, 1, 1, 24] {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(header);
    payload.extend_from_slice(member);
    payload
}

#[test]
fn partial_indexes_retain_structural_members_without_reordering_indexed_members() {
    let structural = zlib_compress(&primary_point_stream());
    let decoy = zlib_compress(b"PS\0\0 (partition) SCH_DECOY text without owned records");
    let indexed = zlib_compress(&crate::test_support::test_bytes::transmit_preamble(
        ": TRANSMIT FILE (deltas) created by partial index test",
        "SCH_INDEXED_1_13006",
    ));
    for reverse_index in [false, true] {
        let mut payload = [0; 24].to_vec();
        for (at, word) in [(12, 1_u32), (16, 1), (20, 24)] {
            payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        let mut physical_offsets = Vec::new();
        let mut wrapper_offsets = Vec::new();
        for ordinal in 0..5 {
            if ordinal % 2 == 0 {
                physical_offsets.push(payload.len());
                payload.extend_from_slice(&structural);
            } else {
                wrapper_offsets.push(payload.len());
                payload.extend_from_slice(&0xa000_0000_u32.to_le_bytes());
                for _ in 0..2 {
                    payload.extend_from_slice(&u32::try_from(indexed.len()).unwrap().to_le_bytes());
                }
                payload.extend_from_slice(&0_u32.to_le_bytes());
                physical_offsets.push(payload.len());
                payload.extend_from_slice(&indexed);
            }
            payload.extend_from_slice(&decoy);
        }
        if reverse_index {
            wrapper_offsets.reverse();
        }
        for (word, offset) in wrapper_offsets.into_iter().enumerate() {
            payload[word * 4..word * 4 + 4]
                .copy_from_slice(&u32::try_from(offset).unwrap().to_le_bytes());
        }
        let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
        let container =
            crate::test_support::with_decode_context(|_ctx| container::scan_bytes(file.clone()))
                .unwrap();
        let (part_start, _) = container
            .entries
            .iter()
            .find(|entry| entry.name == "/Root/UG_PART/UG_PART")
            .unwrap()
            .file_span()
            .unwrap();
        let offsets = extract_streams(&file)
            .iter()
            .map(|stream| stream.file_offset - usize::try_from(part_start).unwrap())
            .collect::<Vec<_>>();
        let expected = if reverse_index {
            [0, 2, 3, 1, 4]
                .map(|ordinal| physical_offsets[ordinal])
                .to_vec()
        } else {
            physical_offsets
        };
        assert_eq!(offsets, expected, "reverse_index={reverse_index}");
    }
}

#[test]
fn indexed_wrapper_families_bound_the_exact_compressed_member() {
    let inflated = crate::test_support::test_bytes::transmit_preamble(
        ": TRANSMIT FILE (deltas) created by indexed wrapper test",
        "SCH_TEST_1_13006",
    );
    let member = zlib_compress(&inflated);
    let member_len = u32::try_from(member.len()).unwrap();
    for (marker, fixed_len, extension, code, version) in [
        (0x8000_0003_u32, 8, 3, 0_u32, 0_u16),
        (0xa000_0000, 16, 0, 0, 0),
        (0xc000_0005, 33, 5, 37, 4),
        (0xc000_0007, 45, 7, 45, 5),
    ] {
        let mut header = [0].repeat(fixed_len + extension);
        header[..4].copy_from_slice(&marker.to_le_bytes());
        header[4..8].copy_from_slice(&member_len.to_le_bytes());
        if fixed_len == 16 {
            header[8..12].copy_from_slice(&member_len.to_le_bytes());
        } else if fixed_len >= 33 {
            header[8..12].copy_from_slice(&code.to_le_bytes());
            header[12..14].copy_from_slice(&version.to_le_bytes());
            if fixed_len == 45 {
                header[14..18].copy_from_slice(&member_len.to_le_bytes());
            }
            header[18..fixed_len].fill(0xa5);
        }
        header[fixed_len..].fill(0x78);
        let file = prt_with_named_payloads(&[(
            "/Root/UG_PART/UG_PART",
            indexed_member_payload(&header, &member),
        )]);
        let container =
            crate::test_support::with_decode_context(|_ctx| container::scan_bytes(file.clone()))
                .unwrap();
        let wrappers = container.segment_stream_wrappers().collect::<Vec<_>>();
        assert_eq!(wrappers.len(), 1, "{marker:x}");
        assert_eq!(wrappers[0].wrapper_byte_len, fixed_len + extension);
        assert_eq!(wrappers[0].compressed_byte_len, member.len());
        let streams = extract_streams(&file);
        assert_eq!(streams.len(), 1, "{marker:x}");
        assert_eq!(streams[0].file_offset, wrappers[0].zlib_offset);
        assert_eq!(streams[0].consumed, u64::from(member_len));
        assert_eq!(streams[0].inflated, inflated);
    }
}

#[test]
fn duplicate_indexed_starts_require_one_compressed_extent_in_either_order() {
    let member = zlib_compress(b"indexed preview");
    for difference in [-1_i32, 0, 1] {
        for reverse in [false, true] {
            let actual = u32::try_from(member.len()).unwrap();
            let other = actual.checked_add_signed(difference).unwrap();
            let mut header = [0; 24].to_vec();
            header[..4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
            header[4..8].copy_from_slice(&actual.to_le_bytes());
            header[16..20].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
            header[20..24].copy_from_slice(&other.to_le_bytes());
            let mut payload = indexed_member_payload(&header, &member);
            let offsets = if reverse { [48_u32, 32] } else { [32_u32, 48] };
            for (word, offset) in offsets.into_iter().enumerate() {
                payload[word * 4..word * 4 + 4].copy_from_slice(&offset.to_le_bytes());
            }
            payload.push(0);
            let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
            cadmpeg_core::decode::test_support::with_decode_context_over(
                &file,
                |_| {},
                |ctx| {
                    let container = container::scan_bytes(file.clone()).unwrap();
                    assert_eq!(container.segment_stream_wrappers().count(), 2);
                    let mut losses = Vec::new();
                    let streams = parasolid::extract_streams(
                        ctx,
                        cadmpeg_core::decode::View::over_retained(&file),
                        &container,
                        &mut losses,
                    )
                    .unwrap();
                    assert_eq!(streams.len(), 1);
                    if difference == 0 {
                        assert!(losses.is_empty());
                    } else {
                        let expected_reason = match (reverse, difference) {
                            (true, -1) => "invalid indexed zlib member",
                            (true, 1) => "differs from its wrapper",
                            _ => "conflicting indexed NX member lengths",
                        };
                        assert!(
                            losses.iter().any(|loss| {
                                loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                                    && loss.message.contains(expected_reason)
                            }),
                            "difference={difference}, reverse={reverse}, losses={losses:?}"
                        );
                    }
                },
            );
        }
    }
}

#[test]
fn overlapping_indexed_members_are_rejected_in_either_order() {
    let inner = zlib_compress(&primary_point_stream());
    let mut inner_header = 0x8000_0000_u32.to_le_bytes().to_vec();
    inner_header.extend_from_slice(&u32::try_from(inner.len()).unwrap().to_le_bytes());
    let mut literal = primary_point_stream();
    literal.extend_from_slice(&inner_header);
    literal.extend_from_slice(&inner);
    let outer = zlib_compress_at_level(&literal, 0);
    let inner_at = find(&outer, &inner_header).unwrap();
    assert_eq!(
        &outer[inner_at + inner_header.len()..][..inner.len()],
        inner
    );
    let mut outer_header = 0x8000_0000_u32.to_le_bytes().to_vec();
    outer_header.extend_from_slice(&u32::try_from(outer.len()).unwrap().to_le_bytes());
    for reverse in [false, true] {
        let mut payload = indexed_member_payload(&outer_header, &outer);
        let mut offsets = [32_u32, u32::try_from(40 + inner_at).unwrap()];
        if reverse {
            offsets.reverse();
        }
        for (word, offset) in offsets.into_iter().enumerate() {
            payload[word * 4..word * 4 + 4].copy_from_slice(&offset.to_le_bytes());
        }
        let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &file,
            |_| {},
            |ctx| {
                let container = container::scan_bytes(file.clone()).unwrap();
                assert_eq!(container.segment_stream_wrappers().count(), 2);
                let mut losses = Vec::new();
                let streams = parasolid::extract_streams(
                    ctx,
                    cadmpeg_core::decode::View::over_retained(&file),
                    &container,
                    &mut losses,
                )
                .unwrap();
                assert_eq!(streams.len(), 1);
                assert!(
                    losses.iter().any(|loss| {
                        loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                            && loss.message.contains("overlapping indexed NX members")
                    }),
                    "losses={losses:?}"
                );
            },
        );
    }
}

#[test]
fn supplemental_members_cannot_enclose_an_indexed_member() {
    let inner_bytes = primary_point_stream();
    let inner = zlib_compress(&inner_bytes);
    let mut inner_header = 0x8000_0000_u32.to_le_bytes().to_vec();
    inner_header.extend_from_slice(&u32::try_from(inner.len()).unwrap().to_le_bytes());
    let mut outer_bytes = primary_point_stream();
    outer_bytes.extend_from_slice(&inner_header);
    outer_bytes.extend_from_slice(&inner);
    let outer = zlib_compress_at_level(&outer_bytes, 0);
    let inner_wrapper = find(&outer, &inner_header).unwrap();
    let mut payload = [0; 24].to_vec();
    for (at, word) in [
        (0, u32::try_from(24 + inner_wrapper).unwrap()),
        (12, 1),
        (16, 1),
        (20, 24),
    ] {
        payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    payload.extend_from_slice(&outer);
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    let streams = extract_streams(&file);
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].inflated, inner_bytes);
    assert_eq!(streams[0].consumed, u64::try_from(inner.len()).unwrap());
}

/// A part whose one indexed member sits behind a `0xc000_0000` wrapper header.
fn c0_wrapper_prt(fixed_len: usize, code: u32, version: u16, member: &[u8]) -> Vec<u8> {
    let length = u32::try_from(member.len()).unwrap();
    let mut header = [0].repeat(fixed_len);
    header[..4].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
    header[4..8].copy_from_slice(&length.to_le_bytes());
    header[8..12].copy_from_slice(&code.to_le_bytes());
    header[12..14].copy_from_slice(&version.to_le_bytes());
    if fixed_len == 45 {
        header[14..18].copy_from_slice(&length.to_le_bytes());
    }
    header.extend_from_slice(&[0; 4]);
    prt_with_named_payloads(&[(
        "/Root/UG_PART/UG_PART",
        indexed_member_payload(&header, member),
    )])
}

#[test]
fn unresolved_index_targets_do_not_address_nearby_structural_members() {
    let expanded = primary_point_stream();
    let member = zlib_compress(&expanded);
    for (fixed_len, code, version) in [(33, 37_u32, 4_u16), (45, 45, 5)] {
        let file = c0_wrapper_prt(fixed_len, code, version, &member);
        let container =
            crate::test_support::with_decode_context(|_ctx| container::scan_bytes(file.clone()))
                .unwrap();
        let wrapper = container.segment_stream_wrappers().next().unwrap();
        let streams = extract_streams(&file);
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].file_offset, wrapper.zlib_offset + 4);
        assert_eq!(streams[0].inflated, expanded);
    }
}

#[test]
fn indexed_member_length_must_equal_the_checksum_validated_extent() {
    let member = zlib_compress(b"an indexed preview with a declared compressed extent");
    for (marker, fixed_len, code, version) in [
        (0x8000_0000_u32, 8, 0_u32, 0_u16),
        (0xa000_0000, 16, 0, 0),
        (0xc000_0000, 33, 37, 4),
        (0xc000_0000, 45, 45, 5),
    ] {
        for declared_len in [member.len() - 1, member.len() + 1] {
            let length = u32::try_from(declared_len).unwrap().to_le_bytes();
            let mut header = [0].repeat(fixed_len);
            header[..4].copy_from_slice(&marker.to_le_bytes());
            header[4..8].copy_from_slice(&length);
            if fixed_len == 16 {
                header[8..12].copy_from_slice(&length);
            } else if fixed_len >= 33 {
                header[8..12].copy_from_slice(&code.to_le_bytes());
                header[12..14].copy_from_slice(&version.to_le_bytes());
                if fixed_len == 45 {
                    header[14..18].copy_from_slice(&length);
                }
            }
            let mut payload = indexed_member_payload(&header, &member);
            payload.push(0);
            let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
            cadmpeg_core::decode::test_support::with_decode_context_over(
                &file,
                |_| {},
                |ctx| {
                    let container = container::scan_bytes(file.clone()).unwrap();
                    let root = cadmpeg_core::decode::View::over_retained(&file);
                    let mut losses = Vec::new();
                    let streams =
                        parasolid::extract_streams(ctx, root, &container, &mut losses).unwrap();
                    assert_eq!(streams.len(), 1);
                    let expected_reason = if declared_len < member.len() {
                        "invalid indexed zlib member"
                    } else {
                        "differs from its wrapper"
                    };
                    assert!(
                        losses.iter().any(|loss| {
                            loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                                && loss.message.contains(expected_reason)
                        }),
                        "losses={losses:?}"
                    );
                },
            );
        }
    }
}

#[test]
fn indexed_wrapper_headers_reject_inconsistent_lengths_versions_and_truncation() {
    let member = zlib_compress(b"indexed member");
    let member_len = u32::try_from(member.len()).unwrap();
    let mut a0 = [0; 16].to_vec();
    a0[..4].copy_from_slice(&0xa000_0000_u32.to_le_bytes());
    a0[4..8].copy_from_slice(&member_len.to_le_bytes());
    a0[8..12].copy_from_slice(&member_len.to_le_bytes());
    let mut c0 = [0; 45].to_vec();
    c0[..4].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
    c0[4..8].copy_from_slice(&member_len.to_le_bytes());
    c0[8..12].copy_from_slice(&45_u32.to_le_bytes());
    c0[12..14].copy_from_slice(&5_u16.to_le_bytes());
    c0[14..18].copy_from_slice(&member_len.to_le_bytes());
    let mut c0_33 = [0; 33].to_vec();
    c0_33[..4].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
    c0_33[4..8].copy_from_slice(&member_len.to_le_bytes());
    c0_33[8..12].copy_from_slice(&37_u32.to_le_bytes());
    c0_33[12..14].copy_from_slice(&4_u16.to_le_bytes());
    for (valid, bad_offsets) in [
        (&a0, &[8, 12][..]),
        (&c0, &[8, 12, 14][..]),
        (&c0_33, &[8, 12, 14][..]),
    ] {
        for &offset in bad_offsets {
            let mut header = valid.clone();
            header[offset] ^= 1;
            let file = prt_with_named_payloads(&[(
                "/Root/UG_PART/UG_PART",
                indexed_member_payload(&header, &member),
            )]);
            let container =
                crate::test_support::with_decode_context(|_ctx| container::scan_bytes(file))
                    .unwrap();
            assert_eq!(container.segment_stream_wrappers().count(), 0);
        }
        for end in 0..valid.len() {
            let file = prt_with_named_payloads(&[(
                "/Root/UG_PART/UG_PART",
                indexed_member_payload(&valid[..end], &[]),
            )]);
            let container =
                crate::test_support::with_decode_context(|_ctx| container::scan_bytes(file))
                    .unwrap();
            assert_eq!(container.segment_stream_wrappers().count(), 0);
        }
    }
}

#[test]
fn extraction_falls_back_to_unindexed_primary_geometry_when_index_has_no_parasolid() {
    let decoy = zlib_compress(
        b"PS\0\0 (partition) SCH_DECOY_1_9999 unindexed text without structural records",
    );
    let real = zlib_compress(&primary_point_stream());
    let indexed_preview = zlib_compress(b"preview payload");
    let payload = indexed_wrapper_payload(&[&decoy, &real], &indexed_preview);

    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    let streams = extract_streams(&file);

    assert_eq!(streams.len(), 2);
    assert!(streams.iter().any(|stream| {
        stream.kind() == StreamKind::Partition
            && stream.schema_token() == Some(&token("SCH_TEST_13006"))
    }));
    assert!(streams
        .iter()
        .all(|stream| { stream.schema_token() != Some(&token("SCH_DECOY_1_9999")) }));
}

#[test]
fn unindexed_primary_candidates_require_schema_owned_records() {
    crate::test_support::with_decode_context(|_ctx| {
        let bytes = primary_point_stream();
        assert!(super::structural_stream_candidate(StreamKind::Partition, &bytes).unwrap());
        let mut unknown = bytes.clone();
        let version = find(&unknown, b"13006").unwrap();
        unknown[version..version + 5].copy_from_slice(b"99999");
        assert!(!super::structural_stream_candidate(StreamKind::Partition, &unknown).unwrap());
        let point = find(&bytes, &[0, 29]).unwrap();
        assert!(
            !super::structural_stream_candidate(StreamKind::Partition, &bytes[..point + 39])
                .unwrap()
        );
    });
}

#[test]
fn structural_entity_references_do_not_own_value_records() {
    let mut bytes = vec![0, 0x51];
    push_fields(&mut bytes, "u32be:1 u16be:10 u32be:2 u16be:0x21");
    for reference in 3..=8_u16 {
        bytes.extend_from_slice(&reference.to_be_bytes());
    }
    bytes.extend_from_slice(&[0xaa, 0xbb]);
    let value_offset = bytes.len();
    push_fields(&mut bytes, "00 62 u32be:2 u16be:3");
    bytes.extend_from_slice(&[0, b'N', 0, b'X']);
    let owned = cadmpeg_parasolid::xt::attribute::referenced_value_record_offsets(&bytes);
    assert!(!owned.contains(&value_offset));
    let references = cadmpeg_parasolid::xt::attribute::referenced_value_xmts(
        &bytes,
        cadmpeg_parasolid::xt::attribute::terminated_nodes(&bytes).as_ref(),
    );
    assert!(!references.contains(&3));
    assert!(references.contains(&8));
    bytes[24..26].copy_from_slice(&3_u16.to_be_bytes());
    let owned = cadmpeg_parasolid::xt::attribute::referenced_value_record_offsets(&bytes);
    assert!(owned.contains(&value_offset));
}

#[test]
fn unresolved_index_targets_do_not_probe_for_nonstructural_members() {
    let member = zlib_compress(b"PS\0\0 (partition) SCH_DECOY text without owned records");
    for (fixed_len, code, version) in [(33, 37_u32, 4_u16), (45, 45, 5)] {
        let file = c0_wrapper_prt(fixed_len, code, version, &member);
        let container =
            crate::test_support::with_decode_context(|_ctx| container::scan_bytes(file.clone()))
                .unwrap();
        assert_eq!(container.segment_stream_wrappers().count(), 1);
        assert!(extract_streams(&file).is_empty(), "fixed_len={fixed_len}");
    }
}

#[test]
fn overlapping_attribute_identifiers_are_rejected_in_one_pass() {
    let header = b"PS\0\0 (partition) SCH_TEST_1_9999";
    let first = header.len();
    let mut stream = b".".repeat(1 << 18);
    stream[..first].copy_from_slice(header);
    for offset in (first..stream.len() - 8).step_by(16) {
        let name_len = u32::try_from(stream.len() - offset - 8).unwrap();
        stream[offset..offset + 2].copy_from_slice(&[0x00, 0x4f]);
        stream[offset + 2..offset + 6].copy_from_slice(&name_len.to_be_bytes());
        stream[offset + 6..offset + 8].copy_from_slice(&2_u16.to_be_bytes());
    }
    push_fields(&mut stream, "00 4f u32be:5 u16be:10");
    stream.extend_from_slice(b"CLASS");
    push_fields(
        &mut stream,
        "00 50 u32be:2 u16be:20 u16be:1 u16be:10 u32be:8000 00*8 u16be:1 00 01 00 00 01 00 00 \
             00 00 00 00 00 01 00 02 03 00 4f",
    );
    let definitions = attribute_facts(&stream).unwrap().classes;
    assert_eq!(definitions.len(), 1);
    assert_eq!(definitions[0].name.as_str(), "CLASS");

    let file = crate::test_support::test_prt::prt_with_partition(&stream);
    let result = decode_prt(file);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::NxLossCode::SourceScanBounded.kind()));
}

fn text_header(terminator_tail: &[u8]) -> Vec<u8> {
    let mut bytes = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz****\n".to_vec();
    bytes.extend_from_slice(b"**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789****\n");
    bytes.extend_from_slice(b"**PART1;\nFORMAT=binary;\nGUISE=partition;\n**PART2;\n");
    bytes.extend_from_slice(b"SCH=SCH_1_13006;\n**PART3;\n**END_OF_HEADER");
    bytes.extend_from_slice(terminator_tail);
    bytes
}

#[test]
fn legacy_text_wrapped_sections_inflate_their_zlib_members() {
    let stream = partition_stream();
    let member = zlib_compress(&stream);
    let mut bytes = b"\x0d\x01UGII  4".to_vec();
    bytes.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    bytes.extend(text_header(b"*****\n+"));
    let first = bytes.len();
    bytes.extend_from_slice(&member);
    bytes.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    bytes.extend(text_header(b"**\n"));
    let second = bytes.len();
    bytes.extend_from_slice(&member);
    bytes.extend(text_header(b" not a terminator line\n"));
    bytes.extend_from_slice(&member);

    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&bytes);

            let streams = super::extract_legacy_streams(ctx, root, &mut Vec::new()).unwrap();

            assert_eq!(streams.len(), 2);
            assert_eq!(streams[0].file_offset, first);
            assert_eq!(streams[1].file_offset, second);
            for extracted in &streams {
                assert_eq!(extracted.inflated, stream);
                assert_eq!(extracted.kind(), StreamKind::Partition);
                assert_eq!(
                    extracted.consumed,
                    u64::try_from(member.len()).expect("fixture length fits u64")
                );
            }
        },
    );
}

fn extract_legacy(bytes: &[u8]) -> Vec<super::Stream> {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(bytes);
            super::extract_legacy_streams(ctx, root, &mut Vec::new()).unwrap()
        },
    )
}

#[test]
fn legacy_clear_sections_leave_text_wrapped_sections_unread() {
    let description = b": TRANSMIT FILE (partition)";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend(text_header(b"\n+"));
    bytes.extend(zlib_compress(&partition_stream()));

    let streams = extract_legacy(&bytes);

    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].file_offset, 0);
    assert!(!streams[0].compressed);
}

#[test]
fn text_wrapped_terminators_without_a_complete_member_are_skipped() {
    let stream = partition_stream();
    let mut bytes = text_header(b"*\n+");
    bytes.extend_from_slice(b"\x78\x01not deflate data");
    bytes.extend(text_header(b"*\n+abc"));
    bytes.extend(text_header(b"*\n"));
    let member = bytes.len();
    bytes.extend(zlib_compress(&stream));

    let streams = extract_legacy(&bytes);

    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].file_offset, member);
    assert!(streams[0].compressed);
    assert_eq!(streams[0].inflated, stream);
}

#[test]
fn text_wrapped_search_resumes_after_each_member() {
    let mut inner = text_header(b"\n");
    inner.extend(zlib_compress(&partition_stream()));
    let mut bytes = text_header(b"\n");
    let member = bytes.len();
    bytes.extend(zlib_compress_at_level(&inner, 0));

    let streams = extract_legacy(&bytes);

    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].file_offset, member);
    assert_eq!(streams[0].inflated, inner);
}

#[test]
fn legacy_mesh_file_joins_the_body_stream_before_it() {
    let partition = transmit_header_of(
        b": TRANSMIT FILE (partition) created by test",
        b"SCH_999_13006",
        None,
    );
    let mesh = transmit_header_of(b": MESH FILE created by test", b"SCH_999_13006", None);
    let mut clear = partition.clone();
    clear.extend_from_slice(&mesh);
    let streams = extract_legacy(&clear);
    assert_eq!(streams.len(), 1, "clear legacy mesh should attach to body");
    assert_eq!(streams[0].mesh_file.as_deref(), Some(mesh.as_slice()));

    let mut zpartition = partition;
    zpartition.extend_from_slice(&[0u8; 64]);
    let mut zmesh = mesh;
    zmesh.extend_from_slice(&[0u8; 64]);
    let mut compressed = zlib_compress_at_level(&zpartition, 6);
    compressed.extend_from_slice(&zlib_compress_at_level(&zmesh, 6));
    assert!(
        find(&compressed, b"PS\x00\x00").is_none(),
        "test fixture must actually compress the headers"
    );
    let streams = extract_legacy(&compressed);
    assert_eq!(
        streams.len(),
        1,
        "NX 9 zlib legacy mesh should attach to body"
    );
    assert!(
        streams[0].compressed,
        "NX 9 zlib legacy mesh test must hit the zlib path"
    );
    assert_eq!(streams[0].mesh_file.as_deref(), Some(zmesh.as_slice()));
}

#[test]
fn legacy_clear_stream_respects_retained_memory_ceiling() {
    let mut bytes = transmit_header_of(
        b": TRANSMIT FILE (partition) created by test",
        b"SCH_999_13006",
        None,
    );
    bytes.extend_from_slice(&[0u8; 256]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &bytes,
        |policy| policy.limits.max_retained_bytes = 64,
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&bytes);
            let result = super::extract_legacy_streams(ctx, root, &mut Vec::new());
            assert!(
                matches!(result, Err(cadmpeg_core::CodecError::ResourceLimit(_))),
                "expected ResourceLimit, got {:?}",
                result.map(|s| s.len())
            );
        },
    );
}

#[test]
fn corrupt_indexed_zlib_member_rejects_directory_without_refusing_file() {
    let good = zlib_compress(&primary_point_stream());
    let bad_plain = crate::test_support::test_bytes::transmit_preamble(
        ": TRANSMIT FILE (deltas) created by bad indexed member",
        "SCH_BAD_1_13006",
    );
    let mut bad = zlib_compress(&bad_plain);
    *bad.last_mut().expect("zlib integrity trailer") ^= 0x01;
    let mut payload = [0u8; 24].to_vec();
    for (at, word) in [(12, 1_u32), (16, 1), (20, 24)] {
        payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    let first_wrapper = payload.len();
    payload.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(good.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&good);
    let second_wrapper = payload.len();
    payload.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(bad.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&bad);
    payload[0..4].copy_from_slice(&u32::try_from(first_wrapper).unwrap().to_le_bytes());
    payload[4..8].copy_from_slice(&u32::try_from(second_wrapper).unwrap().to_le_bytes());
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                root,
            )
            .expect("corrupt indexed member must not refuse the whole file");
            assert!(
                decoded
                    .source_fidelity
                    .retained_record("nx:container:parasolid#0")
                    .is_some(),
                "good stream must be retained"
            );
            assert!(
                decoded
                    .body
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains("indexed")),
                "losses must report rejected indexed member: {:?}",
                decoded.body.losses
            );
        },
    );
}

#[test]
fn strict_indexed_wrapper_without_zlib_header_reports_loss() {
    let good = zlib_compress(&primary_point_stream());
    let mut bad = zlib_compress(&primary_point_stream());
    bad[0] ^= 0xff;
    bad[1] ^= 0xff;
    let make_c0 = |len: usize| {
        let mut h = [0u8; 33].to_vec();
        h[..4].copy_from_slice(&0xc000_0000_u32.to_le_bytes());
        h[4..8].copy_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
        h[8..12].copy_from_slice(&37_u32.to_le_bytes());
        h[12..14].copy_from_slice(&4_u16.to_le_bytes());
        h
    };
    let mut payload = [0u8; 24].to_vec();
    for (at, word) in [(12, 1_u32), (16, 1), (20, 24)] {
        payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    let first_wrapper = payload.len();
    payload.extend_from_slice(&make_c0(good.len()));
    payload.extend_from_slice(&good);
    let second_wrapper = payload.len();
    payload.extend_from_slice(&make_c0(bad.len()));
    payload.extend_from_slice(&bad);
    payload[0..4].copy_from_slice(&u32::try_from(first_wrapper).unwrap().to_le_bytes());
    payload[4..8].copy_from_slice(&u32::try_from(second_wrapper).unwrap().to_le_bytes());
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                root,
            )
            .expect("decode should succeed");
            assert!(decoded
                .source_fidelity
                .retained_record("nx:container:parasolid#0")
                .is_some());
            assert!(
                decoded.body.losses.iter().any(|loss| {
                    loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                        && loss.message.contains("wrapper")
                }),
                "strict wrapper without zlib header must report a loss: {:?}",
                decoded.body.losses
            );
        },
    );
}

#[test]
fn blind_zlib_probe_is_bounded_and_reports_source_scan_bounded() {
    // Each 7-byte motif is a valid zlib header followed by a valid non-final
    // stored block wrapping the next 2-byte header, so every candidate reads
    // through the rest of the payload (40 * 41 / 2 * 7 = 5740 > 16 * 280).
    let mut payload = Vec::new();
    for _ in 0..40 {
        payload.extend_from_slice(&[0x78, 0x01, 0x00, 0x02, 0x00, 0xfd, 0xff]);
    }
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let container = container::scan_bytes(file.clone()).unwrap();
            let mut losses = Vec::new();
            let streams = parasolid::extract_streams(ctx, root, &container, &mut losses).unwrap();
            assert!(streams.is_empty());
            assert!(
                losses
                    .iter()
                    .any(|loss| loss.code == crate::loss::NxLossCode::SourceScanBounded.kind()),
                "crafted quadratic zlib probe must report SourceScanBounded: {losses:?}"
            );
        },
    );
}

#[test]
fn multi_mib_incompressible_payload_finds_trailing_stream_without_capping() {
    // Deterministic xorshift64 incompressible prefix (~3 MiB) followed by a real
    // compressed Parasolid stream.
    let prefix_len = 3 * 1024 * 1024;
    let mut payload = Vec::new();
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for _ in 0..prefix_len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        payload.push(u8::try_from(state & 0xff).unwrap());
    }
    let real = primary_point_stream();
    payload.extend_from_slice(&zlib_compress(&real));
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let container = container::scan_bytes(file.clone()).unwrap();
            let mut losses = Vec::new();
            let streams = parasolid::extract_streams(ctx, root, &container, &mut losses).unwrap();
            assert!(
                !losses
                    .iter()
                    .any(|loss| loss.code == crate::loss::NxLossCode::SourceScanBounded.kind()),
                "sound multi-MiB payload must not trip probe cap: {losses:?}"
            );
            assert!(
                streams.iter().any(|stream| stream.inflated == real),
                "trailing Parasolid stream must be recovered"
            );
        },
    );
}

#[test]
fn damaged_text_wrapped_legacy_section_reports_loss() {
    let stream = partition_stream();
    let good = zlib_compress(&stream);
    let mut bad = good.clone();
    *bad.last_mut().expect("zlib integrity trailer") ^= 0x01;
    let mut payload = b"\x0d\x01UGII  4".to_vec();
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    payload.extend(text_header(b"*****\n+"));
    payload.extend_from_slice(&good);
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    payload.extend(text_header(b"**\n"));
    payload.extend_from_slice(&bad);
    let file = crate::test_support::test_cfb::legacy_cfb_with_ug_payload(&payload);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                root,
            )
            .expect("decode should succeed");
            assert!(decoded
                .source_fidelity
                .retained_record("nx:container:parasolid#0")
                .is_some());
            assert!(
                decoded
                    .body
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains("text-wrapped")),
                "damaged text-wrapped section must report a loss: {:?}",
                decoded.body.losses
            );
        },
    );
}

#[test]
fn indexed_zlib_member_per_expand_refusal_keeps_valid_sibling_stream() {
    let good_plain = primary_point_stream();
    let good = zlib_compress(&good_plain);
    let mut oversized_plain = good_plain.clone();
    oversized_plain.extend_from_slice(&[0u8; 4096]);
    let oversized = zlib_compress(&oversized_plain);
    let cap = u64::try_from(good_plain.len() + 64).unwrap();

    let mut payload = [0u8; 24].to_vec();
    for (at, word) in [(12, 1_u32), (16, 1), (20, 24)] {
        payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    let first_wrapper = payload.len();
    payload.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(oversized.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&oversized);
    let second_wrapper = payload.len();
    payload.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(good.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&good);
    payload[0..4].copy_from_slice(&u32::try_from(first_wrapper).unwrap().to_le_bytes());
    payload[4..8].copy_from_slice(&u32::try_from(second_wrapper).unwrap().to_le_bytes());
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |policy| {
            policy.limits.max_decompressed_bytes_per_expand = cap;
        },
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let container = crate::container::scan_bytes(root.window()).expect("container");
            let mut losses = Vec::new();
            let streams = parasolid::extract_streams(ctx, root, &container, &mut losses)
                .expect("per-expand refusal must isolate only the oversized member");
            assert_eq!(streams.len(), 1);
            assert_eq!(streams[0].inflated, good_plain);
            assert!(ctx.resource_refusal().is_none());
            assert!(
                losses
                    .iter()
                    .any(|loss| loss.code == crate::loss::NxLossCode::SourceScanBounded.kind()),
                "expected SourceScanBounded loss: {losses:?}"
            );
        },
    );
}

#[test]
fn blind_zlib_scan_per_expand_refusal_keeps_valid_sibling_stream() {
    let good_plain = primary_point_stream();
    let good = zlib_compress(&good_plain);
    let mut oversized_plain = good_plain.clone();
    oversized_plain.extend_from_slice(&[0u8; 4096]);
    let oversized = zlib_compress(&oversized_plain);
    let cap = u64::try_from(good_plain.len() + 64).unwrap();

    let mut payload = oversized;
    payload.extend_from_slice(&[0u8; 8]);
    payload.extend_from_slice(&good);
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |policy| {
            policy.limits.max_decompressed_bytes_per_expand = cap;
        },
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let container = crate::container::scan_bytes(root.window()).expect("container");
            let mut losses = Vec::new();
            let streams = parasolid::extract_streams(ctx, root, &container, &mut losses)
                .expect("per-expand refusal in blind scan must not abort valid siblings");
            assert!(streams.iter().any(|stream| stream.inflated == good_plain));
            assert!(ctx.resource_refusal().is_none());
            assert!(
                losses
                    .iter()
                    .any(|loss| loss.code == crate::loss::NxLossCode::SourceScanBounded.kind()),
                "expected SourceScanBounded loss: {losses:?}"
            );
        },
    );
}

#[test]
fn text_wrapped_legacy_per_expand_refusal_keeps_valid_sibling_stream() {
    let good_plain = partition_stream();
    let good = zlib_compress(&good_plain);
    let mut oversized_plain = good_plain.clone();
    oversized_plain.extend_from_slice(&[0u8; 4096]);
    let oversized = zlib_compress(&oversized_plain);
    let cap = u64::try_from(good_plain.len() + 64).unwrap();

    let mut payload = b"\x0d\x01UGII  4".to_vec();
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    payload.extend(text_header(b"*****\n+"));
    payload.extend_from_slice(&oversized);
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    payload.extend(text_header(b"**\n"));
    payload.extend_from_slice(&good);
    let file = crate::test_support::test_cfb::legacy_cfb_with_ug_payload(&payload);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |policy| {
            policy.limits.max_decompressed_bytes_per_expand = cap;
        },
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let decoded = crate::decode::decode(
                ctx,
                cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
                root,
            )
            .expect("per-expand refusal in text-wrapped legacy section must keep sibling");
            assert!(decoded
                .source_fidelity
                .retained_record("nx:container:parasolid#0")
                .is_some());
            assert!(ctx.resource_refusal().is_none());
            assert!(decoded
                .body
                .losses
                .iter()
                .any(|loss| loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()));
        },
    );
}

#[test]
fn indexed_zlib_total_decompression_refusal_still_fuses_session() {
    let good_plain = primary_point_stream();
    let good = zlib_compress(&good_plain);
    let mut payload = [0u8; 24].to_vec();
    for (at, word) in [(12, 1_u32), (16, 1), (20, 24)] {
        payload[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    let first_wrapper = payload.len();
    payload.extend_from_slice(&0x8000_0000_u32.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(good.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&good);
    payload[0..4].copy_from_slice(&u32::try_from(first_wrapper).unwrap().to_le_bytes());
    let file = prt_with_named_payloads(&[("/Root/UG_PART/UG_PART", payload)]);
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &file,
        |policy| {
            policy.limits.max_decompressed_bytes_total = 32;
        },
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(&file);
            let container = crate::container::scan_bytes(root.window()).expect("container");
            let err = parasolid::extract_streams(ctx, root, &container, &mut Vec::new())
                .expect_err("total decompression refusal must remain session-fatal");
            assert!(matches!(
                err,
                cadmpeg_core::CodecError::ResourceLimit(limit)
                    if limit.scope == cadmpeg_core::decode::LimitScope::Session
                        && limit.dimension == cadmpeg_core::decode::ResourceDimension::DecompressedBytes
            ));
        },
    );
}
