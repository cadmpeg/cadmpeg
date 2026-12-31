// SPDX-License-Identifier: Apache-2.0
//! Parasolid stream split, header, and mesh-polyline tests.

use cadmpeg_test_support::bytes::push_fields;
use std::io::Write as _;

use crate::test_support::parasolid::parasolid_payload;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_parasolid::stream::DescriptionKind;
use cadmpeg_parasolid::test_support::parasolid::world_point;
use flate2::{write::ZlibEncoder, Compression};

fn zlib_member(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).expect("write zlib frame");
    encoder.finish().expect("finish zlib frame")
}

fn chained_payload(sections: &[Vec<Vec<u8>>]) -> (Vec<u8>, Vec<usize>) {
    let mut payload = Vec::new();
    let mut offsets = Vec::new();
    for frames in sections {
        let mut section = WRAPPED_MAGIC.to_vec();
        for frame in frames {
            let member = zlib_member(frame);
            section.extend_from_slice(&u32::try_from(frame.len()).unwrap().to_le_bytes());
            section.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
            section.extend_from_slice(&member);
        }
        section.extend_from_slice(&[0; 8]);
        offsets.push(payload.len());
        payload.extend_from_slice(&u32::try_from(section.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&section);
    }
    (payload, offsets)
}

const WRAPPED_MAGIC: [u8; 16] = [
    0x23, 0x1d, 0xd5, 0x71, 0xda, 0x81, 0x48, 0xa2, 0xa8, 0x58, 0x98, 0xb2, 0x1b, 0x89, 0xef, 0x99,
];

/// The wrapped frame that stores `stream` as the zlib member `member`.
fn wrapped_frame(stream: &[u8], member: &[u8]) -> Vec<u8> {
    let mut frame = WRAPPED_MAGIC.to_vec();
    frame.extend_from_slice(&u32::try_from(stream.len()).unwrap().to_le_bytes());
    frame.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
    frame.extend_from_slice(member);
    frame
}

fn length_prefixed(section: &[u8]) -> Vec<u8> {
    let mut payload = u32::try_from(section.len()).unwrap().to_le_bytes().to_vec();
    payload.extend_from_slice(section);
    payload
}

#[test]
fn inner_parasolid_frame_refuses_before_expansion_exceeds_per_expand_limit() {
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let member = zlib_member(&stream);
    let payload = wrapped_frame(&stream, &member);

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand =
        cadmpeg_core::decode::u64_from_index(stream.len()) - 1;
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let error = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap_err();
    let CodecError::ResourceLimit(limit) = error else {
        panic!("expected per-expansion resource refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
    assert_eq!(
        limit.limit,
        cadmpeg_core::decode::u64_from_index(stream.len()) - 1
    );
    assert_eq!(limit.used, 0);

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].payload, stream);
}

#[test]
fn declared_frame_above_local_cap_is_skipped_without_allocation() {
    let member = zlib_member(b"x");
    let declared = 512_u32 * 1024 * 1024 + 1;
    let mut payload = WRAPPED_MAGIC.to_vec();
    payload.extend_from_slice(&declared.to_le_bytes());
    payload.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(&member);

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let frame = super::ZlibFrame::at(&payload, WRAPPED_MAGIC.len()).unwrap();
    let (result, allocations) = crate::test_support::allocation::count_allocations(|| {
        super::inflate_kernel_frame(&ctx, &payload, &frame)
    });
    assert!(result.unwrap().is_none());
    assert_eq!(allocations, 0);
    assert!(
        crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
            .unwrap()
            .streams
            .is_empty()
    );
    assert!(ctx.finish_session().is_ok());
}

/// A payload with an unusable wrapper magic, `junk` zlib-header byte pairs
/// that do not inflate, and one zlib member holding a Parasolid stream.
fn zlib_probe_payload(stream: &[u8], junk: usize) -> Vec<u8> {
    let mut payload = vec![0; 100];
    payload.extend_from_slice(&WRAPPED_MAGIC);
    payload.extend_from_slice(&[0; 8]);
    for _ in 0..junk {
        payload.extend_from_slice(&[0x78, 0x9c]);
    }
    payload.extend_from_slice(&zlib_member(stream));
    payload
}

#[test]
fn zlib_probe_work_cap_ends_the_probe_without_fusing_the_session() {
    let mut stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    stream.extend([0; 512]);
    let within = zlib_probe_payload(&stream, 4);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let streams = crate::parasolid::extract_streams_with_offsets(&within, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].payload, stream);

    let cheap_decoys = zlib_probe_payload(&stream, 200);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let found = crate::parasolid::extract_streams_with_offsets(&cheap_decoys, &ctx).unwrap();
    assert!(!found.probe_capped);
    assert_eq!(found.streams.len(), 1);
    assert_eq!(found.streams[0].payload, stream);
    assert!(ctx.finish_session().is_ok());

    let beyond = crate::test_support::parasolid::legacy_quadratic_probe_payload();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let capped = crate::parasolid::extract_streams_with_offsets(&beyond, &ctx).unwrap();
    assert!(capped.probe_capped);
    assert!(capped.streams.is_empty());
    assert!(ctx.finish_session().is_ok());
}

