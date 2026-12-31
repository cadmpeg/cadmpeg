// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use std::f64::consts::TAU;

use super::{boundary_use_samples, clearance, ScanRing, CURVE_SAMPLES};
use crate::design::geometry::{
    sketch_geometry_parameter_range, sketch_geometry_point, ProfileGeometryWork,
};
use crate::design::profiles::SketchProfileRegion;
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::encloses;

fn sampled_rings(
    regions: &[SketchProfileRegion],
    entities: &[SketchEntity],
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Vec<Vec<Point2>>>>, CodecError> {
    let mut sampled = Vec::new();
    for region in regions {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            return Ok(None);
        };
        let mut rings = Vec::new();
        for boundary in std::iter::once(outer_boundary).chain(hole_boundaries) {
            let mut ring = Vec::new();
            for use_ in boundary {
                let Some(mut points) =
                    boundary_use_samples(use_, entities, Some(work), CURVE_SAMPLES, ctx)?
                else {
                    return Ok(None);
                };
                if use_.reversed {
                    points.reverse();
                }
                ring.extend(points);
            }
            rings.push(ring);
        }
        sampled.push(rings);
    }
    Ok(Some(sampled))
}

pub(in crate::design::profile_select) fn regions_are_disjoint(
    regions: &[SketchProfileRegion],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let Some(sampled) = sampled_rings(regions, entities, work, ctx)? else {
        return Ok(false);
    };
    let rings: Vec<Vec<&[Point2]>> = sampled
        .iter()
        .map(|region| region.iter().map(Vec::as_slice).collect())
        .collect();
    Ok(interiors_are_disjoint(&rings, &[], tolerance))
}

pub(in crate::design::profile_select) fn curve_enters_region_interior(
    curve: &SketchEntity,
    regions: &[SketchProfileRegion],
    entities: &[SketchEntity],
    tolerance: f64,
    work: &ProfileGeometryWork,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let [from, to] = match &curve.geometry {
        SketchGeometry::Curve(PlanarCurve::Circle { .. }) => [0.0, TAU],
        geometry => {
            let Some(range) = sketch_geometry_parameter_range(geometry) else {
                return Ok(false);
            };
            range
        }
    };
    let Some(sampled) = sampled_rings(regions, entities, work, ctx)? else {
        return Ok(false);
    };
    let mut points = Vec::new();
    for k in 0..=CURVE_SAMPLES {
        let parameter = from + (to - from) * f64::from(k) / f64::from(CURVE_SAMPLES);
        let Some(point) = sketch_geometry_point(&curve.geometry, parameter, ctx)? else {
            return Ok(false);
        };
        points.push(point);
    }
    Ok(regions.iter().zip(&sampled).any(|(region, rings)| {
        let Some((outer, holes)) = rings.split_first() else {
            return false;
        };
        let margin = interior_margin(region, rings, entities, work, tolerance);
        points.iter().any(|point| {
            encloses(outer.iter().copied(), *point)
                && holes
                    .iter()
                    .all(|hole| !encloses(hole.iter().copied(), *point))
                && rings.iter().all(|ring| clearance(*point, ring) > margin)
        })
    }))
}

fn interior_margin(
    region: &SketchProfileRegion,
    rings: &[Vec<Point2>],
    entities: &[SketchEntity],
    work: &ProfileGeometryWork,
    tolerance: f64,
) -> f64 {
    let mut error = 0.0f64;
    for use_ in region.trimmed_uses() {
        let [from, to] = use_.parameter_range.endpoints();
        let step = (to - from).abs() / f64::from(CURVE_SAMPLES);
        let piece =
            work.find_entity(entities, &use_.entity)
                .and_then(|entity| match &entity.geometry {
                    SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some(0.0),
                    SketchGeometry::Curve(
                        PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. },
                    ) => Some(radius.get() * (1.0 - (step / 2.0).cos())),
                    _ => None,
                });
        let Some(piece) = piece else {
            return rings
                .iter()
                .flat_map(|ring| {
                    ring.iter()
                        .zip(ring.iter().skip(1).chain(ring.first()))
                        .map(|(point, next)| (next.u - point.u).hypot(next.v - point.v))
                })
                .fold(0.0, f64::max)
                .max(tolerance);
        };
        error = error.max(piece);
    }
    tolerance + error
}

