// SPDX-License-Identifier: Apache-2.0
//! Geometric sketch relation constraints (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;
use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    Contact, Derivation, DerivationMode, Operand, Planar, PlanarCurve, SketchOffset, SketchRelation,
};
use cadmpeg_ir::design::sketch_measure::{Residual, Shape, Tolerance};
use cadmpeg_ir::design::stated_relation::EntityClass;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::segment::{counterclockwise_sweep, sweeps_share_an_angle};
use cadmpeg_ir::scalar::{FiniteReal, Length};

use super::super::current_members::curve_ends;
use super::dimensions::SavedGeometry;
use super::operands::{self, Form};
use super::origin_proxy;
use super::{
    constraint_id, constraint_id_indexed, point_number_selector, point_position, MemberOutcome,
    PointKind, RelationCtx, SEL_CENTER, SEL_END, SEL_START, UNDECIDED,
};
use crate::layout::{fillet_cns_2d, fix_2d, offset_cns_2d, offset_cns_2d_entry, symmetric_2d};
use crate::proxy::PROXY_CLASS;
use crate::psm::Object;

const HORIZ_CLASS: &str = "CLSID_JHoriz2d";
const VERT_CLASS: &str = "CLSID_JVert2d";
const PERPENDICULAR_CLASS: &str = "CLSID_JPerpendicular2d";
const TANGENT_CLASS: &str = "CLSID_JTangent2d";
const EQUAL_CLASS: &str = "CLSID_JEqual2d";
const CONCENTRIC_CLASS: &str = "CLSID_JConcentric2d";
const PARALLEL_CLASS: &str = "CLSID_JParallel2d";
const COLINEAR_CLASS: &str = "CLSID_JColinear2d";
const FIX_CLASS: &str = "CLSID_JFix2d";
const SYMMETRIC_CLASS: &str = "CLSID_JSymmetric2d";
const FILLET_CLASS: &str = "CLSID_JFilletCns2d";
const OFFSET_CLASS: &str = "CLSID_JOffsetCns2d";

const SYM_SEL_LINE: u32 = 0x0;
const SYM_SEL_CENTER: u32 = 0x4;

/// The point number of a fix relation on a whole curve (§5.5).
const FIX_NO_POINT: u32 = 0xFFFF_FFFF;
/// The selector of a fix relation on a whole curve (§5.5).
const FIX_SEL_WHOLE: u32 = 0x4000;

/// First entry offset and minimum record length of `CLSID_JOffsetCns2d` (§5.5).
const OFFSET_FIRST_ENTRY: usize = 40;
const OFFSET_ENTRY_LEN: usize = offset_cns_2d_entry::LEN;
const OFFSET_MIN_LEN: usize = 42;

const EPS_DIST_MM: f64 = 1e-4;
const EPS_TAN_MM: f64 = 1e-2;
const EPS_OFFSET_MM: f64 = 1e-3;
const EPS_PARALLEL: f64 = 1e-5;
const EPS_ANGLE: f64 = 1e-9;

pub(super) fn project_member(
    rctx: &mut RelationCtx<'_, '_>,
    class: &str,
    object: &Object<'_>,
) -> Result<Option<MemberOutcome>, CodecError> {
    let result = match class {
        HORIZ_CLASS => project_orientation(rctx, object, false)?,
        VERT_CLASS => project_orientation(rctx, object, true)?,
        PERPENDICULAR_CLASS => project_pair(rctx, object, PairKind::Perpendicular)?,
        TANGENT_CLASS => project_pair(rctx, object, PairKind::Tangent)?,
        EQUAL_CLASS => project_pair(rctx, object, PairKind::Equal)?,
        CONCENTRIC_CLASS => project_pair(rctx, object, PairKind::Concentric)?,
        PARALLEL_CLASS => project_pair(rctx, object, PairKind::Parallel)?,
        COLINEAR_CLASS => project_pair(rctx, object, PairKind::Collinear)?,
        FIX_CLASS => project_fix(rctx, object)?,
        SYMMETRIC_CLASS => project_symmetric(rctx, object)?,
        FILLET_CLASS => project_fillet(rctx, object)?,
        OFFSET_CLASS => project_offset(rctx, object)?,
        _ => return Ok(None),
    };
    Ok(Some(result))
}

#[derive(Clone, Copy)]
enum PairKind {
    Perpendicular,
    Tangent,
    Equal,
    Concentric,
    Parallel,
    Collinear,
}

// Solid Edge geometric pairs accept bounded `Line` only, not `InfiniteLine`
// (narrower than `EntityClass::suits_line`).
fn is_line(curve: &PlanarCurve) -> bool {
    matches!(curve, PlanarCurve::Line { .. })
}

fn is_circular(curve: &PlanarCurve) -> bool {
    EntityClass::from(curve).suits_circle()
}

fn is_circular_or_elliptic(curve: &PlanarCurve) -> bool {
    EntityClass::from(curve).suits_concentric()
}

fn is_curve(curve: &PlanarCurve) -> bool {
    EntityClass::from(curve).suits_curve()
}

/// Whether the saved curves have `relation` within its tolerance or within
/// `slack`. `None` where they do not decide it.
fn agreement(
    relation: &SketchRelation<Planar>,
    shape: impl Fn(&Operand<Planar>) -> Option<Shape>,
    slack: f64,
) -> Option<bool> {
    relation
        .residual(shape, None, &SavedGeometry)
        .filter(|residual| !residual.off().is_nan())
        .map(|residual| residual.holds() || residual.off() <= slack)
}

