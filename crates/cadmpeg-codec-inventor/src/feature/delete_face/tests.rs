// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::node::Nodes;
use crate::feature::tests::{reference_list, test_feature, test_label, test_property};
use std::collections::HashMap;

fn types() -> HashMap<u32, &'static str> {
    HashMap::from([
        (30, FACE_ITEM_TYPE_ID),
        (31, FACE_ITEM_TYPE_ID),
        (33, WRAPPER_TYPE_ID),
    ])
}

fn boolean(ordinal: u32, value: bool) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value,
        },
    )
}

fn properties(slot_1: bool, slot_2: bool) -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(
            20,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items: reference_list(&[31, 32]),
            },
        ),
        boolean(21, slot_1),
        boolean(22, slot_2),
        test_property(
            23,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::BodySelection,
                items: reference_list(&[34]),
            },
        ),
    ]
}

fn source() -> PmDcFeature {
    test_feature(0, 4, &[(0, 20), (1, 21), (2, 22), (3, 23)])
}

fn placed(source: &PmDcFeature) -> Nodes<'static> {
    crate::test_support::records::read(vec![(
        crate::test_support::records::feature(
            "inventor:design:feature#generated",
            &source.id(),
            "DeleteFace",
        ),
        None,
    )])
}

fn inventory(source: PmDcFeature, class: ClassId, pair: (bool, bool)) -> FeatureInventory {
    let mut inventory = FeatureInventory {
        features: vec![source],
        labels: vec![test_label(0, 1, class, &[])],
        properties: properties(pair.0, pair.1),
        ..Default::default()
    };
    inventory.record_types.insert(
        crate::feature::tests::segment(),
        types()
            .into_iter()
            .map(|(ordinal, type_id)| (ordinal, Some(type_id.to_owned())))
            .collect(),
    );
    inventory
}

#[test]
fn a_refused_record_that_stays_native_emits_the_pinned_loss() {
    let source = source();
    let nodes = placed(&source);
    let inventory = inventory(source, CLASS_ID, (false, true));
    assert!(native_losses(&inventory, Nodes::EMPTY).is_empty());
    let losses = native_losses(&inventory, nodes);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.delete-face-operands-native"
    );
    assert_eq!(
        losses[0].code.local_code(),
        InventorLossCode::FeatureDeleteFaceOperandsNative.code()
    );
    assert!(losses[0].message.contains("Boolean pair"));
    assert_eq!(losses.len(), 1);
}
