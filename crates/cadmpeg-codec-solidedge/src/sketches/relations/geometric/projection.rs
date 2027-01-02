// SPDX-License-Identifier: Apache-2.0
//! Links from a projected model edge to its sketch curve
//! (`docs/formats/solidedge.md` §5.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, Operand, PlanarCurve, SketchRelation,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

use super::super::super::current_members::curve_ends;
use super::super::origin_proxy::{self, ProjectedOffsetCurve};
use super::super::projected;
use super::super::{constraint_id_indexed, point_position, MemberOutcome, PointKind, RelationCtx};
use super::{is_circular, is_curve, is_line, signed_offset, EPS_OFFSET_MM};
use crate::layout::{link_cns_2d, link_cns_2d_long, offset_cns_2d};
use crate::proxy::PROXY_CLASS;
use crate::psm::Object;
use crate::units::MM_PER_M;

const LINK_LINE: u32 = 1;
const LINK_ARC: u32 = 4;
const LINK_ELLIPTICAL_ARC: u32 = 5;

/// The values of the last word of the longer link record.
const LINK_LAST_WORDS: [u32; 2] = [0, 4];

/// The word of an offset record whose sources are projected curves.
const SOURCE_PROJECTED: u32 = 1;

/// The length tolerance in metres, which also applies to the stored knots.
const EPS_KNOT: f64 = EPS_OFFSET_MM / MM_PER_M;

const OTHER_KNOTS: &str = "the saved spline has other knots than the projected spline";

/// A sketch curve and the projected curve that its proxy embeds.
struct Link<'s> {
    id: SketchEntityId,
    curve: &'s PlanarCurve,
    projected: ProjectedOffsetCurve,
    /// Whether the proxy has the variant byte of an older save.
    older_variant: bool,
}

/// Whether an offset record states that its sources are projected curves.
pub(super) fn has_projected_source_kind(bytes: &[u8]) -> bool {
    View::u32_le_at(bytes, offset_cns_2d::SOURCE_KIND) == Some(SOURCE_PROJECTED)
}

/// Whether an offset record states the distance zero.
pub(super) fn has_zero_distance(bytes: &[u8]) -> bool {
    View::f64_le_at(bytes, offset_cns_2d::DISTANCE)
        .is_some_and(|distance| (distance * MM_PER_M).abs() <= EPS_OFFSET_MM)
}

/// How much of the projected curve a sketch curve on it states.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Extent {
    Whole,
    OtherEnds,
    /// Both curves are splines, and their knots do not decide which part the
    /// sketch curve is.
    OtherKnots,
}

impl Link<'_> {
    fn derivation(self, mode: DerivationMode) -> (SketchEntityId, Derivation) {
        (self.id, Derivation::new(mode, self.projected.source))
    }

    fn is_whole(&self) -> bool {
        same_planar_curve(&self.projected.curve, self.curve)
    }

    /// `None` for a sketch curve that is not on the projected curve.
    fn extent(&self) -> Option<Extent> {
        if let (PlanarCurve::Nurbs(projected), PlanarCurve::Nurbs(saved)) =
            (&self.projected.curve, self.curve)
        {
            return match compare_splines(projected, saved) {
                SplineMatch::Same => Some(Extent::Whole),
                SplineMatch::OtherPoles => None,
                SplineMatch::OtherKnots => Some(Extent::OtherKnots),
            };
        }
        if self.is_whole() {
            Some(Extent::Whole)
        } else {
            on_same_carrier(&self.projected.curve, self.curve).then_some(Extent::OtherEnds)
        }
    }
}

/// How two splines agree, in the same or in the reversed direction.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SplineMatch {
    Same,
    OtherPoles,
    OtherKnots,
}

fn compare_splines(a: &PcurveNurbs, b: &PcurveNurbs) -> SplineMatch {
    let (a_knots, b_knots) = (a.knots().as_slice(), b.knots().as_slice());
    let (a_poles, b_poles) = (a.pole_rows().raw_points(), b.pole_rows().raw_points());
    if a_knots.len() != b_knots.len() || a_poles.len() != b_poles.len() {
        return SplineMatch::OtherKnots;
    }
    let forward = a_knots
        .iter()
        .zip(b_knots)
        .all(|(a, b)| (a - b).abs() <= EPS_KNOT);
    let reversed = a_knots
        .first()
        .zip(b_knots.last())
        .is_some_and(|(first, last)| {
            a_knots
                .iter()
                .zip(b_knots.iter().rev())
                .all(|(a, b)| ((a - first) - (last - b)).abs() <= EPS_KNOT)
        });
    if !forward && !reversed {
        return SplineMatch::OtherKnots;
    }
    let close = |(p, q): (&Point2, &Point2)| (p.u - q.u).hypot(p.v - q.v) <= EPS_OFFSET_MM;
    if (forward && a_poles.iter().zip(&b_poles).all(close))
        || (reversed && a_poles.iter().zip(b_poles.iter().rev()).all(close))
    {
        SplineMatch::Same
    } else {
        SplineMatch::OtherPoles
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
        (PlanarCurve::Nurbs(a), PlanarCurve::Nurbs(b)) => {
            compare_splines(a, b) == SplineMatch::Same
        }
        _ => false,
    }
}

