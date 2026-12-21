//! Assembly records: unit components, chains, faceted records, mate
//! selections and references.

use super::super::reader::Reader;
use super::put_cstring;
use crate::test_support::carchive::{put_f64s, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

#[test]
fn a_chain_component_reads_its_chain_and_identifier() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0, 0]);
    body.extend_from_slice(&0x198_u32.to_le_bytes());
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::ctx::chaincomp(&mut reader).expect("chain component");
    assert_eq!(value.get("id").as_int(), Some(0x198));
    assert_eq!(reader.p, body.len());
}

#[test]
fn an_assembly_unit_component_reads_its_component_and_entity() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 39]);
    body.extend_from_slice(&0x67_u32.to_le_bytes());
    body.extend_from_slice(&0x1b_u32.to_le_bytes());
    body.extend_from_slice(&[0xff; 8]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    reader.st.mate = true;
    let value = super::super::rules::feature::unitcomponent(&mut reader).expect("unit component");
    assert_eq!(value.get("component").as_int(), Some(0x67));
    assert_eq!(value.get("entity").as_int(), Some(0x1b));
    assert_eq!(reader.p, body.len());
}

#[test]
fn assembly_history_and_tree_classes_dispatch() {
    for class in [
        "moHistoryCompItemData_c",
        "moChainComponent_c",
        "moLiveSectionFolder_c",
        "moMateGroup_c",
        "moCompRefCylinder_c",
        "moCompRefCone_c",
        "moCompRefSphere_c",
        "moCompositeCurve_c",
        "moInContextFeatHolder_c",
    ] {
        assert!(super::super::rules::rule(class).is_some(), "{class}");
    }
}

/// A rotated placement: flag `1`, twelve f64, f64 `1` and a zero byte.
fn put_frame(bytes: &mut Vec<u8>, translation: [f64; 3]) {
    bytes.push(1);
    put_f64s(bytes, &[0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0]);
    put_f64s(bytes, &translation);
    put_f64s(bytes, &[1.0]);
    bytes.push(0);
}

#[test]
fn a_faceted_record_names_its_instance_and_placement() {
    let mut body = vec![0, 0];
    put_u32(&mut body, 27);
    body.extend_from_slice(&[0xff; 12]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 103);
    body.extend_from_slice(&[0xff; 4]);
    put_u32(&mut body, 0);
    put_cstring(&mut body, "moFromSktEntSurfIdRep_c,12,1, \n");
    put_u32(&mut body, 1);
    put_cstring(&mut body, "Shaft-1@Assembly");
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    put_frame(&mut body, [0.02, 0.01, -0.03]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 17_000);
    body.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0x8d, 0x27, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    let value = super::super::rules::ctx::faceted(&mut reader).expect("faceted record");
    assert_eq!(reader.p, body.len());
    assert_eq!(value.get("instance").as_str(), Some("Shaft-1@Assembly"));
    assert_eq!(value.get("component").as_int(), Some(103));
    assert_eq!(value.get("entity").as_int(), Some(27));
    let placement = value.get("placement").as_list().expect("placement");
    assert_eq!(placement.len(), 12);
    assert_eq!(placement[9].as_f64(), Some(0.02));
}

/// The trailer of a selected mate entity, from its u16 `0` through the
/// version, twelve zero bytes and u32 `1`.
fn selection_head() -> Vec<u8> {
    let mut body = vec![0, 0];
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x78);
    for _ in 0..2 {
        body.extend_from_slice(&[1, 0]);
        put_frame(&mut body, [0.02, 0.01, -0.03]);
    }
    body.extend_from_slice(&[0; 8]);
    for word in [0x1d, 0, 0, 2, 16_000] {
        put_u32(&mut body, word);
    }
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, 1);
    put_f64s(&mut body, &[0.001, 0.1, 1.0, -1.0]);
    body
}