/// [`agreement`] for the pairs that a [`Shape`] does not decide: a line along a
/// radius of a circle, and curves that are tangent at an end they share.
fn further_agreement(kind: PairKind, a: &PlanarCurve, b: &PlanarCurve) -> Option<bool> {
    match kind {
        PairKind::Perpendicular => {
            let (line, circle) = if is_line(a) { (a, b) } else { (b, a) };
            let center = circle.center()?.get();
            Shape::point([center.u, center.v])
                .meets(Shape::of_planar(line)?, &SavedGeometry)
                .map(Residual::holds)
        }
        PairKind::Tangent => {
            let mut tangent = None;
            for (first, second) in shared_ends(a, b) {
                let from = end_direction(a, first)?;
                let to = end_direction(b, second)?;
                let sine = (from.0 * to.1 - from.1 * to.0).abs()
                    / (from.0.hypot(from.1) * to.0.hypot(to.1));
                if sine <= SavedGeometry.angle(0.0) {
                    return Some(true);
                }
                tangent = sine.is_finite().then_some(false);
            }
            tangent
        }
        _ => None,
    }
}

/// A tangent of a curve at one of its ends, of any length and sense.
fn end_direction(curve: &PlanarCurve, end: PointKind) -> Option<(f64, f64)> {
    let last = end == PointKind::End;
    let between = |from: Point2, to: Point2| (to.u - from.u, to.v - from.v);
    match curve {
        PlanarCurve::Line { start, end } => Some(between(start.get(), end.get())),
        PlanarCurve::Arc { start, end, .. }
        | PlanarCurve::Ellipse {
            range: Some([start, end]),
            ..
        } => {
            let angle = if last { end.get() } else { start.get() };
            let conjugate = curve.conic_point(angle + FRAC_PI_2)?;
            Some(between(curve.center()?.get(), conjugate.get()))
        }
        PlanarCurve::Nurbs(spline) => {
            let rows = spline.pole_rows();
            let poles = rows.raw_points();
            let at = if last { poles.last() } else { poles.first() };
            let at = *at?;
            let apart = |pole: &&Point2| (pole.u - at.u).hypot(pole.v - at.v) > EPS_DIST_MM;
            let next = if last {
                poles.iter().rev().find(apart)
            } else {
                poles.iter().find(apart)
            };
            Some(between(at, *next?))
        }
        _ => None,
    }
}

fn project_orientation(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    vertical: bool,
) -> Result<MemberOutcome, CodecError> {
    let operands::Orientation { line: entity, form } =
        match operands::orientation(rctx, object.bytes) {
            Ok(operands) => operands,
            Err(reason) => return Ok(MemberOutcome::Unread(reason)),
        };
    let Some((id, curve)) = rctx.sketch.curves.get(&entity) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[entity]),
        ));
    };
    if !is_line(curve) {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    }
    let relation = if vertical {
        SketchRelation::Vertical {
            a: Operand::Entity(id.clone()),
            b: None,
        }
    } else {
        SketchRelation::Horizontal {
            a: Operand::Entity(id.clone()),
            b: None,
        }
    };
    match agreement(&relation, |_| Shape::of_planar(curve), 0.0) {
        Some(false) => {
            return Ok(MemberOutcome::Disagrees(
                "the saved line does not have the direction",
            ));
        }
        None if form == Form::Short => return Ok(MemberOutcome::Unread(UNDECIDED)),
        Some(true) | None => {}
    }
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch orientation constraint",
        relation,
    )?;
    Ok(MemberOutcome::Emitted)
}

fn project_pair(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    kind: PairKind,
) -> Result<MemberOutcome, CodecError> {
    let has_short = !matches!(kind, PairKind::Concentric | PairKind::Collinear);
    let operands::CurvePair {
        first,
        second,
        form,
    } = match operands::curve_pair(rctx, object.bytes, has_short) {
        Ok(operands) => operands,
        Err(reason) => return Ok(MemberOutcome::Unread(reason)),
    };
    if first == second {
        return Ok(MemberOutcome::Unread("self-referencing pair"));
    }
    let (has_first, has_second) = (
        rctx.sketch.curves.contains_key(&first),
        rctx.sketch.curves.contains_key(&second),
    );
    if has_first ^ has_second && matches!(kind, PairKind::Collinear | PairKind::Tangent) {
        let (curve_member, proxy_member, proxy_first) = if has_first {
            (first, second, false)
        } else {
            (second, first, true)
        };
        if let Some(line) = origin_proxy::resolve_ref_plane_line(
            rctx.cluster,
            rctx.types,
            rctx.listed_index,
            rctx.sketch.user_object,
            &rctx.sketch.frame,
            proxy_member,
        ) {
            if let Some((curve_id, curve)) = rctx.sketch.curves.get(&curve_member) {
                let fits = match (kind, curve) {
                    (PairKind::Collinear, PlanarCurve::Line { start, end }) => {
                        let (a, b) = (start.get(), end.get());
                        line.signed_distance((a.u, a.v)).abs() <= EPS_OFFSET_MM
                            && line.signed_distance((b.u, b.v)).abs() <= EPS_OFFSET_MM
                    }
                    (
                        PairKind::Tangent,
                        PlanarCurve::Circle { center, radius }
                        | PlanarCurve::Arc { center, radius, .. },
                    ) => {
                        let c = center.get();
                        (line.signed_distance((c.u, c.v)).abs() - radius.get()).abs() <= EPS_TAN_MM
                    }
                    _ => false,
                };
                if fits {
                    let curve_op = Operand::Entity(curve_id.clone());
                    let (a, b) = if proxy_first {
                        (line.operand, curve_op)
                    } else {
                        (curve_op, line.operand)
                    };
                    let relation = match kind {
                        PairKind::Collinear => Some(SketchRelation::Collinear { a, b }),
                        PairKind::Tangent => Some(SketchRelation::Tangent {
                            a,
                            b,
                            contact: None,
                        }),
                        _ => None,
                    };
                    if let Some(relation) = relation {
                        rctx.emit(
                            constraint_id(rctx.source_profile, object.id),
                            "project Solid Edge sketch pair constraint",
                            relation,
                        )?;
                        return Ok(MemberOutcome::Emitted);
                    }
                }
            }
        }
    }
    let (Some((id_a, ca)), Some((id_b, cb))) = (
        rctx.sketch.curves.get(&first),
        rctx.sketch.curves.get(&second),
    ) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[first, second]),
        ));
    };
    let a = Operand::Entity(id_a.clone());
    let b = Operand::Entity(id_b.clone());
    let relation = match kind {
        PairKind::Perpendicular
            if (is_line(ca) && is_line(cb))
                || (is_line(ca) && is_circular(cb))
                || (is_circular(ca) && is_line(cb)) =>
        {
            SketchRelation::Perpendicular { a, b }
        }
        PairKind::Tangent if is_curve(ca) && is_curve(cb) => SketchRelation::Tangent {
            a,
            b,
            contact: None,
        },
        PairKind::Equal if (is_line(ca) && is_line(cb)) || (is_circular(ca) && is_circular(cb)) => {
            SketchRelation::Equal {
                members: vec![a, b],
            }
        }
        PairKind::Concentric if is_circular_or_elliptic(ca) && is_circular_or_elliptic(cb) => {
            SketchRelation::Concentric { a, b }
        }
        PairKind::Parallel if is_line(ca) && is_line(cb) => SketchRelation::Parallel { a, b },
        PairKind::Collinear if is_line(ca) && is_line(cb) => SketchRelation::Collinear { a, b },
        _ => return Ok(MemberOutcome::Unread("unsupported operand type")),
    };
    let shape = |operand: &Operand<Planar>| {
        let first = matches!(operand, Operand::Entity(id) if id == id_a);
        Shape::of_planar(if first { ca } else { cb })
    };
    let slack = match kind {
        PairKind::Tangent => EPS_TAN_MM,
        _ => 0.0,
    };
    let mut agrees = agreement(&relation, shape, slack);
    if form == Form::Short {
        agrees = agrees.or_else(|| further_agreement(kind, ca, cb));
    }
    match agrees {
        Some(false) => {
            return Ok(MemberOutcome::Disagrees(
                "the saved curves do not have the relation",
            ));
        }
        None if form == Form::Short => return Ok(MemberOutcome::Unread(UNDECIDED)),
        Some(true) | None => {}
    }
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch pair constraint",
        relation,
    )?;
    Ok(MemberOutcome::Emitted)
}

