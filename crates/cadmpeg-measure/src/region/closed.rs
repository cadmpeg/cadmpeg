// SPDX-License-Identifier: Apache-2.0
//! Regions on closed domains: spheres, ring tori, horn tori and selected
//! spindle-torus sheets.
//!
//! - A face with no ring loop, or whose ring loops hold only seam pieces
//!   and synthesized pieces, covers the whole carrier (`whole_surface`).
//! - Otherwise the loops alone do not choose a side, because both sides are
//!   bounded. The region lies on the left of every loop after each loop is
//!   reversed when the declared normal is reversed (`declared_orientation`).
//!
//! The domain is the strip `u ∈ [0, 2π)` by `v ∈ [base, base + span]`. On a
//! sphere `base = −π/2`; on a selected spindle-torus sheet `[base, base +
//! span]` is the sheet's `v` range. Both ends of these strips are poles on
//! the axis. A ring or horn torus is cut at the level `base` midway in the
//! widest gap of the loops' `v` values; each piece is split where it crosses
//! the cut and its `v` is taken in `[base, base + 2π)`. Green's theorem on the
//! strip adds the parts of the upper edge in the region to the loops'
//! integrals: on a sphere or sheet the whole edge when the region reaches
//! the upper pole beyond every boundary point; on a ring torus the
//! cut-circle intervals that the crossing directions bound. A crossing in
//! `−v` starts an interval in `+u`, a crossing in `+v` ends it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::topology::Face;

use super::lifts;
use super::membership::{Indicator, Oriented};
use super::{
    degenerate, invalid, ring_loops, ClosedRegion, LoopRegion, LoopShape, Membership, Region,
    RegionInput, Wrap,
};
use crate::boundary::{ResolvedFace, ResolvedLoop};
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::quadrature::root;
use crate::reason::UnavailableReason;
use crate::report::{Classification, LoopRole, NormalReading, RegionRule};
use crate::tolerance::{MEMBER_OFFSET_RELATIVE, NESTING_SAMPLE_RELATIVE_DEVIATION};

// resource-cap: MAX_MEMBERSHIP_PATHS = 4
const MAX_MEMBERSHIP_PATHS: usize = 8;

struct Active<'a, 'ir> {
    index: usize,
    resolved: &'a ResolvedLoop<'ir>,
    shape: &'a LoopShape,
}

struct Crossing {
    u: f64,
    downward: bool,
}

pub(super) fn classify(
    face: &Face,
    chart: &Chart<'_>,
    resolved: &ResolvedFace<'_>,
    shapes: &[Option<LoopShape>],
    input: &RegionInput<'_, '_>,
) -> Measure<Region> {
    if chart.self_intersecting() {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::RegionDomainUnsupported,
            Some(face.id.as_str()),
            "regions on spindle tori without a selected sheet are not classified",
        ));
    }
    let (ring, poles) = match chart {
        Chart::Torus(torus) => match torus.sheet_domain() {
            Some(range) => (false, range),
            None => (true, [-PI, PI]),
        },
        _ => (false, [-FRAC_PI_2, FRAC_PI_2]),
    };
    let lower = poles[0];
    let mut loops = vec![
        LoopRegion {
            role: LoopRole::Vertex,
            factor: 0.0,
        };
        resolved.loops.len()
    ];
    let mut active = Vec::new();
    for (index, resolved_loop) in ring_loops(resolved)? {
        loops[index].role = LoopRole::Domain;
        let seams = input.seams.get(index);
        let bounds = resolved_loop
            .pieces
            .iter()
            .enumerate()
            .any(|(position, piece)| {
                !piece.synthesized()
                    && !seams
                        .and_then(|seams| seams.get(position))
                        .copied()
                        .unwrap_or(false)
            });
        if !bounds {
            continue;
        }
        let Some(Some(shape)) = shapes.get(index) else {
            return Err(invalid("a loop has no parameter-plane polyline"));
        };
        if resolved_loop.net_shift == [0, 0] && degenerate(shape) {
            return Err(MeasureFailure::unavailable(
                UnavailableReason::BoundaryLoopDegenerate,
                Some(resolved.loops[index].face_loop.id.as_str()),
                "a ring loop encloses no area relative to its own size",
            ));
        }
        active.push(Active {
            index,
            resolved: resolved_loop,
            shape,
        });
    }
    if active.is_empty() {
        return Ok(Region {
            rule: RegionRule::WholeSurface,
            loops,
            base: lower,
            classification: Classification::Unspecified,
            apex: None,
            exterior: 0.0,
            closed: Some(ClosedRegion {
                top: vec![[0.0, TAU]],
                wrap: None,
                membership: Membership::Whole,
            }),
        });
    }
    let sign = match input.context.declared {
        NormalReading::Reversed => -1.0,
        _ => 1.0,
    };
    let mut shift = [0_i32; 2];
    for ring in &active {
        loops[ring.index].factor = sign;
        for (axis, total) in shift.iter_mut().enumerate() {
            *total = total
                .checked_add(ring.resolved.net_shift[axis])
                .ok_or_else(|| invalid("torus net shift overflow"))?;
        }
    }
    if ring && shift != [0, 0] {
        return Err(invalid("the loops do not bound a region on the torus"));
    }
    let indicator_loops = indicator_loops(input, chart, &active, sign)?;
    let indicator = reference(chart, &indicator_loops, (!ring).then_some(poles))?;
    let (base, top, wrap) = if ring {
        let level = cut_level(&active);
        let cut = Cut {
            level,
            sign,
            loops: resolved.loops.len(),
        };
        let (wrap, crossings) = cut_crossings(input, chart, &active, &cut)?;
        let top = cut_intervals(crossings, &indicator, level)?;
        (level, top, Some(wrap))
    } else {
        let top = if indicator.beyond(1.0)? == 1 {
            vec![[0.0, TAU]]
        } else {
            Vec::new()
        };
        (lower, top, None)
    };
    Ok(Region {
        rule: RegionRule::DeclaredOrientation,
        loops,
        base,
        classification: Classification::Unspecified,
        apex: None,
        exterior: 0.0,
        closed: Some(ClosedRegion {
            top,
            wrap,
            membership: Membership::Loops(indicator),
        }),
    })
}

