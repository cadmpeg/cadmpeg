// SPDX-License-Identifier: Apache-2.0
//! Maps USD joint records to design joints and their connector frames.

use std::collections::BTreeMap;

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
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;

/// The design axis of a `physics:axis` token.
pub(crate) fn source_axis(letter: char) -> FrameAxis {
    match letter {
        'X' => FrameAxis::X,
        'Y' => FrameAxis::Y,
        _ => FrameAxis::Z,
    }
}

/// The instance name of a degree of freedom, as `PhysicsLimitAPI` and
/// `PhysicsDriveAPI` apply it.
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

/// The rotation that turns a joint frame so that its z axis is `axis`, by
/// a cyclic permutation of the axes.
pub(crate) fn alignment(axis: FrameAxis) -> Transform {
    const O: FiniteReal = FiniteReal::ZERO;
    const I: FiniteReal = FiniteReal::ONE;
    match axis {
        FrameAxis::X => Transform::from_finite_rows([[O, O, I, O], [I, O, O, O], [O, I, O, O]]),
        FrameAxis::Y => Transform::from_finite_rows([[O, I, O, O], [O, O, I, O], [I, O, O, O]]),
        FrameAxis::Z => Transform::identity(),
    }
}

/// What carries the two connector frames of a motion joint onto each other
/// where its free coordinates are zero, as the two frames of a USD joint
/// coincide.
pub(crate) struct Meeting {
    /// The step after the first frame: the translation that the motion locks.
    /// It keeps the axes of that frame, along which the joint moves.
    pub(crate) first: Transform,
    /// The step after the second frame: the turn back to the first.
    pub(crate) second: Transform,
    /// The offsets on free coordinates, which the frames do not state.
    pub(crate) unwritten: usize,
}

impl Meeting {
    /// The meeting of the frames of `joint`, whose occurrences `placement`
    /// places. `None` where the offset of a locked coordinate is no literal.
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

/// The value of an offset, zero where it is not stated, and `None` where a
/// parameter holds it.
fn literal<Q: Copy>(stated: Option<&Dimension<Q>>, value: impl Fn(Q) -> f64) -> Option<f64> {
    match stated {
        None => Some(0.0),
        Some(Dimension::Literal(stated)) => Some(value(*stated)),
        Some(Dimension::Parameter(_) | Dimension::Negated(_)) => None,
    }
}

/// One side of a joint: the occurrence path to its body from the joint's
/// definition, or `None` for the world, and its local frame relative to the
/// body or the world, in millimetres.
pub(crate) struct Side {
    pub(crate) body: Option<OccurrencePath>,
    pub(crate) frame: Transform,
}

/// The connector of a side. A layer orders no joints, so the body is read in
/// its current state.
fn connector(side: Side) -> JointConnector {
    JointConnector::on_component(side.body, Anchor::Current, side.frame)
}

fn bounds<Q: PartialOrd>(
    values: [Option<f64>; 2],
    value: impl Fn(f64) -> Option<Q>,
) -> Option<Bounds<Q>> {
    if values.iter().flatten().any(|value| !value.is_finite()) {
        return None;
    }
    let [min, max] = values.map(|bound| bound.and_then(&value));
    Bounds::literal(min, max).ok().flatten()
}

fn rotation(axis: FrameAxis, limits: [Option<f64>; 2]) -> Option<AxisLimits> {
    bounds(limits, Angle::new).map(|limits| AxisLimits::Rotation {
        axis,
        limits: Some(limits),
        rest: None,
    })
}

fn translation(axis: FrameAxis, limits: [Option<f64>; 2]) -> Option<AxisLimits> {
    bounds(limits, Length::new).map(|limits| AxisLimits::Translation {
        axis,
        limits: Some(limits),
        rest: None,
    })
}

/// The `Feature` picks of the joints a coupling acts on.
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
        offset: JointOffset {
            x: None,
            y: None,
            z: None,
            angle: None,
        },
        limits,
        drives,
    }
}

/// Maps the authored USD joint values to their design representation.
pub(crate) fn from_source(
    data: &crate::schema::physics::JointData,
    scale: f64,
    sides: [Side; 2],
    drives: Vec<JointDrive>,
    features: &dyn Fn(&JointId) -> Option<FeatureId>,
) -> Option<Joint> {
    use crate::schema::physics::JointType;
    let axis = source_axis(data.axis);
    let limits = |factor: f64| {
        [
            data.lower.map(|v| v * factor),
            data.upper.map(|v| v * factor),
        ]
    };
    let world = sides.iter().any(|side| side.body.is_none());
    let kind = match data.kind {
        JointType::Fixed => motion(JointMotion::Rigid, Vec::new(), drives),
        JointType::Revolute => motion(
            JointMotion::Revolute { axis },
            rotation(axis, limits(std::f64::consts::PI / 180.0))
                .into_iter()
                .collect(),
            drives,
        ),
        JointType::Prismatic => motion(
            JointMotion::Slider { axis },
            translation(axis, limits(scale)).into_iter().collect(),
            drives,
        ),
        JointType::Spherical => motion(JointMotion::Ball, Vec::new(), drives),
        JointType::Distance => JointKind::Distance {
            distance: None,
            limits: {
                let [min, max] = [data.min_distance, data.max_distance]
                    .map(|bound| bound.and_then(|bound| Length::new(bound * scale)));
                Bounds::literal(min, max).ok().flatten()
            },
        },
        JointType::Generic => {
            let stated = |freedom| {
                let instance = instance(freedom);
                data.limits.iter().find(|limit| limit.instance == instance)
            };
            let free = |freedom| !stated(freedom).is_some_and(crate::schema::physics::Limit::locks);
            let kind = JointMotion::leaving(free).unwrap_or(JointMotion::Native(
                cadmpeg_core::nonblank_const!("usd:PhysicsJoint"),
            ));
            let native = matches!(kind, JointMotion::Native(_));
            let limits = DriveAxis::ALL
                .into_iter()
                .filter_map(|freedom| {
                    let range = if free(freedom) {
                        let limit = stated(freedom)?;
                        [limit.low, limit.high].map(|bound| bound.filter(|v| v.is_finite()))
                    } else if native {
                        [Some(0.0); 2]
                    } else {
                        return None;
                    };
                    let scaled = |factor: f64| range.map(|bound| bound.map(|v| v * factor));
                    match freedom {
                        DriveAxis::Rotation { axis } => {
                            rotation(axis, scaled(std::f64::consts::PI / 180.0))
                        }
                        DriveAxis::Translation { axis } => translation(axis, scaled(scale)),
                    }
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
                    FiniteReal::new(if value == 0.0 { 0.0 } else { value })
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
    Some(Joint {
        connectors: [connector(first), connector(second)],
        kind,
        alignment: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    })
}

/// The occurrence that a connector moves with, or `None` for the world, and
/// the connector's frame in it. `None` for a connector that states no such
/// frame, and for a component that the document does not hold.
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

#[cfg(test)]
mod tests;
