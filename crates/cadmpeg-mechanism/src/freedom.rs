// SPDX-License-Identifier: Apache-2.0
//! The motion that a set of geometric relations leaves between two parts.
//!
//! Each relation is a set of equations on the place of the second part from
//! the first. The motions that keep all equations to the first order are a
//! linear space, whose shape names the joint. A first-order motion can end
//! after an instant, as that of a point at a distance from another one along a
//! straight line, so a joint counts only where finite steps of it keep the
//! equations, too.

use std::f64::consts::FRAC_PI_3;

use cadmpeg_ir::design::construction::{FrameAxis, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, JointMotion};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, FinitePoint3, UnitVector3};
use cadmpeg_ir::transform::Transform;

/// The largest part of a direction that counts as the rounding of a placement
/// that a source states with six digits.
const ROUNDING: f64 = 1e-3;

/// The largest error, as a part of the extent, that the rounding of a placement
/// makes in a relation after a step of a motion that keeps it. A larger one is
/// that of a motion that the relation stops, such as the turn of two pins that
/// are close together.
const DRIFT: f64 = 3e-4;

/// The least extent of the geometry of two parts, in millimetres, so that the
/// rounding of coincident points is no lever.
const LEAST_EXTENT: f64 = 10.0;

/// What the relations of two parts keep, in the coordinates of the document.
/// The parts are 0 and 1.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Equation {
    /// A point of the part `on` stays in a plane of the other one.
    InPlane {
        point: Point3,
        on: usize,
        normal: UnitVector3,
    },
    /// A direction of each part, at a constant angle.
    Angle([UnitVector3; 2]),
    /// A point of the part `on` stays at its distance from a point of the
    /// other one, or from the line through it along `along`.
    Distance {
        from: Point3,
        point: Point3,
        on: usize,
        along: Option<UnitVector3>,
    },
}

/// The motion between two parts.
#[derive(Debug, Clone)]
pub(crate) enum Freedom {
    Rigid,
    Joint(Freed),
    /// No joint states the motion.
    Unnamed,
}

/// The joint between two parts. Its frames coincide where the document places
/// the parts.
#[derive(Debug, Clone)]
pub(crate) struct Freed {
    pub(crate) motion: JointMotion,
    pub(crate) limits: Vec<AxisLimits>,
    /// The frame in the coordinates of the document.
    pub(crate) frame: FrameValue,
    /// The part in whose frame the motion is stated, where it is not the same
    /// motion from the other one.
    pub(crate) first: Option<usize>,
}

/// A velocity and a rate of turn, the latter times the extent.
#[derive(Debug, Clone, Copy)]
struct Twist {
    along: Vector3,
    about: Vector3,
}

impl Equation {
    /// The same equation with the parts exchanged.
    pub(crate) fn exchanged(self) -> Self {
        match self {
            Self::InPlane { point, on, normal } => Self::InPlane {
                point,
                on: 1 - on,
                normal,
            },
            Self::Angle([first, second]) => Self::Angle([second, first]),
            Self::Distance {
                from,
                point,
                on,
                along,
            } => Self::Distance {
                from,
                point,
                on: 1 - on,
                along,
            },
        }
    }

    fn points(&self) -> [Option<Point3>; 2] {
        match self {
            Self::InPlane { point, .. } => [Some(*point), None],
            Self::Angle(_) => [None, None],
            Self::Distance { from, point, .. } => [Some(*from), Some(*point)],
        }
    }

    /// The twist about `center` that the equation excludes.
    fn row(&self, center: Point3, extent: f64) -> Option<Twist> {
        let at = |point: Point3, normal: UnitVector3| Twist {
            along: *normal.as_raw(),
            about: point
                .vector_from(center)
                .cross(*normal.as_raw())
                .scale(1.0 / extent),
        };
        Some(match self {
            Self::InPlane { point, normal, .. } => at(*point, *normal),
            Self::Angle([first, second]) => Twist {
                along: Vector3::new(0.0, 0.0, 0.0),
                about: *UnitVector3::normalized(first.as_raw().cross(*second.as_raw()))?.as_raw(),
            },
            Self::Distance {
                from, point, along, ..
            } => at(
                *point,
                UnitVector3::normalized(apart(*from, *point, *along))?,
            ),
        })
    }