fn project_fix(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    if b.len() != fix_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(entity), Some(number), Some(repeated), Some(selector)) = (
        View::u32_le_at(b, fix_2d::ENTITY),
        View::u32_le_at(b, fix_2d::POINT),
        View::u32_le_at(b, fix_2d::POINT_REPEAT),
        View::u32_le_at(b, fix_2d::SELECTOR),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if b.get(fix_2d::ZERO..fix_2d::POINT_REPEAT) != Some(&fix_2d::ZERO_VALUE[..]) {
        return Ok(MemberOutcome::Unread("unsupported fix selector"));
    }
    match (number, repeated, selector) {
        (FIX_NO_POINT, FIX_NO_POINT, FIX_SEL_WHOLE) => project_curve_fix(rctx, object, entity),
        (0 | 1, FIX_NO_POINT, FIX_SEL_WHOLE) => {
            let Some((_, curve @ PlanarCurve::Line { .. })) = rctx.sketch.curves.get(&entity)
            else {
                return Ok(MemberOutcome::Unread("unsupported fix operand"));
            };
            let Some(selector) = point_number_selector(curve, number) else {
                return Ok(MemberOutcome::Unread("unsupported fix selector"));
            };
            project_point_fix(rctx, object, entity, selector, true)
        }
        _ if number == repeated => {
            let Some((_, curve)) = rctx.sketch.curves.get(&entity) else {
                return Ok(MemberOutcome::Unread(
                    rctx.missing_operand_reason(&[entity]),
                ));
            };
            if fixed_point_selector(curve, number) != Some(selector) {
                return Ok(MemberOutcome::Unread("unsupported fix selector"));
            }
            let assumed = !matches!(
                curve,
                PlanarCurve::Line { .. } | PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. }
            );
            project_point_fix(rctx, object, entity, selector, assumed)
        }
        _ => Ok(MemberOutcome::Unread("unsupported fix selector")),
    }
}

/// The keypoint selector that agrees with the point number of a fix relation on
/// `curve`. An elliptical arc numbers its points as a circular arc (§5.5).
fn fixed_point_selector(curve: &PlanarCurve, number: u32) -> Option<u32> {
    match (curve, number) {
        (PlanarCurve::Ellipse { .. }, 0) => Some(SEL_CENTER),
        (PlanarCurve::Ellipse { range: Some(_), .. }, 1) => Some(SEL_START),
        (PlanarCurve::Ellipse { range: Some(_), .. }, 2) => Some(SEL_END),
        _ => point_number_selector(curve, number),
    }
}

/// State one point of a curve as fixed. `assumed` marks a point number that is
/// read by an assumption (§5.5).
fn project_point_fix(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    entity: u32,
    selector: u32,
    assumed: bool,
) -> Result<MemberOutcome, CodecError> {
    let Some(plan) = rctx.keypoints.plan(rctx.sketch, entity, selector) else {
        return Ok(MemberOutcome::Unread("unsupported fix selector"));
    };
    let point = rctx.keypoints.realize(rctx.ctx, plan, rctx.out)?;
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch point fix",
        SketchRelation::Fixed {
            of: Operand::Entity(point),
        },
    )?;
    if assumed {
        let count = &mut rctx.out.assumed_fixed_points;
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("assumed fixed point count overflows"))?;
    }
    Ok(MemberOutcome::Emitted)
}

