// SPDX-License-Identifier: Apache-2.0
//! NURBS curve operations the B-rep writer needs: reversal and extraction of a
//! parameter segment.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::nurbs::bezier::HomogeneousBezierSpan;
use cadmpeg_ir::geometry::nurbs::homogeneous::HomogeneousSpline;
use cadmpeg_ir::numeric::minimum::{narrowed, Minimum};

const NEAREST_ITERATIONS: u32 = 80;
const DISTANCE_ITERATIONS: u32 = 44;
/// No squared distance is this small, so a search runs all its steps.
const NEVER_ENOUGH: f64 = -1.0;
const REMOVAL_CHECKS: usize = 8;

type SeedSamples<const N: usize> = ([f64; 2], Vec<(f64, [f64; N])>, bool);

const SEED_BLOCK_SIZE: usize = 16;

struct SeedBlock<const N: usize> {
    start: usize,
    end: usize,
    min: [f64; N],
    max: [f64; N],
}

impl<const N: usize> SeedBlock<N> {
    #[inline]
    fn min_dist_sq(&self, target: [f64; N]) -> f64 {
        let mut sum = 0.0;
        for (axis, &t) in target.iter().enumerate() {
            let lo = self.min[axis];
            let hi = self.max[axis];
            let d = if t < lo {
                lo - t
            } else if t > hi {
                t - hi
            } else {
                0.0
            };
            sum += d * d;
        }
        sum
    }
}

pub(crate) struct OwnedSeeds<const N: usize> {
    curve: Nurbs<N>,
    domain: [f64; 2],
    ts: Vec<f64>,
    coords: Vec<[f64; N]>,
    blocks: Vec<SeedBlock<N>>,
    infallible: bool,
}

impl<const N: usize> OwnedSeeds<N> {
    pub(crate) fn within(&self, target: [f64; N], limit: f64) -> bool {
        let limit_bounds = (self.infallible && limit >= 0.0).then(|| {
            let lo = (limit * (1.0 - 4.0 * f64::EPSILON)).max(0.0);
            let hi = limit * (1.0 + 4.0 * f64::EPSILON);
            (limit, lo * lo, hi * hi)
        });
        let limit_sq_lo = limit_bounds.map(|(_, lo_sq, _)| lo_sq);
        let Some(bracket) = bracket_owned(
            self.domain,
            &self.ts,
            &self.coords,
            &self.blocks,
            target,
            limit_sq_lo,
        ) else {
            return true;
        };
        let ((_, least), _) = bracket;
        if let Some((limit, limit_sq_lo, limit_sq_hi)) = limit_bounds {
            if within_squared(least, limit, limit_sq_lo, limit_sq_hi) {
                return true;
            }
        }
        distance_from_bracket_curve(
            &self.curve,
            target,
            bracket,
            limit_sq_lo.unwrap_or(NEVER_ENOUGH),
        )
        .is_some_and(|gap| gap <= limit)
    }
}

fn build_seed_blocks<const N: usize>(coords: &[[f64; N]]) -> Vec<SeedBlock<N>> {
    if coords.len() < const { 2 * SEED_BLOCK_SIZE } {
        return Vec::new();
    }
    let mut blocks = coords
        .len()
        .checked_sub(1)
        .and_then(|last| last.checked_div(SEED_BLOCK_SIZE))
        .and_then(|index| index.checked_add(1))
        .map_or_else(Vec::new, Vec::with_capacity);
    let mut start = 0_usize;
    while start < coords.len() {
        let end = start
            .checked_add(SEED_BLOCK_SIZE)
            .map_or(coords.len(), |end| coords.len().min(end));
        let mut min = coords[start];
        let mut max = coords[start];
        let Some(rest_start) = start.checked_add(1) else {
            break;
        };
        for point in coords.get(rest_start..end).unwrap_or_default() {
            for axis in 0..N {
                if point[axis] < min[axis] {
                    min[axis] = point[axis];
                }
                if point[axis] > max[axis] {
                    max[axis] = point[axis];
                }
            }
        }
        blocks.push(SeedBlock {
            start,
            end,
            min,
            max,
        });
        start = end;
    }
    blocks
}

fn sample_bracket<F: Fn(usize) -> f64>(
    domain: [f64; 2],
    len: usize,
    best_idx: usize,
    at: F,
) -> [f64; 2] {
    let Some(last) = len.checked_sub(1) else {
        return domain;
    };
    let left = best_idx.checked_sub(1).map_or_else(|| at(0), &at);
    let right = at(best_idx.checked_add(1).map_or(last, |next| next.min(last)));
    [left, right]
}

