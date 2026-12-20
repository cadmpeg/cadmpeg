//! Imported base bodies: the body head, the trailer, and the atom records.

use super::super::reader::Reader;
use super::super::Status;
use super::features::feature_head;
use super::{cstring, stream, walk_with_known};
use crate::test_support::carchive::NODE_NAME;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::{BTreeMap, HashMap};

fn base_body_stream(trailer: bool) -> Vec<u8> {
    base_body_stream_with_values(trailer, &[])
}

fn base_body_stream_with_values(trailer: bool, values: &[u32]) -> Vec<u8> {
    base_body_stream_with_parts(trailer, values, true)
}

fn base_body_stream_with_parts(trailer: bool, values: &[u32], mark: bool) -> Vec<u8> {
    let class = "moBaseBody_c";
    let mut rest = vec![0xff, 0xff, 0x01, 0x00];
    rest.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    rest.extend_from_slice(class.as_bytes());
    rest.extend(feature_head("Base"));
    rest.extend(base_body_head_bytes(values));
    if !mark {
        return stream(3, &rest);
    }
    rest.extend(base_body_tail_bytes(trailer));
    stream(3, &rest)
}

fn base_body_head_bytes(values: &[u32]) -> Vec<u8> {
    base_body_head_bytes_with_inputs(values, &[])
}

fn base_body_head_bytes_with_inputs(values: &[u32], inputs: &[u16]) -> Vec<u8> {
    let input_bytes = inputs
        .iter()
        .flat_map(|input| input.to_le_bytes())
        .collect::<Vec<_>>();
    base_body_head_parts(
        values,
        &input_bytes,
        u16::try_from(inputs.len()).unwrap(),
        18,
    )
}

fn base_body_head_parts(
    values: &[u32],
    input_bytes: &[u8],
    input_count: u16,
    padding: usize,
) -> Vec<u8> {
    let mut head = Vec::new();
    head.extend_from_slice(&[0; 6]);
    head.extend_from_slice(&1_u16.to_le_bytes());
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&input_count.to_le_bytes());
    head.extend_from_slice(input_bytes);
    head.extend_from_slice(&0_u32.to_le_bytes());
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&u32::try_from(values.len()).unwrap().to_le_bytes());
    for value in values {
        head.extend_from_slice(&value.to_le_bytes());
    }
    head.extend_from_slice(&[0; 12]);
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&1_u16.to_le_bytes());
    head.extend(std::iter::repeat_n(0, padding));
    head.extend_from_slice(&1_u32.to_le_bytes());
    head
}

fn base_body_tail_bytes(trailer: bool) -> Vec<u8> {
    let mut tail = Vec::new();
    tail.extend_from_slice(&[2, 0x80]);
    for word in [31_u32, 1, 0, 0, 0, 20, 0, 20, 0, 0, 0, 0] {
        tail.extend_from_slice(&word.to_le_bytes());
    }
    if trailer {
        tail.extend(cstring(""));
        tail.extend_from_slice(&7_u32.to_le_bytes());
        tail.extend(cstring("Body"));
    }
    tail
}

#[test]
fn base_body_head_values_survive_the_walk() {
    let bytes = base_body_stream(false);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.base_bodies.len(), 1);
    let body = &walk.base_bodies[0];
    assert_eq!(body.name, "Base");
    for key in ["n", "f", "m", "t", "g", "e", "x"] {
        assert_eq!(body.properties[&format!("BaseBodyHead_{key}")], "0");
    }
    assert_eq!(body.properties["BaseBodyHead_h"], "1");
    assert!(!body.properties.contains_key("BaseBodyTrailerWord"));
}

#[test]
fn base_body_trailer_values_survive_the_walk() {
    let bytes = base_body_stream(true);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    let body = &walk.base_bodies[0];
    assert_eq!(body.properties["BaseBodyTrailerText"], "");
    assert_eq!(body.properties["BaseBodyTrailerWord"], "7");
    assert_eq!(body.properties["BaseBodyTrailerName"], "Body");
}

