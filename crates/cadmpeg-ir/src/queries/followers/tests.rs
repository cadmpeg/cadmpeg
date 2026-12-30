// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::followers;
use crate::design::construction::FrameAxis;
use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::FeatureId;
use crate::design::ops::shared::{
    AxisLimits, Bounds, Coupling, DriveAxis, DriveMode, Joint, JointConnector, JointDrive,
    JointKind, JointMotion, JointOffset,
};
use crate::design::selection::{Anchor, OrderedSelection, PickTarget, Picked};
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::scalar::{Angle, FiniteReal, Length};
use crate::transform::Transform;

const Z: FrameAxis = FrameAxis::Z;
const HINGE: JointMotion = JointMotion::Revolute { axis: Z };
const SLIDE: JointMotion = JointMotion::Slider { axis: Z };

fn feature_id(key: &str) -> FeatureId {
    FeatureId::try_from(format!("test:design:feature#{key}").as_str()).unwrap()
}

fn joint_feature(key: &str, joint: Joint) -> Feature {
    let operation = FeatureOperation::Joint(Box::new(joint));
    Feature::new(feature_id(key), FeatureDefinition::new(operation))
}

/// A component turned about z by a quarter turn, or 5 mm along it.
fn placed(motion: &JointMotion) -> Transform {
    if *motion == SLIDE {
        Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 5.0],
        ])
        .unwrap()
    } else {
        crate::test_support::quarter_turn_z(0.0, 0.0, 0.0)
    }
}

/// A document with a joint to the world for each of `joints`, whose component
/// is `placed`, and a coupling for each of `couplings`, between two of them.
fn document(joints: &[(&str, JointMotion)], couplings: &[(&str, Coupling, [&str; 2])]) -> CadIr {
    let mut ir = CadIr::empty();
    let definition = |key: &str| {
        let id = ProductDefinitionId::try_from(format!("test:model:definition#{key}").as_str());
        ProductDefinition::new(id.unwrap(), Storage::Embedded)
    };
    let part = definition("part");
    let mut top = definition("top");
    for (key, motion) in joints {
        let id = OccurrenceId::try_from(format!("test:model:occurrence#{key}").as_str()).unwrap();
        top.occurrences.push(id.clone());
        let place = Some(placed(motion));
        let occurrence = Occurrence::new(id.clone(), part.id.clone(), place);
        ir.model.occurrences.push(occurrence);
        let path = [id].into_iter().collect();
        let connector =
            |path| JointConnector::on_component(path, Anchor::Current, Transform::identity());
        let kind = JointKind::Motion {
            motion: motion.clone(),
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        };
        let joint = Joint::new([connector(None), connector(Some(path))], kind);
        ir.design.features.push(joint_feature(key, joint));
    }
    ir.model.product_definitions = vec![top, part];
    for (key, coupling, members) in couplings {
        let picks = members.map(|member| Picked::new(PickTarget::Feature(feature_id(member))));
        let kind = JointKind::Coupling {
            coupling: coupling.clone(),
            joints: Some(OrderedSelection::named(Anchor::Current, picks.to_vec()).unwrap()),
        };
        let nowhere = || JointConnector::on_component(None, Anchor::Current, Transform::identity());
        let joint = Joint::new([nowhere(), nowhere()], kind);
        ir.design.features.push(joint_feature(key, joint));
    }
    ir
}

fn motion<'ir>(ir: &'ir mut CadIr, key: &str) -> &'ir mut JointKind {
    let mut features = ir.design.features.iter_mut();
    let feature = features.find(|feature| feature.id == feature_id(key));
    let FeatureOperation::Joint(joint) = &mut feature.unwrap().definition.operation else {
        panic!("a joint");
    };
    &mut joint.kind
}

fn gear(ratio: f64) -> Coupling {
    Coupling::Gear {
        ratio: FiniteReal::new(ratio).map(Dimension::Literal),
        radii: [None, None],
    }
}

fn linear(axes: [DriveAxis; 2], ratio: f64, offset: f64) -> Coupling {
    let [ratio, offset] = [ratio, offset].map(|value| FiniteReal::new(value).unwrap());
    Coupling::Linear {
        axes,
        ratio,
        offset,
    }
}

fn key(feature: &Feature) -> &str {
    feature.id.as_str().rsplit('#').next().unwrap()
}

/// The follower, its leader, and its rate and offset.
fn found(ir: &CadIr) -> Vec<(&str, &str, f64, f64)> {
    followers(ir, |_| true)
        .into_iter()
        .map(|found| {
            let [own, leader] = [found.follower, found.leader].map(|end| end.feature);
            (key(own), key(leader), found.rate, found.offset)
        })
        .collect()
}

fn assert_row(row: (&str, &str, f64, f64), expected: (&str, &str, f64, f64)) {
    let near = |found: f64, expected: f64| (found - expected).abs() < 1e-12;
    assert_eq!((row.0, row.1), (expected.0, expected.1));
    assert!(
        near(row.2, expected.2) && near(row.3, expected.3),
        "{row:?} is not {expected:?}"
    );
}

#[test]
fn a_follower_keeps_the_coordinates_at_which_its_components_stand() {
    let screw = Coupling::Screw {
        pitch: Length::new(8.0).map(Dimension::Literal),
    };
    let ir = document(
        &[("a", HINGE), ("b", HINGE), ("nut", SLIDE)],
        &[
            ("gear", gear(-2.0), ["a", "b"]),
            ("screw", screw, ["a", "nut"]),
        ],
    );
    let rows = found(&ir);
    // b = π/2 where a = π/2, and the nut is at 5 mm there.
    assert_row(rows[0], ("b", "a", -2.0, 1.5 * PI));
    assert_row(rows[1], ("nut", "a", 8.0 / TAU, 5.0 - 2.0));
    assert_eq!(rows.len(), 2);
}