fn bracket_owned<const N: usize>(
    domain: [f64; 2],
    ts: &[f64],
    coords: &[[f64; N]],
    blocks: &[SeedBlock<N>],
    target: [f64; N],
    limit_sq_lo: Option<f64>,
) -> Option<((f64, f64), [f64; 2])> {
    let [low, _] = domain;
    if coords.is_empty() {
        return Some(((low, f64::INFINITY), domain));
    }
    let mut best_idx = 0_usize;
    let mut best_sq = squared_distance(coords[0], target);
    if limit_sq_lo.is_some_and(|lo| best_sq <= lo) {
        return None;
    }
    if blocks.is_empty() {
        for (idx, point) in coords.iter().enumerate().skip(1) {
            let value = squared_distance(*point, target);
            if limit_sq_lo.is_some_and(|lo| value <= lo) {
                return None;
            }
            if value < best_sq {
                best_sq = value;
                best_idx = idx;
            }
        }
    } else {
        for block in blocks.iter().skip(1) {
            let idx = block.start;
            let value = squared_distance(coords[idx], target);
            if limit_sq_lo.is_some_and(|lo| value <= lo) {
                return None;
            }
            if value < best_sq || (value == best_sq && idx < best_idx) {
                best_sq = value;
                best_idx = idx;
            }
        }
        for block in blocks {
            if block.min_dist_sq(target) > best_sq {
                continue;
            }
            let Some(rest_start) = block.start.checked_add(1) else {
                continue;
            };
            for (offset, point) in coords
                .get(rest_start..block.end)
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let Some(idx) = rest_start.checked_add(offset) else {
                    break;
                };
                let value = squared_distance(*point, target);
                if limit_sq_lo.is_some_and(|lo| value <= lo) {
                    return None;
                }
                if value < best_sq || (value == best_sq && idx < best_idx) {
                    best_sq = value;
                    best_idx = idx;
                }
            }
        }
    }
    let best_t = ts[best_idx];
    Some((
        (best_t, best_sq),
        sample_bracket(domain, ts.len(), best_idx, |i| ts[i]),
    ))
}

pub(crate) struct Seeds<'c, const N: usize> {
    curve: &'c Nurbs<N>,
    domain: [f64; 2],
    points: Vec<(f64, [f64; N])>,
}

fn within_squared(least_sq: f64, limit: f64, limit_sq_lo: f64, limit_sq_hi: f64) -> bool {
    least_sq <= limit_sq_lo || (least_sq <= limit_sq_hi && least_sq.sqrt() <= limit)
}

fn bracket_points<const N: usize>(
    domain: [f64; 2],
    points: &[(f64, [f64; N])],
    target: [f64; N],
) -> ((f64, f64), [f64; 2]) {
    let [low, _] = domain;
    let mut best = (0_usize, low, f64::INFINITY);
    for (at, (t, point)) in points.iter().enumerate() {
        let value = squared_distance(*point, target);
        if at == 0 || value < best.2 {
            best = (at, *t, value);
        }
    }
    (
        (best.1, best.2),
        sample_bracket(domain, points.len(), best.0, |i| points[i].0),
    )
}

fn nearest_from_bracket_curve<const N: usize>(
    curve: &Nurbs<N>,
    target: [f64; N],
    ((parameter, value), bracket): ((f64, f64), [f64; 2]),
    iterations: u32,
    enough: f64,
) -> Option<Minimum> {
    let mut cache = SpanPointCache::new(curve);
    let sample = Minimum { parameter, value };
    narrowed(bracket, sample, iterations, enough, |t| {
        let point = cache.point_at(t).ok_or(())?;
        Ok::<_, ()>(squared_distance(point, target))
    })
    .ok()
}

fn distance_from_bracket_curve<const N: usize>(
    curve: &Nurbs<N>,
    target: [f64; N],
    bracket: ((f64, f64), [f64; 2]),
    enough: f64,
) -> Option<f64> {
    nearest_from_bracket_curve(curve, target, bracket, DISTANCE_ITERATIONS, enough)
        .map(|least| least.value.sqrt())
}

