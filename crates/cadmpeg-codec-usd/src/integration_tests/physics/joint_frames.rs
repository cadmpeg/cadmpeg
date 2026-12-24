// SPDX-License-Identifier: Apache-2.0
//! The frame of each side of a written joint.

use cadmpeg_ir::design::construction::{ConstructionInput, FrameAxis};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::shared::{
    Alignment, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::{Anchor, PickContext, PickTarget, Picked, Selection};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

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

type Rows = [[f64; 4]; 3];

fn transform(rows: Rows) -> Transform {
    Transform::affine(rows).unwrap()
}

/// The half turns that carry a frame onto itself: about no axis, x, y and z.
const HALF_TURNS: [[f64; 3]; 4] = [
    [1.0, 1.0, 1.0],
    [1.0, -1.0, -1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
];

fn half_turn([x, y, z]: [f64; 3]) -> Transform {
    transform([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
}

/// The transform of an occurrence of `ir`, the identity where it states none.
fn placement(ir: &CadIr) -> impl Fn(&OccurrenceId) -> Option<Transform> + '_ {
    |id| {
        let mut occurrences = ir.model.occurrences.iter();
        let occurrence = occurrences.find(|occurrence| occurrence.id == *id)?;
        Some(occurrence.transform.unwrap_or_else(Transform::identity))
    }
}

/// The model of [`LAYER`] with one joint of `motion`, `offset` and
/// `alignment`, whose second frame lies at `apart` in the first.
fn displaced(
    motion: JointMotion,
    offset: JointOffset,
    alignment: Option<Alignment>,
    apart: Transform,
) -> CadIr {
    let (mut ir, _, _) = decode(LAYER).into_parts();
    let arm = crate::ids::occurrence("/A/Arm");
    for occurrence in &mut ir.model.occurrences {
        if occurrence.id == arm {
            occurrence.transform = Some(transform([
                [0.0, 0.0, 1.0, 40.0],
                [1.0, 0.0, 0.0, -10.0],
                [0.0, 1.0, 0.0, 25.0],
            ]));
        }
    }
    let [first, second] = joint_feature(&mut ir, "/A/Hinge")
        .clone()
        .placed_frames(placement(&ir))
        .unwrap();
    let joint = joint_feature(&mut ir, "/A/Hinge");
    let (path, frame) = joint.connectors[1].component_frame().unwrap();
    let frame = [second.try_inverse_affine().unwrap(), first, apart]
        .into_iter()
        .fold(frame, |frame, step| frame.compose(step).unwrap());
    joint.connectors[1] = JointConnector::on_component(path.cloned(), Anchor::Current, frame);
    joint.kind = JointKind::Motion {
        motion,
        axes: None,
        offset,
        limits: Vec::new(),
        drives: Vec::new(),
    };
    joint.alignment = alignment;
    ir
}

/// The frames of the one joint of `text` in the world.
fn written_frames(text: &str) -> [Transform; 2] {
    let again = decode(text);
    let ir = again.ir();
    let [joint] = joints(ir)[..] else {
        panic!("one joint: {text}")
    };
    joint.placed_frames(placement(ir)).unwrap()
}

/// The frames of a USD joint coincide where its coordinates are zero, so a
/// displacement that the joint locks is part of the written frames and the
/// placed parts stay where they are.
#[test]
fn the_written_frames_of_a_displaced_joint_meet() {
    let length = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
    let about = |angle: f64| {
        let (sin, cos) = angle.sin_cos();
        transform([
            [cos, -sin, 0.0, 3.0],
            [sin, cos, 0.0, -2.0],
            [0.0, 0.0, 1.0, 10.0],
        ])
    };
    let z = FrameAxis::Z;
    for (motion, angle, prim) in [
        (JointMotion::Rigid, 0.7, "PhysicsFixedJoint"),
        (
            JointMotion::Revolute { axis: z },
            0.0,
            "PhysicsRevoluteJoint",
        ),
        (JointMotion::Ball, 0.0, "PhysicsSphericalJoint"),
    ] {
        for (alignment, sense) in [
            (Alignment::Aligned, HALF_TURNS[0]),
            (Alignment::Opposed, HALF_TURNS[1]),
        ] {
            let offset = JointOffset {
                x: length(3.0),
                y: length(-2.0),
                z: length(10.0),
                angle: Some(Dimension::Literal(Angle::new(angle).unwrap())),
            };
            let apart = about(angle).compose(half_turn(sense)).unwrap();
            let ir = displaced(motion.clone(), offset, Some(alignment.clone()), apart);
            let (text, report) = encode(&ir);
            assert!(text.contains(&format!("def {prim} \"Hinge\"")), "{text}");
            let [first, second] = written_frames(&text);
            assert!(
                first.agrees_with(second, 1e-4, 1e-5),
                "{motion:?} {alignment:?}: {first:?} {second:?}"
            );
            assert!(
                !report
                    .losses
                    .iter()
                    .any(|loss| loss.message.contains("joint properties")),
                "{:#?}",
                report.losses
            );
        }
    }
}

/// The turn of a slider lies on its second frame, because the slider moves
/// along an axis of the first.
#[test]
fn a_turned_slider_moves_along_the_axis_of_its_first_frame() {
    let quarter = transform([
        [0.0, -1.0, 0.0, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    let offset = JointOffset {
        x: None,
        y: None,
        z: None,
        angle: Some(Dimension::Literal(
            Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )),
    };
    let motion = JointMotion::Slider { axis: FrameAxis::X };
    let mut ir = displaced(motion, offset, Some(Alignment::Aligned), quarter);
    let along = |frame: Transform, column: usize| frame.affine_rows().map(|row| row[column]);
    let stated = joint_feature(&mut ir, "/A/Hinge").clone();
    let [axis, _] = stated.placed_frames(placement(&ir)).unwrap();
    let [first, second] = written_frames(&encode(&ir).0);
    assert!(
        first.agrees_with(second, 1e-4, 1e-5),
        "{first:?} {second:?}"
    );
    // A written slider moves along z.
    for (found, expected) in along(first, 2).into_iter().zip(along(axis, 0)) {
        assert!(close(found, expected), "{first:?}");
    }
}

/// The placed frames give the sense of a joint that states none, so its
/// parts are not turned over.
#[test]
fn a_rigid_joint_without_a_stated_sense_keeps_the_placed_turn() {
    let none = || JointOffset {
        x: None,
        y: None,
        z: None,
        angle: None,
    };
    for sense in HALF_TURNS {
        for alignment in [None, Some(Alignment::Nearest)] {
            let ir = displaced(JointMotion::Rigid, none(), alignment, half_turn(sense));
            let [first, second] = written_frames(&encode(&ir).0);
            assert!(
                first.agrees_with(second, 1e-4, 1e-5),
                "{sense:?}: {first:?} {second:?}"
            );
        }
    }
}

/// A frame cannot state a displacement that a parameter holds.
#[test]
fn a_joint_displaced_by_a_parameter_is_written_only_where_the_motion_is_free() {
    let offset = JointOffset {
        x: None,
        y: None,
        z: Some(Dimension::Parameter(
            ParameterId::mint("test:design:parameter#gap").unwrap(),
        )),
        angle: None,
    };
    let axis = FrameAxis::Z;
    for (motion, message, written) in [
        (JointMotion::Revolute { axis }, "1 joints have no", false),
        (JointMotion::Slider { axis }, "1 joint properties", true),
    ] {
        let sense = Some(Alignment::Aligned);
        let ir = displaced(motion, offset.clone(), sense, Transform::identity());
        let (text, report) = encode(&ir);
        assert_eq!(text.contains("Joint \"Hinge\""), written, "{text}");
        assert!(
            report
                .losses
                .iter()
                .any(|loss| loss.message.starts_with(message)),
            "{:#?}",
            report.losses
        );
    }
}
