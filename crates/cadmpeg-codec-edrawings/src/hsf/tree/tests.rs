// SPDX-License-Identifier: Apache-2.0
//! Segment tree collection contracts.

use cadmpeg_core::decode::View;

use super::{option_fields, user_index_name, RecordKind, SegmentTree, SlotKind};
use crate::dialect::Grammar;
use crate::test_support::hsf::{box_shells, translation, BodySpec, ModelSpec, NodeSpec, Stream};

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
    let tree = SegmentTree::collect(View::over_retained(&bytes), Grammar::new(19, 10));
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
    let tree = SegmentTree::collect(View::over_retained(s.bytes()), Grammar::new(19, 10));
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
    let tree = SegmentTree::collect(View::over_retained(s.bytes()), Grammar::new(19, 10));
    let error = tree.stop.unwrap();
    assert_eq!(error.offset, 3);
}

#[test]
fn instance_ids_beyond_32_bits_stop_collection() {
    let mut s = Stream::new();
    s.instance(0, u64::MAX, &[0.0; 12]).raw(b"z");
    let tree = SegmentTree::collect(View::over_retained(s.bytes()), Grammar::new(19, 10));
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
    let tree = SegmentTree::collect(View::over_retained(s.bytes()), Grammar::new(19, 10));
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