#[inline]
fn de_boor_fixed<const N: usize>(
    degree: usize,
    knots: &[f64],
    first: usize,
    t: f64,
    work: &mut [[f64; N]; 4],
    weights: Option<&mut [f64; 4]>,
) -> Option<()> {
    cadmpeg_ir::eval::de_boor_blend(
        degree,
        knots,
        first,
        t,
        work.as_mut_slice(),
        weights.map(<[f64; 4]>::as_mut_slice),
        0.0,
    )
}

#[inline]
fn de_boor_poly_fixed<const N: usize>(
    degree: usize,
    knots: &[f64],
    points: &[[f64; N]],
    first: usize,
    span: usize,
    t: f64,
) -> Option<[f64; N]> {
    let mut work = [[0.0; N]; 4];
    let pts = points.get(first..=span)?;
    for (dst, src) in work[..=degree].iter_mut().zip(pts) {
        *dst = *src;
    }
    de_boor_fixed(degree, knots, first, t, &mut work, None)?;
    Some(work[degree])
}

struct ActiveSpan<const N: usize> {
    first: usize,
    span: usize,
    lo: f64,
    hi: f64,
    poly: bool,
    homog: [[f64; N]; 4],
    homog_w: [f64; 4],
}

struct SpanPointCache<'c, const N: usize> {
    curve: &'c Nurbs<N>,
    low: f64,
    high: f64,
    last: Option<usize>,
    active: Option<ActiveSpan<N>>,
}

impl<'c, const N: usize> SpanPointCache<'c, N> {
    fn new(curve: &'c Nurbs<N>) -> Self {
        let low = curve.knots.get(curve.degree).copied().unwrap_or(f64::NAN);
        let high = curve
            .knots
            .get(curve.points.len())
            .copied()
            .unwrap_or(f64::NAN);
        let last = curve.points.len().checked_sub(1);
        Self {
            curve,
            low,
            high,
            last,
            active: None,
        }
    }

    fn point_at(&mut self, t: f64) -> Option<[f64; N]> {
        let degree = self.curve.degree;
        let last = self.last?;
        if degree > 3 || self.low.is_nan() || self.high.is_nan() {
            return self.curve.point_at(t);
        }
        let knots = &self.curve.knots;
        let points = &self.curve.points;
        let weights = &self.curve.weights;
        let t = t.clamp(self.low, self.high);
        let need_reload = !matches!(
            &self.active,
            Some(a) if (t >= a.lo && t < a.hi) || (t >= self.high && a.hi >= self.high)
        );
        if need_reload {
            let span = cadmpeg_ir::eval::bspline_span_at(knots, degree, points.len(), t)?;
            let first = span.checked_sub(degree)?;
            let poly = weights
                .get(first..=span)
                .is_some_and(|w| w.iter().all(|v| *v == 1.0));
            let lo = knots[span];
            let hi = span
                .checked_add(1)
                .and_then(|at| knots.get(at))
                .copied()
                .unwrap_or(self.high);
            let mut homog = [[0.0; N]; 4];
            let mut homog_w = [0.0; 4];
            if !poly {
                for (row, index) in (first..=span).enumerate() {
                    let weight = *weights.get(index)?;
                    let src = points.get(index)?;
                    for axis in 0..N {
                        homog[row][axis] = src[axis] * weight;
                    }
                    homog_w[row] = weight;
                }
            }
            self.active = Some(ActiveSpan {
                first,
                span,
                lo,
                hi,
                poly,
                homog,
                homog_w,
            });
        }
        let Some(active) = &self.active else {
            return None;
        };
        let first = active.first;
        if !active.poly {
            let mut work = active.homog;
            let mut ww = active.homog_w;
            de_boor_fixed(degree, knots, first, t, &mut work, Some(&mut ww))?;
            let weight = ww[degree];
            let largest = self.curve.weights[first..=active.span]
                .iter()
                .fold(0.0_f64, |most, weight| most.max(weight.abs()));
            if !cadmpeg_ir::eval::nurbs_weight_holds(weight, largest, degree, 0) {
                return None;
            }
            let mut point = [0.0; N];
            for (axis, value) in point.iter_mut().enumerate() {
                *value = work[degree][axis] / weight;
            }
            return Some(point);
        }
        de_boor_poly_fixed(degree, knots, points, first, active.span, t)
    }
}

