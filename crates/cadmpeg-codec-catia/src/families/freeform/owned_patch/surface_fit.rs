// SPDX-License-Identifier: Apache-2.0
//! Bounded spline fits of evaluated CATIA surface charts.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::eval::jet_section::RollingBallJetSection;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;

const DEGREE: usize = 3;
pub(in crate::families::freeform) const FIT_ERROR_MM: f64 = 0.0002;
// resource-cap: MAX_CELLS = 4
const MAX_CELLS: usize = 48 * 48;
// resource-cap: MAX_REFINEMENTS = 4
const MAX_REFINEMENTS: usize = 9;
const SITES: [f64; DEGREE + 1] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
const HOLDOUTS: [f64; 3] = [0.2, 0.5, 0.8];
/// Fraction of each axis at which an offset selects the side of its normal.
const OFFSET_PROBE: f64 = 0.4;
/// Largest angle between the normal of a rolling ball and the radius of its
/// section for which the offset is taken along the radius.
const RADIAL_NORMAL_TOLERANCE: f64 = 0.02;
/// Arc fraction by which a stored limit may pass a rail.
const RAIL_TOLERANCE: f64 = 1.0e-9;

pub(super) fn offset_point(
    surface: &NurbsSurface,
    distance: f64,
    u: f64,
    v: f64,
) -> Option<Point3> {
    let partials =
        eval::nurbs_surface_partials(EvaluationAdmission::Standard, surface, u, v).ok()?;
    let normal =
        UnitVector3::normalized_by_largest_component(partials.du.get().cross(partials.dv.get()))?;
    Some(partials.point.get().translated(*normal.as_raw(), distance))
}

fn parameter([a, b]: [f64; 2], fraction: f64) -> f64 {
    if fraction == 0.0 {
        a
    } else if fraction == 1.0 {
        b
    } else {
        (b - a).mul_add(fraction, a)
    }
}

fn control_row([a, b, c, d]: [Point3; 4]) -> [Point3; 4] {
    let bc = |a: f64, b: f64, c: f64, d: f64| {
        let first_residual = 27.0 * (b - a) - (d - a);
        let second_residual = 27.0 * (c - a) - 8.0 * (d - a);
        [
            a + (2.0 * first_residual - second_residual) / 18.0,
            a + (2.0 * second_residual - first_residual) / 18.0,
        ]
    };
    let [x1, x2] = bc(a.x, b.x, c.x, d.x);
    let [y1, y2] = bc(a.y, b.y, c.y, d.y);
    let [z1, z2] = bc(a.z, b.z, c.z, d.z);
    [a, Point3::new(x1, y1, z1), Point3::new(x2, y2, z2), d]
}

type Cell = [[Point3; DEGREE + 1]; DEGREE + 1];

/// The surface rows that the cells between two `u` parameters sample: one at
/// each interpolation site, then one at each holdout.
struct SpanRows<R> {
    sites: [R; DEGREE + 1],
    holdouts: [R; HOLDOUTS.len()],
}

impl<R: Fn(f64) -> Option<Point3>> SpanRows<R> {
    fn new(row: &impl Fn(f64) -> Option<R>, u: [f64; 2]) -> Option<Self> {
        let at = |fraction| row(parameter(u, fraction));
        let [s0, s1, s2, s3] = SITES;
        let [h0, h1, h2] = HOLDOUTS;
        Some(Self {
            sites: [at(s0)?, at(s1)?, at(s2)?, at(s3)?],
            holdouts: [at(h0)?, at(h1)?, at(h2)?],
        })
    }
}

fn cell(sites: &[impl Fn(f64) -> Option<Point3>; DEGREE + 1], v: [f64; 2]) -> Option<Cell> {
    let mut rows = [[Point3::new(0.0, 0.0, 0.0); DEGREE + 1]; DEGREE + 1];
    for (row, evaluate) in rows.iter_mut().zip(sites) {
        for (sample, g) in row.iter_mut().zip(SITES) {
            *sample = evaluate(parameter(v, g))?;
        }
        *row = control_row(*row);
    }
    for j in 0..=DEGREE {
        let column = control_row(rows.map(|row| row[j]));
        for (row, pole) in rows.iter_mut().zip(column) {
            row[j] = pole;
        }
    }
    Some(rows)
}