#[test]
fn base_body_head_list_values_survive_the_walk() {
    let bytes = base_body_stream_with_values(false, &[17, 19]);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    let body = &walk.base_bodies[0];
    assert_eq!(body.properties["BaseBodyHead_m"], "2");
    assert_eq!(body.properties["BaseBodyHead_M_0"], "17");
    assert_eq!(body.properties["BaseBodyHead_M_1"], "19");
}

/// A base body whose head is followed by `zeros` zero bytes and the trailer, with no mark record.
fn unmarked_base_body_stream(zeros: usize) -> Vec<u8> {
    let class = "moBaseBody_c";
    let mut rest = vec![0xff, 0xff, 0x01, 0x00];
    rest.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    rest.extend_from_slice(class.as_bytes());
    rest.extend(feature_head("Base"));
    rest.extend(base_body_head_bytes(&[]));
    rest.extend(vec![0; zeros]);
    rest.extend(cstring(""));
    rest.extend_from_slice(&1_u32.to_le_bytes());
    rest.extend(cstring("Body"));
    stream(3, &rest)
}

#[test]
fn a_base_body_can_write_64_zero_bytes_in_place_of_its_mark_record() {
    let bytes = unmarked_base_body_stream(64);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    let body = &walk.base_bodies[0];
    assert_eq!(body.properties["BaseBodyTrailerWord"], "1");
    assert_eq!(body.properties["BaseBodyTrailerName"], "Body");
    let walk = walk_with_known(&unmarked_base_body_stream(62), &known, 17000);
    assert!(matches!(walk.status, Status::Stop(_)));
}

#[test]
fn a_complete_body_head_survives_an_incomplete_trailer() {
    let mut bytes = base_body_stream(true);
    bytes.truncate(bytes.len() - 2);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert!(matches!(walk.status, Status::Stop(_)));
    assert_eq!(walk.base_bodies.len(), 1);
    let body = &walk.base_bodies[0];
    assert_eq!(body.properties["BaseBodyHead_h"], "1");
    assert_eq!(body.properties["BaseBodyTrailerWord"], "7");
    assert!(!body.properties.contains_key("BaseBodyTrailerName"));
}

fn imported_name_offset() -> usize {
    stream(0, &[]).len() + crate::layout::mfc_new_class_header::LEN + "moBaseBody_c".len()
}

#[test]
fn a_standalone_imported_head_uses_its_named_field_classes() {
    let bytes = base_body_stream(true);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let body =
        super::super::recover_base_body(&ctx, &bytes, imported_name_offset(), "Base", Some(17000))
            .unwrap()
            .body
            .unwrap();
    assert!(body.assumed);
    assert_eq!(body.name, "Base");
    assert_eq!(body.properties["BaseBodyHead_h"], "1");
    assert_eq!(body.properties["BaseBodyTrailerWord"], "7");
    assert_eq!(body.properties["BaseBodyTrailerName"], "Body");
}

#[test]
fn a_standalone_imported_head_keeps_fields_before_an_unread_mark() {
    let bytes = base_body_stream_with_parts(false, &[], false);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let body =
        super::super::recover_base_body(&ctx, &bytes, imported_name_offset(), "Base", Some(17000))
            .unwrap()
            .body
            .unwrap();
    assert!(body.assumed);
    assert_eq!(body.properties["BaseBodyHead_h"], "1");
    assert!(!body.properties.contains_key("BaseBodyTrailerWord"));
}

#[test]
fn a_standalone_imported_head_does_not_bind_another_name() {
    let bytes = base_body_stream(true);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    assert!(super::super::recover_base_body(
        &ctx,
        &bytes,
        imported_name_offset(),
        "Other",
        Some(17000)
    )
    .unwrap()
    .body
    .is_none());
}

