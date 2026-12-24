// SPDX-License-Identifier: Apache-2.0
//! The loss for the target word of a second side.

use super::*;
use crate::records::feature::extrude::DesignExtrudeTargetWords;

fn target_word_losses(form: DesignExtrudeExtent, second: Option<u32>) -> Vec<String> {
    let mut document = document(to(form)).groups([end(1, 120, 121)]);
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_target_words = second.map(|second| DesignExtrudeTargetWords {
        first: None,
        second: Some(second),
    });
    document
        .stated()
        .losses
        .into_iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureExtrudeTargetWordAssumed.kind())
        .map(|loss| loss.message)
        .collect()
}

#[test]
fn a_nonzero_target_word_behind_another_first_side_is_charged_with_its_value() {
    for form in [
        DesignExtrudeExtent::TwoSidedDistanceToFace,
        DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne,
        DesignExtrudeExtent::TwoSidedThroughAllToFace,
    ] {
        let losses = target_word_losses(form, Some(1));
        assert_eq!(losses.len(), 1, "{form:?} {losses:?}");
        assert!(losses[0].contains("target word 1 of the second side"));
        for word in [Some(0), None] {
            assert!(target_word_losses(form, word).is_empty(), "{form:?}");
        }
    }
}
