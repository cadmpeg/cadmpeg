// SPDX-License-Identifier: Apache-2.0
//! Bounded spline fits of evaluated CATIA surface charts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::eval::jet_section::RollingBallJetSection;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::nurbs::bezier::cubic_through;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;

use super::super::bezier::{quintic_poles, segment_knots, BezierPatch};
use super::interval_parameter as parameter;

const U_DEGREE: usize = 3;
pub(in crate::families::freeform) const FIT_ERROR_MM: f64 = 0.0002;
// resource-cap: MAX_CELLS = 4
const MAX_CELLS: usize = 48 * 48;
// resource-cap: MAX_REFINEMENTS = 4
const MAX_REFINEMENTS: usize = 9;
// resource-cap: MAX_QUINTIC_CELLS = 4
const MAX_QUINTIC_CELLS: usize = 16_384;
// resource-cap: MAX_QUINTIC_REFINEMENTS = 4
const MAX_QUINTIC_REFINEMENTS: usize = 12;
const SITES: [f64; U_DEGREE + 1] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
const HOLDOUTS: [f64; 3] = [0.2, 0.5, 0.8];
const OFFSET_PROBE: f64 = 0.4;
const RADIAL_NORMAL_TOLERANCE: f64 = 0.02;
const RAIL_TOLERANCE: f64 = 1.0e-9;

pub(super) fn offset_point(
    surface: &NurbsSurface,
    distance: f64,
    u: f64,
    v: f64,
) -> Option<Point3> {
    let partials =
        eval::nurbs_surface_partials(EvaluationAdmission::Standard, surface, u, v, None).ok()?;
    let normal =
        UnitVector3::normalized_by_largest_component(partials.du.get().cross(partials.dv.get()))?;
    Some(partials.point.get().translated(*normal.as_raw(), distance))
}

struct Division<const V: usize> {
    v_poles: fn([[f64; 3]; V]) -> [[f64; 3]; V],
    first_spans: usize,
    cells: usize,
    refinements: usize,
}

const BICUBIC: Division<4> = Division {
    v_poles: cubic_through,
    first_spans: usize::MAX,
    cells: MAX_CELLS,
    refinements: MAX_REFINEMENTS,
};

const QUINTIC: Division<6> = Division {
    v_poles: quintic_poles,
    first_spans: 32,
    cells: MAX_QUINTIC_CELLS,
    refinements: MAX_QUINTIC_REFINEMENTS,
};

struct SpanRows<R> {
    sites: [R; U_DEGREE + 1],
    holdouts: [R; HOLDOUTS.len()],
    at_break: Option<(f64, R)>,
}

impl<R: Fn(f64) -> Option<Point3>> SpanRows<R> {
    fn new(row: &impl Fn(f64) -> Option<R>, u: [f64; 2], breaks: &[f64]) -> Option<Self> {
        let at = |fraction| row(parameter(u, fraction));
        let [s0, s1, s2, s3] = SITES;
        let [h0, h1, h2] = HOLDOUTS;
        Some(Self {
            sites: [at(s0)?, at(s1)?, at(s2)?, at(s3)?],
            holdouts: [at(h0)?, at(h1)?, at(h2)?],
            at_break: match middle_break(breaks, u) {
                Some(at) => Some(((at - u[0]) / (u[1] - u[0]), row(at)?)),
                None => None,
            },
        })
    }
}

fn seeds(knots: impl Iterator<Item = f64>, [lo, hi]: [f64; 2]) -> Vec<f64> {
    let mut points = vec![lo];
    let mut previous = lo;
    for knot in knots {
        // A trim and a native break may round to adjacent parameters.
        // Keep the requested endpoints and avoid fitting a whole Bezier
        // segment where the interior samples round back to its ends.
        let distinct = |a: f64, b: f64| b - a > 32.0 * f64::EPSILON * a.abs().max(b.abs());
        if distinct(previous, knot) && distinct(knot, hi) {
            points.push(knot);
            previous = knot;
        }
    }
    points.push(hi);
    points
}