    /// Whether the equation holds after `step` moves the part `moved`, and
    /// `back`, its inverse, thus the other one.
    fn holds(&self, moved: usize, step: &Transform, back: &Transform, extent: f64) -> Option<bool> {
        let by = |on: usize| if on == moved { step } else { back };
        let error = match self {
            Self::InPlane { point, on, normal } => {
                let place = by(*on).apply_point(*point)?;
                place.vector_from(*point).dot(*normal.as_raw()) / extent
            }
            Self::Angle([first, second]) => {
                let turned = by(1).apply_vector(*second.as_raw())?;
                turned.dot(*first.as_raw()) - second.as_raw().dot(*first.as_raw())
            }
            Self::Distance {
                from,
                point,
                on,
                along,
            } => {
                let place = *by(*on).apply_point(*point)?;
                let [after, before] = [place, *point].map(|at| apart(*from, at, *along).norm());
                (after - before) / extent
            }
        };
        Some(error.abs() < DRIFT)
    }
}

/// The way from `from`, or from the line through it along `along`, to `point`.
fn apart(from: Point3, point: Point3, along: Option<UnitVector3>) -> Vector3 {
    let way = point.vector_from(from);
    along.map_or(way, |along| along.perpendicular_part(way))
}

impl Twist {
    fn dot(self, other: Self) -> f64 {
        self.along.dot(other.along) + self.about.dot(other.about)
    }

    fn scaled(self, factor: f64) -> Self {
        Self {
            along: self.along.scale(factor),
            about: self.about.scale(factor),
        }
    }

    /// The twist without `factor` times `other`.
    fn less(self, other: Self, factor: f64) -> Self {
        Self {
            along: self.along - other.along.scale(factor),
            about: self.about - other.about.scale(factor),
        }
    }
}

/// Moves the independent twists of `from` to a basis in which `product` is 1
/// for each and 0 between two, the largest one first. What stays in `from` is
/// zero in `product`.
fn basis(from: &mut Vec<Twist>, product: impl Fn(Twist, Twist) -> f64) -> Vec<Twist> {
    let mut basis = Vec::new();
    loop {
        let size = |twist: &Twist| product(*twist, *twist).sqrt();
        let largest = (0..from.len()).max_by(|a, b| size(&from[*a]).total_cmp(&size(&from[*b])));
        let Some(largest) = largest.filter(|index| size(&from[*index]) > ROUNDING) else {
            return basis;
        };
        let next = from.swap_remove(largest);
        let next = next.scaled(1.0 / size(&next));
        for twist in from.iter_mut() {
            *twist = twist.less(next, product(*twist, next));
        }
        basis.push(next);
    }
}

/// The motion that `equations` leave.
pub(crate) fn left(equations: &[Equation]) -> Freedom {
    let points: Vec<Point3> = equations
        .iter()
        .flat_map(Equation::points)
        .flatten()
        .collect();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mut count = 0.0;
    let mut center = origin;
    for point in &points {
        count += 1.0;
        center = center.translated(point.vector_from(center), 1.0 / count);
    }
    let extent = points
        .iter()
        .map(|point| point.distance(center))
        .fold(LEAST_EXTENT, f64::max);
    let mut rows: Vec<Twist> = equations
        .iter()
        .filter_map(|equation| equation.row(center, extent))
        .collect();
    let held = basis(&mut rows, Twist::dot);
    let zero = Vector3::new(0.0, 0.0, 0.0);
    let mut free: Vec<Twist> = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .map(Vector3::from)
        .flat_map(|axis| [(axis, zero), (zero, axis)].map(|(along, about)| Twist { along, about }))
        .map(|unit| {
            held.iter()
                .fold(unit, |free, row| free.less(*row, unit.dot(*row)))
        })
        .collect();
    let mut free = basis(&mut free, Twist::dot);
    let turns = basis(&mut free, |a, b| a.about.dot(b.about));
    let slides = basis(&mut free, |a, b| a.along.dot(b.along));
    let turns: Vec<Twist> = turns
        .into_iter()
        .map(|turn| {
            slides.iter().fold(turn, |turn, slide| {
                turn.less(*slide, turn.along.dot(slide.along))
            })
        })
        .collect();
    let space = Space {
        equations,
        center,
        extent,
    };
    space.joint(&turns, &slides).unwrap_or(Freedom::Unnamed)
}

