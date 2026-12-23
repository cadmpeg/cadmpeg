// SPDX-License-Identifier: Apache-2.0

use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{
    operands::{EdgeRead, FilletSet, InputEdge},
    Operation,
};
use crate::feature::tests::{reference, reference_list, test_feature, test_label, test_property};
use crate::feature::{
    ClassId, FeatureInventory, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
    CHAMFER_CLASS_ID, CORNER_CHAMFER_CLASS_ID, CORNER_ROUND_CLASS_ID, FILLET_CLASS_ID,
};
use crate::pmdc::PmDcU32List;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

struct FeatureRead {
    node: Node,
    operation: Option<Operation>,
}

fn native_losses(
    inventory: &FeatureInventory,
    features: &[FeatureRead],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let nodes = features
        .iter()
        .map(|feature| feature.node.clone())
        .collect::<Vec<_>>();
    let operations = features
        .iter()
        .filter_map(|feature| Some((feature.node.record.clone(), feature.operation.clone()?)))
        .collect();
    super::super::native_losses(
        inventory,
        Nodes {
            nodes: &nodes,
            operations: &operations,
        },
    )
}

fn fixture(
    _ctx: &DecodeContext<'_>,
    class: ClassId,
    lists: &[&[u32]],
) -> (FeatureInventory, FeatureRead) {
    let mut properties = vec![
        test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FilletEdgeSets,
                items: reference_list(&[2]),
            },
        ),
        test_property(
            1,
            PmDcFeaturePropertyKind::FilletEdgeSet {
                edges: reference(3),
                radius: reference(0),
                selection: reference(0),
                continuity: reference(0),
                option: None,
            },
        ),
        test_property(
            2,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                items: reference_list(
                    &(0..lists.len())
                        .map(|i| 11 + u32::try_from(i).expect("small fixture"))
                        .collect::<Vec<_>>(),
                ),
            },
        ),
    ];
    for (i, values) in lists.iter().enumerate() {
        properties.push(test_property(
            10 + u32::try_from(i).expect("small fixture"),
            PmDcFeaturePropertyKind::EdgeItem {
                index_references: PmDcU32List::new(
                    2,
                    (!values.is_empty()).then_some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                    values.to_vec(),
                )
                .expect("list metadata"),
                index_reference_value: -1,
                value: 0,
            },
        ));
    }
    let source = test_feature(
        100,
        16,
        &[(
            0,
            if matches!(class, CHAMFER_CLASS_ID | CORNER_CHAMFER_CLASS_ID) {
                2
            } else {
                0
            },
        )],
    );
    let label = test_label(100, 1, class, &[]);
    let feature = FeatureRead {
        node: Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("node"),
        operation: None,
    };
    (
        FeatureInventory {
            features: vec![source],
            labels: vec![label],
            properties,
            ..FeatureInventory::default()
        },
        feature,
    )
}

#[test]
fn empty_and_mixed_edge_items_pin_the_native_loss_for_each_edge_treatment() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for class in [FILLET_CLASS_ID, CHAMFER_CLASS_ID] {
        for lists in [&[&[][..]][..], &[&[7][..], &[][..]][..]] {
            let (inventory, feature) = fixture(&ctx, class, lists);
            assert!(feature
                .node
                .native(&crate::feature::operation::NO_OPERATIONS)
                .is_some());
            let losses = native_losses(&inventory, &[feature]);
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::InventorLossCode::FeatureEdgeSelectionEmptyItemsNative
                    .note("expected")
                    .code
            );
            assert_eq!(
                losses[0].code.local_code(),
                "feature.edge-selection-empty-items-native"
            );
        }
    }
}

#[test]
fn nonempty_missing_and_ambiguous_items_do_not_claim_the_empty_item_cause() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for class in [
        FILLET_CLASS_ID,
        CHAMFER_CLASS_ID,
        CORNER_ROUND_CLASS_ID,
        CORNER_CHAMFER_CLASS_ID,
    ] {
        for lists in [&[][..], &[&[7][..]][..]] {
            let (inventory, feature) = fixture(&ctx, class, lists);
            assert!(native_losses(&inventory, &[feature]).is_empty());
        }
        let (mut inventory, feature) = fixture(&ctx, class, &[&[]]);
        let item = inventory.properties.pop().expect("edge item");
        assert!(native_losses(&inventory, std::slice::from_ref(&feature)).is_empty());
        inventory.properties.extend([item.clone(), item]);
        assert!(native_losses(&inventory, &[feature]).is_empty());

        let (mut inventory, feature) = fixture(&ctx, class, &[&[]]);
        let root = if matches!(class, CHAMFER_CLASS_ID | CORNER_CHAMFER_CLASS_ID) {
            2
        } else {
            0
        };
        let PmDcFeaturePropertyKind::References { items, .. } = &inventory.properties[root].kind
        else {
            panic!("selection collection")
        };
        inventory.properties[root] = test_property(
            u32::try_from(root).expect("fixture ordinal"),
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: items.clone(),
            },
        );
        assert!(native_losses(&inventory, &[feature]).is_empty());
    }
}

#[test]
fn a_corner_round_or_corner_chamfer_keeps_only_its_own_operand_loss() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for class in [CORNER_ROUND_CLASS_ID, CORNER_CHAMFER_CLASS_ID] {
        for lists in [&[&[][..]][..], &[&[7][..], &[][..]][..]] {
            let (inventory, feature) = fixture(&ctx, class, lists);
            assert!(native_losses(&inventory, &[feature]).is_empty());
        }
    }
}

