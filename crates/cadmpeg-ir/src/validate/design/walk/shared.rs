// SPDX-License-Identifier: Apache-2.0
//! The walk over the option types shared by several feature families (§6).

use cadmpeg_core::CodecError;

use crate::design::ops::shared::{
    AxisLimits, Bounds, ChainLayout, ChainLink, ChainLinks, CircularLayout, CompositeStage,
    Coupling, DimensionRun, DimensionTable, Increment, InstanceOrientation, Joint, JointConnector,
    JointKind, JointOffset, Law, Limit, LinearLayout, LinearRun, Locus, MirrorLayout,
    PathAxisControl, PathPosition, PathReference, PathRollControl, PatternLayout, PatternRun,
    RadialDimension, RunSides, ScaleLayout, Spacing, Span, TableRow, UpToFill, WidthMode,
};

use super::super::dimensions::Bound;
use super::{Collect, Walk};
use crate::design::units::ValueKind;

collect_fields! {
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
        Motion { offset, limits, axes, motion: _, drives: _ },
        Symmetric { plane },
        Width { mode, pair },
        Path { position, pitch_yaw, roll },
        Coupling { coupling, joints },
        Coincident { offset },
        Insert { offset },
        Distance { distance, limits },
        Angle { angle, limits },
        PointOnAxis { distance },
        Slot { position: _, lock_rotation },
        Concentric,
        Parallel,
        Perpendicular,
        Tangent { contact: _ },
        Native(_),
    }
}

impl<Q: Bound> Walk for Law<Q> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Curve(f0) => f0.walk(into),
            Self::Expression(f0) => {
                let quantity = match Q::kind() {
                    ValueKind::Quantity(quantity) => Some(quantity),
                    ValueKind::Integer
                    | ValueKind::Boolean
                    | ValueKind::Text
                    | ValueKind::Native(_) => None,
                };
                into.push_expression(super::ExpressionPlace::Law(quantity), f0);
                f0.walk(into)
            }
            Self::Constant(f0) => f0.walk(into),
            Self::Linear { start, end } => {
                into.operand(start.as_ref(), "Law::Linear.start")?;
                into.operand(end.as_ref(), "Law::Linear.end")?;
                Ok(())
            }
            Self::Native(_) => Ok(()),
        }
    }
}

collect_fields! {
    enum Limit<Q> where Q: Bound {
        ToGeometry { offset, extend, far, target },
        ToPlane(f0),
        ToPoint(f0),
        Amount(f0),
        AtOrigin,
        ThroughAll,
        Next,
        Last,
        Unread,
        Native(_),
    }
    struct LinearRun { direction, run }
    enum Locus { Point(f0), Centroid }
    enum PathReference { Direction(f0), PlaneNormal }
    enum PathRollControl { UpVector { flip, vector, axis: _ }, Free }
}

impl Walk for PatternLayout {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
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
            Self::Dimensions(f0) => f0.walk(into),
            Self::Table(f0) => f0.walk(into),
            Self::Native(_) => Ok(()),
        }
    }
}

collect_fields! {
    enum CompositeStage { Linear(f0), Circular(f0), Mirror(f0), Scale(f0), Native(_) }
    struct LinearLayout { seed_only, first, second }
    struct CircularLayout { axis, angular, radial, orientation }
    struct MirrorLayout { stitch_tolerance, plane }
    struct ScaleLayout { factor => "ScaleLayout.factor", count => "ScaleLayout.count", center }
    struct PatternRun<Q> where Q: Bound { seed, increments, spacing, sides }
    enum RunSides<Q> where Q: Bound {
        Reverse(f0),
        One,
        Against,
        Symmetric { count: _, extent: _ },
    }
}

impl<Q: Bound> Walk for Spacing<Q> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::UpTo {
                reference,
                fill,
                offset,
                from,
            } => {
                into.operand(fill.as_ref(), "Spacing::UpTo.fill")?;
                offset.walk(into)?;
                reference.walk(into)?;
                from.walk(into)?;
                Ok(())
            }
            Self::Pitch { count, pitch } => {
                into.operand(count.as_ref(), "Spacing::Pitch.count")?;
                into.operand(pitch.as_ref(), "Spacing::Pitch.pitch")?;
                Ok(())
            }
            Self::Span { count, span } => {
                into.operand(count.as_ref(), "Spacing::Span.count")?;
                into.operand(span.as_ref(), "Spacing::Span.span")?;
                Ok(())
            }
            Self::PitchSpan { pitch, span } => {
                into.operand(pitch.as_ref(), "Spacing::PitchSpan.pitch")?;
                into.operand(span.as_ref(), "Spacing::PitchSpan.span")?;
                Ok(())
            }
            Self::Fit { count } => into.operand(count.as_ref(), "Spacing::Fit.count"),
            Self::List(f0) => f0
                .iter()
                .try_for_each(|entry| into.operand(entry.as_ref(), "Spacing::List")),
            Self::Native(_) => Ok(()),
        }
    }
}

impl<Q: Bound> Walk for Span<Q> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Between { start, end } => {
                start.walk(into)?;
                end.walk(into)?;
                Ok(())
            }
            Self::Symmetric {
                amount,
                measure: _,
                limit,
            } => {
                if let Some(limit) = limit {
                    limit.walk(into)?;
                    amount.walk(into)?;
                    Ok(())
                } else {
                    into.operand(amount.as_ref(), "Span::Symmetric.amount")
                }
            }
        }
    }
}

collect_fields! {
    enum AxisLimits { Rotation { axis: _, limits, rest }, Translation { axis: _, limits, rest } }
    struct Bounds<Q> where Q: Bound { min, max }
    enum Coupling {
        Gear { ratio, radii },
        Belt { ratio, radii },
        RackPinion { ratio, pitch_radius },
        Screw { pitch },
        Native(_),
    }
    struct DimensionRun { count => "DimensionRun.count", increments }
    struct DimensionTable { parameters, rows }
    struct Increment { parameter, step => "Increment.step" }
    struct JointOffset { x, y, z, angle }
    enum PathAxisControl { FollowPath { axis: _, flip }, Free }
    enum PathPosition {
        Distance { distance => "PathPosition::Distance.distance", from_end },
        Percent { fraction => "PathPosition::Percent.fraction", from_end },
        Free,
    }
    enum RadialDimension<Q> where Q: Bound { Radius(f0), Diameter(f0) }
    struct TableRow { instance: _, values }
    enum UpToFill<Q> where Q: Bound { Count(f0), Pitch(f0) }
    enum WidthMode {
        Gap { distance => "WidthMode::Gap.distance", from: _ },
        Centered,
        Free,
        Native(_),
    }
}