#[test]
fn chained_parasolid_frames_refuse_cumulative_expansion_limit() {
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let split = stream.len() / 2;
    let (payload, _) = chained_payload(&[vec![stream[..split].to_vec(), stream[split..].to_vec()]]);
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total =
        cadmpeg_core::decode::u64_from_index(stream.len()) - 1;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let error = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap_err();
    let CodecError::ResourceLimit(limit) = error else {
        panic!("expected cumulative expansion refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
    assert_eq!(
        limit.limit,
        cadmpeg_core::decode::u64_from_index(stream.len()) - 1
    );
    assert!(limit.used > 0);
}

#[test]
fn chained_parasolid_concatenation_refuses_retained_limit() {
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let split = stream.len() / 2;
    let (payload, _) = chained_payload(&[vec![stream[..split].to_vec(), stream[split..].to_vec()]]);
    let error = cadmpeg_test_support::refusal::resource_limit_at(
        cadmpeg_core::decode::ResourceDimension::RetainedBytes,
        "retain concatenated Parasolid stream",
        |cap| {
            let mut policy = DecodePolicy::service();
            policy.limits.max_retained_bytes = cap;
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).expect("root");
            crate::parasolid::extract_streams_with_offsets(&payload, &ctx).map(|_| ())
        },
    );
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::RetainedBytes
            && limit.operation == "retain concatenated Parasolid stream"));

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).expect("root");
    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .expect("extract streams with offsets")
        .streams;
    assert_eq!(streams[0].payload, stream);
}

#[test]
fn legacy_zlib_probe_keeps_a_stream_behind_cheap_decoys() {
    use crate::parasolid::PROBE_WORK_PER_PAYLOAD_BYTE;
    use crate::test_support::parasolid::legacy_probe_payload;

    let stream = parasolid_with_body("partition body", "SCH_SW_33103_11000", &vec![0x31; 5000]);
    let payload = legacy_probe_payload(&stream, PROBE_WORK_PER_PAYLOAD_BYTE + 1);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert!(!extracted.probe_capped);
    assert_eq!(extracted.streams.len(), 1);
    assert_eq!(extracted.streams[0].payload, stream);
}

#[test]
fn legacy_zlib_probe_reports_its_work_cap() {
    use crate::test_support::parasolid::legacy_quadratic_probe_payload;

    let payload = legacy_quadratic_probe_payload();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert!(extracted.probe_capped);
    assert!(extracted.streams.is_empty());
}

#[test]
fn legacy_zlib_candidate_is_extracted() {
    let stream = parasolid_with_body("partition body", "SCH_SW_33103_11000", &vec![0x31; 5000]);
    let member = zlib_member(&stream);
    let mut payload = b"abcdefgh".to_vec();
    payload.extend_from_slice(&WRAPPED_MAGIC);
    payload.extend_from_slice(&member);
    assert!(!payload.windows(4).any(|window| window == b"PS\0\0"));
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].payload, stream);
}

#[test]
fn legacy_zlib_candidate_refuses_expansion_limit() {
    let stream = parasolid_with_body("partition body", "SCH_SW_33103_11000", &vec![0x31; 5000]);
    let member = zlib_member(&stream);
    let mut payload = b"abcdefgh".to_vec();
    payload.extend_from_slice(&WRAPPED_MAGIC);
    payload.extend_from_slice(&member);
    assert!(!payload.windows(4).any(|window| window == b"PS\0\0"));
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand =
        cadmpeg_core::decode::u64_from_index(stream.len()) - 1;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &policy).unwrap();
    let error = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap_err();
    let CodecError::ResourceLimit(limit) = error else {
        panic!("expected candidate expansion refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::DecompressedBytes);
    assert_eq!(
        limit.limit,
        cadmpeg_core::decode::u64_from_index(stream.len()) - 1
    );
}

#[test]
fn parasolid_header_preserves_lossy_description_decoding() {
    let mut stream = parasolid_payload("partition", "SCH_SW_33103_11000");
    stream[6] = 0xff;
    let header = crate::parasolid::stream_header(&stream).unwrap().unwrap();
    assert_eq!(header.description, "�artition");
}

#[test]
fn parasolid_extracts_every_direct_stream_in_block() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut payload = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    payload.extend(parasolid_with_body(
        "deltas body",
        "SCH_SW_33103_11000",
        &world_point(60, [2.0, 0.0, 0.0]),
    ));
    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 2);
    assert!(streams[0].header.description.contains("partition"));
    assert!(streams[1].header.description.contains("deltas"));
}

