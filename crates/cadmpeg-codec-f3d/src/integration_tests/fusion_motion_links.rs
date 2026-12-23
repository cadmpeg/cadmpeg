// SPDX-License-Identifier: Apache-2.0
//! Two CC0 Fusion saves of a motion link between a revolute joint and a
//! revolute as-built joint, which differ in the direction of the link.

use std::collections::BTreeSet;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Coupling, Joint, JointKind, JointMotion};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

fn joint(feature: &Feature) -> Option<&Joint> {
    match &feature.definition.operation {
        FeatureOperation::Joint(joint) => Some(joint),
        _ => None,
    }
}

/// 30 degrees of the first joint turn the second one by 60 degrees, and the
/// reversed link turns it the other way.
#[test]
fn a_motion_link_is_a_coupling_of_its_two_joints() {
    for (bytes, expected) in [
        (
            &include_bytes!("../../../../corpus/f3d/motion_link_same_direction.f3d")[..],
            2.0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/motion_link_reversed.f3d")[..],
            -2.0,
        ),
    ] {
        let result = super::decode(bytes.to_vec());
        super::assert_valid(&result);
        let ir = result.ir();
        let couplings = ir
            .design
            .features
            .iter()
            .filter_map(joint)
            .filter_map(|joint| match &joint.kind {
                JointKind::Coupling { coupling, joints } => Some((joint, coupling, joints)),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [(link, coupling, Some(coupled))] = couplings.as_slice() else {
            panic!("one coupling: {couplings:?}")
        };
        let Coupling::Gear {
            ratio: Some(Dimension::Literal(ratio)),
            ..
        } = coupling
        else {
            panic!("a gear ratio: {coupling:?}")
        };
        assert!((ratio.get() - expected).abs() < 1e-12, "{ratio:?}");

        let Picks::Named(picks) = &coupled.picks else {
            panic!("named joints: {coupled:?}")
        };
        let scopes = picks
            .as_slice()
            .iter()
            .map(|pick| {
                let PickTarget::Feature(id) = &pick.target else {
                    panic!("a joint feature: {pick:?}")
                };
                let mut features = ir.design.features.iter();
                let hinge = features.find(|feature| feature.id == *id).unwrap();
                assert!(matches!(
                    joint(hinge).unwrap().kind,
                    JointKind::Motion {
                        motion: JointMotion::Revolute { .. },
                        ..
                    }
                ));
                hinge.name.as_deref().unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(scopes, ["Assemble1", "As-built1"]);

        // The two values of the link stay bound to their parameters.
        let bound = link
            .native_options
            .values()
            .filter_map(|option| match option {
                NativeOption::Angle(Dimension::Parameter(parameter)) => Some(parameter),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let mut values = ir
            .design
            .parameters
            .iter()
            .filter(|parameter| bound.contains(&parameter.id))
            .filter_map(|parameter| Some(parameter.name.as_ref()?.as_str()))
            .collect::<Vec<_>>();
        values.sort_unstable();
        assert_eq!(values, ["d10", "d9"]);
    }
}