fn first_points(breaks: &[f64], spans: usize) -> Option<Vec<f64>> {
    let [lo, inner @ .., hi] = breaks else {
        return None;
    };
    if spans == 0 {
        return None;
    }
    let step = if inner.is_empty() {
        1
    } else {
        inner
            .len()
            .checked_sub(1)?
            .checked_div(spans)?
            .checked_add(1)?
    };
    let mut points = vec![*lo];
    points.extend(inner.iter().step_by(step));
    points.push(*hi);
    Some(points)
}

fn middle_break(breaks: &[f64], [lo, hi]: [f64; 2]) -> Option<f64> {
    let inside = breaks.partition_point(|&at| at <= lo)..breaks.partition_point(|&at| at < hi);
    let from_middle = |at: &f64| (at - lo.midpoint(hi)).abs();
    breaks
        .get(inside)?
        .iter()
        .copied()
        .min_by(|a, b| from_middle(a).total_cmp(&from_middle(b)))
}

fn refined(points: &[f64], breaks: &[f64], splits: &BTreeSet<usize>) -> Option<Vec<f64>> {
    let mut output = Vec::new();
    for (i, span) in points.windows(2).enumerate() {
        output.push(span[0]);
        if splits.contains(&i) {
            let span = [span[0], span[1]];
            let cut = middle_break(breaks, span).unwrap_or_else(|| span[0].midpoint(span[1]));
            if cut <= span[0] || cut >= span[1] {
                return None;
            }
            output.push(cut);
        }
    }
    output.push(*points.last()?);
    Some(output)
}

fn spline_axis(points: &[f64], degree: usize) -> Option<NurbsSurfaceAxis> {
    let knots = segment_knots(points, degree)?;
    Some(NurbsSurfaceAxis::new(
        u32::try_from(degree).ok()?,
        knots,
        false,
    ))
}

fn clamp_near_domain(bounds: [f64; 2], knots: &[f64]) -> [f64; 2] {
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return bounds;
    };
    bounds.map(|value| {
        let clamped = value.clamp(first, last);
        if (value - clamped).abs() <= RAIL_TOLERANCE {
            clamped
        } else {
            value
        }
    })
}

fn clamp_near_knots(bounds: [f64; 2], knots: &[f64]) -> [f64; 2] {
    let [raw_lo, raw_hi] = clamp_near_domain(bounds, knots);
    if raw_hi - raw_lo <= 10.0 * RAIL_TOLERANCE {
        return [raw_lo, raw_hi];
    }
    let mut lo = raw_lo;
    let mut hi = raw_hi;
    for &knot in knots {
        if knot > lo && knot < hi && knot - raw_lo <= RAIL_TOLERANCE {
            lo = knot;
        }
    }
    for &knot in knots.iter().rev() {
        if knot > lo && knot < hi && raw_hi - knot <= RAIL_TOLERANCE {
            hi = knot;
        }
    }
    [lo, hi]
}

pub(in crate::families::freeform) fn offset(
    source: &NurbsSurface,
    distance: f64,
    [u, v]: [[f64; 2]; 2],
) -> Option<NurbsSurface> {
    let u = clamp_near_knots(u, source.u_knots().as_slice());
    let v = clamp_near_knots(v, source.v_knots().as_slice());
    let tensor = Tensor::new(source);
    let u_breaks = seeds(source.u_knots().iter().copied(), u);
    let v_breaks = seeds(source.v_knots().iter().copied(), v);
    let row = |u| {
        let row = tensor.as_ref().and_then(|tensor| tensor.row(u));
        Some(move |v| {
            row.as_ref()
                .and_then(|row| row.offset_point(v, distance))
                .or_else(|| offset_point(source, distance, u, v))
        })
    };
    fit(&BICUBIC, &u_breaks, &v_breaks, &row).or_else(|| fit(&QUINTIC, &u_breaks, &v_breaks, &row))
}

struct Tensor<'a> {
    knots: [&'a [f64]; 2],
    degrees: [usize; 2],
    poles: Vec<Vec<[f64; 4]>>,
}

/// A surface and its `u` derivative at one `u`, as curves in `v`.
struct TensorRow<'a> {
    knots: &'a [f64],
    degree: usize,
    poles: Vec<[[f64; 4]; 2]>,
}

