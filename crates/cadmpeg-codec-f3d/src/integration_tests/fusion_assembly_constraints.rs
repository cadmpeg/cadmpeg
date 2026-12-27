// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of one assembly constraint between two occurrences, one of
//! which stands away from the identity pose.

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::loss::F3dLossCode;
use crate::F3dCodec;

fn decoded(bytes: &[u8]) -> DecodeResult {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    for code in [
        F3dLossCode::AssemblyDesignJointUnprojected,
        F3dLossCode::AssemblyOperandDescentUnresolved,
        F3dLossCode::AssemblyGeometricOperandPoseAssumed,
    ] {
        assert!(!charged(&result, code), "{:?}", code.kind());
    }
    result
}

fn charged(result: &DecodeResult, code: F3dLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

/// The one joint. Its scope stores the owner collection of the root component,
/// although its record follows the records of `B`.
fn joint(result: &DecodeResult) -> &Joint {
    let design = &result.ir().design;
    let mut joints = design.features.iter().filter_map(|feature| {
        if let FeatureOperation::Joint(joint) = &feature.definition.operation {
            Some((feature, joint.as_ref()))
        } else {
            None
        }
    });
    let (feature, joint) = joints.next().expect("a joint");
    assert!(joints.next().is_none());
    assert_eq!(
        feature.component.as_ref(),
        Some(&design.scopes[0].definition)
    );
    joint
}

/// The name of the component whose occurrence each connector names.
fn components<'a>(result: &'a DecodeResult, joint: &Joint) -> [&'a str; 2] {
    let model = &result.ir().model;
    joint.connectors.each_ref().map(|connector| {
        let JointConnector::Entity(selection) = connector else {
            panic!("an entity connector: {connector:?}");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named picks: {selection:?}");
        };
        let Some(PickContext::Occurrence(path)) = &picks.as_slice()[0].context else {
            panic!("an occurrence: {picks:?}");
        };
        let [step] = path.0.as_slice() else {
            panic!("an occurrence of the root: {path:?}");
        };
        let StepRef::Occurrence(id) = &step.occurrence else {
            panic!("a plain occurrence: {step:?}");
        };
        let occurrence = model
            .occurrences
            .iter()
            .find(|occurrence| occurrence.id == *id)
            .expect("the occurrence");
        model
            .product_definitions
            .iter()
            .find(|definition| definition.id == occurrence.prototype)
            .and_then(|definition| definition.source_name.as_deref())
            .expect("a component name")
    })
}

/// The constraint moves `B:1` from 50 mm along X onto the top face of `A:1`.
#[test]
fn a_mate_of_a_displaced_occurrence_names_both_occurrences_and_its_offset() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/assembly_constraint_mate_offset.f3d"
    ));
    let joint = joint(&result);
    assert_eq!(components(&result, joint), ["A", "B"]);
    let JointKind::Coincident {
        offset: Some(offset),
    } = &joint.kind
    else {
        panic!("a coincident joint: {:?}", joint.kind);
    };
    assert!(!charged(
        &result,
        F3dLossCode::AssemblyGeometricAngleSenseAssumed
    ));
    let offset = result
        .ir()
        .dimension_value(offset)
        .unwrap()
        .expect("the offset");
    assert!((offset.get() - 5.0).abs() < 1e-9);
}

/// The two faces are opposed before the constraint, so it moves no occurrence
/// and its connectors keep the pick order.
#[test]
fn an_angle_that_moves_no_occurrence_names_both_occurrences() {
    let result = decoded(include_bytes!(
        "../../../../corpus/f3d/assembly_constraint_angle.f3d"
    ));
    let joint = joint(&result);
    assert_eq!(components(&result, joint), ["B", "A"]);
    let JointKind::Angle {
        angle: Some(angle),
        limits: None,
    } = &joint.kind
    else {
        panic!("an angle: {:?}", joint.kind);
    };
    let angle = result
        .ir()
        .dimension_value(angle)
        .unwrap()
        .expect("the angle");
    assert!(angle.get().abs() < 1e-12);
    assert_eq!(joint.alignment, Some(Alignment::Opposed));
    // The reference type of the two planar faces is also that of a cylinder.
    assert!(charged(
        &result,
        F3dLossCode::AssemblyGeometricAngleSenseAssumed
    ));
}
