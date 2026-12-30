// SPDX-License-Identifier: Apache-2.0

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
                    (0..ring.len()).map(|index| {
                        let next = ring[(index + 1) % ring.len()];
                        let point = ring[index];
                        (next.u - point.u).hypot(next.v - point.v)
                    })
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
        for (pos, &first_index) in order.iter().enumerate() {
            let first = &regions[first_index];
            let first_max_u = first[0].bounds.max_u;
            for &second_index in &order[pos + 1..] {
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
        for (first_index, first) in regions.iter().enumerate() {
            for second in &regions[first_index + 1..] {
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
