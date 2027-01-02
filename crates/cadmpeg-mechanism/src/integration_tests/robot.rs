// SPDX-License-Identifier: Apache-2.0
//! The links and joints of a robot model. The expected places follow from the
//! placements of the components and the frames of the joints.

use std::collections::BTreeSet;

use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, DriveMode, JointDrive};
use cadmpeg_ir::ids::ColliderId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::physics::Collider;
use cadmpeg_ir::scalar::{Angle, FiniteVector3, Length};
use cadmpeg_ir::up_axis::UpAxis;

use super::*;
use crate::robot::{At, Form, Freedom, Held, Hold, Link, Mesh, Motion, Pose, Robot};

const MM: f64 = 1e-3;

fn robot(ir: &CadIr) -> (Robot, Vec<String>) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let (robot, losses) = Robot::of(&ctx, ir).expect("robot");
    let mut codes = codes(&losses);
    codes.retain(|code| code != "mechanism/density.assumed");
    (robot, codes)
}

/// `pose` as a transform in metres.
fn frame(pose: &Pose) -> Transform {
    let [w, x, y, z] = pose.rotation;
    Transform::affine([
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
            pose.position[0],
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
            pose.position[1],
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
            pose.position[2],
        ],
    ])
    .unwrap()
}

/// The turn by `angle` about the line through `point` along `axis`.
fn about(point: [f64; 3], axis: [f64; 3], angle: f64) -> Transform {
    let (sin, cos) = (angle / 2.0).portable_sin_cos();
    let turn = frame(&Pose {
        position: [0.0; 3],
        rotation: [cos, sin * axis[0], sin * axis[1], sin * axis[2]],
    });
    let [x, y, z] = point;
    let back = translation(-x, -y, -z);
    chain(&[translation(x, y, z), turn, back])
}

fn chain(steps: &[Transform]) -> Transform {
    steps.iter().fold(Transform::identity(), |all, step| {
        all.compose(*step).unwrap()
    })
}

fn assert_same(found: Transform, expected: Transform) {
    let rows = found.affine_rows().into_iter().flatten();
    for (a, b) in rows.zip(expected.affine_rows().into_iter().flatten()) {
        assert!((a - b).abs() < 1e-9, "{found:?} is not {expected:?}");
    }
}

fn step(freedom: &Freedom, point: [f64; 3], axis: [f64; 3], by: f64) -> Transform {
    match freedom.motion {
        Motion::Slide => translation(axis[0] * by, axis[1] * by, axis[2] * by),
        Motion::Turn | Motion::Ball => about(point, axis, by),
    }
}

/// The place of a held link in the other where each coordinate has moved by
/// `by`, after the frames of the joint, and after the axes in the held link.
fn both_ways(hold: &Hold, by: f64) -> [Transform; 2] {
    let [first, second] = &hold.joint.frames;
    let mut framed = frame(first);
    let mut moved = frame(&hold.place);
    for freedom in &hold.joint.freedoms {
        let next = step(freedom, [0.0; 3], freedom.axis, freedom.at + by);
        framed = framed.compose(next).unwrap();
        let next = step(freedom, freedom.point, freedom.along, by);
        moved = moved.compose(next).unwrap();
    }
    let second = frame(second).try_inverse_affine().unwrap();
    [framed.compose(second).unwrap(), moved]
}

fn hold(link: &Link) -> &Hold {
    match &link.held {
        Held::By(hold) => hold,
        Held::Free(_) => panic!("{} is free", link.name),
    }
}

/// A joint between `frames` on the components `sides`.
fn joint(
    ir: &mut CadIr,
    key: &str,
    sides: [(&str, Transform); 2],
    motion: JointMotion,
    limits: Vec<AxisLimits>,
    drives: Vec<JointDrive>,
) {
    let joint = Joint::new(
        sides.map(|(on, frame)| {
            let path = (!on.is_empty()).then(|| [occurrence(on)].into_iter().collect());
            JointConnector::on_component(path, Anchor::Current, frame)
        }),
        JointKind::Motion {
            motion,
            axes: None,
            offset: JointOffset::new(),
            limits,
            drives,
        },
    );
    relate(ir, "", key, FeatureOperation::Joint(Box::new(joint)));
}

fn angles(axis: FrameAxis, [min, max]: [f64; 2]) -> AxisLimits {
    let bound = |value| Some(Dimension::Literal(Angle::new(value).unwrap()));
    let limits = Bounds {
        min: bound(min),
        max: bound(max),
        ..Bounds::new()
    };
    AxisLimits::Rotation {
        axis,
        limits: Some(limits),
        rest: None,
    }
}

const ABOUT_Z: DriveAxis = DriveAxis::Rotation { axis: FrameAxis::Z };

#[test]
fn parts_that_nothing_holds_are_free_where_the_document_places_them() {
    let ir = assembly(&[
        ("", "a", "cube", translation(1.0, 2.0, 3.0)),
        ("", "b", "cube", translation(31.0, 2.0, 3.0)),
    ]);
    let (robot, codes) = robot(&ir);
    assert!(codes.is_empty(), "{codes:?}");
    assert!((robot.gravity - 9.81).abs() < 1e-12);
    assert_eq!(robot.meshes.len(), 1, "one body is one mesh");
    assert_eq!(robot.links.len(), 2);
    for (link, x) in robot.links.iter().zip([1.0, 31.0]) {
        let Held::Free(place) = &link.held else {
            panic!("{} is held", link.name);
        };
        assert_same(frame(place), translation(x * MM, 2.0 * MM, 3.0 * MM));
        assert!(close(link.inertial.mass, CUBE_MASS));
        for found in link.inertial.center.position {
            assert!(close(found, 5.0 * MM), "{found}");
        }
        // A cube of side s has the moment m s² / 6 about each axis.
        let moment = CUBE_MASS * 1e-4 / 6.0;
        for found in link.inertial.moments {
            assert!((found - moment).abs() < 1e-9 * moment, "{found}");
        }
        assert!(link
            .shapes
            .iter()
            .all(|shape| shape.shown && shape.contact.is_some()));
    }
}