#[test]
fn parasolid_reassembles_chained_sections_before_header_parsing() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let partition = parasolid_with_body("partition body", "SCH_SW_33103_11000", &vec![0x31; 5000]);
    let deltas = parasolid_with_body("deltas body", "SCH_SW_33103_11000", &vec![0x42; 3000]);
    let partition_split = 7;
    let deltas_split = 19;
    let (payload, offsets) = chained_payload(&[
        vec![
            partition[..partition_split].to_vec(),
            partition[partition_split..].to_vec(),
        ],
        vec![
            deltas[..deltas_split].to_vec(),
            deltas[deltas_split..].to_vec(),
        ],
    ]);

    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 2);
    assert_eq!(streams[0].offset, offsets[0]);
    assert_eq!(streams[0].payload, partition);
    assert_eq!(streams[1].offset, offsets[1]);
    assert_eq!(streams[1].payload, deltas);
}

#[test]
fn parasolid_reassembles_the_degenerate_one_frame_wrapper() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let member = zlib_member(&stream);
    let mut payload = wrapped_frame(&stream, &member);
    payload.extend_from_slice(b"trailer!");

    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].offset, 0);
    assert_eq!(streams[0].payload, stream);
}

#[test]
fn wrapped_member_requires_the_parasolid_header_at_byte_zero() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut stream = b"prefix".to_vec();
    stream.extend(parasolid_payload("partition body", "SCH_SW_33103_11000"));
    let member = zlib_member(&stream);
    let payload = wrapped_frame(&stream, &member);

    assert!(
        crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
            .unwrap()
            .streams
            .is_empty()
    );
}

#[test]
fn a_malformed_chained_continuation_keeps_the_frames_before_it() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let member = zlib_member(&stream);
    let mut section = wrapped_frame(&stream, &member);
    section.extend_from_slice(b"bad");
    let payload = length_prefixed(&section);

    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    let [read] = extracted.streams.as_slice() else {
        panic!("one stream: {:?}", extracted.streams.len());
    };
    assert_eq!(read.payload, stream);
    let cut = payload.len() - 3..payload.len();
    assert_eq!(extracted.unread, [cut]);
}

#[test]
fn a_second_chained_frame_that_does_not_read_keeps_the_first() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let member = zlib_member(&stream);
    for past_section in [false, true] {
        let mut section = wrapped_frame(&stream, &member);
        let second = b"not a zlib member";
        let declared = if past_section {
            second.len() + 1
        } else {
            second.len()
        };
        section.extend_from_slice(&64_u32.to_le_bytes());
        section.extend_from_slice(&u32::try_from(declared).unwrap().to_le_bytes());
        section.extend_from_slice(second);
        let payload = length_prefixed(&section);

        let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
        let [read] = extracted.streams.as_slice() else {
            panic!("one stream: {:?}", extracted.streams.len());
        };
        assert_eq!(read.payload, stream);
        let second_frame = payload.len() - second.len() - 8..payload.len();
        assert_eq!(
            extracted.unread,
            [second_frame],
            "past section: {past_section}"
        );
    }
}

#[test]
fn a_zero_frame_between_chained_frames_adds_no_bytes() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let stream = parasolid_with_body("partition body", "SCH_SW_33103_11000", &vec![0x31; 5000]);
    let split = 11;
    let mut section = WRAPPED_MAGIC.to_vec();
    for (index, frame) in [&stream[..split], &stream[split..]].into_iter().enumerate() {
        if index == 1 {
            section.extend_from_slice(&[0; 8]);
        }
        let member = zlib_member(frame);
        section.extend_from_slice(&u32::try_from(frame.len()).unwrap().to_le_bytes());
        section.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
        section.extend_from_slice(&member);
    }
    section.extend_from_slice(&[0; 8]);
    let payload = length_prefixed(&section);

    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert_eq!(extracted.streams.len(), 1);
    assert_eq!(extracted.streams[0].offset, 0);
    assert_eq!(extracted.streams[0].payload, stream);
    assert!(extracted.unread.is_empty());
}