fn project_curve_fix(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    entity: u32,
) -> Result<MemberOutcome, CodecError> {
    let Some((id, _)) = rctx.sketch.curves.get(&entity) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[entity]),
        ));
    };
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch fix constraint",
        SketchRelation::Fixed {
            of: Operand::Entity(id.clone()),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}

fn reflect_across_line(point: (f64, f64), origin: (f64, f64), unit: (f64, f64)) -> (f64, f64) {
    let vx = point.0 - origin.0;
    let vy = point.1 - origin.1;
    let proj = vx * unit.0 + vy * unit.1;
    let fx = origin.0 + proj * unit.0;
    let fy = origin.1 + proj * unit.1;
    (2.0 * fx - point.0, 2.0 * fy - point.1)
}

fn symmetric_curves(
    axis: &PlanarCurve,
    a: &PlanarCurve,
    b: &PlanarCurve,
) -> Result<bool, &'static str> {
    let PlanarCurve::Line { start, end } = axis else {
        return Err("unsupported operand type");
    };
    let (p0, p1) = (start.get(), end.get());
    let (dx, dy) = (p1.u - p0.u, p1.v - p0.v);
    let len = dx.hypot(dy);
    if len <= EPS_DIST_MM {
        return Err("degenerate symmetry axis");
    }
    let origin = (p0.u, p0.v);
    let unit = (dx / len, dy / len);
    let close = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) <= EPS_OFFSET_MM;
    let reflected_ends_match = |a: &PlanarCurve, b: &PlanarCurve| -> bool {
        let (Ok(Some([a0, a1])), Ok(Some([b0, b1]))) = (curve_ends(a), curve_ends(b)) else {
            return false;
        };
        let r0 = reflect_across_line(a0, origin, unit);
        let r1 = reflect_across_line(a1, origin, unit);
        if !((close(r0, b0) && close(r1, b1)) || (close(r0, b1) && close(r1, b0))) {
            return false;
        }
        match (
            point_position(a, PointKind::Midpoint),
            point_position(b, PointKind::Midpoint),
        ) {
            (Some(ma), Some(mb)) => close(reflect_across_line(ma, origin, unit), mb),
            _ => false,
        }
    };
    match (a, b) {
        (PlanarCurve::Line { start: a0, end: a1 }, PlanarCurve::Line { start: b0, end: b1 }) => {
            let (a0, a1, b0, b1) = (a0.get(), a1.get(), b0.get(), b1.get());
            let r0 = reflect_across_line((a0.u, a0.v), origin, unit);
            let r1 = reflect_across_line((a1.u, a1.v), origin, unit);
            let direct = close(r0, (b0.u, b0.v)) && close(r1, (b1.u, b1.v));
            let swapped = close(r0, (b1.u, b1.v)) && close(r1, (b0.u, b0.v));
            Ok(direct || swapped)
        }
        (
            PlanarCurve::Circle {
                center: ac,
                radius: ar,
            },
            PlanarCurve::Circle {
                center: bc,
                radius: br,
            },
        ) => {
            let (ac, bc) = (ac.get(), bc.get());
            let rc = reflect_across_line((ac.u, ac.v), origin, unit);
            Ok(close(rc, (bc.u, bc.v)) && (ar.get() - br.get()).abs() <= EPS_OFFSET_MM)
        }
        (
            PlanarCurve::Arc {
                center: ac,
                radius: ar,
                ..
            },
            PlanarCurve::Arc {
                center: bc,
                radius: br,
                ..
            },
        ) => {
            let (ac, bc) = (ac.get(), bc.get());
            let rc = reflect_across_line((ac.u, ac.v), origin, unit);
            if !close(rc, (bc.u, bc.v)) || (ar.get() - br.get()).abs() > EPS_OFFSET_MM {
                return Ok(false);
            }
            Ok(reflected_ends_match(a, b))
        }
        (
            PlanarCurve::Ellipse {
                center: ac,
                major: am,
                radii: ar,
                range: arange,
            },
            PlanarCurve::Ellipse {
                center: bc,
                major: bm,
                radii: br,
                range: brange,
            },
        ) => {
            let (ac, bc) = (ac.get(), bc.get());
            let rc = reflect_across_line((ac.u, ac.v), origin, unit);
            if !close(rc, (bc.u, bc.v))
                || (ar[0].get() - br[0].get()).abs() > EPS_OFFSET_MM
                || (ar[1].get() - br[1].get()).abs() > EPS_OFFSET_MM
            {
                return Ok(false);
            }
            let [mx, my] = am.get();
            let [bx, by] = bm.get();
            let proj = mx * unit.0 + my * unit.1;
            let (rx, ry) = (2.0 * proj * unit.0 - mx, 2.0 * proj * unit.1 - my);
            if (rx * by - ry * bx).abs() > EPS_PARALLEL {
                return Ok(false);
            }
            match (arange, brange) {
                (None, None) => Ok(true),
                (Some(_), Some(_)) => Ok(reflected_ends_match(a, b)),
                _ => Ok(false),
            }
        }
        (PlanarCurve::Point(ap), PlanarCurve::Point(bp)) => {
            let (ap, bp) = (ap.get(), bp.get());
            let rp = reflect_across_line((ap.u, ap.v), origin, unit);
            Ok(close(rp, (bp.u, bp.v)))
        }
        _ => Err("unsupported operand type"),
    }
}