/// Whether two curves are parts of one line or of one circle.
fn on_same_carrier(a: &PlanarCurve, b: &PlanarCurve) -> bool {
    match (a, b) {
        (PlanarCurve::Line { .. }, PlanarCurve::Line { .. }) => {
            signed_offset(a, b).is_some_and(|distance| distance.abs() <= EPS_OFFSET_MM)
        }
        (
            PlanarCurve::Circle {
                center: ac,
                radius: ar,
            }
            | PlanarCurve::Arc {
                center: ac,
                radius: ar,
                ..
            },
            PlanarCurve::Circle {
                center: bc,
                radius: br,
            }
            | PlanarCurve::Arc {
                center: bc,
                radius: br,
                ..
            },
        ) => {
            let (ac, bc) = (ac.get(), bc.get());
            (ac.u - bc.u).hypot(ac.v - bc.v) <= EPS_OFFSET_MM
                && (ar.get() - br.get()).abs() <= EPS_OFFSET_MM
        }
        _ => false,
    }
}

fn resolve<'s>(
    rctx: &RelationCtx<'s, '_>,
    source: u32,
    result: u32,
) -> Result<Link<'s>, &'static str> {
    let sketch = rctx.sketch;
    let Some((id, curve)) = sketch.curves.get(&result) else {
        return Err(rctx.missing_operand_reason(&[source, result]));
    };
    if !is_curve(curve) {
        return Err("unsupported operand type");
    }
    if rctx.out.derived.contains_key(id) {
        return Err("conflicting derived operand");
    }
    let projected =
        origin_proxy::resolve_projected_curve(rctx.cluster, rctx.types, &sketch.frame, source)
            .ok_or("proxy operand")?;
    Ok(Link {
        id: id.clone(),
        curve,
        projected,
        older_variant: origin_proxy::has_older_variant(rctx.cluster, rctx.types, source),
    })
}

/// Counts a record that states its links and uses a proxy with the variant byte
/// of an older save.
fn count_older_variant(
    rctx: &mut RelationCtx<'_, '_>,
    older_variant: bool,
    outcome: MemberOutcome,
) -> Result<MemberOutcome, CodecError> {
    if matches!(outcome, MemberOutcome::Emitted) {
        projected::count_tag(rctx, older_variant)?;
    }
    Ok(outcome)
}

/// State each sketch curve as the projection of its source. A derived entity
/// is the whole projected curve, so a curve with other ends states the line or
/// the circle that it shares with the projected curve.
fn state_projections(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    links: Vec<Link<'_>>,
) -> Result<MemberOutcome, CodecError> {
    let Some(extents) = links.iter().map(Link::extent).collect::<Option<Vec<_>>>() else {
        return Ok(MemberOutcome::Disagrees(
            "the saved curve is not on the projected curve",
        ));
    };
    if extents.contains(&Extent::OtherKnots) {
        return Ok(MemberOutcome::Unread(OTHER_KNOTS));
    }
    let mut index = 0_u32;
    for (link, extent) in links.into_iter().zip(extents) {
        if extent == Extent::Whole {
            let (id, derivation) = link.derivation(DerivationMode::Project);
            rctx.out.derived.insert(id, derivation);
            continue;
        }
        rctx.out.projections_with_other_ends.insert(link.id.clone());
        let curve = Operand::Entity(link.id);
        let source = Operand::Model(Box::new(link.projected.source));
        let relations = if is_line(link.curve) {
            vec![SketchRelation::Collinear {
                a: curve,
                b: source,
            }]
        } else {
            vec![
                SketchRelation::Concentric {
                    a: curve.clone(),
                    b: source.clone(),
                },
                SketchRelation::Equal {
                    members: vec![curve, source],
                },
            ]
        };
        for relation in relations {
            rctx.emit(
                constraint_id_indexed(rctx.source_profile, object.id, index),
                "project Solid Edge projected curve relation",
                relation,
            )?;
            index = index
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("projected curve relation count overflows"))?;
        }
    }
    Ok(MemberOutcome::Emitted)
}

fn is_spline(curve: &PlanarCurve) -> bool {
    matches!(curve, PlanarCurve::Nurbs(_))
}