#[test]
fn a_linear_relation_states_its_own_offset() {
    let along = DriveAxis::Translation { axis: Z };
    let ir = document(
        &[("a", SLIDE), ("b", SLIDE)],
        &[("link", linear([along, along], 3.0, 7.0), ["a", "b"])],
    );
    assert_row(found(&ir)[0], ("b", "a", 3.0, 7.0));
}

#[test]
fn joints_in_a_row_follow_the_first_one_or_the_one_with_a_drive() {
    let mut ir = document(
        &[("a", HINGE), ("b", HINGE), ("c", HINGE)],
        &[
            ("first", gear(-2.0), ["a", "b"]),
            ("second", gear(4.0), ["b", "c"]),
        ],
    );
    let rows = found(&ir);
    // Every coordinate is π/2, so an offset is (1 - rate)·π/2.
    assert_row(rows[0], ("b", "a", -2.0, 3.0 * FRAC_PI_2));
    assert_row(rows[1], ("c", "a", -8.0, 9.0 * FRAC_PI_2));

    let JointKind::Motion { drives, .. } = motion(&mut ir, "c") else {
        panic!("a motion");
    };
    let about = DriveAxis::Rotation { axis: Z };
    drives.push(JointDrive::new(about, DriveMode::Force));
    let rows = found(&ir);
    assert_row(rows[0], ("b", "c", 0.25, 0.75 * FRAC_PI_2));
    assert_row(rows[1], ("a", "c", -0.125, 1.125 * FRAC_PI_2));
}

#[test]
fn a_coupling_without_a_rate_between_two_free_coordinates_gives_no_follower() {
    let about = DriveAxis::Rotation { axis: Z };
    let mut ir = document(
        &[("a", HINGE), ("b", HINGE), ("nut", SLIDE)],
        &[
            ("gear", gear(1.0), ["a", "b"]),
            ("again", gear(1.0), ["b", "a"]),
            ("slide", gear(1.0), ["a", "nut"]),
            ("turn", linear([about, about], 1.0, 0.0), ["a", "nut"]),
            ("still", gear(0.0), ["b", "a"]),
            ("off", gear(1.0), ["a", "b"]),
        ],
    );
    ir.design.features.last_mut().unwrap().suppressed = Some(Dimension::Literal(true));
    let rows = found(&ir);
    assert_eq!(rows.len(), 1);
    assert_row(rows[0], ("b", "a", 1.0, 0.0));
}

#[test]
fn a_rotation_is_the_turn_that_the_limits_hold() {
    let mut ir = document(
        &[("a", HINGE), ("b", HINGE)],
        &[("gear", gear(1.0), ["a", "b"])],
    );
    let JointKind::Motion { limits, .. } = motion(&mut ir, "b") else {
        panic!("a motion");
    };
    let bound = |angle| Angle::new(angle).map(Dimension::Literal);
    limits.push(AxisLimits::Rotation {
        axis: Z,
        limits: Some(Bounds {
            min: bound(-TAU),
            max: bound(-PI),
            ..Bounds::new()
        }),
        rest: None,
    });
    assert_row(found(&ir)[0], ("b", "a", 1.0, -TAU));
}

#[test]
fn a_linear_relation_takes_the_turns_that_a_placement_does_not_state() {
    let about = DriveAxis::Rotation { axis: Z };
    let along = DriveAxis::Translation { axis: Z };
    // The hinge stands at a quarter turn and the slide at 5 mm.
    let relation = |axes, ratio, offset, members| {
        let ir = document(
            &[("a", HINGE), ("b", HINGE), ("nut", SLIDE)],
            &[("link", linear(axes, ratio, offset), members)],
        );
        found(&ir)[0].3
    };
    let near = |found: f64, expected: f64| (found - expected).abs() < 1e-9;
    // 8 mm for each turn, which puts the slide at 5 mm after one turn and a
    // quarter where the offset is -5 mm.
    let screw = relation([about, along], 8.0 / TAU, -5.0, ["a", "nut"]);
    assert!(near(screw, 3.0), "{screw}");
    // Five times a quarter turn is a quarter turn, one turn later.
    let gear = relation([about, about], 5.0, 0.0, ["a", "b"]);
    assert!(near(gear, -TAU), "{gear}");
    // No number of turns puts the slide there.
    let apart = relation([about, along], 8.0 / TAU, -4.0, ["a", "nut"]);
    assert!(near(apart, -4.0), "{apart}");
    // A relation without a rate holds the slide at its offset.
    assert!(near(relation([about, along], 0.0, 1.0, ["a", "nut"]), 1.0));
}

#[test]
fn a_coordinate_that_is_not_usable_does_not_lead() {
    let ir = document(
        &[("a", HINGE), ("b", HINGE), ("c", HINGE)],
        &[
            ("first", gear(-2.0), ["a", "b"]),
            ("second", gear(1.0), ["b", "c"]),
        ],
    );
    let usable = followers(&ir, |end| key(end.feature) != "a");
    assert_eq!(usable.len(), 1);
    assert_eq!(key(usable[0].leader.feature), "b");
}
