// SPDX-License-Identifier: Apache-2.0

use crate::test_support::carchive::{declaration, part_named_at};
use crate::test_support::container::{make_block, outer_header, scan};

use super::*;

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

fn named_part() -> Vec<u8> {
    part_named_at(4)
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
fn a_data_led_body_opens_an_object_at_its_anchor() {
    let mut stream = declaration("moPart_c");
    stream.extend_from_slice(&[0, 0]);
    stream.extend(declaration("moColour_c"));
    stream.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0x22, 0x33, 0x00, 0x00, 0xff, 0xfe, 0xff, 0x00]);
    stream.extend_from_slice(&tag(4));
    stream.extend_from_slice(&[0x22, 0x33, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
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

#[test]
fn the_walk_keeps_the_first_index_that_reaches_the_resolved_count() {
    let stream = part_named_at(0x30);
    assert_eq!(end_count(&stream, Some(0x33)), 0x33);
    assert_eq!(end_count(&stream, Some(6)), 6);
}

#[test]
fn a_reference_site_counts_the_objects_its_class_opened_before_it() {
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
fn the_index_holds_only_the_whole_openings_of_the_streams() {
    let opening_a = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66];
    let opening_b = [0x11, 0x99, 0x33, 0x44, 0x55, 0x66];
    let mut stream = named_part();
    stream.extend(declaration("moAlpha_c"));
    stream.extend_from_slice(&opening_a);
    stream.extend(declaration("moBeta_c"));
    stream.extend_from_slice(&opening_b);
    stream.extend_from_slice(&[0x11, 0x00, 0x33, 0x44, 0x55, 0x66]);
    for _ in 0..3 {
        stream.extend_from_slice(&tag(12));
        stream.extend_from_slice(&opening_a);
    }
    let features = features_with(&[(7, opening_a), (9, opening_b)]);
    let ctx = test_context();
    let stream = super::ObjectStream::new(&stream, &features, &ctx);
    let scan = stream.index().unwrap();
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
    let result = super::walked(&stream, Some(15)).unwrap();
    assert_eq!(result.next, 11);
}

#[test]
fn the_index_of_a_stream_is_charged_when_it_is_built() {
    use cadmpeg_core::decode::{test_support::charged_at, ResourceDimension};
    let mut payload = named_part();
    payload.extend(declaration("moAlpha_c"));
    let ctx = test_context();
    let stream = super::ObjectStream::new(&payload, &[], &ctx);
    let charge = || {
        charged_at(
            ResourceDimension::Entities,
            "walk SLDPRT object-stream class map",
            || stream.index().map(|_| ()).unwrap(),
        )
        .1
    };
    assert!(charge() > 0);
    assert_eq!(charge(), 0);
}

#[test]
fn coverage_does_not_overwrite_conflicting_duplicate_stream_names() {
    let mut cfg = named_part();
    cfg.extend(declaration("moAlpha_c"));
    let mut features = 9_u32.to_le_bytes().to_vec();
    features.extend([0, 0]);
    features.extend(declaration("moBeta_c"));
    let mut bad_cfg = named_part();
    bad_cfg.extend(declaration("moGamma_c"));
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0", &cfg));
    source.extend(make_block(0x42, "Contents\\config-0", &bad_cfg));
    source.extend(make_block(
        0x43,
        "Contents/Config-0-ResolvedFeatures",
        &features,
    ));
    let scan = scan(&source);
    let coverage = super::coverage(&scan, &test_context()).unwrap();
    assert_eq!(
        coverage.get(super::WALKED_CONFIGURATION_COUNT.as_str()),
        None,
        "conflicting duplicate Config-0 streams must not silently pick one"
    );
}

#[test]
fn a_long_class_tag_opens_an_object_in_a_map_past_the_short_indices() {
    let mut stream = named_part();
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    let container = 7;
    for _ in 0..0x8000_u32 {
        stream.extend_from_slice(&tag(container));
        stream.extend_from_slice(&[0x01, 0x00]);
    }
    stream.extend(declaration("moHigh_c"));
    stream.extend_from_slice(&[0; 8]);
    let without = end_count(&stream, None);
    let high = u32::try_from(without - 2).unwrap();
    assert!(high >= 0x7fff);
    stream.extend_from_slice(&[0xff, 0x7f]);
    stream.extend_from_slice(&(0x8000_0000 | high).to_le_bytes());
    stream.extend_from_slice(&[0x01, 0x00]);
    assert_eq!(end_count(&stream, None), without + 1);
}

/// The body of the last object opens with a nested object whose class tag is long.
#[test]
fn an_object_whose_body_opens_with_a_long_class_tag_is_counted() {
    let mut stream = named_part();
    stream.extend(declaration("moContainer_c"));
    stream.extend_from_slice(&[0; 8]);
    let container = 7;
    for _ in 0..0x8000_u32 {
        stream.extend_from_slice(&tag(container));
        stream.extend_from_slice(&[0x01, 0x00]);
    }
    stream.extend(declaration("moHigh_c"));
    stream.extend_from_slice(&[0; 8]);
    let without = end_count(&stream, None);
    let high = u32::try_from(without - 2).unwrap();
    assert!(high >= 0x7fff);
    stream.extend_from_slice(&tag(container));
    stream.extend_from_slice(&[0xff, 0x7f]);
    stream.extend_from_slice(&(0x8000_0000 | high).to_le_bytes());
    stream.extend_from_slice(&[0x01, 0x00]);
    assert_eq!(end_count(&stream, None), without + 2);
}
