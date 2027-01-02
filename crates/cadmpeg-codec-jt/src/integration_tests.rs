// SPDX-License-Identifier: Apache-2.0
//! Integration tests covering JT detection, inspection, bounded decode, mesh
//! reconstruction, external partition links, and every [`JtLossCode`] emission path.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeDepth, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::products::Storage;
use cadmpeg_jt::container::ByteOrder;
use cadmpeg_jt::elements::{
    GEOMETRIC_TRANSFORM_TYPE, GROUP_NODE_TYPE, LATE_LOADED_PROPERTY_ATOM_TYPE,
    MATERIAL_ATTRIBUTE_TYPE, PARTITION_NODE_TYPE, SHAPE_IMPLEMENTATION_KEY,
    STRING_PROPERTY_ATOM_TYPE, TRI_STRIP_LOD_TYPE, TRI_STRIP_SHAPE_NODE_TYPE,
};

use crate::loss::JtLossCode;
use crate::test_support::{
    build_jt_document, encode_property_table, jt9_group_node, jt9_late_loaded_prop,
    jt9_partition_node, jt9_string_prop, jt9_tri_strip_shape_node, minimal_jt10_document,
    minimal_jt9_document, push_element, push_end_marker, rich_jt9_mesh_document, zlib_envelope,
    RawSegment, LSG_GUID, PMI_GUID, SHAPE_GUID, XT_GUID,
};
use crate::JtCodec;

fn decode_bytes(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    JtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds")
}

fn has_loss(decoded: &cadmpeg_ir::codec::DecodeResult, code: JtLossCode) -> bool {
    let expected = code.full_code();
    decoded
        .report()
        .losses
        .iter()
        .any(|note| note.code.to_string() == expected)
}

#[test]
fn rich_jt9_document_decodes_mesh_material_transform_range_lod_and_external_partition() {
    let bytes = rich_jt9_mesh_document();
    let summary = JtCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.container_kind, cadmpeg_ir::ContainerKind::Binary);
    assert_eq!(summary.entries.len(), 2);

    let decoded = decode_bytes(&bytes);
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    let tess = &decoded.ir().model.tessellations[0];
    assert_eq!(tess.mesh().triangles().len(), 4);
    assert_eq!(tess.mesh().vertices().len(), 4);
    // Translation (1, 2, 3) metres -> (1000, 2000, 3000) mm
    let v0 = tess.mesh().vertices()[0].get();
    assert!((v0.x - 1000.0).abs() < 1e-3);
    assert!((v0.y - 2000.0).abs() < 1e-3);
    assert!((v0.z - 3000.0).abs() < 1e-3);

    // Diffuse material color attached as appearance + binding.
    assert_eq!(decoded.ir().model.appearances.len(), 1);
    assert_eq!(decoded.ir().model.appearance_bindings.len(), 1);

    // External partition projected as Storage::External + Occurrence.
    assert_eq!(decoded.ir().model.occurrences.len(), 1);
    assert!(decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .any(|d| matches!(&d.storage, Storage::External(doc) if doc.path.as_ref().map(cadmpeg_core::text::NonBlankString::as_str) == Some("sub/bolt.jt"))));

    // Units explicitly stated as Meters -> no DocumentUnitsAssumed.
    assert!(!has_loss(&decoded, JtLossCode::DocumentUnitsAssumed));
    assert!(has_loss(&decoded, JtLossCode::SceneCoarserLodOmitted));
    assert!(has_loss(
        &decoded,
        JtLossCode::SceneExternalPartitionUnresolved
    ));
    assert!(has_loss(&decoded, JtLossCode::GeometryTessellationOnly));
}

#[test]
fn container_depth_returns_metadata_without_geometry_work() {
    let bytes = rich_jt9_mesh_document();
    let decoded = JtCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container-depth decode succeeds");
    assert!(decoded.ir().model.tessellations.is_empty());
    assert!(decoded.ir().model.product_definitions.is_empty());
}

