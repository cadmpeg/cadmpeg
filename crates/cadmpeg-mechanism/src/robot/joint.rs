// SPDX-License-Identifier: Apache-2.0
//! A joint of the design as freedoms that follow each other from the link that
//! holds to the link that is held.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ops::joint::{bounds_reversed, turn_within};
use cadmpeg_ir::design::ops::shared as design;
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, DriveAxis, DriveMode, JointDrive, JointKind, JointMotion,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::queries::joint_trees::applied_motion;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, NonNegativeReal};
use cadmpeg_ir::transform::Transform;

use super::{rigid, Builder, Pose, METRE, ROTATION_TOLERANCE};

/// A joint between two links.
#[derive(Debug, Clone)]
pub struct Joint {
    /// A name of ASCII letters, digits, and underscores that no other joint
    /// has.
    pub name: String,
    /// The place of the joint in the link that holds it, and in the link that
    /// it holds. The two places are one where each freedom is at zero.
    pub frames: [Pose; 2],
    /// The freedoms, that of the holding link first. None is a rigid joint.
    pub freedoms: Vec<Freedom>,
}

/// How a freedom moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// About its axis.
    Turn,
    /// Along its axis.
    Slide,
    /// About each axis.
    Ball,
}

/// One freedom of a joint, in radians or metres.
#[derive(Debug, Clone)]
pub struct Freedom {
    /// A name of ASCII letters, digits, and underscores that no other freedom
    /// has. That of the one freedom of a joint is the name of the joint.
    pub name: String,
    /// How it moves.
    pub motion: Motion,
    /// The axis in the frame of the joint, where the freedoms before it are at
    /// zero. That of a ball is not used.
    pub axis: [f64; 3],
    /// The least and the greatest coordinate.
    pub limits: [Option<f64>; 2],
    /// The coordinate where the document places the links; zero for a ball.
    pub at: f64,
    /// A point of the axis in the held link where the document places it.
    pub point: [f64; 3],
    /// The axis in the held link where the document places it.
    pub along: [f64; 3],
    /// What drives the coordinate.
    pub drives: Vec<Drive>,
}

/// The least range of a freedom. Simulators take a range without a length for
/// no range.
const LEAST_RANGE: f64 = 1e-6;

impl Freedom {
    /// The least and the greatest coordinate, with `unreached` where a side has
    /// no limit. `None` for a freedom without a limit.
    #[must_use]
    pub fn range(&self, unreached: f64) -> Option<[f64; 2]> {
        let [least, most] = self.limits;
        let low = least.unwrap_or(-unreached);
        let high = most.unwrap_or(unreached).max(low + LEAST_RANGE);
        (self.limits != [None; 2]).then_some([low, high])
    }
}

/// A motor or a spring. Its force is `stiffness · (position − coordinate) +
/// damping · (velocity − speed)`, up to `limit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    /// The coordinate that it holds.
    pub position: f64,
    /// The speed that it holds.
    pub velocity: f64,
    /// Newtons per metre, or newton metres per radian.
    pub stiffness: f64,
    /// Newton seconds per metre, or newton metre seconds per radian.
    pub damping: f64,
    /// The greatest force or torque.
    pub limit: Option<f64>,
}

impl Joint {
    /// A joint that holds a link at `place`.
    pub(super) fn fixed(name: String, place: Pose) -> Self {
        Self {
            name,
            frames: [place, Pose::default()],
            freedoms: Vec::new(),
        }
    }
}

/// The freedoms that `motion` leaves, translations first. `None` for a motion
/// whose meaning is not established.
fn left(motion: &JointMotion, limits: &[AxisLimits]) -> Option<Vec<DriveAxis>> {
    let generic = matches!(motion, JointMotion::Native(name)
        if matches!(name.as_str(), "usd:PhysicsJoint" | "PhysicsJoint"));
    let mut left = Vec::new();
    for freedom in DriveAxis::ALL {
        let free = match motion.leaves(freedom) {
            Some(free) => free,
            // The limits of this joint state the freedoms that it locks.
            None if generic => {
                let mut limits = limits.iter().filter(|limit| limit.freedom() == freedom);
                !limits.any(|limit| bounds(limit) == [Some(0.0); 2])
            }
            None => return None,
        };
        left.extend(free.then_some(freedom));
    }
    Some(left)
}

/// The bounds of a limit that hold a value, in radians or metres.
fn bounds(limit: &AxisLimits) -> [Option<f64>; 2] {
    if reversed(limit) {
        [None; 2]
    } else {
        stated_bounds(limit)
    }
}

