// SPDX-License-Identifier: Apache-2.0
//! The inputs of the direction of an along-vector Split Face.

use super::*;
use crate::test_support::direction_frame::located_direction;
use cadmpeg_f3d_native::records::feature::split_face::{
    DesignSplitFaceDirectionReference, DesignSplitFaceMethodControl, DesignSplitFaceOperation,
};

fn split_along(inputs: &[u64], frame: DesignDirectionFrame) -> Stated {
    split_document(inputs, frame).stated()
}

fn split_document(inputs: &[u64], frame: DesignDirectionFrame) -> Document {
    let local = |value| DesignSplitFaceDirectionReference::Local {
        target: Located { value, offset: 0 },
        inline_type_guid: None,
    };
    let mut operation = DesignSplitFaceOperation::unresolved(0);
    operation.control = Some(DesignSplitFaceMethodControl {
        family: 0,
        projection: 1,
        extension: 0,
    });
    operation.direction_reference = local(300);
    operation.direction = Some(Located {
        value: Some([0.0, 0.0, 1.0].map(real)),
        offset: 0,
    });
    operation.inputs = inputs
        .iter()
        .map(|record| Located {
            value: local(*record),
            offset: 0,
        })
        .collect();
    operation.inputs_complete = true;
    operation.direction_frame = frame;
    let mut split = scope(DesignFeatureKind::SplitFace);
    let DesignScopePayloadMut::SplitFace(payload) = split.payload_mut() else {
        panic!("a Split Face payload")
    };
    *payload = Some(operation);
    Document::new([split]).groups([group(0, 100, &[110], DesignOperandRole::ROLE_0X9)])
}

fn direction(stated: Stated) -> Construction<kinds::Direction> {
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        method: Some(SplitMethod::Project(projection)),
        ..
    } = split.mode
    else {
        panic!("expected a projection")
    };
    let ProjectionDirection::Along(direction) = *projection else {
        panic!("expected a direction")
    };
    direction
}

fn direction_inputs(inputs: &[u64]) -> Vec<ConstructionInput> {
    let direction = direction(split_along(inputs, DesignDirectionFrame::Owner));
    assert_eq!(direction.resolved, Some(UnitVector3::Z_AXIS));
    direction.inputs
}

#[test]
fn a_split_direction_turns_only_with_the_pose_of_its_owner() {
    let unplaced = DesignDirectionFrame::Unplaced {
        owner: 140,
        source: 141,
    };
    for (frame, expected, assumed) in [
        (DesignDirectionFrame::Owner, UnitVector3::Z_AXIS, false),
        (unplaced, UnitVector3::Z_AXIS, false),
        (located_direction(), UnitVector3::X_AXIS, true),
        (DesignDirectionFrame::Unstated, UnitVector3::Z_AXIS, true),
        (DesignDirectionFrame::Unread, UnitVector3::Z_AXIS, true),
    ] {
        let stated = split_along(&[301], frame);
        assert_eq!(
            stated.noted(F3dLossCode::FeatureDirectionFrameAssumed),
            assumed
        );
        let resolved = Vector3::from(direction(stated).resolved.unwrap());
        let turn = resolved - Vector3::from(expected);
        assert!(turn.norm() < 1.0e-12, "{resolved:?}");
    }
}

#[test]
fn an_assumption_names_its_feature_as_its_entity() {
    let document = split_document(&[301], DesignDirectionFrame::Unread);
    let feature = document.id();
    let assumed = F3dLossCode::FeatureDirectionFrameAssumed.kind();
    let losses = document.stated().losses;
    let entities = losses
        .iter()
        .filter(|loss| loss.code == assumed)
        .map(|loss| loss.entity.as_deref())
        .collect::<Vec<_>>();
    assert_eq!(entities, [Some(feature.as_str())]);
}

#[test]
fn a_split_direction_without_locators_has_the_frame_of_the_one_component() {
    use crate::test_support::origin_types::{component_row, origin_design_types};
    let meta_stream = "f3d:Design/MetaStream.dat";
    for (components, assumed) in [(vec![1], false), (vec![1, 60], true)] {
        let mut document = split_document(&[301], DesignDirectionFrame::Unstated);
        document.records.design_types = origin_design_types(meta_stream, 40);
        let row = component_row(meta_stream, components);
        document.records.design_types.push(row);
        let stated = document.stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureDirectionFrameAssumed),
            assumed
        );
        assert_eq!(direction(stated).resolved, Some(UnitVector3::Z_AXIS));
    }
}

#[test]
fn one_input_of_a_split_direction_is_parallel_to_it() {
    let inputs = direction_inputs(&[301]);
    let [input] = inputs.as_slice() else {
        panic!("expected one input")
    };
    assert_eq!(
        input.role,
        Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Parallel,
        })
    );
}

#[test]
fn several_inputs_of_a_split_direction_have_no_role() {
    let inputs = direction_inputs(&[301, 302]);
    assert_eq!(inputs.len(), 2);
    assert!(inputs.iter().all(|input| input.role.is_none()));
}
