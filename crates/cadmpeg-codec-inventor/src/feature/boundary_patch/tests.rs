// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::NO_OPERATIONS;
use crate::feature::tests::test_feature;

#[test]
fn native_patches_share_one_note() {
    let source = test_feature(0, 6, &[]);
    let node = |kind: &str| {
        Node::new(
            &source.identity,
            source.id(),
            0,
            None,
            NodeKind::Feature(kind.to_owned()),
        )
        .expect("node")
    };
    let losses = |nodes: &[Node]| {
        native_losses(Nodes {
            nodes,
            operations: &NO_OPERATIONS,
        })
    };
    let note = losses(&[node(KIND), node(KIND), node("Stitch")]).expect("one note");
    assert_eq!(
        note.code.local_code(),
        "feature.boundary-patch-operands-native"
    );
    assert!(note.message.contains("2 Boundary Patch"), "{note:?}");
    assert!(losses(&[node("Stitch")]).is_none());
}