#[test]
fn jt10_lzma_and_jt8_emit_version_partial_and_units_assumed() {
    let jt10 = minimal_jt10_document(&[], ByteOrder::Little);
    let summary = JtCodec
        .inspect(&mut Cursor::new(&jt10), &InspectOptions::default())
        .expect("inspect JT 10");
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(
        summary.entries[0]
            .attributes
            .get("compression")
            .map(String::as_str),
        Some("lzma")
    );
    let decoded = decode_bytes(&jt10);
    assert!(has_loss(&decoded, JtLossCode::SourceVersionPartial));
    assert!(has_loss(&decoded, JtLossCode::DocumentUnitsAssumed));
}

#[test]
fn unsupported_major_version_is_refused_with_unsupported_dialect() {
    let mut lsg = Vec::new();
    push_end_marker(&mut lsg);
    let segs = vec![RawSegment {
        segment_id: LSG_GUID,
        segment_type: 1,
        payload: zlib_envelope(&lsg),
    }];
    let doc = build_jt_document("Version 7.0 JT", ByteOrder::Little, LSG_GUID, &segs, false);
    let err = JtCodec
        .decode(&mut Cursor::new(&doc), &DecodeOptions::default())
        .unwrap_err();
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::UnsupportedDialect { .. })
    ));
}

#[test]
fn big_endian_document_inspects_and_reports_source_big_endian_partial() {
    let bytes = minimal_jt9_document(&[], ByteOrder::Big);
    let summary = JtCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect big-endian JT");
    assert_eq!(summary.entries.len(), 1);
    let decoded = decode_bytes(&bytes);
    assert!(has_loss(&decoded, JtLossCode::SourceBigEndianPartial));
}

#[test]
fn unread_xt_brep_and_pmi_segments_emit_explicit_losses() {
    let extras = vec![
        RawSegment {
            segment_id: XT_GUID,
            segment_type: 17,
            payload: zlib_envelope(b"parasolid"),
        },
        RawSegment {
            segment_id: PMI_GUID,
            segment_type: 3,
            payload: zlib_envelope(b"pmi"),
        },
    ];
    let bytes = minimal_jt9_document(&extras, ByteOrder::Little);
    let decoded = decode_bytes(&bytes);
    assert!(has_loss(&decoded, JtLossCode::ContainerXtBrepUndecoded));
    assert!(has_loss(&decoded, JtLossCode::ContainerSegmentUndecoded));
}

#[test]
fn duplicate_toc_entry_and_header_mismatch_emit_container_losses() {
    let mut lsg = Vec::new();
    push_end_marker(&mut lsg);
    let seg_payload = zlib_envelope(&lsg);
    let seg_len = u32::try_from(24 + seg_payload.len()).unwrap();
    // Build a document with two identical TOC entries pointing to the same LSG segment.
    let mut doc = Vec::new();
    doc.extend_from_slice(format!("{:<80}", "Version 9.5 JT").as_bytes());
    doc.push(0);
    doc.extend_from_slice(&0u32.to_le_bytes());
    let toc_offset = 105 + usize::try_from(seg_len).unwrap();
    doc.extend_from_slice(&u32::try_from(toc_offset).unwrap().to_le_bytes());
    doc.extend_from_slice(&LSG_GUID);
    // Segment at 105
    doc.extend_from_slice(&LSG_GUID);
    doc.extend_from_slice(&1u32.to_le_bytes());
    doc.extend_from_slice(&seg_len.to_le_bytes());
    doc.extend_from_slice(&seg_payload);
    // TOC with 2 identical entries
    doc.extend_from_slice(&2u32.to_le_bytes());
    for _ in 0..2 {
        doc.extend_from_slice(&LSG_GUID);
        doc.extend_from_slice(&105u32.to_le_bytes());
        doc.extend_from_slice(&seg_len.to_le_bytes());
        doc.extend_from_slice(&[0, 0, 0, 1]);
    }
    let decoded = decode_bytes(&doc);
    assert!(has_loss(&decoded, JtLossCode::ContainerDuplicateTocEntry));

    // Corrupt segment type in header so it disagrees with TOC attribute byte -> mismatch + missing LSG.
    let mut mismatch = minimal_jt9_document(&[], ByteOrder::Little);
    // TOC is at 105 with 1 entry (4 + 28 = 32 bytes), so segment starts at 137; type word is at 137 + 16.
    mismatch[137 + 16..137 + 20].copy_from_slice(&4u32.to_le_bytes());
    let decoded_mm = decode_bytes(&mismatch);
    assert!(has_loss(
        &decoded_mm,
        JtLossCode::ContainerSegmentHeaderMismatch
    ));
    assert!(has_loss(&decoded_mm, JtLossCode::SceneLsgMissing));
}

