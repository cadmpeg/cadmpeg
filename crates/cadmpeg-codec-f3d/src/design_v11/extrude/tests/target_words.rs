// SPDX-License-Identifier: Apache-2.0
//! The loss for the target word of a second side.

use cadmpeg_ir::geometry::analytic::CylinderSurface;

use super::*;
use crate::records::feature::extrude::DesignExtrudeTargetWords;

const FORMS: [DesignExtrudeExtent; 3] = [
    DesignExtrudeExtent::TwoSidedDistanceToFace,
    DesignExtrudeExtent::TwoSidedDistanceToFaceControlOne,
    DesignExtrudeExtent::TwoSidedThroughAllToFace,
];

/// The messages for the target word `second` of `document`.
fn target_word_losses(mut document: Document, second: Option<u32>) -> Vec<String> {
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

fn to_plane_face(form: DesignExtrudeExtent) -> Document {
    over_face(to(form), UP, false).groups([end(1, 120, 121)])
}

fn to_cylinder_face(form: DesignExtrudeExtent) -> Document {
    let mut document = to_plane_face(form);
    let cylinder = CylinderSurface::try_new(
        Point3::new(0.0, 0.0, 8.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        4.0,
    )
    .unwrap();
    document.records.design_parameter_scopes[0].input_states[0].entities[0]
        .witness
        .surface = Some(InlineSurface::Cylinder(cylinder));
    document
}

#[test]
fn a_nonzero_target_word_of_a_curved_target_is_charged_with_its_value() {
    for form in FORMS {
        let losses = target_word_losses(to_cylinder_face(form), Some(1));
        assert_eq!(losses.len(), 1, "{form:?} {losses:?}");
        assert!(losses[0].contains("target word 1 of the second side"));
        for word in [Some(0), None] {
            assert!(target_word_losses(to_cylinder_face(form), word).is_empty());
        }
    }
}

#[test]
fn the_target_word_of_a_plane_face_is_settled() {
    for form in FORMS {
        let losses = target_word_losses(to_plane_face(form), Some(1));
        assert!(losses.is_empty(), "{form:?} {losses:?}");
    }
}

#[test]
fn the_target_word_of_a_side_without_a_target_group_is_not_charged() {
    for form in FORMS {
        let losses = target_word_losses(document(to(form)), Some(1));
        assert!(losses.is_empty(), "{form:?} {losses:?}");
    }
}
