// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::{Node, NodeKind, Nodes};
use crate::feature::operation::NO_OPERATIONS;

#[test]
fn an_unrecognized_label_class_charges_one_note_per_class() {
    let native = |ordinal, kind: &str| {
        let source = test_feature(ordinal, 0, &[]);
        let mut node = Node::feature(&source.identity, source.id(), 0, None).expect("node");
        node.kind = NodeKind::Feature(kind.to_owned());
        node
    };
    let unknown = "InventorClass:00112233445566778899aabbccddeeff";
    let derived = format!("InventorClass:{}", crate::feature::derived::CLASS_ID);
    let features = [
        native(1, unknown),
        native(2, unknown),
        native(3, "Plate"),
        native(4, &derived),
    ];
    let losses = crate::feature::unrecognized_class_losses(Nodes {
        nodes: &features,
        operations: &NO_OPERATIONS,
    });
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.native-class-unrecognized"
    );
    assert!(losses[0].message.contains(
        "2 feature(s) of unrecognized feature-label class 00112233445566778899aabbccddeeff"
    ));
}

#[test]
fn rib_class_id_is_recognized_as_native_rib_kind() {
    let rib_class = crate::label::ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
        0xe0, 0xd1, 0x68, 0xd9, 0xd4, 0x11, 0xe2, 0x35, 0x00, 0x00, 0x41, 0x8c, 0x74, 0x73, 0x65,
        0x64,
    ]));
    assert_eq!(crate::feature::native_kind(Some(rib_class)), "Rib");
    let source = test_feature(1, 0, &[]);
    let mut node = Node::feature(&source.identity, source.id(), 0, None).expect("node");
    node.kind = NodeKind::Feature("Rib".to_owned());
    let features = [node];
    let losses = crate::feature::unrecognized_class_losses(Nodes {
        nodes: &features,
        operations: &NO_OPERATIONS,
    });
    assert!(losses.is_empty());
}