#[test]
fn compression_errors_and_malformed_lsg_emit_specific_losses() {
    // Unsupported compression algorithm (flag=2, alg=99)
    let mut bad_alg_payload = Vec::new();
    bad_alg_payload.extend_from_slice(&2u32.to_le_bytes());
    bad_alg_payload.extend_from_slice(&5u32.to_le_bytes());
    bad_alg_payload.push(99);
    bad_alg_payload.extend_from_slice(&[1, 2, 3, 4]);
    let bad_alg_doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: bad_alg_payload,
        }],
        false,
    );
    let d1 = decode_bytes(&bad_alg_doc);
    assert!(has_loss(
        &d1,
        JtLossCode::ContainerSegmentCompressionUnsupported
    ));

    // Corrupt ZLIB bytes (flag=2, alg=2, garbage bytes)
    let mut bad_zlib = Vec::new();
    bad_zlib.extend_from_slice(&2u32.to_le_bytes());
    bad_zlib.extend_from_slice(&5u32.to_le_bytes());
    bad_zlib.push(2);
    bad_zlib.extend_from_slice(&[0xff, 0xfe, 0xfd, 0xfc]);
    let bad_zlib_doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: bad_zlib,
        }],
        false,
    );
    let d2 = decode_bytes(&bad_zlib_doc);
    assert!(has_loss(&d2, JtLossCode::ContainerSegmentDecompressFailed));

    // Malformed LSG (unterminated element sequence)
    let bad_lsg_doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: zlib_envelope(&[0x01, 0x00, 0x00, 0x00]),
        }],
        false,
    );
    let d3 = decode_bytes(&bad_lsg_doc);
    assert!(has_loss(&d3, JtLossCode::SceneLsgMalformed));
}

#[test]
fn scene_graph_cycle_invalid_attrs_undecoded_elements_and_shapes_emit_losses() {
    let mut lsg = Vec::new();
    // Root partition (0) -> child 1
    push_element(
        &mut lsg,
        PARTITION_NODE_TYPE,
        1,
        0,
        &jt9_partition_node(0, &[], &[1, 2], "cycle.jt"),
    );
    // Group 1 -> child 1 (self-cycle!)
    push_element(
        &mut lsg,
        GROUP_NODE_TYPE,
        1,
        1,
        &jt9_group_node(0, &[10, 11], &[1]),
    );
    // Shape node 2 with no JT_LLPROP_SHAPEIMPL binding -> GeometryShapeLodUndecoded
    push_element(
        &mut lsg,
        TRI_STRIP_SHAPE_NODE_TYPE,
        2,
        2,
        &jt9_tri_strip_shape_node(0, &[], 0x7),
    );
    // Invalid transform attribute (10): empty body
    push_element(&mut lsg, GEOMETRIC_TRANSFORM_TYPE, 3, 10, &[0x00]);
    // Invalid material attribute (11): empty body
    push_element(&mut lsg, MATERIAL_ATTRIBUTE_TYPE, 3, 11, &[0x00]);
    // Unknown element type (12): base_type 9
    push_element(&mut lsg, [0xaa; 16], 9, 12, &[1, 2, 3, 4]);
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[]));

    let doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: zlib_envelope(&lsg),
        }],
        false,
    );
    let decoded = decode_bytes(&doc);
    assert!(has_loss(&decoded, JtLossCode::SceneGraphCycle));
    assert!(has_loss(&decoded, JtLossCode::SceneTransformInvalid));
    assert!(has_loss(&decoded, JtLossCode::SceneMaterialInvalid));
    assert!(has_loss(&decoded, JtLossCode::SceneElementUndecoded));
    assert!(has_loss(&decoded, JtLossCode::GeometryShapeLodUndecoded));
}

