// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion component whose only body a Remove deletes.

use cadmpeg_ir::design::feature::FeatureOperation;

use super::decode;
use crate::loss::F3dLossCode;

#[test]
fn a_component_without_a_current_body_keeps_its_occurrence() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/component_only_body_removed.f3d").to_vec());
    let ir = result.ir();
    assert!(ir.geometry.bodies.is_empty());
    let [occurrence] = ir.model.occurrences.as_slice() else {
        panic!("one occurrence")
    };
    let component = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.id == occurrence.prototype)
        .unwrap();
    assert_eq!(component.source_name.as_deref(), Some("C"));
    assert!(ir.model.product_definitions.iter().any(
        |definition| definition.is_root() && definition.occurrences == [occurrence.id.clone()]
    ));
    assert!(ir.design.features.iter().any(|feature| matches!(
        &feature.definition.operation,
        FeatureOperation::Place(place) if place.occurrence == occurrence.id
    )));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::LocalOccurrenceUnplaced.kind()));
}
