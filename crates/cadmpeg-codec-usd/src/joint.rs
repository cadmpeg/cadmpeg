// SPDX-License-Identifier: Apache-2.0
//! Maps USD joint records to design joints and their connector frames.

use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, Coupling, DriveAxis, Joint, JointConnector, JointDrive, JointKind,
    JointMotion, JointOffset,
};
use cadmpeg_ir::design::selection::{
    Anchor, OccurrencePath, OrderedSelection, PickTarget, Picked, Selection, StepRef,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;

pub(crate) fn source_axis(letter: char) -> FrameAxis {
    match letter {
        'X' => FrameAxis::X,
        'Y' => FrameAxis::Y,
        _ => FrameAxis::Z,
    }
}

pub(crate) const fn instance(freedom: DriveAxis) -> &'static str {
    match freedom {
        DriveAxis::Translation { axis } => match axis {
            FrameAxis::X => "transX",
            FrameAxis::Y => "transY",
            FrameAxis::Z => "transZ",
        },
        DriveAxis::Rotation { axis } => match axis {
            FrameAxis::X => "rotX",
            FrameAxis::Y => "rotY",
            FrameAxis::Z => "rotZ",
        },
    }
}

pub(crate) fn alignment(axis: FrameAxis) -> Transform {
    const O: FiniteReal = FiniteReal::ZERO;
    const I: FiniteReal = FiniteReal::ONE;
    match axis {
        FrameAxis::X => Transform::from_finite_rows([[O, O, I, O], [I, O, O, O], [O, I, O, O]]),
        FrameAxis::Y => Transform::from_finite_rows([[O, I, O, O], [O, O, I, O], [I, O, O, O]]),
        FrameAxis::Z => Transform::identity(),
    }
}

pub(crate) struct Meeting {
    pub(crate) first: Transform,
    pub(crate) second: Transform,
    pub(crate) unwritten: usize,
}

impl Meeting {
    pub(crate) fn of(
        joint: &Joint,
        placement: impl Fn(&OccurrenceId) -> Option<Transform>,
    ) -> Option<Self> {
        let JointKind::Motion { motion, offset, .. } = &joint.kind else {
            return Some(Self {
                first: Transform::identity(),
                second: Transform::identity(),
                unwritten: 0,
            });
        };
        let along = |axis| DriveAxis::Translation { axis };
        let about = DriveAxis::Rotation { axis: FrameAxis::Z };
        let mut locked = [0.0; 4];
        let mut unwritten = 0;
        for (slot, (freedom, stated)) in locked.iter_mut().zip([
            (along(FrameAxis::X), literal(offset.x.as_ref(), Length::get)),
            (along(FrameAxis::Y), literal(offset.y.as_ref(), Length::get)),
            (along(FrameAxis::Z), literal(offset.z.as_ref(), Length::get)),
            (about, literal(offset.angle.as_ref(), Angle::get)),
        ]) {
            if motion.leaves(freedom) == Some(false) {
                *slot = stated?;
            } else {
                unwritten += usize::from(stated != Some(0.0));
            }
        }
        let [x, y, z, angle] = locked;
        let (sin, cos) = if joint.half_turned(&placement) {
            (0.0, -1.0)
        } else {
            angle.portable_sin_cos()
        };
        let over = if joint.opposed(&placement) == Some(true) {
            -1.0
        } else {
            1.0
        };
        Some(Self {
            first: Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])?,
            second: Transform::affine([
                [cos, sin, 0.0, 0.0],
                [-over * sin, over * cos, 0.0, 0.0],
                [0.0, 0.0, over, 0.0],
            ])?,
            unwritten,
        })
    }
}

fn literal<Q: Copy>(stated: Option<&Dimension<Q>>, value: impl Fn(Q) -> f64) -> Option<f64> {
    match stated {
        None => Some(0.0),
        Some(Dimension::Literal(stated)) => Some(value(*stated)),
        Some(Dimension::Parameter(_) | Dimension::Negated(_)) => None,
    }
}

pub(crate) struct Side {
    pub(crate) body: Option<OccurrencePath>,
    pub(crate) frame: Transform,
}

fn connector(side: Side) -> JointConnector {
    JointConnector::on_component(side.body, Anchor::Current, side.frame)
}

