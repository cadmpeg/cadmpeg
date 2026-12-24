// SPDX-License-Identifier: Apache-2.0
//! Geometric sketch relation constraints (`docs/formats/solidedge.md` §5.5).

use std::collections::BTreeSet;

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    Contact, Operand, PlanarCurve, SketchOffset, SketchRelation,
};
use cadmpeg_ir::scalar::Length;

use super::super::current_members::curve_ends;
use super::{
    aligned_to_x, constraint_id, constraint_id_indexed, make_constraint, MemberOutcome, PointKind,
    RelationCtx,
};
use crate::layout::{
    fillet_cns_2d, fix_2d, offset_cns_2d, orientation_2d, pair_relation_2d, symmetric_2d,
};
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

/// Whole-entity selector tail stored at `fix_2d::TAIL` of `CLSID_JFix2d`.
const FIX_WHOLE_ENTITY: [u8; 18] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x40,
    0x00, 0x00,
];

/// First entry offset and entry stride of `CLSID_JOffsetCns2d` (§5.5).
const OFFSET_FIRST_ENTRY: usize = 40;
const OFFSET_ENTRY_LEN: usize = 12;
const OFFSET_MIN_LEN: usize = 42;

/// Distance tolerance in millimetres for fillet endpoint contact, tangency, and uniform offset.
const EPS_DIST_MM: f64 = 1e-4;
const EPS_TAN_MM: f64 = 1e-2;
const EPS_OFFSET_MM: f64 = 1e-3;
const EPS_PARALLEL: f64 = 1e-5;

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

fn is_line(curve: &PlanarCurve) -> bool {
    matches!(curve, PlanarCurve::Line { .. })
}

fn is_circular(curve: &PlanarCurve) -> bool {
    matches!(curve, PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. })
}

fn is_circular_or_elliptic(curve: &PlanarCurve) -> bool {
    is_circular(curve) || matches!(curve, PlanarCurve::Ellipse { .. })
}

fn is_curve(curve: &PlanarCurve) -> bool {
    !matches!(curve, PlanarCurve::Point(_))
}

fn project_orientation(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    vertical: bool,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    if b.len() != orientation_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(entity), Some(ref_entity), Some(dx), Some(dy)) = (
        View::u32_le_at(b, orientation_2d::ENTITY),
        View::u32_le_at(b, orientation_2d::REF_ENTITY),
        View::f64_le_at(b, orientation_2d::DIR_X),
        View::f64_le_at(b, orientation_2d::DIR_Y),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if ref_entity != 0 {
        return Ok(MemberOutcome::Unread("non-zero reference entity"));
    }
    if !aligned_to_x(dx, dy) {
        return Ok(MemberOutcome::Unread("rotated reference direction"));
    }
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
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch orientation constraint")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.source_profile, object.id),
        rctx.sketch.sketch.clone(),
        relation,
    ));
    Ok(MemberOutcome::Emitted)
}

fn project_pair(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    kind: PairKind,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    if b.len() != pair_relation_2d::LEN {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let (Some(first), Some(second)) = (
        View::u32_le_at(b, pair_relation_2d::FIRST),
        View::u32_le_at(b, pair_relation_2d::SECOND),
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if first == second {
        return Ok(MemberOutcome::Unread("self-referencing pair"));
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
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch pair constraint")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.source_profile, object.id),
        rctx.sketch.sketch.clone(),
        relation,
    ));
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
    let Some(entity) = View::u32_le_at(b, fix_2d::ENTITY) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if b.get(fix_2d::TAIL..fix_2d::LEN) != Some(&FIX_WHOLE_ENTITY[..]) {
        return Ok(MemberOutcome::Unread("unsupported fix selector"));
    }
    let Some((id, _)) = rctx.sketch.curves.get(&entity) else {
        return Ok(MemberOutcome::Unread(
            rctx.missing_operand_reason(&[entity]),
        ));
    };
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch fix constraint")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.source_profile, object.id),
        rctx.sketch.sketch.clone(),
        SketchRelation::Fixed {
            of: Operand::Entity(id.clone()),
        },
    ));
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

