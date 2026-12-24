// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of a motion link between a revolute joint and an as-built
//! joint: a reversed link to a revolute joint, and a link to a slider.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Coupling, Joint, JointKind, JointMotion};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::document::CadIr;

const DIRECTION_LOSS: &str = "f3d/assembly.motion-link-direction-assumed";

fn joint(feature: &Feature) -> Option<&Joint> {
    match &feature.definition.operation {
        FeatureOperation::Joint(joint) => Some(joint),
        _ => None,
    }
}

/// The coupling of the one motion link of `ir`, the names and the motions of
/// the joints it picks, and its joint feature.
fn link(ir: &CadIr) -> (&Coupling, Vec<(&str, &JointMotion)>, &Joint) {
    let mut couplings = ir.design.features.iter().filter_map(|feature| {
        let link = joint(feature)?;
        match &link.kind {
            JointKind::Coupling { coupling, joints } => Some((link, coupling, joints.as_ref()?)),
            _ => None,
        }
    });
    let (link, coupling, coupled) = couplings.next().expect("the coupling");
    assert!(couplings.next().is_none(), "one coupling");
    let Picks::Named(picks) = &coupled.picks else {
        panic!("named joints: {coupled:?}")
    };
    let members = picks
        .as_slice()
        .iter()
        .map(|pick| {
            let PickTarget::Feature(id) = &pick.target else {
                panic!("a joint feature: {pick:?}")
            };
            let mut features = ir.design.features.iter();
            let member = features.find(|feature| feature.id == *id).unwrap();
            let JointKind::Motion { motion, .. } = &joint(member).unwrap().kind else {
                panic!("a joint with a motion: {member:?}")
            };
            (member.name.as_deref().unwrap(), motion)
        })
        .collect();
    (coupling, members, link)
}

/// Whether an option of `link` binds the parameter `name`, and as an angle.
fn binds_an_angle(ir: &CadIr, link: &Joint, name: &str) -> Option<bool> {
    link.native_options.values().find_map(|option| {
        let (id, angle) = match option {
            NativeOption::Angle(Dimension::Parameter(id)) => (id, true),
            NativeOption::Length(Dimension::Parameter(id)) => (id, false),
            _ => return None,
        };
        let mut parameters = ir.design.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id == *id)?;
        (parameter.name.as_ref()?.as_str() == name).then_some(angle)
    })
}

/// 30 degrees of the first joint are linked to 60 degrees of the second.
#[test]
fn a_reversed_motion_link_of_two_revolute_joints_is_a_gear_with_a_negative_ratio() {
    let bytes = include_bytes!("../../../../corpus/f3d/motion_link_reversed.f3d");
    let result = super::decode(bytes.to_vec());
    super::assert_valid(&result);
    let ir = result.ir();
    let (coupling, members, link) = link(ir);
    let Coupling::Gear {
        ratio: Some(Dimension::Literal(ratio)),
        ..
    } = coupling
    else {
        panic!("a gear ratio: {coupling:?}")
    };
    assert!((ratio.get() + 2.0).abs() < 1e-12, "{ratio:?}");
    assert!(matches!(
        members.as_slice(),
        [
            ("Revolute 1", JointMotion::Revolute { .. }),
            ("Revolute 2", JointMotion::Revolute { .. }),
        ]
    ));
    // The two values of the link stay bound to their parameters.
    assert_eq!(binds_an_angle(ir, link, "d9"), Some(true));
    assert_eq!(binds_an_angle(ir, link, "d10"), Some(true));
    let mut losses = result.report().losses.iter();
    assert!(losses.any(|loss| loss.code.to_string() == DIRECTION_LOSS));
}

/// 30 degrees of the first joint are linked to 5 mm of the second.
#[test]
fn a_motion_link_of_a_revolute_joint_and_a_slider_is_a_rack_and_pinion() {
    let bytes = include_bytes!("../../../../corpus/f3d/motion_link_revolute_slider.f3d");
    let result = super::decode(bytes.to_vec());
    super::assert_valid(&result);
    let ir = result.ir();
    let (coupling, members, link) = link(ir);
    let Coupling::RackPinion {
        ratio: Some(Dimension::Literal(ratio)),
        pitch_radius: None,
    } = coupling
    else {
        panic!("the ratio of a rack and pinion: {coupling:?}")
    };
    let expected = 30_f64.to_radians() / 5.0;
    assert!((ratio.get() - expected).abs() < 1e-12, "{ratio:?}");
    assert!(matches!(
        members.as_slice(),
        [
            ("Revolute 1", JointMotion::Revolute { .. }),
            ("Slider 2", JointMotion::Slider { .. }),
        ]
    ));
    assert_eq!(binds_an_angle(ir, link, "d9"), Some(true));
    assert_eq!(binds_an_angle(ir, link, "d10"), Some(false));
    let mut losses = result.report().losses.iter();
    assert!(losses.any(|loss| loss.code.to_string() == DIRECTION_LOSS));
}