pub(super) fn interiors_are_disjoint(
    regions: &[Vec<&[Point2]>],
    points: &[Point2],
    tolerance: f64,
) -> bool {
    if regions
        .iter()
        .any(|rings| rings.is_empty() || rings.iter().any(|ring| ring.len() < 3))
    {
        return false;
    }
    if regions.len() < 2 {
        return true;
    }
    let regions: Vec<Vec<ScanRing<'_>>> = regions
        .iter()
        .map(|rings| rings.iter().map(|ring| ScanRing::new(ring)).collect())
        .collect();
    let mut scratch = PairScratch::default();
    if regions.iter().all(|rings| rings[0].bounds.is_finite()) {
        let mut order: Vec<usize> = (0..regions.len()).collect();
        order.sort_by(|&a, &b| {
            regions[a][0]
                .bounds
                .min_u
                .total_cmp(&regions[b][0].bounds.min_u)
                .then_with(|| a.cmp(&b))
        });
        let mut remaining = order.as_slice();
        while let Some((&first_index, rest)) = remaining.split_first() {
            remaining = rest;
            let first = &regions[first_index];
            let first_max_u = first[0].bounds.max_u;
            for &second_index in rest {
                let second = &regions[second_index];
                if second[0].bounds.min_u >= first_max_u {
                    break;
                }
                if !pair_is_disjoint(first, second, points, tolerance, &mut scratch) {
                    return false;
                }
            }
        }
    } else {
        let mut remaining = regions.as_slice();
        while let Some((first, rest)) = remaining.split_first() {
            remaining = rest;
            for second in rest {
                if !pair_is_disjoint(first, second, points, tolerance, &mut scratch) {
                    return false;
                }
            }
        }
    }
    true
}

#[derive(Default)]
struct PairScratch<'a> {
    heights: Vec<f64>,
    crossings: Vec<f64>,
    tagged_crossings: Vec<(f64, u64)>,
    ring_refs: Vec<&'a [Point2]>,
    ring_boxes: Vec<super::Aabb2>,
}

