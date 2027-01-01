// SPDX-License-Identifier: Apache-2.0
//! Sketch relations to a projected curve (`docs/formats/solidedge.md` §5.5).
//!
//! A `CLSID_JMTopologyProxy` operand holds its curve in the coordinates of the
//! sketch. A relation between a sketch curve and that curve is stated when the
//! saved geometry has it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::{Operand, Planar, PlanarCurve, SketchRelation};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};
use cadmpeg_ir::geometry::InlineCurve;

use super::super::KEYPOINT_CLASS;
use super::dimensions::{self, SavedGeometry};
use super::geometric::{
    self, COLINEAR_CLASS, CONCENTRIC_CLASS, EPS_TAN_MM, EQUAL_CLASS, FILLET_CLASS,
    FILLET_OLDER_CLASS, FIX_CLASS, HORIZ_CLASS, LINK_2D_CLASS, LINK_CLASS, OFFSET_CLASS,
    PARALLEL_CLASS, PERPENDICULAR_CLASS, SYMMETRIC_CLASS, TANGENT_CLASS, VERT_CLASS,
};
use super::operands::{self, CurvePair, Form, Operands, PointOnCurve, PointPair};
use super::origin_proxy::{self, Embedded, ProjectedCurve2d};
use super::{
    build_point_relation, constraint_id, lies_on_curve, meets_curve, points_fit, MemberOutcome,
    PointRelationKind, RelationCtx, SketchContext, ALIGN_HZ_CLASS, ALIGN_VT_CLASS,
    EPS_POINT_FIT_MM, INTERSECT_CLASS, POINT_ON_CLASS, UNDECIDED,
};
use crate::layout::{
    align_2d, fillet_cns_2d, fix_2d, intersect_2d, keypoint_2d, link_cns_2d, link_cns_2d_long,
    numbered_align_2d, numbered_point_on_2d, numbered_point_on_2d_padded, numbered_points_2d,
    numbered_points_2d_padded, offset_cns_2d_entry, orientation_2d, pair_relation_2d,
    plain_orientation_2d, plain_orientation_2d_marked, plain_pair_2d, point_on_2d, symmetric_2d,
};
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, Object, TypeTable};

/// The operands of a shared-point or alignment record of 26 or 30 bytes.
const NUMBERED_POINTS: &[usize] = &[numbered_points_2d::FIRST, numbered_points_2d::SECOND];
/// The operands of a point-on-curve record of 22 or 26 bytes.
const NUMBERED_POINT_ON: &[usize] = &[
    numbered_point_on_2d::POINT_OWNER,
    numbered_point_on_2d::CURVE,
];
const PAIR: &[usize] = &[pair_relation_2d::FIRST, pair_relation_2d::SECOND];

/// A projected curve and the operand that states it.
pub(super) struct Projected {
    pub(super) curve: PlanarCurve,
    pub(super) operand: Operand<Planar>,
    pub(super) older_tag: bool,
    /// Whether the proxy is of a reference plane, also when the plane does not
    /// resolve. The ends of its line then have no meaning.
    pub(super) plane: bool,
}

pub(super) fn embedded(rctx: &RelationCtx<'_, '_>, proxy: u32) -> Option<Embedded> {
    let object = rctx
        .cluster
        .object_of_class(rctx.types, proxy, PROXY_CLASS)?;
    origin_proxy::embedded(object.bytes)
}

/// The projected curve of the topology proxy `proxy`.
pub(super) fn embedded_curve(rctx: &RelationCtx<'_, '_>, proxy: u32) -> Option<PlanarCurve> {
    let curve = embedded(rctx, proxy)?.curve;
    Some(origin_proxy::curve_operand(&rctx.sketch.frame, curve)?.curve)
}

/// The reference plane of `proxy` seen edge-on, where `curve` lies on it.
fn plane_operand(
    rctx: &RelationCtx<'_, '_>,
    proxy: u32,
    curve: &PlanarCurve,
) -> Option<Operand<Planar>> {
    let PlanarCurve::Line { start, end } = curve else {
        return None;
    };
    let (start, end) = (start.get(), end.get());
    let ends = [(start.u, start.v), (end.u, end.v)];
    let plane = origin_proxy::resolve_ref_plane_line(
        rctx.cluster,
        rctx.types,
        rctx.listed_index,
        rctx.sketch.user_object,
        &rctx.sketch.frame,
        proxy,
    )?;
    let on_plane = plane.line_parallel(ends[0], ends[1])
        && ends
            .iter()
            .all(|&end| plane.signed_distance(end).abs() <= EPS_POINT_FIT_MM);
    on_plane.then_some(plane.operand)
}

