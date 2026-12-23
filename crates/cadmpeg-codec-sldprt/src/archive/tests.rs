// SPDX-License-Identifier: Apache-2.0

use crate::test_support::container::{make_block, outer_header, scan};

use super::*;

fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 0x01, 0x00];
    bytes.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(name.as_bytes());
    bytes
}

fn tag(index: u16) -> [u8; 2] {
    (0x8000 | index).to_le_bytes()
}

fn test_context() -> cadmpeg_core::decode::DecodeContext<'static> {
    cadmpeg_core::decode::test_support::service_decode_context()
}

fn end_count(payload: &[u8], resolved_count: Option<u32>) -> i64 {
    walk(payload, resolved_count, &[], &test_context())
        .unwrap()
        .end
}

/// `moPart_c` and `moNodeName_c` declared, then one more name object. The
/// name tag `04 80 ff fe ff` puts the name class at 4 and the map's first
/// index at 2: the part takes 2 and 3, the name class 4 and 5, the object 6.
fn named_part() -> Vec<u8> {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moNodeName_c"));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'A', 0]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'B', 0]);
    stream
}

#[test]
fn declarations_need_a_class_name() {
    let mut stream = declaration("moPart_c");
    stream.extend(declaration("9bad"));
    stream.extend(declaration("ab"));
    stream.extend(declaration("sgLineHandle"));
    let found = declarations(&stream);
    let names = found.iter().map(|found| found.name).collect::<Vec<_>>();
    assert_eq!(names, ["moPart_c", "sgLineHandle"]);
    assert_eq!(found[0].body, 6 + "moPart_c".len());
}

#[test]
fn first_index_is_two_below_the_name_class() {
    assert_eq!(name_tag_first_index(&named_part()), Some(2));
    let mut five = vec![0x05, 0x80, 0xff, 0xfe, 0xff, 0x00];
    five.extend_from_slice(&[0x05, 0x80, 0xff, 0xfe, 0xff, 0x00]);
    five.extend_from_slice(&[0x04, 0x80, 0xff, 0xfe, 0xff, 0x00]);
    assert_eq!(name_tag_first_index(&five), Some(3));
    assert_eq!(name_tag_first_index(&[0; 16]), None);
}

#[test]
fn words_are_classified_by_their_first_bytes() {
    assert_eq!(word_at(&[0xff, 0xff], 0), Word::Declaration);
    assert_eq!(word_at(&[0xff, 0xfe, 0xff], 0), Word::String);
    assert_eq!(word_at(&[0x04, 0x80], 0), Word::Tag);
    assert_eq!(word_at(&[0xff, 0x0f], 0), Word::Small);
    assert_eq!(word_at(&[0x34, 0x12], 0), Word::Data);
    assert_eq!(word_at(&[0x34], 0), Word::End);
}

#[test]
fn a_tag_opens_an_object_that_takes_the_next_index() {
    assert_eq!(end_count(&named_part(), None), 7);
}

#[test]
fn a_root_class_tag_opens_no_object() {
    let mut stream = named_part();
    stream.extend_from_slice(&tag(2));
    stream.extend_from_slice(&[0x01, 0x00]);
    assert_eq!(end_count(&stream, None), 7);
}

#[test]
fn a_high_bit_data_word_does_not_open_a_nested_object() {
    let mut stream = named_part();
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(7));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0; 8]);
    assert_eq!(end_count(&stream, Some(9)), 9);
}

#[test]
fn the_stated_count_can_select_a_high_bit_body_field() {
    let mut stream = named_part();
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(7));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0; 8]);
    let map = walk(&stream, Some(10), &[], &test_context()).unwrap();
    assert!(map.reconciles(10));
}

#[test]
fn the_stated_count_can_reject_a_tag_with_a_coincident_anchor() {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0; 2]);
    stream.extend(declaration("moColour_c"));
    stream.extend_from_slice(&[1, 0, 0, 0, 0xff, 0xfe, 0xff, 0]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0, 0, 0xff, 0xfe, 0xff, 0]);
    let map = walk(&stream, Some(6), &[], &test_context()).unwrap();
    assert!(map.reconciles(6));
}

