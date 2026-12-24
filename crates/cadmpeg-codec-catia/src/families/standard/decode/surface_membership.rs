// SPDX-License-Identifier: Apache-2.0
//! Surface point witnesses for standard NURBS membership.

use cadmpeg_core::convert::f64_from_index;

use super::NURBS_SURFACE_MEMBERSHIP_TOLERANCE;
const NURBS_SURFACE_SEEDS_PER_SPAN: usize = 3;
const NURBS_SURFACE_MAX_SEEDS: usize = 256;
const NURBS_SURFACE_REFINEMENT_ITERATIONS: usize = 24;
const NURBS_SURFACE_BACKTRACK_STEPS: usize = 8;
use crate::nurbs::{nearest_pole_parameters, nurbs_surface_parameter_domain};
use cadmpeg_ir::geometry::nurbs::bezier::{homogeneous_spans, split};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::math::{Point2, Point3};

fn nurbs_surface_point_distance(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    uv: Point2,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some(position) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, surface, uv.u, uv.v),
    )?
    else {
        return Ok(None);
    };
    let distance = position.distance(point);
    Ok(distance.is_finite().then_some(distance))
}

fn refine_nurbs_surface_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
    seed: Point2,
    domains: [[f64; 2]; 2],
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let mut parameters = seed;
    for iteration in 0..NURBS_SURFACE_REFINEMENT_ITERATIONS {
        if iteration == 0 {
            let Some(distance) = nurbs_surface_point_distance(ctx, surface, point, parameters)?
            else {
                return Ok(None);
            };
            if distance <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE {
                return Ok(Some(distance));
            }
        }
        let Some(partials) = cadmpeg_ir::eval::finite_or_refusal(
            cadmpeg_ir::eval::nurbs_surface_partials(ctx, surface, parameters.u, parameters.v),
        )?
        else {
            return Ok(None);
        };
        let current = partials.point.distance(point);
        if !current.is_finite() {
            return Ok(None);
        }
        if current <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE {
            return Ok(Some(current));
        }
        let residual = partials.point.vector_from(point);
        let Some((u, v)) =
            cadmpeg_ir::math::solve::least_squares_step(partials.du, partials.dv, residual)
        else {
            break;
        };
        let step = Point2::new(u.get(), v.get());
        let mut scale = 1.0;
        let mut accepted = None;
        for _ in 0..NURBS_SURFACE_BACKTRACK_STEPS {
            let candidate = Point2::new(
                (parameters.u - scale * step.u).clamp(domains[0][0], domains[0][1]),
                (parameters.v - scale * step.v).clamp(domains[1][0], domains[1][1]),
            );
            // Clamping or a stationary least-squares step can leave the same
            // parameter pair. Re-evaluating it cannot improve this seed.
            if candidate == parameters {
                break;
            }
            let Some(distance) = nurbs_surface_point_distance(ctx, surface, point, candidate)?
            else {
                return Ok(None);
            };
            if distance <= current {
                accepted = Some((candidate, distance));
                break;
            }
            scale *= 0.5;
        }
        let Some((candidate, distance)) = accepted else {
            break;
        };
        parameters = candidate;
        if distance <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE {
            return Ok(Some(distance));
        }
    }
    nurbs_surface_point_distance(ctx, surface, point, parameters)
}

/// Whether the refinement that starts at the pole nearest to `point` reaches
/// the membership tolerance. A `false` result proves nothing.
pub(super) fn nearest_pole_witnesses_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let (Some(seed), Some(domains)) = (
        nearest_pole_parameters(surface, point),
        nurbs_surface_parameter_domain(surface),
    ) else {
        return Ok(false);
    };
    let seed = Point2::new(
        seed.u.max(domains[0][0]).min(domains[0][1]),
        seed.v.max(domains[1][0]).min(domains[1][1]),
    );
    Ok(
        refine_nurbs_surface_point(ctx, surface, point, seed, domains)?
            .is_some_and(|distance| distance <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE),
    )
}