/// The curve of the topology proxy `proxy` and the operand that states it: the
/// reference plane it names, or a native selection with the curve as witness.
pub(super) fn resolve(rctx: &RelationCtx<'_, '_>, proxy: u32) -> Option<Projected> {
    let Embedded {
        curve,
        older_tag,
        plane,
    } = embedded(rctx, proxy)?;
    let projected = origin_proxy::curve_operand(&rctx.sketch.frame, curve)?;
    let operand = plane_operand(rctx, proxy, &projected.curve)
        .unwrap_or_else(|| Operand::Model(Box::new(projected.source)));
    Some(Projected {
        plane,
        operand,
        curve: projected.curve,
        older_tag,
    })
}

/// The curve `id` of the sketch, or the curve of the topology proxy `id`.
fn curve_or_projected(rctx: &RelationCtx<'_, '_>, id: u32) -> Option<Projected> {
    let Some((entity, curve)) = rctx.sketch.curves.get(&id) else {
        return resolve(rctx, id);
    };
    Some(Projected {
        curve: curve.clone(),
        operand: Operand::Entity(entity.clone()),
        older_tag: false,
        plane: false,
    })
}

/// Reads a relation of `class` that has a topology proxy as an operand. `None`
/// leaves the proxy operand unread.
pub(super) fn project_member(
    rctx: &mut RelationCtx<'_, '_>,
    class: &str,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let bytes = object.bytes;
    if record_forms(class).is_none_or(|forms| forms.iter().all(|(len, _)| *len != bytes.len())) {
        return Ok(None);
    }
    match class {
        KEYPOINT_CLASS => {
            let pair = operands::keypoint(rctx, bytes);
            project_points(rctx, object.id, pair, PointRelationKind::Coincident)
        }
        ALIGN_HZ_CLASS => {
            let pair = operands::align(rctx, bytes);
            project_points(rctx, object.id, pair, PointRelationKind::Horizontal)
        }
        ALIGN_VT_CLASS => {
            let pair = operands::align(rctx, bytes);
            project_points(rctx, object.id, pair, PointRelationKind::Vertical)
        }
        POINT_ON_CLASS => project_point_on(rctx, object),
        INTERSECT_CLASS => project_intersect(rctx, object),
        PARALLEL_CLASS | PERPENDICULAR_CLASS | TANGENT_CLASS | COLINEAR_CLASS
        | CONCENTRIC_CLASS | EQUAL_CLASS => project_pair(rctx, class, object),
        SYMMETRIC_CLASS => project_symmetric(rctx, object),
        FILLET_CLASS | FILLET_OLDER_CLASS => project_fillet(rctx, object),
        _ => Ok(None),
    }
}

fn emit(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    older_tag: bool,
    relation: SketchRelation<Planar>,
) -> Result<Option<MemberOutcome>, CodecError> {
    rctx.emit(
        constraint_id(rctx.source_profile, member),
        "project Solid Edge sketch relation to a projected curve",
        relation,
    )?;
    count_tag(rctx, older_tag)?;
    Ok(Some(MemberOutcome::Emitted))
}

/// Counts a relation that uses a proxy with the tag of an older save.
pub(super) fn count_tag(rctx: &mut RelationCtx<'_, '_>, older_tag: bool) -> Result<(), CodecError> {
    if older_tag {
        rctx.out.assumed_proxy_tags = rctx
            .out
            .assumed_proxy_tags
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("assumed proxy tag count overflows"))?;
    }
    Ok(())
}

/// Counts a relation that uses a projected curve in a place where that use is
/// an assumption (§5.5).
pub(super) fn count_operand(rctx: &mut RelationCtx<'_, '_>) -> Result<(), CodecError> {
    rctx.out.assumed_projected_operands = rctx
        .out
        .assumed_projected_operands
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("assumed projected operand count overflows"))?;
    Ok(())
}