fn project_symmetric(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    if b.len() != symmetric_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(axis), Some(first), Some(second), Some(selector)) = (
        View::u32_le_at(b, symmetric_2d::AXIS),
        View::u32_le_at(b, symmetric_2d::FIRST),
        View::u32_le_at(b, symmetric_2d::SECOND),
        View::u32_le_at(b, symmetric_2d::SELECTOR),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if symmetric_2d::SECOND
        .checked_add(4)
        .and_then(|start| b.get(start..symmetric_2d::SELECTOR))
        != Some(&[0, 0])
    {
        return Ok(MemberOutcome::Unread("unexpected record layout"));
    }
    if first == second || axis == first || axis == second {
        return Ok(MemberOutcome::Unread("repeated symmetry operand"));
    }
    let (Some((id_ax, c_ax)), Some((id_a, c_a)), Some((id_b, c_b))) = (
        rctx.sketch.curves.get(&axis),
        rctx.sketch.curves.get(&first),
        rctx.sketch.curves.get(&second),
    ) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[axis, first, second]),
        ));
    };
    if !is_line(c_ax) {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    }
    let selector_ok = match selector {
        SYM_SEL_LINE => is_line(c_a) && is_line(c_b),
        SYM_SEL_CENTER => {
            !is_line(c_a)
                && !is_line(c_b)
                && matches!(
                    (c_a, c_b),
                    (PlanarCurve::Circle { .. }, PlanarCurve::Circle { .. })
                        | (PlanarCurve::Arc { .. }, PlanarCurve::Arc { .. })
                        | (PlanarCurve::Ellipse { .. }, PlanarCurve::Ellipse { .. })
                        | (PlanarCurve::Point(_), PlanarCurve::Point(_))
                )
        }
        _ => return Ok(MemberOutcome::Unread("unsupported symmetry selector")),
    };
    if !selector_ok {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    }
    match symmetric_curves(c_ax, c_a, c_b) {
        Ok(true) => {}
        Ok(false) => {
            return Ok(MemberOutcome::Disagrees(
                "operands are not symmetric about axis",
            ));
        }
        Err(reason) => return Ok(MemberOutcome::Unread(reason)),
    }
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch symmetric constraint",
        SketchRelation::Symmetric {
            a: Operand::Entity(id_a.clone()),
            b: Operand::Entity(id_b.clone()),
            about: Operand::Entity(id_ax.clone()),
        },
    )?;
    Ok(MemberOutcome::Emitted)
}

fn tangent_error(curve: &PlanarCurve, arc: &PlanarCurve) -> Result<f64, &'static str> {
    let PlanarCurve::Arc { center, .. } = arc else {
        return Err("unsupported operand type");
    };
    let ac = center.get();
    match curve {
        PlanarCurve::Line { .. } | PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. } => {
            let curve = Shape::of_planar(curve).filter(
                |shape| !matches!(shape, Shape::Line(line) if line.length <= Some(EPS_DIST_MM)),
            );
            curve
                .zip(Shape::of_planar(arc))
                .and_then(|(curve, arc)| curve.tangent(arc, &SavedGeometry))
                .map(Residual::off)
                .ok_or("degenerate line operand")
        }
        PlanarCurve::Ellipse {
            center: ec,
            major,
            radii,
            range,
        } => {
            let (ec, [mx, my]) = (ec.get(), major.get());
            let (a, b) = (radii[0].get(), radii[1].get());
            if a <= EPS_DIST_MM || b <= EPS_DIST_MM {
                return Err("degenerate ellipse operand");
            }
            let arc_ends = curve_ends(arc)
                .ok()
                .flatten()
                .ok_or("fillet arc endpoints do not read")?;
            let point = if range.is_some() {
                let (ka, _) =
                    shared_end_pair(arc, curve).ok_or("fillet arc does not meet ellipse end")?;
                match ka {
                    PointKind::Start => arc_ends[0],
                    PointKind::End => arc_ends[1],
                    _ => return Err("fillet arc does not meet ellipse end"),
                }
            } else {
                let residual = |p: (f64, f64)| {
                    let (dx, dy) = (p.0 - ec.u, p.1 - ec.v);
                    let lx = dx * mx + dy * my;
                    let ly = -dx * my + dy * mx;
                    ((lx / a).powi(2) + (ly / b).powi(2) - 1.0).abs()
                };
                if residual(arc_ends[0]) <= residual(arc_ends[1]) {
                    arc_ends[0]
                } else {
                    arc_ends[1]
                }
            };
            let (dx, dy) = (point.0 - ec.u, point.1 - ec.v);
            let lx = dx * mx + dy * my;
            let ly = -dx * my + dy * mx;
            let nlx = lx / (a * a);
            let nly = ly / (b * b);
            let nx = nlx * mx - nly * my;
            let ny = nlx * my + nly * mx;
            let nlen = nx.hypot(ny);
            if nlen <= EPS_DIST_MM {
                return Err("degenerate ellipse normal");
            }
            let (unx, uny) = (nx / nlen, ny / nlen);
            let (rx, ry) = (point.0 - ac.u, point.1 - ac.v);
            Ok((rx * uny - ry * unx).abs())
        }
        _ => Err("tangency verification unsupported for operand"),
    }
}

fn shared_end_pair(ca: &PlanarCurve, cb: &PlanarCurve) -> Option<(PointKind, PointKind)> {
    shared_ends(ca, cb).first().copied()
}

/// The ends of `ca` that are at an end of `cb`, each with that end.
fn shared_ends(ca: &PlanarCurve, cb: &PlanarCurve) -> Vec<(PointKind, PointKind)> {
    let (Ok(Some([a0, a1])), Ok(Some([b0, b1]))) = (curve_ends(ca), curve_ends(cb)) else {
        return Vec::new();
    };
    [
        (a0, PointKind::Start, b0, PointKind::Start),
        (a0, PointKind::Start, b1, PointKind::End),
        (a1, PointKind::End, b0, PointKind::Start),
        (a1, PointKind::End, b1, PointKind::End),
    ]
    .into_iter()
    .filter(|(pa, _, pb, _)| (pa.0 - pb.0).hypot(pa.1 - pb.1) <= EPS_DIST_MM)
    .map(|(_, ka, _, kb)| (ka, kb))
    .collect()
}

