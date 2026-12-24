// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of a Base Feature with two renamed bodies.

/// Fusion writes the scene nodes of the bodies after both browser nodes, so
/// their record indices follow no body and no browser node.
#[test]
fn the_bodies_of_a_base_feature_state_their_stored_names() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/base_feature_two_named_bodies.f3d"
    ));
    let mut names = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.name.as_deref())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, [Some("K"), Some("L")]);
    let assumed = crate::loss::F3dLossCode::BodyDisplayNameAssumed.kind();
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == assumed));
}
