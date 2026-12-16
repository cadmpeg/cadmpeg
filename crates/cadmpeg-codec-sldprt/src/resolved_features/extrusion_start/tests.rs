//! The shared start predicate, the compact start reader and the extrusion
//! enrichment that records the start.

use super::{
    common_condition, condition, insert_condition, object_condition, object_starts, start_at,
    start_tokens, StartCondition, DECLARATION, SHORT_BLOCK_LEN, START_CONDITION, WORD_BLOCK_LEN,
};
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};
use crate::resolved_features::terminations::enrich_history_extrusion_terminations;
use std::collections::BTreeMap;

/// Where the extrusion's name record starts in the synthetic payload.
const EXTRUSION_NAME_AT: usize = 10;
/// Where the extrusion's block starts.
const BLOCK_AT: usize = 100;
/// A class token the synthetic start object uses.
const START_TOKEN: [u8; 2] = [0xb0, 0x83];

/// A display-dimension child written with a class token.
fn dimension_child() -> Vec<u8> {
    let mut child = vec![0x4f, 0x82];
    child.extend_from_slice(&[0; 16]);
    child.extend_from_slice(&[0xff, 0xff, 0, 0, 1]);
    child.extend_from_slice(&[0xff; 4]);
    child.extend_from_slice(&[0; 4]);
    child.extend_from_slice(&(-1.0f32).to_le_bytes());
    child
}

/// The first eight bytes of the extrusion's 72-byte and 76-byte blocks.
const BLOCK_HEADER: [u8; 8] = [0, 0, 1, 0, 0, 1, 0, 0];

/// The block of an extrusion: with eight zero bytes after its u32 word (76
/// bytes) or four (72).
fn block(with_word: bool) -> Vec<u8> {
    let mut bytes = BLOCK_HEADER.to_vec();
    bytes.extend_from_slice(&[0; 56]);
    if with_word {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        assert_eq!(bytes.len(), WORD_BLOCK_LEN);
    } else {
        bytes.extend_from_slice(&[0; 8]);
        assert_eq!(bytes.len(), SHORT_BLOCK_LEN);
    }
    bytes
}

/// The bytes of a start object of `kind`, by token: a nonzero type word is
/// followed by a display dimension.
fn start_object(kind: u32) -> Vec<u8> {
    let mut bytes = START_TOKEN.to_vec();
    if kind == 0 {
        bytes.extend_from_slice(&[0; 40]);
    } else {
        bytes.extend_from_slice(&kind.to_le_bytes());
        bytes.extend(dimension_child());
        bytes.extend_from_slice(&[0; 300]);
    }
    bytes
}

/// An extrusion payload: padding, the block, and a start object of `kind`
/// that names its class by token or by declaration. A nonzero type word is
/// followed by a display dimension.
fn payload(kind: u32, declared: bool, with_word: bool) -> Vec<u8> {
    let mut payload = vec![0; BLOCK_AT];
    payload.extend(block(with_word));
    if declared {
        payload.extend_from_slice(DECLARATION);
    } else {
        payload.extend_from_slice(&START_TOKEN);
    }
    if kind == 0 {
        payload.extend_from_slice(&[0; 40]);
    } else {
        payload.extend_from_slice(&kind.to_le_bytes());
        payload.extend(dimension_child());
        payload.extend_from_slice(&[0; 300]);
    }
    payload.extend_from_slice(&[0; 40]);
    payload
}

fn condition_of(payload: &[u8]) -> Option<StartCondition> {
    object_condition(payload, 0..payload.len(), &start_tokens(payload))
}

/// The history properties the enrichment gives the extrusion in `payload`.
fn enriched(payload: Vec<u8>) -> BTreeMap<cadmpeg_core::text::NonBlankString, String> {
    let feature = Feature {
        id: "extrusion".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(10),
        ordinal: 10,
        name: "extrusion".into(),
        kind: "Boss-Extrude".into(),
        input_class: Some("moICE_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let mut histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    let lane = FeatureInputLane {
        id: "lane#7".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "extrusion-name".into(),
            parent: "lane#7".into(),
            ordinal: 0,
            offset: u64::try_from(EXTRUSION_NAME_AT).unwrap(),
            value: "extrusion".into(),
            object_id: ObjectId::from_value(10),
        }],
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
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &lane.native_payload,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    enrich_history_extrusion_terminations(&ctx, &mut histories, std::slice::from_ref(&lane))
        .unwrap();
    histories[0].features[0].properties.clone()
}

