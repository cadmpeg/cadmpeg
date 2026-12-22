// SPDX-License-Identifier: Apache-2.0
//! The appearance that a body keeps beside the appearance records of its
//! faces and features.

use cadmpeg_ir::appearance::AppearanceTarget;

use super::decode;
use crate::test_support::appearance_fixture::{
    f3d_with_appearance_record, f3d_with_material_appearance, f3d_with_painted_face,
    MaterialAppearance, BODY_VISUAL, FEATURE_APPEARANCE,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;

const OTHER_VISUAL: &str = "00000000-2222-3333-4444-555555555555";

/// The visual tokens of the appearances that `bytes` binds to bodies.
fn body_visuals(bytes: Vec<u8>) -> Vec<String> {
    let result = decode(bytes);
    let model = &result.ir().model;
    let visual = |token: &str| {
        model
            .appearances
            .iter()
            .any(|appearance| appearance.visual_guid.as_deref() == Some(token))
    };
    assert!(visual(BODY_VISUAL) && visual(OTHER_VISUAL));
    model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Body(_)))
        .map(|binding| {
            model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
                .and_then(|appearance| appearance.visual_guid.clone())
                .expect("a bound appearance with a visual token")
        })
        .collect()
}

#[test]
fn a_painted_face_leaves_the_appearance_of_its_body() {
    let bytes = f3d_with_painted_face(&synthetic_geometry_smbh(), OTHER_VISUAL);
    assert_eq!(body_visuals(bytes), [BODY_VISUAL]);
}

#[test]
fn a_feature_appearance_leaves_the_appearance_of_the_body() {
    let bytes =
        f3d_with_appearance_record(&synthetic_geometry_smbh(), FEATURE_APPEARANCE, OTHER_VISUAL);
    assert_eq!(body_visuals(bytes), [BODY_VISUAL]);
}

/// The number of body bindings, and that of the losses for a body whose record
/// stores a visual token that the body does not state.
fn material_appearance(stated: MaterialAppearance) -> (usize, usize) {
    let result = decode(f3d_with_material_appearance(
        &synthetic_geometry_smbh(),
        stated,
    ));
    let losses = &result.report().losses;
    let unread = losses
        .iter()
        .filter(|loss| loss.code.local_code() == "material.body-appearance-unread")
        .count();
    let model = &result.ir().model;
    let bound = model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Body(_)))
        .count();
    (bound, unread)
}

#[test]
fn an_earlier_body_record_states_the_appearance_of_the_material() {
    let stated = MaterialAppearance {
        names_body: true,
        asset: true,
    };
    assert_eq!(material_appearance(stated), (1, 0));
}

#[test]
fn an_unread_appearance_of_a_body_charges_a_loss() {
    for (names_body, asset) in [(false, true), (true, false)] {
        let stated = MaterialAppearance { names_body, asset };
        assert_eq!(material_appearance(stated), (0, 1));
    }
}
