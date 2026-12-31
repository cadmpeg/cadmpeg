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
        let features = pattern(&features);
        let PatternSeeds::Features { method: stated, .. } = &features.seeds else {
            panic!("expected feature seeds")
        };
        assert_eq!(*stated, Some(method));
        assert!(features.native_options.is_empty());
        assert!(features.source_settings.is_empty());
    }
    let bodies = stated(1, 2, DesignOperandRole::BODIES_B);
    assert!(!bodies.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
    assert_eq!(pattern(&bodies).source_settings.len(), 1);
    let faces = stated(1, 0, DesignOperandRole::BODIES_B);
    assert!(faces.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
}

/// A circular pattern with the stored Compute `option`, or without a read
/// payload.
fn circular_compute(option: Option<u32>) -> DesignParameterScope {
    let mut scope = circular_with(3, 1.5, option.map(|_| (false, Vec::new())), false);
    let DesignScopePayloadMut::CPattern(Some(stored)) = scope.payload_mut() else {
        panic!("circular pattern scope")
    };
    stored.compute_option = option.map(|value| Located { value, offset: 0 });
    scope
}

#[test]
fn the_compute_option_of_a_circular_pattern_stays_a_setting_of_body_and_face_seeds() {
    let name = cadmpeg_ir::codec_name!("f3d:compute_option");
    for option in 0..=2 {
        let stored = NativeOption::Integer(Dimension::Literal(i64::from(option)));
        for role in [DesignOperandRole::BODIES_A, DesignOperandRole::BODIES_B] {
            let stated = Document::new([circular_compute(Some(option))])
                .groups([group(0, 100, &[101], role)])
                .stated();
            assert!(!stated.noted(F3dLossCode::FeaturePatternOptimizedComputeAssumed));
            let FeatureOperation::Pattern(pattern) = &stated.operation else {
                panic!("expected a pattern")
            };
            match &pattern.seeds {
                PatternSeeds::Faces(_) => {
                    assert_eq!(pattern.native_options.get(&name), Some(&stored));
                    assert!(!pattern.source_settings.contains_key(&name));
                }
                PatternSeeds::Bodies { .. } => {
                    assert_eq!(pattern.source_settings.get(&name), Some(&stored));
                    assert!(!pattern.native_options.contains_key(&name));
                }
                PatternSeeds::Features { .. } => panic!("expected geometric seeds"),
            }
        }
    }
}

#[test]
fn an_unread_circular_payload_does_not_state_the_compute_option() {
    let stated = Document::new([circular_compute(None)])
        .groups([group(0, 100, &[101], DesignOperandRole::BODIES_B)])
        .stated();
    assert!(stated.marked && stated.lost("the Compute option"));
    let FeatureOperation::Pattern(pattern) = &stated.operation else {
        panic!("expected a pattern")
    };
    assert!(pattern.native_options.is_empty());
    assert!(pattern.source_settings.is_empty());
}