#[test]
fn the_axes_of_a_joint_move_a_link_as_its_frames_do() {
    let near = quarter_turn_z(4.0, -2.0, 7.0);
    let far = translation(-6.0, 1.0, 2.0);
    let limits = || {
        [FrameAxis::X, FrameAxis::Y, FrameAxis::Z]
            .map(|axis| angles(axis, [-3.0, 3.0]))
            .to_vec()
    };
    for (motion, limits, freedoms) in [
        (JointMotion::Rigid, Vec::new(), 0),
        (JointMotion::Revolute { axis: FrameAxis::X }, Vec::new(), 1),
        (JointMotion::Slider { axis: FrameAxis::Y }, Vec::new(), 1),
        (
            JointMotion::Cylindrical { axis: FrameAxis::Z },
            Vec::new(),
            2,
        ),
        (JointMotion::Planar { axis: FrameAxis::X }, Vec::new(), 3),
        (JointMotion::Ball, Vec::new(), 1),
        (JointMotion::Ball, limits(), 3),
    ] {
        // The limits of a ball are on the turns from its first side.
        let reversed = !(motion == JointMotion::Ball && freedoms == 3);
        for sides in [Some(["a", "b"]), reversed.then_some(["b", "a"])] {
            let Some(sides) = sides else {
                continue;
            };
            let mut ir = pair();
            // The second part stands where the frames of the joint place it
            // with a turn about z and a slide along each axis.
            let turned = matches!(&motion, JointMotion::Cylindrical { .. } | JointMotion::Ball);
            let apart = match (&motion, turned) {
                (_, true) if freedoms == 2 => chain(&[
                    translation(0.0, 0.0, 3.0),
                    about([0.0; 3], [0.0, 0.0, 1.0], 0.4),
                ]),
                (_, true) => about([0.0; 3], [0.6, 0.0, 0.8], 0.4),
                (JointMotion::Slider { .. }, _) => translation(0.0, 5.0, 0.0),
                (JointMotion::Revolute { .. }, _) => about([0.0; 3], [1.0, 0.0, 0.0], -0.7),
                (JointMotion::Planar { .. }, _) => chain(&[
                    translation(0.0, 5.0, -4.0),
                    about([0.0; 3], [1.0, 0.0, 0.0], -0.7),
                ]),
                _ => Transform::identity(),
            };
            let place = |ir: &CadIr, key: &str| {
                let mut placed = ir.model.occurrences.iter();
                let placed = placed.find(|placed| placed.id == occurrence(key));
                placed.unwrap().transform.unwrap()
            };
            let first = place(&ir, sides[0]);
            let second = chain(&[first, near, apart, far.try_inverse_affine().unwrap()]);
            let mut placed = ir.model.occurrences.iter_mut();
            let placed = placed.find(|placed| placed.id == occurrence(sides[1]));
            placed.unwrap().transform = Some(second);
            ground(&mut ir, "", "a");
            let connectors = [(sides[0], near), (sides[1], far)];
            joint(
                &mut ir,
                "held",
                connectors,
                motion.clone(),
                limits.clone(),
                Vec::new(),
            );

            let (robot, codes) = robot(&ir);
            assert!(codes.is_empty(), "{motion:?}: {codes:?}");
            let base = hold(&robot.links[0]);
            assert_eq!((base.parent, base.joint.freedoms.len()), (None, 0));
            let held = hold(&robot.links[1]);
            assert_eq!(held.parent, Some(0));
            assert_eq!(held.joint.freedoms.len(), freedoms, "{motion:?}");
            let expected = place(&ir, "a").try_inverse_affine().unwrap();
            let expected = expected.compose(place(&ir, "b")).unwrap();
            let [framed, moved] = both_ways(held, 0.0);
            let mut metres = expected.affine_rows();
            for row in &mut metres {
                row[3] *= MM;
            }
            assert_same(moved, Transform::affine(metres).unwrap());
            assert_same(framed, moved);
            let [framed, moved] = both_ways(held, 0.3);
            assert_same(framed, moved);
        }
    }
}

#[test]
fn limits_and_drives_are_in_metres_radians_and_newtons() {
    let real = |value| FiniteReal::new(value);
    let least = |value| NonNegativeReal::new(value);
    let drive = |axis| JointDrive {
        target_position: real(20.0),
        target_velocity: real(40.0),
        stiffness: least(3.0e6),
        damping: least(5.0e6),
        max_force: least(7.0e6),
        ..JointDrive::new(axis, DriveMode::Force)
    };
    let along = DriveAxis::Translation { axis: FrameAxis::Z };
    let millimetres = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
    let slide = AxisLimits::Translation {
        axis: FrameAxis::Z,
        limits: Some(Bounds {
            min: millimetres(-10.0),
            max: millimetres(250.0),
            ..Bounds::new()
        }),
        rest: None,
    };
    for (motion, axis, limits, expected, driven) in [
        (
            JointMotion::Slider { axis: FrameAxis::Z },
            along,
            slide,
            [-0.01, 0.25],
            // The base units of CADIR are kilograms, millimetres, and seconds.
            [0.02, 0.04, 3.0e6, 5.0e6, 7.0e3],
        ),
        (
            JointMotion::Revolute { axis: FrameAxis::Z },
            ABOUT_Z,
            angles(FrameAxis::Z, [-0.5, 1.5]),
            [-0.5, 1.5],
            [20.0, 40.0, 3.0, 5.0, 7.0],
        ),
    ] {
        let mut ir = pair();
        ground(&mut ir, "", "a");
        let sides = [
            ("a", translation(30.0, 0.0, 0.0)),
            ("b", Transform::identity()),
        ];
        joint(
            &mut ir,
            "held",
            sides,
            motion,
            vec![limits],
            vec![drive(axis)],
        );
        let (robot, _) = robot(&ir);
        let freedom = &hold(&robot.links[1]).joint.freedoms[0];
        assert_eq!(freedom.limits.map(Option::unwrap), expected);
        let [found] = freedom.drives.as_slice() else {
            panic!("{:?}", freedom.drives);
        };
        let found = [
            found.position,
            found.velocity,
            found.stiffness,
            found.damping,
            found.limit.unwrap(),
        ];
        for (found, expected) in found.into_iter().zip(driven) {
            assert!(close(found, expected), "{found} is not {expected}");
        }
    }
}