/// Counts a relation of which `operand` is the spline of a topology proxy. The
/// spline is read as polynomial (§5.2).
pub(super) fn count_spline(
    rctx: &mut RelationCtx<'_, '_>,
    operand: &Operand<Planar>,
) -> Result<(), CodecError> {
    let Operand::Model(selection) = operand else {
        return Ok(());
    };
    let Picks::Named(picks) = &selection.picks else {
        return Ok(());
    };
    let is_spline = picks
        .as_slice()
        .iter()
        .filter_map(|pick| pick.witness.as_ref())
        .flat_map(|witness| &witness.curves)
        .any(|curve| matches!(curve, InlineCurve::Nurbs(_)));
    if is_spline {
        rctx.out.polynomial_operands = rctx
            .out
            .polynomial_operands
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("projected spline count overflows"))?;
    }
    Ok(())
}

fn fits(residual: Residual, slack: f64) -> bool {
    residual.holds() || residual.off() <= slack
}

/// Whether `point` is on `curve` or on the extension of a line or a circle.
/// `None` where the saved geometry does not decide it: the point that a record of
/// the current length places off a spline can be on the extension of the spline.
fn lies_on(point: (f64, f64), curve: &PlanarCurve, form: Form) -> Option<bool> {
    if matches!(curve, PlanarCurve::Nurbs(_)) {
        let on_spline = lies_on_curve(Some(point), curve);
        return (on_spline || form == Form::Short).then_some(on_spline);
    }
    Shape::of_planar(curve)
        .and_then(|curve| Shape::point([point.0, point.1]).meets(curve, &SavedGeometry))
        .map(|residual| fits(residual, EPS_POINT_FIT_MM))
}

/// The operands of a relation in their stored order.
fn ordered<T>(proxy_first: bool, proxy: T, curve: T) -> (T, T) {
    if proxy_first {
        (proxy, curve)
    } else {
        (curve, proxy)
    }
}

/// A point of a sketch curve and a point of a projected curve.
fn project_points(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    pair: Operands<PointPair>,
    kind: PointRelationKind,
) -> Result<Option<MemberOutcome>, CodecError> {
    let PointPair {
        points: [first, second],
        form,
    } = match pair {
        Ok(pair) => pair,
        Err(reason) => return Ok(Some(MemberOutcome::Unread(reason))),
    };
    let sketch = rctx.sketch;
    let (curve, proxy, proxy_first) = match (
        sketch.curves.contains_key(&first.0),
        sketch.curves.contains_key(&second.0),
    ) {
        (true, false) => (first, second, false),
        (false, true) => (second, first, true),
        _ => return Ok(None),
    };
    let Some(Embedded {
        curve: projected,
        older_tag,
        ..
    }) = embedded(rctx, proxy.0)
    else {
        return Ok(None);
    };
    let is_line = matches!(projected, ProjectedCurve2d::Line { .. });
    let Some(target) = origin_proxy::point_operand(&sketch.frame, projected, proxy.1) else {
        return Ok(None);
    };
    let Some(plan) = rctx.keypoints.plan(sketch, curve.0, curve.1) else {
        return Ok(Some(MemberOutcome::Unread("unsupported keypoint selector")));
    };
    let Some((u, v)) = rctx.keypoints.coords(&plan) else {
        return Ok(None);
    };
    if !points_fit(kind, (u - target.u, v - target.v)) {
        return Ok(Some(MemberOutcome::Disagrees(
            "the saved points do not have the relation",
        )));
    }
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
    count_spline(rctx, &target.operand)?;
    let (a, b) = ordered(proxy_first, target.operand, Operand::Entity(point));
    if form == Form::Short && !is_line {
        count_operand(rctx)?;
    }
    emit(rctx, member, older_tag, build_point_relation(kind, a, b))
}

/// A point of a sketch curve that lies on a projected curve or its extension.
fn project_point_on(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let PointOnCurve {
        owner,
        selector,
        curve: proxy,
        form,
    } = match operands::point_on(rctx, object.bytes) {
        Ok(operands) => operands,
        Err(reason) => return Ok(Some(MemberOutcome::Unread(reason))),
    };
    let Some(plan) = rctx.keypoints.plan(rctx.sketch, owner, selector) else {
        return project_owner_on(rctx, object.id, (owner, selector), proxy, form);
    };
    let Some(target) = resolve(rctx, proxy) else {
        return Ok(None);
    };
    let Some(on_curve) = rctx
        .keypoints
        .coords(&plan)
        .and_then(|point| lies_on(point, &target.curve, form))
    else {
        return Ok(None);
    };
    if !on_curve {
        return Ok(Some(MemberOutcome::Disagrees(
            "the saved point is not on the curve",
        )));
    }
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
    if matches!(target.curve, PlanarCurve::Nurbs(_)) {
        count_spline(rctx, &target.operand)?;
        count_operand(rctx)?;
    }
    emit(
        rctx,
        object.id,
        target.older_tag,
        SketchRelation::Coincident {
            a: Operand::Entity(point),
            b: target.operand,
        },
    )
}