fn project_fillet(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    if b.len() != fillet_cns_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(first), Some(arc), Some(second)) = (
        View::u32_le_at(b, fillet_cns_2d::FIRST),
        View::u32_le_at(b, fillet_cns_2d::ARC),
        View::u32_le_at(b, fillet_cns_2d::SECOND),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if first == arc || second == arc || first == second {
        return Ok(MemberOutcome::Unread("repeated fillet operand"));
    }
    let (Some((id_a, ca)), Some((id_arc, carc)), Some((id_b, cb))) = (
        rctx.sketch.curves.get(&first),
        rctx.sketch.curves.get(&arc),
        rctx.sketch.curves.get(&second),
    ) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[first, arc, second]),
        ));
    };
    if !matches!(carc, PlanarCurve::Arc { .. }) || !is_curve(ca) || !is_curve(cb) {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    }
    for curve in [ca, cb] {
        match tangent_error(curve, carc) {
            Ok(err) if err > EPS_TAN_MM => {
                return Ok(MemberOutcome::Disagrees(
                    "fillet arc is not tangent to neighbor",
                ));
            }
            Ok(_) => {}
            Err(reason) => return Ok(MemberOutcome::Unread(reason)),
        }
    }
    let (id_a, id_arc, id_b) = (id_a.clone(), id_arc.clone(), id_b.clone());
    let mut end_contact = |first_id: u32,
                           first_curve: &PlanarCurve,
                           second_id: u32,
                           second_curve: &PlanarCurve|
     -> Result<Option<Contact<Planar>>, CodecError> {
        let Some((k1, k2)) = shared_end_pair(first_curve, second_curve) else {
            return Ok(None);
        };
        let (Some(p1), Some(p2)) = (
            rctx.keypoints.plan_canonical(rctx.sketch, first_id, k1),
            rctx.keypoints.plan_canonical(rctx.sketch, second_id, k2),
        ) else {
            return Ok(None);
        };
        let e1 = rctx.keypoints.realize(rctx.ctx, p1, rctx.out)?;
        let e2 = rctx.keypoints.realize(rctx.ctx, p2, rctx.out)?;
        Ok(Some(Contact::Ends([e1, e2])))
    };
    let contact_a = end_contact(first, ca, arc, carc)?;
    let contact_b = end_contact(arc, carc, second, cb)?;
    for (id1, id2, contact, idx) in [
        (id_a, id_arc.clone(), contact_a, 0_u32),
        (id_arc, id_b, contact_b, 1_u32),
    ] {
        rctx.emit(
            constraint_id_indexed(rctx.source_profile, object.id, idx),
            "project Solid Edge sketch fillet tangent constraint",
            SketchRelation::Tangent {
                a: Operand::Entity(id1),
                b: Operand::Entity(id2),
                contact,
            },
        )?;
    }
    Ok(MemberOutcome::Emitted)
}

/// The start and the end angle of an arc, in the order of its sweep.
fn sweep(curve: &PlanarCurve) -> Option<[f64; 2]> {
    let PlanarCurve::Arc { start, end, .. } = curve else {
        return None;
    };
    let start = start.get();
    Some([start, start + counterclockwise_sweep(start, end.get())])
}

/// The distance to the left of `src` at which `dst` runs.
fn signed_offset(src: &PlanarCurve, dst: &PlanarCurve) -> Option<f64> {
    match (src, dst) {
        (PlanarCurve::Line { start: s0, end: s1 }, PlanarCurve::Line { start: d0, end: d1 }) => {
            let (s0, s1, d0, d1) = (s0.get(), s1.get(), d0.get(), d1.get());
            let (sx, sy) = (s1.u - s0.u, s1.v - s0.v);
            let (dx, dy) = (d1.u - d0.u, d1.v - d0.v);
            let (sl, dl) = (sx.hypot(sy), dx.hypot(dy));
            if sl <= EPS_DIST_MM || dl <= EPS_DIST_MM {
                return None;
            }
            let (ux, uy) = (sx / sl, sy / sl);
            let (vx, vy) = (dx / dl, dy / dl);
            if (ux * vy - uy * vx).abs() > EPS_PARALLEL {
                return None;
            }
            // The distance of `point` to the left of the line through `at`.
            let left = |(at, x, y): (Point2, f64, f64), point: Point2| {
                (point.v - at.v) * x - (point.u - at.u) * y
            };
            let even = |line, [first, last]: [Point2; 2]| {
                (left(line, first) - left(line, last)).abs() <= EPS_OFFSET_MM
            };
            let source = (s0, ux, uy);
            (even(source, [d0, d1]) && even((d0, vx, vy), [s0, s1])).then(|| left(source, d0))
        }
        (
            PlanarCurve::Circle {
                center: sc,
                radius: sr,
            }
            | PlanarCurve::Arc {
                center: sc,
                radius: sr,
                ..
            },
            PlanarCurve::Circle {
                center: dc,
                radius: dr,
            }
            | PlanarCurve::Arc {
                center: dc,
                radius: dr,
                ..
            },
        ) => {
            let (sc, dc) = (sc.get(), dc.get());
            if (sc.u - dc.u).hypot(sc.v - dc.v) > EPS_DIST_MM
                || !sweeps_share_an_angle(sweep(src), sweep(dst), EPS_ANGLE)
            {
                return None;
            }
            Some(sr.get() - dr.get())
        }
        _ => src
            .end_frames()?
            .offset_to(&dst.end_frames()?, EPS_OFFSET_MM, EPS_PARALLEL)
            .map(FiniteReal::get),
    }
}

