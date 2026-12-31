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
use cadmpeg_ir::design::sketch_measure::{Residual, Shape};

use super::super::KEYPOINT_CLASS;
use super::dimensions::{self, SavedGeometry};
use super::geometric::{
    self, COLINEAR_CLASS, CONCENTRIC_CLASS, EPS_TAN_MM, EQUAL_CLASS, FILLET_CLASS, FIX_CLASS,
    HORIZ_CLASS, LINK_2D_CLASS, LINK_CLASS, OFFSET_CLASS, PARALLEL_CLASS, PERPENDICULAR_CLASS,
    SYMMETRIC_CLASS, TANGENT_CLASS, VERT_CLASS,
};
use super::origin_proxy::{self, ProjectedCurve2d, ProxyHeader, G2D_LINE_MARKER};
use super::{
    build_point_relation, constraint_id, points_fit, MemberOutcome, PointRelationKind, RelationCtx,
    SketchContext, ALIGN_HZ_CLASS, ALIGN_VT_CLASS, EPS_POINT_FIT_MM, INTERSECT_CLASS,
    POINT_ON_CLASS,
};
use crate::layout::{
    align_2d, fillet_cns_2d, fix_2d, intersect_2d, keypoint_2d, link_cns_2d, link_cns_2d_long,
    offset_cns_2d_entry, orientation_2d, pair_relation_2d, point_on_2d, symmetric_2d,
};
use crate::proxy::PROXY_CLASS;
use crate::psm::{Cluster, Object, TypeTable};

/// The tags of the proxies that hold a projected curve.
const TAGS: [ProxyHeader; 10] = [
    [0x02, 0x42, 0x02],
    [0x02, 0x43, 0x02],
    [0x02, 0x46, 0x02],
    [0x02, 0x47, 0x02],
    [0x02, 0x4E, 0x02],
    [0x04, 0x41, 0x06],
    [0x04, 0x48, 0x00],
    [0x04, 0x49, 0x02],
    [0x04, 0x49, 0x00],
    [0x0B, 0x07, 0x00],
];

/// The same tags as older saves store them, with another fifth byte.
const OLDER_TAGS: [ProxyHeader; 7] = [
    [0x02, 0x42, 0xFF],
    [0x02, 0x46, 0xFF],
    [0x04, 0x48, 0x01],
    [0x04, 0x48, 0x02],
    [0x04, 0x48, 0x03],
    [0x04, 0x49, 0x01],
    [0x0B, 0x07, 0xFF],
];

/// The kind and fourth byte in each tag of a reference plane.
const PLANE_TAG: [u8; 2] = [0x04, 0x48];

/// Where the bytes start that the markers of all embedded curve classes share.
const MARKER_FAMILY: usize = 6;

/// The curve that a proxy holds in sketch coordinates.
struct Embedded {
    curve: ProjectedCurve2d,
    older_tag: bool,
    /// Whether the tag is that of a reference plane.
    plane: bool,
}

/// A projected curve and the operand that states it.
struct Projected {
    curve: PlanarCurve,
    operand: Operand<Planar>,
    older_tag: bool,
    /// Whether the proxy is of a reference plane, also when the plane does not
    /// resolve. The ends of its line then have no meaning.
    plane: bool,
}

/// Whether `bytes` holds one marker of an embedded curve, of any class.
fn has_one_marker(bytes: &[u8]) -> bool {
    let mut markers = bytes.windows(G2D_LINE_MARKER.len()).filter(|window| {
        window.first() == G2D_LINE_MARKER.first()
            && window.get(MARKER_FAMILY..) == G2D_LINE_MARKER.get(MARKER_FAMILY..)
    });
    markers.next().is_some() && markers.next().is_none()
}