fn size(points: &[[f64; 2]]) -> f64 {
    let [low, high] = cadmpeg_ir::numeric::planar::bounds(points);
    (high[0] - low[0]).hypot(high[1] - low[1])
}

fn indicator_loops(
    input: &RegionInput<'_, '_>,
    chart: &Chart<'_>,
    active: &[Active<'_, '_>],
    sign: f64,
) -> Measure<Vec<Oriented>> {
    let mut loops = Vec::new();
    for ring in active {
        let seams = input.seams.get(ring.index).map_or(&[][..], Vec::as_slice);
        if !seams.contains(&true) {
            let mut points = ring.shape.points.clone();
            if sign < 0.0 {
                points.reverse();
            }
            loops.push(Oriented {
                points,
                closed: ring.resolved.net_shift == [0, 0],
            });
            continue;
        }
        let pieces = &ring.resolved.pieces;
        let count = pieces.len();
        let start = seams.iter().position(|&seam| seam).unwrap_or(0);
        let deviation = NESTING_SAMPLE_RELATIVE_DEVIATION * size(&ring.shape.points);
        let mut chain: Vec<[f64; 2]> = Vec::new();
        let flush = |chain: &mut Vec<[f64; 2]>, out: &mut Vec<Oriented>| {
            if chain.len() >= 2 {
                let mut points = std::mem::take(chain);
                if sign < 0.0 {
                    points.reverse();
                }
                out.push(Oriented {
                    points,
                    closed: false,
                });
            } else {
                chain.clear();
            }
        };
        for offset in 0..count {
            let position = start
                .checked_add(offset)
                .and_then(|sum| sum.checked_rem(count))
                .ok_or_else(|| invalid("loop piece index overflow"))?;
            if seams.get(position).copied().unwrap_or(false) {
                flush(&mut chain, &mut loops);
                continue;
            }
            for point in pieces[position].polyline(&input.eval, chart, deviation)? {
                if chain.last() != Some(&point) {
                    chain.push(point);
                }
            }
        }
        flush(&mut chain, &mut loops);
    }
    Ok(loops)
}

fn reference(
    chart: &Chart<'_>,
    oriented: &[Oriented],
    poles: Option<[f64; 2]>,
) -> Measure<Indicator> {
    let mut segments: Vec<([f64; 2], [f64; 2], f64, f64)> = Vec::new();
    for polyline in oriented {
        let offset = MEMBER_OFFSET_RELATIVE * size(&polyline.points);
        for (a, b) in polyline.segments() {
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            if length > 0.0 {
                segments.push((a, b, length, offset));
            }
        }
    }
    segments.sort_by(|left, right| right.2.total_cmp(&left.2));
    for (a, b, length, offset) in segments.into_iter().take(MAX_MEMBERSHIP_PATHS) {
        let left = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
        let point = [
            a[0].midpoint(b[0]) + left[0] * offset,
            a[1].midpoint(b[1]) + left[1] * offset,
        ];
        if poles.is_some_and(|[low, high]| point[1] <= low || point[1] >= high) {
            continue;
        }
        let indicator = Indicator {
            loops: oriented.to_vec(),
            periods: chart.periods(),
            reference: point,
        };
        let readable = |value: i64| value == 0 || value == 1;
        let accepted = if poles.is_some() {
            readable(indicator.beyond(1.0)?) && readable(indicator.beyond(-1.0)?)
        } else {
            readable(indicator.at([point[0], point[1] + PI])?)
        };
        if accepted {
            return Ok(indicator);
        }
    }
    Err(MeasureFailure::unavailable(
        UnavailableReason::EvaluationWorkExhausted,
        None,
        "no membership path gave a consistent region indicator",
    ))
}