#[test]
fn a_selected_cylinder_reads_its_axis_radius_and_direction() {
    let mut body = selection_head();
    put_f64s(&mut body, &[-0.02, 0.01, -0.03, 1.0, 0.0, 0.0, 0.002]);
    body.extend_from_slice(&[1, 0]);
    put_f64s(&mut body, &[0.0, 0.0, -1.0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 2, HashMap::new(), 0, Some(17000));
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moCylinderRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("selected cylinder");
    assert_eq!(reader.p, body.len());
    let geometry = value.get("geometry").as_list().expect("geometry");
    assert_eq!(geometry.len(), 7);
    assert_eq!(geometry[6].as_f64(), Some(0.002));
}

#[test]
fn a_selected_plane_reads_its_point_normal_and_frame() {
    let mut body = selection_head();
    put_f64s(&mut body, &[0.02, 0.03, -0.02, 0.0, 0.6, 0.8]);
    put_frame(&mut body, [0.0, 0.0, 0.003]);
    put_f64s(&mut body, &[0.0, 0.002, 0.003]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 2, HashMap::new(), 0, Some(17000));
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moPlaneRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("selected plane");
    assert_eq!(reader.p, body.len());
    assert_eq!(value.get("geometry").as_list().map(<[_]>::len), Some(6));
    assert_eq!(value.get("direction").as_list().map(<[_]>::len), Some(12));
}

/// A zlib stream of `abc`.
const ZLIB_ABC: [u8; 11] = [
    0x78, 0x9c, 0x4b, 0x4c, 0x4a, 0x06, 0x00, 0x02, 0x4d, 0x01, 0x27,
];

#[test]
fn a_composite_curve_body_reads_its_compressed_curve_and_trailer() {
    let mut body = vec![0x11; 5];
    let payload = 16 + 4 + 4 + ZLIB_ABC.len() + 8;
    body.push(0);
    put_u32(&mut body, u32::try_from(payload + 5).expect("length"));
    body.push(0);
    put_u32(&mut body, u32::try_from(payload).expect("length"));
    body.extend_from_slice(&[
        0x23, 0x1d, 0xd5, 0x71, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b,
        0x0c,
    ]);
    put_u32(&mut body, 3);
    put_u32(&mut body, u32::try_from(ZLIB_ABC.len()).expect("length"));
    body.extend_from_slice(&ZLIB_ABC);
    body.extend_from_slice(&[0; 8]);
    body.extend_from_slice(&[5, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    body.extend_from_slice(&[0; 12]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    super::super::rules::feature::compositebody(&mut reader).expect("composite curve body");
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_mate_operand_unit_component_can_name_a_third_identifier() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 39]);
    for word in [0x65, 0x56, 0x36] {
        put_u32(&mut body, word);
    }
    body.extend_from_slice(&[0xff; 4]);
    put_u32(&mut body, 1);
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    reader.st.mate = true;
    let value = super::super::rules::feature::unitcomponent(&mut reader).expect("unit component");
    assert_eq!(value.get("component").as_int(), Some(0x65));
    assert_eq!(value.get("entity").as_int(), Some(0x56));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_part_unit_component_keeps_its_part_form_outside_a_mate() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 39]);
    put_u32(&mut body, 0x65);
    put_u32(&mut body, 0x56);
    put_u32(&mut body, 0x36);
    body.extend_from_slice(&[0xff; 4]);
    put_u32(&mut body, 1);
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    assert!(super::super::rules::feature::unitcomponent(&mut reader).is_err());
}

/// A unit component that opens with u16 `4` writes 41 bytes before its sixteen `ff` bytes.
#[test]
fn a_unit_component_opening_with_four_writes_41_bytes_before_its_ff_run() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 4_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0x0401_u16.to_le_bytes());
    body.extend_from_slice(&[0; 41]);
    body.extend_from_slice(&[0xff; 16]);
    body.extend_from_slice(&[0; 20]);
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(18000));
    super::super::rules::feature::unitcomponent(&mut reader).expect("unit component");
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_component_chain_reads_its_block_and_version() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0, 0]);
    put_u32(&mut body, 0xcf);
    body.extend_from_slice(&[0; 4]);
    put_u32(&mut body, 0x65);
    put_u32(&mut body, 0x65);
    body.extend_from_slice(&[0; 28]);
    body.extend_from_slice(&[0xff; 16]);
    body.extend_from_slice(&[0; 20]);
    put_u32(&mut body, 17_000);
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::ctx::chaincomp(&mut reader).expect("component chain");
    assert_eq!(value.get("id").as_int(), Some(0xcf));
    assert_eq!(reader.p, body.len());
}

