// SPDX-License-Identifier: Apache-2.0
//! The start point, the Compute option and the assumed frame of path patterns.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{PatternMethod, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{InstanceOrientation, PatternLayout, RunSides, Spacing};
use cadmpeg_ir::design::options::SymmetricMeasure;
use cadmpeg_ir::design::parameter::ParameterValue;

use super::{entity, group, path_document, path_pattern, path_settings};
use crate::loss::F3dLossCode;
use crate::records::identity::Located;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// A start point that is not the start of the path displaces the instances, so
/// no pitch and no side of the seed is stated.
#[test]
fn a_path_pattern_with_a_start_point_keeps_its_spacing_native() {
    for (fraction, symmetric, total) in [
        (Some(0.5), false, Some(false)),
        (Some(0.5), false, None),
        (Some(0.5), true, Some(false)),
        (Some(1.0), false, Some(true)),
        (None, false, Some(false)),
    ] {
        let mut document = path_document(false);
        let settings = path_settings(&mut document);
        settings.start_fraction = fraction.map(|value| Located {
            value: crate::test_support::real(value),
            offset: 0,
        });
        settings.symmetric.as_mut().unwrap().value = symmetric;
        settings.total_extent = total.map(|value| Located { value, offset: 0 });
        document.parameters[0].value = Some(ParameterValue::Integer(3));
        let stated = document.stated();
        assert!(stated.lost("a start point that is not the start of the path"));
        let FeatureOperation::Pattern(pattern) = &stated.operation else {
            panic!("expected a pattern")
        };
        let PatternLayout::Path {
            run, orientation, ..
        } = &pattern.layout
        else {
            panic!("expected a path layout")
        };
        assert_eq!(
            run.spacing,
            Spacing::Native(cadmpeg_core::nonblank_literal!("f3d:path_spacing"))
        );
        assert_eq!(
            run.sides,
            symmetric.then_some(RunSides::Symmetric {
                count: Some(SymmetricMeasure::Total),
                extent: None,
            })
        );
        assert_eq!(*orientation, Some(InstanceOrientation::Fixed));
        let mut options = vec![
            "f3d:path_count",
            "f3d:path_distance",
            "f3d:path_flipped",
            "f3d:path_start",
        ];
        options.extend(fraction.map(|_| "f3d:path_start_fraction"));
        options.extend(total.map(|_| "f3d:path_total_extent"));
        assert_eq!(
            pattern
                .native_options
                .keys()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            options
        );
    }
}

/// The Compute option is the method of feature seeds, and a setting of other
/// seeds.
#[test]
fn a_path_pattern_states_its_compute_option() {
    let adjust = PatternMethod::Adjust { against: None };
    for (option, expected) in [
        (Some(0), Some(adjust.clone())),
        (Some(1), Some(PatternMethod::Identical)),
        (Some(2), Some(adjust)),
        (None, None),
    ] {
        for features in [true, false] {
            let mut document = path_document(false);
            if features {
                document = document.entities([entity(336, 40, None)]);
                document.records.design_construction_operand_groups[1] =
                    group(1, 335, &[336], DesignOperandRole::BODIES_A);
            }
            path_settings(&mut document).compute_option =
                option.map(|value| Located { value, offset: 0 });
            let stated = document.stated();
            assert_eq!(stated.lost("the Compute option"), option.is_none());
            assert_eq!(
                stated.noted(F3dLossCode::FeaturePatternOptimizedComputeAssumed),
                features && option == Some(0)
            );
            let FeatureOperation::Pattern(pattern) = &stated.operation else {
                panic!("expected a pattern")
            };
            let setting = pattern
                .source_settings
                .get(&cadmpeg_ir::codec_name!("f3d:compute_option"));
            if let PatternSeeds::Features { method, .. } = &pattern.seeds {
                assert!(features && setting.is_none());
                assert_eq!(*method, expected);
            } else {
                assert!(!features);
                assert_eq!(setting.is_some(), option.is_some());
            }
        }
    }
}

/// Settings that are read at fixed places are stated and charged.
#[test]
fn path_settings_of_an_assumed_frame_are_charged() {
    let mut document = path_document(false);
    path_settings(&mut document).assumed_frame = true;
    let stated = document.stated();
    assert!(stated.complete());
    assert!(stated.noted(F3dLossCode::FeaturePathPatternSettingsFrameAssumed));
    assert!(!path_pattern(false).noted(F3dLossCode::FeaturePathPatternSettingsFrameAssumed));
}