fn cut_level(active: &[Active<'_, '_>]) -> f64 {
    let mut values: Vec<f64> = active
        .iter()
        .flat_map(|ring| {
            ring.shape
                .points
                .iter()
                .map(|point| f64::rem_euclid(point[1], TAU))
        })
        .collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    let (Some(first), Some(last)) = (values.first().copied(), values.last().copied()) else {
        return -PI;
    };
    let mut best = (first + TAU - last, last);
    for pair in values.windows(2) {
        let gap = pair[1] - pair[0];
        if gap > best.0 {
            best = (gap, pair[0]);
        }
    }
    let level = best.1 + best.0 / 2.0;
    f64::rem_euclid(level + PI, TAU) - PI
}

#[derive(Clone, Copy)]
struct Cut {
    level: f64,
    sign: f64,
    loops: usize,
}

fn cut_crossings(
    input: &RegionInput<'_, '_>,
    chart: &Chart<'_>,
    active: &[Active<'_, '_>],
    cut: &Cut,
) -> Measure<(Wrap, Vec<Crossing>)> {
    let eval: &Eval<'_, '_> = &input.eval;
    let Cut { level, sign, loops } = *cut;
    let mut breaks: Vec<Vec<Vec<f64>>> = (0..loops).map(|_| Vec::new()).collect();
    let mut crossings = Vec::new();
    for ring in active {
        let deviation = NESTING_SAMPLE_RELATIVE_DEVIATION * size(&ring.shape.points);
        let mut loop_breaks = Vec::with_capacity(ring.resolved.pieces.len());
        for (position, piece) in ring.resolved.pieces.iter().enumerate() {
            let seam = input
                .seams
                .get(ring.index)
                .and_then(|seams| seams.get(position))
                .copied()
                .unwrap_or(false);
            let mut piece_breaks = Vec::new();
            let polyline = piece.parameter_polyline(eval, chart, deviation)?;
            for pair in polyline.windows(2) {
                let ((before, from_uv), (after, to_uv)) = (pair[0], pair[1]);
                let sheet = |v: f64| ((v - level) / TAU).floor();
                let (first, last) = (sheet(from_uv[1]), sheet(to_uv[1]));
                if first == last {
                    continue;
                }
                lifts::resolved(&[from_uv[1], to_uv[1], level], TAU)?;
                let sheets = lifts::bounded((last - first).abs())?;
                let mut cut_sheet = first.min(last) + 1.0;
                for _ in 0..sheets {
                    let height = level + cut_sheet * TAU;
                    let mut charge = |units| eval.charge(units);
                    let mut offset = |parameter: f64| -> Measure<f64> {
                        Ok(piece.uv(eval, chart, parameter)?[1] - height)
                    };
                    let parameter = root(
                        &mut charge,
                        &mut offset,
                        [before, after],
                        piece.t1 - piece.t0,
                    )?;
                    piece_breaks.push(parameter);
                    if !seam {
                        let angle = f64::rem_euclid(piece.uv(eval, chart, parameter)?[0], TAU);
                        let rising = (to_uv[1] > from_uv[1]) == (sign > 0.0);
                        crossings.push(Crossing {
                            u: angle,
                            downward: !rising,
                        });
                    }
                    cut_sheet += 1.0;
                }
            }
            loop_breaks.push(piece_breaks);
        }
        if let Some(slot) = breaks.get_mut(ring.index) {
            *slot = loop_breaks;
        }
    }
    Ok((
        Wrap {
            period: TAU,
            breaks,
        },
        crossings,
    ))
}

fn cut_intervals(
    mut crossings: Vec<Crossing>,
    indicator: &Indicator,
    level: f64,
) -> Measure<Vec<[f64; 2]>> {
    if crossings.is_empty() {
        let probe = [indicator.reference[0], level];
        return Ok(match indicator.at(probe)? {
            1 => vec![[0.0, TAU]],
            0 => Vec::new(),
            _ => return Err(invalid("the loops' declared sides contradict each other")),
        });
    }
    crossings.sort_by(|left, right| left.u.total_cmp(&right.u));
    let Some(start) = crossings.iter().position(|crossing| crossing.downward) else {
        return Err(invalid("the loops cross the cut in one direction only"));
    };
    crossings.rotate_left(start);
    if !crossings.len().is_multiple_of(2) {
        return Err(invalid("the loops cross the cut an odd number of times"));
    }
    let mut intervals = Vec::new();
    for pair in crossings.chunks(2) {
        let [enter, leave] = pair else {
            return Err(invalid("the loops cross the cut an odd number of times"));
        };
        if !enter.downward || leave.downward {
            return Err(invalid("the loops cross the cut out of order"));
        }
        let end = if leave.u < enter.u {
            leave.u + TAU
        } else {
            leave.u
        };
        intervals.push([enter.u, end]);
    }
    Ok(intervals)
}
