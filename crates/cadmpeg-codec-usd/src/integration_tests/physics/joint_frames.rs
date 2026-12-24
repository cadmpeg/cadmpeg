// SPDX-License-Identifier: Apache-2.0
//! The frame of each side of a written joint.

use cadmpeg_ir::design::construction::{ConstructionInput, FrameAxis};
use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind, JointMotion};
use cadmpeg_ir::design::selection::{Anchor, PickContext, PickTarget, Picked, Selection};

use super::{close, joint_feature, joints, LAYER};
use crate::test_support::{decode, encode};

/// A side whose pick is an element of a component, and whose frame is the
/// resolved one, is written on that component.
#[test]
fn a_joint_side_on_an_element_is_written_at_its_resolved_frame() {
    let (mut ir, _, _) = decode(LAYER).into_parts();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    let (path, _) = joint.connectors[0].component_frame().unwrap();
    let context = path.cloned().map(PickContext::Occurrence);
    let JointConnector::Frame(frame) = &mut joint.connectors[0] else {
        panic!("frame connector")
    };
    frame.inputs = vec![ConstructionInput {
        role: None,
        ..ConstructionInput::coincident(Selection::one(
            Anchor::Current,
            Picked {
                context,
                ..Picked::new(PickTarget::Native { within: None })
            },
        ))
    }];
    frame.after.clear();
    let (text, _) = encode(&ir);
    assert!(
        text.contains("def PhysicsRevoluteJoint \"Hinge\""),
        "{text}"
    );
    let again = decode(&text);
    let (Some(_), frame) = crate::joint::side(&joints(again.ir())[0].connectors[0]).unwrap() else {
        panic!("a side on a component")
    };
    let origin = frame.affine_rows().map(|row| row[3]);
    assert!(close(origin[0], 10.0) && close(origin[1], 20.0) && close(origin[2], 30.0));
}

/// The two frames of a USD joint coincide, so the z axes of an opposed pair
/// agree in the layer.
#[test]
fn the_second_frame_of_an_opposed_joint_is_turned_over() {
    let axis = |ir: &cadmpeg_ir::CadIr| {
        let (_, frame) = crate::joint::side(&joints(ir)[0].connectors[1]).unwrap();
        frame.affine_rows().map(|row| row[2])
    };
    let (mut ir, _, _) = decode(LAYER).into_parts();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    let JointKind::Motion {
        motion,
        limits,
        drives,
        ..
    } = &mut joint.kind
    else {
        panic!("motion joint")
    };
    *motion = JointMotion::Revolute { axis: FrameAxis::Z };
    limits.clear();
    drives.clear();
    let [x, y, z] = axis(decode(&encode(&ir).0).ir());
    joint_feature(&mut ir, "/A/Hinge").alignment = Some(Alignment::Opposed);
    let opposed = axis(decode(&encode(&ir).0).ir());
    for (found, expected) in opposed.into_iter().zip([-x, -y, -z]) {
        assert!(close(found, expected), "{opposed:?}");
    }
}
