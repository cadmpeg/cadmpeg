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
    struct ChainLink { pins }
    enum ChainLinks { Connected(f0), Native { kind: _, picks } }
    enum InstanceOrientation {
        Rolled { reference, reference_axis: _, seed_axis },
        Fixed,
        Follow,
        Frenet,
        Native(_),
    }
    struct Joint { connectors, kind, alignment: _, native_options, source_settings }
    enum JointConnector {
        Frame(f0),
        Plane(f0),
        Axis(f0),
        Direction(f0),
        Point(f0),
        Entity(f0),
    }
    enum JointKind {
        Motion { motion: _, axes, offset: _, limits: _, drives: _ },
        Symmetric { plane },
        Width { pair, mode: _ },
        Path { position: _, pitch_yaw: _, roll },
        Coupling { coupling: _, joints },
        Coincident { offset: _ },
        Concentric,
        Insert { offset: _ },
        Distance { distance: _, limits: _ },
        Angle { angle: _, limits: _ },
        Parallel,
        Perpendicular,
        Tangent { contact: _ },
        PointOnAxis { distance: _ },
        Slot { position: _, lock_rotation: _ },
        Native(_),
    }
    enum Law<Q> where Q {
        Curve(f0),
        Expression(f0),
        Constant(_),
        Linear { start: _, end: _ },
        Native(_),
    }
    enum Limit<Q> where Q {
        ToGeometry { target, offset: _, extend: _, far: _ },
        ToPlane(f0),
        ToPoint(f0),
        AtOrigin,
        Amount(_),
        ThroughAll,
        Next,
        Last,
        Unread,
        Native(_),
    }
    struct LinearRun { direction, run }
    enum Locus {
        Point(f0),
        Centroid,
    }
    enum PathReference {
        Direction(f0),
        PlaneNormal,
    }
    enum PathRollControl { UpVector { vector, axis: _, flip: _ }, Free }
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

normalize_fields! {
    enum CompositeStage { Linear(f0), Circular(f0), Mirror(f0), Scale(f0), Native(_) }
    struct LinearLayout { first, second, seed_only: _ }
    struct CircularLayout { axis, angular, radial, orientation }
    struct MirrorLayout { plane, stitch_tolerance: _ }
    struct ScaleLayout { factor: _, count: _, center }
    struct PatternRun<Q> where Q { spacing, sides, seed: _, increments: _ }
    enum RunSides<Q> where Q {
        Reverse(f0),
        One,
        Against,
        Symmetric { count: _, extent: _ },
    }
    enum Spacing<Q> where Q {
        UpTo { reference, fill: _, offset: _, from },
        Pitch { count: _, pitch: _ },
        Span { count: _, span: _ },
        PitchSpan { pitch: _, span: _ },
        Fit { count: _ },
        List(_),
        Native(_),
    }
    enum Span<Q> where Q { Between { start, end }, Symmetric { amount: _, measure: _, limit } }
}