fn evaluate_cell(poles: &Cell, u: f64, v: f64) -> Point3 {
    let lerp = |a: Point3, b: Point3, t| a.translated(b.vector_from(a), t);
    let curve = |[a, b, c, d]: [Point3; 4], t| {
        let [ab, bc, cd] = [lerp(a, b, t), lerp(b, c, t), lerp(c, d, t)];
        lerp(lerp(ab, bc, t), lerp(bc, cd, t), t)
    };
    curve(poles.map(|row| curve(row, v)), u)
}

fn seeds(knots: impl Iterator<Item = f64>, [lo, hi]: [f64; 2]) -> Vec<f64> {
    let mut points = vec![lo];
    for knot in knots {
        if knot > lo && knot < hi && points.last() != Some(&knot) {
            points.push(knot);
        }
    }
    points.push(hi);
    points
}

fn refined(points: &[f64], splits: &BTreeSet<usize>) -> Option<Vec<f64>> {
    let mut output = Vec::new();
    for (i, span) in points.windows(2).enumerate() {
        output.push(span[0]);
        if splits.contains(&i) {
            let mid = span[0].midpoint(span[1]);
            if mid <= span[0] || mid >= span[1] {
                return None;
            }
            output.push(mid);
        }
    }
    output.push(*points.last()?);
    Some(output)
}

fn spline_axis(points: &[f64]) -> NurbsSurfaceAxis {
    let mut knots = Vec::new();
    for (i, &t) in points.iter().enumerate() {
        let multiplicity = DEGREE + usize::from(i == 0 || i + 1 == points.len());
        knots.extend((0..multiplicity).map(|_| t));
    }
    NurbsSurfaceAxis::new(3, knots, false)
}

pub(in crate::families::freeform) fn offset(
    source: &NurbsSurface,
    distance: f64,
    [u, v]: [[f64; 2]; 2],
) -> Option<NurbsSurface> {
    let tensor = Tensor::new(source);
    fit(
        seeds(source.u_knots().iter().copied(), u),
        seeds(source.v_knots().iter().copied(), v),
        |u| {
            let row = tensor.as_ref().and_then(|tensor| tensor.row(u));
            Some(move |v| {
                row.as_ref()
                    .and_then(|row| row.offset_point(v, distance))
                    .or_else(|| offset_point(source, distance, u, v))
            })
        },
    )
}

/// The homogeneous pole grid of a surface, for repeated evaluation along rows
/// of constant `u`.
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

