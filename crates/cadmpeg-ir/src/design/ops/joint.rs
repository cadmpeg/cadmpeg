// SPDX-License-Identifier: Apache-2.0
//! What a joint's connectors and motion mean, beside their records (§6.7):
//! the connector on a whole component, the sense of the two frames, the
//! freedoms a motion leaves, and the range between two literal bounds.

use crate::design::construction::{
    Construction, ConstructionInput, FrameAxis, FrameValue, InputReference, InputRole, PostStep,
    Relation, Subject,
};
use crate::design::dimension::Dimension;
use crate::design::ops::shared::{
    Alignment, AxisLimits, Bounds, DriveAxis, Joint, JointConnector, JointKind, JointMotion,
};
use crate::design::selection::{
    Anchor, OccurrencePath, PickContext, PickTarget, Picked, Picks, Selection, StepRef,
};
use crate::ids::OccurrenceId;
use crate::math::Vector3;
use crate::transform::Transform;

#[cfg(test)]
mod tests;

impl JointConnector {
    /// The frame that lies at `frame` in the component that `path` reaches,
    /// or, with no path, in the definition that owns the joint: the world.
    /// `at` is the state in which the component is picked, which the joint's
    /// container decides (§5.8).
    #[must_use]
    pub fn on_component(path: Option<OccurrencePath>, at: Anchor, frame: Transform) -> Self {
        Self::Frame(Construction {
            inputs: path
                .map(|path| {
                    ConstructionInput::coincident(Selection::one(at, Picked::component(path)))
                })
                .into_iter()
                .collect(),
            after: vec![PostStep::Fixed(frame)],
            resolved: FrameValue::from_transform(&frame),
            ..Construction::default()
        })
    }

    /// The path of the component that the connector's first pick with an
    /// occurrence path is on. `None` where no pick has one.
    #[must_use]
    pub fn component_path(&self) -> Option<&OccurrencePath> {
        let inputs = match self {
            Self::Frame(value) => &value.inputs,
            Self::Plane(value) => &value.inputs,
            Self::Axis(value) => &value.inputs,
            Self::Direction(value) => &value.inputs,
            Self::Point(value) => &value.inputs,
            Self::Entity(selection) => {
                return match &selection.picks {
                    Picks::Named(picks) => picks.as_slice().iter().find_map(occurrence),
                    _ => None,
                }
            }
        };
        inputs.iter().flat_map(picks).find_map(occurrence)
    }

    /// The path of the component this frame moves with, and the frame in the
    /// coordinates of that component's definition. No path is the definition
    /// that owns the joint. The first pick with an occurrence path names the
    /// component. The steps give the frame of a whole component, and
    /// `resolved` the frame of any other pick. `None` for a connector of
    /// another kind, and where the component or the frame is not stated.
    #[must_use]
    pub fn component_frame(&self) -> Option<(Option<&OccurrencePath>, Transform)> {
        let Self::Frame(frame) = self else {
            return None;
        };
        let path = self.component_path();
        if path.is_none() && !frame.inputs.is_empty() {
            return None;
        }
        let whole = match frame.inputs.as_slice() {
            [] => !frame.after.is_empty(),
            [input] => {
                input.role
                    == Some(InputRole {
                        subject: Subject::Whole,
                        relation: Relation::Coincident,
                    })
                    && matches!(
                        picks(input),
                        [Picked {
                            target: PickTarget::Component,
                            ..
                        }]
                    )
            }
            _ => false,
        };
        let stepped = || {
            frame
                .after
                .iter()
                .try_fold(Transform::identity(), |placed, step| match step {
                    PostStep::Fixed(step) => placed.compose(*step).ok(),
                    _ => None,
                })
        };
        whole
            .then(stepped)
            .flatten()
            .or_else(|| frame.resolved.as_ref().map(FrameValue::to_transform))
            .map(|frame| (path, frame))
    }
}