impl<'a> Tensor<'a> {
    fn new(surface: &'a NurbsSurface) -> Option<Self> {
        let poles = (0..surface.u_count())
            .map(|u| {
                (0..surface.v_count())
                    .map(|v| {
                        let pole = surface.pole(u, v)?.get();
                        let weight = surface
                            .weight(u, v)
                            .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get);
                        Some([pole.x * weight, pole.y * weight, pole.z * weight, weight])
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            knots: [surface.u_knots().as_slice(), surface.v_knots().as_slice()],
            degrees: [
                usize::try_from(surface.u_degree()).ok()?,
                usize::try_from(surface.v_degree()).ok()?,
            ],
            poles,
        })
    }

    fn row(&self, u: f64) -> Option<TensorRow<'a>> {
        let (first, basis) = basis(self.knots[0], self.degrees[0], self.poles.len(), u)?;
        let columns = self.poles.first()?;
        let mut poles = vec![[[0.0; 4]; 2]; columns.len()];
        for (row, &[value, slope]) in self.poles.get(first..)?.iter().zip(&basis) {
            for ([point, along_u], pole) in poles.iter_mut().zip(row) {
                *point = add_scaled(*point, value, pole);
                *along_u = add_scaled(*along_u, slope, pole);
            }
        }
        Some(TensorRow {
            knots: self.knots[1],
            degree: self.degrees[1],
            poles,
        })
    }
}

impl TensorRow<'_> {
    fn offset_point(&self, v: f64, distance: f64) -> Option<Point3> {
        let (first, basis) = basis(self.knots, self.degree, self.poles.len(), v)?;
        let [mut point, mut du, mut dv] = [[0.0; 4]; 3];
        for ([pole, along_u], &[value, slope]) in self.poles.get(first..)?.iter().zip(&basis) {
            point = add_scaled(point, value, pole);
            du = add_scaled(du, value, along_u);
            dv = add_scaled(dv, slope, pole);
        }
        let weight = point[3];
        if weight == 0.0 {
            return None;
        }
        let point = Point3::new(point[0] / weight, point[1] / weight, point[2] / weight);
        // The quotient rule leaves the weight as a common factor, which the normal drops.
        let tangent = |[dx, dy, dz, dw]: [f64; 4]| {
            Vector3::new(dx - dw * point.x, dy - dw * point.y, dz - dw * point.z)
        };
        let normal = UnitVector3::normalized_by_largest_component(tangent(du).cross(tangent(dv)))?;
        let point = point.translated(*normal.as_raw(), distance);
        (point.x.is_finite() && point.y.is_finite() && point.z.is_finite()).then_some(point)
    }
}

fn add_scaled([x, y, z, w]: [f64; 4], weight: f64, pole: &[f64; 4]) -> [f64; 4] {
    [
        x + weight * pole[0],
        y + weight * pole[1],
        z + weight * pole[2],
        w + weight * pole[3],
    ]
}