/// Two hinges and a slide on one grounded part.
fn machine() -> CadIr {
    let mut ir = assembly(&[
        ("", "a", "cube", translation(1.0, 2.0, 3.0)),
        ("", "b", "spare", translation(31.0, 2.0, 3.0)),
        ("", "c", "cube", translation(61.0, 2.0, 3.0)),
        ("", "d", "spare", translation(91.0, 2.0, 3.0)),
    ]);
    ground(&mut ir, "", "a");
    let turn = || JointMotion::Revolute { axis: FrameAxis::Z };
    let slide = JointMotion::Slider { axis: FrameAxis::X };
    let at = |x| ("a", translation(x, 0.0, 0.0));
    let own = Transform::identity();
    joint(
        &mut ir,
        "first",
        [at(30.0), ("b", own)],
        turn(),
        Vec::new(),
        Vec::new(),
    );
    joint(
        &mut ir,
        "second",
        [at(60.0), ("c", own)],
        turn(),
        Vec::new(),
        Vec::new(),
    );
    joint(
        &mut ir,
        "slide",
        [at(85.0), ("d", own)],
        slide,
        Vec::new(),
        Vec::new(),
    );
    ir
}

fn couple(ir: &mut CadIr, coupling: Coupling, joints: [&str; 2]) {
    let relation = Joint::new(
        [(); 2]
            .map(|()| JointConnector::on_component(None, Anchor::Current, Transform::identity())),
        JointKind::Coupling {
            coupling,
            joints: OrderedSelection::named(
                Anchor::Current,
                joints
                    .map(|key| Picked::new(PickTarget::Feature(feature_id(key))))
                    .to_vec(),
            )
            .ok(),
        },
    );
    let relation = FeatureOperation::Joint(Box::new(relation));
    relate(ir, "", "relation", relation);
}

#[test]
fn a_follower_has_the_rate_of_its_coupling_in_metres_and_radians() {
    let gear = Coupling::Gear {
        ratio: FiniteReal::new(-2.0).map(Dimension::Literal),
        radii: [None, None],
    };
    // The pinion turns by 0.1 radians per millimetre: 0.01 metres per radian.
    let rack = Coupling::RackPinion {
        ratio: FiniteReal::new(0.1).map(Dimension::Literal),
        pitch_radius: None,
    };
    for (coupling, joints, rates) in [
        (gear, ["first", "second"], [-2.0, -0.5]),
        (rack, ["first", "slide"], [0.01, 100.0]),
    ] {
        let mut ir = machine();
        couple(&mut ir, coupling, joints);
        let (robot, codes) = robot(&ir);
        assert!(codes.is_empty(), "{codes:?}");
        let [found] = robot.followers.as_slice() else {
            panic!("{:?}", robot.followers);
        };
        let expected = rates[usize::from(found.leader > found.follower)];
        assert!(close(found.rate, expected), "{found:?}");
        // The parts are where the document has them.
        let at = |at: At| robot.freedom(at).unwrap().at;
        let rest = at(found.follower) - found.rate * at(found.leader);
        assert!(close(found.offset, rest), "{found:?}");
    }
}

#[test]
fn a_coupling_can_be_on_a_joint_that_closes_a_loop() {
    let rack = |ratio| Coupling::RackPinion {
        ratio,
        pitch_radius: None,
    };
    let ratio = FiniteReal::new(0.1).map(Dimension::Literal);
    for (stated, expected) in [
        (ratio, None),
        (None, Some("mechanism/coupling.not-in-model")),
    ] {
        let mut ir = machine();
        let turn = JointMotion::Revolute { axis: FrameAxis::Z };
        let sides = [
            ("b", translation(30.0, 0.0, 0.0)),
            ("c", Transform::identity()),
        ];
        joint(&mut ir, "zz", sides, turn, Vec::new(), Vec::new());
        couple(&mut ir, rack(stated), ["zz", "slide"]);
        let (robot, codes) = robot(&ir);
        assert_eq!(codes.first().map(String::as_str), expected);
        let on = |at: At| robot.freedom(at).unwrap().name.as_str();
        let ends = robot.followers.iter();
        let ends: Vec<_> = ends
            .map(|end| BTreeSet::from([on(end.follower), on(end.leader)]))
            .collect();
        assert_eq!(robot.loops.len(), 1);
        let closing = robot.loops[0].1.joint.name.as_str();
        let coupled = expected.is_none();
        assert_eq!(ends.len(), usize::from(coupled));
        assert_eq!(ends.iter().any(|ends| ends.contains(closing)), coupled);
    }
}

#[test]
fn a_joint_that_closes_a_loop_is_beside_the_tree() {
    let mut ir = machine();
    let turn = JointMotion::Revolute { axis: FrameAxis::Z };
    let sides = [
        ("b", translation(30.0, 0.0, 0.0)),
        ("c", Transform::identity()),
    ];
    joint(&mut ir, "closing", sides, turn, Vec::new(), Vec::new());
    let (robot, codes) = robot(&ir);
    assert!(codes.is_empty(), "{codes:?}");
    assert_eq!(robot.links.len(), 4);
    let [(link, held)] = robot.loops.as_slice() else {
        panic!("{:?}", robot.loops);
    };
    assert_ne!(Some(*link), held.parent);
    let [framed, moved] = both_ways(held, 0.2);
    assert_same(framed, moved);
}

#[test]
fn gravity_acts_against_z_where_the_document_has_y_up() {
    let mut ir = pair();
    ir.up_axis = Some(UpAxis::Y);
    let (robot, _) = robot(&ir);
    let Held::Free(place) = &robot.links[0].held else {
        panic!("the link is held");
    };
    // The least turn takes y to z and z to −y.
    let found = place.position;
    for (found, expected) in found.into_iter().zip([1.0, -3.0, 2.0]) {
        assert!(close(found, expected * MM), "{found} is not {expected}");
    }
    let up = frame(place).apply_vector(cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0));
    let up = up.unwrap().get();
    assert!((up.z - 1.0).abs() < 1e-12, "{up:?}");
}

/// Six times the volume that the triangles of `mesh` enclose, and the sums
/// that give their center.
fn volume(mesh: &Mesh) -> (f64, [f64; 3]) {
    let mut total = 0.0;
    let mut center = [0.0; 3];
    for corners in &mesh.triangles {
        let [a, b, c] =
            corners.map(|at| mesh.vertices[usize::try_from(at).unwrap()].map(f64::from));
        let six = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]);
        total += six;
        for (sum, axis) in center.iter_mut().zip(0..3) {
            *sum += six * (a[axis] + b[axis] + c[axis]) / 4.0;
        }
    }
    (total / 6.0, center.map(|sum| sum / total))
}