#[test]
fn exponential_dag_hits_scene_walk_bound_and_emits_loss() {
    // 18-level binary diamond DAG: 2^18 = 262_144 > MAX_JT_SCENE_VISITS (65_536).
    let mut lsg = Vec::new();
    let levels = 18u32;
    for level in 0..levels {
        let next = level + 1;
        push_element(
            &mut lsg,
            GROUP_NODE_TYPE,
            1,
            level,
            &jt9_group_node(0, &[], &[next, next]),
        );
    }
    push_element(
        &mut lsg,
        GROUP_NODE_TYPE,
        1,
        levels,
        &jt9_group_node(0, &[], &[]),
    );
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[]));

    let doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: zlib_envelope(&lsg),
        }],
        false,
    );
    let decoded = decode_bytes(&doc);
    assert!(has_loss(&decoded, JtLossCode::SceneWalkBounded));
}

#[test]
fn oversized_arithmetic_packet_emits_arithmetic_lane_bounded_loss() {
    // Construct a JT 9 shape LOD whose first topology packet is an arithmetic packet
    // with value_count = 1_000_000 and entry_count = 65 -> 65_000_000 > MAX_ARITHMETIC_WORK (64_000_000).
    let bindings = 0x7u64;
    let mut lsg = Vec::new();
    push_element(
        &mut lsg,
        PARTITION_NODE_TYPE,
        1,
        0,
        &jt9_partition_node(0, &[], &[1], "arith.jt"),
    );
    push_element(
        &mut lsg,
        TRI_STRIP_SHAPE_NODE_TYPE,
        2,
        1,
        &jt9_tri_strip_shape_node(0, &[], bindings),
    );
    push_end_marker(&mut lsg);
    push_element(
        &mut lsg,
        STRING_PROPERTY_ATOM_TYPE,
        5,
        10,
        &jt9_string_prop(SHAPE_IMPLEMENTATION_KEY),
    );
    push_element(
        &mut lsg,
        LATE_LOADED_PROPERTY_ATOM_TYPE,
        8,
        11,
        &jt9_late_loaded_prop(SHAPE_GUID, 7, 50),
    );
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[(1, &[(10, 11)])]));

    let mut lod_body = Vec::new();
    lod_body.extend_from_slice(&1u16.to_le_bytes());
    lod_body.extend_from_slice(&1u16.to_le_bytes());
    lod_body.extend_from_slice(&bindings.to_le_bytes());
    lod_body.extend_from_slice(&1u16.to_le_bytes());
    lod_body.extend_from_slice(&50u32.to_le_bytes());
    lod_body.extend_from_slice(&1u16.to_le_bytes());

    // Packet 0: arithmetic packet exceeding MAX_ARITHMETIC_WORK
    let value_count: u32 = 1_000_000;
    lod_body.extend_from_slice(&value_count.to_le_bytes());
    lod_body.push(3); // arithmetic codec
    lod_body.extend_from_slice(&16u32.to_le_bytes()); // code_bit_len = 16
    lod_body.extend_from_slice(&0u32.to_le_bytes()); // 1 word
                                                     // Probability context: entry_count = 65 (u16 BE), symbol_bits=2, occ_bits=1, val_bits=1, min=0
    let entry_count: u16 = 65;
    lod_body.extend_from_slice(&entry_count.to_be_bytes());
    let mut ctx_bits = Vec::<u8>::new();
    let push_bits = |bits: &mut Vec<u8>, value: u32, count: u8| {
        for shift in (0..count).rev() {
            bits.push(u8::try_from((value >> shift) & 1).unwrap());
        }
    };
    push_bits(&mut ctx_bits, 2, 6); // symbol_bits
    push_bits(&mut ctx_bits, 1, 6); // occ_bits
    push_bits(&mut ctx_bits, 1, 6); // val_bits
    push_bits(&mut ctx_bits, 0, 32); // minimum
    for _ in 0..entry_count {
        push_bits(&mut ctx_bits, 2, 2); // symbol = 0
        push_bits(&mut ctx_bits, 1, 1); // occ = 1
        push_bits(&mut ctx_bits, 0, 1); // val = 0
    }
    for byte_bits in ctx_bits.chunks(8) {
        let mut byte = 0u8;
        for (i, &bit) in byte_bits.iter().enumerate() {
            byte |= bit << (7 - i);
        }
        lod_body.push(byte);
    }
    // Empty OOB packet
    lod_body.extend_from_slice(&0u32.to_le_bytes());

    let mut shape_payload = Vec::new();
    push_element(&mut shape_payload, TRI_STRIP_LOD_TYPE, 4, 50, &lod_body);
    push_end_marker(&mut shape_payload);

    let doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[
            RawSegment {
                segment_id: LSG_GUID,
                segment_type: 1,
                payload: zlib_envelope(&lsg),
            },
            RawSegment {
                segment_id: SHAPE_GUID,
                segment_type: 7,
                payload: shape_payload,
            },
        ],
        false,
    );
    let decoded = decode_bytes(&doc);
    assert!(has_loss(
        &decoded,
        JtLossCode::GeometryArithmeticLaneBounded
    ));
    assert!(has_loss(&decoded, JtLossCode::GeometryShapeLodUndecoded));
}

