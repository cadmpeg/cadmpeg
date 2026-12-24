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
    Alignment, AxisLimits, Bounds, DriveAxis, Joint, JointConnector, JointMotion,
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
        let path = frame.inputs.iter().flat_map(picks).find_map(occurrence);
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
    /// Whether the z axes of the two connector frames oppose. A sense that
    /// the source leaves to its solver, or whose meaning is not established,
    /// is the one in which `placement`, the transform of an occurrence, holds
    /// the frames. The frames coincide where the sense is not stated or does
    /// not follow.
    pub fn opposed(&self, placement: impl Fn(&OccurrenceId) -> Option<Transform>) -> bool {
        match &self.alignment {
            None | Some(Alignment::Aligned) => return false,
            Some(Alignment::Opposed) => return true,
            Some(Alignment::Nearest | Alignment::Native(_)) => {}
        }
        let axis = |connector: &JointConnector| {
            let (path, frame) = connector.component_frame()?;
            let mut placed = Transform::identity();
            for step in path.map_or(&[][..], |path| &path.0) {
                let StepRef::Occurrence(occurrence) = &step.occurrence else {
                    return None;
                };
                placed = placed.compose(placement(occurrence)?).ok()?;
            }
            let [x, y, z] = placed.compose(frame).ok()?.affine_rows();
            Some(Vector3::new(x[2], y[2], z[2]))
        };
        let [first, second] = &self.connectors;
        axis(first)
            .zip(axis(second))
            .is_some_and(|(first, second)| first.dot(second) < 0.0)
    }
}

/// The listed picks of a construction input.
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
        let axes = [FrameAxis::X, FrameAxis::Y, FrameAxis::Z];
        let about = axes.into_iter().flat_map(|axis| {
            [
                Self::Revolute { axis },
                Self::Slider { axis },
                Self::Cylindrical { axis },
                Self::Planar { axis },
            ]
            .into_iter()
            .chain(
                axes.into_iter()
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
