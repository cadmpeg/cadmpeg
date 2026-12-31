// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose joint records store their freedoms in lanes.

use cadmpeg_ir::design::construction::{FrameAxis, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, JointConnector, JointKind, JointMotion};
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::ids::ProductDefinitionId;

use super::decode;
use crate::loss::F3dLossCode;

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
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let joints = joint_motions(result.ir());
    let motions = joints
        .iter()
        .map(|(motion, _)| motion.clone())
        .collect::<Vec<_>>();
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
    let names = result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref())
        .collect::<Vec<_>>();
    for name in [
        "Rigid 1",
        "Revolute 2",
        "Slider 3",
        "Cylindrical 4",
        "Pin-Slot 5",
        "Planar 6",
        "Ball 7",
        "Revolute 8",
        "Slider 9",
        "Body->Comp1",
        "Body->Comp10",
    ] {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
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
    assert!((minimum + 60f64.to_radians()).abs() < 1e-12);
    assert!((maximum - 30f64.to_radians()).abs() < 1e-12);
    let [AxisLimits::Translation {
        axis: FrameAxis::Z,
        limits: Some(linear),
        ..
    }] = joints[8].1.as_slice()
    else {
        panic!("translation limits: {:?}", joints[8].1)
    };
    let (minimum, maximum) = literal_bounds(linear, cadmpeg_ir::scalar::Length::get);
    assert!((minimum + 20.0).abs() < 1e-12);
    assert!((maximum - 5.0).abs() < 1e-12);
}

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
        .find(|definition| definition.occurrences.len() == 10)
        .expect("the component that holds the ten boxes");
    assert_eq!(owners, [Some(&component.id); 9]);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::AssemblyJointOwnerUnread.kind()));
}

fn only_joint(
    ir: &cadmpeg_ir::document::CadIr,
) -> (Option<&ProductDefinitionId>, Vec<Option<PickContext>>) {
    let joints = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some((feature.component.as_ref(), joint)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(component, joint)] = joints.as_slice() else {
        panic!("one joint: {joints:?}")
    };
    let contexts = joint
        .connectors
        .iter()
        .map(|connector| {
            let JointConnector::Frame(frame) = connector else {
                panic!("a frame connector: {connector:?}")
            };
            let input = frame.inputs.first()?;
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("a pick input: {frame:?}")
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("named picks: {selection:?}")
            };
            picks.as_slice()[0].context.clone()
        })
        .collect();
    (*component, contexts)
}

fn path_names(ir: &cadmpeg_ir::document::CadIr, context: Option<&PickContext>) -> Vec<String> {
    let path = match context {
        None => return Vec::new(),
        Some(PickContext::Occurrence(path)) => path,
        Some(context) => panic!("an occurrence path: {context:?}"),
    };
    path.0
        .iter()
        .map(|step| {
            let StepRef::Occurrence(id) = &step.occurrence else {
                panic!("a held occurrence: {step:?}")
            };
            let prototype = &ir
                .model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)
                .unwrap()
                .prototype;
            ir.model
                .product_definitions
                .iter()
                .find(|definition| definition.id == *prototype)
                .and_then(|definition| definition.source_name.clone())
                .unwrap()
        })
        .collect()
}

#[test]
fn a_joint_to_the_origin_of_its_component_picks_there_in_a_file_and_in_an_archive() {
    use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive, XREF_ROLE};
    let design = include_bytes!("../../../../corpus/f3d/joint_to_component_origin.f3d");
    let result = decode(design.to_vec());
    let ir = result.ir();
    let (component, contexts) = only_joint(ir);
    let name = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| Some(&definition.id) == component)
        .and_then(|definition| definition.source_name.as_deref());
    assert_eq!(name, Some("Sub"));
    let mut paths = contexts
        .iter()
        .map(|context| path_names(ir, context.as_ref()))
        .collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths, [vec![], vec!["A".to_owned()]]);

    let root = f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("sub.f3d", XREF_ROLE)]);
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("sub.f3d", design)]);
    let result = decode(archive);
    let ir = result.ir();
    let (component, contexts) = only_joint(ir);
    let name = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| Some(&definition.id) == component)
        .and_then(|definition| definition.source_name.as_deref());
    assert_eq!(name, Some("Sub"));
    let mut paths = contexts
        .iter()
        .map(|context| path_names(ir, context.as_ref()))
        .collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths, [vec![], vec!["A".to_owned()]]);
}

/// Fusion holds the two frames of a revolute joint together, so the frame on
/// the root component is where the frame on the arm is.
#[test]
fn a_joint_to_the_root_component_states_its_frame_there() {
    let result =
        decode(include_bytes!("../../../../corpus/f3d/joint_revolute_limits.f3d").to_vec());
    let ir = result.ir();
    let joint = ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(joint),
            _ => None,
        })
        .unwrap();
    let on_root = joint.connectors.iter().filter(|side| {
        side.component_frame()
            .is_some_and(|(path, _)| path.is_none())
    });
    assert_eq!(on_root.count(), 1);
    let place = |id: &cadmpeg_ir::ids::OccurrenceId| {
        let mut placed = ir.model.occurrences.iter();
        placed.find(|placed| placed.id == *id)?.transform
    };
    let [first, second] = joint
        .placed_frames(place)
        .unwrap()
        .map(|frame| frame.affine_rows().map(|row| row[3]));
    for (first, second) in first.into_iter().zip(second) {
        assert!((first - second).abs() < 1e-6, "{first} != {second}");
    }
}
