// SPDX-License-Identifier: Apache-2.0
//! Two CC0 Fusion saves of the same two components, joined by a rigid as-built
//! joint and by a rigid group.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::RigidGroup;
use cadmpeg_ir::design::ops::shared::{Joint, JointKind, JointMotion};

use super::decode;
use crate::loss::F3dLossCode;
use crate::test_support::native_fixture::f3d_native;

/// The joints and the rigid groups of a save whose scope in the rigid-group
/// layout has the kind code `code`. The save charges no assumed kind, and its
/// native records validate.
fn operations(bytes: &[u8], code: u32) -> (Vec<Joint>, Vec<RigidGroup>) {
    let result = decode(bytes.to_vec());
    let ir = result.ir();
    let codes = f3d_native(ir)
        .design_parameter_scopes
        .iter()
        .filter_map(|scope| scope.assembly_alignment()?.joint_code)
        .map(|code| code.value)
        .collect::<Vec<_>>();
    assert_eq!(codes, [code]);
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, ir).unwrap()
    });
    assert!(
        findings
            .iter()
            .all(|finding| finding.severity != cadmpeg_ir::report::Severity::Error),
        "{findings:#?}"
    );
    let losses = &result.report().losses;
    for assumed in [
        F3dLossCode::AssemblyRigidGroupAssumed,
        F3dLossCode::AssemblyRigidJointAssumed,
    ] {
        assert!(
            losses.iter().all(|loss| loss.code != assumed.kind()),
            "{losses:#?}"
        );
    }
    let mut joints = Vec::new();
    let mut groups = Vec::new();
    for feature in &ir.design.features {
        match &feature.definition.operation {
            FeatureOperation::Joint(joint) => joints.push(joint.as_ref().clone()),
            FeatureOperation::RigidGroup(group) => groups.push(group.as_ref().clone()),
            _ => {}
        }
    }
    (joints, groups)
}

#[test]
fn the_kind_code_tells_a_rigid_as_built_joint_from_a_rigid_group() {
    let (joints, groups) = operations(
        include_bytes!("../../../../corpus/f3d/as_built_rigid_joint.f3d"),
        0,
    );
    let [joint] = joints.as_slice() else {
        panic!("one joint: {joints:?}")
    };
    assert!(
        matches!(
            joint.kind,
            JointKind::Motion {
                motion: JointMotion::Rigid,
                ..
            }
        ),
        "{joint:?}"
    );
    assert!(groups.is_empty(), "{groups:?}");

    let (joints, groups) = operations(
        include_bytes!("../../../../corpus/f3d/rigid_group_pair.f3d"),
        11,
    );
    assert!(joints.is_empty(), "{joints:?}");
    let [group] = groups.as_slice() else {
        panic!("one rigid group: {groups:?}")
    };
    assert_eq!(group.members.len(), 2, "{group:?}");
}
