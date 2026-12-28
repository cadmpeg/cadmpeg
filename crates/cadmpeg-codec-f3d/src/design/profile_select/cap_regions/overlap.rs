// SPDX-License-Identifier: Apache-2.0

use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use std::f64::consts::TAU;

use super::{boundary_use_samples, clearance, ScanRing, CURVE_SAMPLES};
use crate::design::geometry::{sketch_geometry_point, ProfileGeometryWork};
use crate::design::profiles::SketchProfileRegion;
use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::math::planar::encloses;
use cadmpeg_ir::math::Point2;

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
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => [0.0, 1.0],
        SketchGeometry::Curve(PlanarCurve::Circle { .. }) => [0.0, TAU],
        SketchGeometry::Curve(PlanarCurve::Arc {
            start: start_angle,
            end: end_angle,
            ..
        }) => [start_angle.get(), end_angle.get()],
        _ => return Ok(false),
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

fn sampled_chord_error(
    use_: &crate::design::profiles::SketchProfileBoundaryUse,
    entity: &SketchEntity,
) -> Option<f64> {
    let [from, to] = use_.parameter_range.endpoints();
    let step = (to - from).abs() / f64::from(CURVE_SAMPLES);
    match &entity.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { .. }) => Some(0.0),
        SketchGeometry::Curve(
            PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. },
        ) => Some(radius.get() * (1.0 - (step / 2.0).cos())),
        _ => None,
    }
}

fn longest_sample_chord(rings: &[Vec<Point2>]) -> f64 {
    rings
        .iter()
        .flat_map(|ring| {
            (0..ring.len()).map(|index| {
                let next = ring[(index + 1) % ring.len()];
                let point = ring[index];
                (next.u - point.u).hypot(next.v - point.v)
            })
        })
        .fold(0.0, f64::max)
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
        let Some(piece) = work
            .find_entity(entities, &use_.entity)
            .and_then(|entity| sampled_chord_error(use_, entity))
        else {
            return longest_sample_chord(rings).max(tolerance);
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
    let mut heights = Vec::new();
    let mut crossings = Vec::new();
    for (first_index, first) in regions.iter().enumerate() {
        for second in &regions[first_index + 1..] {
            let Some(overlap) = first[0].bounds.interior_overlap(second[0].bounds) else {
                continue;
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
            heights.clear();
            for ring in first.iter().chain(second) {
                heights.extend(ring.vertices.iter().map(|point| point.v));
            }
            heights.sort_by(f64::total_cmp);
            heights.dedup();
            let rows = heights.windows(2).map(|pair| 0.5 * (pair[0] + pair[1]));
            for row in rows {
                if row < overlap.min_v || row > overlap.max_v {
                    continue;
                }
                crossings.clear();
                for ring in first.iter().chain(second) {
                    if row < ring.bounds.min_v || row > ring.bounds.max_v {
                        continue;
                    }
                    ring.visit_row(row, |start, end| {
                        if (start.v - row) * (end.v - row) < 0.0 {
                            crossings.push(
                                start.u + (end.u - start.u) * (row - start.v) / (end.v - start.v),
                            );
                        }
                    });
                }
                crossings.sort_by(f64::total_cmp);
                for pair in crossings.windows(2) {
                    let mid_u = 0.5 * (pair[0] + pair[1]);
                    if mid_u < overlap.min_u || mid_u > overlap.max_u {
                        continue;
                    }
                    let point = Point2::new(mid_u, row);
                    if shared_interior(point) {
                        return false;
                    }
                }
            }
        }
    }
    true
}