#[test]
fn missing_child_and_duplicate_lsg_object_ids_are_reported() {
    let mut lsg = Vec::new();
    let root = jt9_group_node(0, &[], &[99]);
    let first = jt9_group_node(0, &[], &[]);
    let second = jt9_group_node(0, &[], &[]);
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 1, &root);
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 7, &first);
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 7, &second);
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[]));

    let doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: zlib_envelope(&lsg),
        }],
        false,
    );
    let decoded = decode_bytes(&doc);
    let notes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|note| note.code.to_string() == JtLossCode::SceneLsgMalformed.full_code())
        .map(|note| note.message.as_str())
        .collect();
    assert!(notes.iter().any(|m| m.contains("99")), "{notes:?}");
    assert!(
        notes
            .iter()
            .any(|m| m.contains("node #7") && m.contains("decompressed LSG bytes")),
        "{notes:?}"
    );
}

#[test]
fn duplicate_segment_guid_and_property_table_entry_are_reported() {
    let mut lsg = Vec::new();
    let root = jt9_group_node(0, &[], &[]);
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 1, &root);
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[(1, &[(2, 3)]), (1, &[(4, 5)])]));

    let doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[
            RawSegment {
                segment_id: LSG_GUID,
                segment_type: 1,
                payload: zlib_envelope(&lsg),
            },
            RawSegment {
                segment_id: XT_GUID,
                segment_type: 17,
                payload: zlib_envelope(b"parasolid1"),
            },
            RawSegment {
                segment_id: XT_GUID,
                segment_type: 17,
                payload: zlib_envelope(b"parasolid2"),
            },
        ],
        false,
    );
    let decoded = decode_bytes(&doc);
    let notes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|note| note.code.to_string() == JtLossCode::SceneLsgMalformed.full_code())
        .map(|note| note.message.as_str())
        .collect();
    assert!(
        notes
            .iter()
            .any(|m| m.contains("property-table entry for element #1")),
        "{notes:?}"
    );
    assert!(
        notes.iter().any(|m| m.contains(&format!(
            "segment {}",
            cadmpeg_core::text::lower_hex(&XT_GUID)
        ))),
        "{notes:?}"
    );
}