#[test]
fn a_confirmed_declaration_bounds_its_unconfirmed_predecessors() {
    let mut stream = declaration("moPart_c");
    stream.extend([0; 2]);
    stream.extend(declaration("moNodeName_c"));
    stream.extend([0xff, 0xfe, 0xff, 1, b'A', 0]);
    stream.extend(declaration("moContainer_c"));
    stream.extend([0; 8]);
    stream.extend(tag(6));
    stream.extend(tag(2));
    stream.extend([0; 8]);
    for name in ["moAlpha_c", "moBeta_c"] {
        stream.extend(declaration(name));
        stream.extend([0; 8]);
    }
    let bytes = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    stream.extend(declaration("moAnchor_c"));
    stream.extend(bytes);
    for _ in 0..3 {
        stream.extend(tag(12));
        stream.extend(bytes);
    }
    let map = class_index_scan(&stream, 17, &[], &test_context())
        .unwrap()
        .unwrap();
    assert_eq!(map.classes.get(&8).map(String::as_str), Some("moAlpha_c"));
    assert_eq!(map.classes.get(&10).map(String::as_str), Some("moBeta_c"));
    assert_eq!(map.classes.get(&12).map(String::as_str), Some("moAnchor_c"));
    assert_eq!(map.assumptions.len(), 1);
}

#[test]
fn a_held_class_tag_can_open_a_nested_object() {
    let mut stream = named_part();
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(7));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(7));
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 1, b'C', 0]);
    assert_eq!(end_count(&stream, Some(11)), 11);
}

#[test]
fn a_data_led_class_can_hold_a_high_bit_data_word() {
    let mut stream = named_part();
    stream.extend(declaration("moColour_c"));
    stream.extend_from_slice(&[0x22, 0x33, 0, 0, 0, 0, 0, 0]);
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(9));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(7));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0; 6]);
    assert_eq!(end_count(&stream, Some(12)), 12);
}

#[test]
fn a_high_bit_data_word_can_open_an_object_at_its_anchor() {
    let mut stream = named_part();
    stream.extend(declaration("moColour_c"));
    stream.extend_from_slice(&[1, 0, 0, 0, 0xff, 0xfe, 0xff, 0]);
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(9));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0; 8]);
    stream.extend_from_slice(&tag(7));
    stream.extend_from_slice(&tag(300));
    stream.extend_from_slice(&[0, 0, 0xff, 0xfe, 0xff, 0]);
    assert_eq!(end_count(&stream, Some(12)), 12);
}

/// `moColour_c`'s body opens with a small word and has a `CString` at body
/// offset 4, its anchor. A tag whose next word is data opens an object only
/// when a `CString` lies at that anchor.
#[test]
fn a_data_led_body_opens_an_object_at_its_anchor() {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moColour_c"));
    stream.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0x22, 0x33, 0x00, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0x22, 0x33, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    // moPart_c 2, 3; moColour_c 4, 5; the anchored object 6.
    assert_eq!(end_count(&stream, None), 7);
}