/// A point of the projected curve of `proxy` that lies on the sketch curve
/// `curve` or its extension.
fn project_owner_on(
    rctx: &mut RelationCtx<'_, '_>,
    member: u32,
    (proxy, selector): (u32, u32),
    curve: u32,
    form: Form,
) -> Result<Option<MemberOutcome>, CodecError> {
    let Some((id, saved)) = rctx.sketch.curves.get(&curve) else {
        return Ok(None);
    };
    let Some(Embedded {
        curve: projected,
        older_tag,
        ..
    }) = embedded(rctx, proxy)
    else {
        return Ok(None);
    };
    let Some(target) = origin_proxy::point_operand(&rctx.sketch.frame, projected, selector) else {
        return Ok(None);
    };
    let residual = Shape::of_planar(saved)
        .and_then(|curve| Shape::point([target.u, target.v]).meets(curve, &SavedGeometry));
    let on_curve = match (residual, form) {
        (Some(residual), _) => fits(residual, EPS_POINT_FIT_MM),
        (None, Form::Short) => lies_on_curve(Some((target.u, target.v)), saved),
        (None, Form::Full) => return Ok(None),
    };
    if !on_curve {
        return Ok(Some(MemberOutcome::Disagrees(
            "the saved point is not on the curve",
        )));
    }
    count_spline(rctx, &target.operand)?;
    let relation = SketchRelation::Coincident {
        a: target.operand,
        b: Operand::Entity(id.clone()),
    };
    count_operand(rctx)?;
    emit(rctx, member, older_tag, relation)
}

/// A point of a sketch curve at the intersection of two curves, of which one or
/// both are projected.
fn project_intersect(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let (Some(owner), Some(first), Some(second), Some(selector)) = (
        View::u32_le_at(object.bytes, intersect_2d::TARGET),
        View::u32_le_at(object.bytes, intersect_2d::FIRST_CURVE),
        View::u32_le_at(object.bytes, intersect_2d::SECOND_CURVE),
        View::u32_le_at(object.bytes, intersect_2d::TARGET_SELECTOR),
    ) else {
        return Ok(None);
    };
    let Some(plan) = rctx.keypoints.plan(rctx.sketch, owner, selector) else {
        return Ok(None);
    };
    let (Some(at), Some(first), Some(second)) = (
        rctx.keypoints.coords(&plan),
        curve_or_projected(rctx, first),
        curve_or_projected(rctx, second),
    ) else {
        return Ok(None);
    };
    for curve in [&first.curve, &second.curve] {
        let Some(on_curve) = lies_on(at, curve, Form::Full) else {
            return Ok(None);
        };
        if !on_curve {
            return Ok(Some(MemberOutcome::Disagrees(
                "the saved point is not on both curves",
            )));
        }
    }
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
    let older_tag = first.older_tag || second.older_tag;
    for operand in [&first.operand, &second.operand] {
        count_spline(rctx, operand)?;
    }
    for (curve, index) in [(first.operand, 0_u32), (second.operand, 1_u32)] {
        rctx.emit(
            super::constraint_id_indexed(rctx.source_profile, object.id, index),
            "project Solid Edge sketch intersection with a projected curve",
            SketchRelation::Coincident {
                a: Operand::Entity(point.clone()),
                b: curve,
            },
        )?;
    }
    count_operand(rctx)?;
    count_tag(rctx, older_tag)?;
    Ok(Some(MemberOutcome::Emitted))
}