#[test]
fn unique_lsg_records_and_segments_emit_no_duplicate_loss() {
    let mut lsg = Vec::new();
    let root = jt9_group_node(0, &[], &[2]);
    let child = jt9_group_node(0, &[], &[]);
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 1, &root);
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 2, &child);
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[(1, &[(2, 3)]), (2, &[(4, 5)])]));

    let doc = build_jt_document(
        "Version 9.5 JT",
        ByteOrder::Little,
        LSG_GUID,
        &[
            RawSegment {
                segment_id: LSG_GUID,
                segment_type: 1,
                payload: zlib_envelope(&lsg),
            },
            RawSegment {
                segment_id: XT_GUID,
                segment_type: 17,
                payload: zlib_envelope(b"parasolid"),
            },
        ],
        false,
    );
    let decoded = decode_bytes(&doc);
    let notes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|note| note.code.to_string() == JtLossCode::SceneLsgMalformed.full_code())
        .map(|note| note.message.as_str())
        .collect();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn unreadable_toc_returns_header_metadata_and_given_up_part() {
    use cadmpeg_ir::unknown::part::Cause;

    let mut out_of_bounds = minimal_jt9_document(&[], ByteOrder::Little);
    out_of_bounds[85..89].copy_from_slice(&9999u32.to_le_bytes());

    let mut zero_count = minimal_jt9_document(&[], ByteOrder::Little);
    let toc_off =
        usize::try_from(u32::from_le_bytes(zero_count[85..89].try_into().unwrap())).unwrap();
    zero_count[toc_off..toc_off + 4].copy_from_slice(&0u32.to_le_bytes());

    for doc in [out_of_bounds, zero_count] {
        let decoded = JtCodec
            .decode(&mut Cursor::new(&doc), &DecodeOptions::default())
            .expect("unreadable TOC must degrade to header metadata + given-up part");
        let meta = decoded.ir().source.as_ref().expect("source metadata");
        assert_eq!(
            meta.attributes.get("jt_version").map(String::as_str),
            Some("9.5")
        );
        assert_eq!(
            meta.attributes.get("byte_order").map(String::as_str),
            Some("little-endian")
        );
        assert!(decoded
            .ir()
            .native
            .namespace_any("jt")
            .and_then(|ns| ns.arenas().get("unknowns"))
            .is_some_and(|arena| !arena.is_empty()));
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|note| note.code == Cause::Unreadable.kind()));

        let summary = JtCodec
            .inspect(&mut Cursor::new(&doc), &InspectOptions::default())
            .expect("inspect must survive unreadable TOC");
        assert!(summary.entries.is_empty());
        assert!(summary
            .losses
            .iter()
            .any(|note| note.code == Cause::Unreadable.kind()));
    }
}

#[test]
fn decompress_part_limit_gives_up_segment_without_aborting_file() {
    use cadmpeg_core::decode::{DecodePolicy, ResourceLimits};
    use cadmpeg_ir::unknown::part::Cause;

    let bytes = rich_jt9_mesh_document();
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_decompressed_bytes_per_expand: 8,
                ..ResourceLimits::default()
            },
            ..DecodePolicy::default()
        },
        ..DecodeOptions::default()
    };
    let decoded = JtCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .expect("part-scoped expand limit must not abort file");
    assert!(decoded
        .ir()
        .native
        .namespace_any("jt")
        .and_then(|ns| ns.arenas().get("unknowns"))
        .is_some_and(|arena| !arena.is_empty()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| note.code == Cause::Undecoded.kind()));
}

#[test]
fn session_limit_zero_still_refuses_jt_decode() {
    use cadmpeg_core::decode::{DecodePolicy, LimitScope, ResourceLimits};

    let bytes = minimal_jt9_document(&[], ByteOrder::Little);
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_entities: 0,
                ..ResourceLimits::default()
            },
            ..DecodePolicy::default()
        },
        ..DecodeOptions::default()
    };
    let err = JtCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .expect_err("zero max_entities must refuse");
    assert!(matches!(
        err,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