fn same_planar_curve(a: &PlanarCurve, b: &PlanarCurve) -> bool {
    let close = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).hypot(p.1 - q.1) <= EPS_OFFSET_MM;
    match (a, b) {
        (PlanarCurve::Line { start: a0, end: a1 }, PlanarCurve::Line { start: b0, end: b1 }) => {
            let (a0, a1, b0, b1) = (a0.get(), a1.get(), b0.get(), b1.get());
            (close((a0.u, a0.v), (b0.u, b0.v)) && close((a1.u, a1.v), (b1.u, b1.v)))
                || (close((a0.u, a0.v), (b1.u, b1.v)) && close((a1.u, a1.v), (b0.u, b0.v)))
        }
        (
            PlanarCurve::Circle {
                center: ac,
                radius: ar,
            },
            PlanarCurve::Circle {
                center: bc,
                radius: br,
            },
        ) => {
            let (ac, bc) = (ac.get(), bc.get());
            close((ac.u, ac.v), (bc.u, bc.v)) && (ar.get() - br.get()).abs() <= EPS_OFFSET_MM
        }
        (
            PlanarCurve::Arc {
                center: ac,
                radius: ar,
                ..
            },
            PlanarCurve::Arc {
                center: bc,
                radius: br,
                ..
            },
        ) => {
            let (ac, bc) = (ac.get(), bc.get());
            if !close((ac.u, ac.v), (bc.u, bc.v)) || (ar.get() - br.get()).abs() > EPS_OFFSET_MM {
                return false;
            }
            let (Ok(Some([a0, a1])), Ok(Some([b0, b1]))) = (curve_ends(a), curve_ends(b)) else {
                return false;
            };
            let ends_match = (close(a0, b0) && close(a1, b1)) || (close(a0, b1) && close(a1, b0));
            match (
                ends_match,
                point_position(a, PointKind::Midpoint),
                point_position(b, PointKind::Midpoint),
            ) {
                (true, Some(ma), Some(mb)) => close(ma, mb),
                _ => false,
            }
        }
        _ => false,
    }
}

fn project_proxy_offset(rctx: &mut RelationCtx<'_, '_>, raw_pairs: &[(u32, u32)]) -> MemberOutcome {
    let mut entries = Vec::with_capacity(raw_pairs.len());
    for &(src, dst) in raw_pairs {
        let Some((id_d, cd)) = rctx.sketch.curves.get(&dst) else {
            return MemberOutcome::Unread(rctx.missing_operand_reason(&[src, dst]));
        };
        if !is_curve(cd) {
            return MemberOutcome::Unread("unsupported operand type");
        }
        if rctx.out.derived.contains_key(id_d) {
            return MemberOutcome::Unread("conflicting derived operand");
        }
        let Some(projected) = origin_proxy::resolve_projected_curve(
            rctx.cluster,
            rctx.types,
            &rctx.sketch.frame,
            src,
        ) else {
            return MemberOutcome::Unread("proxy operand");
        };
        let exact = same_planar_curve(&projected.curve, cd);
        entries.push((id_d.clone(), cd, projected, exact));
    }
    if entries.iter().all(|(_, _, _, exact)| *exact) {
        for (id_d, _, projected, _) in entries {
            rctx.out.derived.insert(
                id_d,
                Derivation::new(DerivationMode::Project, projected.source),
            );
        }
        return MemberOutcome::Emitted;
    }
    let mut distances = Vec::with_capacity(entries.len());
    for (_, cd, projected, _) in &entries {
        let Some(dist) = signed_offset(&projected.curve, cd) else {
            return MemberOutcome::Disagrees("offset pair is not parallel or concentric");
        };
        distances.push(dist);
    }
    let Some(&first) = distances.first() else {
        return MemberOutcome::Unread("unexpected record length");
    };
    if distances
        .iter()
        .any(|&d| !d.is_finite() || (d.abs() - first.abs()).abs() > EPS_OFFSET_MM)
    {
        return MemberOutcome::Disagrees("offset pairs have unequal distances");
    }
    if first.abs() <= EPS_OFFSET_MM {
        return MemberOutcome::Unread("offset pair endpoints do not match");
    }
    let mut lengths = Vec::with_capacity(distances.len());
    for dist in distances {
        let Some(length) = Length::new(dist) else {
            return MemberOutcome::Unread("invalid offset distance");
        };
        lengths.push(length);
    }
    for ((id_d, _, projected, _), length) in entries.into_iter().zip(lengths) {
        rctx.out.derived.insert(
            id_d,
            Derivation::new(
                DerivationMode::Offset {
                    distance: Dimension::Literal(length),
                },
                projected.source,
            ),
        );
    }
    MemberOutcome::Emitted
}