fn short_base_body_stream(mark: bool) -> Vec<u8> {
    use crate::layout::feature_object_block_tail_short as short;

    let normal = base_body_stream(false);
    let mut bytes = normal[..imported_name_offset()].to_vec();
    bytes.extend_from_slice(&[1, 0x80]);
    bytes.extend(cstring("Base"));
    bytes.extend_from_slice(&[0x55; 19]);
    let mut tail = vec![0, 0xff, 0xff, 0, 0, 1];
    tail.extend_from_slice(&[0xff; 8]);
    tail.extend_from_slice(&(-1_f32).to_le_bytes());
    tail.extend_from_slice(&[0; 24]);
    tail.extend_from_slice(&0_u32.to_le_bytes());
    tail.extend_from_slice(&0_u32.to_le_bytes());
    tail.extend_from_slice(&0_u32.to_le_bytes());
    tail.extend_from_slice(&2_u16.to_le_bytes());
    tail.extend_from_slice(&0_u32.to_le_bytes());
    assert_eq!(tail.len(), short::LEN);
    bytes.extend(tail);
    bytes.extend(base_body_head_bytes(&[17, 19]));
    if mark {
        bytes.extend(base_body_tail_bytes(true));
    }
    bytes
}

#[test]
fn a_short_block_tail_locates_a_checked_imported_head() {
    let bytes = short_base_body_stream(true);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let body =
        super::super::recover_base_body(&ctx, &bytes, imported_name_offset(), "Base", Some(17000))
            .unwrap()
            .body
            .unwrap();
    assert!(body.assumed);
    assert_eq!(body.properties["BaseBodyHead_M_0"], "17");
    assert_eq!(body.properties["BaseBodyHead_M_1"], "19");
    assert_eq!(body.properties["BaseBodyTrailerWord"], "7");
}

#[test]
fn a_short_block_tail_keeps_a_head_before_an_unread_mark() {
    let bytes = short_base_body_stream(false);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let body =
        super::super::recover_base_body(&ctx, &bytes, imported_name_offset(), "Base", Some(17000))
            .unwrap()
            .body
            .unwrap();
    assert_eq!(body.properties["BaseBodyHead_m"], "2");
    assert!(!body.properties.contains_key("BaseBodyTrailerWord"));
}

#[test]
fn a_short_block_tail_whose_marker_opens_with_byte_one_locates_the_head() {
    let mut bytes = short_base_body_stream(true);
    let marker = imported_name_offset() + 2 + cstring("Base").len() + 19;
    for (flag, read) in [(1, true), (2, false)] {
        bytes[marker] = flag;
        let arena = DecodeArena::new();
        let (ctx, _root) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
        let body = super::super::recover_base_body(
            &ctx,
            &bytes,
            imported_name_offset(),
            "Base",
            Some(17000),
        )
        .unwrap()
        .body;
        assert_eq!(
            body.map(|body| body.properties["BaseBodyHead_M_1"].clone()),
            read.then(|| "19".to_owned()),
            "{flag}"
        );
    }
}

