// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::records::feature::joint_motion::DesignJointActivation;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

#[test]
fn a_joint_feature_takes_the_suppression_of_its_motion_record() {
    let flag = |value| Located { value, offset: 0 };
    let stated = |ordinal, suppressed| DesignJointMotion {
        activation: Some(DesignJointActivation {
            locked: Some(flag(false)),
            suppressed: flag(suppressed),
            light_bulb: flag(true),
        }),
        ..motion(ordinal, &[2], None)
    };
    let scopes = [
        (11, DesignFeatureKind::Assemble),
        (21, DesignFeatureKind::Assemble),
        (31, DesignFeatureKind::Assemble),
        (41, DesignFeatureKind::Extrude),
        (51, DesignFeatureKind::Assemble),
        (61, DesignFeatureKind::Assemble),
        (71, DesignFeatureKind::Assemble),
        (81, DesignFeatureKind::Assemble),
        (91, DesignFeatureKind::Assemble),
        (101, DesignFeatureKind::Assemble),
        (111, DesignFeatureKind::Assemble),
        (121, DesignFeatureKind::Assemble),
        (131, DesignFeatureKind::Extrude),
        (141, DesignFeatureKind::AsBuilt),
        (151, DesignFeatureKind::AsBuilt),
    ]
    .map(|(ordinal, kind)| {
        let mut scope = DesignParameterScope::try_empty(&scope(ordinal), kind, ordinal).unwrap();
        scope.configured_suppression = match ordinal {
            51 | 121 => Some(true),
            61 | 71 => Some(false),
            _ => None,
        };
        let state = scope.feature_ordinal_offset() + 1;
        scope.tail_flags = match ordinal {
            101 | 121 | 131 | 141 | 151 => Some([false, false]),
            111 => Some([false, true]),
            _ => None,
        }
        .map(|suppression| {
            cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags {
                suppression,
                unevaluated: false,
                wide_state: None,
                state_offset: state,
                no_result: false,
                rolled_back: false,
                no_result_offset: state + 3,
                envelope_offset: None,
            }
        });
        scope.companion_suppressed = match ordinal {
            81 => Some(flag(false)),
            91 => Some(flag(true)),
            _ => None,
        };
        scope
    });
    let mut stored = scopes
        .iter()
        .map(|scope| crate::design::features::Feature {
            scope,
            id: FeatureId::mint(format!("f3d:model:feature#{}", scope.record_index)).unwrap(),
            ordinal: u64::from(scope.record_index),
            name: String::new(),
            suppressed: scope.record_index == 21,
            sketch: None,
        })
        .collect::<Vec<_>>();
    let motions = [
        stated(11, true),
        stated(21, false),
        motion(31, &[2], None),
        stated(41, true),
        stated(51, false),
        stated(61, false),
        stated(71, true),
        stated(81, true),
        stated(91, false),
        stated(101, true),
        stated(111, false),
        stated(121, false),
        stated(131, true),
        stated(141, true),
        stated(151, false),
    ];
    let mut losses = Vec::new();
    motion_suppression(&mut stored, &motions, &mut losses);
    assert_eq!(
        stored
            .iter()
            .map(|feature| feature.suppressed)
            .collect::<Vec<_>>(),
        [
            true, false, false, false, true, false, false, true, true, true, true, true, false,
            true, false
        ]
    );
    let conflicts = [71];
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        conflicts.map(|_| crate::loss::F3dLossCode::AssemblyJointSuppressionConflict.kind())
    );
    for (loss, ordinal) in losses.iter().zip(conflicts) {
        assert!(loss.message.contains(&scope(ordinal)), "{}", loss.message);
    }
}