/// Whether the lower bound of `limit` lies above its upper bound.
fn reversed(limit: &AxisLimits) -> bool {
    matches!(stated_bounds(limit), [Some(min), Some(max)] if bounds_reversed(&min, &max))
}

/// The bounds as `limit` states them, in radians or metres.
fn stated_bounds(limit: &AxisLimits) -> [Option<f64>; 2] {
    fn literals<Q>(bounds: Option<&Bounds<Q>>, value: impl Fn(&Q) -> f64) -> [Option<f64>; 2] {
        bounds.map_or([None; 2], |bounds| {
            [&bounds.min, &bounds.max].map(|bound| match bound {
                Some(Dimension::Literal(bound)) => Some(value(bound)),
                _ => None,
            })
        })
    }
    match limit {
        AxisLimits::Rotation { limits, .. } => {
            literals(limits.as_ref(), |angle: &Angle| angle.get())
        }
        AxisLimits::Translation { limits, .. } => {
            literals(limits.as_ref(), |length: &Length| length.get() * METRE)
        }
    }
}

/// Whether `limit` has a bound that a parameter holds.
fn partly_read(limit: &AxisLimits) -> bool {
    fn driven<Q>(bounds: Option<&Bounds<Q>>) -> bool {
        let bounds = bounds
            .into_iter()
            .flat_map(|bounds| [&bounds.min, &bounds.max]);
        bounds
            .flatten()
            .any(|bound| !matches!(bound, Dimension::Literal(_)))
    }
    match limit {
        AxisLimits::Rotation { limits, .. } => driven(limits.as_ref()),
        AxisLimits::Translation { limits, .. } => driven(limits.as_ref()),
    }
}

const fn axis(freedom: DriveAxis) -> [f64; 3] {
    let (DriveAxis::Rotation { axis } | DriveAxis::Translation { axis }) = freedom;
    match axis {
        FrameAxis::X => [1.0, 0.0, 0.0],
        FrameAxis::Y => [0.0, 1.0, 0.0],
        FrameAxis::Z => [0.0, 0.0, 1.0],
    }
}

/// The motion of `freedom` by `coordinate`, in radians or millimetres.
fn moved(freedom: DriveAxis, coordinate: f64) -> Option<Transform> {
    let [x, y, z] = axis(freedom);
    if !freedom.is_rotation() {
        return Transform::affine([
            [1.0, 0.0, 0.0, x * coordinate],
            [0.0, 1.0, 0.0, y * coordinate],
            [0.0, 0.0, 1.0, z * coordinate],
        ]);
    }
    let (sin, cos) = coordinate.portable_sin_cos();
    let rest = 1.0 - cos;
    Transform::affine([
        [cos + rest * x, -sin * z, sin * y, 0.0],
        [sin * z, cos + rest * y, -sin * x, 0.0],
        [-sin * y, sin * x, cos + rest * z, 0.0],
    ])
}

/// The turns about x, y, and z, one after the other, that make the rotation of
/// `turned`. Two triples do; this is the one nearer to `bounds`.
fn turns(turned: Transform, bounds: [[Option<f64>; 2]; 3]) -> [f64; 3] {
    let rows = turned.affine_rows();
    let sine = rows[0][2].clamp(-1.0, 1.0);
    let y = FRAC_PI_2 - sine.portable_acos();
    let both = if 1.0 - sine.abs() < ROTATION_TOLERANCE * ROTATION_TOLERANCE {
        // The turns about x and z are about one line.
        let whole = rows[2][1].portable_atan2(rows[1][1]);
        [[whole, y, 0.0], [0.0, y, sine.signum() * whole]]
    } else {
        let x = (-rows[1][2]).portable_atan2(rows[2][2]);
        let z = (-rows[0][1]).portable_atan2(rows[0][0]);
        [[x, y, z], [x + PI, PI - y, z + PI]]
    };
    let fitted = both.map(|angles| {
        let mut outside = 0.0;
        let mut fitted = [0.0; 3];
        for ((fitted, angle), [low, high]) in fitted.iter_mut().zip(angles).zip(bounds) {
            let half = angle - TAU * (angle / TAU).round();
            *fitted = turn_within(half, [low, high], TAU);
            let below = low.map_or(0.0, |low| low - *fitted);
            let above = high.map_or(0.0, |high| *fitted - high);
            outside += below.max(above).max(0.0);
        }
        (outside, fitted)
    });
    let [first, second] = fitted;
    if second.0 + ROTATION_TOLERANCE < first.0 {
        second.1
    } else {
        first.1
    }
}

