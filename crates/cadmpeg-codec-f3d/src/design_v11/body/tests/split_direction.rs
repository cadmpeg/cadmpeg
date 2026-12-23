// SPDX-License-Identifier: Apache-2.0
//! The inputs of the direction of an along-vector Split Face.

use super::*;
use crate::records::feature::split_face::{
    DesignSplitFaceDirectionReference, DesignSplitFaceMethodControl, DesignSplitFaceOperation,
};

/// The inputs of the direction of a Split Face whose carrier has the complete
/// run of the selections `inputs`.
fn direction_inputs(inputs: &[u64]) -> Vec<ConstructionInput> {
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
    let mut split = scope(DesignFeatureKind::SplitFace);
    let DesignScopePayloadMut::SplitFace(payload) = split.payload_mut() else {
        panic!("a Split Face payload")
    };
    *payload = Some(operation);
    let stated = Document::new([split])
        .groups([group(0, 100, &[110], DesignOperandRole::ROLE_0X9)])
        .stated();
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
    assert_eq!(direction.resolved, Some(UnitVector3::Z_AXIS));
    direction.inputs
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
