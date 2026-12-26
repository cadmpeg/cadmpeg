// SPDX-License-Identifier: Apache-2.0
//! Segment tree collection contracts.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use super::{option_fields, user_index_name, SegmentTree};
use crate::dialect::Grammar;
use crate::test_support::hsf::Stream;

fn collect_tree(bytes: &[u8], grammar: Grammar) -> SegmentTree<'_> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    SegmentTree::collect(&ctx, View::over_retained(bytes), grammar).unwrap()
}

#[test]
fn option_strings_split_on_unquoted_commas() {
    assert_eq!(
        option_fields("path=a/b,vis=off,color=1 2 3"),
        [("path", "a/b"), ("vis", "off"), ("color", "1 2 3")]
    );
    assert_eq!(
        option_fields("name=`a,b`,x=1"),
        [("name", "a,b"), ("x", "1")]
    );
    assert_eq!(option_fields("junk"), []);
    assert_eq!(option_fields("k=`open"), [("k", "open")]);
}

#[test]
fn empty_single_backtick_option_does_not_swallow_following_fields() {
    assert_eq!(
        option_fields("name=``,defaultvisibility=off"),
        [("name", ""), ("defaultvisibility", "off")]
    );
    assert_eq!(option_fields("name=``"), [("name", "")]);
    assert_eq!(
        option_fields("name=``a,b``,x=1"),
        [("name", "a,b"), ("x", "1")]
    );
}

#[test]
fn user_index_name_skips_empty_or_invalid_name_before_valid_one() {
    let mut entries = Vec::new();
    for val in [b"\x00".as_slice(), b"\xff\xfe\0", b"valid\0"] {
        entries.extend_from_slice(b"name");
        entries.extend_from_slice(&u32::try_from(val.len()).unwrap().to_le_bytes());
        entries.extend_from_slice(val);
    }
    assert_eq!(user_index_name(3, &entries).as_deref(), Some("valid"));
}

#[test]
fn unread_records_are_not_stored_and_record_size_is_compact() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"; comment\n");
    for _ in 0..100 {
        bytes.extend_from_slice(&[0x01, b':', 0x00]);
    }
    bytes.push(b'z');
    let tree = collect_tree(&bytes, Grammar::new(19, 10));
    assert!(tree.stop.is_none());
    let root = tree.segment(tree.root()).unwrap();
    assert!(
        root.records.is_empty(),
        "expected no stored records for unread opcodes, got {}",
        root.records.len()
    );
    assert!(
        std::mem::size_of::<super::SegmentRecord<'_>>() <= 32,
        "SegmentRecord size {} exceeds 32 bytes",
        std::mem::size_of::<super::SegmentRecord<'_>>()
    );
}

#[test]
fn instance_ids_beyond_32_bits_stop_collection() {
    let mut s = Stream::new();
    s.instance(0, u64::MAX, &[0.0; 12]).raw(b"z");
    let tree = collect_tree(s.bytes(), Grammar::new(19, 10));
    let error = tree.stop.unwrap();
    assert_eq!(error.reason, "shell instance id exceeds 32 bits");
}

#[test]
fn geometry_side_objects_count_once_per_reopened_scope() {
    let mut point = vec![b'X'];
    point.extend([0_u8; 12]);
    let mut s = Stream::new();
    s.open("assempart0")
        .open("hole markers")
        .open("axis99")
        .open("star")
        .marker(9)
        .close()
        .side_geometry(0, &[point.clone(), point].concat())
        .close()
        .slot()
        .close()
        .side_text(1, "after")
        .close()
        .slot()
        .close()
        .close()
        .raw(b"z");
    let tree = collect_tree(s.bytes(), Grammar::new(19, 10));
    assert!(tree.stop.is_none());
    assert_eq!(tree.text(1), Some("after"));
    assert!(tree.reopened_object(1).is_some());
    let span = tree.reopened_object(1).unwrap().span;
    assert!(!tree.slice(span).is_empty());
    assert_eq!(
        tree.annotation_object_count(&std::collections::BTreeSet::new()),
        1
    );
    assert!(tree.duplicate_objects.is_empty());
}

#[test]
fn retained_bytes_limit_stops_record_flood_before_memory_blowup() {
    let bytes: Vec<u8> = std::iter::repeat_n(b'q', 50_000)
        .chain(std::iter::once(b'z'))
        .collect();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 64 * 1024;
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let err =
        SegmentTree::collect(&ctx, View::over_retained(&bytes), Grammar::new(19, 10)).unwrap_err();
    assert!(
        matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
        "expected ResourceLimit, got {err}"
    );
}

#[test]
fn duplicate_object_spans_cap_and_count_overflow() {
    let mut bytes = Vec::new();
    for _ in 0..1_200 {
        bytes.push(b's');
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.push(b')');
    }
    bytes.push(b'z');
    let tree = collect_tree(&bytes, Grammar::new(19, 10));
    assert_eq!(tree.reopened.len(), 1);
    assert_eq!(tree.duplicate_objects.len(), super::MAX_DUPLICATE_OBJECTS);
    assert_eq!(
        tree.duplicate_object_overflow,
        1_199 - super::MAX_DUPLICATE_OBJECTS
    );
}