/// A sketch curve and a projected curve that have the pair relation of `class`.
fn project_pair(
    rctx: &mut RelationCtx<'_, '_>,
    class: &str,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let CurvePair {
        first,
        second,
        form,
    } = match operands::curve_pair(rctx, class, object.bytes) {
        Ok(operands) => operands,
        Err(reason) => return Ok(Some(MemberOutcome::Unread(reason))),
    };
    let curves = &rctx.sketch.curves;
    let ((id, saved), proxy, proxy_first) = match (curves.get(&first), curves.get(&second)) {
        (Some(curve), None) => (curve, second, false),
        (None, Some(curve)) => (curve, first, true),
        _ => return Ok(None),
    };
    let Some(target) = resolve(rctx, proxy) else {
        return Ok(None);
    };
    let hole = if form == Form::Full && class == PERPENDICULAR_CLASS {
        geometric::hole_center(rctx, if proxy_first { second } else { first })
    } else {
        None
    };
    if let (Some(center), PlanarCurve::Line { .. }) = (hole, &target.curve) {
        return match meets_curve(Some(center), &target.curve) {
            Some(true) => {
                let relation = SketchRelation::Coincident {
                    a: Operand::Entity(id.clone()),
                    b: target.operand,
                };
                emit(rctx, object.id, target.older_tag, relation)
            }
            Some(false) => Ok(Some(MemberOutcome::Disagrees(geometric::HOLE_OFF_LINE))),
            None => Ok(Some(MemberOutcome::Unread(UNDECIDED))),
        };
    }
    if form == Form::Short && class == TANGENT_CLASS && !target.plane {
        let decided = Shape::of_planar(saved)
            .zip(Shape::of_planar(&target.curve))
            .is_some_and(|(a, b)| a.tangent(b, &SavedGeometry).is_some());
        if !decided {
            return match geometric::tangent_at_shared_end(saved, &target.curve) {
                Some(true) => {
                    count_spline(rctx, &target.operand)?;
                    let (a, b) = ordered(proxy_first, target.operand, Operand::Entity(id.clone()));
                    let relation = SketchRelation::Tangent {
                        a,
                        b,
                        contact: None,
                    };
                    emit(rctx, object.id, target.older_tag, relation)
                }
                Some(false) => Ok(Some(MemberOutcome::Disagrees(
                    "the saved curves do not have the relation",
                ))),
                None => Ok(Some(MemberOutcome::Unread(UNDECIDED))),
            };
        }
    }
    let (Some(saved), Some(projected)) = (Shape::of_planar(saved), Shape::of_planar(&target.curve))
    else {
        return Ok(Some(MemberOutcome::Unread("unsupported operand type")));
    };
    if class == EQUAL_CLASS && target.plane {
        return Ok(Some(MemberOutcome::Unread("unsupported operand type")));
    }
    let (a, b) = ordered(proxy_first, target.operand, Operand::Entity(id.clone()));
    let (relation, slack) = match class {
        PARALLEL_CLASS => (SketchRelation::Parallel { a, b }, 0.0),
        PERPENDICULAR_CLASS => (SketchRelation::Perpendicular { a, b }, 0.0),
        TANGENT_CLASS => (
            SketchRelation::Tangent {
                a,
                b,
                contact: None,
            },
            EPS_TAN_MM,
        ),
        COLINEAR_CLASS => (SketchRelation::Collinear { a, b }, 0.0),
        CONCENTRIC_CLASS => (SketchRelation::Concentric { a, b }, 0.0),
        EQUAL_CLASS => (
            SketchRelation::Equal {
                members: vec![a, b],
            },
            0.0,
        ),
        _ => return Ok(None),
    };
    let (residual, slack) = match (&relation, saved, projected) {
        (
            SketchRelation::Perpendicular { .. },
            line @ Shape::Line(_),
            Shape::Circle { center, .. },
        )
        | (
            SketchRelation::Perpendicular { .. },
            Shape::Circle { center, .. },
            line @ Shape::Line(_),
        ) => (
            Shape::Point(center).meets(line, &SavedGeometry),
            EPS_POINT_FIT_MM,
        ),
        _ => {
            let shape = |operand: &Operand<Planar>| {
                Some(if matches!(operand, Operand::Entity(_)) {
                    saved
                } else {
                    projected
                })
            };
            (relation.residual(shape, None, &SavedGeometry), slack)
        }
    };
    let Some(residual) = residual else {
        return Ok(Some(MemberOutcome::Unread("unsupported operand type")));
    };
    if !fits(residual, slack) {
        return Ok(Some(MemberOutcome::Disagrees(
            "the saved curves do not have the relation",
        )));
    }
    if matches!(class, COLINEAR_CLASS | CONCENTRIC_CLASS | EQUAL_CLASS) {
        count_operand(rctx)?;
    }
    emit(rctx, object.id, target.older_tag, relation)
}