pub(super) fn nurbs_surface_witness_distance(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &NurbsSurface,
    point: Point3,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some(domains) = nurbs_surface_parameter_domain(surface) else {
        return Ok(None);
    };
    let Ok(u_degree) = usize::try_from(surface.u_degree()) else {
        return Ok(None);
    };
    let Ok(v_degree) = usize::try_from(surface.v_degree()) else {
        return Ok(None);
    };
    let Some(u_knots) = surface.u_knots().get(u_degree..=surface.u_count()) else {
        return Ok(None);
    };
    let Some(v_knots) = surface.v_knots().get(v_degree..=surface.v_count()) else {
        return Ok(None);
    };
    let mut u_spans = 0_usize;
    for pair in u_knots.windows(2) {
        u_spans += usize::from(pair[0] != pair[1]);
    }
    let mut v_spans = 0_usize;
    for pair in v_knots.windows(2) {
        v_spans += usize::from(pair[0] != pair[1]);
    }
    if u_spans == 0 || v_spans == 0 {
        return Ok(None);
    }
    let Some(samples) = u_spans
        .checked_mul(NURBS_SURFACE_SEEDS_PER_SPAN)
        .and_then(|count| count.checked_mul(v_spans))
        .and_then(|count| count.checked_mul(NURBS_SURFACE_SEEDS_PER_SPAN))
    else {
        return Ok(None);
    };
    let mut best: Option<f64> = None;
    let mut consider = |seed: Point2| -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
        if let Some(distance) = refine_nurbs_surface_point(ctx, surface, point, seed, domains)? {
            best = Some(best.map_or(distance, |previous| {
                if previous.total_cmp(&distance).is_le() {
                    previous
                } else {
                    distance
                }
            }));
            if distance <= NURBS_SURFACE_MEMBERSHIP_TOLERANCE {
                return Ok(Some(distance));
            }
        }
        Ok(None)
    };
    if samples > NURBS_SURFACE_MAX_SEEDS {
        const SIDE: usize = 16;
        for knots in [u_knots, v_knots] {
            for pair in knots.windows(2) {
                if pair[0] == pair[1] {
                    continue;
                }
                for step in 0..NURBS_SURFACE_SEEDS_PER_SPAN {
                    let fraction = match f64_from_index(step) {
                        Some(value) => value,
                        None => return Ok(None),
                    } / match f64_from_index(NURBS_SURFACE_SEEDS_PER_SPAN - 1) {
                        Some(value) => value,
                        None => return Ok(None),
                    };
                    if cadmpeg_ir::math::interpolate(pair[0], pair[1], fraction).is_none() {
                        return Ok(None);
                    }
                }
            }
        }
        for u in 0..SIDE {
            for v in 0..SIDE {
                let u_fraction = match f64_from_index(u) {
                    Some(value) => value,
                    None => return Ok(None),
                } / match f64_from_index(SIDE - 1) {
                    Some(value) => value,
                    None => return Ok(None),
                };
                let v_fraction = match f64_from_index(v) {
                    Some(value) => value,
                    None => return Ok(None),
                } / match f64_from_index(SIDE - 1) {
                    Some(value) => value,
                    None => return Ok(None),
                };
                let Some(u) =
                    cadmpeg_ir::math::interpolate(domains[0][0], domains[0][1], u_fraction)
                else {
                    return Ok(None);
                };
                let Some(v) =
                    cadmpeg_ir::math::interpolate(domains[1][0], domains[1][1], v_fraction)
                else {
                    return Ok(None);
                };
                if let Some(distance) = consider(Point2::new(u.get(), v.get()))? {
                    return Ok(Some(distance));
                }
            }
        }
    } else {
        for u_pair in u_knots.windows(2) {
            if u_pair[0] == u_pair[1] {
                continue;
            }
            for u_step in 0..NURBS_SURFACE_SEEDS_PER_SPAN {
                let u_fraction = match f64_from_index(u_step) {
                    Some(value) => value,
                    None => return Ok(None),
                } / match f64_from_index(NURBS_SURFACE_SEEDS_PER_SPAN - 1) {
                    Some(value) => value,
                    None => return Ok(None),
                };
                let Some(u) = cadmpeg_ir::math::interpolate(u_pair[0], u_pair[1], u_fraction)
                else {
                    return Ok(None);
                };
                for v_pair in v_knots.windows(2) {
                    if v_pair[0] == v_pair[1] {
                        continue;
                    }
                    for v_step in 0..NURBS_SURFACE_SEEDS_PER_SPAN {
                        let v_fraction = match f64_from_index(v_step) {
                            Some(value) => value,
                            None => return Ok(None),
                        } / match f64_from_index(NURBS_SURFACE_SEEDS_PER_SPAN - 1)
                        {
                            Some(value) => value,
                            None => return Ok(None),
                        };
                        let Some(v) =
                            cadmpeg_ir::math::interpolate(v_pair[0], v_pair[1], v_fraction)
                        else {
                            return Ok(None);
                        };
                        if let Some(distance) = consider(Point2::new(u.get(), v.get()))? {
                            return Ok(Some(distance));
                        }
                    }
                }
            }
        }
    }
    Ok(best)
}