fn basis(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<(usize, Vec<[f64; 2]>)> {
    let (lo, hi) = (*knots.get(degree)?, *knots.get(count)?);
    if degree == 0 || !(lo..=hi).contains(&t) || lo >= hi {
        return None;
    }
    let mut span = degree.checked_add(
        knots
            .get(degree.checked_add(1)?..count)?
            .partition_point(|&knot| knot <= t),
    )?;
    while *knots.get(span)? >= *knots.get(span.checked_add(1)?)? {
        span = span.checked_sub(1).filter(|&span| span >= degree)?;
    }
    let scale = f64::from(u32::try_from(degree).ok()?);
    let mut splines = vec![[1.0, 0.0]];
    for level in 1..=degree {
        let [mut carried, mut slope] = [0.0; 2];
        for (index, spline) in splines.iter_mut().enumerate() {
            let right_index = span.checked_add(1)?.checked_add(index)?;
            let left_index = right_index.checked_sub(level)?;
            let (left, right) = (*knots.get(left_index)?, *knots.get(right_index)?);
            let share = spline[0] / (right - left);
            *spline = [(right - t).mul_add(share, carried), slope - scale * share];
            carried = (t - left) * share;
            slope = scale * share;
        }
        splines.push([carried, slope]);
    }
    Some((span.checked_sub(degree)?, splines))
}

pub(in crate::families::freeform) fn rolling(
    definition: &ProceduralSurfaceDefinition,
    variable_radius: bool,
    limits: [[f64; 2]; 2],
) -> Option<NurbsSurface> {
    rolling_sections(definition, limits, |u| {
        eval::jet_section::rolling_ball_jet_section(definition, u, variable_radius).ok()
    })
}

pub(in crate::families::freeform) fn rolling_offset(
    definition: &ProceduralSurfaceDefinition,
    fitted: &NurbsSurface,
    distance: f64,
    [u, v]: [[f64; 2]; 2],
) -> Option<NurbsSurface> {
    let section = |u, growth| {
        eval::jet_section::rolling_ball_jet_section(definition, u, false)
            .ok()?
            .grown(growth)
    };
    let v = v.map(|v| {
        let rail = v.clamp(0.0, 1.0);
        if (v - rail).abs() <= RAIL_TOLERANCE {
            rail
        } else {
            v
        }
    });
    let site = [parameter(u, OFFSET_PROBE), parameter(v, OFFSET_PROBE)];
    let probe = offset_point(fitted, distance, site[0], site[1])?;
    let growth = [distance, -distance].into_iter().find(|&growth| {
        section(site[0], growth)
            .and_then(|section| section.point(site[1]).ok())
            .is_some_and(|point| {
                point.distance(probe) <= RADIAL_NORMAL_TOLERANCE * distance.abs() + FIT_ERROR_MM
            })
    })?;
    rolling_sections(definition, [u, v], |u| section(u, growth))
}

fn rolling_sections(
    definition: &ProceduralSurfaceDefinition,
    [u, v]: [[f64; 2]; 2],
    section: impl Fn(f64) -> Option<RollingBallJetSection>,
) -> Option<NurbsSurface> {
    let ProceduralSurfaceDefinition::RollingBallJet(jet) = definition else {
        return None;
    };
    let stations = seeds(jet.stations().iter().map(|s| s.knot.get()), u);
    let row = |u| {
        section(u).map(|section| {
            move |v| {
                section
                    .point(v)
                    .ok()
                    .map(cadmpeg_ir::scalar::FinitePoint3::get)
            }
        })
    };
    fit(&BICUBIC, &stations, &v, &row).or_else(|| fit(&QUINTIC, &stations, &v, &row))
}

pub(super) fn bounded(
    u_knots: impl Iterator<Item = f64>,
    [u, v]: [[f64; 2]; 2],
    evaluate: impl Fn(f64, f64) -> Option<Point3>,
) -> Option<NurbsSurface> {
    let evaluate = &evaluate;
    fit(&BICUBIC, &seeds(u_knots, u), &v, &|u| {
        Some(move |v| evaluate(u, v))
    })
}

fn append_patch<const V: usize>(
    strip: &mut [Vec<Point3>; U_DEGREE + 1],
    BezierPatch(poles): &BezierPatch<V>,
    ordinal: usize,
) {
    for (row, segment) in strip.iter_mut().zip(poles) {
        let own = segment.iter().skip(usize::from(ordinal != 0));
        row.extend(own.copied().map(Point3::from));
    }
}

fn fit<const V: usize, R: Fn(f64) -> Option<Point3>>(
    division: &Division<V>,
    u_breaks: &[f64],
    v_breaks: &[f64],
    row: &impl Fn(f64) -> Option<R>,
) -> Option<NurbsSurface> {
    let mut u_points = first_points(u_breaks, division.first_spans)?;
    let mut v_points = v_breaks.to_vec();
    let mut settled = HashMap::<[u64; 4], BezierPatch<V>>::new();
    for _ in 0..=division.refinements {
        let cells = u_points
            .len()
            .checked_sub(1)?
            .checked_mul(v_points.len().checked_sub(1)?)?;
        if cells == 0 || cells > division.cells {
            return None;
        }
        let mut u_splits = BTreeSet::new();
        let mut v_splits = BTreeSet::new();
        let mut rows = Vec::new();
        for (i, u_span) in u_points.windows(2).enumerate() {
            let u = [u_span[0], u_span[1]];
            let mut strip: [Vec<_>; U_DEGREE + 1] = std::array::from_fn(|_| Vec::new());
            let mut span_rows = None;
            for (j, v_span) in v_points.windows(2).enumerate() {
                let v = [v_span[0], v_span[1]];
                let key = [u[0], u[1], v[0], v[1]].map(f64::to_bits);
                if let Some(patch) = settled.get(&key) {
                    append_patch(&mut strip, patch, j);
                    continue;
                }
                let SpanRows {
                    sites,
                    holdouts,
                    at_break,
                } = match &span_rows {
                    Some(rows) => rows,
                    None => span_rows.insert(SpanRows::new(row, u, u_breaks)?),
                };
                let patch = BezierPatch::through(sites, v, division.v_poles)?;
                let holds = |curve: &R, s, t| {
                    Some(curve(parameter(v, t))?.distance(patch.point(s, t)) <= FIT_ERROR_MM)
                };
                let [lower, .., upper] = sites;
                let mut split_u = false;
                let mut split_v = false;
                for (t, curve) in HOLDOUTS.into_iter().zip(holdouts) {
                    split_u |= !holds(curve, t, 0.0)? || !holds(curve, t, 1.0)?;
                    split_v |= !holds(lower, 0.0, t)? || !holds(upper, 1.0, t)?;
                }
                if let (false, Some((s, curve))) = (split_u, at_break) {
                    for t in [0.0, 0.5, 1.0] {
                        split_u |= !holds(curve, *s, t)?;
                    }
                }
                if !split_u && !split_v {
                    for (s, curve) in HOLDOUTS.into_iter().zip(holdouts) {
                        for t in HOLDOUTS {
                            if !holds(curve, s, t)? {
                                split_u = true;
                                split_v = true;
                            }
                        }
                    }
                }
                if split_u {
                    u_splits.insert(i);
                }
                if split_v {
                    v_splits.insert(j);
                }
                if !split_u && !split_v {
                    settled.insert(key, patch);
                }
                append_patch(&mut strip, &patch, j);
            }
            rows.extend(strip.into_iter().skip(usize::from(i != 0)));
        }
        if u_splits.is_empty() && v_splits.is_empty() {
            return NurbsSurface::new(
                spline_axis(&u_points, U_DEGREE)?,
                spline_axis(&v_points, V.checked_sub(1)?)?,
                NurbsPoleGrid::Polynomial { rows },
                false,
            )
            .ok();
        }
        u_points = refined(&u_points, u_breaks, &u_splits)?;
        v_points = refined(&v_points, v_breaks, &v_splits)?;
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn fit_seeds_keep_the_trim_limits_without_roundoff_spans() {
        let a = 1.0_f64;
        let b = 2.0_f64;
        let knots = [
            a.next_up(),
            1.25,
            1.25_f64.next_up(),
            b - 1e-10,
            b.next_down(),
        ];
        assert_eq!(
            super::seeds(knots.into_iter(), [a, b]),
            [a, 1.25, b - 1e-10, b]
        );
    }
    #[test]
    fn a_rolling_ball_fits_a_range_that_ends_at_or_below_zero() {
        use cadmpeg_ir::geometry::blends::{
            RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation,
            RollingBallJetStations,
        };
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FiniteReal;
        use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

        let finite = |value| FiniteReal::new(value).expect("finite");
        let point = |x, y, z| FinitePoint3::new(Point3::new(x, y, z)).expect("finite");
        let derivative = |x| {
            let along = FiniteVector3::from_components(finite(x), finite(0.0), finite(0.0));
            RollingBallJetDerivative {
                first_limit: along,
                second_limit: along,
                center: along,
                angle: finite(0.0),
            }
        };
        for range in [[-1.0, 0.0], [-2.0, -1.0], [1.0, 2.0]] {
            let stations = range
                .map(|u| RollingBallJetStation {
                    knot: finite(u),
                    multiplicity: 6,
                    site: RollingBallJetSite {
                        first_limit: point(u, 1.0, 0.0),
                        second_limit: point(u, 0.0, 1.0),
                        center: point(u, 0.0, 0.0),
                        angle: finite(std::f64::consts::FRAC_PI_2),
                        first_derivative: derivative(1.0),
                        second_derivative: derivative(0.0),
                    },
                })
                .to_vec();
            let jet = RollingBallJetStations::from_parts(5, stations).expect("jet");
            let definition = ProceduralSurfaceDefinition::RollingBallJet(jet);
            let surface = super::rolling(&definition, false, [range, [0.0, 1.0]])
                .expect("a straight quarter pipe fits");
            let end = surface.pole(surface.u_count() - 1, 0).expect("pole").get();
            assert!(end.distance(Point3::new(range[1], 1.0, 0.0)) < 1.0e-9);
        }
    }

    use super::*;

    #[test]
    fn rational_rows_offset_as_the_surface_evaluator_does() {
        let weight = std::f64::consts::FRAC_1_SQRT_2;
        let weighted = |point, weight| cadmpeg_ir::geometry::nurbs::WeightedPole3 {
            point,
            weight: cadmpeg_ir::scalar::NonZeroReal::new(weight).expect("pole weight"),
        };
        let rows = [0.0, 1.0, 3.0]
            .map(|z| {
                let radius = 2.0 + z;
                vec![
                    weighted(Point3::new(radius, 0.0, z), 1.0),
                    weighted(Point3::new(radius, radius, z), weight),
                    weighted(Point3::new(0.0, radius, z), 1.0),
                ]
            })
            .to_vec();
        let source = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 3.0, 3.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
            NurbsPoleGrid::Rational { rows },
            false,
        )
        .expect("conical strip");
        let tensor = Tensor::new(&source).expect("pole grid");
        for u in [0.0, 0.4, 1.0, 2.5, 3.0] {
            let row = tensor.row(u).expect("row inside the domain");
            for v in [0.0, 0.3, 1.0] {
                let expected = offset_point(&source, 0.5, u, v).expect("evaluated offset");
                let actual = row.offset_point(v, 0.5).expect("row offset");
                assert!(actual.distance(expected) <= 1.0e-12);
            }
        }
        assert!(tensor.row(3.5).is_none());
    }

    #[test]
    fn oversized_tensor_grid_stops_before_surface_evaluation() {
        let points = (0..=64).map(f64::from).collect::<Vec<_>>();
        let refuse =
            |_| -> Option<fn(f64) -> Option<Point3>> { panic!("grid exceeds the cell budget") };
        assert!(fit(&BICUBIC, &points, &points, &refuse).is_none());
    }

    #[test]
    fn clamp_near_knots_snaps_slivers_at_interior_knots_only_for_wide_spans() {
        let interior = 39.0_f64;
        let knots = [38.0, 38.0, interior, interior, 40.0, 40.0];
        let one_ulp_below = f64::from_bits(interior.to_bits() - 1);
        assert_eq!(
            clamp_near_knots([one_ulp_below, 39.8], &knots),
            [interior, 39.8]
        );
        assert_eq!(
            clamp_near_knots([38.2, interior + 1.0e-12], &knots),
            [38.2, interior]
        );
        assert_eq!(
            clamp_near_knots([interior - 1.0e-9, interior + 1.0e-9], &knots),
            [interior - 1.0e-9, interior + 1.0e-9],
            "tiny genuine span is not collapsed"
        );
        assert_eq!(
            clamp_near_knots([interior - 1.0e-6, 39.8], &knots),
            [interior - 1.0e-6, 39.8],
            "offset beyond rail tolerance is preserved"
        );
    }

    #[test]
    fn offset_fits_past_a_one_ulp_sliver_across_a_c0_interior_knot() {
        let kink = 39.0_f64;
        let rows = vec![
            vec![Point3::new(38.0, 0.0, 0.0), Point3::new(38.0, 1.0, 0.0)],
            vec![Point3::new(kink, 0.0, 0.0), Point3::new(kink, 1.0, 0.0)],
            vec![Point3::new(40.0, 0.0, 0.01), Point3::new(40.0, 1.0, 0.01)],
        ];
        let source = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![38.0, 38.0, kink, 40.0, 40.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial { rows },
            false,
        )
        .expect("piecewise-planar surface with C0 kink");
        let one_ulp_below = f64::from_bits(kink.to_bits() - 1);
        let fitted =
            offset(&source, 1.0, [[one_ulp_below, 40.0], [0.0, 1.0]]).expect("sliver is snapped");
        let expected = offset_point(&source, 1.0, 39.5, 0.5).expect("offset midpoint");
        let actual =
            eval::nurbs_surface_partials(EvaluationAdmission::Standard, &fitted, 39.5, 0.5, None)
                .expect("evaluated fitted surface")
                .point
                .get();
        assert!(actual.distance(expected) <= FIT_ERROR_MM);
    }
}
