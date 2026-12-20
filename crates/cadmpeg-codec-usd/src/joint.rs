// SPDX-License-Identifier: Apache-2.0
//! Maps USD joint records to design joints and their connector frames.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameAxis, FrameValue, InputReference, InputRole, PostStep,
    Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{
    AxisLimits, Bounds, Coupling, Joint, JointConnector, JointDrive, JointKind, JointMotion,
    JointOffset,
};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, OrderedSelection, PathStep, PickContext, PickTarget, Picked,
    Picks, Selection, StepRef,
};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::JointId;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

/// The design axis of a `physics:axis` token.
pub(crate) fn source_axis(letter: char) -> FrameAxis {
    match letter {
        'X' => FrameAxis::X,
        'Y' => FrameAxis::Y,
        _ => FrameAxis::Z,
    }
}

/// The rotation that turns a joint frame so that its z axis is `axis`, by
/// a cyclic permutation of the axes.
pub(crate) fn alignment(axis: FrameAxis) -> crate::schema::xform::Affine {
    match axis {
        FrameAxis::X => [
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ],
        FrameAxis::Y => [
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        ],
        FrameAxis::Z => crate::schema::xform::IDENTITY,
    }
}

/// The frame value of a rigid transform.
fn frame_value(frame: &Transform) -> Option<FrameValue> {
    let [r0, r1, r2] = frame.affine_rows();
    let column = |c: usize| UnitVector3::normalized(Vector3::new(r0[c], r1[c], r2[c]));
    Some(FrameValue {
        origin: FinitePoint3::new(Point3::new(r0[3], r1[3], r2[3]))?,
        x_axis: column(0)?,
        y_axis: column(1)?,
        z_axis: column(2)?,
    })
}

/// One side of a joint: the occurrence path to its body from the joint's
/// definition, or `None` for the world, and its local frame relative to the
/// body or the world, in millimetres.
pub(crate) struct Side {
    pub(crate) body: Option<Vec<OccurrenceId>>,
    pub(crate) frame: Transform,
}

/// A connector: a frame on the whole occurrence of its body, moved by its
/// local frame, or the joint definition's frame so moved.
fn connector(side: Side) -> JointConnector {
    let inputs = match side.body {
        None => Vec::new(),
        Some(path) => {
            let pick = Picked {
                target: PickTarget::Component,
                context: Some(PickContext::Occurrence(OccurrencePath(
                    path.into_iter()
                        .map(|occurrence| PathStep {
                            occurrence: StepRef::Occurrence(occurrence),
                            configuration: None,
                        })
                        .collect(),
                ))),
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            };
            vec![ConstructionInput {
                role: Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Coincident,
                }),
                reference: Members::new(vec![pick]).ok().map(|members| {
                    InputReference::Picks(Selection {
                        at: Anchor::Current,
                        picks: Picks::Named(members),
                        native: None,
                    })
                }),
                value: None,
                reversed: None,
            }]
        }
    };
    JointConnector::Frame(Construction {
        inputs,
        after: vec![PostStep::Fixed(side.frame)],
        solution: None,
        mode: None,
        resolved: frame_value(&side.frame),
        resolved_in: BTreeMap::new(),
    })
}

fn bounds<Q>(values: [Option<f64>; 2], value: impl Fn(f64) -> Option<Q>) -> Option<Bounds<Q>> {
    let [min, max] = values;
    if min.is_some_and(|v| !v.is_finite())
        || max.is_some_and(|v| !v.is_finite())
        || matches!((min, max), (Some(a), Some(b)) if a > b)
    {
        return None;
    }
    let min = min.and_then(&value).map(Dimension::Literal);
    let max = max.and_then(&value).map(Dimension::Literal);
    (min.is_some() || max.is_some()).then_some(Bounds { min, max })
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
        .map(|joint| {
            Some(Picked {
                target: PickTarget::Feature(feature(joint)?),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(picks).ok()?),
        native: None,
    })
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
            limits: if matches!((data.min_distance, data.max_distance), (Some(min), Some(max)) if min > max)
            {
                None
            } else {
                bounds(
                    [
                        data.min_distance
                            .map(|v| v * scale)
                            .filter(|v| v.is_finite()),
                        data.max_distance
                            .map(|v| v * scale)
                            .filter(|v| v.is_finite()),
                    ],
                    Length::new,
                )
            },
        },
        JointType::Generic => {
            let axes = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z];
            let names = ["transX", "transY", "transZ", "rotX", "rotY", "rotZ"];
            let values = names.map(|name| data.limits.iter().find(|limit| limit.instance == name));
            let free = values.map(|limit| !limit.is_some_and(crate::schema::physics::Limit::locks));
            let translations: Vec<_> = (0..3).filter(|&i| free[i]).collect();
            let rotations: Vec<_> = (0..3).filter(|&i| free[i + 3]).collect();
            let kind = match (translations.as_slice(), rotations.as_slice()) {
                ([], []) => JointMotion::Rigid,
                ([], [r]) => JointMotion::Revolute { axis: axes[*r] },
                ([t], []) => JointMotion::Slider { axis: axes[*t] },
                ([t], [r]) if t == r => JointMotion::Cylindrical { axis: axes[*r] },
                ([t], [r]) => JointMotion::PinSlot {
                    axis: axes[*r],
                    slide: axes[*t],
                },
                ([], [_, _, _]) => JointMotion::Ball,
                ([a, b], [r]) if a != r && b != r => JointMotion::Planar { axis: axes[*r] },
                _ => JointMotion::Native(cadmpeg_core::nonblank_const!("usd:PhysicsJoint")),
            };
            let native = matches!(kind, JointMotion::Native(_));
            let mut limits = Vec::new();
            for (i, value) in values.into_iter().enumerate() {
                let range = if free[i] {
                    value.map_or([None, None], |value| {
                        let factor = if i < 3 {
                            scale
                        } else {
                            std::f64::consts::PI / 180.0
                        };
                        [value.low, value.high]
                            .map(|v| v.filter(|v| v.is_finite()).map(|v| v * factor))
                    })
                } else {
                    if !native {
                        continue;
                    }
                    [Some(0.0), Some(0.0)]
                };
                let axis = axes[i % 3];
                let limit = if i < 3 {
                    translation(axis, range)
                } else {
                    rotation(axis, range)
                };
                limits.extend(limit);
            }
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

/// The occurrence and the local frame of a connector, or `None` for the
/// world, read back from [`connector`]'s form; `Err` for another form.
pub(crate) fn side(connector: &JointConnector) -> Result<(Option<OccurrenceId>, Transform), ()> {
    let JointConnector::Frame(construction) = connector else {
        return Err(());
    };
    let mut frame = Transform::identity();
    for step in &construction.after {
        let PostStep::Fixed(step) = step else {
            return Err(());
        };
        frame = frame.compose(*step).map_err(|_| ())?;
    }
    let body = match construction.inputs.as_slice() {
        [] => None,
        [input] => {
            let Some(InputReference::Picks(selection)) = &input.reference else {
                return Err(());
            };
            let Picks::Named(members) = &selection.picks else {
                return Err(());
            };
            match members.as_slice() {
                [Picked {
                    target: PickTarget::Component,
                    context: Some(PickContext::Occurrence(OccurrencePath(path))),
                    ..
                }] => match path.last() {
                    Some(PathStep {
                        occurrence: StepRef::Occurrence(occurrence),
                        ..
                    }) => Some(occurrence.clone()),
                    _ => return Err(()),
                },
                _ => return Err(()),
            }
        }
        _ => return Err(()),
    };
    Ok((body, frame))
}

#[cfg(test)]
mod tests;