#[test]
fn a_mirrored_or_scaled_link_has_its_geometry_around_its_mass() {
    for (scale, volumes) in [((-1.0, 1.0, 1.0), 1.0), ((2.0, 2.0, 2.0), 8.0)] {
        let place = chain(&[
            translation(5.0, 6.0, 7.0),
            scale_xyz(scale.0, scale.1, scale.2),
        ]);
        let ir = assembly(&[("", "a", "cube", place)]);
        let (robot, _) = robot(&ir);
        let link = &robot.links[0];
        assert!(close(link.inertial.mass, volumes * CUBE_MASS));
        let [shape] = link.shapes.as_slice() else {
            panic!("{:?}", link.shapes);
        };
        let Form::Mesh(mesh) = shape.form else {
            panic!("{:?}", shape.form);
        };
        assert_eq!(shape.place, Pose::default());
        let (found, center) = volume(&robot.meshes[mesh]);
        assert!((found - volumes * 1e-6).abs() < 1e-11, "{found}");
        for (found, expected) in center.into_iter().zip(link.inertial.center.position) {
            assert!((found - expected).abs() < 1e-7, "{found} is not {expected}");
        }
    }
}

#[test]
fn a_joint_whose_motion_is_not_read_lets_its_part_loose() {
    let mut ir = pair();
    ground(&mut ir, "", "a");
    let odd = JointMotion::Native(cadmpeg_core::nonblank_const!("odd"));
    let sides = [("a", Transform::identity()), ("b", Transform::identity())];
    joint(&mut ir, "odd", sides, odd, Vec::new(), Vec::new());
    let (robot, codes) = robot(&ir);
    assert!(
        codes
            .iter()
            .any(|code| code == "mechanism/joint.not-in-model"),
        "{codes:?}"
    );
    assert!(robot
        .links
        .iter()
        .any(|link| matches!(link.held, Held::Free(_))));
}

#[test]
fn a_primitive_collider_is_a_hidden_shape_that_moves_with_its_target() {
    let mut ir = pair();
    ir.model.colliders.push(Collider::new(
        ColliderId::mint("test:model:collider#ball").unwrap(),
        on("b").into(),
        ColliderShape::Sphere {
            center: FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap(),
            radius: PositiveReal::new(4.0).unwrap(),
        },
        true,
    ));
    ir.finalize();
    let (robot, _) = robot(&ir);
    let shapes = robot.links.iter().flat_map(|link| &link.shapes);
    let balls: Vec<_> = shapes
        .filter(|shape| matches!(shape.form, Form::Ball(_)))
        .collect();
    let [ball] = balls.as_slice() else {
        panic!("{balls:?}");
    };
    assert_eq!(ball.form, Form::Ball(4.0 * MM));
    assert!(!ball.shown && ball.contact.is_some());
    assert_same(frame(&ball.place), translation(MM, 2.0 * MM, 3.0 * MM));
}

#[test]
fn a_speed_that_the_source_states_is_reported() {
    let mut ir = pair();
    complete(&mut ir, None);
    let speed = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 5.0);
    ir.model.rigid_bodies[0].linear_velocity = FiniteVector3::new(speed);
    let (_, codes) = robot(&ir);
    assert_eq!(codes, ["mechanism/body.velocity-omitted"]);
}

fn native(limits: Vec<AxisLimits>) -> (JointMotion, Vec<AxisLimits>) {
    let motion = JointMotion::Native(cadmpeg_core::nonblank_const!("usd:PhysicsJoint"));
    (motion, limits)
}

fn locked(axis: FrameAxis) -> AxisLimits {
    let zero = || Some(Dimension::Literal(Length::ZERO));
    AxisLimits::Translation {
        axis,
        limits: Some(Bounds {
            min: zero(),
            max: zero(),
            ..Bounds::new()
        }),
        rest: None,
    }
}

/// The second part of [`pair`] where `first` · `apart` places it.
fn stand(ir: &mut CadIr, first: Transform, apart: Transform) {
    let mut placed = ir.model.occurrences.iter_mut();
    let placed = placed.find(|placed| placed.id == occurrence("b"));
    placed.unwrap().transform = Some(chain(&[translation(1.0, 2.0, 3.0), first, apart]));
}

#[test]
fn a_joint_that_slides_and_turns_freely_slides_along_its_first_side() {
    let near = quarter_turn_z(4.0, -2.0, 7.0);
    let mut ir = pair();
    ground(&mut ir, "", "a");
    let apart = chain(&[
        translation(5.0, 0.0, 0.0),
        about([0.0; 3], [0.0, 0.6, 0.8], 1.1),
    ]);
    stand(&mut ir, near, apart);
    let (motion, limits) = native(vec![locked(FrameAxis::Y), locked(FrameAxis::Z)]);
    let sides = [("a", near), ("b", Transform::identity())];
    joint(&mut ir, "held", sides, motion, limits, Vec::new());
    let (robot, codes) = robot(&ir);
    assert!(codes.is_empty(), "{codes:?}");
    let held = hold(&robot.links[1]);
    for by in [0.0, 0.3] {
        let [framed, moved] = both_ways(held, by);
        assert_same(framed, moved);
    }
    let [slide, ball] = held.joint.freedoms.as_slice() else {
        panic!("{:?}", held.joint.freedoms);
    };
    assert_eq!((slide.motion, ball.motion), (Motion::Slide, Motion::Ball));
    let along = cadmpeg_ir::math::Vector3::from(slide.along);
    let along = frame(&held.place).apply_vector(along).unwrap().get();
    let expected = near.linear_columns()[0].get();
    assert!((along - expected).norm() < 1e-9, "{along:?}");
}