#[test]
fn a_profile_plane_start_is_type_zero() {
    for declared in [false, true] {
        for with_word in [false, true] {
            let payload = payload(0, declared, with_word);
            assert_eq!(condition_of(&payload), Some(StartCondition::ProfilePlane));
            let properties = enriched(payload);
            assert!(!properties.contains_key(START_CONDITION));
        }
    }
}

#[test]
fn type_five_starts_on_an_offset_plane() {
    for declared in [false, true] {
        for with_word in [false, true] {
            let payload = payload(5, declared, with_word);
            assert_eq!(condition_of(&payload), Some(StartCondition::Offset));
            let properties = enriched(payload);
            assert_eq!(
                properties.get(START_CONDITION).map(String::as_str),
                Some("Offset")
            );
        }
    }
}

#[test]
fn an_unknown_start_type_is_unresolved() {
    for kind in [1, 2, 3, 4, 6, 99] {
        let payload = payload(kind, false, true);
        assert_eq!(condition_of(&payload), Some(StartCondition::Unresolved));
        assert_eq!(
            enriched(payload).get(START_CONDITION).map(String::as_str),
            Some("Unresolved")
        );
    }
}

#[test]
fn an_object_without_the_block_has_no_start() {
    let mut payload = payload(5, false, true);
    payload[BLOCK_AT + 2] = 0;
    assert_eq!(condition_of(&payload), None);
    assert!(!enriched(payload).contains_key(START_CONDITION));
}

#[test]
fn a_block_whose_tail_is_not_zero_has_no_start() {
    let mut payload = payload(0, false, true);
    payload[BLOCK_AT + WORD_BLOCK_LEN - 1] = 1;
    assert_eq!(condition_of(&payload), None);
}

#[test]
fn the_74_byte_block_and_the_72_byte_block_with_its_word_precede_a_start() {
    let mut block74 = vec![7; BLOCK_AT];
    block74.extend_from_slice(&block(true)[2..]);
    block74.extend(start_object(5));
    assert_eq!(condition_of(&block74), Some(StartCondition::Offset));
    let mut block72 = vec![0; BLOCK_AT];
    let mut short = block(false);
    short[64] = 1;
    block72.extend(short);
    block72.extend(start_object(0));
    assert_eq!(condition_of(&block72), Some(StartCondition::ProfilePlane));
}

/// A drafted block: its head with u32 `1` at +16 and the draft dimension in
/// its pointer slot, a compact-tail look-alike inside the dimension that ends
/// at the high half of f64 `-1.0`, then `tail` and a start object of type 5.
/// Also where that start object starts.
fn drafted_block(mut payload: Vec<u8>, tail: &[u8]) -> (Vec<u8>, usize) {
    payload.extend_from_slice(&BLOCK_HEADER);
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 20]);
    payload.extend(dimension_child());
    payload.extend_from_slice(&[0; 20]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 2]);
    payload.extend_from_slice(&(-1.0f64).to_le_bytes());
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(tail);
    let start = payload.len();
    payload.extend(start_object(5));
    (payload, start)
}

#[test]
fn a_drafted_tail_precedes_a_start_whose_token_a_plain_block_gives() {
    for tail in [
        [&[0; 22][..], &1u32.to_le_bytes(), &[0; 8]].concat(),
        [&[0; 22][..], &1u32.to_le_bytes(), &[0; 4]].concat(),
        [&[0; 20][..], &1u32.to_le_bytes(), &[0; 8]].concat(),
    ] {
        let (payload, drafted) = drafted_block(payload(0, false, true), &tail);
        assert_eq!(
            start_tokens(&payload).identified,
            vec![u16::from_le_bytes(START_TOKEN)]
        );
        assert_eq!(
            object_starts(&payload, 0..payload.len(), &start_tokens(&payload)),
            vec![(BLOCK_AT + WORD_BLOCK_LEN + 2, 0), (drafted + 2, 5)]
        );
        let (alone, _) = drafted_block(vec![0; BLOCK_AT], &tail);
        assert_eq!(start_tokens(&alone).identified, Vec::<u16>::new());
        assert_eq!(condition_of(&alone), None);
    }
}