#[test]
fn an_inline_unit_component_names_its_instance_placement_and_entity() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 39]);
    body.extend_from_slice(&[0xff; 12]);
    put_u32(&mut body, 3);
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    put_cstring(&mut body, "Subframe-1@Assembly");
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    put_frame(&mut body, [0.0, 0.1, 0.0]);
    put_u32(&mut body, 1);
    put_cstring(&mut body, "Front Plane@Subframe-1@Assembly");
    put_u32(&mut body, 17_000);
    body.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0x8d, 0x27, 0]);
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    reader.st.mate = true;
    let value = super::super::rules::feature::unitcomponent(&mut reader).expect("unit component");
    assert_eq!(reader.p, body.len());
    assert_eq!(value.get("instance").as_str(), Some("Subframe-1@Assembly"));
    assert_eq!(
        value.get("entity").as_str(),
        Some("Front Plane@Subframe-1@Assembly")
    );
    assert_eq!(value.get("placement").as_list().map(<[_]>::len), Some(12));
}

#[test]
fn an_inline_unit_component_can_write_a_zero_third_word_and_a_large_kind() {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut body = 2_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 39]);
    body.extend_from_slice(&[0xff; 8]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 700);
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    put_cstring(&mut body, "Spring-1@MechanismTop");
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    put_frame(&mut body, [0.0, 0.1, 0.0]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 17_000);
    body.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, 0, 0x8d, 0x27, 0]);
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    reader.st.mate = true;
    let value = super::super::rules::feature::unitcomponent(&mut reader).expect("unit component");
    assert_eq!(reader.p, body.len());
    assert_eq!(
        value.get("instance").as_str(),
        Some("Spring-1@MechanismTop")
    );
}

#[test]
fn a_selection_without_frames_reads_two_empty_slots_and_a_negative_marker() {
    let mut body = vec![0, 0];
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0xa7);
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&[0; 8]);
    for word in [0x19, 1, 1, 2, 17_000] {
        put_u32(&mut body, word);
    }
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, u32::MAX);
    put_f64s(&mut body, &[0.0, 0.5, 1.0, -1.0]);
    put_f64s(&mut body, &[0.02, 0.03, -0.02, 0.0, 0.6, 0.8]);
    put_frame(&mut body, [0.0, 0.0, 0.003]);
    put_f64s(&mut body, &[0.0, 0.002, 0.003]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 2, HashMap::new(), 0, Some(17000));
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moPlaneRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("selection without frames");
    assert_eq!(reader.p, body.len());
    assert_eq!(value.get("frames").as_list().map(<[_]>::len), Some(2));
}

#[test]
fn a_reference_reads_hops_written_after_its_counted_hops() {
    const MARKER: [u8; 16] = [
        0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2,
        0x54,
    ];
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    body.extend_from_slice(&MARKER);
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0x01, 0x80, 0, 0, 0x02, 0x80, 0, 0]);
    put_u32(&mut body, 0x2f);
    put_u32(&mut body, 7);
    put_u32(&mut body, 1);
    body.extend_from_slice(&[0; 8]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([
        (1, std::sync::Arc::<str>::from("moSimpleSurfIdRep_c")),
        (2, std::sync::Arc::<str>::from("moFR_c")),
    ]);
    let mut reader = Reader::new(&ctx, &body, 0, known, 3, Some(17000));
    let value = super::super::rules::refs::ref_(&mut reader).expect("reference with an extra hop");
    assert_eq!(value.get("cnt").as_int(), Some(0));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_faceted_record_of_an_edge_names_its_links_and_ends_after_its_placement() {
    let mut body = vec![0, 0];
    put_u32(&mut body, 0x56);
    for word in [0x36, u32::MAX, 0xbba] {
        put_u32(&mut body, word);
    }
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x65);
    body.extend_from_slice(&[0xff; 4]);
    put_u32(&mut body, 0);
    put_cstring(&mut body, "moFromSktEntSurfIdRep_c,21,1, \n");
    put_u32(&mut body, 1);
    put_cstring(&mut body, "spacer ring-1@Assembly");
    put_u32(&mut body, 0);
    put_u32(&mut body, 1);
    put_frame(&mut body, [0.1, 0.0, 0.0]);
    put_u32(&mut body, 0);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    let value = super::super::rules::ctx::faceted(&mut reader).expect("faceted record");
    assert_eq!(reader.p, body.len());
    assert_eq!(value.get("links").as_list().map(<[_]>::len), Some(3));
    assert_eq!(
        value.get("instance").as_str(),
        Some("spacer ring-1@Assembly")
    );
}