fn pair_is_disjoint<'a>(
    first: &[ScanRing<'a>],
    second: &[ScanRing<'a>],
    points: &[Point2],
    tolerance: f64,
    scratch: &mut PairScratch<'a>,
) -> bool {
    let Some(overlap) = first[0].bounds.interior_overlap(second[0].bounds) else {
        return true;
    };
    let contains = |rings: &[ScanRing<'_>], point: Point2| {
        rings[0].bounds.contains(point)
            && rings[0].contains(point)
            && rings[1..].iter().all(|hole| {
                !hole.bounds.expanded(tolerance).contains(point) || !hole.contains(point)
            })
    };
    let clear = |rings: &[ScanRing<'_>], point: Point2| {
        if clearance(point, rings[0].vertices) <= tolerance {
            return false;
        }
        rings[1..].iter().all(|hole| {
            !hole.bounds.expanded(tolerance).contains(point)
                || clearance(point, hole.vertices) > tolerance
        })
    };
    let shared_interior = |point| {
        contains(first, point)
            && contains(second, point)
            && clear(first, point)
            && clear(second, point)
    };
    if points
        .iter()
        .copied()
        .any(|point| overlap.contains(point) && shared_interior(point))
    {
        return false;
    }
    let all_finite = first.iter().chain(second).all(|r| {
        r.vertices
            .iter()
            .all(|p| p.u.is_finite() && p.v.is_finite())
    });
    if first
        .len()
        .checked_add(second.len())
        .is_some_and(|total| total <= 64)
        && all_finite
    {
        if let Some(found) = pair_scanline_overlap(first, second, overlap, scratch, shared_interior)
        {
            return !found;
        }
    }
    scratch.ring_refs.clear();
    scratch.ring_boxes.clear();
    for ring in first.iter().chain(second) {
        scratch.ring_refs.push(ring.vertices);
        scratch.ring_boxes.push(ring.bounds);
    }
    let mut disjoint = true;
    super::visit_scanline_midpoints(
        &scratch.ring_refs,
        Some(&scratch.ring_boxes),
        Some(overlap),
        None,
        &mut scratch.heights,
        &mut scratch.crossings,
        |point| {
            if shared_interior(point) {
                disjoint = false;
                return false;
            }
            true
        },
    );
    disjoint
}

/// Relative slack around a crossing coordinate where linear interpolation can
/// disagree with exact `orientation` ray-crossing polarity.
const SCANLINE_CROSSING_TIE_SLACK: f64 = 1.0e-12;

fn ring_bit(idx: usize) -> Option<u64> {
    1_u64.checked_shl(u32::try_from(idx).ok()?)
}

fn low_bits_mask(count: usize) -> u64 {
    match ring_bit(count) {
        Some(bit) => bit.abs_diff(1_u64),
        None => u64::MAX,
    }
}

fn pair_scanline_overlap(
    first: &[ScanRing<'_>],
    second: &[ScanRing<'_>],
    overlap: super::Aabb2,
    scratch: &mut PairScratch<'_>,
    shared_interior: impl Fn(Point2) -> bool,
) -> Option<bool> {
    scratch.heights.clear();
    scratch.heights.push(overlap.min_v);
    scratch.heights.push(overlap.max_v);
    for ring in first.iter().chain(second) {
        if ring.bounds.max_u < overlap.min_u
            || ring.bounds.min_u > overlap.max_u
            || ring.bounds.max_v < overlap.min_v
            || ring.bounds.min_v > overlap.max_v
        {
            continue;
        }
        scratch.heights.extend(
            ring.vertices
                .iter()
                .map(|point| point.v)
                .filter(|&v| v >= overlap.min_v && v <= overlap.max_v),
        );
    }
    scratch.heights.sort_by(f64::total_cmp);
    scratch.heights.dedup();
    if scratch.heights.len() < 2 {
        return Some(false);
    }
    let first_outer_bit = 1_u64;
    let first_holes_mask = if first.len() > 1 {
        low_bits_mask(first.len()) & !first_outer_bit
    } else {
        0_u64
    };
    let second_shift = first.len();
    let second_outer_bit = ring_bit(second_shift)?;
    let second_holes_mask = if second.len() > 1 {
        let total = first.len().checked_add(second.len())?;
        (low_bits_mask(total) ^ low_bits_mask(second_shift)) & !second_outer_bit
    } else {
        0_u64
    };
    let max_u_abs = first.iter().chain(second).fold(0.0_f64, |m, r| {
        m.max(r.bounds.min_u.abs()).max(r.bounds.max_u.abs())
    });
    let eps = SCANLINE_CROSSING_TIE_SLACK * (1.0 + max_u_abs);
    for pair in scratch.heights.windows(2) {
        let row = 0.5 * (pair[0] + pair[1]);
        if row < overlap.min_v || row > overlap.max_v {
            continue;
        }
        scratch.tagged_crossings.clear();
        let mut row_exact = false;
        let mut saw_first_outer = false;
        let mut saw_second_outer = false;
        for (idx, ring) in first.iter().chain(second).enumerate() {
            if row < ring.bounds.min_v || row > ring.bounds.max_v {
                continue;
            }
            let bit = ring_bit(idx)?;
            ring.visit_row(row, |start, end| {
                if start.v == row || end.v == row {
                    row_exact = true;
                } else if (start.v > row) != (end.v > row) {
                    if (start.v - row) * (end.v - row) < 0.0 {
                        let x = start.u + (end.u - start.u) * (row - start.v) / (end.v - start.v);
                        if !x.is_finite() {
                            row_exact = true;
                        }
                        if bit == first_outer_bit {
                            saw_first_outer = true;
                        } else if bit == second_outer_bit {
                            saw_second_outer = true;
                        }
                        scratch.tagged_crossings.push((x, bit));
                    } else {
                        row_exact = true;
                    }
                }
            });
        }
        if !row_exact && (!saw_first_outer || !saw_second_outer) {
            continue;
        }
        if scratch.tagged_crossings.len() < 2 {
            continue;
        }
        scratch.tagged_crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut inside_mask = 0_u64;
        for span in scratch.tagged_crossings.windows(2) {
            inside_mask ^= span[0].1;
            let x0 = span[0].0;
            let x1 = span[1].0;
            let mid_u = 0.5 * (x0 + x1);
            if mid_u < overlap.min_u || mid_u > overlap.max_u {
                continue;
            }
            let in_first =
                (inside_mask & first_outer_bit) != 0 && (inside_mask & first_holes_mask) == 0;
            let in_second =
                (inside_mask & second_outer_bit) != 0 && (inside_mask & second_holes_mask) == 0;
            if ((in_first && in_second)
                || row_exact
                || (mid_u - x0).abs() <= eps
                || (x1 - mid_u).abs() <= eps)
                && shared_interior(Point2::new(mid_u, row))
            {
                return Some(true);
            }
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unclipped_pair_scanline_overlap(
        first: &[ScanRing<'_>],
        second: &[ScanRing<'_>],
        overlap: super::super::Aabb2,
        scratch: &mut PairScratch<'_>,
        shared_interior: impl Fn(Point2) -> bool,
    ) -> Option<bool> {
        scratch.heights.clear();
        for ring in first.iter().chain(second) {
            scratch
                .heights
                .extend(ring.vertices.iter().map(|point| point.v));
        }
        scratch.heights.sort_by(f64::total_cmp);
        scratch.heights.dedup();
        if scratch.heights.len() < 2 {
            return Some(false);
        }
        let first_outer_bit = 1_u64;
        let first_holes_mask = if first.len() > 1 {
            low_bits_mask(first.len()) & !first_outer_bit
        } else {
            0_u64
        };
        let second_shift = first.len();
        let second_outer_bit = ring_bit(second_shift)?;
        let second_holes_mask = if second.len() > 1 {
            let total = first.len().checked_add(second.len())?;
            (low_bits_mask(total) ^ low_bits_mask(second_shift)) & !second_outer_bit
        } else {
            0_u64
        };
        let max_u_abs = first.iter().chain(second).fold(0.0_f64, |m, r| {
            m.max(r.bounds.min_u.abs()).max(r.bounds.max_u.abs())
        });
        let eps = SCANLINE_CROSSING_TIE_SLACK * (1.0 + max_u_abs);
        for pair in scratch.heights.windows(2) {
            let row = 0.5 * (pair[0] + pair[1]);
            if row < overlap.min_v || row > overlap.max_v {
                continue;
            }
            scratch.tagged_crossings.clear();
            let mut row_exact = false;
            let mut saw_first_outer = false;
            let mut saw_second_outer = false;
            for (idx, ring) in first.iter().chain(second).enumerate() {
                if row < ring.bounds.min_v || row > ring.bounds.max_v {
                    continue;
                }
                let bit = ring_bit(idx)?;
                ring.visit_row(row, |start, end| {
                    if start.v == row || end.v == row {
                        row_exact = true;
                    } else if (start.v > row) != (end.v > row) {
                        if (start.v - row) * (end.v - row) < 0.0 {
                            let x =
                                start.u + (end.u - start.u) * (row - start.v) / (end.v - start.v);
                            if !x.is_finite() {
                                row_exact = true;
                            }
                            if bit == first_outer_bit {
                                saw_first_outer = true;
                            } else if bit == second_outer_bit {
                                saw_second_outer = true;
                            }
                            scratch.tagged_crossings.push((x, bit));
                        } else {
                            row_exact = true;
                        }
                    }
                });
            }
            if !row_exact && (!saw_first_outer || !saw_second_outer) {
                continue;
            }
            if scratch.tagged_crossings.len() < 2 {
                continue;
            }
            scratch.tagged_crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut inside_mask = 0_u64;
            for span in scratch.tagged_crossings.windows(2) {
                inside_mask ^= span[0].1;
                let x0 = span[0].0;
                let x1 = span[1].0;
                let mid_u = 0.5 * (x0 + x1);
                if mid_u < overlap.min_u || mid_u > overlap.max_u {
                    continue;
                }
                let in_first =
                    (inside_mask & first_outer_bit) != 0 && (inside_mask & first_holes_mask) == 0;
                let in_second =
                    (inside_mask & second_outer_bit) != 0 && (inside_mask & second_holes_mask) == 0;
                if ((in_first && in_second)
                    || row_exact
                    || (mid_u - x0).abs() <= eps
                    || (x1 - mid_u).abs() <= eps)
                    && shared_interior(Point2::new(mid_u, row))
                {
                    return Some(true);
                }
            }
        }
        Some(false)
    }

    fn rect(min_u: f64, min_v: f64, max_u: f64, max_v: f64) -> Vec<Point2> {
        vec![
            Point2::new(min_u, min_v),
            Point2::new(max_u, min_v),
            Point2::new(max_u, max_v),
            Point2::new(min_u, max_v),
        ]
    }

    fn assert_pair_parity(first: &[&[Point2]], second: &[&[Point2]], tolerance: f64) {
        let first_rings: Vec<ScanRing<'_>> = first.iter().map(|r| ScanRing::new(r)).collect();
        let second_rings: Vec<ScanRing<'_>> = second.iter().map(|r| ScanRing::new(r)).collect();
        let Some(overlap) = first_rings[0]
            .bounds
            .interior_overlap(second_rings[0].bounds)
        else {
            return;
        };
        let contains = |rings: &[ScanRing<'_>], point: Point2| {
            rings[0].bounds.contains(point)
                && rings[0].contains(point)
                && rings[1..].iter().all(|hole| {
                    !hole.bounds.expanded(tolerance).contains(point) || !hole.contains(point)
                })
        };
        let clear = |rings: &[ScanRing<'_>], point: Point2| {
            if clearance(point, rings[0].vertices) <= tolerance {
                return false;
            }
            rings[1..].iter().all(|hole| {
                !hole.bounds.expanded(tolerance).contains(point)
                    || clearance(point, hole.vertices) > tolerance
            })
        };
        let shared = |point| {
            contains(&first_rings, point)
                && contains(&second_rings, point)
                && clear(&first_rings, point)
                && clear(&second_rings, point)
        };
        let mut scratch_a = PairScratch::default();
        let mut scratch_b = PairScratch::default();
        let clipped =
            pair_scanline_overlap(&first_rings, &second_rings, overlap, &mut scratch_a, shared);
        let unclipped = unclipped_pair_scanline_overlap(
            &first_rings,
            &second_rings,
            overlap,
            &mut scratch_b,
            shared,
        );
        assert_eq!(clipped, unclipped);
        assert!(scratch_a
            .heights
            .iter()
            .all(|&v| v >= overlap.min_v && v <= overlap.max_v));
    }

    #[test]
    fn clipped_pair_scanline_overlap_matches_unclipped() {
        let tol = 1.0e-6;
        // Tall outer rings extending far outside overlap with multiple heights.
        let a_outer = vec![
            Point2::new(0.0, -50.0),
            Point2::new(10.0, -50.0),
            Point2::new(10.0, -20.0),
            Point2::new(10.0, 20.0),
            Point2::new(10.0, 50.0),
            Point2::new(0.0, 50.0),
        ];
        let b_outer = rect(5.0, 1.0, 15.0, 4.0);
        let hole_left = rect(1.0, 1.5, 4.0, 3.5);
        let hole_below = rect(6.0, -10.0, 9.0, -5.0);
        let hole_above = rect(6.0, 8.0, 9.0, 12.0);
        let hole_cover = rect(4.5, 0.5, 10.5, 4.5);
        let hole_partial = rect(5.5, 2.0, 9.5, 3.0);
        assert_pair_parity(&[&a_outer], &[&b_outer], tol);
        assert_pair_parity(
            &[&a_outer, &hole_left, &hole_below, &hole_above],
            &[&b_outer],
            tol,
        );
        assert_pair_parity(&[&a_outer, &hole_cover], &[&b_outer], tol);
        assert_pair_parity(&[&a_outer, &hole_partial], &[&b_outer], tol);
        // Hole strictly right of overlap on second region.
        let hole_right = rect(11.0, 1.5, 14.0, 3.5);
        assert_pair_parity(&[&a_outer], &[&b_outer, &hole_right], tol);
    }
}