/// A lane that opens with the map count `count`, declares one other class,
/// holds `words` and then declares the start class, followed by a drafted
/// tail and a start object of the class token `token`.
fn declared_lane(count: u32, words: &[u16], token: u16) -> (Vec<u8>, usize) {
    let mut payload = count.to_le_bytes().to_vec();
    payload.extend_from_slice(b"\xff\xff\x01\x00\x07\x00moAny_c");
    for word in words {
        payload.extend_from_slice(&[0x5a, 0x5a]);
        payload.extend_from_slice(&word.to_le_bytes());
    }
    payload.extend_from_slice(DECLARATION);
    payload.extend_from_slice(&[0; 40]);
    payload.extend_from_slice(&[0x5a; 40]);
    payload.extend_from_slice(&[0; 22]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 4]);
    let after = payload.len();
    payload.extend_from_slice(&token.to_le_bytes());
    payload.extend_from_slice(&[0; 40]);
    (payload, after)
}

#[test]
fn a_lane_that_declares_the_start_class_admits_its_tokens_by_map_index() {
    // Count 0x100, one earlier declaration (two indices), two class tokens
    // below the bound: the class holds an index from 0x102 to 0x104.
    let words = [0x8010, 0x8101, 0x9000];
    for (token, admitted) in [
        (0x8102, true),
        (0x8104, true),
        (0x8101, false),
        (0x8105, false),
        (0xbff0, false),
    ] {
        let (payload, after) = declared_lane(0x100, &words, token);
        let starts = object_starts(&payload, 0..payload.len(), &start_tokens(&payload));
        assert_eq!(
            starts.iter().any(|&(body, _)| body == after + 2),
            admitted,
            "{token:#06x}"
        );
    }
}

#[test]
fn a_token_before_the_start_class_declaration_names_no_start() {
    let (declared, _) = declared_lane(0x100, &[], 0x8102);
    let mut payload = declared[..4].to_vec();
    payload.extend_from_slice(&[0; 22]);
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 4]);
    let before = payload.len();
    payload.extend_from_slice(&0x8102u16.to_le_bytes());
    payload.extend_from_slice(&[0; 40]);
    payload.extend_from_slice(&declared[4..]);
    let starts = object_starts(&payload, 0..payload.len(), &start_tokens(&payload));
    assert!(starts.iter().all(|&(body, _)| body != before + 2));
}

#[test]
fn a_declared_start_object_is_a_start_after_any_block() {
    let mut payload = vec![0; BLOCK_AT];
    payload.extend_from_slice(&[0x5a; 40]);
    payload.extend_from_slice(DECLARATION);
    payload.extend_from_slice(&[0; 40]);
    assert_eq!(condition_of(&payload), Some(StartCondition::ProfilePlane));
    let mut tokened = vec![0; BLOCK_AT];
    tokened.extend_from_slice(&[0x5a; 40]);
    tokened.extend(start_object(0));
    assert_eq!(condition_of(&tokened), None);
}

#[test]
fn a_start_found_by_its_block_and_by_its_declaration_counts_once() {
    let payload = payload(0, true, true);
    assert_eq!(
        object_starts(&payload, 0..payload.len(), &start_tokens(&payload)).len(),
        1
    );
}

#[test]
fn a_drafted_tail_after_another_block_precedes_a_start_of_a_known_token() {
    let tail = [&[0; 22][..], &1u32.to_le_bytes(), &[0; 8]].concat();
    for (token, starts) in [(START_TOKEN, 2), ([0xf0, 0xbf], 1)] {
        let mut payload = payload(0, false, true);
        payload.extend_from_slice(&[0x5a; 40]);
        payload.extend(&tail);
        let after = payload.len();
        payload.extend_from_slice(&token);
        payload.extend_from_slice(&[0; 40]);
        let found = object_starts(&payload, 0..payload.len(), &start_tokens(&payload));
        assert_eq!(found.len(), starts);
        assert_eq!(
            found.iter().any(|&(body, _)| body == after + 2),
            starts == 2
        );
    }
}