#[test]
fn two_turns_start_within_their_limits() {
    let axes = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z];
    let units = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (angles_at, bounds) in [
        // The third angle is locked at zero.
        ([0.2, 2.1, 0.0], [[-0.4, 0.4], [0.0, 2.6], [0.0, 0.0]]),
        ([0.2, -2.1, 0.0], [[-0.4, 0.4], [-2.6, 0.0], [0.0, 0.0]]),
        ([0.0, 2.1, 0.3], [[0.0, 0.0], [0.0, 2.6], [-0.4, 0.4]]),
        ([0.2, 2.1, 0.3], [[-0.4, 0.4], [0.0, 2.6], [-0.4, 0.4]]),
        // The turns about x and z are about one line.
        (
            [0.3, std::f64::consts::FRAC_PI_2, 0.0],
            [[-0.4, 0.4], [0.0, 2.6], [0.0, 0.0]],
        ),
        (
            [0.0, -std::f64::consts::FRAC_PI_2, 0.3],
            [[0.0, 0.0], [-2.6, 0.0], [-0.4, 0.4]],
        ),
    ] {
        let mut ir = pair();
        ground(&mut ir, "", "a");
        let steps: Vec<_> = units
            .iter()
            .zip(angles_at)
            .map(|(axis, angle)| about([0.0; 3], *axis, angle))
            .collect();
        stand(&mut ir, Transform::identity(), chain(&steps));
        let mut limits: Vec<_> = axes.map(locked).to_vec();
        limits.extend(
            axes.into_iter()
                .zip(bounds)
                .map(|(axis, at)| angles(axis, at)),
        );
        let (motion, limits) = native(limits);
        let sides = [("a", Transform::identity()), ("b", Transform::identity())];
        joint(&mut ir, "held", sides, motion, limits, Vec::new());
        let (robot, codes) = robot(&ir);
        assert!(codes.is_empty(), "{codes:?}");
        let held = hold(&robot.links[1]);
        let expected = angles_at.iter().zip(bounds);
        let expected: Vec<_> = expected.filter(|(_, bounds)| *bounds != [0.0; 2]).collect();
        assert_eq!(held.joint.freedoms.len(), expected.len());
        for (freedom, (angle, _)) in held.joint.freedoms.iter().zip(expected) {
            assert!((freedom.at - angle).abs() < 1e-7, "{freedom:?}: {angle}");
        }
    }
}

#[test]
fn a_part_that_forces_do_not_move_holds_the_joints_on_it() {
    for (kinematic, enabled) in [(true, true), (false, false)] {
        let mut ir = pair();
        complete(&mut ir, None);
        let mut bodies = ir.model.rigid_bodies.iter_mut();
        let body = bodies.find(|body| body.target.entity == on("b")).unwrap();
        (body.kinematic, body.enabled) = (kinematic, enabled);
        let sides = [
            ("a", translation(30.0, 0.0, 0.0)),
            ("b", Transform::identity()),
        ];
        let turn = JointMotion::Revolute { axis: FrameAxis::Z };
        joint(&mut ir, "held", sides, turn, Vec::new(), Vec::new());
        let (robot, codes) = robot(&ir);
        assert!(codes.is_empty(), "{codes:?}");
        let base = hold(&robot.links[0]);
        assert_eq!((base.parent, base.joint.freedoms.len()), (None, 0));
        assert_same(
            frame(&base.place),
            translation(31.0 * MM, 2.0 * MM, 3.0 * MM),
        );
        let arm = hold(&robot.links[1]);
        assert_eq!((arm.parent, arm.joint.freedoms.len()), (Some(0), 1));
    }
}

fn collider(key: &str, target: PhysicsTarget, shape: ColliderShape) -> Collider {
    let id = ColliderId::mint(format!("test:model:collider#{key}")).unwrap();
    Collider::new(id, target.into(), shape, true)
}