struct Space<'a> {
    equations: &'a [Equation],
    center: Point3,
    extent: f64,
}

impl Space<'_> {
    fn joint(&self, turns: &[Twist], slides: &[Twist]) -> Option<Freedom> {
        let slide = |index: usize| UnitVector3::normalized(slides[index].along);
        match (turns, slides) {
            ([], []) => Some(Freedom::Rigid),
            ([], [_]) => {
                let along = slide(0)?;
                let [across, _] = along.derived_basis();
                let motion = JointMotion::Slider { axis: FrameAxis::Z };
                self.kept(motion, self.center, [along, across], true)
            }
            ([], [_, _]) => {
                let [first, second] = [slide(0)?, slide(1)?];
                let normal = UnitVector3::normalized(first.as_raw().cross(*second.as_raw()))?;
                let motion = JointMotion::Planar { axis: FrameAxis::Z };
                self.kept(motion, self.center, [normal, first], true)
            }
            ([turn], _) => self.about_one_axis(*turn, slides),
            ([_, _, _], []) => {
                // Each turn is about an axis through the center of the ball.
                let center = turns
                    .iter()
                    .map(|turn| turn.about.cross(turn.along))
                    .fold(Vector3::new(0.0, 0.0, 0.0), |sum, way| sum + way)
                    .scale(self.extent / 2.0);
                let axis = UnitVector3::new(Vector3::new(0.0, 0.0, 1.0))?;
                let across = UnitVector3::new(Vector3::new(1.0, 0.0, 0.0))?;
                self.kept(
                    JointMotion::Ball,
                    self.center + center,
                    [axis, across],
                    false,
                )
            }
            _ => None,
        }
    }

    fn about_one_axis(&self, turn: Twist, slides: &[Twist]) -> Option<Freedom> {
        let axis = UnitVector3::normalized(turn.about)?;
        // A turn that advances along its axis is a screw.
        if turn.along.dot(*axis.as_raw()).abs() > ROUNDING {
            return None;
        }
        let on_axis = self.center + axis.as_raw().cross(turn.along).scale(self.extent);
        let [across, _] = axis.derived_basis();
        match slides {
            [] => {
                let motion = JointMotion::Revolute { axis: FrameAxis::Z };
                self.kept(motion, on_axis, [axis, across], false)
            }
            [slide] => {
                let along = UnitVector3::normalized(slide.along)?;
                let sideways = along.as_raw().cross(*axis.as_raw());
                if sideways.norm() < ROUNDING {
                    let motion = JointMotion::Cylindrical { axis: FrameAxis::Z };
                    return self.kept(motion, on_axis, [axis, across], false);
                }
                if along.as_raw().dot(*axis.as_raw()).abs() > ROUNDING {
                    return None;
                }
                // To the first order, a slide and a turn about any axis that is
                // beside the pin across the slot are the same motion. The pin
                // is at a point of the relation that most holds the parts
                // across the slot, which no turn about another axis keeps.
                let across = |equation: &Equation| {
                    let row = equation.row(self.center, self.extent);
                    row.map_or(0.0, |row| row.along.dot(sideways).abs())
                };
                let holds = self
                    .equations
                    .iter()
                    .max_by(|first, second| across(first).total_cmp(&across(second)))?;
                holds.points().into_iter().flatten().find_map(|point| {
                    let shift = point.vector_from(on_axis).dot(sideways);
                    let motion = JointMotion::PinSlot {
                        axis: FrameAxis::Z,
                        slide: FrameAxis::X,
                    };
                    let pin = on_axis.translated(sideways, shift);
                    self.kept(motion, pin, [axis, along], false)
                })
            }
            [first, second] => {
                let normal = UnitVector3::normalized(first.along.cross(second.along))?;
                if normal.as_raw().cross(*axis.as_raw()).norm() > ROUNDING {
                    return None;
                }
                let motion = JointMotion::Planar { axis: FrameAxis::Z };
                self.kept(motion, self.center, [axis, across], false)
            }
            _ => None,
        }
    }

    /// The joint with `motion` in the frame at `origin` with the z axis of
    /// `axes` and the x axis nearest to the other one, where finite steps of it keep the equations. Limits
    /// hold the turn of a planar joint that is `parallel` to itself.
    fn kept(
        &self,
        motion: JointMotion,
        origin: Point3,
        axes: [UnitVector3; 2],
        parallel: bool,
    ) -> Option<Freedom> {
        let [axis, near] = axes;
        let beside = near.as_raw().dot(*axis.as_raw());
        let across = UnitVector3::normalized(*near.as_raw() - axis.as_raw().scale(beside))?;
        let frame = FrameValue::from_axes(FinitePoint3::new(origin)?, axis, across)?;
        let [x, y, z] = [frame.x_axis, frame.y_axis, frame.z_axis];
        let (slides, turns) = match &motion {
            JointMotion::Slider { .. } => (vec![z], vec![]),
            JointMotion::Revolute { .. } => (vec![], vec![z]),
            JointMotion::Cylindrical { .. } => (vec![z], vec![z]),
            JointMotion::PinSlot { .. } => (vec![x], vec![z]),
            JointMotion::Planar { .. } if parallel => (vec![x, y], vec![]),
            JointMotion::Planar { .. } => (vec![x, y], vec![z]),
            JointMotion::Ball => (vec![], vec![z, x, y]),
            JointMotion::Rigid | JointMotion::Native(_) => return None,
        };
        // Each freedom alone, then all of them, both ways.
        let freedoms = slides.len() + turns.len();
        let mut steps = Vec::new();
        for sign in [1.0, -1.0] {
            for only in (0..freedoms).map(Some).chain([None]) {
                let size = |index: usize| match only {
                    Some(only) if only != index => 0.0,
                    _ => sign,
                };
                let mut step = Transform::identity();
                for (index, slide) in slides.iter().enumerate() {
                    let way = slide.as_raw().scale(size(index) * self.extent);
                    step = step.compose(moved(way)?).ok()?;
                }
                for (index, turn) in turns.iter().enumerate() {
                    let angle = size(slides.len() + index) * FRAC_PI_3;
                    step = step.compose(turned(origin, *turn, angle)?).ok()?;
                }
                steps.push([step, step.try_inverse_affine().ok()?]);
            }
        }
        let keeps = |part: usize| {
            steps.iter().all(|[step, back]| {
                self.equations
                    .iter()
                    .all(|equation| equation.holds(part, step, back, self.extent) == Some(true))
            })
        };
        // The slot is in the first part and the pin in the second.
        let slotted = matches!(motion, JointMotion::PinSlot { .. });
        let first = if keeps(1) {
            slotted.then_some(0)
        } else if slotted && keeps(0) {
            Some(1)
        } else {
            return None;
        };
        let limits = if parallel && matches!(motion, JointMotion::Planar { .. }) {
            let still = Angle::new(0.0).map(Dimension::Literal);
            vec![AxisLimits::Rotation {
                axis: FrameAxis::Z,
                limits: Some(Bounds {
                    min: still.clone(),
                    max: still,
                    ..Bounds::new()
                }),
                rest: None,
            }]
        } else {
            Vec::new()
        };
        Some(Freedom::Joint(Freed {
            motion,
            limits,
            frame,
            first,
        }))
    }
}

fn moved(way: Vector3) -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, way.x],
        [0.0, 1.0, 0.0, way.y],
        [0.0, 0.0, 1.0, way.z],
    ])
}

/// The turn by `angle` about the line through `origin` along `axis`.
fn turned(origin: Point3, axis: UnitVector3, angle: f64) -> Option<Transform> {
    let (sin, cos) = angle.portable_sin_cos();
    let axis = *axis.as_raw();
    let turn = |way: Vector3| {
        way.scale(cos) + axis.cross(way).scale(sin) + axis.scale(axis.dot(way) * (1.0 - cos))
    };
    let [x, y, z] =
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|unit| turn(Vector3::from(unit)));
    let from = origin.vector_from(Point3::new(0.0, 0.0, 0.0));
    let shift = from - turn(from);
    Transform::affine([
        [x.x, y.x, z.x, shift.x],
        [x.y, y.y, z.y, shift.y],
        [x.z, y.z, z.z, shift.z],
    ])
}
