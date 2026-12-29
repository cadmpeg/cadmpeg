// SPDX-License-Identifier: Apache-2.0
//! The states that one resolver session gives for the features of a design.

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::refs::{Member, Position};

/// The corpus documents that hold a stored feature, and one with a long
/// timeline.
const DOCUMENTS: [&[u8]; 6] = [
    include_bytes!("../../../../corpus/f3d/base_feature_two_named_bodies.f3d"),
    include_bytes!("../../../../corpus/f3d/cut_paste_body_into_component.f3d"),
    include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d"),
    include_bytes!("../../../../corpus/f3d/mesh_cut_flip.f3d"),
    include_bytes!("../../../../corpus/f3d/mesh_separate_shells.f3d"),
    include_bytes!("../../../../corpus/f3d/1WireRGBWController.f3d"),
];

#[test]
fn one_session_gives_each_feature_the_usable_state_that_the_document_gives() {
    let limits = ResourceLimits::default();
    let mut states_of_stored_features = 0;
    for bytes in DOCUMENTS {
        let decoded = super::corpus_decode(bytes);
        let ir = decoded.ir();
        let mut session = ir.evaluation_resolver();
        let design = &ir.design;
        for scope in &design.scopes {
            let configuration = scope.active_configuration.as_ref();
            for feature in design.features.iter().chain(design.features.iter().rev()) {
                let at = Position::After(Member::Feature(feature.id.clone()));
                let given =
                    session.usable_state_at(&scope.definition, configuration, [&at], &limits);
                let expected = ir.usable_state_at(&scope.definition, configuration, [&at], &limits);
                assert_eq!(given, expected, "{}", feature.id);
                let is_stored = matches!(
                    feature.definition.operation,
                    FeatureOperation::Stored { .. }
                );
                if is_stored && matches!(given, Ok(Some(_))) {
                    states_of_stored_features += 1;
                }
            }
        }
    }
    assert!(states_of_stored_features > 0);
}
