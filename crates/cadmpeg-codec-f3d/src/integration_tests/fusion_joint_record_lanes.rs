// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose joint records store their freedoms in lanes.

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, JointKind, JointMotion};

use super::decode;
use crate::loss::F3dLossCode;

/// The motion and the limits of each design joint, in feature order.
pub(super) fn joint_motions(
    ir: &cadmpeg_ir::document::CadIr,
) -> Vec<(JointMotion, Vec<AxisLimits>)> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => match &joint.kind {
                JointKind::Motion { motion, limits, .. } => Some((motion.clone(), limits.clone())),
                kind => panic!("a motion joint: {kind:?}"),
            },
            _ => None,
        })
        .collect()
}

/// The literal minimum and maximum of a bounds entry.
pub(super) fn literal_bounds<Q: Copy + std::fmt::Debug>(
    bounds: &Bounds<Q>,
    get: impl Fn(Q) -> f64,
) -> (f64, f64) {
    let value = |dimension: &Option<Dimension<Q>>| match dimension {
        Some(Dimension::Literal(value)) => get(*value),
        other => panic!("a literal bound: {other:?}"),
    };
    (value(&bounds.min), value(&bounds.max))
}

#[test]
fn joint_record_lanes_select_the_joint_kind_and_limits() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d").to_vec());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let joints = joint_motions(result.ir());
    let motions = joints
        .iter()
        .map(|(motion, _)| motion.clone())
        .collect::<Vec<_>>();
    // Timeline order: rigid, revolute, slider, cylindrical, pin-slot, planar,
    // ball, limited revolute, limited slider.
    assert_eq!(
        motions,
        [
            JointMotion::Rigid,
            JointMotion::Revolute { axis: FrameAxis::Z },
            JointMotion::Slider { axis: FrameAxis::Z },
            JointMotion::Cylindrical { axis: FrameAxis::Z },
            JointMotion::PinSlot {
                axis: FrameAxis::Z,
                slide: FrameAxis::X
            },
            JointMotion::Planar { axis: FrameAxis::Z },
            JointMotion::Ball,
            JointMotion::Revolute { axis: FrameAxis::Z },
            JointMotion::Slider { axis: FrameAxis::Z },
        ],
    );
    assert!(joints[1].1.is_empty(), "{:?}", joints[1].1);
    let [AxisLimits::Rotation {
        axis: FrameAxis::Z,
        limits: Some(angular),
        ..
    }] = joints[7].1.as_slice()
    else {
        panic!("rotation limits: {:?}", joints[7].1)
    };
    let (minimum, maximum) = literal_bounds(angular, cadmpeg_ir::scalar::Angle::get);
    assert!((minimum + 30f64.to_radians()).abs() < 1e-12);
    assert!((maximum - 60f64.to_radians()).abs() < 1e-12);
    let [AxisLimits::Translation {
        axis: FrameAxis::Z,
        limits: Some(linear),
        ..
    }] = joints[8].1.as_slice()
    else {
        panic!("translation limits: {:?}", joints[8].1)
    };
    let (minimum, maximum) = literal_bounds(linear, cadmpeg_ir::scalar::Length::get);
    assert!((minimum + 5.0).abs() < 1e-12);
    assert!((maximum - 20.0).abs() < 1e-12);
}

/// The joints were made in `Component1`, before the later of its components:
/// each belongs to it and picks the occurrences that it holds.
#[test]
fn joints_made_in_a_component_belong_to_it() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/joint_record_freedom_lanes.f3d").to_vec());
    let ir = result.ir();
    let owners = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => {
                assert!(!format!("{joint:?}").contains("InContext"), "{joint:?}");
                Some(feature.component.as_ref())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let component = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.label.as_deref() == Some("Component1"))
        .expect("Component1");
    assert_eq!(owners, [Some(&component.id); 9]);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::AssemblyJointOwnerUnread.kind()));
}