/// The first pole and the values and first derivatives of the B-splines that
/// are nonzero at `t`. A parameter outside the domain has none.
fn basis(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<(usize, Vec<[f64; 2]>)> {
    let (lo, hi) = (*knots.get(degree)?, *knots.get(count)?);
    if degree == 0 || !(lo..=hi).contains(&t) || lo >= hi {
        return None;
    }
    let mut span = degree
        + knots
            .get(degree + 1..count)?
            .partition_point(|&knot| knot <= t);
    while knots[span] >= knots[span + 1] {
        span = span.checked_sub(1).filter(|&span| span >= degree)?;
    }
    let scale = f64::from(u32::try_from(degree).ok()?);
    // Only the slopes of the last level are derivatives of the full degree.
    let mut splines = vec![[1.0, 0.0]];
    for level in 1..=degree {
        let [mut carried, mut slope] = [0.0; 2];
        for (index, spline) in splines.iter_mut().enumerate() {
            let (left, right) = (knots[span + 1 + index - level], knots[span + 1 + index]);
            let share = spline[0] / (right - left);
            *spline = [(right - t).mul_add(share, carried), slope - scale * share];
            carried = (t - left) * share;
            slope = scale * share;
        }
        splines.push([carried, slope]);
    }
    Some((span - degree, splines))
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

/// Offset a rolling ball of one radius whose sections are normal to its spine.
/// Its offset sections are concentric with its sections. `fitted` is a fit of
/// the same rolling ball and gives the side of the positive normal.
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
    fit(
        seeds(jet.stations().iter().map(|s| s.knot.get()), u),
        v.to_vec(),
        |u| {
            section(u).map(|section| {
                move |v| {
                    section
                        .point(v)
                        .ok()
                        .map(cadmpeg_ir::units::FinitePoint3::get)
                }
            })
        },
    )
}

pub(super) fn bounded(
    u_knots: impl Iterator<Item = f64>,
    [u, v]: [[f64; 2]; 2],
    evaluate: impl Fn(f64, f64) -> Option<Point3>,
) -> Option<NurbsSurface> {
    let evaluate = &evaluate;
    fit(seeds(u_knots, u), v.to_vec(), |u| {
        Some(move |v| evaluate(u, v))
    })
}

/// Append a cell to a strip of rows. A cell shares its first column with the
/// cell before it.
fn append_cell(strip: &mut [Vec<Point3>; DEGREE + 1], poles: &Cell, ordinal: usize) {
    for (row, segment) in strip.iter_mut().zip(poles) {
        row.extend(segment.iter().skip(usize::from(ordinal != 0)));
    }
}

/// Fit a surface that `row` evaluates: `row(u)` is the curve of constant `u`.
fn fit<R: Fn(f64) -> Option<Point3>>(
    mut u_points: Vec<f64>,
    mut v_points: Vec<f64>,
    row: impl Fn(f64) -> Option<R>,
) -> Option<NurbsSurface> {
    // A refinement splits few spans, so most cells keep their poles.
    let mut settled = HashMap::<[u64; 4], Cell>::new();
    for _ in 0..=MAX_REFINEMENTS {
        let cells = u_points
            .len()
            .checked_sub(1)?
            .checked_mul(v_points.len().checked_sub(1)?)?;
        if cells == 0 || cells > MAX_CELLS {
            return None;
        }
        let mut u_splits = BTreeSet::new();
        let mut v_splits = BTreeSet::new();
        let mut rows = Vec::new();
        for (i, u_span) in u_points.windows(2).enumerate() {
            let u = [u_span[0], u_span[1]];
            let mut strip: [Vec<_>; DEGREE + 1] = std::array::from_fn(|_| Vec::new());
            let mut span_rows = None;
            for (j, v_span) in v_points.windows(2).enumerate() {
                let v = [v_span[0], v_span[1]];
                let key = [u[0], u[1], v[0], v[1]].map(f64::to_bits);
                if let Some(poles) = settled.get(&key) {
                    append_cell(&mut strip, poles, j);
                    continue;
                }
                let SpanRows { sites, holdouts } = match &span_rows {
                    Some(rows) => rows,
                    None => span_rows.insert(SpanRows::new(&row, u)?),
                };
                let poles = cell(sites, v)?;
                let holds = |curve: &R, s, t| {
                    Some(
                        curve(parameter(v, t))?.distance(evaluate_cell(&poles, s, t))
                            <= FIT_ERROR_MM,
                    )
                };
                let [lower, .., upper] = sites;
                let mut split_u = false;
                let mut split_v = false;
                for (t, curve) in HOLDOUTS.into_iter().zip(holdouts) {
                    split_u |= !holds(curve, t, 0.0)? || !holds(curve, t, 1.0)?;
                    split_v |= !holds(lower, 0.0, t)? || !holds(upper, 1.0, t)?;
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
                    settled.insert(key, poles);
                }
                append_cell(&mut strip, &poles, j);
            }
            rows.extend(strip.into_iter().skip(usize::from(i != 0)));
        }
        if u_splits.is_empty() && v_splits.is_empty() {
            return NurbsSurface::new(
                spline_axis(&u_points),
                spline_axis(&v_points),
                NurbsPoleGrid::Polynomial { rows },
                false,
            )
            .ok();
        }
        u_points = refined(&u_points, &u_splits)?;
        v_points = refined(&v_points, &v_splits)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_retains_a_long_native_knot_partition() {
        let spans = 64_u32;
        let u_knots: Vec<_> = std::iter::once(0.0)
            .chain((0..=spans).map(f64::from))
            .chain(std::iter::once(f64::from(spans)))
            .collect();
        let rows = (0..=spans)
            .map(|u| {
                vec![
                    Point3::new(f64::from(u), 0.0, 0.0),
                    Point3::new(f64::from(u), 1.0, 0.0),
                ]
            })
            .collect();
        let source = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, u_knots, false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial { rows },
            false,
        )
        .expect("long planar strip");
        let fitted = offset(&source, 2.0, [[0.0, f64::from(spans)], [0.0, 1.0]])
            .expect("native spans fit inside the cell budget");
        for u in [0.0, 0.25, 17.5, 32.0, 63.75, 64.0] {
            for v in [0.0, 0.25, 0.75, 1.0] {
                let point =
                    eval::decode::nurbs_surface_point(EvaluationAdmission::Standard, &fitted, u, v)
                        .expect("offset sample")
                        .get();
                assert!(point.distance(Point3::new(u, v, 2.0)) <= FIT_ERROR_MM);
            }
        }
    }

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
        assert!(fit(points.clone(), points, refuse).is_none());
    }
}