/// Two curves that are mirror images in a line. The line or one or both of the
/// curves are projected.
fn project_symmetric(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let (Some(axis), Some(first), Some(second), Some(selector)) = (
        View::u32_le_at(object.bytes, symmetric_2d::AXIS),
        View::u32_le_at(object.bytes, symmetric_2d::FIRST),
        View::u32_le_at(object.bytes, symmetric_2d::SECOND),
        View::u32_le_at(object.bytes, symmetric_2d::SELECTOR),
    ) else {
        return Ok(None);
    };
    let in_sketch = [axis, first, second].map(|id| rctx.sketch.curves.contains_key(&id));
    if in_sketch == [false; 3] {
        return Ok(None);
    }
    let (Some(about), Some(a), Some(b)) = (
        curve_or_projected(rctx, axis),
        curve_or_projected(rctx, first),
        curve_or_projected(rctx, second),
    ) else {
        return Ok(None);
    };
    if a.plane || b.plane {
        return Ok(Some(MemberOutcome::Unread("unsupported operand type")));
    }
    let mirrored = geometric::symmetric_operands(selector, &a.curve, &b.curve)
        .and_then(|()| geometric::symmetric_curves(&about.curve, &a.curve, &b.curve));
    match mirrored {
        Ok(true) => {
            let [_, first_in_sketch, second_in_sketch] = in_sketch;
            if !(first_in_sketch && second_in_sketch) {
                count_operand(rctx)?;
            }
            emit(
                rctx,
                object.id,
                about.older_tag || a.older_tag || b.older_tag,
                SketchRelation::Symmetric {
                    a: a.operand,
                    b: b.operand,
                    about: about.operand,
                },
            )
        }
        Ok(false) => Ok(Some(MemberOutcome::Disagrees(
            "operands are not symmetric about axis",
        ))),
        Err(reason) => Ok(Some(MemberOutcome::Unread(reason))),
    }
}

/// A fillet arc of the sketch between two curves, of which one or both are
/// projected.
fn project_fillet(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let (Some(first), Some(arc), Some(second)) = (
        View::u32_le_at(object.bytes, fillet_cns_2d::FIRST),
        View::u32_le_at(object.bytes, fillet_cns_2d::ARC),
        View::u32_le_at(object.bytes, fillet_cns_2d::SECOND),
    ) else {
        return Ok(None);
    };
    let Some((arc_id, arc_curve)) = rctx.sketch.curves.get(&arc) else {
        return Ok(None);
    };
    let (Some(a), Some(b)) = (
        curve_or_projected(rctx, first),
        curve_or_projected(rctx, second),
    ) else {
        return Ok(None);
    };
    for curve in [&a.curve, &b.curve] {
        match geometric::tangent_error(curve, arc_curve) {
            Ok(error) if error <= EPS_TAN_MM => {}
            Ok(_) => {
                return Ok(Some(MemberOutcome::Disagrees(
                    "fillet arc is not tangent to neighbor",
                )));
            }
            Err(reason) => return Ok(Some(MemberOutcome::Unread(reason))),
        }
    }
    let contacts = [
        geometric::end_contact(rctx, (first, &a.curve), (arc, arc_curve))?,
        geometric::end_contact(rctx, (arc, arc_curve), (second, &b.curve))?,
    ];
    let older_tag = a.older_tag || b.older_tag;
    let arc_operand = || Operand::Entity(arc_id.clone());
    let pairs = [(a.operand, arc_operand()), (arc_operand(), b.operand)];
    for (((a, b), contact), index) in pairs.into_iter().zip(contacts).zip(0_u32..) {
        rctx.emit(
            super::constraint_id_indexed(rctx.source_profile, object.id, index),
            "project Solid Edge sketch fillet at a projected curve",
            SketchRelation::Tangent { a, b, contact },
        )?;
    }
    count_operand(rctx)?;
    count_tag(rctx, older_tag)?;
    Ok(Some(MemberOutcome::Emitted))
}

/// The topology proxies that the member lists of `sketch` name.
pub(super) fn listed_proxies(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    sketch: &SketchContext,
) -> BTreeSet<u32> {
    sketch
        .members
        .iter()
        .map(|&(_, member)| member)
        .filter(|&member| {
            cluster
                .object_of_class(types, member, PROXY_CLASS)
                .is_some()
        })
        .collect()
}

