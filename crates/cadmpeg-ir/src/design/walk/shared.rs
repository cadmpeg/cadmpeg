// SPDX-License-Identifier: Apache-2.0
//! The walk over the option types shared by several feature families (§6).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use super::{operand, ExpressionPlace, Visit, Walk};
use crate::design::ops::shared::{
    AxisLimits, Bounds, Cam, CamFollower, ChainLayout, ChainLink, ChainLinks, CircularLayout,
    CompositeStage, Coupling, DimensionRun, DimensionTable, Increment, InstanceOrientation, Joint,
    JointConnector, JointKind, JointOffset, Law, Limit, LinearLayout, LinearRun, Locus,
    MirrorLayout, PathAxisControl, PathPosition, PathReference, PathRollControl, PatternLayout,
    PatternRun, RadialDimension, RunSides, ScaleLayout, Spacing, Span, TableRow, UpToFill,
    WidthMode,
};

use crate::design::dimension::Bound;
use crate::design::units::ValueKind;

walk_fields! {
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
    struct Joint { connectors, kind, alignment: _, outside_articulation: _, native_options, source_settings }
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
        ConcentricLocked,
    }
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
    enum PatternLayout, nested {
        Linear(f0),
        Circular(f0),
        Path { path, run, orientation },
        Points { points, reference },
        Mirror(f0),
        Composite(f0),
        Scale(f0),
        Follow(f0),
        Chain(f0),
        Dimensions(f0),
        Table(f0),
        Native(_),
    }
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
    enum Spacing<Q> where Q: Bound {
        UpTo { fill => "Spacing::UpTo.fill", offset, reference, from },
        Pitch { count => "Spacing::Pitch.count", pitch => "Spacing::Pitch.pitch" },
        Span { count => "Spacing::Span.count", span => "Spacing::Span.span" },
        PitchSpan { pitch => "Spacing::PitchSpan.pitch", span => "Spacing::PitchSpan.span" },
        Fit { count => "Spacing::Fit.count" },
        List(f0 => ["Spacing::List"]),
        Native(_),
    }
    enum AxisLimits { Rotation { axis: _, limits, rest }, Translation { axis: _, limits, rest } }
    struct Bounds<Q> where Q: Bound { min, max }
    enum Coupling {
        Gear { ratio, radii },
        Belt { ratio, radii },
        RackPinion { ratio, pitch_radius },
        Screw { pitch },
        Linear { axes: _, ratio: _, offset: _ },
        Cam(f0),
        Native(_),
    }
    struct Cam { profile, follower, axis: _, tip, reversed: _, lift: _ }
    enum CamFollower { Knife, Roller { radius }, Flat, Unread }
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
    enum Law<Q> where Q: Bound {
        Curve(f0),
        Expression(f0 => (law_place::<Q>())),
        Constant(f0),
        Linear { start => "Law::Linear.start", end => "Law::Linear.end" },
        Native(_),
    }
}

fn law_place<Q: Bound>() -> ExpressionPlace<'static> {
    ExpressionPlace::Law(match Q::kind() {
        ValueKind::Quantity(quantity) => Some(quantity),
        ValueKind::Integer | ValueKind::Boolean | ValueKind::Text | ValueKind::Native(_) => None,
    })
}

impl<Q: Bound> Walk for Span<Q> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        match self {
            Self::Between { start, end } => {
                start.walk(ctx, visit)?;
                end.walk(ctx, visit)
            }
            Self::Symmetric {
                amount,
                measure: _,
                limit: Some(limit),
            } => {
                limit.walk(ctx, visit)?;
                amount.walk(ctx, visit)
            }
            Self::Symmetric {
                amount,
                measure: _,
                limit: None,
            } => operand(amount.as_ref(), "Span::Symmetric.amount", ctx, visit),
        }
    }
}

walk_mut_fields! {
    enum Span<Q> where Q: Bound { Between { start, end }, Symmetric { amount, measure: _, limit } }
}
