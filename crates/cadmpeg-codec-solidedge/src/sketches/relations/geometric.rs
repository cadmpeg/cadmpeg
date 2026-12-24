// SPDX-License-Identifier: Apache-2.0
//! Geometric sketch relation constraints (`docs/formats/solidedge.md` §5.5).

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    Contact, Operand, PlanarCurve, SketchOffset, SketchRelation,
};
use cadmpeg_ir::scalar::Length;

use super::super::current_members::curve_ends;
use super::{
    aligned_to_x, constraint_id, constraint_id_indexed, make_constraint, Keypoints, PointKind,
    ProjectedRelations, SketchContext,
};
use crate::layout::{fillet_cns_2d, fix_2d, offset_cns_2d, orientation_2d, pair_relation_2d};
use crate::psm::Object;

const HORIZ_CLASS: &str = "CLSID_JHoriz2d";
const VERT_CLASS: &str = "CLSID_JVert2d";
const PERPENDICULAR_CLASS: &str = "CLSID_JPerpendicular2d";
const TANGENT_CLASS: &str = "CLSID_JTangent2d";
const EQUAL_CLASS: &str = "CLSID_JEqual2d";
const CONCENTRIC_CLASS: &str = "CLSID_JConcentric2d";
const PARALLEL_CLASS: &str = "CLSID_JParallel2d";
const FIX_CLASS: &str = "CLSID_JFix2d";
const FILLET_CLASS: &str = "CLSID_JFilletCns2d";
const OFFSET_CLASS: &str = "CLSID_JOffsetCns2d";

/// Whole-entity selector tail stored at bytes 12..30 of `CLSID_JFix2d`.
const FIX_WHOLE_ENTITY: [u8; 18] = [
    0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x40,
    0x00, 0x00,
];

/// First entry offset and entry stride of `CLSID_JOffsetCns2d` (§5.5).
const OFFSET_FIRST_ENTRY: usize = 40;
const OFFSET_ENTRY_LEN: usize = 12;
const OFFSET_MIN_LEN: usize = 42;

/// Distance tolerance in millimetres for fillet endpoint contact and uniform offset.
const EPS_DIST_MM: f64 = 1e-4;
const EPS_OFFSET_MM: f64 = 1e-3;
const EPS_PARALLEL: f64 = 1e-5;

pub(super) fn project_member(
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    keypoints: &mut Keypoints,
    class: &str,
    object: &Object<'_>,
    out: &mut ProjectedRelations,
) -> Result<Option<bool>, CodecError> {
    let result = match class {
        HORIZ_CLASS => project_orientation(ctx, sketch, object, false, out)?,
        VERT_CLASS => project_orientation(ctx, sketch, object, true, out)?,
        PERPENDICULAR_CLASS => project_pair(ctx, sketch, object, PairKind::Perpendicular, out)?,
        TANGENT_CLASS => project_pair(ctx, sketch, object, PairKind::Tangent, out)?,
        EQUAL_CLASS => project_pair(ctx, sketch, object, PairKind::Equal, out)?,
        CONCENTRIC_CLASS => project_pair(ctx, sketch, object, PairKind::Concentric, out)?,
        PARALLEL_CLASS => project_pair(ctx, sketch, object, PairKind::Parallel, out)?,
        FIX_CLASS => project_fix(ctx, sketch, object, out)?,
        FILLET_CLASS => project_fillet(ctx, sketch, keypoints, object, out)?,
        OFFSET_CLASS => project_offset(ctx, sketch, object, out)?,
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
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    object: &Object<'_>,
    vertical: bool,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    let b = object.bytes;
    if b.len() != orientation_2d::LEN {
        return Ok(false);
    }
    let (Some(entity), Some(ref_entity), Some(dx), Some(dy)) = (
        View::u32_le_at(b, orientation_2d::ENTITY),
        View::u32_le_at(b, orientation_2d::REF_ENTITY),
        View::f64_le_at(b, orientation_2d::DIR_X),
        View::f64_le_at(b, orientation_2d::DIR_Y),
    ) else {
        return Ok(false);
    };
    if ref_entity != 0 || !aligned_to_x(dx, dy) {
        return Ok(false);
    }
    let Some((id, curve)) = sketch.curves.get(&entity) else {
        return Ok(false);
    };
    if !is_line(curve) {
        return Ok(false);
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
    ctx.charge_entities(1, "project Solid Edge sketch orientation constraint")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, object.id),
        sketch.sketch.clone(),
        relation,
    ));
    Ok(true)
}

fn project_pair(
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    object: &Object<'_>,
    kind: PairKind,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    let b = object.bytes;
    if b.len() != pair_relation_2d::LEN {
        return Ok(false);
    }
    let (Some(first), Some(second)) = (
        View::u32_le_at(b, pair_relation_2d::FIRST),
        View::u32_le_at(b, pair_relation_2d::SECOND),
    ) else {
        return Ok(false);
    };
    if first == second {
        return Ok(false);
    }
    let (Some((id_a, ca)), Some((id_b, cb))) =
        (sketch.curves.get(&first), sketch.curves.get(&second))
    else {
        return Ok(false);
    };
    let a = Operand::Entity(id_a.clone());
    let b = Operand::Entity(id_b.clone());
    let relation = match kind {
        PairKind::Perpendicular => SketchRelation::Perpendicular { a, b },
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
        _ => return Ok(false),
    };
    ctx.charge_entities(1, "project Solid Edge sketch pair constraint")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, object.id),
        sketch.sketch.clone(),
        relation,
    ));
    Ok(true)
}