/// Homogeneous `(w*x, w*y, w*z, w)` controls of one Bezier patch, `[u][v]`.
type HomogeneousPatch = Vec<Vec<[f64; 4]>>;

/// Subdivisions examined before a bound that cannot separate the point
/// defers to the witness search.
const EXCLUSION_NODE_LIMIT: usize = 512;
/// Relative widening of the membership tolerance before a box bound may
/// exclude a point, so rounding in the witness evaluation cannot admit it.
const EXCLUSION_RELATIVE_TOLERANCE: f64 = 1e-6;
/// Allowance per unit of coordinate magnitude for rounding in subdivision and
/// projection.
const EXCLUSION_MAGNITUDE_TOLERANCE: f64 = 1e-9;
/// Bezier controls a surface may decompose into before its membership defers
/// to the witness search, which allocates nothing per pole.
const EXCLUSION_CONTROL_LIMIT: usize = 1 << 16;
/// Subdivision depth at which a patch still within tolerance defers to the
/// witness search.
const EXCLUSION_MAX_DEPTH: u32 = 16;

/// Whether no point of `surface` lies within the membership tolerance of
/// `point`.
///
/// With positive weights each rational Bezier patch lies inside the box of its
/// projected controls, so the box distance bounds the patch distance from
/// below. Patches are split at their parameter midpoints, nearest bound first,
/// until every bound exceeds the tolerance. A `false` result proves nothing.
pub(super) fn nurbs_surface_excludes_point(surface: &NurbsSurface, point: Point3) -> bool {
    let Some(patches) = homogeneous_patches(surface) else {
        return false;
    };
    let target = [point.x, point.y, point.z];
    let mut queue = std::collections::BinaryHeap::new();
    for patch in patches {
        let Some(bound) = patch_box_distance(&patch, target) else {
            return false;
        };
        queue.push(PatchBound {
            bound,
            depth: 0,
            patch,
        });
    }
    let mut examined = 0_usize;
    while let Some(PatchBound {
        bound,
        depth,
        patch,
    }) = queue.pop()
    {
        if bound.distance > bound.threshold {
            return true;
        }
        examined += 1;
        if depth >= EXCLUSION_MAX_DEPTH || examined > EXCLUSION_NODE_LIMIT {
            return false;
        }
        for half in split_patch_u(&patch) {
            for quarter in split_patch_v(&half) {
                let Some(bound) = patch_box_distance(&quarter, target) else {
                    return false;
                };
                queue.push(PatchBound {
                    bound,
                    depth: depth + 1,
                    patch: quarter,
                });
            }
        }
    }
    true
}

#[derive(Clone, Copy)]
struct BoxDistance {
    distance: f64,
    /// The tolerance plus a relative allowance for rounding in subdivision,
    /// projection, and the witness evaluation.
    threshold: f64,
}

struct PatchBound {
    bound: BoxDistance,
    depth: u32,
    patch: HomogeneousPatch,
}