#[cfg(test)]
fn within_points<const N: usize>(
    curve: &Nurbs<N>,
    domain: [f64; 2],
    points: &[(f64, [f64; N])],
    infallible: bool,
    target: [f64; N],
    limit: f64,
) -> bool {
    let bracket = bracket_points(domain, points, target);
    let ((_, least), _) = bracket;
    let mut enough = NEVER_ENOUGH;
    if infallible && limit >= 0.0 {
        let limit_lo = (limit * (1.0 - 4.0 * f64::EPSILON)).max(0.0);
        let limit_hi = limit * (1.0 + 4.0 * f64::EPSILON);
        enough = limit_lo * limit_lo;
        if within_squared(least, limit, enough, limit_hi * limit_hi) {
            return true;
        }
    }
    distance_from_bracket_curve(curve, target, bracket, enough).is_some_and(|gap| gap <= limit)
}

impl<const N: usize> Seeds<'_, N> {
    fn bracket(&self, target: [f64; N]) -> ((f64, f64), [f64; 2]) {
        bracket_points(self.domain, &self.points, target)
    }

    #[cfg(test)]
    pub(crate) fn within(&self, target: [f64; N], limit: f64) -> bool {
        within_points(
            self.curve,
            self.domain,
            &self.points,
            self.curve.infallible_points(),
            target,
            limit,
        )
    }

    pub(crate) fn nearest_with_distance(&self, target: [f64; N]) -> Option<(f64, f64)> {
        nearest_from_bracket_curve(
            self.curve,
            target,
            self.bracket(target),
            NEAREST_ITERATIONS,
            0.0,
        )
        .map(|least| (least.parameter, least.value))
    }

    pub(crate) fn nearest(&self, target: [f64; N]) -> Option<f64> {
        self.nearest_with_distance(target)
            .map(|(parameter, _)| parameter)
    }

    #[cfg(test)]
    pub(crate) fn distance(&self, target: [f64; N]) -> Option<f64> {
        distance_from_bracket_curve(self.curve, target, self.bracket(target), NEVER_ENOUGH)
    }
}

fn squared_distance<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f64>()
}

const STACK_VALUES: usize = 64;

/// The point at parameter `t` of the domain `[knots[degree],
/// knots[points.len()]]` of a NURBS curve, by de Boor's algorithm.
pub(crate) fn point_at<const N: usize>(
    degree: usize,
    knots: &[f64],
    points: &[[f64; N]],
    weights: &[f64],
    t: f64,
) -> Option<[f64; N]> {
    let (low, high) = (*knots.get(degree)?, *knots.get(points.len())?);
    let t = t.clamp(low, high);
    let span = cadmpeg_ir::eval::bspline_span_at(knots, degree, points.len(), t)?;
    let first = span.checked_sub(degree)?;
    if degree <= 3
        && weights
            .get(first..=span)
            .is_some_and(|w| w.iter().all(|v| *v == 1.0))
    {
        return de_boor_poly_fixed(degree, knots, points, first, span, t);
    }
    if N > 3 {
        return None;
    }
    let len = degree.checked_add(1)?;
    let mut stack = [[0.0; 4]; STACK_VALUES / 4];
    let mut heap = Vec::new();
    let work = if len <= stack.len() {
        &mut stack[..len]
    } else {
        heap.resize(len, [0.0; 4]);
        heap.as_mut_slice()
    };
    for (row, index) in (first..=span).enumerate() {
        let weight = *weights.get(index)?;
        let values = work.get_mut(row)?;
        for (value, coordinate) in values.iter_mut().zip(points.get(index)?) {
            *value = coordinate * weight;
        }
        values[N] = weight;
    }
    cadmpeg_ir::eval::de_boor_blend(degree, knots, first, t, work, None, 0.0)?;
    let row = work.get(degree)?;
    let weight = *row.get(N)?;
    let largest = weights
        .get(first..=span)?
        .iter()
        .fold(0.0_f64, |most, weight| most.max(weight.abs()));
    if !cadmpeg_ir::eval::nurbs_weight_holds(weight, largest, degree, 0) {
        return None;
    }
    let mut point = [0.0; N];
    for (axis, value) in point.iter_mut().enumerate() {
        *value = row[axis] / weight;
    }
    Some(point)
}

