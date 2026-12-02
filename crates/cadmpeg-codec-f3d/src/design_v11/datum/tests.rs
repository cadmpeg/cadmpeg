// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::{Point3, Vector3};

use super::super::body::tests::{scope, Document};
use super::*;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignJointOriginReference, DesignScopePayloadMut,
};
use crate::records::identity::ReferenceRun;
use crate::records::sketch_placement::SketchPlacementMatrix;

/// A quarter turn about z at (1, -2, 3) cm.
const ROWS: [[f64; 4]; 4] = [
    [0.0, -1.0, 0.0, 1.0],
    [1.0, 0.0, 0.0, -2.0],
    [0.0, 0.0, 1.0, 3.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn origin_scope(rows: [[f64; 4]; 4], reference: Option<u32>) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::JointOrigin);
    let DesignScopePayloadMut::JointOrigin(stored) = scope.payload_mut() else {
        panic!("joint origin scope")
    };
    *stored = Some(DesignJointOriginTransform {
        joint_origin_transform: SketchPlacementMatrix::try_from(rows).unwrap(),
        joint_origin_transform_offset: 60,
        reference: reference.map(|record| DesignJointOriginReference {
            joint_origin_reference: record,
            joint_origin_reference_offset: 46,
        }),
        carrier: None,
    });
    scope
}

fn with_members(mut scope: DesignParameterScope, members: Vec<u32>) -> DesignParameterScope {
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(members);
            draft.layout_fixture_references();
        })
        .unwrap();
    scope
}

/// The codes of `losses` but for that of the operands in the terms of the
/// source.
fn codes(losses: &[LossNote]) -> Vec<&str> {
    let native = F3dLossCode::FeatureDesignOperandNative.kind();
    let losses = losses.iter().filter(|loss| loss.code != native);
    losses.map(|loss| loss.code.local_code()).collect()
}

#[test]
fn a_joint_origin_states_its_frame_and_names_the_record_that_constructs_it() {
    let scope = with_members(origin_scope(ROWS, Some(42)), vec![11, 12]);
    let stated = Document::new([scope]).stated();
    assert!(!stated.marked);
    assert_eq!(
        codes(&stated.losses),
        ["feature.coordinate-system-construction-native"]
    );
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("expected a datum")
    };
    for (key, record) in [("f3d:reference:0", 11), ("f3d:reference:1", 12)] {
        assert_eq!(
            datum.native_options[key],
            NativeOption::Integer(Dimension::Literal(record))
        );
    }
    let DatumElement::Frame(frame) = datum.element else {
        panic!("expected a frame")
    };
    let resolved = frame.resolved.unwrap();
    assert_eq!(resolved.origin.get(), Point3::new(10.0, -20.0, 30.0));
    assert_eq!(*resolved.x_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(*resolved.y_axis.as_raw(), Vector3::new(-1.0, 0.0, 0.0));
    assert_eq!(*resolved.z_axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    let [input] = frame.inputs.as_slice() else {
        panic!("one input")
    };
    assert!(input.role.is_none());
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a selection")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    assert_eq!(pick.target, PickTarget::Native { within: None });
    assert_eq!(
        pick.native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Integers(vec![42]))
    );
}

#[test]
fn a_joint_origin_without_a_construction_record_has_an_unread_input() {
    let stated = Document::new([origin_scope(ROWS, None)]).stated();
    assert_eq!(
        codes(&stated.losses),
        ["feature.coordinate-system-construction-native"]
    );
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("expected a datum")
    };
    let DatumElement::Frame(frame) = datum.element else {
        panic!("expected a frame")
    };
    assert!(frame.resolved.is_some());
    assert!(matches!(
        frame.inputs[0].reference,
        Some(InputReference::Picks(ref selection)) if matches!(selection.picks, Picks::Unread)
    ));
}

#[test]
fn a_joint_origin_without_a_right_handed_frame_is_not_stated() {
    let mut mirrored = ROWS;
    mirrored[2][2] = -1.0;
    for scope in [
        scope(DesignFeatureKind::JointOrigin),
        origin_scope(mirrored, Some(42)),
    ] {
        let stated = Document::new([scope]).stated();
        assert_eq!(
            codes(&stated.losses),
            ["feature.coordinate-system-frame-unresolved"]
        );
        assert!(matches!(
            stated.operation,
            FeatureOperation::Unresolved { .. }
        ));
    }
}