#[test]
fn parasolid_does_not_split_at_an_unframed_interior_signature() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    assert!(
        crate::parasolid::extract_streams_with_offsets(b"PS\0\0not-a-stream-header", &ctx)
            .unwrap()
            .streams
            .is_empty()
    );

    let mut first = parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body());
    first.extend_from_slice(b"PS\0\0not-a-stream-header");
    let second = parasolid_with_body(
        "deltas body",
        "SCH_SW_33103_11000",
        &world_point(60, [2.0, 0.0, 0.0]),
    );
    let second_offset = first.len();
    first.extend_from_slice(&second);

    let streams = crate::parasolid::extract_streams_with_offsets(&first, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 2);
    assert_eq!(streams[0].offset, 0);
    assert_eq!(streams[1].offset, second_offset);
    assert!(streams[0].payload.ends_with(b"PS\0\0not-a-stream-header"));
}

#[test]
fn unframed_finite_xyz_pattern_does_not_supply_construction_controls() {
    let description = b"boundary_polyline mesh";
    let schema = b"SCH_3201255_32001_13006";
    let mut stream = b"PS".to_vec();
    stream.extend(u32::try_from(description.len()).unwrap().to_be_bytes());
    stream.extend(description);
    stream.extend(u32::try_from(schema.len()).unwrap().to_be_bytes());
    stream.extend(schema);
    push_fields(&mut stream, "ff ff ff ff 00 22 u32be:6 00 22");
    for value in [1.0f64, 2.0, 3.0, 4.0, 5.0, 6.0] {
        stream.extend(value.to_be_bytes());
    }
    assert!(
        crate::parasolid::control_vertices::construction_curve(&stream)
            .unwrap()
            .is_none()
    );
}

mod weldment;
#[test]
fn stream_header_states_no_stream_for_truncated_framing() {
    let valid = parasolid_payload("partition body", "SCH_SW_33103_11000");
    assert!(crate::parasolid::stream_header(&valid).unwrap().is_some());
    for end in [0, 1, 4, 5, 6] {
        assert!(
            crate::parasolid::stream_header(&valid[..end])
                .unwrap()
                .is_none(),
            "prefix of {end} bytes states no stream"
        );
    }
    let mut overrun = valid.clone();
    overrun[2..6].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(crate::parasolid::stream_header(&overrun).unwrap().is_none());
    let schema_at = valid
        .windows(4)
        .position(|window| window == b"SCH_")
        .expect("synthetic schema token");
    assert!(crate::parasolid::stream_header(&valid[..schema_at + 5])
        .unwrap()
        .is_none());
    let mut unmarked = valid.clone();
    unmarked[schema_at..schema_at + 4].copy_from_slice(b"XXX_");
    assert!(crate::parasolid::stream_header(&unmarked)
        .unwrap()
        .is_none());
    let mut delayed = vec![0; 70];
    delayed.extend_from_slice(&valid);
    assert!(crate::parasolid::stream_header(&delayed).unwrap().is_none());
}

#[test]
fn body_stream_identity_follows_the_partition_deltas_descriptions() {
    for (description, body) in [
        ("partition body", true),
        ("PARTITION", true),
        ("my deltas stream", true),
        ("DELTAS", true),
        (": TRANSMIT FILE created by the deltas modeller", false),
        ("construction curve", false),
        ("boundary_polyline mesh", false),
        ("", false),
    ] {
        let stream = parasolid_payload(description, "SCH_SW_33103_11000");
        let header = crate::parasolid::stream_header(&stream)
            .unwrap()
            .expect("synthetic header");
        assert_eq!(
            crate::parasolid::is_body_stream(&header),
            body,
            "description {description:?}"
        );
    }
}

#[test]
fn an_empty_wrapper_holds_no_stream_and_no_unread_member() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut payload = WRAPPED_MAGIC.to_vec();
    payload.extend_from_slice(&[0; 8]);
    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert!(extracted.streams.is_empty());
    assert!(extracted.unread.is_empty(), "{:?}", extracted.unread);
}

