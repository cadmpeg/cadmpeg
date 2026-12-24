// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose `Assemble` scopes store associated tail references
//! with a closing self-reference, and the state of a suppressed joint.

use cadmpeg_test_support::decode::demanding;
use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::F3dCodec;

#[test]
fn an_assemble_scope_with_associated_tail_references_projects_its_joint() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_revolute_limits.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
            )
        })
        .count();
    assert_eq!(joints, 1);

    // The associated references name the scope and its second connector's
    // construction.
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut joints = native.design_parameter_scopes.iter().filter_map(|scope| {
        scope.assembly_alignment().and_then(|alignment| {
            alignment
                .tail_links
                .as_ref()
                .map(|run| (scope, alignment, run))
        })
    });
    let (scope, alignment, links) = joints.next().expect("a scope with associated references");
    assert!(joints.next().is_none());
    let operand_frames = alignment.operand_frames().expect("operand frames");
    let targets = links
        .references
        .iter()
        .map(|reference| reference.value)
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        [scope.record_index, operand_frames[1].reference_record_index]
    );

    // The version-6 joint record states its motion in one lane: a revolute
    // joint with limits -30 to 60 degrees.
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != crate::loss::F3dLossCode::AssemblyJointMotionUndecoded.kind()),
        "{:#?}",
        result.report().losses
    );
    let joints = super::fusion_joint_record_lanes::joint_motions(result.ir());
    let [(
        cadmpeg_ir::design::ops::shared::JointMotion::Revolute {
            axis: cadmpeg_ir::design::construction::FrameAxis::Z,
        },
        limits,
    )] = joints.as_slice()
    else {
        panic!("one revolute joint: {joints:?}")
    };
    let [cadmpeg_ir::design::ops::shared::AxisLimits::Rotation {
        limits: Some(bounds),
        ..
    }] = limits.as_slice()
    else {
        panic!("rotation limits: {limits:?}")
    };
    let (minimum, maximum) =
        super::fusion_joint_record_lanes::literal_bounds(bounds, cadmpeg_ir::scalar::Angle::get);
    assert!((minimum + 30f64.to_radians()).abs() < 1e-12, "{limits:?}");
    assert!((maximum - 60f64.to_radians()).abs() < 1e-12, "{limits:?}");
}

#[test]
fn geometry_depth_charges_omitted_joints() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_revolute_limits.f3d");
    let result = demanding(
        &F3dCodec,
        &bytes[..],
        cadmpeg_core::decode::DecodeDepth::Geometry,
    )
    .unwrap();
    assert!(result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "decode/depth.not-delivered"
            && loss.message.contains("design")));
}

#[test]
fn a_joint_with_a_suppressed_timeline_item_projects_suppressed_without_an_assumption() {
    let bytes = include_bytes!("../../../../corpus/f3d/joint_suppressed.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let joints = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
            )
        })
        .collect::<Vec<_>>();
    let [joint] = joints.as_slice() else {
        panic!("one joint: {joints:#?}")
    };
    assert_eq!(
        joint.suppressed,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(true))
    );

    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let flags = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.assembly_alignment().is_some())
        .map(|scope| scope.tail_flags.expect("the state of the feature"))
        .collect::<Vec<_>>();
    let [flags] = flags.as_slice() else {
        panic!("one joint scope: {flags:#?}")
    };
    assert_eq!(flags.stored_state(), [1, 1, 0]);
    assert!(flags.no_result);
    assert!(!flags.rolled_back);

    // The motion record has no parent; its base level names the joint.
    let [motion] = native.design_joint_motions.as_slice() else {
        panic!("one joint motion: {:#?}", native.design_joint_motions)
    };
    let state = motion.activation.expect("the state of the joint");
    assert!(state.locked.is_none());
    assert!(!state.suppressed.value && state.light_bulb.value);

    for code in [
        crate::loss::F3dLossCode::AssemblyJointSuppressionAssumed,
        crate::loss::F3dLossCode::AssemblyConnectorOperandsAssumed,
        crate::loss::F3dLossCode::AssemblyJointActivationAssumed,
        crate::loss::F3dLossCode::AssemblyJointMotionRecordUnbound,
    ] {
        assert!(
            result
                .report()
                .losses
                .iter()
                .all(|loss| loss.code != code.kind()),
            "{:#?}",
            result.report().losses
        );
    }
}