/// A joint of the design with its frames in the document.
pub(super) struct Placed<'ir> {
    joint: &'ir design::Joint,
    limits: &'ir [AxisLimits],
    drives: &'ir [JointDrive],
    /// The freedoms that its motion leaves, translations first.
    free: Vec<DriveAxis>,
    /// The frame of each side.
    frames: [Transform; 2],
    /// The place of the link of each side.
    places: [Transform; 2],
}

impl<'ir> Builder<'ir> {
    /// The motion of `feature` in the document. `None` where its frames are not
    /// placed or its motion is not read.
    pub(super) fn placed(&self, feature: &'ir Feature) -> Option<Placed<'ir>> {
        let (joint, motion) = applied_motion(&self.sides, feature)?;
        let JointKind::Motion {
            axes: None,
            limits,
            drives,
            ..
        } = &joint.kind
        else {
            return None;
        };
        let free = left(motion, limits)?;
        let meeting = self.sides.meeting(joint)?;
        let sides = self.sides.of(feature, joint)?;
        let steps = [meeting.first, meeting.second];
        let mut frames = [Transform::identity(); 2];
        let mut places = [self.world; 2];
        for side in 0..2 {
            let placement = self.sides.placement(sides[side].component)?;
            let frame = rigid(placement.compose(sides[side].frame).ok()?)?;
            frames[side] = frame.compose(steps[side]).ok()?;
            if let Some(component) = sides[side].component {
                places[side] = self.place(Some(*self.of.get(component)?));
            }
        }
        Some(Placed {
            joint,
            limits,
            drives,
            free,
            frames,
            places,
        })
    }

    /// The joint of `feature`, which holds the component of its connector at
    /// `child_side`, and the freedom of the design that each of its own is.
    /// `None` where [`Self::placed`] is.
    pub(super) fn joint(
        &mut self,
        feature: &'ir Feature,
        child_side: usize,
    ) -> Option<(Joint, Vec<DriveAxis>)> {
        let Placed {
            joint,
            limits,
            drives,
            mut free,
            frames,
            places,
        } = self.placed(feature)?;
        let [first, mut second] = frames;
        let mut apart = first.try_inverse_affine().ok()?.compose(second).ok()?;

        let turning = free.iter().filter(|freedom| freedom.is_rotation()).count();
        let bounded = |freedom: DriveAxis| {
            let mut stated = limits.iter().filter(|limit| limit.freedom() == freedom);
            stated.any(|limit| bounds(limit) != [None; 2])
                || drives.iter().any(|drive| drive.axis == freedom)
        };
        let ball = turning == 3 && !free.iter().any(|it| it.is_rotation() && bounded(*it));
        if ball {
            free.truncate(free.len() - 2);
            // A ball has no axes, so that its zero is where the document has it.
            let turned = apart.with_translation(Transform::identity().translation());
            second = second.compose(turned.try_inverse_affine().ok()?).ok()?;
            apart = first.try_inverse_affine().ok()?.compose(second).ok()?;
        }
        let within = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z].map(|axis| {
            let freedom = DriveAxis::Rotation { axis };
            let mut stated = limits.iter().filter(|limit| limit.freedom() == freedom);
            if free.contains(&freedom) {
                stated.next().map_or([None; 2], bounds)
            } else {
                [Some(0.0); 2]
            }
        });
        let rotations = turns(apart, within);
        let coordinates: Vec<f64> = free
            .iter()
            .map(|freedom| {
                if ball && freedom.is_rotation() {
                    return 0.0;
                }
                let stated = self.sides.coordinate(feature, joint, *freedom);
                stated.unwrap_or_else(|| match freedom {
                    DriveAxis::Rotation { axis: FrameAxis::X } => rotations[0],
                    DriveAxis::Rotation { axis: FrameAxis::Y } => rotations[1],
                    DriveAxis::Rotation { axis: FrameAxis::Z } => rotations[2],
                    DriveAxis::Translation { .. } => freedom.coordinate(&apart),
                })
            })
            .collect();

        // The links start where the document places them, also where that is
        // not quite where the joint holds them.
        let steps = free.iter().zip(&coordinates);
        let steps: Vec<Transform> = steps
            .map(|(freedom, coordinate)| moved(*freedom, *coordinate))
            .collect::<Option<_>>()?;
        let mut back = Transform::identity();
        for step in steps.iter().rev() {
            back = back.compose(step.try_inverse_affine().ok()?).ok()?;
        }
        let zero = second.compose(back).ok()?;
        let mut inside = [zero, second];
        for (frame, place) in inside.iter_mut().zip(places) {
            *frame = place.try_inverse_affine().ok()?.compose(*frame).ok()?;
        }

        let name = self.joint_names.unique(feature.name.as_deref(), "joint");
        let held = places[child_side].try_inverse_affine().ok()?;
        let mut freedoms = Vec::new();
        let mut before = zero;
        for ((freedom, step), coordinate) in free.iter().zip(&steps).zip(coordinates) {
            let after = before.compose(*step).ok()?;
            // The axis of a freedom is fixed on both sides of it.
            let placed = held.compose(before).ok()?;
            before = after;
            let turning = freedom.is_rotation();
            let unit = if turning { 1.0 } else { METRE };
            let mut stated = limits.iter().filter(|limit| limit.freedom() == *freedom);
            let mut freedom = Freedom {
                name: if free.len() == 1 {
                    name.clone()
                } else {
                    let kind = if turning { "turn" } else { "slide" };
                    let name = format!("{name}_{kind}");
                    self.joint_names.unique(Some(&name), kind)
                },
                motion: match (turning, ball) {
                    (true, true) => Motion::Ball,
                    (true, false) => Motion::Turn,
                    (false, _) => Motion::Slide,
                },
                axis: axis(*freedom),
                limits: stated.next().map_or([None; 2], bounds),
                at: coordinate * unit,
                point: position(&placed),
                along: direction(&placed, axis(*freedom))?,
                drives: drives
                    .iter()
                    .filter(|drive| drive.axis == *freedom)
                    .filter_map(|drive| Drive::of(drive, unit))
                    .collect(),
            };
            if child_side == 0 {
                freedom.axis = freedom.axis.map(|value| 0.0 - value);
                freedom.along = freedom.along.map(|value| 0.0 - value);
            }
            freedoms.push(freedom);
        }
        if child_side == 0 {
            inside.reverse();
            freedoms.reverse();
            free.reverse();
        }
        let read = limits.iter().all(|limit| {
            // A limit of zero locks what the motion does not leave.
            let locks = [[None; 2], [Some(0.0); 2]].contains(&bounds(limit));
            locks || free.contains(&limit.freedom())
        });
        if !read
            || limits
                .iter()
                .any(|limit| partly_read(limit) || reversed(limit))
        {
            self.open.push(feature.id.as_str());
        }
        let accelerates = drives
            .iter()
            .any(|drive| drive.mode == DriveMode::Acceleration || !free.contains(&drive.axis));
        if accelerates {
            self.undriven.push(feature.id.as_str());
        }
        Some((
            Joint {
                name,
                frames: inside.map(Pose::of),
                freedoms,
            },
            free,
        ))
    }
}