#[test]
fn a_selection_keeps_its_lead_word_and_marker() {
    let mut body = vec![0, 0];
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x78);
    body.extend_from_slice(&[0; 4]);
    put_u32(&mut body, u32::MAX);
    put_u32(&mut body, 0);
    for word in [0x3c, 0x0b, 1, 0, 16_000] {
        put_u32(&mut body, word);
    }
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, 3);
    put_f64s(&mut body, &[0.0, 0.004, 1.0, -1.0]);
    put_f64s(&mut body, &[0.004, 0.02, -0.01, -1.0, 0.0, 0.0, 0.002]);
    body.extend_from_slice(&[1, 0]);
    put_f64s(&mut body, &[-1.0, 0.0, 0.0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 2, HashMap::new(), 0, Some(16000));
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moCylinderRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("selection");
    assert_eq!(reader.p, body.len());
    assert_eq!(value.get("marker").as_int(), Some(3));
    assert_eq!(
        value.get("words").as_list().and_then(|w| w[0].as_int()),
        Some(i64::from(u32::MAX))
    );
}

/// A face reference with no hops and its eight-zero trailer.
fn empty_face_reference() -> Vec<u8> {
    const MARKER: [u8; 16] = [
        0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2,
        0x54,
    ];
    let mut body = Vec::new();
    for word in [1, 0, 0, 0, 1] {
        put_u32(&mut body, word);
    }
    body.extend_from_slice(&MARKER);
    body.extend_from_slice(&0_u16.to_le_bytes());
    body.extend_from_slice(&[0; 8]);
    body
}

#[test]
fn a_reference_reads_its_version_after_two_zero_bytes() {
    let mut body = empty_face_reference();
    body.extend_from_slice(&[0, 0]);
    put_u32(&mut body, 17_000);
    body.extend_from_slice(&[0; 4]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 0, Some(17000));
    super::super::rules::refs::ref_(&mut reader).expect("reference");
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_body_chooser_reads_face_references_past_its_count() {
    let mut body = 1_u16.to_le_bytes().to_vec();
    for _ in 0..2 {
        body.extend_from_slice(&[0x01, 0x80]);
        body.extend(empty_face_reference());
    }
    body.extend_from_slice(&[0, 0, 1, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, std::sync::Arc::<str>::from("moFaceRef_c"))]);
    let mut reader = Reader::new(&ctx, &body, 0, known, 2, Some(17000));
    let refs = super::super::rules::feature::perbody(&mut reader).expect("body chooser");
    assert_eq!(refs.as_list().map(<[_]>::len), Some(2));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_body_chooser_reads_its_counted_edge_references() {
    let mut body = 1_u16.to_le_bytes().to_vec();
    body.extend_from_slice(&[0x01, 0x80]);
    body.extend(empty_face_reference());
    body.extend_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&[0x02, 0x80]);
    body.extend(empty_face_reference());
    body.extend_from_slice(&[1, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([
        (1, std::sync::Arc::<str>::from("moFaceRef_c")),
        (2, std::sync::Arc::<str>::from("moEdgeRef_c")),
    ]);
    let mut reader = Reader::new(&ctx, &body, 0, known, 3, Some(17000));
    let refs = super::super::rules::feature::perbody(&mut reader).expect("body chooser");
    assert_eq!(refs.get("faces").as_list().map(<[_]>::len), Some(1));
    assert_eq!(refs.get("edges").as_list().map(<[_]>::len), Some(1));
    assert_eq!(reader.p, body.len());
}

fn surface_id_keeper(outputs: u32, gap: usize) -> Vec<u8> {
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    body.extend_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&0x3e_u16.to_le_bytes());
    put_u32(&mut body, 0);
    body.extend_from_slice(&[0, 0]);
    put_u32(&mut body, outputs);
    for k in 0..outputs {
        put_u32(&mut body, 0x65 + k);
    }
    body.extend(vec![0; gap]);
    put_u32(&mut body, 1);
    body.extend_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&u16::try_from(outputs).expect("outputs").to_le_bytes());
    for _ in 0..outputs {
        body.extend_from_slice(&[0, 0]);
    }
    body
}