fn project_offset(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    let Some((rows, _)) = crate::counted_rows(
        b,
        offset_cns_2d::COUNT,
        OFFSET_FIRST_ENTRY,
        OFFSET_ENTRY_LEN,
    )
    .filter(|(rows, _)| {
        !rows.is_empty() && rows.len().checked_add(OFFSET_MIN_LEN) == Some(b.len())
    }) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let Some(count) = rows.len().checked_div(OFFSET_ENTRY_LEN) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let mut raw_pairs = Vec::with_capacity(count);
    let mut all_sources = Vec::with_capacity(count);
    let mut sources = BTreeSet::new();
    let mut results = BTreeSet::new();
    let mut sketch_sources = 0usize;
    let mut proxy_sources = 0usize;
    for row in rows.chunks_exact(OFFSET_ENTRY_LEN) {
        let (Some(src), Some(dst), Some(zero)) = (
            View::u32_le_at(row, 0),
            View::u32_le_at(row, 4),
            View::u32_le_at(row, 8),
        ) else {
            return Ok(MemberOutcome::Unread("unexpected record length"));
        };
        if zero != 0 || src == dst || !results.insert(dst) {
            return Ok(MemberOutcome::Unread("unsupported offset pair layout"));
        }
        if rctx.sketch.curves.contains_key(&src) {
            sketch_sources = sketch_sources
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("offset source count overflows"))?;
        } else if rctx
            .cluster
            .object_of_class(rctx.types, src, PROXY_CLASS)
            .is_some()
        {
            proxy_sources = proxy_sources
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("offset proxy source count overflows"))?;
        }
        all_sources.push(src);
        sources.insert(src);
        raw_pairs.push((src, dst));
    }
    if proxy_sources == count {
        return Ok(project_proxy_offset(rctx, &raw_pairs));
    }
    if sketch_sources != count {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&all_sources),
        ));
    }
    let mut pairs = Vec::with_capacity(count);
    let mut distances = Vec::with_capacity(count);
    for &(src, dst) in &raw_pairs {
        let (Some((id_s, cs)), Some((id_d, cd))) =
            (rctx.sketch.curves.get(&src), rctx.sketch.curves.get(&dst))
        else {
            return Ok(MemberOutcome::Unread(
                rctx.missing_operand_reason(&[src, dst]),
            ));
        };
        if !is_curve(cs) || !is_curve(cd) {
            return Ok(MemberOutcome::Unread("unsupported operand type"));
        }
        let Some(dist) = signed_offset(cs, cd) else {
            return Ok(MemberOutcome::Disagrees(
                "offset pair is not parallel or concentric",
            ));
        };
        distances.push(dist);
        pairs.push([id_s.clone(), id_d.clone()]);
    }
    if sources.iter().any(|src| results.contains(src)) {
        return Ok(MemberOutcome::Unread("chained offset pairs"));
    }
    let Some(&first) = distances.first() else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let same_sign = distances
        .iter()
        .all(|&d| d.is_finite() && (d - first).abs() <= EPS_OFFSET_MM);
    if !same_sign {
        if !distances
            .iter()
            .all(|&d| d.is_finite() && (d.abs() - first.abs()).abs() <= EPS_OFFSET_MM)
        {
            return Ok(MemberOutcome::Disagrees(
                "offset pairs have unequal distances",
            ));
        }
        let Some(primary) = Length::new(first) else {
            return Ok(MemberOutcome::Unread("invalid offset distance"));
        };
        let Some(opposite) = Length::new(-first) else {
            return Ok(MemberOutcome::Unread("invalid offset distance"));
        };
        let mut aligned = Vec::new();
        let mut reversed = Vec::new();
        for (pair, &dist) in pairs.into_iter().zip(&distances) {
            if (dist - first).abs() <= EPS_OFFSET_MM {
                aligned.push(pair);
            } else {
                reversed.push(pair);
            }
        }
        for (idx, group, length) in [(0_u32, aligned, primary), (1_u32, reversed, opposite)] {
            rctx.emit(
                constraint_id_indexed(rctx.source_profile, object.id, idx),
                "project Solid Edge sketch offset constraint",
                SketchRelation::Offset(SketchOffset {
                    pairs: group,
                    ..SketchOffset::new(Dimension::Literal(length))
                }),
            )?;
        }
        return Ok(MemberOutcome::Emitted);
    }
    let Some(length) = Length::new(first) else {
        return Ok(MemberOutcome::Unread("invalid offset distance"));
    };
    rctx.emit(
        constraint_id(rctx.source_profile, object.id),
        "project Solid Edge sketch offset constraint",
        SketchRelation::Offset(SketchOffset {
            pairs,
            ..SketchOffset::new(Dimension::Literal(length))
        }),
    )?;
    Ok(MemberOutcome::Emitted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

    fn pt(u: f64, v: f64) -> FinitePoint2 {
        FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, v)).expect("finite point")
    }

    #[test]
    fn clamped_splines_have_a_signed_offset() {
        let spline = |v: f64| {
            PlanarCurve::Nurbs(
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    vec![pt(0.0, v), pt(5.0, v), pt(10.0, v)],
                    None,
                    false,
                )
                .expect("nurbs"),
            )
        };
        let distance = signed_offset(&spline(0.0), &spline(2.0)).expect("offset splines");
        assert!((distance - 2.0).abs() < 1e-9);
    }

    #[test]
    fn tangent_error_checks_ellipse_and_refuses_nurbs() {
        let ellipse = PlanarCurve::Ellipse {
            center: pt(0.0, 0.0),
            major: UnitVector2::new([1.0, 0.0]).expect("unit axis"),
            radii: [
                PositiveLength::new(10.0).expect("a"),
                PositiveLength::new(5.0).expect("b"),
            ],
            range: None,
        };
        let tangent_arc = PlanarCurve::Arc {
            center: pt(0.0, 7.0),
            radius: PositiveLength::new(2.0).expect("r"),
            start: Angle::new(-std::f64::consts::FRAC_PI_2).expect("s"),
            end: Angle::new(0.0).expect("e"),
        };
        let err = tangent_error(&ellipse, &tangent_arc).expect("ellipse checked");
        assert!(err < EPS_TAN_MM, "expected tangent ellipse, got {err}");

        let bad_arc = PlanarCurve::Arc {
            center: pt(2.0, 7.0),
            radius: PositiveLength::new(2.0).expect("r"),
            start: Angle::new(-std::f64::consts::FRAC_PI_2).expect("s"),
            end: Angle::new(0.0).expect("e"),
        };
        let err = tangent_error(&ellipse, &bad_arc).expect("ellipse checked");
        assert!(err > EPS_TAN_MM, "expected non-tangent ellipse, got {err}");

        let nurbs = PlanarCurve::Nurbs(
            cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![pt(0.0, 0.0), pt(1.0, 0.0)],
                None,
                false,
            )
            .expect("nurbs"),
        );
        assert!(tangent_error(&nurbs, &tangent_arc).is_err());
    }
}
