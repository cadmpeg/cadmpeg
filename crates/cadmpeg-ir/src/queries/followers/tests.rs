// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{followers, rate};
use crate::design::construction::FrameAxis;
use crate::design::dimension::Dimension;
use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::{FeatureId, ParameterId};
use crate::design::ops::assembly::RigidGroup;
use crate::design::ops::shared::{
    AxisLimits, Bounds, Coupling, DriveAxis, DriveMode, Joint, JointConnector, JointDrive,
    JointKind, JointMotion, JointOffset,
};
use crate::design::parameter::{DesignParameter, ParameterValue};
use crate::design::scope::{DesignScope, OccurrenceDesign};
use crate::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, Picks};
use crate::design::units::{Quantity, ValueKind};
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::queries::joint_sides::JointSides;
use crate::scalar::{Angle, FiniteReal, Length};
use crate::test_support::driven_parameter;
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

/// The first side of the joint is on a component at scale 2, whose frame the
/// joint locks 60 mm along y from its own.
#[test]
fn the_axis_of_a_joint_keeps_its_locked_offset_on_a_scaled_component() {
    let mut ir = document(&[("nut", SLIDE)], &[]);
    let scaled = [
        [2.0, 0.0, 0.0, 7.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
    ];
    ir.model.occurrences[0].transform = Transform::affine(scaled);
    let JointKind::Motion { offset, .. } = motion(&mut ir, "nut") else {
        panic!("a motion");
    };
    offset.y = Length::new(60.0).map(Dimension::Literal);
    let feature = &mut ir.design.features[0];
    let FeatureOperation::Joint(joint) = &mut feature.definition.operation else {
        panic!("a joint");
    };
    joint.connectors.reverse();
    let feature = &ir.design.features[0];
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("a joint");
    };
    let along = DriveAxis::Translation { axis: Z };
    let (at, direction) = JointSides::new(&ir).axis(feature, joint, along).unwrap();
    assert_eq!((at.x, at.y, at.z), (7.0, 60.0, 0.0));
    assert_eq!((direction.x, direction.y, direction.z), (0.0, 0.0, 1.0));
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

#[test]
fn a_coupling_states_the_second_coordinate_per_unit_of_the_first() {
    let literal = |value| Length::new(value).map(Dimension::Literal);
    let ratio = |value| FiniteReal::new(value).map(Dimension::Literal);
    let radii = [literal(30.0), literal(12.0)];
    let gear = |ratio, radii| Coupling::Gear { ratio, radii };
    let belt = |ratio, radii| Coupling::Belt { ratio, radii };
    let rack = |ratio, pitch_radius| Coupling::RackPinion {
        ratio,
        pitch_radius,
    };
    let screw = |pitch| Coupling::Screw { pitch };
    let absent = ParameterId::mint("test:design:parameter#absent").unwrap();
    let mut ir = CadIr::empty();
    let scope = ProductDefinitionId::mint("test:model:definition#top").unwrap();
    let driven = ParameterId::mint("test:design:parameter#driven").unwrap();
    ir.design.parameters.push(DesignParameter {
        kind: Some(ValueKind::Quantity(Quantity::LENGTH)),
        value: FiniteReal::new(15.0).map(ParameterValue::Number),
        ..driven_parameter(driven.clone(), scope)
    });
    let bound = Some(Dimension::Parameter(driven.clone()));
    let back = Some(Dimension::Negated(driven));
    for (coupling, expected) in [
        (gear(ratio(-3.0), radii.clone()), Some(-3.0)),
        (gear(None, radii.clone()), Some(-2.5)),
        (gear(None, [literal(30.0), literal(-12.0)]), Some(2.5)),
        (
            gear(Some(Dimension::Parameter(absent)), radii.clone()),
            None,
        ),
        (gear(None, [literal(30.0), bound.clone()]), Some(-2.0)),
        (gear(None, [literal(30.0), back]), Some(2.0)),
        (rack(None, bound), Some(15.0)),
        (gear(None, [literal(30.0), None]), None),
        (gear(None, [literal(30.0), literal(0.0)]), None),
        (belt(None, radii), Some(2.5)),
        (rack(ratio(0.25), literal(9.0)), Some(4.0)),
        (rack(None, literal(9.0)), Some(9.0)),
        (rack(ratio(0.0), None), None),
        (screw(literal(TAU)), Some(1.0)),
        (screw(None), None),
    ] {
        assert_eq!(rate(&ir, &coupling), expected, "{coupling:?}");
    }
}

/// A frame at `x` along x whose z axis is `way`.
fn frame(x: f64, way: Way) -> Transform {
    let rows = match way {
        Way::Up => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        Way::Down => [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
        Way::Along => [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        Way::Back => [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
    };
    let shifts = [x, 0.0, 0.0];
    Transform::affine([0, 1, 2].map(|row: usize| {
        let [a, b, c] = rows[row];
        [a, b, c, shifts[row]]
    }))
    .unwrap()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Up,
    Down,
    Along,
    Back,
}

/// A joint between the part `base` and the part `key`, where `turned` states
/// whether `key` is on its first side.
struct Held {
    base: &'static str,
    key: &'static str,
    motion: JointMotion,
    at: Transform,
    turned: bool,
}

fn held(key: &'static str, motion: JointMotion, x: f64, way: Way) -> Held {
    Held {
        base: "base",
        key,
        motion,
        at: frame(x, way),
        turned: false,
    }
}

fn id(key: &str) -> OccurrenceId {
    OccurrenceId::try_from(format!("test:model:occurrence#{key}").as_str()).unwrap()
}

fn on(key: &str, frame: Transform) -> JointConnector {
    let path = Some([id(key)].into_iter().collect());
    JointConnector::on_component(path, Anchor::Current, frame)
}

/// The rate of `coupling` between a frame on each of two parts, which the
/// joints `held` hold.
fn between(held: &[Held], coupling: Coupling, members: [(&str, Transform); 2]) -> Option<f64> {
    among(held, coupling, members, |_| {})
}

/// As [`between`], in the document with the parts `base`, `other`, `a`, and `b`
/// that `relate` changes.
fn among(
    held: &[Held],
    coupling: Coupling,
    members: [(&str, Transform); 2],
    relate: impl FnOnce(&mut CadIr),
) -> Option<f64> {
    let mut ir = document(&[], &[]);
    let part = ir.model.product_definitions[1].id.clone();
    for key in ["base", "other", "a", "b"] {
        ir.model.product_definitions[0].occurrences.push(id(key));
        let placed = Occurrence::new(id(key), part.clone(), Some(Transform::identity()));
        ir.model.occurrences.push(placed);
    }
    relate(&mut ir);
    for (index, held) in held.iter().enumerate() {
        let mut sides = [held.base, held.key];
        if held.turned {
            sides.reverse();
        }
        let kind = JointKind::Motion {
            motion: held.motion.clone(),
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        };
        let joint = Joint::new(sides.map(|key| on(key, held.at)), kind);
        let key = format!("{}-{index}", held.key);
        ir.design.features.push(joint_feature(&key, joint));
    }
    let kind = JointKind::Coupling {
        coupling,
        joints: None,
    };
    let joint = Joint::new(members.map(|(key, frame)| on(key, frame)), kind);
    ir.design.features.push(joint_feature("coupling", joint));
    match found(&ir).as_slice() {
        [] => None,
        [(follower, leader, rate, _)] => {
            assert!(follower.starts_with('b') && leader.starts_with('a'));
            Some(*rate)
        }
        rows => panic!("{rows:?}"),
    }
}

/// The expected motions are those of the assembly solver of `FreeCAD` 26.3,
/// which turns the part `a` by 0.5 radians.
#[test]
fn a_coupling_without_joints_acts_on_those_that_hold_its_parts() {
    use Way::{Along, Back, Down, Up};
    let length = |value| Length::new(value).map(Dimension::Literal);
    let gears = |second| Coupling::Gear {
        ratio: None,
        radii: [length(10.0), length(second)],
    };
    let belt = Coupling::Belt {
        ratio: None,
        radii: [length(10.0), length(20.0)],
    };
    let hinges = |way| [held("a", HINGE, 0.0, Up), held("b", HINGE, 30.0, way)];
    let mut turned = hinges(Up);
    turned[0].turned = true;
    for (held, coupling, ways, expected) in [
        (hinges(Up), gears(20.0), [Up, Up], -0.5),
        (hinges(Up), gears(20.0), [Up, Down], 0.5),
        (hinges(Up), gears(20.0), [Down, Down], -0.5),
        (hinges(Up), gears(-20.0), [Up, Up], 0.5),
        // The part turns as before, about the axis of a joint that points down.
        (hinges(Down), gears(20.0), [Up, Up], 0.5),
        // The coordinate of the joint falls where the part turns forward.
        (turned, gears(20.0), [Up, Up], 0.5),
        (hinges(Up), belt.clone(), [Up, Up], 0.5),
        (hinges(Up), belt, [Up, Down], -0.5),
    ] {
        let members = [("a", frame(0.0, ways[0])), ("b", frame(30.0, ways[1]))];
        let rate = between(&held, coupling, members);
        assert_eq!(rate, Some(expected), "{ways:?}");
    }

    let rack = Coupling::RackPinion {
        ratio: None,
        pitch_radius: length(10.0),
    };
    let screw = Coupling::Screw {
        pitch: length(10.0),
    };
    let lead = 10.0 / TAU;
    for (coupling, slide, ways, expected) in [
        (&rack, Along, [Up, Along], Some(10.0)),
        (&rack, Along, [Up, Back], Some(-10.0)),
        (&rack, Back, [Up, Along], Some(-10.0)),
        (&rack, Along, [Down, Along], Some(-10.0)),
        (&rack, Along, [Up, Up], None),
        (&screw, Up, [Up, Up], Some(-lead)),
        (&screw, Up, [Up, Down], Some(-lead)),
        (&screw, Up, [Down, Up], Some(-lead)),
        (&screw, Down, [Up, Down], Some(lead)),
        (&screw, Up, [Up, Along], None),
        (&screw, Along, [Up, Along], None),
    ] {
        let held = [held("a", HINGE, 0.0, Up), held("b", SLIDE, 30.0, slide)];
        let mut members = [("a", frame(0.0, ways[0])), ("b", frame(30.0, ways[1]))];
        for _ in 0..2 {
            let rate = between(&held, coupling.clone(), members);
            assert_eq!(rate, expected, "{coupling:?} {slide:?} {ways:?}");
            members.reverse();
        }
    }
}

#[test]
fn a_coupling_without_joints_needs_one_joint_for_each_part_about_its_axis() {
    let up = |x| frame(x, Way::Up);
    let hinge = |key, x| held(key, HINGE, x, Way::Up);
    let members = [("a", up(0.0)), ("b", up(30.0))];
    // A crank pin beside the axis of the gear is another joint of the part.
    let pinned = [hinge("a", 0.0), hinge("b", 30.0), hinge("b", 35.0)];
    assert_eq!(between(&pinned, gear(-1.0), members), Some(-1.0));
    // Two bearings of one shaft measure one turn.
    let twice = [hinge("a", 0.0), hinge("b", 30.0), hinge("b", 30.0)];
    assert_eq!(between(&twice, gear(-1.0), members), Some(-1.0));
    // Each pair of hinges on one base is as good as the other.
    let on = |base, held: Held| Held { base, ..held };
    let two = [
        hinge("a", 0.0),
        hinge("b", 30.0),
        on("other", hinge("a", 0.0)),
        on("other", hinge("b", 30.0)),
    ];
    assert_eq!(between(&two, gear(-1.0), members), None);
    let facing = held("b", JointMotion::Planar { axis: Z }, 30.0, Way::Up);
    let faced = [facing, hinge("a", 0.0), hinge("b", 30.0)];
    assert_eq!(between(&faced, gear(-1.0), members), Some(-1.0));
    assert_eq!(between(&faced[..2], gear(-1.0), members), None);
    let beside = [("a", up(0.0)), ("b", up(31.0))];
    assert_eq!(between(&pinned[..2], gear(-1.0), beside), None);
    assert_eq!(between(&pinned[..1], gear(-1.0), members), None);
    let turning = JointMotion::Cylindrical { axis: Z };
    let sleeve = [hinge("a", 0.0), held("b", turning, 30.0, Way::Up)];
    assert_eq!(between(&sleeve, gear(-1.0), members), Some(-1.0));
    let screw = Coupling::Screw {
        pitch: Length::new(TAU).map(Dimension::Literal),
    };
    assert_eq!(between(&sleeve, screw, members), None);
}

#[test]
fn parts_that_hold_together_are_one_base_of_a_coupling() {
    let up = |x| frame(x, Way::Up);
    let members = [("a", up(0.0)), ("b", up(30.0))];
    let apart = || {
        let mut held = [
            held("a", HINGE, 0.0, Way::Up),
            held("b", HINGE, 30.0, Way::Up),
        ];
        held[1].base = "other";
        held
    };
    let rate = |relate: &dyn Fn(&mut CadIr)| among(&apart(), gear(-1.0), members, relate);
    let weld = |ir: &mut CadIr, sides: [JointConnector; 2]| {
        let kind = JointKind::Motion {
            motion: JointMotion::Rigid,
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        };
        let weld = joint_feature("weld", Joint::new(sides, kind));
        ir.design.features.push(weld);
    };
    assert_eq!(rate(&|_| {}), None);
    let welded = rate(&|ir| weld(ir, [on("base", up(0.0)), on("other", up(0.0))]));
    assert_eq!(welded, Some(-1.0));
    let grouped = rate(&|ir| {
        let group = RigidGroup {
            members: ["base", "other"]
                .map(|key| [id(key)].into_iter().collect())
                .into(),
            ..RigidGroup::new()
        };
        let operation = FeatureOperation::RigidGroup(Box::new(group));
        let group = Feature::new(feature_id("group"), FeatureDefinition::new(operation));
        ir.design.features.push(group);
    });
    assert_eq!(grouped, Some(-1.0));

    // The source does not resolve the second side.
    let unread = || JointConnector::Entity(OrderedSelection::new(Anchor::Current, Picks::Unread));
    let hinges = [
        held("a", HINGE, 0.0, Way::Up),
        held("b", HINGE, 30.0, Way::Up),
    ];
    let coupled = among(&hinges, gear(-1.0), members, |ir| {
        ir.design.scopes = vec![grounding(ir, 0, &["base"])];
        weld(ir, [on("a", up(0.0)), unread()]);
    });
    assert_eq!(coupled, Some(-1.0));
}

fn grounding(ir: &CadIr, definition: usize, keys: &[&str]) -> DesignScope {
    let definition = &ir.model.product_definitions[definition];
    let mut scope = DesignScope::new(definition.id.clone());
    for key in keys {
        scope
            .occurrences
            .insert(id(key), OccurrenceDesign::grounded());
    }
    scope
}

#[test]
fn a_grounded_component_stands_still_in_the_component_that_holds_it() {
    let base = |key, base, x| Held {
        base,
        ..held(key, HINGE, x, Way::Up)
    };
    let up = |x| frame(x, Way::Up);
    let members = [("a", up(0.0)), ("b", up(30.0))];
    let on = [base("a", "base", 0.0), base("b", "other", 30.0)];
    let both = among(&on, gear(-1.0), members, |ir| {
        ir.design.scopes = vec![grounding(ir, 0, &["base", "other"])];
    });
    assert_eq!(both, Some(-1.0));

    // Each base is grounded in a subassembly of its own.
    let nested = |loose: bool| {
        among(&on, gear(-1.0), members, |ir| {
            for key in ["base", "other"] {
                let name = format!("test:model:definition#sub-{key}");
                let sub = ProductDefinitionId::mint(name).unwrap();
                let mut definition = ProductDefinition::new(sub.clone(), Storage::Embedded);
                definition.occurrences.push(id(key));
                let top = &mut ir.model.product_definitions[0].occurrences;
                top.retain(|occurrence| *occurrence != id(key));
                let holder = id(&format!("holds-{key}"));
                top.push(holder.clone());
                let placed = Occurrence::new(holder, sub, Some(Transform::identity()));
                ir.model.occurrences.push(placed);
                ir.model.product_definitions.push(definition);
                let last = ir.model.product_definitions.len() - 1;
                let scope = grounding(ir, last, &[key]);
                ir.design.scopes.push(scope);
            }
            if loose {
                let mut free = grounding(ir, 0, &["holds-base"]);
                for state in free.occurrences.values_mut() {
                    state.grounded = Some(false);
                }
                ir.design.scopes.push(free);
            }
        })
    };
    assert_eq!(nested(false), Some(-1.0));
    assert_eq!(nested(true), None);
}

#[test]
fn a_follower_on_a_stretched_part_keeps_its_placed_coordinate_and_axis() {
    let mut ir = document(
        &[("a", HINGE), ("nut", SLIDE)],
        &[(
            "rack",
            Coupling::RackPinion {
                ratio: FiniteReal::new(0.1).map(Dimension::Literal),
                pitch_radius: None,
            },
            ["a", "nut"],
        )],
    );
    // Scale the hinged component unequally while keeping its quarter turn about z.
    let stretched = Transform::affine([
        [0.0, -1.0, 0.0, 0.0],
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    ir.model.occurrences[0].transform = Some(stretched);
    // Rate is 1 / 0.1 = 10 mm/rad; nut is at 5 mm where a is at pi/2.
    let rows = found(&ir);
    assert_eq!(rows.len(), 1);
    assert_row(rows[0], ("nut", "a", 10.0, 5.0 - 10.0 * FRAC_PI_2));

    // A coupling without named joints finds the hinge on a stretched part too.
    let unnamed = among(
        &[
            held("a", HINGE, 0.0, Way::Up),
            held("b", HINGE, 30.0, Way::Up),
        ],
        gear(-1.0),
        [("a", frame(0.0, Way::Up)), ("b", frame(30.0, Way::Up))],
        |ir| {
            let occ = ir
                .model
                .occurrences
                .iter_mut()
                .find(|occ| occ.id == id("a"))
                .unwrap();
            occ.transform = Transform::affine([
                [2.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]);
        },
    );
    assert_eq!(unnamed, Some(-1.0));
}