fn row_distance(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn combined(a: f64, x: &[f64; 4], b: f64, y: &[f64; 4]) -> [f64; 4] {
    std::array::from_fn(|lane| a * x[lane] + b * y[lane])
}

fn remove_knot(
    degree: usize,
    knots: &mut Vec<f64>,
    rows: &mut Vec<[f64; 4]>,
    last: usize,
    multiplicity: usize,
    tolerance: f64,
) -> Option<usize> {
    let value = *knots.get(last)?;
    let order = degree.checked_add(1)?;
    let mut first = last.checked_sub(degree)?;
    let mut end = last.checked_sub(multiplicity)?;
    if first == 0 || end.checked_add(1)? >= rows.len() {
        return Some(0);
    }
    let mut removed = 0_usize;
    while removed < multiplicity {
        let offset = first.checked_sub(1)?;
        let mut temp = rows.get(offset..=end.checked_add(1)?)?.to_vec();
        let (mut i, mut j) = (first, end);
        let (mut ii, mut jj) = (1_usize, end.checked_sub(offset)?);
        while j > i.checked_add(removed)? {
            let hi_i = i.checked_add(order)?.checked_add(removed)?;
            let lo_j = j.checked_sub(removed)?;
            let hi_j = j.checked_add(order)?;
            let alpha_i = (value - *knots.get(i)?) / (*knots.get(hi_i)? - *knots.get(i)?);
            let alpha_j = (value - *knots.get(lo_j)?) / (*knots.get(hi_j)? - *knots.get(lo_j)?);
            temp[ii] = combined(
                1.0 / alpha_i,
                &rows[i],
                -(1.0 - alpha_i) / alpha_i,
                temp.get(ii.checked_sub(1)?)?,
            );
            temp[jj] = combined(
                1.0 / (1.0 - alpha_j),
                &rows[j],
                -alpha_j / (1.0 - alpha_j),
                temp.get(jj.checked_add(1)?)?,
            );
            i = i.checked_add(1)?;
            ii = ii.checked_add(1)?;
            j = j.checked_sub(1)?;
            jj = jj.checked_sub(1)?;
        }
        let removable = if j < i.checked_add(removed)? {
            row_distance(temp.get(ii.checked_sub(1)?)?, temp.get(jj.checked_add(1)?)?) <= tolerance
        } else {
            let hi_i = i.checked_add(order)?.checked_add(removed)?;
            let alpha_i = (value - *knots.get(i)?) / (*knots.get(hi_i)? - *knots.get(i)?);
            let blend = combined(
                alpha_i,
                temp.get(ii.checked_add(removed)?.checked_add(1)?)?,
                1.0 - alpha_i,
                temp.get(ii.checked_sub(1)?)?,
            );
            row_distance(&rows[i], &blend) <= tolerance
        };
        if !removable {
            break;
        }
        let (mut i, mut j) = (first, end);
        while j > i.checked_add(removed)? {
            rows[i] = *temp.get(i.checked_sub(offset)?)?;
            rows[j] = *temp.get(j.checked_sub(offset)?)?;
            i = i.checked_add(1)?;
            j = j.checked_sub(1)?;
        }
        removed = removed.checked_add(1)?;
        first = first.checked_sub(1)?;
        end = end.checked_add(1)?;
        if first == 0 || end.checked_add(1)? >= rows.len() {
            break;
        }
    }
    if removed == 0 {
        return Some(0);
    }
    let drain_start = last.checked_add(1)?.checked_sub(removed)?;
    knots.drain(drain_start..=last);
    let fout = last
        .checked_mul(2)?
        .checked_sub(multiplicity)?
        .checked_sub(degree)?
        / 2;
    let (mut i, mut j) = (fout, fout);
    for step in 1..removed {
        if step % 2 == 1 {
            i = i.checked_add(1)?;
        } else {
            j = j.checked_sub(1)?;
        }
    }
    rows.drain(j..=i);
    Some(removed)
}

pub(crate) fn reverse_spline<const N: usize>(
    points: &[[f64; N]],
    weights: &[f64],
    knots: &[f64],
) -> (Vec<[f64; N]>, Vec<f64>, Vec<f64>) {
    let ends = [knots.first(), knots.last()].map(|knot| knot.copied().unwrap_or(0.0));
    (
        points.iter().rev().copied().collect(),
        weights.iter().rev().copied().collect(),
        cadmpeg_ir::scalar::reflected_knots(knots, ends),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Nurbs<const N: usize> {
    pub(crate) degree: usize,
    pub(crate) knots: Vec<f64>,
    pub(crate) points: Vec<[f64; N]>,
    pub(crate) weights: Vec<f64>,
}

impl<const N: usize> Nurbs<N> {
    pub(crate) fn from_record(record: &super::NurbsCurveRecord<N>) -> Option<Self> {
        Some(Self {
            degree: record.order.checked_sub(1)?,
            knots: record.knots.clone(),
            points: record.points.clone(),
            weights: record.weights.clone(),
        })
    }

    pub(crate) fn domain(&self) -> Option<[f64; 2]> {
        Some([
            *self.knots.get(self.degree)?,
            *self.knots.get(self.points.len())?,
        ])
    }

    pub(crate) fn reversed(&self) -> Option<Self> {
        if self.knots.is_empty() {
            return None;
        }
        let (points, weights, knots) = reverse_spline(&self.points, &self.weights, &self.knots);
        Some(Self {
            degree: self.degree,
            knots,
            points,
            weights,
        })
    }

    fn homogeneous(&self) -> Vec<[f64; 4]> {
        const { assert!(N <= 3) };
        self.points
            .iter()
            .zip(&self.weights)
            .map(|(point, weight)| {
                let mut row = [0.0, 0.0, 0.0, *weight];
                for (lane, value) in row.iter_mut().zip(point) {
                    *lane = value * weight;
                }
                row
            })
            .collect()
    }

    fn from_homogeneous(degree: usize, knots: Vec<f64>, rows: &[[f64; 4]]) -> Option<Self> {
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for row in rows {
            let weight = row[3];
            if weight == 0.0 || !weight.is_finite() {
                return None;
            }
            points.push(std::array::from_fn(|axis| row[axis] / weight));
            weights.push(weight);
        }
        Some(Self {
            degree,
            knots,
            points,
            weights,
        })
    }

    pub(crate) fn without_knots(&self, tolerance: f64) -> Self {
        self.reduced(tolerance).unwrap_or_else(|| self.clone())
    }

    fn reduced(&self, tolerance: f64) -> Option<Self> {
        let [low, high] = self.domain()?;
        let mut knots = self.knots.clone();
        let mut rows = self.homogeneous();
        let lightest = self.weights.iter().copied().fold(f64::INFINITY, f64::min);
        let largest = self
            .points
            .iter()
            .map(|point| point.iter().map(|value| value * value).sum::<f64>().sqrt())
            .fold(0.0, f64::max);
        let row_tolerance = tolerance * lightest / (1.0 + largest);
        let mut interior: Vec<f64> = knots
            .iter()
            .copied()
            .filter(|knot| low < *knot && *knot < high)
            .collect();
        interior.dedup();
        let mut removed = 0_usize;
        for value in interior {
            let first = knots.partition_point(|k| *k < value);
            let end = knots.partition_point(|k| *k <= value);
            let last = end.checked_sub(1)?;
            let multiplicity = end.checked_sub(first)?;
            removed = removed.checked_add(remove_knot(
                self.degree,
                &mut knots,
                &mut rows,
                last,
                multiplicity,
                row_tolerance,
            )?)?;
        }
        if removed == 0 {
            return None;
        }
        let reduced = Self::from_homogeneous(self.degree, knots, &rows)?;
        if Some(reduced.knots.len())
            != reduced
                .points
                .len()
                .checked_add(self.degree)?
                .checked_add(1)
        {
            return None;
        }
        let spans = self.points.len().checked_sub(self.degree)?.max(1);
        let count = spans.checked_mul(REMOVAL_CHECKS)?;
        let count_value = cadmpeg_core::convert::f64_from_index(count)?;
        for index in 0..=count {
            let t = cadmpeg_ir::scalar::interpolate(
                low,
                high,
                cadmpeg_core::convert::f64_from_index(index)? / count_value,
            )?
            .get();
            let (a, b) = (self.point_at(t)?, reduced.point_at(t)?);
            let gap = a
                .iter()
                .zip(b)
                .map(|(x, y)| (x - y).powi(2))
                .sum::<f64>()
                .sqrt();
            if !matches!(
                gap.partial_cmp(&tolerance),
                Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
            ) {
                return None;
            }
        }
        Some(reduced)
    }

    fn restricted(&self, range: [f64; 2]) -> Option<HomogeneousSpline> {
        let [low, high] = self.domain()?;
        if !(low <= range[0] && range[1] <= high) {
            return None;
        }
        let degree = u32::try_from(self.degree).ok()?;
        HomogeneousSpline::new(degree, self.knots.clone(), self.homogeneous(), true)
            .ok()?
            .restricted(range, 0.0)
            .ok()
    }

    pub(crate) fn segment(&self, start: f64, end: f64) -> Option<Self> {
        let part = self.restricted([start, end])?;
        Self::from_homogeneous(self.degree, part.knots().to_vec(), part.poles())
    }

    pub(crate) fn bezier_spans(&self, start: f64, end: f64) -> Option<Vec<HomogeneousBezierSpan>> {
        self.restricted([start, end])?.bezier_spans()
    }

    /// The point at parameter `t` of the domain, by de Boor's algorithm.
    pub(crate) fn point_at(&self, t: f64) -> Option<[f64; N]> {
        point_at(self.degree, &self.knots, &self.points, &self.weights, t)
    }

    pub(crate) fn nearest(&self, target: [f64; N]) -> Option<f64> {
        self.seeds()?.nearest(target)
    }

    pub(crate) fn nearest_with_distance(&self, target: [f64; N]) -> Option<(f64, f64)> {
        self.seeds()?.nearest_with_distance(target)
    }

    pub(crate) fn seeds(&self) -> Option<Seeds<'_, N>> {
        let (domain, points, _) = self.seed_samples()?;
        Some(Seeds {
            curve: self,
            domain,
            points,
        })
    }

    pub(crate) fn into_owned_seeds(self) -> Option<OwnedSeeds<N>> {
        let (domain, points, infallible) = self.seed_samples()?;
        let mut ts = Vec::with_capacity(points.len());
        let mut coords = Vec::with_capacity(points.len());
        for (t, coord) in points {
            ts.push(t);
            coords.push(coord);
        }
        let blocks = build_seed_blocks(&coords);
        Some(OwnedSeeds {
            curve: self,
            domain,
            ts,
            coords,
            blocks,
            infallible,
        })
    }

    fn seed_samples(&self) -> Option<SeedSamples<N>> {
        let [low, high] = self.domain()?;
        let samples = 4_usize
            .checked_mul(self.points.len().checked_add(1)?)?
            .checked_mul(self.degree.checked_add(1)?)?;
        let samples_f = cadmpeg_core::convert::f64_from_index(samples)?;
        let mut points = Vec::with_capacity(samples.checked_add(1)?);
        for sample in 0..=samples {
            let fraction = cadmpeg_core::convert::f64_from_index(sample)? / samples_f;
            let t = cadmpeg_ir::scalar::interpolate(low, high, fraction)?.get();
            points.push((t, self.point_at(t)?));
        }
        Some(([low, high], points, self.infallible_points()))
    }

    /// A conservative proof that de Boor evaluation cannot lack a weight or
    /// index, or produce a zero denominator weight anywhere in the domain.
    /// Sorted finite knots keep every blend between zero and one. Normal,
    /// positive weights stay positive under those blends; the upper bound
    /// also leaves room for rounding without overflowing the weight lane.
    fn infallible_points(&self) -> bool {
        let Some(required_knots) = self
            .degree
            .checked_add(1)
            .and_then(|order| self.points.len().checked_add(order))
        else {
            return false;
        };
        if self.points.len() <= self.degree
            || self.knots.len() < required_knots
            || self.weights.len() < self.points.len()
            || !self.knots.iter().all(|knot| knot.is_finite())
            || !self.knots.windows(2).all(|pair| pair[0] <= pair[1])
        {
            return false;
        }
        self.weights
            .iter()
            .take(self.points.len())
            .all(|weight| *weight >= f64::MIN_POSITIVE && *weight <= f64::MAX / 4.0)
    }

    pub(crate) fn map(&self, map: impl Fn([f64; N]) -> [f64; N]) -> Self {
        Self {
            degree: self.degree,
            knots: self.knots.clone(),
            points: self.points.iter().map(|point| map(*point)).collect(),
            weights: self.weights.clone(),
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod polynomial_tests {
    use super::{point_at, Nurbs, STACK_VALUES};

    #[test]
    fn usd_polynomial_point_at_and_seeds_within_exact_parity() {
        let homogeneous_ref =
            |degree: usize, knots: &[f64], points: &[[f64; 3]], weights: &[f64], t: f64| {
                let low = knots[degree];
                let high = knots[points.len()];
                let t = t.clamp(low, high);
                let last = points.len() - 1;
                let span = if t >= high {
                    last
                } else {
                    (knots.partition_point(|k| *k <= t) - 1).clamp(degree, last)
                };
                let first = span - degree;
                let width = 4;
                let mut work = vec![0.0; (degree + 1) * width];
                assert!(work.len() <= STACK_VALUES);
                for (row, idx) in (first..=span).enumerate() {
                    let w = weights[idx];
                    for axis in 0..3 {
                        work[row * width + axis] = points[idx][axis] * w;
                    }
                    work[row * width + 3] = w;
                }
                for level in 1..=degree {
                    for j in (level..=degree).rev() {
                        let index = first + j;
                        let den = knots[index + degree + 1 - level] - knots[index];
                        let alpha = if den == 0.0 {
                            0.0
                        } else {
                            (t - knots[index]) / den
                        };
                        for axis in 0..width {
                            let prev = work[(j - 1) * width + axis];
                            let val = &mut work[j * width + axis];
                            *val = alpha * *val + (1.0 - alpha) * prev;
                        }
                    }
                }
                let w = work[degree * width + 3];
                [
                    work[degree * width] / w,
                    work[degree * width + 1] / w,
                    work[degree * width + 2] / w,
                ]
            };

        for (degree, knots, points) in [
            (
                1_usize,
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
                vec![[0.0, 0.0, 0.0], [1.0, 2.0, -0.5], [3.0, 1.0, 2.0]],
            ),
            (
                2_usize,
                vec![0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0],
                vec![
                    [0.0, 0.0, 0.0],
                    [0.5, 1.2, 0.3],
                    [1.5, -0.4, 1.1],
                    [2.5, 0.8, -0.2],
                ],
            ),
            (
                3_usize,
                vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
                vec![
                    [0.0, 0.0, 0.0],
                    [0.3, 1.0, 0.2],
                    [0.9, -0.6, 0.8],
                    [1.7, 1.4, -0.5],
                    [2.2, 0.1, 1.0],
                ],
            ),
        ] {
            let weights = vec![1.0; points.len()];
            for step in 0..=40 {
                let t = f64::from(step) / 40.0;
                let fast = point_at(degree, &knots, &points, &weights, t).unwrap();
                let slow = homogeneous_ref(degree, &knots, &points, &weights, t);
                for axis in 0..3 {
                    assert!((fast[axis] - slow[axis]).abs() <= 1e-15);
                }
            }

            let nurbs = Nurbs {
                degree,
                knots,
                points,
                weights,
            };
            let seeds = nurbs.seeds().unwrap();
            let owned = nurbs.clone().into_owned_seeds().unwrap();
            let on = nurbs.point_at(0.37).unwrap();
            let near_target = [on[0] + 1.0e-4, on[1], on[2]];
            let exact_dist = seeds.distance(near_target).unwrap();
            assert!(seeds.within(near_target, exact_dist * (1.0 + 1e-12)));
            assert!(owned.within(near_target, exact_dist * (1.0 + 1e-12)));
            assert!(!seeds.within(near_target, exact_dist * 0.5));
            assert!(!owned.within(near_target, exact_dist * 0.5));

            let mut cache = super::SpanPointCache::new(&nurbs);
            for step in 0..=80 {
                let t = f64::from(step) / 80.0;
                let cached = cache.point_at(t).unwrap();
                let direct = nurbs.point_at(t).unwrap();
                for axis in 0..3 {
                    assert_eq!(cached[axis].to_bits(), direct[axis].to_bits());
                }
            }

            let mut rational = nurbs.clone();
            for (i, w) in rational.weights.iter_mut().enumerate() {
                *w = 0.5 + 0.3 * f64::from(u32::try_from(i).unwrap_or(0));
            }
            let mut rcache = super::SpanPointCache::new(&rational);
            for step in 0..=80 {
                let t = f64::from(step) / 80.0;
                let cached = rcache.point_at(t).unwrap();
                let direct = rational.point_at(t).unwrap();
                for axis in 0..3 {
                    assert_eq!(cached[axis].to_bits(), direct[axis].to_bits());
                }
            }
            let rseeds = rational.seeds().unwrap();
            let rowned = rational.clone().into_owned_seeds().unwrap();
            assert!(!rowned.blocks.is_empty());
            for step in 0..=20 {
                let on = rational.point_at(f64::from(step) / 20.0).unwrap();
                for target in [on, [on[0] + 0.05, on[1] - 0.03, on[2] + 0.02]] {
                    for limit in [0.0, 1e-9, 1e-3, 0.02, 0.1, 1.0] {
                        assert_eq!(rowned.within(target, limit), rseeds.within(target, limit));
                    }
                }
            }
        }
    }
}
