// SPDX-License-Identifier: Apache-2.0
//! Segment tree collection contracts.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use super::{option_fields, user_index_name, RecordKind, SegmentTree, SlotKind};
use crate::dialect::Grammar;
use crate::test_support::hsf::{box_shells, translation, BodySpec, ModelSpec, NodeSpec, Stream};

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
fn user_index_name_decodes_nul_terminated_utf8() {
    let mut entries = Vec::new();
    entries.extend_from_slice(b"name");
    let value = "\u{30d4}\u{30f3}_\u{03c6}4\0";
    entries.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
    entries.extend_from_slice(value.as_bytes());
    assert_eq!(
        user_index_name(1, &entries).as_deref(),
        Some("\u{30d4}\u{30f3}_\u{03c6}4")
    );
}

#[test]
fn segments_preserve_hierarchy_spans_and_object_store() {
    let cube = BodySpec {
        colour: Some([10, 20, 30]),
        subs: vec![box_shells([0.01; 3])],
    };
    let bytes = ModelSpec {
        document: "doc.sldasm".into(),
        bodies: vec![cube],
        tree: vec![NodeSpec::Part {
            segment: "assempart0".into(),
            name: "first".into(),
            body: 0,
            matrix: Some(translation([0.001, 0.0, 0.0])),
            user_name: true,
        }],
        state: None,
    }
    .stream();
    let tree = collect_tree(&bytes, Grammar::new(19, 10));
    assert!(tree.stop.is_none());
    let root = tree.segment(tree.root()).unwrap();
    assert!(!root.children.is_empty());
    assert!(tree.header.is_some());
    assert!(!tree.objects.is_empty());
    assert!(!tree.texts.is_empty());
    assert!(tree.duplicate_objects.is_empty());
    let config = tree.child_named(tree.root(), "config0").unwrap();
    let seg = tree.segment(config).unwrap();
    assert!(seg.span.start < seg.span.end && seg.span.end <= tree.stream.len());
    assert_eq!(seg.parent, Some(tree.root()));
    assert_eq!(seg.depth, 1);
}

#[test]
fn repeated_object_ids_are_recorded_and_first_object_is_kept() {
    let mut s = Stream::new();
    s.shell_placeholder().slot();
    s.shell(0, &[[0.0; 3]; 3], &[vec![0, 1, 2]]);
    s.shell(0, &[[0.0; 3]; 3], &[vec![0, 1, 2]]);
    s.raw(b"z");
    let tree = collect_tree(s.bytes(), Grammar::new(19, 10));
    assert!(tree.stop.is_none());
    let [(id, later)] = tree.duplicate_objects.as_slice() else {
        panic!("expected one repeated object: {:?}", tree.duplicate_objects);
    };
    assert_eq!(*id, 0);
    assert_eq!(tree.objects.len(), 1);
    let kept = tree.objects.get(&0).unwrap().span;
    assert!(kept.start < kept.end && kept.end <= later.start && later.start < later.end);
    let root = tree.segment(tree.root()).unwrap();
    assert!(root.records.iter().any(|record| matches!(
        record.kind,
        RecordKind::Slot {
            id: 0,
            kind: SlotKind::Shell,
            ..
        }
    )));
}

#[test]
fn walk_failures_carry_the_offset() {
    let mut s = Stream::new();
    s.open("a").raw(&[0x99]);
    let tree = collect_tree(s.bytes(), Grammar::new(19, 10));
    let error = tree.stop.unwrap();
    assert_eq!(error.offset, 3);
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