fn project_fix(
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    object: &Object<'_>,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    let b = object.bytes;
    if b.len() != fix_2d::LEN {
        return Ok(false);
    }
    let Some(entity) = View::u32_le_at(b, fix_2d::ENTITY) else {
        return Ok(false);
    };
    if b.get(12..30) != Some(&FIX_WHOLE_ENTITY[..]) {
        return Ok(false);
    }
    let Some((id, _)) = sketch.curves.get(&entity) else {
        return Ok(false);
    };
    ctx.charge_entities(1, "project Solid Edge sketch fix constraint")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, object.id),
        sketch.sketch.clone(),
        SketchRelation::Fixed {
            of: Operand::Entity(id.clone()),
        },
    ));
    Ok(true)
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
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    keypoints: &mut Keypoints,
    object: &Object<'_>,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    let b = object.bytes;
    if b.len() != fillet_cns_2d::LEN {
        return Ok(false);
    }
    let (Some(first), Some(arc), Some(second)) = (
        View::u32_le_at(b, fillet_cns_2d::FIRST),
        View::u32_le_at(b, fillet_cns_2d::ARC),
        View::u32_le_at(b, fillet_cns_2d::SECOND),
    ) else {
        return Ok(false);
    };
    let (Some((id_a, ca)), Some((id_arc, carc)), Some((id_b, cb))) = (
        sketch.curves.get(&first),
        sketch.curves.get(&arc),
        sketch.curves.get(&second),
    ) else {
        return Ok(false);
    };
    if !matches!(carc, PlanarCurve::Arc { .. }) || !is_curve(ca) || !is_curve(cb) {
        return Ok(false);
    }
    let pairs = [
        (first, id_a, ca, arc, id_arc, carc, 0_u32),
        (arc, id_arc, carc, second, id_b, cb, 1_u32),
    ];
    for (m1, id1, c1, m2, id2, c2, idx) in pairs {
        let contact = match shared_end_pair(c1, c2) {
            Some((k1, k2)) => {
                match (
                    keypoints.plan_canonical(sketch, m1, k1),
                    keypoints.plan_canonical(sketch, m2, k2),
                ) {
                    (Some(p1), Some(p2)) => {
                        let e1 = keypoints.realize(ctx, p1, out)?;
                        let e2 = keypoints.realize(ctx, p2, out)?;
                        Some(Contact::Ends([e1, e2]))
                    }
                    _ => None,
                }
            }
            None => None,
        };
        ctx.charge_entities(1, "project Solid Edge sketch fillet tangent constraint")?;
        out.constraints.push(make_constraint(
            constraint_id_indexed(sketch.profile, object.id, idx),
            sketch.sketch.clone(),
            SketchRelation::Tangent {
                a: Operand::Entity(id1.clone()),
                b: Operand::Entity(id2.clone()),
                contact,
            },
        ));
    }
    Ok(true)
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
    ctx: &DecodeContext<'_>,
    sketch: &SketchContext,
    object: &Object<'_>,
    out: &mut ProjectedRelations,
) -> Result<bool, CodecError> {
    let b = object.bytes;
    if b.len() < OFFSET_MIN_LEN {
        return Ok(false);
    }
    let Some(count) = View::u32_le_at(b, offset_cns_2d::COUNT) else {
        return Ok(false);
    };
    let Ok(count) = usize::try_from(count) else {
        return Ok(false);
    };
    let expected = count
        .checked_mul(OFFSET_ENTRY_LEN)
        .and_then(|n| n.checked_add(OFFSET_MIN_LEN));
    if count == 0 || expected != Some(b.len()) {
        return Ok(false);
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
            return Ok(false);
        };
        if zero != 0 || src == dst || !results.insert(dst) {
            return Ok(false);
        }
        sources.insert(src);
        let (Some((id_s, cs)), Some((id_d, cd))) =
            (sketch.curves.get(&src), sketch.curves.get(&dst))
        else {
            return Ok(false);
        };
        if !is_curve(cs) || !is_curve(cd) {
            return Ok(false);
        }
        let Some(dist) = signed_offset(cs, cd) else {
            return Ok(false);
        };
        distances.push(dist);
        pairs.push([id_s.clone(), id_d.clone()]);
    }
    if sources.iter().any(|src| results.contains(src)) {
        return Ok(false);
    }
    let Some(&first) = distances.first() else {
        return Ok(false);
    };
    if distances
        .iter()
        .any(|&d| !d.is_finite() || (d - first).abs() > EPS_OFFSET_MM)
    {
        return Ok(false);
    }
    let Some(length) = Length::new(first) else {
        return Ok(false);
    };
    ctx.charge_entities(1, "project Solid Edge sketch offset constraint")?;
    out.constraints.push(make_constraint(
        constraint_id(sketch.profile, object.id),
        sketch.sketch.clone(),
        SketchRelation::Offset(SketchOffset {
            pairs,
            distance: Dimension::Literal(length),
        }),
    ));
    Ok(true)
}
