// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of a limited joint with an offset on its free axis, driven
//! away from the offset position.

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Joint, JointKind, JointMotion, JointOffset};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::transform::Transform;

use super::fusion_joint_record_lanes::literal_bounds;
use super::{assert_valid, decode};
use crate::loss::F3dLossCode;

fn the_joint(ir: &CadIr) -> (&Joint, &JointOffset, &AxisLimits) {
    let mut joints = ir.design.features.iter().filter_map(|feature| {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            return None;
        };
        let JointKind::Motion { offset, limits, .. } = &joint.kind else {
            panic!("a motion joint: {joint:?}")
        };
        let [limits] = limits.as_slice() else {
            panic!("one limited freedom: {limits:?}")
        };
        Some((joint.as_ref(), offset, limits))
    });
    let joint = joints.next().expect("the joint");
    assert!(joints.next().is_none(), "one joint");
    joint
}

fn assert_placed(ir: &CadIr, joint: &Joint, second_in_first: [[f64; 4]; 3]) {
    let [first, second] = joint
        .placed_frames(|id| {
            let mut occurrences = ir.model.occurrences.iter();
            occurrences
                .find(|occurrence| occurrence.id == *id)?
                .transform
        })
        .expect("two placed frames");
    let expected = first
        .compose(Transform::affine(second_in_first).unwrap())
        .unwrap();
    assert!(
        second.agrees_with(expected, 1e-6, 1e-9),
        "{second:?} {expected:?}"
    );
}

#[test]
fn a_revolute_joint_states_its_limits_from_the_coincident_frames() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_revolute_angle_offset_limits.f3d");
    let result = decode(bytes.to_vec());
    assert_valid(&result);
    let (joint, offset, limits) = the_joint(result.ir());
    assert!(matches!(
        joint.kind,
        JointKind::Motion {
            motion: JointMotion::Revolute { axis: FrameAxis::Z },
            ..
        }
    ));
    let Some(Dimension::Literal(angle)) = &offset.angle else {
        panic!("a literal angle: {offset:?}")
    };
    assert!((angle.get() + 20f64.to_radians()).abs() < 1e-9);
    let AxisLimits::Rotation {
        axis: FrameAxis::Z,
        limits: Some(bounds),
        rest: None,
    } = limits
    else {
        panic!("a range about z: {limits:?}")
    };
    let (minimum, maximum) = literal_bounds(bounds, cadmpeg_ir::scalar::Angle::get);
    assert!((minimum + 80f64.to_radians()).abs() < 1e-9);
    assert!((maximum - 10f64.to_radians()).abs() < 1e-9);
    let (sin, cos) = (-45f64).to_radians().sin_cos();
    assert_placed(
        result.ir(),
        joint,
        [
            [cos, -sin, 0.0, 0.0],
            [sin, cos, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    );
    assert_no_assumed_limits(&result.report().losses);
}

#[test]
fn a_slider_states_its_limits_from_the_coincident_frames() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_slider_offset_limits.f3d");
    let result = decode(bytes.to_vec());
    assert_valid(&result);
    let (joint, offset, limits) = the_joint(result.ir());
    assert!(matches!(
        joint.kind,
        JointKind::Motion {
            motion: JointMotion::Slider { axis: FrameAxis::Z },
            ..
        }
    ));
    let Some(Dimension::Literal(along)) = &offset.z else {
        panic!("a literal offset: {offset:?}")
    };
    assert!((along.get() + 5.0).abs() < 1e-9);
    let AxisLimits::Translation {
        axis: FrameAxis::Z,
        limits: Some(bounds),
        rest: None,
    } = limits
    else {
        panic!("a range along z: {limits:?}")
    };
    let (minimum, maximum) = literal_bounds(bounds, cadmpeg_ir::scalar::Length::get);
    assert!((minimum + 20.0).abs() < 1e-9);
    assert!(maximum.abs() < 1e-9);
    assert_placed(
        result.ir(),
        joint,
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, -11.0],
        ],
    );
    assert_no_assumed_limits(&result.report().losses);
}

fn assert_no_assumed_limits(losses: &[cadmpeg_ir::report::loss::LossNote]) {
    let assumed = F3dLossCode::AssemblyJointLimitsAssumed.kind();
    assert!(
        losses.iter().all(|loss| loss.code != assumed),
        "{losses:#?}"
    );
}