impl Joint {
    /// The frames of the two connectors where `placement`, the transform of
    /// an occurrence, puts them. `None` for a connector that states no frame
    /// in a component, and for a path with a step that has no transform.
    pub fn placed_frames(
        &self,
        placement: impl Fn(&OccurrenceId) -> Option<Transform>,
    ) -> Option<[Transform; 2]> {
        let placed = |connector: &JointConnector| {
            let (path, frame) = connector.component_frame()?;
            path.map_or(&[][..], |path| &path.0)
                .iter()
                .try_fold(Transform::identity(), |placed, step| {
                    let StepRef::Occurrence(occurrence) = &step.occurrence else {
                        return None;
                    };
                    placed.compose(placement(occurrence)?).ok()
                })?
                .compose(frame)
                .ok()
        };
        let [first, second] = &self.connectors;
        Some([placed(first)?, placed(second)?])
    }

    /// Whether the second frame is turned over about its x axis, so that the
    /// z axes of the two connector frames oppose. A sense that the source
    /// does not state, leaves to its solver, or states without an established
    /// meaning is the one in which `placement` holds the frames. `None` where
    /// it does not follow from them: a frame is not placed, or the motion
    /// turns the axes that show the sense.
    pub fn opposed(&self, placement: impl Fn(&OccurrenceId) -> Option<Transform>) -> Option<bool> {
        match &self.alignment {
            Some(Alignment::Aligned) => return Some(false),
            Some(Alignment::Opposed) => return Some(true),
            None | Some(Alignment::Nearest | Alignment::Native(_)) => {}
        }
        let shown = self.sense_axis()?;
        reversed(&self.placed_frames(placement)?, shown)
    }

    /// Whether `placement` holds the second frame of a joint that leaves no
    /// rotation half a turn about z from the first, where the joint states
    /// neither its sense nor its angle.
    pub fn half_turned(&self, placement: impl Fn(&OccurrenceId) -> Option<Transform>) -> bool {
        let unstated = matches!(
            self.alignment,
            None | Some(Alignment::Nearest | Alignment::Native(_))
        );
        let held = matches!(
            &self.kind,
            JointKind::Motion { motion, axes: None, offset, .. }
                if offset.angle.is_none() && !AXES.into_iter().any(|axis| turns(motion, axis))
        );
        unstated
            && held
            && self
                .placed_frames(placement)
                .is_some_and(|frames| reversed(&frames, FrameAxis::X) == Some(true))
    }

    fn sense_axis(&self) -> Option<FrameAxis> {
        match &self.kind {
            JointKind::Motion { axes: Some(_), .. } => None,
            JointKind::Motion { motion, .. } => {
                [FrameAxis::Z, FrameAxis::Y].into_iter().find(|shown| {
                    !AXES
                        .into_iter()
                        .any(|axis| axis != *shown && turns(motion, axis))
                })
            }
            _ => Some(FrameAxis::Z),
        }
    }
}

const AXES: [FrameAxis; 3] = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z];
const AXIS_DOT_TOLERANCE: f64 = 1e-12;
const PARALLEL_AXIS_SINE: f64 = 1e-6;

fn turns(motion: &JointMotion, axis: FrameAxis) -> bool {
    motion.leaves(DriveAxis::Rotation { axis }) != Some(false)
}

/// Whether `axis` of `second` opposes `axis` of `first`, or `None` when the
/// axis vectors are degenerate or not parallel within [`PARALLEL_AXIS_SINE`].
pub fn frame_alignment(
    first: &Transform,
    second: &Transform,
    axis: FrameAxis,
) -> Option<Alignment> {
    let raw_a = axis_direction(first, axis);
    let raw_b = axis_direction(second, axis);
    if !raw_a.dot(raw_b).is_finite() {
        return None;
    }
    let [a, b] = [raw_a, raw_b].map(crate::scalar::UnitVector3::normalized);
    match crate::topology::parallel::directions(a?, b?, PARALLEL_AXIS_SINE)? {
        crate::topology::Sense::Reversed => Some(Alignment::Opposed),
        crate::topology::Sense::Forward => Some(Alignment::Aligned),
    }
}

fn axis_direction(frame: &Transform, axis: FrameAxis) -> Vector3 {
    let [x, y, z] = frame.affine_rows().map(|row| match axis {
        FrameAxis::X => row[0],
        FrameAxis::Y => row[1],
        FrameAxis::Z => row[2],
    });
    Vector3::new(x, y, z)
}

