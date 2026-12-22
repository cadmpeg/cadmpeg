// SPDX-License-Identifier: Apache-2.0
//! The appearance that a body keeps beside the appearance records of its
//! faces and features.

use cadmpeg_ir::appearance::AppearanceTarget;

use super::decode;
use crate::test_support::appearance_fixture::{
    f3d_with_appearance_record, f3d_with_painted_face, BODY_VISUAL, FEATURE_APPEARANCE,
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
    let bytes = f3d_with_appearance_record(
        &synthetic_geometry_smbh(),
        FEATURE_APPEARANCE,
        OTHER_VISUAL,
    );
    assert_eq!(body_visuals(bytes), [BODY_VISUAL]);
}