fn curve_midpoint(curve: &PlanarCurve) -> Option<(f64, f64)> {
    match curve {
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let c = center.get();
            let mid = 0.5 * (start.get() + end.get());
            Some((
                c.u + radius.get() * mid.cos(),
                c.v + radius.get() * mid.sin(),
            ))
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii: [first, second],
            range: Some([start, end]),
        } => {
            let c = center.get();
            let [x, y] = major.get();
            let mid = 0.5 * (start.get() + end.get());
            let along = first.get() * mid.cos();
            let across = second.get() * mid.sin();
            Some((c.u + along * x - across * y, c.v + along * y + across * x))
        }
        _ => None,
    }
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
        match (curve_midpoint(a), curve_midpoint(b)) {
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
    if b.get(symmetric_2d::SECOND + 4..symmetric_2d::SELECTOR) != Some(&[0, 0]) {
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
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch symmetric constraint")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.source_profile, object.id),
        rctx.sketch.sketch.clone(),
        SketchRelation::Symmetric {
            a: Operand::Entity(id_a.clone()),
            b: Operand::Entity(id_b.clone()),
            about: Operand::Entity(id_ax.clone()),
        },
    ));
    Ok(MemberOutcome::Emitted)
}

fn tangent_error(curve: &PlanarCurve, arc: &PlanarCurve) -> Option<f64> {
    let PlanarCurve::Arc { center, radius, .. } = arc else {
        return None;
    };
    let (ac, ar) = (center.get(), radius.get());
    match curve {
        PlanarCurve::Line { start, end } => {
            let (a, b) = (start.get(), end.get());
            let (dx, dy) = (b.u - a.u, b.v - a.v);
            let len = dx.hypot(dy);
            if len <= EPS_DIST_MM {
                return None;
            }
            let dist = ((ac.u - a.u) * -dy + (ac.v - a.v) * dx).abs() / len;
            Some((dist - ar).abs())
        }
        PlanarCurve::Circle {
            center: cc,
            radius: cr,
        }
        | PlanarCurve::Arc {
            center: cc,
            radius: cr,
            ..
        } => {
            let cc = cc.get();
            let cd = (cc.u - ac.u).hypot(cc.v - ac.v);
            Some(
                (cd - (cr.get() + ar))
                    .abs()
                    .min((cd - (cr.get() - ar).abs()).abs()),
            )
        }
        _ => None,
    }
}

fn shared_end_pair(ca: &PlanarCurve, cb: &PlanarCurve) -> Option<(PointKind, PointKind)> {
    let [a0, a1] = curve_ends(ca).ok()??;
    let [b0, b1] = curve_ends(cb).ok()??;
    let cands = [
        (a0, PointKind::Start, b0, PointKind::Start),
        (a0, PointKind::Start, b1, PointKind::End),
        (a1, PointKind::End, b0, PointKind::Start),
        (a1, PointKind::End, b1, PointKind::End),
    ];
    for (pa, ka, pb, kb) in cands {
        if (pa.0 - pb.0).hypot(pa.1 - pb.1) <= EPS_DIST_MM {
            return Some((ka, kb));
        }
    }
    None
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
    if tangent_error(ca, carc).is_some_and(|err| err > EPS_TAN_MM)
        || tangent_error(cb, carc).is_some_and(|err| err > EPS_TAN_MM)
    {
        return Ok(MemberOutcome::Disagrees(
            "fillet arc is not tangent to neighbor",
        ));
    }
    let (id_a, id_arc, id_b) = (id_a.clone(), id_arc.clone(), id_b.clone());
    let contact_a = match shared_end_pair(ca, carc) {
        Some((k1, k2)) => {
            match (
                rctx.keypoints.plan_canonical(rctx.sketch, first, k1),
                rctx.keypoints.plan_canonical(rctx.sketch, arc, k2),
            ) {
                (Some(p1), Some(p2)) => {
                    let e1 = rctx.keypoints.realize(rctx.ctx, p1, rctx.out)?;
                    let e2 = rctx.keypoints.realize(rctx.ctx, p2, rctx.out)?;
                    Some(Contact::Ends([e1, e2]))
                }
                _ => None,
            }
        }
        None => None,
    };
    let contact_b = match shared_end_pair(carc, cb) {
        Some((k1, k2)) => {
            match (
                rctx.keypoints.plan_canonical(rctx.sketch, arc, k1),
                rctx.keypoints.plan_canonical(rctx.sketch, second, k2),
            ) {
                (Some(p1), Some(p2)) => {
                    let e1 = rctx.keypoints.realize(rctx.ctx, p1, rctx.out)?;
                    let e2 = rctx.keypoints.realize(rctx.ctx, p2, rctx.out)?;
                    Some(Contact::Ends([e1, e2]))
                }
                _ => None,
            }
        }
        None => None,
    };
    for (id1, id2, contact, idx) in [
        (id_a, id_arc.clone(), contact_a, 0_u32),
        (id_arc, id_b, contact_b, 1_u32),
    ] {
        rctx.ctx
            .charge_entities(1, "project Solid Edge sketch fillet tangent constraint")?;
        rctx.out.constraints.push(make_constraint(
            constraint_id_indexed(rctx.source_profile, object.id, idx),
            rctx.sketch.sketch.clone(),
            SketchRelation::Tangent {
                a: Operand::Entity(id1),
                b: Operand::Entity(id2),
                contact,
            },
        ));
    }
    Ok(MemberOutcome::Emitted)
}