fn position(frame: &Transform) -> [f64; 3] {
    frame.affine_rows().map(|row| row[3] * METRE)
}

fn direction(frame: &Transform, [x, y, z]: [f64; 3]) -> Option<[f64; 3]> {
    let direction = frame.apply_vector(Vector3::new(x, y, z))?.get();
    Some([direction.x, direction.y, direction.z])
}

impl Drive {
    /// `unit` is that of the coordinate: metres per millimetre, or one. `None`
    /// for a drive without a force, and for one that states an acceleration,
    /// which needs the inertia that it moves.
    fn of(drive: &JointDrive, unit: f64) -> Option<Self> {
        if drive.mode == DriveMode::Acceleration {
            return None;
        }
        let coordinate = |stated: Option<FiniteReal>| stated.map_or(0.0, FiniteReal::get) * unit;
        // A force has one length, a torque two; the response of a slide is per
        // length, and that of a turn per radian.
        let response = METRE * METRE / (unit * unit);
        let response =
            |stated: Option<NonNegativeReal>| stated.map_or(0.0, NonNegativeReal::get) * response;
        let drive = Self {
            position: coordinate(drive.target_position),
            velocity: coordinate(drive.target_velocity),
            stiffness: response(drive.stiffness),
            damping: response(drive.damping),
            limit: drive
                .max_force
                .map(|force| force.get() * METRE * METRE / unit),
        };
        let acts = (drive.stiffness > 0.0 || drive.damping > 0.0) && drive.limit != Some(0.0);
        acts.then_some(drive)
    }
}