#[test]
fn a_short_block_tail_requires_its_two_field() {
    use crate::layout::feature_object_block_tail_short as short;

    let mut bytes = short_base_body_stream(true);
    let marker = imported_name_offset() + 2 + cstring("Base").len() + 19;
    bytes[marker + short::TWO..marker + short::TWO + 2].copy_from_slice(&3_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    assert!(super::super::recover_base_body(
        &ctx,
        &bytes,
        imported_name_offset(),
        "Base",
        Some(17000)
    )
    .unwrap()
    .body
    .is_none());
}

#[test]
fn base_body_head_archive_references_remain_native_indices() {
    let bytes = base_body_head_bytes_with_inputs(&[], &[0, 17]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader =
        super::super::reader::Reader::new(&ctx, &bytes, 0, HashMap::new(), 1, Some(17000));
    let properties =
        super::super::rules::feature::base_body::basebody_head_fields(&mut reader).unwrap();
    assert_eq!(properties["BaseBodyHead_n"], "2");
    assert_eq!(properties["BaseBodyHead_N_Ref_0"], "0");
    assert_eq!(properties["BaseBodyHead_N_Ref_1"], "17");
}

fn compact_base_body_stream(mark: bool) -> Vec<u8> {
    use crate::layout::{
        atom_compact_null_header as atom, atom_data, feature_body_head_compact_end as end,
        feature_object_block_tail_compact as tail,
    };

    let normal = base_body_stream(false);
    let mut bytes = normal[..imported_name_offset()].to_vec();
    bytes.extend_from_slice(&[1, 0x80]);
    bytes.extend(cstring("Base"));
    bytes.extend_from_slice(&[0x55; 19]);
    let mut block_tail = vec![0x33; tail::LEN];
    block_tail[..5].copy_from_slice(&[0, 0xff, 0xff, 0, 0]);
    bytes.extend(block_tail);
    let class = "moAtom_c";
    let mut input = vec![0xff, 0xff, 1, 0];
    input.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    input.extend_from_slice(class.as_bytes());
    let mut header = vec![0x55; atom::LEN];
    header[..2].copy_from_slice(&0_u16.to_le_bytes());
    input.extend(header);
    input.extend(std::iter::repeat_n(0xa5, atom_data::LEN));
    bytes.extend(base_body_head_parts(
        &[17],
        &input,
        1,
        end::LAST_ONE - end::DATA,
    ));
    if mark {
        bytes.extend(base_body_tail_bytes(false));
    }
    bytes
}

#[test]
fn compact_imported_heads_retain_inline_atom_regions() {
    let bytes = compact_base_body_stream(true);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let body = super::super::recover_base_body(&ctx, &bytes, imported_name_offset(), "Base", None)
        .unwrap()
        .body
        .unwrap();
    assert!(body.assumed);
    assert!(!body.tail_unread);
    assert_eq!(body.properties["BaseBodyHead_N_Atom_Class_0"], "moAtom_c");
    assert_eq!(
        body.properties["BaseBodyHead_N_Atom_header_0"],
        format!("hex:0000{}", "55".repeat(14))
    );
    assert_eq!(
        body.properties["BaseBodyHead_N_Atom_data_0"],
        format!("hex:{}", "a5".repeat(64))
    );
    assert_eq!(
        body.properties["BaseBodyHead_XData"],
        format!("hex:{}", "00".repeat(10))
    );
    assert_eq!(body.properties["BaseBodyHead_M_0"], "17");
    assert!(!body.properties.contains_key("BaseBodyHead_N_Ref_0"));
}

#[test]
fn compact_imported_heads_keep_fields_before_an_unread_tail() {
    let bytes = compact_base_body_stream(false);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let body = super::super::recover_base_body(&ctx, &bytes, imported_name_offset(), "Base", None)
        .unwrap()
        .body
        .unwrap();
    assert!(body.tail_unread);
    assert_eq!(body.properties["BaseBodyHead_M_0"], "17");
}

#[test]
fn a_standard_atom_keeps_its_named_header_and_data() {
    use crate::layout::atom_data;

    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes.extend_from_slice(&[0, 0x40]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend(cstring(""));
    let header = bytes.clone();
    bytes.extend(std::iter::repeat_n(0xa5, atom_data::LEN));
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 1, Some(17000));
    let value = super::super::rules::feature::base_body::atom(&mut reader).unwrap();
    assert_eq!(value.get("header"), &super::super::reader::V::Bytes(header));
    assert_eq!(
        value.get("data"),
        &super::super::reader::V::Bytes(vec![0xa5; atom_data::LEN])
    );
    assert_eq!(reader.p, bytes.len());
}

#[test]
fn a_compact_atom_requires_a_null_name_pointer() {
    use crate::layout::{atom_compact_null_header as atom, atom_data};

    let mut bytes = vec![0; atom::LEN + atom_data::LEN];
    bytes[..2].copy_from_slice(&1_u16.to_le_bytes());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).unwrap();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 1, None);
    reader.compact_base_body = true;
    assert!(super::super::rules::feature::base_body::atom(&mut reader).is_err());
}