fn reversed([first, second]: &[Transform; 2], axis: FrameAxis) -> Option<bool> {
    let dot = axis_direction(first, axis).dot(axis_direction(second, axis));
    if !dot.is_finite() || dot.abs() <= AXIS_DOT_TOLERANCE {
        return None;
    }
    Some(dot < 0.0)
}

fn picks(input: &ConstructionInput) -> &[Picked] {
    match &input.reference {
        Some(InputReference::Picks(Selection {
            picks: Picks::Named(picks),
            ..
        })) => picks.as_slice(),
        _ => &[],
    }
}

fn occurrence(pick: &Picked) -> Option<&OccurrencePath> {
    match &pick.context {
        Some(PickContext::Occurrence(path)) => Some(path),
        _ => None,
    }
}

impl DriveAxis {
    /// The six freedoms of one frame against another: the translations
    /// along x, y and z, then the rotations about them.
    pub const ALL: [Self; 6] = [
        Self::Translation { axis: FrameAxis::X },
        Self::Translation { axis: FrameAxis::Y },
        Self::Translation { axis: FrameAxis::Z },
        Self::Rotation { axis: FrameAxis::X },
        Self::Rotation { axis: FrameAxis::Y },
        Self::Rotation { axis: FrameAxis::Z },
    ];
}

impl AxisLimits {
    /// The freedom that the limits bound.
    #[must_use]
    pub const fn freedom(&self) -> DriveAxis {
        match self {
            Self::Rotation { axis, .. } => DriveAxis::Rotation { axis: *axis },
            Self::Translation { axis, .. } => DriveAxis::Translation { axis: *axis },
        }
    }
}

impl JointMotion {
    /// Whether the motion leaves `freedom`. `None` for a motion whose
    /// meaning is not established.
    #[must_use]
    pub fn leaves(&self, freedom: DriveAxis) -> Option<bool> {
        let (turns, along) = match freedom {
            DriveAxis::Rotation { axis } => (true, axis),
            DriveAxis::Translation { axis } => (false, axis),
        };
        Some(match self {
            Self::Rigid => false,
            Self::Revolute { axis } => turns && along == *axis,
            Self::Slider { axis } => !turns && along == *axis,
            Self::Cylindrical { axis } => along == *axis,
            Self::Planar { axis } => turns == (along == *axis),
            Self::Ball => turns,
            Self::PinSlot { axis, slide } => along == if turns { *axis } else { *slide },
            Self::Native(_) => return None,
        })
    }

    /// The motion that leaves the freedoms `free` holds and no other, or
    /// `None` where no motion leaves that set.
    pub fn leaving(free: impl Fn(DriveAxis) -> bool) -> Option<Self> {
        let free = DriveAxis::ALL.map(free);
        let about = AXES.into_iter().flat_map(|axis| {
            [
                Self::Revolute { axis },
                Self::Slider { axis },
                Self::Cylindrical { axis },
                Self::Planar { axis },
            ]
            .into_iter()
            .chain(
                AXES.into_iter()
                    .filter(move |slide| *slide != axis)
                    .map(move |slide| Self::PinSlot { axis, slide }),
            )
        });
        [Self::Rigid, Self::Ball]
            .into_iter()
            .chain(about)
            .find(|motion| DriveAxis::ALL.map(|freedom| motion.leaves(freedom)) == free.map(Some))
    }
}

/// A lower bound that lies above the upper bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reversed;

impl<Q: PartialOrd> Bounds<Q> {
    /// The range between two literal bounds, or `None` where neither is
    /// stated.
    ///
    /// # Errors
    ///
    /// Refuses a lower bound above the upper bound, which holds no value.
    pub fn literal(min: Option<Q>, max: Option<Q>) -> Result<Option<Self>, Reversed> {
        if matches!((&min, &max), (Some(min), Some(max)) if min > max) {
            return Err(Reversed);
        }
        Ok((min.is_some() || max.is_some()).then(|| Self {
            min: min.map(Dimension::Literal),
            max: max.map(Dimension::Literal),
        }))
    }
}