#[test]
fn mesh_file_stream_pairs_with_preceding_body_stream() {
    let partition = parasolid_payload(
        ": TRANSMIT FILE (partition) node sequence",
        "SCH_SW_33103_11000",
    );
    let mesh_file = parasolid_payload(": MESH FILE created by modeller", "SCH_SW_33103_11000");
    let next_partition = parasolid_payload(
        ": TRANSMIT FILE (partition) node sequence",
        "SCH_SW_33103_11000",
    );
    let next_mesh = parasolid_payload(": MESH FILE created by second", "SCH_SW_33103_11000");

    let mut payload = partition.clone();
    let mesh_at = payload.len();
    payload.extend_from_slice(&mesh_file);
    let next_at = payload.len();
    payload.extend_from_slice(&next_partition);
    let next_mesh_at = payload.len();
    payload.extend_from_slice(&next_mesh);

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 4);
    assert!(crate::parasolid::is_body_stream(&streams[0].header));
    assert!(!crate::parasolid::is_body_stream(&streams[1].header));
    assert_eq!(
        crate::parasolid::stream_kind(&streams[1].header),
        DescriptionKind::Mesh
    );

    assert_eq!(
        crate::parasolid::following_mesh_file(&streams, streams[0].offset),
        Some(streams[1].payload.as_slice())
    );
    assert_eq!(
        crate::parasolid::following_mesh_file(&streams, next_at),
        Some(streams[3].payload.as_slice())
    );
    assert!(next_mesh_at > next_at && mesh_at > 0);

    let no_mesh_slice = [&streams[0], &streams[2], &streams[3]]
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        crate::parasolid::following_mesh_file(&no_mesh_slice, streams[0].offset),
        None
    );
}

#[test]
fn multi_frame_chained_wrapped_stream_is_deterministic_serial_vs_parallel() {
    let body: Vec<u8> = (0..12_000_u32)
        .map(|i| u8::try_from((i * 31 + 7) % 251).unwrap())
        .collect();
    let stream = parasolid_with_body("partition body", "SCH_SW_33103_11000", &body);
    let chunks: Vec<Vec<u8>> = stream.chunks(1500).map(<[u8]>::to_vec).collect();
    assert!(chunks.len() >= 6);
    let (payload, _) = chained_payload(&[chunks]);

    let run = |serial: bool| {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
        let extracted = if serial {
            cadmpeg_core::parallelism::serially(|| {
                crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap()
            })
        } else {
            crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap()
        };
        (
            extracted
                .streams
                .into_iter()
                .map(|s| s.payload)
                .collect::<Vec<_>>(),
            extracted.unread,
            ctx.usage(),
        )
    };

    let (serial_streams, serial_unread, serial_usage) = run(true);
    let (par_streams, par_unread, par_usage) = run(false);
    assert_eq!(par_streams, serial_streams);
    assert_eq!(par_streams, vec![stream]);
    assert_eq!(par_unread, serial_unread);
    assert_eq!(par_usage, serial_usage);
}

#[test]
fn a_truncated_single_wrapped_stream_reports_unread() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let stream = parasolid_payload("partition body", "SCH_SW_33103_11000");
    let member = zlib_member(&stream);
    let mut payload = wrapped_frame(&stream, &member);
    payload.truncate(payload.len() - 4);

    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert!(extracted.streams.is_empty());
    assert_eq!(extracted.unread, std::slice::from_ref(&(0..payload.len())));
}

#[test]
fn single_wrapped_stream_with_truncated_header_reports_unread() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut payload = crate::parasolid::WRAPPED_PAYLOAD_MAGIC.to_vec();
    payload.extend_from_slice(&[0x04, 0x00, 0x00]);
    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert!(extracted.streams.is_empty());
    assert_eq!(extracted.unread, std::slice::from_ref(&(0..payload.len())));
}

#[test]
fn chained_wrapped_stream_past_payload_end_reports_unread() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut payload = 100_u32.to_le_bytes().to_vec();
    payload.extend_from_slice(&crate::parasolid::WRAPPED_PAYLOAD_MAGIC);
    payload.extend_from_slice(&[0x01; 16]);
    let extracted = crate::parasolid::extract_streams_with_offsets(&payload, &ctx).unwrap();
    assert!(extracted.streams.is_empty());
    assert_eq!(extracted.unread, std::slice::from_ref(&(0..payload.len())));
}

#[test]
fn a_zlib_member_is_found_under_any_standard_header() {
    let stream = parasolid_with_body("partition body", "SCH_SW_33103_11000", &vec![0x31; 5000]);
    let mut member = zlib_member(&stream);
    // The header of the second compression level.
    member[..2].copy_from_slice(&[0x78, 0x5e]);
    let mut payload = b"abcdefgh".to_vec();
    payload.extend_from_slice(&WRAPPED_MAGIC);
    payload.extend_from_slice(&member);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service()).unwrap();
    let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
        .unwrap()
        .streams;
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].payload, stream);
}