#[test]
fn a_mesh_without_a_body_collides_where_the_source_gives_it_a_collider() {
    for collides in [false, true] {
        let mut ir = pair();
        let corners = [
            [0.0, 0.0, 0.0],
            [9.0, 0.0, 0.0],
            [0.0, 9.0, 0.0],
            [0.0, 0.0, 9.0],
        ];
        let rows = TessellationMesh::List {
            vertices: corners.map(Point3::from).to_vec(),
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        let id = TessellationId::mint("test:model:mesh#0").unwrap();
        let mut mesh = Tessellation::new(id, rows, Vec::new()).unwrap();
        mesh.of = Meshed::definition(definition("cube"));
        ir.model.tessellations.push(mesh);
        if collides {
            let hull = collider("hull", on("a"), ColliderShape::ConvexHull);
            ir.model.colliders.push(hull);
        }
        ir.finalize();
        let (robot, codes) = robot(&ir);
        assert_eq!(
            codes.contains(&"mechanism/mesh.without-body".to_owned()),
            !collides,
            "{codes:?}"
        );
        let link = robot.links.iter().find(|link| link.shapes.len() == 2);
        let contacts = link.unwrap().shapes.iter();
        let contacts = contacts.filter(|shape| shape.contact.is_some()).count();
        assert_eq!(contacts, 1 + usize::from(collides));
    }
}

#[test]
fn a_primitive_collider_takes_the_scale_and_the_mirror_of_its_component() {
    let length = |value| PositiveReal::new(value).unwrap();
    let point = |x, y, z| FinitePoint3::new(Point3::new(x, y, z)).unwrap();
    let box_ = || ColliderShape::Cuboid {
        placement: translation(1.0, 2.0, 3.0),
        size: [length(2.0), length(4.0), length(6.0)],
    };
    let ball = || ColliderShape::Sphere {
        center: point(1.0, 2.0, 3.0),
        radius: length(4.0),
    };
    for (shape, (x, y, z), expected) in [
        (
            box_(),
            (-1.0, 1.0, 1.0),
            Some(Form::Cuboid([2.0 * MM, 4.0 * MM, 6.0 * MM])),
        ),
        (
            box_(),
            (1.0, 2.0, 3.0),
            Some(Form::Cuboid([2.0 * MM, 8.0 * MM, 18.0 * MM])),
        ),
        (ball(), (2.0, -2.0, 2.0), Some(Form::Ball(8.0 * MM))),
        (ball(), (1.0, 2.0, 3.0), None),
    ] {
        let place = chain(&[translation(5.0, 6.0, 7.0), scale_xyz(x, y, z)]);
        let mut ir = assembly(&[("", "a", "cube", place)]);
        ir.model.colliders.push(collider("own", on("a"), shape));
        ir.finalize();
        let (robot, codes) = robot(&ir);
        let stretched = codes.contains(&"mechanism/collider.stretched".to_owned());
        assert_eq!(stretched, expected.is_none(), "{codes:?}");
        let link = &robot.links[0];
        let mut shapes = link.shapes.iter();
        let found = shapes.find(|shape| !matches!(shape.form, Form::Mesh(_)));
        assert_eq!(found.is_some(), expected.is_some());
        let (Some(found), Some(expected)) = (found, expected) else {
            continue;
        };
        let sizes = |form: Form| match form {
            Form::Cuboid(size) => size,
            Form::Ball(radius) => [radius; 3],
            other => panic!("{other:?}"),
        };
        for (found, expected) in sizes(found.form).into_iter().zip(sizes(expected)) {
            assert!(close(found, expected), "{found} is not {expected}");
        }
        let Held::Free(held) = &link.held else {
            panic!("the link is held");
        };
        let center = frame(held).compose(frame(&found.place)).unwrap();
        let center = center.translation().get();
        let expected = [5.0 + x, 2.0_f64.mul_add(y, 6.0), 3.0_f64.mul_add(z, 7.0)];
        for (found, expected) in [center.x, center.y, center.z].into_iter().zip(expected) {
            assert!(close(found, expected * MM), "{found} is not {expected}");
        }
    }
}

#[test]
fn a_mass_center_is_in_the_axes_of_an_unevenly_scaled_part() {
    let place = quarter_turn_z(5.0, 6.0, 7.0)
        .compose(scale_xyz(1.0, 2.0, 3.0))
        .unwrap();
    let mut ir = assembly(&[("", "a", "cube", place)]);
    state(&mut ir, on("a"), |mass| {
        mass.mass = PositiveReal::new(2.0);
        mass.center_of_mass = FinitePoint3::new(Point3::new(1.0, 1.0, 1.0));
    });
    let (robot, _) = robot(&ir);
    let Held::Free(held) = &robot.links[0].held else {
        panic!("the link is held");
    };
    let center = robot.links[0].inertial.center.position;
    let found = frame(held).apply_point(Point3::from(center)).unwrap().get();
    let expected = place.apply_point(Point3::new(1.0, 1.0, 1.0)).unwrap().get();
    let pairs = [
        (found.x, expected.x),
        (found.y, expected.y),
        (found.z, expected.z),
    ];
    for (found, expected) in pairs {
        assert!(close(found, expected * MM), "{found} is not {expected}");
    }
}

#[test]
fn the_geometry_of_a_hidden_component_only_collides() {
    let mut ir = pair();
    ir.model.occurrences[0].visible = Some(false);
    let (robot, _) = robot(&ir);
    let shapes = robot.links.iter().flat_map(|link| &link.shapes);
    let shapes: Vec<_> = shapes.collect();
    assert!(shapes.iter().all(|shape| shape.contact.is_some()));
    assert_eq!(shapes.iter().filter(|shape| shape.shown).count(), 1);
}

#[test]
fn an_inertia_of_zero_is_that_of_a_ball() {
    let mut ir = pair();
    state(&mut ir, on("a"), |mass| {
        mass.mass = PositiveReal::new(2.0);
        mass.inertia = Some(cadmpeg_ir::physics::PrincipalInertia::new(
            [NonNegativeReal::ZERO; 3],
        ));
    });
    let (robot, _) = robot(&ir);
    let links = robot.links.iter();
    assert!(links
        .flat_map(|link| link.inertial.moments)
        .all(|moment| moment > 0.0));
}

#[test]
fn a_part_that_a_joint_names_first_is_held_by_it() {
    let mut ir = pair();
    ground(&mut ir, "", "a");
    let slot = JointMotion::PinSlot {
        axis: FrameAxis::Z,
        slide: FrameAxis::X,
    };
    let on_a = translation(5.0, 6.0, 7.0);
    let sides = [("b", Transform::identity()), ("a", on_a)];
    joint(&mut ir, "slot", sides, slot, Vec::new(), Vec::new());
    let (robot, codes) = robot(&ir);
    assert!(codes.is_empty(), "{codes:?}");
    assert!(robot.loops.is_empty());
    let held = hold(&robot.links[1]);
    assert_eq!(held.parent, Some(0));
    assert_eq!(held.joint.freedoms.len(), 2);
    let [framed, moved] = both_ways(held, 0.2);
    assert_same(framed, moved);
}

#[test]
fn moments_of_inertia_are_those_that_a_body_can_have() {
    for (stated, expected, reported) in [
        ([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], false),
        ([1.0, 1.0, 4.0], [2.0, 2.0, 4.0], true),
        ([5.0, 0.0, 0.0], [5.0, 2.5, 2.5], true),
        ([4.0, 1.0, 1.0], [4.0, 2.0, 2.0], true),
        ([4.0, 4.0, 0.0], [4.0, 4.0, 0.0], false),
        ([4.0, 0.0, 4.0], [4.0, 0.0, 4.0], false),
    ] {
        let mut ir = pair();
        state(&mut ir, on("a"), |mass| {
            mass.mass = PositiveReal::new(2.0);
            mass.inertia = Some(cadmpeg_ir::physics::PrincipalInertia::new(
                stated.map(|moment| NonNegativeReal::new(moment).unwrap()),
            ));
        });
        let (robot, codes) = robot(&ir);
        let raised = codes.iter().any(|code| code == "mechanism/inertia.raised");
        assert_eq!(raised, reported, "{stated:?}: {codes:?}");
        let [a, b, c] = robot.links[0].inertial.moments;
        let greatest = a.max(b).max(c);
        assert!(a + b + c > (2.0 + 1e-10) * greatest, "{stated:?}");
        for (found, expected) in [a, b, c].into_iter().zip(expected) {
            assert!((found - expected * MM * MM).abs() < 1e-8 * greatest);
        }
    }
}

#[test]
fn a_joint_that_is_not_read_leaves_its_part_to_another() {
    let mut ir = pair();
    ground(&mut ir, "", "a");
    let on_a = translation(5.0, 6.0, 7.0);
    // A frame that is no place: a tree would take this joint first.
    let sheared = Transform::affine([
        [1.0, 0.5, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();
    for (key, frame, motion) in [
        ("rigid", sheared, JointMotion::Rigid),
        (
            "turn",
            Transform::identity(),
            JointMotion::Revolute { axis: FrameAxis::Z },
        ),
    ] {
        let sides = [("a", on_a), ("b", frame)];
        joint(&mut ir, key, sides, motion, Vec::new(), Vec::new());
    }
    let (robot, codes) = robot(&ir);
    assert_eq!(codes, ["mechanism/joint.not-in-model"]);
    assert!(robot.loops.is_empty());
    assert_eq!(hold(&robot.links[1]).joint.freedoms.len(), 1);
}

#[test]
fn a_distance_between_two_frames_is_reported() {
    let mut ir = pair();
    let side = |key| {
        let path = [occurrence(key)].into_iter().collect();
        JointConnector::on_component(Some(path), Anchor::Current, Transform::identity())
    };
    let kind = JointKind::Distance {
        distance: None,
        limits: None,
    };
    let rope = Joint::new([side("a"), side("b")], kind);
    let rope = FeatureOperation::Joint(Box::new(rope));
    relate(&mut ir, "", "rope", rope);
    // USD states such a joint; a link model does not.
    assert!(codes(&complete(&mut ir.clone(), Some(1000.0))).is_empty());
    let (_, codes) = robot(&ir);
    assert_eq!(codes, ["mechanism/joint.not-in-model"]);
}

fn turn_about(axis: [f64; 3], angle: f64) -> Transform {
    about([0.0; 3], axis, angle)
}

#[test]
fn a_hinge_and_coupling_on_an_unequally_scaled_part_stay_in_the_model() {
    for child_first in [false, true] {
        let mut ir = assembly(&[
            ("", "base", "cube", Transform::identity()),
            (
                "",
                "arm",
                "spare",
                Transform::affine([
                    [2.0, 0.0, 0.0, 15.0],
                    [0.0, -1.0, 0.0, 20.0],
                    [0.0, 0.0, -1.0, 10.0],
                ])
                .unwrap(),
            ),
            ("", "sled", "spare", translation(50.0, 20.0, 0.0)),
        ]);
        ground(&mut ir, "", "base");
        let on_arm = Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, -1.0, 0.0, 5.0],
            [0.0, 0.0, -1.0, 0.0],
        ])
        .unwrap();
        let on_base = translation(20.0, 15.0, 10.0);
        let mut hinge_sides = [("base", on_base), ("arm", on_arm)];
        if child_first {
            hinge_sides.reverse();
        }
        joint(
            &mut ir,
            "hinge",
            hinge_sides,
            JointMotion::Revolute { axis: FrameAxis::Z },
            Vec::new(),
            Vec::new(),
        );
        joint(
            &mut ir,
            "slide",
            [
                ("sled", translation(5.0, 5.0, 10.0)),
                ("base", translation(55.0, 25.0, 10.0)),
            ],
            JointMotion::Slider { axis: FrameAxis::Z },
            Vec::new(),
            Vec::new(),
        );
        let rack = Coupling::RackPinion {
            ratio: FiniteReal::new(0.1).map(Dimension::Literal),
            pitch_radius: None,
        };
        couple(&mut ir, rack, ["hinge", "slide"]);

        let (robot, mut codes) = robot(&ir);
        codes.retain(|code| {
            !matches!(
                code.as_str(),
                "mechanism/mass.unmeasured" | "mechanism/mass.assumed"
            )
        });
        assert!(codes.is_empty(), "child_first={child_first}: {codes:?}");
        assert_eq!(robot.links.len(), 3);
        assert_eq!(robot.followers.len(), 1);
        for link in &robot.links[1..] {
            let held = hold(link);
            assert_eq!(held.parent, Some(0));
            assert_eq!(held.joint.freedoms.len(), 1);
            let [framed, moved] = both_ways(held, 0.25);
            assert_same(framed, moved);
        }
        let follower = robot.followers[0];
        let at = |at: At| robot.freedom(at).unwrap().at;
        let rest = at(follower.follower) - follower.rate * at(follower.leader);
        assert!(close(follower.offset, rest), "{follower:?}");
    }
}

#[test]
fn an_angled_hinge_on_a_stretched_part_turns_about_the_stretched_axis() {
    let inv = std::f64::consts::FRAC_1_SQRT_2;
    // Connector with z along (1, 1, 0)/sqrt(2) at local point (5, 3, 2).
    let local_connector = Transform::affine([
        [0.0, inv, inv, 5.0],
        [0.0, -inv, inv, 3.0],
        [1.0, 0.0, 0.0, 2.0],
    ])
    .unwrap();
    let stretch = scale_xyz(2.0, 1.0, 1.0);
    let stretched_origin = [10.0, 3.0, 2.0];
    let stretched_axis = [2.0 / 5.0_f64.sqrt(), 1.0 / 5.0_f64.sqrt(), 0.0];
    let start_angle = 0.6;
    let turned = about(stretched_origin, stretched_axis, start_angle);

    for (motion, extra_slide) in [
        (JointMotion::Revolute { axis: FrameAxis::Z }, 0.0),
        (JointMotion::Cylindrical { axis: FrameAxis::Z }, 4.0),
    ] {
        let slide_shift = translation(
            stretched_axis[0] * extra_slide,
            stretched_axis[1] * extra_slide,
            stretched_axis[2] * extra_slide,
        );
        let place_b = chain(&[slide_shift, turned, stretch]);
        let mut ir = assembly(&[("", "a", "cube", stretch), ("", "b", "spare", place_b)]);
        ground(&mut ir, "", "a");
        joint(
            &mut ir,
            "angled",
            [("a", local_connector), ("b", local_connector)],
            motion.clone(),
            Vec::new(),
            Vec::new(),
        );
        let (robot, mut codes) = robot(&ir);
        codes.retain(|code| {
            !matches!(
                code.as_str(),
                "mechanism/mass.unmeasured"
                    | "mechanism/mass.assumed"
                    | "mechanism/placement.not-rigid"
            )
        });
        assert!(codes.is_empty(), "{motion:?}: {codes:?}");
        let held = hold(&robot.links[1]);
        let turn_freedom = held
            .joint
            .freedoms
            .iter()
            .find(|f| f.motion == Motion::Turn)
            .unwrap();
        assert!(
            (turn_freedom.at - start_angle).abs() < 1e-9,
            "{turn_freedom:?}"
        );
        let world_b = frame(&hold(&robot.links[0]).place)
            .compose(frame(&held.place))
            .unwrap();
        let along = world_b
            .apply_vector(cadmpeg_ir::math::Vector3::from(turn_freedom.along))
            .unwrap()
            .get();
        let expected_axis = cadmpeg_ir::math::Vector3::from(stretched_axis);
        assert!((along - expected_axis).norm() < 1e-9, "{along:?}");
        // Starts at the document pose and moves consistently along the stretched axis.
        let [framed0, moved0] = both_ways(held, 0.0);
        assert_same(framed0, moved0);
        let [framed1, moved1] = both_ways(held, 0.35);
        assert_same(framed1, moved1);
        // Check pure Revolute motion equals turning about stretched_axis through stretched_origin.
        if matches!(motion, JointMotion::Revolute { .. }) {
            let expected_turn = about(stretched_origin.map(|v| v * MM), stretched_axis, 0.35)
                .compose(moved0)
                .unwrap();
            assert_same(moved1, expected_turn);
        }
    }
}

#[test]
fn limits_on_a_stretched_part_keep_their_place_and_coupling_offset() {
    let stretch = scale_xyz(2.0, 1.0, 1.0);
    // Revolute about Z with connector rotated 30 deg in the stretched part, and
    // the part itself turned 0.4 rad from zero; limits [0.0, 1.2].
    let local_rot = turn_about([0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_6);
    let start_angle = 0.4;
    let place_b = chain(&[
        translation(10.0, 0.0, 0.0),
        turn_about([0.0, 0.0, 1.0], start_angle),
        stretch,
    ]);
    // Slider along X on a stretched part: local connector at (5, 0, 0) becomes
    // (10, 0, 0) under scale (2, 1, 1), plus translation (10, 0, 0) -> 20 mm.
    let place_c = chain(&[translation(10.0, 0.0, 0.0), stretch]);
    let mut ir = assembly(&[
        ("", "a", "cube", Transform::identity()),
        ("", "b", "spare", place_b),
        ("", "c", "spare", place_c),
    ]);
    ground(&mut ir, "", "a");
    let millimetres = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
    let slide_limits = AxisLimits::Translation {
        axis: FrameAxis::X,
        limits: Some(Bounds {
            min: millimetres(0.0),
            max: millimetres(50.0),
            ..Bounds::new()
        }),
        rest: None,
    };
    joint(
        &mut ir,
        "hinge",
        [
            ("a", chain(&[translation(10.0, 0.0, 0.0), local_rot])),
            ("b", local_rot),
        ],
        JointMotion::Revolute { axis: FrameAxis::Z },
        vec![angles(FrameAxis::Z, [0.0, 1.2])],
        Vec::new(),
    );
    joint(
        &mut ir,
        "slide",
        [
            ("a", Transform::identity()),
            ("c", translation(5.0, 0.0, 0.0)),
        ],
        JointMotion::Slider { axis: FrameAxis::X },
        vec![slide_limits],
        Vec::new(),
    );
    let rack = Coupling::RackPinion {
        ratio: FiniteReal::new(0.1).map(Dimension::Literal),
        pitch_radius: None,
    };
    couple(&mut ir, rack, ["hinge", "slide"]);

    let (robot, mut codes) = robot(&ir);
    codes.retain(|code| {
        !matches!(
            code.as_str(),
            "mechanism/mass.unmeasured" | "mechanism/mass.assumed"
        )
    });
    assert!(codes.is_empty(), "{codes:?}");
    let hinge_hold = hold(&robot.links[1]);
    let hinge_freedom = &hinge_hold.joint.freedoms[0];
    assert!(close(hinge_freedom.at, start_angle), "{hinge_freedom:?}");
    assert_eq!(hinge_freedom.limits, [Some(0.0), Some(1.2)]);
    // Moving back by -start_angle reaches zero (aligned with part a).
    let [at_zero, _] = both_ways(hinge_hold, -start_angle);
    assert_same(at_zero, translation(10.0 * MM, 0.0, 0.0));

    let slide_hold = hold(&robot.links[2]);
    let slide_freedom = &slide_hold.joint.freedoms[0];
    assert!(close(slide_freedom.at, 20.0 * MM), "{slide_freedom:?}");
    assert_eq!(slide_freedom.limits, [Some(0.0), Some(50.0 * MM)]);

    let [follower] = robot.followers.as_slice() else {
        panic!("{:?}", robot.followers);
    };
    let at = |at: At| robot.freedom(at).unwrap().at;
    let expected_offset = at(follower.follower) - follower.rate * at(follower.leader);
    assert!(close(follower.offset, expected_offset), "{follower:?}");
}

#[test]
fn a_multi_axis_joint_whose_stretched_axes_shear_stays_unwritten() {
    let stretch = scale_xyz(2.0, 1.0, 1.0);
    let rot_z = turn_about([0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_4);
    let rot_y = turn_about([0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_4);

    let pin_slot = JointMotion::PinSlot {
        axis: FrameAxis::Z,
        slide: FrameAxis::X,
    };
    let planar = JointMotion::Planar { axis: FrameAxis::Z };
    for (motion, connector, accepted) in [
        (planar.clone(), Transform::identity(), true),
        (planar, rot_z, false),
        (pin_slot.clone(), Transform::identity(), true),
        (pin_slot.clone(), rot_z, true),
        (pin_slot, rot_y, false),
        (JointMotion::Ball, Transform::identity(), true),
        (JointMotion::Ball, rot_z, false),
        (JointMotion::Rigid, Transform::identity(), true),
        (JointMotion::Rigid, rot_z, false),
    ] {
        let mut ir = assembly(&[
            ("", "a", "cube", Transform::identity()),
            (
                "",
                "b",
                "spare",
                chain(&[translation(30.0, 0.0, 0.0), stretch]),
            ),
        ]);
        ground(&mut ir, "", "a");
        joint(
            &mut ir,
            "held",
            [("a", translation(30.0, 0.0, 0.0)), ("b", connector)],
            motion.clone(),
            Vec::new(),
            Vec::new(),
        );
        let (robot, codes) = robot(&ir);
        let dropped = codes
            .iter()
            .any(|code| code == "mechanism/joint.not-in-model");
        assert_eq!(dropped, !accepted, "{motion:?}: {codes:?}");
        assert_eq!(
            matches!(robot.links[1].held, Held::By(_)),
            accepted,
            "{motion:?}"
        );
    }
}