/// Signed distance from `src` to `dst` along `src`'s left normal in millimetres.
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
            let (nx, ny) = (-uy, ux);
            Some((d0.u - s0.u) * nx + (d0.v - s0.v) * ny)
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
            if (sc.u - dc.u).hypot(sc.v - dc.v) > EPS_DIST_MM {
                return None;
            }
            Some(sr.get() - dr.get())
        }
        _ => None,
    }
}

fn project_offset(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    let Some(remaining) = b.len().checked_sub(OFFSET_MIN_LEN) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let Some(raw_count) = View::u32_le_at(b, offset_cns_2d::COUNT) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    let Some(count) = bounded_len(u64::from(raw_count), OFFSET_ENTRY_LEN, remaining) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if count == 0 || count * OFFSET_ENTRY_LEN != remaining {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    }
    let mut pairs = Vec::with_capacity(count);
    let mut sources = BTreeSet::new();
    let mut results = BTreeSet::new();
    let mut distances = Vec::with_capacity(count);
    for index in 0..count {
        let base = OFFSET_FIRST_ENTRY + index * OFFSET_ENTRY_LEN;
        let (Some(src), Some(dst), Some(zero)) = (
            View::u32_le_at(b, base),
            View::u32_le_at(b, base + 4),
            View::u32_le_at(b, base + 8),
        ) else {
            return Ok(MemberOutcome::Unread("unexpected record length"));
        };
        if zero != 0 || src == dst || !results.insert(dst) {
            return Ok(MemberOutcome::Unread("unsupported offset pair layout"));
        }
        sources.insert(src);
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
    if distances
        .iter()
        .any(|&d| !d.is_finite() || (d - first).abs() > EPS_OFFSET_MM)
    {
        if distances
            .iter()
            .all(|&d| d.is_finite() && (d.abs() - first.abs()).abs() <= EPS_OFFSET_MM)
        {
            return Ok(MemberOutcome::Unread(
                "offset pairs have conflicting signed directions",
            ));
        }
        return Ok(MemberOutcome::Disagrees(
            "offset pairs have unequal distances",
        ));
    }
    let Some(length) = Length::new(first) else {
        return Ok(MemberOutcome::Unread("invalid offset distance"));
    };
    rctx.ctx
        .charge_entities(1, "project Solid Edge sketch offset constraint")?;
    rctx.out.constraints.push(make_constraint(
        constraint_id(rctx.source_profile, object.id),
        rctx.sketch.sketch.clone(),
        SketchRelation::Offset(SketchOffset {
            pairs,
            distance: Dimension::Literal(length),
        }),
    ));
    Ok(MemberOutcome::Emitted)
}