impl PartialEq for PatchBound {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for PatchBound {}

impl PartialOrd for PatchBound {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for PatchBound {
    /// The nearest bound is the greatest, so the max-heap pops it first.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let excess = |bound: BoxDistance| bound.distance - bound.threshold;
        excess(other.bound).total_cmp(&excess(self.bound))
    }
}

fn patch_box_distance(patch: &HomogeneousPatch, target: [f64; 3]) -> Option<BoxDistance> {
    let mut bounds = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for control in patch.iter().flatten() {
        let weight = control[3];
        if weight.is_nan() || weight <= 0.0 {
            return None;
        }
        for axis in 0..3 {
            let coordinate = control[axis] / weight;
            if !coordinate.is_finite() {
                return None;
            }
            bounds[axis][0] = bounds[axis][0].min(coordinate);
            bounds[axis][1] = bounds[axis][1].max(coordinate);
        }
    }
    let mut squared = 0.0;
    let mut magnitude = 1.0_f64;
    for (axis, [low, high]) in bounds.into_iter().enumerate() {
        let coordinate = target[axis];
        let gap = (low - coordinate).max(coordinate - high).max(0.0);
        squared += gap * gap;
        magnitude = magnitude
            .max(coordinate.abs())
            .max(low.abs())
            .max(high.abs());
    }
    let distance = squared.sqrt();
    distance.is_finite().then_some(BoxDistance {
        distance,
        threshold: NURBS_SURFACE_MEMBERSHIP_TOLERANCE * (1.0 + EXCLUSION_RELATIVE_TOLERANCE)
            + EXCLUSION_MAGNITUDE_TOLERANCE * magnitude,
    })
}

/// Decompose a non-periodic positive-weight surface into Bezier patches.
fn homogeneous_patches(surface: &NurbsSurface) -> Option<Vec<HomogeneousPatch>> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;

    if surface.u_periodic() || surface.v_periodic() {
        return None;
    }
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    let spans = |knots: &[f64]| knots.windows(2).filter(|pair| pair[0] < pair[1]).count();
    let controls = spans(surface.u_knots())
        .checked_mul(spans(surface.v_knots()))?
        .checked_mul(u_degree.checked_add(1)?)?
        .checked_mul(v_degree.checked_add(1)?)?;
    if controls > EXCLUSION_CONTROL_LIMIT
        || surface.u_count().checked_mul(surface.v_count())? > EXCLUSION_CONTROL_LIMIT
    {
        return None;
    }
    let grid: Vec<Vec<[f64; 4]>> = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|pole| {
                        let pole = pole.get();
                        [pole.x, pole.y, pole.z, 1.0]
                    })
                    .collect()
            })
            .collect(),
        NurbsPoleGrid::Rational { rows } => {
            let mut scale = 0.0_f64;
            for pole in rows.iter().flatten() {
                let weight = pole.weight.get();
                if weight.is_nan() || weight <= 0.0 {
                    return None;
                }
                scale = scale.max(weight);
            }
            rows.iter()
                .map(|row| {
                    row.iter()
                        .map(|pole| {
                            let weight = pole.weight.get() / scale;
                            let point = pole.point.get();
                            [weight * point.x, weight * point.y, weight * point.z, weight]
                        })
                        .collect()
                })
                .collect()
        }
    };
    let v_count = surface.v_count();
    if grid.len() != surface.u_count() || grid.iter().any(|row| row.len() != v_count) {
        return None;
    }
    // Each u-span polygon of every v column, as `columns[v][span][a]`.
    let mut columns = Vec::with_capacity(v_count);
    for v in 0..v_count {
        let column: Vec<[f64; 4]> = grid.iter().map(|row| row[v]).collect();
        let spans = homogeneous_spans(u_degree, surface.u_knots(), &column)?;
        columns.push(spans);
    }
    let u_spans = columns.first()?.len();
    if columns.iter().any(|spans| spans.len() != u_spans) {
        return None;
    }
    let mut patches = Vec::new();
    for u_span in 0..u_spans {
        // Rows `a` of this u-span, each decomposed along v.
        let mut rows = Vec::with_capacity(u_degree + 1);
        for a in 0..=u_degree {
            let row: Vec<[f64; 4]> = columns
                .iter()
                .map(|spans| spans[u_span].controls.get(a).copied())
                .collect::<Option<_>>()?;
            rows.push(homogeneous_spans(v_degree, surface.v_knots(), &row)?);
        }
        let v_spans = rows.first()?.len();
        if rows.iter().any(|spans| spans.len() != v_spans) {
            return None;
        }
        for v_span in 0..v_spans {
            patches.push(
                rows.iter()
                    .map(|spans| spans[v_span].controls.clone())
                    .collect(),
            );
        }
    }
    Some(patches)
}