#[test]
fn an_extended_handle_cell_opens_an_object() {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("sgLineHandle"));
    stream.extend_from_slice(&[0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0x7f, 0x77, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    stream.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
    // moPart_c 2, 3; sgLineHandle 4, 5; the cell 6.
    assert_eq!(end_count(&stream, None), 7);
}

#[test]
fn coverage_counts_reconciled_configurations() {
    let mut file = outer_header();
    file.extend(make_block(0x20, "Contents/Config-0", &named_part()));
    let mut resolved = 7_u32.to_le_bytes().to_vec();
    resolved.extend_from_slice(&[0, 0]);
    file.extend(make_block(
        0x21,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));
    let mut wrong = 9_u32.to_le_bytes().to_vec();
    wrong.extend_from_slice(&[0, 0]);
    file.extend(make_block(0x22, "Contents/Config-1", &named_part()));
    file.extend(make_block(
        0x23,
        "Contents/Config-1-ResolvedFeatures",
        &wrong,
    ));
    let scan = scan(&file);
    let coverage = coverage(&scan, &test_context()).unwrap();
    assert_eq!(coverage.get(WALKED_CONFIGURATION_COUNT.as_str()), Some(&2));
    assert_eq!(
        coverage.get(RECONCILED_CONFIGURATION_COUNT.as_str()),
        Some(&1)
    );
    assert_eq!(coverage.get(CLASS_DECLARATION_COUNT.as_str()), Some(&4));
}

#[test]
fn a_resolved_features_stream_that_opens_with_a_declaration_carries_no_count() {
    let mut compound = vec![0x0d, 0x00];
    compound.extend(declaration("moSensorFolder_c"));
    assert_eq!(resolved_count(&compound), None);
    assert_eq!(resolved_count(&declaration("moSensorFolder_c")), None);
    let mut block = 7_u32.to_le_bytes().to_vec();
    block.extend_from_slice(&[0, 0]);
    block.extend(declaration("moSensorFolder_c"));
    assert_eq!(resolved_count(&block), Some(7));
}

/// `moPart_c` and `moNodeName_c` declared, then one more name object whose
/// tag names `name_index`.
fn part_named_at(name_index: u16) -> Vec<u8> {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moNodeName_c"));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'A', 0]);
    stream.extend_from_slice(&tag(name_index));
    stream.extend_from_slice(&[0xff, 0xfe, 0xff, 0x01, b'B', 0]);
    stream
}

#[test]
fn a_name_tag_above_the_name_tag_range_starts_the_map_from_its_declaration() {
    // The name tag `14 80` puts the name class at 0x14 and the map's first
    // index at 0x12: the part takes 0x12 and 0x13, the name class 0x14 and
    // 0x15, the object 0x16.
    assert_eq!(end_count(&part_named_at(0x14), Some(0x17)), 0x17);
}

#[test]
fn the_walk_keeps_the_first_index_that_reaches_the_resolved_count() {
    // From the declaration the map starts at 0x2e and the tag `30 80` opens a
    // name object; from the fallback index the tag names no class.
    let stream = part_named_at(0x30);
    assert_eq!(end_count(&stream, Some(0x33)), 0x33);
    assert_eq!(end_count(&stream, Some(6)), 6);
}

#[test]
fn a_reference_site_counts_the_objects_its_class_opened_before_it() {
    // `moThing_c` takes 7 at its declaration; its tags name 9. The tag
    // before the two reference sites opens an object the walk passed.
    let mut stream = named_part();
    stream.extend(declaration("moThing_c"));
    let opening = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    stream.extend_from_slice(&opening);
    stream.extend_from_slice(&tag(9));
    stream.extend_from_slice(&[1, 0]);
    for _ in 0..2 {
        stream.extend_from_slice(&tag(9));
        stream.extend_from_slice(&opening);
    }
    assert_eq!(end_count(&stream, None), 14);
}

#[test]
fn a_map_with_two_classes_one_index_apart_does_not_reconcile() {
    // `moFirst_c` takes 7 and `moThing_c` 9. The reference sites move
    // `moThing_c` down to 8, one above `moFirst_c`: no declaration takes a
    // single index, so the map is wrong although its count reaches 12.
    let mut stream = named_part();
    stream.extend(declaration("moFirst_c"));
    stream.extend(declaration("moThing_c"));
    let opening = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    stream.extend_from_slice(&opening);
    for _ in 0..2 {
        stream.extend_from_slice(&tag(8));
        stream.extend_from_slice(&opening);
    }
    assert_eq!(end_count(&stream, Some(12)), 12);
    assert_eq!(
        class_index_map(&stream, 12, &[], &test_context()).unwrap(),
        None
    );
    assert!(!walk(&stream, Some(12), &[], &test_context())
        .unwrap()
        .reconciles(12));
}

#[test]
fn a_count_matched_map_needs_the_resolved_count() {
    let config = crate::test_support::carchive::config_object_stream();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &config,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("context");
    let matched = super::count_matched_class_index_map(&config, 9, &[], &ctx).expect("walk");
    assert!(matched.is_some_and(|map| map.values().any(|name| name == "moLengthParameter_c")));
    assert!(super::count_matched_class_index_map(&config, 10, &[], &ctx)
        .expect("walk")
        .is_none());
}

#[test]
fn a_seeded_walk_takes_the_seed_counter_and_map() {
    let ctx = test_context();
    let payload = vec![0x11; 16];
    let seed = |next| super::Seed {
        at: payload.len(),
        known: std::collections::BTreeMap::new(),
        next,
    };
    assert_eq!(
        super::seeded_class_index_map(&payload, 7, &[], &ctx, seed(7)).unwrap(),
        Some(std::collections::BTreeMap::new())
    );
    assert_eq!(
        super::seeded_class_index_map(&payload, 8, &[], &ctx, seed(7)).unwrap(),
        None
    );
}

/// A `ResolvedFeatures` stream: a map count, a u16, and one object for each entry, a class
/// tag and the object's opening.
fn features_with(objects: &[(u16, [u8; 6])]) -> Vec<u8> {
    let mut stream = 0_u32.to_le_bytes().to_vec();
    stream.extend_from_slice(&[0, 0]);
    for (index, opening) in objects {
        stream.extend_from_slice(&tag(*index));
        stream.extend_from_slice(opening);
    }
    stream
}

fn end_with_features(payload: &[u8], features: &[u8]) -> i64 {
    walk(payload, None, features, &test_context()).unwrap().end
}

#[test]
fn a_feature_object_of_the_declared_index_keeps_the_declaration_there() {
    // `moThing_c` takes 7 at its declaration. Three tags of 12 follow the opening in the
    // object stream, which moves the class to 12 and opens three objects. A tag of 7
    // before the opening in the feature stream shows that the class holds 7: the tags of
    // 12 name no class.
    let opening = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    let mut stream = named_part();
    stream.extend(declaration("moThing_c"));
    stream.extend_from_slice(&opening);
    for _ in 0..3 {
        stream.extend_from_slice(&tag(12));
        stream.extend_from_slice(&opening);
    }
    assert_eq!(end_with_features(&stream, &[]), 17);
    assert_eq!(
        end_with_features(&stream, &features_with(&[(7, opening)])),
        9
    );
}

#[test]
fn a_reference_site_does_not_move_a_class_the_feature_stream_holds_at_its_index() {
    // The tags of 9 move `moThing_c` from 7 to 9 and open four objects. Two tags of 13
    // follow the opening: without feature evidence they move the class again. The
    // feature stream holds five objects of the class at 9 and one at 13.
    let opening = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    let mut stream = named_part();
    stream.extend(declaration("moThing_c"));
    stream.extend_from_slice(&opening);
    for index in [9, 9, 9, 9, 13, 13] {
        stream.extend_from_slice(&tag(index));
        stream.extend_from_slice(&opening);
    }
    assert_eq!(end_with_features(&stream, &[]), 17);
    let mut held = vec![(9, opening); 5];
    held.push((13, opening));
    assert_eq!(end_with_features(&stream, &features_with(&held)), 15);
}

#[test]
fn archive_walker_two_byte_filter_and_shared_scan_matches_reference() {
    let opening_a = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    let opening_b = [0x11, 0x99, 0x33, 0x44, 0x55, 0x66];
    let mut stream = named_part();
    stream.extend(declaration("moAlpha_c"));
    stream.extend_from_slice(&opening_a);
    stream.extend(declaration("moBeta_c"));
    stream.extend_from_slice(&opening_b);
    // Distractor sharing only the first byte of both openings.
    stream.extend_from_slice(&[0x11, 0x00, 0x33, 0x44, 0x55, 0x66]);
    for _ in 0..3 {
        stream.extend_from_slice(&tag(12));
        stream.extend_from_slice(&opening_a);
    }
    let features = features_with(&[(7, opening_a), (9, opening_b)]);
    let scan = super::SharedArchiveScan::build(&stream, &features).unwrap();
    assert_eq!(scan.openings.get(&opening_a[..]).map(Vec::len), Some(4));
    assert_eq!(scan.openings.get(&opening_b[..]).map(Vec::len), Some(1));
    assert_eq!(
        scan.feature_openings.get(&opening_a[..]).map(Vec::len),
        Some(1)
    );
    assert_eq!(
        scan.feature_openings.get(&opening_b[..]).map(Vec::len),
        Some(1)
    );
    let ctx = test_context();
    let result = super::walked(&stream, Some(15), &features, &ctx).unwrap();
    assert_eq!(result.next, 11);
}