fn embedded(rctx: &RelationCtx<'_, '_>, proxy: u32) -> Option<Embedded> {
    let bytes = rctx
        .cluster
        .object_of_class(rctx.types, proxy, PROXY_CLASS)?
        .bytes;
    let tag = origin_proxy::proxy_header(bytes, origin_proxy::header_offset(bytes)?)?;
    let older_tag = OLDER_TAGS.contains(&tag);
    if !(older_tag || TAGS.contains(&tag)) || !has_one_marker(bytes) {
        return None;
    }
    Some(Embedded {
        curve: origin_proxy::embedded_curve_2d(bytes)?,
        older_tag,
        plane: tag.starts_with(&PLANE_TAG),
    })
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
fn resolve(rctx: &RelationCtx<'_, '_>, proxy: u32) -> Option<Projected> {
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
    if operand_offsets(class).is_none_or(|(len, _)| object.bytes.len() != len) {
        return Ok(None);
    }
    let align = [
        (align_2d::FIRST, align_2d::FIRST_SELECTOR),
        (align_2d::SECOND, align_2d::SECOND_SELECTOR),
    ];
    match class {
        KEYPOINT_CLASS => project_points(
            rctx,
            object,
            [
                (keypoint_2d::FIRST, keypoint_2d::FIRST_SELECTOR),
                (keypoint_2d::SECOND, keypoint_2d::SECOND_SELECTOR),
            ],
            PointRelationKind::Coincident,
        ),
        ALIGN_HZ_CLASS => project_points(rctx, object, align, PointRelationKind::Horizontal),
        ALIGN_VT_CLASS => project_points(rctx, object, align, PointRelationKind::Vertical),
        POINT_ON_CLASS => project_point_on(rctx, object),
        INTERSECT_CLASS => project_intersect(rctx, object),
        PARALLEL_CLASS | PERPENDICULAR_CLASS | TANGENT_CLASS | COLINEAR_CLASS
        | CONCENTRIC_CLASS | EQUAL_CLASS => project_pair(rctx, class, object),
        SYMMETRIC_CLASS => project_symmetric(rctx, object),
        FILLET_CLASS => project_fillet(rctx, object),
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
fn count_tag(rctx: &mut RelationCtx<'_, '_>, older_tag: bool) -> Result<(), CodecError> {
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
fn count_operand(rctx: &mut RelationCtx<'_, '_>) -> Result<(), CodecError> {
    rctx.out.assumed_projected_operands = rctx
        .out
        .assumed_projected_operands
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("assumed projected operand count overflows"))?;
    Ok(())
}

fn fits(residual: Residual, slack: f64) -> bool {
    residual.holds() || residual.off() <= slack
}

/// The operands of a relation in their stored order.
fn ordered<T>(proxy_first: bool, proxy: T, curve: T) -> (T, T) {
    if proxy_first {
        (proxy, curve)
    } else {
        (curve, proxy)
    }
}

/// A point of a sketch curve and a point of a projected curve, each given by
/// the offsets of its curve and of its selector.
fn project_points(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    operands: [(usize, usize); 2],
    kind: PointRelationKind,
) -> Result<Option<MemberOutcome>, CodecError> {
    let [Some(first), Some(second)] = operands.map(|(curve, selector)| {
        Some((
            View::u32_le_at(object.bytes, curve)?,
            View::u32_le_at(object.bytes, selector)?,
        ))
    }) else {
        return Ok(None);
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
    let (a, b) = ordered(proxy_first, target.operand, Operand::Entity(point));
    emit(rctx, object.id, older_tag, build_point_relation(kind, a, b))
}

/// A point of a sketch curve that lies on a projected curve or its extension.
fn project_point_on(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let (Some(owner), Some(proxy), Some(selector)) = (
        View::u32_le_at(object.bytes, point_on_2d::POINT_OWNER),
        View::u32_le_at(object.bytes, point_on_2d::CURVE),
        View::u32_le_at(object.bytes, point_on_2d::POINT_SELECTOR),
    ) else {
        return Ok(None);
    };
    let Some(plan) = rctx.keypoints.plan(rctx.sketch, owner, selector) else {
        return project_owner_on(rctx, object.id, (owner, selector), proxy);
    };
    let Some(target) = resolve(rctx, proxy) else {
        return Ok(None);
    };
    let Some(residual) = rctx
        .keypoints
        .coords(&plan)
        .zip(Shape::of_planar(&target.curve))
        .and_then(|((u, v), curve)| Shape::point([u, v]).meets(curve, &SavedGeometry))
    else {
        return Ok(None);
    };
    if !fits(residual, EPS_POINT_FIT_MM) {
        return Ok(Some(MemberOutcome::Disagrees(
            "the saved point is not on the curve",
        )));
    }
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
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
    let Some(residual) = Shape::of_planar(saved)
        .and_then(|curve| Shape::point([target.u, target.v]).meets(curve, &SavedGeometry))
    else {
        return Ok(None);
    };
    if !fits(residual, EPS_POINT_FIT_MM) {
        return Ok(Some(MemberOutcome::Disagrees(
            "the saved point is not on the curve",
        )));
    }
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
    let (Some((u, v)), Some(first), Some(second)) = (
        rctx.keypoints.coords(&plan),
        curve_or_projected(rctx, first),
        curve_or_projected(rctx, second),
    ) else {
        return Ok(None);
    };
    for curve in [&first.curve, &second.curve] {
        let Some(residual) = Shape::of_planar(curve)
            .and_then(|curve| Shape::point([u, v]).meets(curve, &SavedGeometry))
        else {
            return Ok(None);
        };
        if !fits(residual, EPS_POINT_FIT_MM) {
            return Ok(Some(MemberOutcome::Disagrees(
                "the saved point is not on both curves",
            )));
        }
    }
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
    let older_tag = first.older_tag || second.older_tag;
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
    let (Some(first), Some(second)) = (
        View::u32_le_at(object.bytes, pair_relation_2d::FIRST),
        View::u32_le_at(object.bytes, pair_relation_2d::SECOND),
    ) else {
        return Ok(None);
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

/// The record length of the relations of `class` and the offsets of their
/// operands.
fn operand_offsets(class: &str) -> Option<(usize, &'static [usize])> {
    let layout: (usize, &'static [usize]) = match class {
        KEYPOINT_CLASS => (keypoint_2d::LEN, &[keypoint_2d::FIRST, keypoint_2d::SECOND]),
        POINT_ON_CLASS => (
            point_on_2d::LEN,
            &[point_on_2d::POINT_OWNER, point_on_2d::CURVE],
        ),
        ALIGN_HZ_CLASS | ALIGN_VT_CLASS => (align_2d::LEN, &[align_2d::FIRST, align_2d::SECOND]),
        INTERSECT_CLASS => (
            intersect_2d::LEN,
            &[
                intersect_2d::TARGET,
                intersect_2d::FIRST_CURVE,
                intersect_2d::SECOND_CURVE,
            ],
        ),
        HORIZ_CLASS | VERT_CLASS => (
            orientation_2d::LEN,
            &[orientation_2d::ENTITY, orientation_2d::REF_ENTITY],
        ),
        PERPENDICULAR_CLASS | TANGENT_CLASS | EQUAL_CLASS | CONCENTRIC_CLASS | PARALLEL_CLASS
        | COLINEAR_CLASS => (
            pair_relation_2d::LEN,
            &[pair_relation_2d::FIRST, pair_relation_2d::SECOND],
        ),
        FIX_CLASS => (fix_2d::LEN, &[fix_2d::ENTITY]),
        SYMMETRIC_CLASS => (
            symmetric_2d::LEN,
            &[
                symmetric_2d::AXIS,
                symmetric_2d::FIRST,
                symmetric_2d::SECOND,
            ],
        ),
        FILLET_CLASS => (
            fillet_cns_2d::LEN,
            &[
                fillet_cns_2d::FIRST,
                fillet_cns_2d::ARC,
                fillet_cns_2d::SECOND,
            ],
        ),
        _ => return None,
    };
    Some(layout)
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
    let Some((len, offsets)) = operand_offsets(class) else {
        return dimensions::operand_ids(rctx, class, bytes);
    };
    if bytes.len() != len {
        return Vec::new();
    }
    offsets
        .iter()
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