fn split_patch_u(patch: &HomogeneousPatch) -> [HomogeneousPatch; 2] {
    let columns = patch.first().map_or(0, Vec::len);
    let mut halves = [vec![Vec::new(); patch.len()], vec![Vec::new(); patch.len()]];
    for v in 0..columns {
        let column: Vec<[f64; 4]> = patch.iter().map(|row| row[v]).collect();
        for (half, polygon) in halves.iter_mut().zip(split(&column, 0.5)) {
            for (row, control) in half.iter_mut().zip(polygon) {
                row.push(control);
            }
        }
    }
    halves
}

fn split_patch_v(patch: &HomogeneousPatch) -> [HomogeneousPatch; 2] {
    let mut halves = [
        Vec::with_capacity(patch.len()),
        Vec::with_capacity(patch.len()),
    ];
    for row in patch {
        for (half, polygon) in halves.iter_mut().zip(split(row, 0.5)) {
            half.push(polygon);
        }
    }
    halves
}

#[cfg(test)]
mod tests {
    use super::{
        nearest_pole_witnesses_point, nurbs_surface_excludes_point, nurbs_surface_witness_distance,
        refine_nurbs_surface_point, NurbsSurface, Point2, Point3,
    };
    use cadmpeg_test_support::model::unit_square_surface;

    use cadmpeg_ir::geometry::nurbs::{NurbsSurfaceAxis, NurbsSurfaceLanes};