#[test]
fn only_retained_native_edge_treatments_receive_the_empty_item_loss() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (inventory, feature) = fixture(&ctx, FILLET_CLASS_ID, &[&[]]);
    assert!(native_losses(&inventory, &[]).is_empty());
    let label = test_label(100, 1, crate::feature::EXTRUSION_CLASS_ID, &[]);
    let source = &inventory.features[0];
    let other = FeatureRead {
        node: Node::feature(&source.identity, source.id(), 0, Some(&label)).expect("node"),
        operation: None,
    };
    assert!(native_losses(&inventory, &[other]).is_empty());
    let losses = native_losses(&inventory, &[feature]);
    assert_eq!(losses.len(), 1);
}

/// A fillet that projects as an operation, with a second edge set whose items
/// store `second` index-reference lists.
fn projected_two_set_fillet(
    ctx: &DecodeContext<'_>,
    first: &[&[u32]],
    second: &[&[u32]],
) -> (FeatureInventory, FeatureRead) {
    let (mut inventory, mut feature) = fixture(ctx, FILLET_CLASS_ID, first);
    inventory.properties[0] = test_property(
        0,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FilletEdgeSets,
            items: reference_list(&[2, 20]),
        },
    );
    let mut kind = inventory.properties[1].kind.clone();
    if let PmDcFeaturePropertyKind::FilletEdgeSet { edges, .. } = &mut kind {
        *edges = reference(21);
    }
    inventory.properties.push(test_property(19, kind));
    let members = (0..second.len())
        .map(|n| 22 + u32::try_from(n).expect("small fixture"))
        .collect::<Vec<_>>();
    inventory.properties.push(test_property(
        20,
        PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items: reference_list(&members),
        },
    ));
    for (n, values) in second.iter().enumerate() {
        inventory.properties.push(test_property(
            21 + u32::try_from(n).expect("small fixture"),
            PmDcFeaturePropertyKind::EdgeItem {
                index_references: PmDcU32List::new(
                    2,
                    (!values.is_empty()).then_some(crate::pmdc::PmDcListMetadata::U32([1, 0])),
                    values.to_vec(),
                )
                .expect("list metadata"),
                index_reference_value: -1,
                value: 0,
            },
        ));
    }
    feature.operation = Some(Operation::Fillet {
        sets: vec![FilletSet {
            stations: Vec::new(),
            edges: EdgeRead::Native("test-collection".into()),
            radius: cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("radius"),
        }],
    });
    (inventory, feature)
}

fn omission_notes(inventory: &FeatureInventory, feature: FeatureRead) -> usize {
    native_losses(inventory, &[feature])
        .iter()
        .filter(|note| note.code.local_code() == "feature.fillet-empty-edge-sets-omitted")
        .count()
}

#[test]
fn a_projected_fillet_with_one_empty_edge_set_reports_one_omission_note() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (inventory, feature) = projected_two_set_fillet(&ctx, &[&[7]], &[&[]]);
    assert_eq!(omission_notes(&inventory, feature), 1);
}

#[test]
fn a_projected_fillet_with_only_listed_edge_sets_reports_no_omission_note() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (inventory, feature) = projected_two_set_fillet(&ctx, &[&[7]], &[&[8]]);
    assert_eq!(omission_notes(&inventory, feature), 0);
}

/// Replaces the selection of the first fillet group with a resolved one.
fn resolve_first_group(feature: &mut FeatureRead) {
    let Some(Operation::Fillet { sets }) = &mut feature.operation else {
        panic!("fillet")
    };
    sets[0].edges = EdgeRead::Historical {
        edges: vec![InputEdge {
            id: crate::feature::edge_selection::historical::edge_id("test", 7).expect("edge"),
            selector: 7,
            sample: crate::test_support::records::sample(),
        }],
        native: "test-collection".into(),
    };
}

fn note_count(notes: &[cadmpeg_ir::report::loss::LossNote], code: &str) -> usize {
    notes
        .iter()
        .filter(|note| note.code.local_code() == code)
        .count()
}

#[test]
fn a_resolved_fillet_with_empty_items_beside_listed_items_reports_one_item_omission_note() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (inventory, mut feature) = projected_two_set_fillet(&ctx, &[&[7], &[]], &[&[8]]);
    resolve_first_group(&mut feature);
    let notes = native_losses(&inventory, &[feature]);
    assert_eq!(
        note_count(&notes, "feature.fillet-empty-edge-items-omitted"),
        1
    );
    assert_eq!(
        note_count(&notes, "feature.fillet-empty-edge-sets-omitted"),
        0
    );
    let (inventory, mut feature) = projected_two_set_fillet(&ctx, &[&[7], &[]], &[&[]]);
    resolve_first_group(&mut feature);
    let notes = native_losses(&inventory, &[feature]);
    assert_eq!(
        note_count(&notes, "feature.fillet-empty-edge-items-omitted"),
        1
    );
    assert_eq!(
        note_count(&notes, "feature.fillet-empty-edge-sets-omitted"),
        1
    );
}

#[test]
fn a_native_selection_keeps_its_empty_items_and_reports_no_item_omission_note() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (inventory, feature) = projected_two_set_fillet(&ctx, &[&[7], &[]], &[&[8]]);
    let notes = native_losses(&inventory, &[feature]);
    assert_eq!(
        note_count(&notes, "feature.fillet-empty-edge-items-omitted"),
        0
    );
}
