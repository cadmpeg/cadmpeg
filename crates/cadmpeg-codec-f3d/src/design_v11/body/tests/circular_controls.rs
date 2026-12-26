// SPDX-License-Identifier: Apache-2.0
//! The Compute option and the seed kind of a circular pattern payload.

use super::*;
use cadmpeg_ir::design::ops::body::PatternMethod;

#[test]
fn a_circular_pattern_states_its_compute_option_and_seed_kind() {
    let stated = |option: u32, kind: u32, role| {
        let mut scope = circular(false);
        let DesignScopePayloadMut::CPattern(Some(stored)) = scope.payload_mut() else {
            panic!("circular pattern scope")
        };
        let word = |value| Some(Located { value, offset: 70 });
        (stored.compute_option, stored.seed_kind) = (word(option), word(kind));
        let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
        seed.try_edit(|draft| draft.history_state_id = Some(3))
            .unwrap();
        let groups = [group(0, 100, &[101], role)];
        Document::new([scope, seed])
            .groups(groups)
            .entities([entity(101, 40, None)])
            .stated()
    };
    let pattern = |stated: &Stated| {
        let FeatureOperation::Pattern(pattern) = &stated.operation else {
            panic!("expected a pattern")
        };
        pattern.clone()
    };
    for (option, method) in [
        (0, PatternMethod::Adjust { against: None }),
        (1, PatternMethod::Identical),
        (2, PatternMethod::Adjust { against: None }),
    ] {
        let features = stated(option, 1, DesignOperandRole::BODIES_A);
        assert!(!features.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
        assert_eq!(
            features.noted(F3dLossCode::FeaturePatternOptimizedComputeAssumed),
            option == 0
        );
        let PatternSeeds::Features { method: stated, .. } = &pattern(&features).seeds else {
            panic!("expected feature seeds")
        };
        assert_eq!(*stated, Some(method));
    }
    let bodies = stated(1, 2, DesignOperandRole::BODIES_B);
    assert!(!bodies.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
    assert_eq!(pattern(&bodies).source_settings.len(), 1);
    let faces = stated(1, 0, DesignOperandRole::BODIES_B);
    assert!(faces.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
}
