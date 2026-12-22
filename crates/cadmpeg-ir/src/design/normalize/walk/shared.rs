// SPDX-License-Identifier: Apache-2.0
//! The walk over the option types shared by several feature families (§6).

use cadmpeg_core::CodecError;

use crate::design::ops::shared::{
    ChainLayout, ChainLink, ChainLinks, CircularLayout, CompositeStage, InstanceOrientation, Joint,
    JointConnector, JointKind, Law, Limit, LinearLayout, LinearRun, Locus, MirrorLayout,
    PathReference, PathRollControl, PatternLayout, PatternRun, RunSides, ScaleLayout, Spacing,
    Span,
};

use super::{Visit, Walk};

normalize_fields! {
    struct ChainLayout { path, links }
}

impl Walk for ChainLink {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self { pins } = self;
        pins.walk(into)?;
        Ok(())
    }
}

impl Walk for ChainLinks {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Connected(f0) => f0.walk(into),
            Self::Native { kind: _, picks } => picks.walk(into),
        }
    }
}

impl Walk for InstanceOrientation {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Rolled {
                reference,
                reference_axis: _,
                seed_axis,
            } => {
                reference.walk(into)?;
                seed_axis.walk(into)?;
                Ok(())
            }
            Self::Fixed | Self::Follow | Self::Frenet | Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct Joint { connectors, kind, alignment: _, native_options, source_settings }
    enum JointConnector {
        Frame(f0),
        Plane(f0),
        Axis(f0),
        Direction(f0),
        Point(f0),
        Entity(f0),
    }
}

impl Walk for JointKind {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Motion {
                motion: _,
                axes,
                offset: _,
                limits: _,
                drives: _,
            } => axes.walk(into),
            Self::Symmetric { plane } => plane.walk(into),
            Self::Width { pair, mode: _ } => pair.walk(into),
            Self::Path {
                position: _,
                pitch_yaw: _,
                roll,
            } => roll.walk(into),
            Self::Coupling {
                coupling: _,
                joints,
            } => joints.walk(into),
            Self::Coincident { offset: _ }
            | Self::Concentric
            | Self::Insert { offset: _ }
            | Self::Distance {
                distance: _,
                limits: _,
            }
            | Self::Angle {
                angle: _,
                limits: _,
            }
            | Self::Parallel
            | Self::Perpendicular
            | Self::Tangent { contact: _ }
            | Self::PointOnAxis { distance: _ }
            | Self::Slot {
                position: _,
                lock_rotation: _,
            }
            | Self::Native(_) => Ok(()),
        }
    }
}

impl<Q> Walk for Law<Q> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Curve(f0) => f0.walk(into),
            Self::Expression(f0) => f0.walk(into),
            Self::Constant(_) | Self::Linear { start: _, end: _ } | Self::Native(_) => Ok(()),
        }
    }
}

impl<Q> Walk for Limit<Q> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::ToGeometry {
                target,
                offset: _,
                extend: _,
                far: _,
            } => target.walk(into),
            Self::ToPlane(f0) => f0.walk(into),
            Self::ToPoint(f0) => f0.walk(into),
            Self::AtOrigin
            | Self::Amount(_)
            | Self::ThroughAll
            | Self::Next
            | Self::Last
            | Self::Unread
            | Self::Native(_) => Ok(()),
        }
    }
}

normalize_fields! {
    struct LinearRun { direction, run }
    enum Locus {
        Point(f0),
        Centroid,
    }
    enum PathReference {
        Direction(f0),
        PlaneNormal,
    }
}

impl Walk for PathRollControl {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::UpVector {
                vector,
                axis: _,
                flip: _,
            } => vector.walk(into),
            Self::Free => Ok(()),
        }
    }
}

impl Walk for PatternLayout {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let _depth = into.enter("PatternLayout")?;
        match self {
            Self::Linear(f0) => f0.walk(into),
            Self::Circular(f0) => f0.walk(into),
            Self::Path {
                path,
                run,
                orientation,
            } => {
                path.walk(into)?;
                run.walk(into)?;
                orientation.walk(into)?;
                Ok(())
            }
            Self::Points { points, reference } => {
                points.walk(into)?;
                reference.walk(into)?;
                Ok(())
            }
            Self::Mirror(f0) => f0.walk(into),
            Self::Composite(f0) => f0.walk(into),
            Self::Scale(f0) => f0.walk(into),
            Self::Follow(f0) => f0.walk(into),
            Self::Chain(f0) => f0.walk(into),
            Self::Dimensions(_) | Self::Table(_) | Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for CompositeStage {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Linear(f0) => f0.walk(into),
            Self::Circular(f0) => f0.walk(into),
            Self::Mirror(f0) => f0.walk(into),
            Self::Scale(f0) => f0.walk(into),
            Self::Native(_) => Ok(()),
        }
    }
}

impl Walk for LinearLayout {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            first,
            second,
            seed_only: _,
        } = self;
        first.walk(into)?;
        second.walk(into)?;
        Ok(())
    }
}

normalize_fields! {
    struct CircularLayout { axis, angular, radial, orientation }
}

impl Walk for MirrorLayout {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            plane,
            stitch_tolerance: _,
        } = self;
        plane.walk(into)
    }
}

impl Walk for ScaleLayout {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        let Self {
            factor: _,
            count: _,
            center,
        } = self;
        center.walk(into)
    }
}

normalize_fields! {
    struct PatternRun<Q> where Q { spacing, sides, seed: _, increments: _ }
    enum RunSides<Q> where Q {
        Reverse(f0),
        One,
        Against,
        Symmetric { count: _, extent: _ },
    }
}

impl<Q> Walk for Spacing<Q> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::UpTo {
                reference,
                fill: _,
                offset: _,
                from,
            } => {
                reference.walk(into)?;
                from.walk(into)?;
                Ok(())
            }
            Self::Pitch { count: _, pitch: _ }
            | Self::Span { count: _, span: _ }
            | Self::PitchSpan { pitch: _, span: _ }
            | Self::Fit { count: _ }
            | Self::List(_)
            | Self::Native(_) => Ok(()),
        }
    }
}

impl<Q> Walk for Span<Q> {
    fn walk(&mut self, into: &mut Visit<'_, '_>) -> Result<(), CodecError> {
        match self {
            Self::Between { start, end } => {
                start.walk(into)?;
                end.walk(into)?;
                Ok(())
            }
            Self::Symmetric {
                amount: _,
                measure: _,
                limit,
            } => limit.walk(into),
        }
    }
}