/// A record length and the offsets of the operands in a record of that length.
type RecordForm = (usize, &'static [usize]);

/// The current and the shorter record forms of the relations of `class`.
fn record_forms(class: &str) -> Option<&'static [RecordForm]> {
    let forms: &'static [RecordForm] = match class {
        KEYPOINT_CLASS => &[
            (keypoint_2d::LEN, &[keypoint_2d::FIRST, keypoint_2d::SECOND]),
            (numbered_points_2d::LEN, NUMBERED_POINTS),
            (numbered_points_2d_padded::LEN, NUMBERED_POINTS),
        ],
        POINT_ON_CLASS => &[
            (
                point_on_2d::LEN,
                &[point_on_2d::POINT_OWNER, point_on_2d::CURVE],
            ),
            (numbered_point_on_2d::LEN, NUMBERED_POINT_ON),
            (numbered_point_on_2d_padded::LEN, NUMBERED_POINT_ON),
        ],
        ALIGN_HZ_CLASS | ALIGN_VT_CLASS => &[
            (align_2d::LEN, &[align_2d::FIRST, align_2d::SECOND]),
            (
                numbered_align_2d::LEN,
                &[numbered_align_2d::FIRST, numbered_align_2d::SECOND],
            ),
            (numbered_points_2d::LEN, NUMBERED_POINTS),
            (numbered_points_2d_padded::LEN, NUMBERED_POINTS),
        ],
        INTERSECT_CLASS => &[(
            intersect_2d::LEN,
            &[
                intersect_2d::TARGET,
                intersect_2d::FIRST_CURVE,
                intersect_2d::SECOND_CURVE,
            ],
        )],
        HORIZ_CLASS | VERT_CLASS => &[
            (
                orientation_2d::LEN,
                &[orientation_2d::ENTITY, orientation_2d::REF_ENTITY],
            ),
            (plain_orientation_2d::LEN, &[plain_orientation_2d::ENTITY]),
            (
                plain_orientation_2d_marked::LEN,
                &[plain_orientation_2d_marked::ENTITY],
            ),
        ],
        PERPENDICULAR_CLASS | TANGENT_CLASS | EQUAL_CLASS | PARALLEL_CLASS => &[
            (pair_relation_2d::LEN, PAIR),
            (
                plain_pair_2d::LEN,
                &[plain_pair_2d::FIRST, plain_pair_2d::SECOND],
            ),
        ],
        CONCENTRIC_CLASS | COLINEAR_CLASS => &[(pair_relation_2d::LEN, PAIR)],
        FIX_CLASS => &[(fix_2d::LEN, &[fix_2d::ENTITY])],
        SYMMETRIC_CLASS => &[(
            symmetric_2d::LEN,
            &[
                symmetric_2d::AXIS,
                symmetric_2d::FIRST,
                symmetric_2d::SECOND,
            ],
        )],
        FILLET_CLASS | FILLET_OLDER_CLASS => &[(
            fillet_cns_2d::LEN,
            &[
                fillet_cns_2d::FIRST,
                fillet_cns_2d::ARC,
                fillet_cns_2d::SECOND,
            ],
        )],
        _ => return None,
    };
    Some(forms)
}

/// The objects that a relation or a dimension of `class` names as operands.
pub(super) fn operand_ids(rctx: &RelationCtx<'_, '_>, class: &str, bytes: &[u8]) -> Vec<u32> {
    if class == OFFSET_CLASS {
        return offset_operand_ids(bytes);
    }
    if matches!(class, LINK_CLASS | LINK_2D_CLASS) {
        return match bytes.len() {
            link_cns_2d::LEN | link_cns_2d_long::LEN => [link_cns_2d::SOURCE, link_cns_2d::RESULT]
                .into_iter()
                .filter_map(|at| View::u32_le_at(bytes, at))
                .collect(),
            _ => Vec::new(),
        };
    }
    let Some(forms) = record_forms(class) else {
        return dimensions::operand_ids(rctx, class, bytes);
    };
    forms
        .iter()
        .filter(|(len, _)| *len == bytes.len())
        .flat_map(|(_, offsets)| *offsets)
        .filter_map(|&at| View::u32_le_at(bytes, at))
        .collect()
}

fn offset_operand_ids(bytes: &[u8]) -> Vec<u32> {
    let Some(rows) = geometric::offset_rows(bytes) else {
        return Vec::new();
    };
    rows.chunks_exact(offset_cns_2d_entry::LEN)
        .flat_map(|row| [View::u32_le_at(row, 0), View::u32_le_at(row, 4)])
        .flatten()
        .collect()
}