    /// A rational quadratic arch over two u spans, extruded along v.
    fn arch() -> NurbsSurface {
        let heights = [0.0, 2.0, 2.0, 0.0];
        let weights = [1.0, 2.0, 1.0, 1.0];
        let offsets = [0.0, 1.0, 2.0, 3.0];
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                (0..4)
                    .map(|u| {
                        [0.0, 1.0]
                            .into_iter()
                            .map(|v| Point3::new(offsets[u], v, heights[u]))
                            .collect()
                    })
                    .collect(),
                Some((0..4).map(|u| vec![weights[u]; 2]).collect()),
            ),
            false,
        )
        .expect("rational arch")
    }

    #[test]
    fn subdivided_bound_excludes_only_points_off_the_surface() {
        let surface = arch();
        crate::test_support::with_service_context(|ctx| {
            for u in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0] {
                for v in [0.0, 0.4, 1.0] {
                    let on = cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, &surface, u, v)
                        .expect("arch point")
                        .get();
                    assert!(!nurbs_surface_excludes_point(&surface, on), "{u} {v}");
                    let off = Point3::new(on.x, on.y, on.z - 0.25);
                    assert!(nurbs_surface_excludes_point(&surface, off), "{u} {v}");
                    let distance = nurbs_surface_witness_distance(ctx, &surface, off)
                        .expect("witness fits")
                        .expect("witness distance");
                    assert!(distance > super::NURBS_SURFACE_MEMBERSHIP_TOLERANCE);
                }
            }
            // Inside the control net's box, below the arch.
            assert!(nurbs_surface_excludes_point(
                &surface,
                Point3::new(1.5, 0.5, 0.2)
            ));
        });
    }

    /// Quadratic ridges over eight u spans and three v spans.
    fn ridges() -> NurbsSurface {
        let knots = |spans: u8| {
            let inner = (0..=spans).map(f64::from);
            let end = f64::from(spans);
            [0.0; 2]
                .into_iter()
                .chain(inner)
                .chain([end; 2])
                .collect::<Vec<f64>>()
        };
        NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, knots(8), false),
            NurbsSurfaceAxis::new(2, knots(3), false),
            NurbsSurfaceLanes::new(
                (0..10_u8)
                    .map(|u| {
                        (0..5_u8)
                            .map(|v| Point3::new(f64::from(u), f64::from(v), f64::from(u % 2)))
                            .collect()
                    })
                    .collect(),
                None,
            ),
            false,
        )
        .expect("ridged sheet")
    }

    #[test]
    fn nearest_pole_witnesses_only_points_on_the_surface() {
        let surface = ridges();
        crate::test_support::with_service_context(|ctx| {
            let witnessed = |point| {
                nearest_pole_witnesses_point(ctx, &surface, point).expect("one refinement fits")
            };
            for u in 0..=16_u8 {
                for v in 0..=6_u8 {
                    let (u, v) = (f64::from(u) / 2.0, f64::from(v) / 2.0);
                    let on = cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, &surface, u, v)
                        .expect("ridge point")
                        .get();
                    assert!(witnessed(on), "{u} {v}");
                    let off = Point3::new(on.x, on.y, on.z + 0.05);
                    assert!(!witnessed(off), "{u} {v}");
                }
            }
        });
    }

    #[test]
    fn oversized_surface_defers_to_the_witness_search() {
        let side = 257_u16;
        let knots: Vec<f64> = std::iter::once(0.0)
            .chain((0..side).map(f64::from))
            .chain(std::iter::once(f64::from(side - 1)))
            .collect();
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, knots.clone(), false),
            NurbsSurfaceAxis::new(1, knots, false),
            NurbsSurfaceLanes::new(
                (0..side)
                    .map(|u| {
                        (0..side)
                            .map(|v| Point3::new(f64::from(u), f64::from(v), f64::from(u % 2)))
                            .collect()
                    })
                    .collect(),
                None,
            ),
            false,
        )
        .expect("large ridged sheet");
        // Off the sheet, yet only a decomposition the size limit forbids
        // could prove it.
        assert!(!nurbs_surface_excludes_point(
            &surface,
            Point3::new(0.5, 0.5, 0.9)
        ));
    }

    #[test]
    fn subdivided_bound_defers_points_within_tolerance() {
        let surface = unit_square_surface();
        let near = Point3::new(0.3, 0.7, 0.5 * super::NURBS_SURFACE_MEMBERSHIP_TOLERANCE);
        assert!(!nurbs_surface_excludes_point(&surface, near));
    }

    #[test]
    fn membership_stops_after_a_complete_point_witness() {
        let surface = unit_square_surface();
        crate::test_support::with_service_context(|ctx| {
            let distance =
                nurbs_surface_witness_distance(ctx, &surface, Point3::new(0.3, 0.7, 0.0))
                    .expect("one planar witness fits")
                    .expect("point witness");
            assert!(distance <= super::NURBS_SURFACE_MEMBERSHIP_TOLERANCE);
        });
    }

    #[test]
    fn stationary_refinement_does_not_repeat_the_same_evaluation() {
        let surface = unit_square_surface();
        crate::test_support::with_service_context(|ctx| {
            let distance = refine_nurbs_surface_point(
                ctx,
                &surface,
                Point3::new(0.5, 0.5, 0.25),
                Point2::new(0.5, 0.5),
                [[0.0, 1.0]; 2],
            )
            .expect("one stationary step fits")
            .expect("finite residual");
            assert_eq!(distance, 0.25);
        });
    }

    #[test]
    fn exact_point_witness_does_not_require_finite_derivatives() {
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![
                        Point3::new(f64::MAX, 0.0, 0.0),
                        Point3::new(f64::MAX, 1.0, 0.0),
                    ],
                    vec![
                        Point3::new(-f64::MAX, 0.0, 0.0),
                        Point3::new(-f64::MAX, 1.0, 0.0),
                    ],
                ],
                None,
            ),
            false,
        )
        .expect("valid bilinear surface");
        crate::test_support::with_service_context(|ctx| {
            assert!(
                cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::nurbs_surface_partials(
                    ctx, &surface, 0.0, 0.0
                ))
                .expect("check the value is finite")
                .is_none()
            );
            assert_eq!(
                refine_nurbs_surface_point(
                    ctx,
                    &surface,
                    Point3::new(f64::MAX, 0.0, 0.0),
                    Point2::new(0.0, 0.0),
                    [[0.0, 1.0]; 2],
                )
                .expect("refine NURBS surface point"),
                Some(0.0)
            );
        });
    }

    /// THROWAWAY: old and new membership on the same inputs.
    #[test]
    fn throwaway_old_and_new_membership() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1_u64 << 53) as f64
        };
        let old = |ctx: &cadmpeg_core::decode::DecodeContext<'_>, surface: &NurbsSurface, point| {
            if super::super::point_outside_nurbs_control_bounds(point, surface) {
                return false;
            }
            if nearest_pole_witnesses_point(ctx, surface, point).unwrap() {
                return true;
            }
            if nurbs_surface_excludes_point(surface, point) {
                return false;
            }
            nurbs_surface_witness_distance(ctx, surface, point)
                .unwrap()
                .is_some_and(|d| d <= super::NURBS_SURFACE_MEMBERSHIP_TOLERANCE)
        };
        let wall = super::super::surface_point_tests::narrow_wall();
        crate::test_support::with_service_context(|ctx| {
            println!("wall old {}", old(ctx, &wall, Point3::new(10.0, 0.5, 50.0)));
        });
        let mut times = [[std::time::Duration::ZERO; 2]; 6];
        let mut worst = [std::time::Duration::ZERO; 2];
        let mut counts = [[0usize; 4]; 6];
        for case in 0..60 {
            let (degree, spans) = [(1, 1), (2, 3), (3, 5), (3, 12), (5, 4), (3, 1)][case % 6];
            let n = degree + spans;
            let rough = [0.05, 0.5, 3.0][case / 6 % 3];
            let knots = || {
                let mut knots = vec![0.0; degree + 1];
                knots.extend((1..spans).map(|i| i as f64));
                knots.extend(vec![spans as f64; degree + 1]);
                knots
            };
            let rows = (0..n)
                .map(|i| {
                    (0..n)
                        .map(|j| {
                            Point3::new(
                                i as f64 * 10.0 + rough * random(),
                                j as f64 * 10.0 + rough * random(),
                                rough * 5.0 * random(),
                            )
                        })
                        .collect()
                })
                .collect();
            let surface = NurbsSurface::from_lanes(
                NurbsSurfaceAxis::new(degree as u32, knots(), false),
                NurbsSurfaceAxis::new(degree as u32, knots(), false),
                NurbsSurfaceLanes::new(rows, None),
                false,
            )
            .unwrap();
            for _ in 0..60 {
                let (u, v) = (random() * spans as f64, random() * spans as f64);
                for (kind, off) in [0.0, 0.0019, 0.0021, 0.01, 0.2, 2.0]
                    .into_iter()
                    .enumerate()
                {
                    crate::test_support::with_service_context(|ctx| {
                        let partials = cadmpeg_ir::eval::finite_or_refusal(
                            cadmpeg_ir::eval::nurbs_surface_partials(ctx, &surface, u, v),
                        )
                        .unwrap()
                        .unwrap();
                        let n = partials.du.cross(*partials.dv);
                        let n = n.scale(off / n.norm());
                        let p = partials.point;
                        let point = Point3::new(p.x + n.x, p.y + n.y, p.z + n.z);
                        let start = std::time::Instant::now();
                        let a = old(ctx, &surface, point);
                        let middle = std::time::Instant::now();
                        let b = super::super::point_on_nurbs_surface(ctx, point, &surface).unwrap();
                        let end = std::time::Instant::now();
                        times[kind][0] += middle - start;
                        times[kind][1] += end - middle;
                        worst[0] = worst[0].max(middle - start);
                        worst[1] = worst[1].max(end - middle);
                        counts[kind][usize::from(a) * 2 + usize::from(b)] += 1;
                        if a != b {
                            println!("DIFF case {case} off {off} uv {u} {v} old {a} new {b}");
                        }
                    });
                }
            }
        }
        for kind in 0..6 {
            println!(
                "kind {kind} old/new time {:?} counts(ff,ft,tf,tt) {:?}",
                times[kind], counts[kind]
            );
        }
        println!("worst {worst:?}");
    }
}