fn bounds<Q: PartialOrd>(
    values: [Option<f64>; 2],
    value: impl Fn(f64) -> Option<Q>,
) -> Option<Bounds<Q>> {
    let [min, max] = values.map(|bound| bound.and_then(&value));
    Bounds::literal(min, max).ok().flatten()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RealOptionKind {
    Real,
    Angle,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DriveFactors {
    pub(crate) position: f64,
    pub(crate) response: f64,
    pub(crate) limit: f64,
}

impl DriveFactors {
    pub(crate) fn for_axis(axis: DriveAxis, millimetres: f64, kilograms: f64) -> Self {
        let radians = std::f64::consts::PI / 180.0;
        let (position, response, limit) = match axis {
            DriveAxis::Rotation { .. } => (
                Quantity::of(0, 0, 1, 0),
                Quantity::of(2, 1, -1, 0),
                Quantity::of(2, 1, 0, 0),
            ),
            DriveAxis::Translation { .. } => (
                Quantity::of(1, 0, 0, 0),
                Quantity::of(0, 1, 0, 0),
                Quantity::of(1, 1, 0, 0),
            ),
        };
        Self {
            position: position.factor(millimetres, kilograms, radians, 1.0),
            response: response.factor(millimetres, kilograms, radians, 1.0),
            limit: limit.factor(millimetres, kilograms, radians, 1.0),
        }
    }
}

pub(crate) fn real_option_factor(
    name: &str,
    millimetres: f64,
    kilograms: f64,
) -> Option<(f64, RealOptionKind)> {
    let (quantity, kind) = match name {
        "physics:breakForce" => (Quantity::of(1, 1, 0, 0), RealOptionKind::Real),
        "physics:breakTorque" => (Quantity::of(2, 1, 0, 0), RealOptionKind::Real),
        "physics:coneAngle0Limit" | "physics:coneAngle1Limit" => {
            (Quantity::of(0, 0, 1, 0), RealOptionKind::Angle)
        }
        _ => return None,
    };
    Some((
        quantity.factor(millimetres, kilograms, std::f64::consts::PI / 180.0, 1.0),
        kind,
    ))
}

pub(crate) fn to_scene(ir_value: f64, factor: f64) -> Option<f64> {
    let scene = ir_value / factor;
    scene.is_finite().then_some(scene)
}

fn axis_limits(freedom: DriveAxis, limits: [Option<f64>; 2], scale: f64) -> Option<AxisLimits> {
    let scaled = |factor: f64| limits.map(|bound| bound.map(|v| v * factor));
    match freedom {
        DriveAxis::Rotation { axis } => bounds(scaled(std::f64::consts::PI / 180.0), Angle::new)
            .map(|limits| AxisLimits::Rotation {
                axis,
                limits: Some(limits),
                rest: None,
            }),
        DriveAxis::Translation { axis } => {
            bounds(scaled(scale), Length::new).map(|limits| AxisLimits::Translation {
                axis,
                limits: Some(limits),
                rest: None,
            })
        }
    }
}

fn coupled(
    joints: &[JointId],
    feature: &dyn Fn(&JointId) -> Option<FeatureId>,
) -> Option<OrderedSelection> {
    if joints.len() != 2 {
        return None;
    }
    let picks = joints
        .iter()
        .map(|joint| Some(Picked::new(PickTarget::Feature(feature(joint)?))))
        .collect::<Option<Vec<_>>>()?;
    Selection::named(Anchor::Current, picks).ok()
}

fn motion(motion: JointMotion, limits: Vec<AxisLimits>, drives: Vec<JointDrive>) -> JointKind {
    JointKind::Motion {
        motion,
        axes: None,
        offset: JointOffset::new(),
        limits,
        drives,
    }
}

pub(crate) fn from_source(
    data: &crate::schema::physics::JointData,
    scale: f64,
    sides: [Side; 2],
    drives: Vec<JointDrive>,
    features: &dyn Fn(&JointId) -> Option<FeatureId>,
) -> Option<Joint> {
    use crate::schema::physics::JointType;
    let axis = source_axis(data.axis);
    let world = sides.iter().any(|side| side.body.is_none());
    let kind = match data.kind {
        JointType::Fixed => motion(JointMotion::Rigid, Vec::new(), drives),
        JointType::Revolute => motion(
            JointMotion::Revolute { axis },
            axis_limits(DriveAxis::Rotation { axis }, data.limit.range(), scale)
                .into_iter()
                .collect(),
            drives,
        ),
        JointType::Prismatic => motion(
            JointMotion::Slider { axis },
            axis_limits(DriveAxis::Translation { axis }, data.limit.range(), scale)
                .into_iter()
                .collect(),
            drives,
        ),
        JointType::Spherical => motion(JointMotion::Ball, Vec::new(), drives),
        JointType::Distance => JointKind::Distance {
            distance: None,
            limits: bounds(data.distance.range(), |bound| Length::new(bound * scale)),
        },
        JointType::Generic => {
            let stated = |freedom| data.limits.get(instance(freedom));
            let free = |freedom| !stated(freedom).is_some_and(crate::schema::physics::Limit::locks);
            let kind = JointMotion::leaving(free).unwrap_or(JointMotion::Native(
                cadmpeg_core::nonblank_const!("usd:PhysicsJoint"),
            ));
            let native = matches!(kind, JointMotion::Native(_));
            let limits = DriveAxis::ALL
                .into_iter()
                .filter_map(|freedom| {
                    let range = if free(freedom) {
                        stated(freedom)?.range()
                    } else if native {
                        [Some(0.0); 2]
                    } else {
                        return None;
                    };
                    axis_limits(freedom, range, scale)
                })
                .collect();
            motion(kind, limits, drives)
        }
        JointType::Gear | JointType::RackPinion => {
            let ids: Vec<_> = data
                .coupled
                .iter()
                .flatten()
                .map(|path| crate::ids::joint(path))
                .collect();
            let joints = coupled(&ids, features);
            if joints.is_none() && (world || !ids.is_empty()) {
                return None;
            }
            let ratio = data
                .ratio
                .and_then(|ratio| {
                    let value = if data.kind == JointType::Gear {
                        -ratio
                    } else {
                        ratio.to_radians() / scale
                    };
                    FiniteReal::new(crate::text::value::unsigned_zero(value))
                })
                .map(Dimension::Literal);
            let coupling = if data.kind == JointType::Gear {
                Coupling::Gear {
                    ratio,
                    radii: [None, None],
                }
            } else {
                Coupling::RackPinion {
                    ratio,
                    pitch_radius: None,
                }
            };
            JointKind::Coupling { coupling, joints }
        }
    };
    let [first, second] = sides;
    Some(Joint::new([connector(first), connector(second)], kind))
}

pub(crate) fn side(connector: &JointConnector) -> Option<(Option<OccurrenceId>, Transform)> {
    let (path, frame) = connector.component_frame()?;
    let body = match path {
        None => None,
        Some(path) => match &path.0.last()?.occurrence {
            StepRef::Occurrence(occurrence) => Some(occurrence.clone()),
            StepRef::Native(_) => return None,
        },
    };
    Some((body, frame))
}
