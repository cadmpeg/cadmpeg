// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion designs with a Remove: of the only body of a component, and of a
//! component.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::{Evaluated, Member, Position};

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

/// The timeline holds three `Extrude` items, a paste, the `Remove` of one
/// component, a work plane, and the mirror. Record 641 is the `Remove`, whose
/// history-state identities are null.
#[test]
fn a_component_remove_holds_the_stored_states() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/mirror_component_with_removed_child.f3d").to_vec(),
    );
    let design = &result.ir().design;
    let remove = design
        .features
        .iter()
        .find(|feature| feature.id.as_str().ends_with(":641"))
        .expect("the feature of the Remove");
    assert!(design.evaluations.iter().any(|evaluation| {
        evaluation.of == Evaluated::State(Position::After(Member::Feature(remove.id.clone())))
            && evaluation.content.is_some()
    }));
    let named = |code: F3dLossCode, text: &str| {
        result.report().losses.iter().any(|loss| {
            loss.code == code.kind()
                && loss.message.contains(remove.id.as_str())
                && loss.message.contains(text)
        })
    };
    assert!(named(
        F3dLossCode::HistoryStateHeld,
        "store no history state"
    ));
    assert!(named(
        F3dLossCode::HistoryStatePosesAssumed,
        "each remove an occurrence of a component"
    ));
    assert!(!named(F3dLossCode::HistoryStateUnread, ""));
}
