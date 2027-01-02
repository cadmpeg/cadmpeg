// SPDX-License-Identifier: Apache-2.0
//! The keypoint selector of an extreme point of an arc or a circle
//! (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::PI;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Operand, Planar, PlanarCurve, SketchRelation};
use cadmpeg_ir::design::sketch_measure::Straight;
use cadmpeg_ir::design::stated_relation::CurvePoint;
use cadmpeg_ir::numeric::planar::segment::{angle_in_sweep, counterclockwise_sweep};

use super::operands::{Form, PointPair};
use super::{
    constraint_id_indexed, projected, MemberOutcome, PointKind, RelationCtx, EPS_DIR,
    EPS_POINT_FIT_MM, SEL_CENTER, UNDECIDED,
};
use crate::psm::Object;

const SEL_EXTREME: u32 = 0x100;

pub(super) const OTHER_AXIS: &str =
    "distance to an extreme point is not along the axis of its centre";
pub(super) const OTHER_VALUE: &str = "value is not the distance to the centre of the extreme point";
const NOT_SHARED: &str = "saved geometry does not give one extreme point at the shared point";
const OFF_ARC: &str = "extreme point is not on the arc";

/// Whether `selector` names an extreme point of the arc or circle `entity`, a
/// curve of the sketch or of a topology proxy.
pub(super) fn selects(rctx: &RelationCtx<'_, '_>, entity: u32, selector: u32) -> bool {
    let round =
        |curve: &PlanarCurve| matches!(curve, PlanarCurve::Arc { .. } | PlanarCurve::Circle { .. });
    selector == SEL_EXTREME
        && match rctx.sketch.curves.get(&entity) {
            Some((_, curve)) => round(curve),
            None => projected::embedded_curve(rctx, entity).is_some_and(|curve| round(&curve)),
        }
}

/// The selector of the point that a distance to `selector` states: the centre
/// for an extreme point, and else the selected point.
pub(super) fn stated_selector(rctx: &RelationCtx<'_, '_>, entity: u32, selector: u32) -> u32 {
    if selects(rctx, entity, selector) {
        SEL_CENTER
    } else {
        selector
    }
}

/// The sketch axis along which the distance from `line` runs.
pub(super) fn normal_axis(line: Straight) -> Option<DistanceAxis<Planar>> {
    if line.direction.y.abs() <= EPS_DIR {
        Some(DistanceAxis::Vertical)
    } else if line.direction.x.abs() <= EPS_DIR {
        Some(DistanceAxis::Horizontal)
    } else {
        None
    }
}

pub(super) fn count(rctx: &mut RelationCtx<'_, '_>) -> Result<(), CodecError> {
    rctx.out.assumed_extremes = rctx
        .out
        .assumed_extremes
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("assumed extreme point count overflows"))?;
    Ok(())
}

/// Reads a shared point at an extreme point in the x direction: the other point
/// is on the curve and has the height of its centre. `None` where the pair
/// selects no such point of a sketch curve or no other point.
pub(super) fn project_shared(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    pair: &PointPair,
) -> Result<Option<MemberOutcome>, CodecError> {
    if pair.form != Form::Full {
        return Ok(None);
    }
    let [first, second] = pair.points;
    let (member, other) = match [first, second].map(|(id, selector)| selects(rctx, id, selector)) {
        [true, false] => (first.0, second),
        [false, true] => (second.0, first),
        _ => return Ok(None),
    };
    let Some((curve_id, curve)) = rctx.sketch.curves.get(&member) else {
        return Ok(None);
    };
    let (center, radius, sweep) = match curve {
        PlanarCurve::Circle { center, radius } => (center.get(), radius.get(), None),
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => (center.get(), radius.get(), Some((start.get(), end.get()))),
        _ => return Ok(None),
    };
    let Some(plan) = rctx.keypoints.plan(rctx.sketch, other.0, other.1) else {
        return Ok(None);
    };
    let Some((u, v)) = rctx.keypoints.coords(&plan) else {
        return Ok(Some(MemberOutcome::Unread(UNDECIDED)));
    };
    let at_extreme = |x: f64| (center.u + x - u).hypot(center.v - v) <= EPS_POINT_FIT_MM;
    let angle = match (at_extreme(radius), at_extreme(-radius)) {
        (true, false) => 0.0,
        (false, true) => PI,
        _ => return Ok(Some(MemberOutcome::Unread(NOT_SHARED))),
    };
    let on_arc = sweep.is_none_or(|(start, end)| {
        let end = start + counterclockwise_sweep(start, end);
        angle_in_sweep(angle, start, end, EPS_POINT_FIT_MM / radius)
    });
    if !on_arc {
        return Ok(Some(MemberOutcome::Unread(OFF_ARC)));
    }
    let Some(center) =
        rctx.keypoints
            .plan_canonical(rctx.sketch, member, PointKind::Curve(CurvePoint::Center))
    else {
        return Ok(None);
    };
    let curve = Operand::Entity(curve_id.clone());
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
    let center = rctx.keypoints.realize(rctx.ctx, center, rctx.out)?;
    let on_curve = SketchRelation::Coincident {
        a: Operand::Entity(point.clone()),
        b: curve,
    };
    let level = SketchRelation::Horizontal {
        a: Operand::Entity(point),
        b: Some(Operand::Entity(center)),
    };
    for (relation, index) in [(on_curve, 0_u32), (level, 1_u32)] {
        rctx.emit(
            constraint_id_indexed(rctx.source_profile, object.id, index),
            "project Solid Edge sketch extreme point constraint",
            relation,
        )?;
    }
    count(rctx)?;
    Ok(Some(MemberOutcome::Emitted))
}
