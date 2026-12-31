// SPDX-License-Identifier: Apache-2.0
//! A plate joint picks bodies, and a finger joint picks two (§6.6).

use super::*;
use cadmpeg_ir::design::ops::fabrication::{PlateJoint, PlateJointKind, TabSlot};

fn joint(kind: PlateJointKind) -> CadIr {
    with(FeatureOperation::PlateJoint(Box::new(PlateJoint::new(
        kind,
    ))))
}

fn finger(plates: Vec<Picked>) -> CadIr {
    joint(PlateJointKind::Finger {
        plates: named(plates),
        count: None,
        inverted: false,
        edge_offset: None,
    })
}

fn body(index: u32) -> Picked {
    entity(NameKind::Body, index)
}

#[test]
fn a_finger_joint_picks_two_plates() {
    let refused = "design.finger-joint-plates-not-two";
    assert_no_finding(&finger(vec![body(1), body(2)]), refused);
    assert_finding(&finger(vec![body(1)]), refused);
    assert_finding(&finger(vec![body(1), body(2), body(3)]), refused);
}

#[test]
fn a_plate_joint_picks_bodies() {
    let refused = "design.plate-joint-picks-not-body";
    let tabs = |slotted| {
        joint(PlateJointKind::TabSlot(Box::new(TabSlot::new(
            named(vec![body(1)]),
            named(vec![slotted]),
        ))))
    };
    assert_no_finding(&tabs(body(2)), refused);
    assert_finding(&tabs(entity(NameKind::Face, 2)), refused);
    assert_finding(&finger(vec![body(1), entity(NameKind::Edge, 1)]), refused);
}