#[test]
fn a_surface_id_keeper_writes_eight_zero_bytes_after_one_output() {
    for (outputs, gap) in [(1, 8), (3, 10)] {
        let body = surface_id_keeper(outputs, gap);
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
        let mut reader = Reader::new(&ctx, &body, 0, HashMap::new(), 1, Some(17000));
        let keeper = super::super::rules::feature::surfidkeeper(&mut reader).expect("id keeper");
        assert_eq!(
            keeper.get("outputs").as_list().map(<[_]>::len),
            Some(usize::try_from(outputs).expect("outputs"))
        );
        assert_eq!(reader.p, body.len());
    }
}

#[test]
fn a_version_13000_face_reference_ends_with_a_u32_zero() {
    let mut body = 2_u16.to_le_bytes().to_vec();
    for _ in 0..2 {
        body.extend_from_slice(&[0x01, 0x80]);
        body.extend(empty_face_reference());
        body.extend_from_slice(&[0; 4]);
    }
    body.extend_from_slice(&[0, 0, 1, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, std::sync::Arc::<str>::from("moFaceRef_c"))]);
    let mut reader = Reader::new(&ctx, &body, 0, known, 2, Some(13000));
    let refs = super::super::rules::feature::perbody(&mut reader).expect("body chooser");
    assert_eq!(refs.as_list().map(<[_]>::len), Some(2));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_word_array_reads_its_counted_words() {
    let mut body = 2_u16.to_le_bytes().to_vec();
    put_u32(&mut body, 0x66);
    put_u32(&mut body, 0x191);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let words = super::super::rules::feature::dwordarray(&mut reader).expect("word array");
    assert_eq!(words.as_list().map(<[_]>::len), Some(2));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_mirrored_component_record_names_its_source_and_mirror() {
    let mut body = 0x28a_u16.to_le_bytes().to_vec();
    put_u32(&mut body, 2);
    body.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    body.extend_from_slice(&0x13e_u16.to_le_bytes());
    body.extend_from_slice(&0x1d1_u16.to_le_bytes());
    body.extend_from_slice(&[0; 14]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::feature::mirrorcompdata(&mut reader).expect("mirror data");
    assert_eq!(value.get("kind").as_int(), Some(2));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_faceted_tail_can_end_after_its_version() {
    let mut body = Vec::new();
    put_u32(&mut body, 0);
    put_u32(&mut body, 17_000);
    let end = body.len();
    put_u32(&mut body, 0xbc);
    put_u32(&mut body, 0x6000_0000);
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    super::super::rules::ctx::faceted_tail(&mut reader).expect("faceted tail");
    assert_eq!(reader.p, end);
}

#[test]
fn a_mate_analysis_object_reads_its_zero_bytes() {
    let body = [0_u8; 28];
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    super::super::rules::feature::mateanalysis(&mut reader).expect("mate analysis");
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_pattern_instance_record_reads_its_index_and_tail() {
    let mut body = Vec::new();
    put_u32(&mut body, 4);
    put_u32(&mut body, u32::MAX);
    body.extend_from_slice(&[0; 9]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::feature::patternitem(&mut reader).expect("pattern item");
    assert_eq!(value.get("index").as_int(), Some(4));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_selected_line_reads_its_range_line_and_direction() {
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x96);
    body.extend_from_slice(&[0; 4]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    body.extend_from_slice(&[
        0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
    ]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 16_000);
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, 1);
    put_f64s(&mut body, &[0.0, 1.0, 0.1, 0.2, 0.3, 0.0, 0.0, -1.0]);
    body.extend_from_slice(&[0; 21]);
    body.extend_from_slice(&[1, 0]);
    body.extend_from_slice(&[0; 6]);
    put_f64s(&mut body, &[0.0, 0.0, -1.0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moLineRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("line selection");
    assert_eq!(value.get("geometry").as_list().map(<[_]>::len), Some(6));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_selected_cylinder_can_omit_its_marker() {
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x1a);
    body.extend_from_slice(&[0; 4]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 2);
    put_u32(&mut body, 14_000);
    body.extend_from_slice(&[0; 12]);
    put_f64s(&mut body, &[0.05, 1.0, -1.0, 0.06]);
    put_f64s(&mut body, &[0.06, 0.02, -0.01, -1.0, 0.0, 0.0, 0.015]);
    body.extend_from_slice(&[1, 0]);
    put_f64s(&mut body, &[0.0, 0.0, -1.0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moCylinderRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("cylinder selection");
    assert_eq!(value.get("marker").as_int(), Some(0));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_reference_line_data_reads_its_ends_handle_block_and_line() {
    let mut body = Vec::new();
    put_f64s(&mut body, &[0.2, 0.5, 0.1, 0.2, 0.5, -0.2, 0.05, 0.2]);
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x107);
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&[
        0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
    ]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 17_000);
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, u32::MAX);
    body.extend_from_slice(&[0; 8]);
    put_f64s(&mut body, &[0.3, 0.2, 0.5, 0.1, 0.0, 0.0, -1.0]);
    body.push(0);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::feature::reflinedata(&mut reader).expect("line data");
    assert_eq!(value.get("line").as_list().map(<[_]>::len), Some(7));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_selected_point_reads_its_position_after_the_marker() {
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0xaa);
    body.extend_from_slice(&[0; 4]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x1f);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 2);
    put_u32(&mut body, 19_000);
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, u32::MAX);
    put_f64s(&mut body, &[0.5, 0.75, 1.25]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moPointRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("point selection");
    assert_eq!(value.get("geometry").as_list().map(<[_]>::len), Some(3));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_reference_point_data_reads_its_handle_block_and_point() {
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x1dc);
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&[
        0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
    ]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 17_000);
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, u32::MAX);
    put_f64s(&mut body, &[0.05, -0.2, 0.2]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::feature::refpointdata(&mut reader).expect("point data");
    assert_eq!(value.as_list().map(<[_]>::len), Some(3));
    assert_eq!(reader.p, body.len());
}

#[test]
fn a_selected_cone_ends_after_its_geometry() {
    let mut body = Vec::new();
    put_u32(&mut body, 1);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0xea);
    body.extend_from_slice(&[0; 4]);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0x12);
    put_u32(&mut body, 0);
    put_u32(&mut body, 0);
    put_u32(&mut body, 2);
    put_u32(&mut body, 16_000);
    body.extend_from_slice(&[0; 12]);
    put_u32(&mut body, 1);
    put_f64s(&mut body, &[0.0, -0.0005, 1.0, -1.0]);
    put_f64s(
        &mut body,
        &[-0.002, 0.01, -0.02, 0.0, 0.0, -1.0, 0.785, 0.002],
    );
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &body);
    let value = super::super::rules::ctx::mateselection(
        &mut reader,
        "moConeRef_w",
        super::super::reader::Ptr::Null,
    )
    .expect("cone selection");
    assert_eq!(value.get("geometry").as_list().map(<[_]>::len), Some(8));
    assert_eq!(reader.p, body.len());
}
