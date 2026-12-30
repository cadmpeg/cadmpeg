// SPDX-License-Identifier: Apache-2.0

use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{
    operands::{ChamferSize, EdgeRead, FilletSet, InputEdge},
    Operation,
};
use crate::feature::tests::{reference, reference_list, test_feature, test_label, test_property};
use crate::feature::{
    FeatureInventory, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, CHAMFER_CLASS_ID,
    CORNER_CHAMFER_CLASS_ID, CORNER_ROUND_CLASS_ID, FILLET_CLASS_ID,
};
use crate::label::ClassId;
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
fn native_fillet_with_empty_item_and_unreadable_sibling_emits_loss() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let (mut inventory, feature) = fixture(&ctx, FILLET_CLASS_ID, &[&[], &[7]]);
    // Drop the sibling item so count_items cannot classify the full collection.
    let sibling_ordinal = inventory
        .properties
        .iter()
        .find_map(|p| match &p.kind {
            PmDcFeaturePropertyKind::EdgeItem {
                index_references, ..
            } if !index_references.values().is_empty() => Some(p.identity.record_ordinal),
            _ => None,
        })
        .expect("sibling item");
    inventory
        .properties
        .retain(|p| p.identity.record_ordinal != sibling_ordinal);
    let losses = native_losses(&inventory, &[feature]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.edge-selection-empty-items-native"
    );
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

fn resolve_first_group(feature: &mut FeatureRead) {
    let Some(Operation::Fillet { sets }) = &mut feature.operation else {
        panic!("fillet")
    };
    sets[0].edges = resolved_edge();
}

fn resolved_edge() -> EdgeRead {
    EdgeRead::Historical {
        edges: vec![InputEdge {
            selector: crate::feature::edge_selection::historical::EdgeKey { item: 1, source: 7 },
            sample: crate::test_support::records::sample(),
        }],
        native: "test-collection".into(),
    }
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

#[test]
fn a_resolved_chamfer_with_an_empty_item_beside_a_listed_item_reports_the_omission() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let codes = |lists: &[&[u32]]| {
        let (inventory, mut feature) = fixture(&ctx, CHAMFER_CLASS_ID, lists);
        feature.operation = Some(Operation::Chamfer {
            edges: resolved_edge(),
            size: ChamferSize::Distance(
                cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("distance"),
            ),
            flip: false,
        });
        native_losses(&inventory, &[feature])
            .into_iter()
            .map(|loss| loss.code)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        codes(&[&[7], &[]]),
        [crate::loss::InventorLossCode::FeatureChamferEmptyEdgeItemsOmitted.kind()]
    );
    assert_eq!(codes(&[&[7]]), []);
}
