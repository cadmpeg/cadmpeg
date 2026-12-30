// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::construction::Construction;
use crate::design::ids::FeatureId;
use crate::design::ops::shared::JointOffset;
use crate::scalar::{Angle, Length};

fn path(ids: &[&str]) -> OccurrencePath {
    ids.iter()
        .map(|id| OccurrenceId::try_from(*id).unwrap())
        .collect()
}

fn shifted(x: f64) -> Transform {
    crate::test_support::quarter_turn_z(x, 0.0, 0.0)
}

#[test]
fn the_steps_give_the_frame_of_a_whole_component_and_the_cache_is_not_read() {
    let path = path(&["test:model:occurrence#a"]);
    let mut on = JointConnector::on_component(Some(path.clone()), Anchor::Current, shifted(3.0));
    let JointConnector::Frame(frame) = &mut on else {
        panic!("a frame connector")
    };
    frame.resolved = None;
    frame.after.push(PostStep::Fixed(shifted(1.0)));
    let expected = shifted(3.0).compose(shifted(1.0)).unwrap();
    assert_eq!(on.component_frame(), Some((Some(&path), expected)));
}

#[test]
fn a_connector_on_an_element_reads_its_resolved_frame() {
    let path = path(&["test:model:occurrence#a"]);
    let mut on = JointConnector::on_component(Some(path.clone()), Anchor::Current, shifted(3.0));
    let JointConnector::Frame(frame) = &mut on else {
        panic!("a frame connector")
    };
    frame.inputs[0].role = None;
    frame.resolved = FrameValue::from_transform(&shifted(8.0));
    assert_eq!(on.component_frame(), Some((Some(&path), shifted(8.0))));
    let JointConnector::Frame(frame) = &mut on else {
        panic!("a frame connector")
    };
    frame.resolved = None;
    assert_eq!(on.component_frame(), None);
}

#[test]
fn a_connector_without_a_path_is_on_the_definition_that_owns_the_joint() {
    let resolved = FrameValue::from_transform(&shifted(1.0));
    let on = |target| {
        JointConnector::Frame(Construction::new(
            vec![ConstructionInput::coincident(Selection::one(
                Anchor::Current,
                Picked::new(target),
            ))],
            resolved.clone(),
        ))
    };
    let datum = PickTarget::Datum {
        feature: FeatureId::mint("test:model:feature#origin").unwrap(),
        part: None,
    };
    let named = PickTarget::Native { within: None };
    assert_eq!(on(datum).component_frame(), Some((None, shifted(1.0))));
    assert_eq!(on(named).component_frame(), None);
    let world = JointConnector::Frame(Construction::new(Vec::new(), resolved));
    assert_eq!(world.component_frame(), Some((None, shifted(1.0))));
}

#[test]
fn the_sense_a_solver_keeps_follows_from_the_placed_frames() {
    let turned = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
    ])
    .unwrap();
    let on =
        |id: &str| JointConnector::on_component(Some(path(&[id])), Anchor::Current, shifted(1.0));
    let mut joint = Joint::new(
        [on("test:model:occurrence#a"), on("test:model:occurrence#b")],
        JointKind::Parallel,
    );
    let over = |id: &OccurrenceId| {
        Some(if id.as_str().ends_with("#a") {
            Transform::identity()
        } else {
            turned
        })
    };
    let same = |_: &OccurrenceId| Some(turned);
    let unread = |_: &OccurrenceId| None;
    for (alignment, senses) in [
        (None, [Some(true), Some(false), None]),
        (Some(Alignment::Aligned), [Some(false); 3]),
        (Some(Alignment::Opposed), [Some(true); 3]),
        (Some(Alignment::Nearest), [Some(true), Some(false), None]),
    ] {
        joint.alignment = alignment;
        assert_eq!(
            [
                joint.opposed(over),
                joint.opposed(same),
                joint.opposed(unread)
            ],
            senses,
            "{:?}",
            joint.alignment
        );
    }
}