/// A `LinkCns` or `CLSID_JLinkCns2d` record (§5.5). The kind of a linked spline
/// is not known, so a kind without a meaning is assumed to be that of a spline
/// where both curves are splines.
pub(super) fn project_link(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
) -> Result<MemberOutcome, CodecError> {
    let b = object.bytes;
    let last_word = match b.len() {
        link_cns_2d::LEN => Some(0),
        link_cns_2d_long::LEN => View::u32_le_at(b, link_cns_2d_long::LAST_WORD),
        _ => return Ok(MemberOutcome::Unread("unexpected record length")),
    };
    let (Some(source), Some(result), Some(kind), Some(zeros), Some(last_word)) = (
        View::u32_le_at(b, link_cns_2d::SOURCE),
        View::u32_le_at(b, link_cns_2d::RESULT),
        View::u32_le_at(b, link_cns_2d::CURVE_KIND),
        b.get(link_cns_2d::ZEROS..link_cns_2d::LEN),
        last_word,
    ) else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if zeros.iter().any(|&byte| byte != 0) || !LINK_LAST_WORDS.contains(&last_word) {
        return Ok(MemberOutcome::Unread("unexpected record layout"));
    }
    let is_kind: fn(&PlanarCurve) -> bool = match kind {
        LINK_LINE => is_line,
        LINK_ARC => is_circular,
        LINK_ELLIPTICAL_ARC => |curve| matches!(curve, PlanarCurve::Ellipse { .. }),
        _ if matches!(
            rctx.sketch.curves.get(&result),
            Some((_, PlanarCurve::Nurbs(_)))
        ) =>
        {
            is_spline
        }
        _ => return Ok(MemberOutcome::Unread("unsupported link curve kind")),
    };
    if rctx
        .cluster
        .object_of_class(rctx.types, source, PROXY_CLASS)
        .is_none()
    {
        return Ok(MemberOutcome::Unread("link source is not a proxy"));
    }
    let link = match resolve(rctx, source, result) {
        Ok(link) => link,
        Err(reason) => return Ok(MemberOutcome::Unread(reason)),
    };
    if !is_kind(link.curve) {
        return Ok(MemberOutcome::Unread("unsupported operand type"));
    }
    let spline = is_spline(link.curve);
    if spline && !is_spline(&link.projected.curve) {
        return Ok(MemberOutcome::Unread("unsupported link curve kind"));
    }
    let older_variant = link.older_variant;
    let outcome = state_projections(rctx, object, vec![link])?;
    if spline && matches!(outcome, MemberOutcome::Emitted) {
        projected::count_operand(rctx)?;
    }
    count_older_variant(rctx, older_variant, outcome)
}

/// The pairs of a `CLSID_JOffsetCns2d` record whose sources are all proxies
/// (§5.5).
pub(super) fn project_proxy_offset(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    raw_pairs: &[(u32, u32)],
) -> Result<MemberOutcome, CodecError> {
    let mut links = Vec::new();
    for &(source, result) in raw_pairs {
        match resolve(rctx, source, result) {
            Ok(link) => links.push(link),
            Err(reason) => return Ok(MemberOutcome::Unread(reason)),
        }
    }
    let older_variant = links.iter().any(|link| link.older_variant);
    let outcome = state_offsets(rctx, object, links)?;
    count_older_variant(rctx, older_variant, outcome)
}

/// State each sketch curve as the projection or the offset of its source.
fn state_offsets(
    rctx: &mut RelationCtx<'_, '_>,
    object: &Object<'_>,
    links: Vec<Link<'_>>,
) -> Result<MemberOutcome, CodecError> {
    if links.iter().all(Link::is_whole) {
        rctx.out.derived.extend(
            links
                .into_iter()
                .map(|link| link.derivation(DerivationMode::Project)),
        );
        return Ok(MemberOutcome::Emitted);
    }
    let states_projection = has_projected_source_kind(object.bytes);
    if states_projection && has_zero_distance(object.bytes) {
        return state_projections(rctx, object, links);
    }
    if links
        .iter()
        .any(|link| is_spline(&link.projected.curve) && !link.is_whole())
    {
        return Ok(MemberOutcome::Unread(
            "the offset of a projected spline is not decided",
        ));
    }
    let mut distances = Vec::new();
    for link in &links {
        let Some(distance) = signed_offset(&link.projected.curve, link.curve) else {
            return Ok(MemberOutcome::Disagrees(
                "offset pair is not parallel or concentric",
            ));
        };
        distances.push(distance);
    }
    let Some(&first) = distances.first() else {
        return Ok(MemberOutcome::Unread("unexpected record length"));
    };
    if distances
        .iter()
        .any(|&d| !d.is_finite() || (d.abs() - first.abs()).abs() > EPS_OFFSET_MM)
    {
        return Ok(MemberOutcome::Disagrees(
            "offset pairs have unequal distances",
        ));
    }
    if first.abs() <= EPS_OFFSET_MM {
        return Ok(if states_projection {
            MemberOutcome::Disagrees("the saved curve does not have the stored offset distance")
        } else {
            MemberOutcome::Unread("offset pair endpoints do not match")
        });
    }
    let Some(lengths) = distances
        .into_iter()
        .map(Length::new)
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(MemberOutcome::Unread("invalid offset distance"));
    };
    rctx.out
        .derived
        .extend(links.into_iter().zip(lengths).map(|(link, length)| {
            link.derivation(DerivationMode::Offset {
                distance: Dimension::Literal(length),
            })
        }));
    Ok(MemberOutcome::Emitted)
}