#[test]
fn a_block_word_other_than_zero_or_one_has_no_start() {
    let mut payload = payload(0, false, true);
    payload[BLOCK_AT + 64] = 2;
    assert_eq!(condition_of(&payload), None);
}

#[test]
fn a_nonzero_type_without_an_object_pointer_is_not_a_start() {
    let mut payload = vec![0; BLOCK_AT];
    payload.extend(block(true));
    payload.extend_from_slice(&START_TOKEN);
    payload.extend_from_slice(&7u32.to_le_bytes());
    payload.extend_from_slice(&[0; 40]);
    assert_eq!(start_at(&payload, BLOCK_AT + WORD_BLOCK_LEN), None);
}

#[test]
fn a_type_zero_start_reads_with_any_stamp() {
    let mut payload = payload(0, false, true);
    payload[BLOCK_AT + WORD_BLOCK_LEN + 2 + 10] = 1;
    assert_eq!(
        start_at(&payload, BLOCK_AT + WORD_BLOCK_LEN).map(|(_, kind)| kind),
        Some(0)
    );
}

#[test]
fn a_type_word_beyond_the_start_types_is_not_a_start() {
    let mut payload = vec![0; BLOCK_AT];
    payload.extend(block(true));
    payload.extend_from_slice(&START_TOKEN);
    payload.extend_from_slice(&u32::MAX.to_le_bytes());
    payload.extend(dimension_child());
    assert_eq!(condition_of(&payload), None);
}

#[test]
fn a_start_off_the_profile_plane_outweighs_a_profile_plane_reading_of_the_same_object() {
    let mut payload = payload(0, false, true);
    payload.extend(self::payload(5, false, false));
    assert_eq!(condition_of(&payload), Some(StartCondition::Offset));
    let mut payload = self::payload(0, false, true);
    payload.extend(self::payload(1, false, false));
    assert_eq!(condition_of(&payload), Some(StartCondition::Unresolved));
    assert_eq!(
        common_condition(&[StartCondition::ProfilePlane, StartCondition::Unresolved]),
        StartCondition::Unresolved
    );
    assert_eq!(
        common_condition(&[StartCondition::Offset, StartCondition::Unresolved]),
        StartCondition::Unresolved
    );
    assert_eq!(
        common_condition(&[StartCondition::ProfilePlane, StartCondition::Offset]),
        StartCondition::Offset
    );
    assert_eq!(
        common_condition(&[StartCondition::ProfilePlane]),
        StartCondition::ProfilePlane
    );
}

#[test]
fn the_condition_of_each_type() {
    assert_eq!(condition(0), StartCondition::ProfilePlane);
    assert_eq!(condition(5), StartCondition::Offset);
    for kind in [1, 2, 3, 4, 6, 99] {
        assert_eq!(condition(kind), StartCondition::Unresolved);
    }
}

#[test]
fn the_profile_plane_leaves_the_properties_empty() {
    let mut properties = BTreeMap::new();
    insert_condition(&mut properties, StartCondition::ProfilePlane).unwrap();
    assert!(properties.is_empty());
    insert_condition(&mut properties, StartCondition::Offset).unwrap();
    assert_eq!(
        properties.get(START_CONDITION).map(String::as_str),
        Some("Offset")
    );
    insert_condition(&mut properties, StartCondition::Unresolved).unwrap();
    assert_eq!(
        properties.get(START_CONDITION).map(String::as_str),
        Some("Unresolved")
    );
}

#[test]
fn a_block_holds_two_flags_and_zero_bytes_around_its_pointer_slot() {
    let mut flagged = payload(0, false, true);
    flagged[BLOCK_AT + 24] = 1;
    flagged[BLOCK_AT + 28] = 1;
    assert_eq!(condition_of(&flagged), Some(StartCondition::ProfilePlane));
    for field in [16, 24, 32, 50] {
        let mut payload = payload(0, false, true);
        payload[BLOCK_AT + field] = 2;
        assert_eq!(condition_of(&payload), None, "+{field}");
    }
}