fn moving(motion: JointMotion, alignment: Option<Alignment>, angle: Option<Angle>) -> Joint {
    let on = |id: &str| {
        JointConnector::on_component(Some(path(&[id])), Anchor::Current, Transform::identity())
    };
    Joint {
        alignment,
        ..Joint::new(
            [on("test:model:occurrence#a"), on("test:model:occurrence#b")],
            JointKind::Motion {
                motion,
                axes: None,
                offset: JointOffset {
                    angle: angle.map(Dimension::Literal),
                    ..JointOffset::new()
                },
                limits: Vec::new(),
                drives: Vec::new(),
            },
        )
    }
}

fn turned(signs: [f64; 3]) -> impl Fn(&OccurrenceId) -> Option<Transform> {
    let [x, y, z] = signs;
    move |id| {
        if id.as_str().ends_with("#a") {
            return Some(Transform::identity());
        }
        Transform::affine([[x, 0.0, 0.0, 5.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
    }
}

#[test]
fn a_motion_shows_the_sense_on_an_axis_that_it_does_not_turn() {
    let (x, y, z) = (FrameAxis::X, FrameAxis::Y, FrameAxis::Z);
    for (motion, sense) in [
        (JointMotion::Rigid, Some(true)),
        (JointMotion::Slider { axis: x }, Some(true)),
        (JointMotion::Revolute { axis: z }, Some(true)),
        (JointMotion::Planar { axis: z }, Some(true)),
        (JointMotion::Revolute { axis: y }, Some(true)),
        (JointMotion::Revolute { axis: x }, None),
        (JointMotion::Ball, None),
        (
            JointMotion::Native(cadmpeg_core::nonblank_const!("test:motion")),
            None,
        ),
    ] {
        let over = turned([1.0, -1.0, -1.0]);
        assert_eq!(
            moving(motion.clone(), None, None).opposed(&over),
            sense,
            "{motion:?}"
        );
        let stated = moving(motion.clone(), Some(Alignment::Aligned), None);
        assert_eq!(stated.opposed(&over), Some(false), "{motion:?}");
    }
    let about_y = moving(JointMotion::Revolute { axis: y }, None, None);
    assert_eq!(about_y.opposed(turned([-1.0, 1.0, -1.0])), Some(false));
}

#[test]
fn a_joint_that_turns_about_no_axis_keeps_the_half_turn_of_its_placement() {
    let rigid = |alignment, angle| moving(JointMotion::Rigid, alignment, angle);
    let about_z = [-1.0, -1.0, 1.0];
    let about_y = [-1.0, 1.0, -1.0];
    for alignment in [None, Some(Alignment::Nearest)] {
        let joint = rigid(alignment, None);
        for (signs, held) in [
            ([1.0, 1.0, 1.0], [false, false]),
            ([1.0, -1.0, -1.0], [true, false]),
            (about_y, [true, true]),
            (about_z, [false, true]),
        ] {
            let found = [
                joint.opposed(turned(signs)).unwrap(),
                joint.half_turned(turned(signs)),
            ];
            assert_eq!(found, held, "{signs:?}");
        }
        assert!(!joint.half_turned(|_| None));
    }
    let hinge = JointMotion::Revolute { axis: FrameAxis::Z };
    for joint in [
        rigid(Some(Alignment::Aligned), None),
        rigid(None, Some(Angle::default())),
        moving(hinge, None, None),
    ] {
        assert!(!joint.half_turned(turned(about_z)), "{joint:?}");
    }
}

fn left(motion: &JointMotion) -> [Option<bool>; 6] {
    DriveAxis::ALL.map(|freedom| motion.leaves(freedom))
}

#[test]
fn each_motion_leaves_the_freedoms_its_kind_names() {
    let (x, z) = (FrameAxis::X, FrameAxis::Z);
    let some = |free: [u8; 6]| free.map(|free| Some(free == 1));
    for (motion, free) in [
        (JointMotion::Rigid, [0, 0, 0, 0, 0, 0]),
        (JointMotion::Revolute { axis: z }, [0, 0, 0, 0, 0, 1]),
        (JointMotion::Slider { axis: x }, [1, 0, 0, 0, 0, 0]),
        (JointMotion::Cylindrical { axis: z }, [0, 0, 1, 0, 0, 1]),
        (JointMotion::Planar { axis: z }, [1, 1, 0, 0, 0, 1]),
        (JointMotion::Ball, [0, 0, 0, 1, 1, 1]),
        (
            JointMotion::PinSlot { axis: z, slide: x },
            [1, 0, 0, 0, 0, 1],
        ),
    ] {
        assert_eq!(left(&motion), some(free), "{motion:?}");
        assert_eq!(
            JointMotion::leaving(|freedom| motion.leaves(freedom) == Some(true)),
            Some(motion)
        );
    }
    let native = JointMotion::Native(cadmpeg_core::nonblank_const!("test:motion"));
    assert_eq!(left(&native), [None; 6]);
}

#[test]
fn a_set_of_freedoms_that_no_motion_leaves_has_no_motion() {
    assert_eq!(JointMotion::leaving(|_| true), None);
    assert_eq!(
        JointMotion::leaving(|freedom| matches!(
            freedom,
            DriveAxis::Translation {
                axis: FrameAxis::X | FrameAxis::Y
            } | DriveAxis::Rotation { axis: FrameAxis::X }
        )),
        None
    );
}

#[test]
fn a_range_holds_a_bound_and_is_not_reversed() {
    let length = |value| Length::new(value).unwrap();
    assert_eq!(Bounds::<Length>::literal(None, None), Ok(None));
    assert_eq!(
        Bounds::literal(None, Some(length(2.0))),
        Ok(Some(Bounds {
            max: Some(Dimension::Literal(length(2.0))),
            ..Bounds::new()
        }))
    );
    assert!(Bounds::literal(Some(length(2.0)), Some(length(2.0))).is_ok());
    assert_eq!(
        Bounds::literal(Some(length(3.0)), Some(length(2.0))),
        Err(Reversed)
    );
}

#[test]
fn perpendicular_and_non_finite_frames_do_not_settle_opposed() {
    let planar = moving(JointMotion::Planar { axis: FrameAxis::Z }, None, None);
    let perpendicular = |id: &OccurrenceId| {
        if id.as_str().ends_with("#a") {
            return Some(Transform::identity());
        }
        Transform::affine([
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
        ])
    };
    assert_eq!(planar.opposed(perpendicular), None);

    let big = Transform::affine([
        [0.0, 0.0, 1e200, 0.0],
        [0.0, 0.0, 1e200, 0.0],
        [0.0, 0.0, 1e200, 0.0],
    ])
    .unwrap();
    let opposing_big = Transform::affine([
        [0.0, 0.0, 1e200, 0.0],
        [0.0, 0.0, -1e200, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ])
    .unwrap();
    assert_eq!(frame_alignment(&big, &big, FrameAxis::Z), None);
    assert_eq!(frame_alignment(&big, &opposing_big, FrameAxis::Z), None);
    assert_eq!(
        planar.opposed(|_| Some(big)),
        None,
        "dot product overflowing to infinity must return None"
    );
    assert_eq!(
        planar.opposed(|id| Some(if id.as_str().ends_with("#a") {
            big
        } else {
            opposing_big
        })),
        None,
        "dot product canceling inf - inf to NaN must return None"
    );
}

fn limited(motion: JointMotion, limits: Vec<AxisLimits>) -> Joint {
    let mut joint = moving(motion, None, None);
    let JointKind::Motion { limits: held, .. } = &mut joint.kind else {
        panic!("a motion joint");
    };
    *held = limits;
    joint
}

#[test]
fn a_joint_about_one_axis_reverses_with_its_coordinate() {
    let [axis, other] = [FrameAxis::Z, FrameAxis::X];
    let limit = |axis| AxisLimits::Rotation {
        axis,
        limits: None,
        rest: None,
    };
    for motion in [
        JointMotion::Revolute { axis },
        JointMotion::Slider { axis },
        JointMotion::Cylindrical { axis },
    ] {
        assert!(limited(motion.clone(), vec![limit(axis)]).reverses());
        assert!(!limited(motion, vec![limit(other)]).reverses());
    }
}

#[test]
fn a_joint_with_a_motion_of_its_first_frame_does_not_reverse() {
    let [axis, slide] = [FrameAxis::Z, FrameAxis::X];
    assert!(!limited(JointMotion::PinSlot { axis, slide }, Vec::new()).reverses());
    assert!(limited(JointMotion::Planar { axis }, Vec::new()).reverses());
    assert!(limited(JointMotion::Ball, Vec::new()).reverses());
    let limit = AxisLimits::Rotation {
        axis,
        limits: None,
        rest: None,
    };
    assert!(!limited(JointMotion::Planar { axis }, vec![limit.clone()]).reverses());
    assert!(!limited(JointMotion::Ball, vec![limit]).reverses());
}

#[test]
fn a_freedom_reads_its_coordinate_from_the_place_of_the_second_frame() {
    // A quarter turn about z takes x to y, a displacement keeps its axis.
    let placed = crate::test_support::quarter_turn_z(3.0, 4.0, 5.0);
    let about = |axis| DriveAxis::Rotation { axis }.coordinate(&placed);
    let along = |axis| DriveAxis::Translation { axis }.coordinate(&placed);
    assert!((about(FrameAxis::Z) - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    let axes = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z];
    assert_eq!(axes.map(along), [3.0, 4.0, 5.0]);
    // The same turn about x takes y to z.
    let turned = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
    ])
    .unwrap();
    let x = DriveAxis::Rotation { axis: FrameAxis::X };
    assert!((x.coordinate(&turned) - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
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
    let of = Dimension::Parameter(
        crate::design::ids::ParameterId::mint("test:design:parameter#r").unwrap(),
    );
    for (coupling, expected) in [
        (gear(ratio(-3.0), radii.clone()), Some(-3.0)),
        (gear(None, radii.clone()), Some(-2.5)),
        (gear(Some(of), radii.clone()), None),
        (gear(None, [literal(30.0), None]), None),
        (gear(None, [literal(30.0), literal(0.0)]), None),
        (belt(None, radii), Some(2.5)),
        (rack(ratio(0.25), literal(9.0)), Some(4.0)),
        (rack(None, literal(9.0)), Some(9.0)),
        (rack(ratio(0.0), None), None),
        (
            Coupling::Screw {
                pitch: literal(TAU),
            },
            Some(1.0),
        ),
        (Coupling::Screw { pitch: None }, None),
    ] {
        assert_eq!(coupling.rate(), expected, "{coupling:?}");
    }
}

#[test]
fn a_motion_names_the_one_rotation_or_translation_it_leaves() {
    let [axis, slide] = [FrameAxis::X, FrameAxis::Y];
    let [about, along] = [
        DriveAxis::Rotation { axis },
        DriveAxis::Translation { axis: slide },
    ];
    let both = JointMotion::PinSlot { axis, slide };
    assert_eq!(
        [true, false].map(|turns| both.sole(turns)),
        [Some(about), Some(along)]
    );
    let plane = JointMotion::Planar { axis };
    assert_eq!(
        [true, false].map(|turns| plane.sole(turns)),
        [Some(about), None]
    );
    assert_eq!(JointMotion::Ball.sole(true), None);
    assert_eq!(JointMotion::Rigid.sole(true), None);
}

#[test]
fn an_angle_takes_the_turn_nearest_to_its_range() {
    let within = |angle, low, high| turn_within(angle, [low, high], 360.0);
    assert_eq!(within(-170.0, Some(0.0), Some(270.0)), 190.0);
    assert_eq!(within(170.0, None, Some(-90.0)), -190.0);
    // The range holds it, or no turn is nearer.
    assert_eq!(within(20.0, None, None), 20.0);
    assert_eq!(within(20.0, Some(0.0), Some(720.0)), 20.0);
    assert_eq!(within(20.0, Some(30.0), Some(40.0)), 20.0);
    assert_eq!(within(0.0, Some(760.0), Some(1100.0)), 1080.0);
    assert_eq!(within(0.0, None, Some(-900.0)), -1080.0);
    // A rounded placement at the lower bound.
    assert_eq!(within(-1e-6, Some(0.0), Some(360.0)), -1e-6);
}