fn imported_history() -> Vec<crate::records::FeatureHistory> {
    vec![crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![crate::records::Feature {
            id: "base".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: None,
            ordinal: 0,
            name: "Base".into(),
            kind: "Imported".into(),
            input_class: Some("moBaseBody_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }]
}

#[test]
fn standalone_imported_depth_stops_charge_a_loss_and_keep_existing_fields() {
    use crate::loss::SldprtLossCode;
    use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};
    use crate::resolved_features::imported;
    use cadmpeg_core::decode::ResourceLimits;
    for limit in [1, 2] {
        let mut bytes = base_body_stream(true);
        if limit == 2 {
            bytes = base_body_stream_with_parts(false, &[], false);
            bytes.extend_from_slice(&[2, 0x80]);
            bytes.extend_from_slice(&31_u32.to_le_bytes());
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&[0; 12 + 16 + 8]);
            bytes.extend_from_slice(&[1, 0x80]);
            bytes.extend(cstring("Tail"));
        }
        let policy = DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: limit,
                ..ResourceLimits::desktop()
            },
        };
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let reading = super::super::recover_base_body(
            &ctx,
            &bytes,
            imported_name_offset(),
            "Base",
            Some(17000),
        )
        .unwrap();
        assert!(reading.depth_stopped);
        if limit == 1 {
            assert!(reading.body.is_none());
        } else {
            assert_eq!(reading.body.unwrap().properties["BaseBodyHead_h"], "1");
        }
        let lane = FeatureInputLane {
            id: "lane".into(),
            native_payload: bytes.clone().into(),
            classes: vec![FeatureInputClass {
                id: "class".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 6,
                name: "moBaseBody_c".into(),
            }],
            names: vec![FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: u64::try_from(imported_name_offset()).unwrap(),
                value: "Base".into(),
                object_id: None,
            }],
            configuration: None,
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let mut histories = imported_history();
        histories[0].features[0].properties.insert(
            cadmpeg_core::text::NonBlankString::new("Kept").unwrap(),
            "value".into(),
        );
        let mut bodies = Vec::new();
        let mut losses = Vec::new();
        imported::recover(
            &ctx,
            &histories,
            &[lane],
            &mut bodies,
            Some(17000),
            &mut losses,
        )
        .unwrap();
        imported::enrich(&mut histories, &bodies, &mut losses);
        assert_eq!(histories[0].features[0].properties["Kept"], "value");
        assert!(losses.iter().any(|loss| loss.code
            == SldprtLossCode::FeatureInputArchiveWalkStopped.kind()
            && loss.message.contains("Base")
            && loss.message.contains(&format!("nesting limit {limit}"))));
        if limit == 2 {
            assert_eq!(histories[0].features[0].properties["BaseBodyHead_h"], "1");
        }
        assert!(ctx.resource_refusal().is_none());
    }
}

#[test]
fn a_base_body_whose_block_reaches_the_stream_end_has_no_head_or_tail() {
    let class = "moBaseBody_c";
    let mut rest = vec![0xff, 0xff, 0x01, 0x00];
    rest.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    rest.extend_from_slice(class.as_bytes());
    rest.extend(feature_head("Base"));
    let bytes = stream(3, &rest);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert_eq!(walk.status, Status::End);
    assert_eq!(walk.base_bodies.len(), 1);
    let body = &walk.base_bodies[0];
    assert_eq!(body.name, "Base");
    assert!(body.properties.is_empty());
    assert!(!body.tail_unread);
}

#[test]
fn a_base_body_whose_stream_ends_after_its_head_stops_with_an_unread_tail() {
    let bytes = base_body_stream_with_parts(false, &[], false);
    let known = BTreeMap::from([(1, NODE_NAME.to_owned()), (2, "moPMarkRecord_c".to_owned())]);
    let walk = walk_with_known(&bytes, &known, 17000);
    assert!(matches!(walk.status, Status::Stop(_)));
    assert_eq!(walk.base_bodies.len(), 1);
    let body = &walk.base_bodies[0];
    assert_eq!(body.name, "Base");
    assert!(body.tail_unread);
}
