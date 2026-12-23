// SPDX-License-Identifier: Apache-2.0
//! NURBS curve operations the B-rep writer needs: reversal, extraction of a
//! parameter segment, and the exact rational form of a harmonic arc.
use cadmpeg_ir::math::portable::Portable;

/// Ternary-search steps that refine a nearest-point parameter.
const NEAREST_ITERATIONS: usize = 80;
/// Golden-section steps that refine a distance bound: they shrink the
/// bracket about the nearest seed below 1e-9 of its width.
const DISTANCE_ITERATIONS: usize = 44;
/// `(√5 - 1) / 2`, the share of a golden-section bracket each probe keeps.
const INVERSE_GOLDEN_RATIO: f64 = 0.618_033_988_749_894_8;
/// Samples of each knot span that compare a curve with its knots removed
/// against the original.
const REMOVAL_CHECKS: usize = 8;

/// Points of a curve at evenly spaced parameters, from the start of its
/// domain.
type SeedSamples<const N: usize> = ([f64; 2], f64, Vec<(f64, [f64; N])>, bool);

/// Seeds per AABB pruning block in [`OwnedSeeds`].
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
    step: f64,
    ts: Vec<f64>,
    coords: Vec<[f64; N]>,
    blocks: Vec<SeedBlock<N>>,
    infallible: bool,
}

impl<const N: usize> OwnedSeeds<N> {
    /// Whether an evaluated curve point proves the distance is within `limit`.
    pub(crate) fn within(&self, target: [f64; N], limit: f64) -> bool {
        let limit_bounds = (self.infallible && limit >= 0.0).then(|| {
            let lo = (limit * (1.0 - 4.0 * f64::EPSILON)).max(0.0);
            let hi = limit * (1.0 + 4.0 * f64::EPSILON);
            (limit, lo * lo, hi * hi)
        });
        let limit_sq_lo = limit_bounds.map(|(_, lo_sq, _)| lo_sq);
        let Some(bracket) = bracket_owned(
            self.domain,
            self.step,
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
            self.infallible.then_some(limit),
        )
        .is_some_and(|gap| gap <= limit)
    }
}

fn build_seed_blocks<const N: usize>(coords: &[[f64; N]]) -> Vec<SeedBlock<N>> {
    if coords.len() < 2 * SEED_BLOCK_SIZE {
        return Vec::new();
    }
    let mut blocks = Vec::with_capacity(coords.len().div_ceil(SEED_BLOCK_SIZE));
    let mut start = 0;
    while start < coords.len() {
        let end = coords.len().min(start + SEED_BLOCK_SIZE);
        let mut min = coords[start];
        let mut max = coords[start];
        for point in &coords[start + 1..end] {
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

/// Returns `None` when a seed proves `dist_sq <= limit_sq_lo` (early exit).
/// Otherwise returns the exact same `((best_t, best_sq), bracket)` as
/// [`bracket_points`].
fn bracket_owned<const N: usize>(
    domain: [f64; 2],
    step: f64,
    ts: &[f64],
    coords: &[[f64; N]],
    blocks: &[SeedBlock<N>],
    target: [f64; N],
    limit_sq_lo: Option<f64>,
) -> Option<((f64, f64), [f64; 2])> {
    let [low, high] = domain;
    if coords.is_empty() {
        return Some((
            (low, f64::INFINITY),
            [(low - step).max(low), (low + step).min(high)],
        ));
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
        // Seed `best_sq` from block heads so the AABB pass prunes most blocks
        // even when the nearest seed lies late in the curve.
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
            for (offset, point) in coords[block.start + 1..block.end].iter().enumerate() {
                let idx = block.start + 1 + offset;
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
        [(best_t - step).max(low), (best_t + step).min(high)],
    ))
}

pub(crate) struct Seeds<'c, const N: usize> {
    curve: &'c Nurbs<N>,
    domain: [f64; 2],
    step: f64,
    points: Vec<(f64, [f64; N])>,
}

fn within_squared(least_sq: f64, limit: f64, limit_sq_lo: f64, limit_sq_hi: f64) -> bool {
    least_sq <= limit_sq_lo || (least_sq <= limit_sq_hi && least_sq.sqrt() <= limit)
}

fn bracket_points<const N: usize>(
    domain: [f64; 2],
    step: f64,
    points: &[(f64, [f64; N])],
    target: [f64; N],
) -> ((f64, f64), [f64; 2]) {
    let [low, high] = domain;
    let mut best = (low, f64::INFINITY);
    for (at, (t, point)) in points.iter().enumerate() {
        let value = squared_distance(*point, target);
        if at == 0 || value < best.1 {
            best = (*t, value);
        }
    }
    (best, [(best.0 - step).max(low), (best.0 + step).min(high)])
}

fn distance_from_bracket_curve<const N: usize>(
    curve: &Nurbs<N>,
    target: [f64; N],
    ((_, mut least), [mut left, mut right]): ((f64, f64), [f64; 2]),
    limit: Option<f64>,
) -> Option<f64> {
    let mut cache = SpanPointCache::new(curve);
    let mut first = right - INVERSE_GOLDEN_RATIO * (right - left);
    let mut second = left + INVERSE_GOLDEN_RATIO * (right - left);
    let (mut at_first, mut at_second) = (
        squared_distance(cache.point_at(first)?, target),
        squared_distance(cache.point_at(second)?, target),
    );
    let limit_bounds = limit.filter(|l| *l >= 0.0).map(|l| {
        let lo = (l * (1.0 - 4.0 * f64::EPSILON)).max(0.0);
        let hi = l * (1.0 + 4.0 * f64::EPSILON);
        (l, lo * lo, hi * hi)
    });
    for _ in 0..DISTANCE_ITERATIONS {
        least = least.min(at_first).min(at_second);
        if let Some((limit, limit_sq_lo, limit_sq_hi)) = limit_bounds {
            if within_squared(least, limit, limit_sq_lo, limit_sq_hi) {
                return Some(least.sqrt());
            }
        } else if limit.is_some_and(|limit| least.sqrt() <= limit) {
            return Some(least.sqrt());
        }
        if at_first <= at_second {
            (right, second, at_second) = (second, first, at_first);
            first = right - INVERSE_GOLDEN_RATIO * (right - left);
            at_first = squared_distance(cache.point_at(first)?, target);
        } else {
            (left, first, at_first) = (first, second, at_second);
            second = left + INVERSE_GOLDEN_RATIO * (right - left);
            at_second = squared_distance(cache.point_at(second)?, target);
        }
    }
    Some(least.min(at_first).min(at_second).sqrt())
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

/// Bit-identical NURBS point evaluator that caches the active knot span,
/// polynomial-weight flag, and weighted control points across clustered
/// golden-section probes.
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
            Some(a) if (t >= a.lo && t < a.hi) || (t >= self.high && a.span == last)
        );
        if need_reload {
            let span = if t >= self.high {
                last
            } else {
                knots
                    .partition_point(|knot| *knot <= t)
                    .checked_sub(1)?
                    .clamp(degree, last)
            };
            let first = span.checked_sub(degree)?;
            let poly = weights
                .get(first..=span)
                .is_some_and(|w| w.iter().all(|v| *v == 1.0));
            let lo = knots[span];
            let hi = knots.get(span + 1).copied().unwrap_or(self.high);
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
            for level in 1..=degree {
                for j in (level..=degree).rev() {
                    let index = first + j;
                    let denominator = knots[index + degree + 1 - level] - knots[index];
                    let alpha = if denominator == 0.0 {
                        0.0
                    } else {
                        (t - knots[index]) / denominator
                    };
                    let one_minus = 1.0 - alpha;
                    let prev = work[j - 1];
                    for (dst, prev_val) in work[j].iter_mut().zip(prev) {
                        *dst = alpha * *dst + one_minus * prev_val;
                    }
                    ww[j] = alpha * ww[j] + one_minus * ww[j - 1];
                }
            }
            let weight = ww[degree];
            if weight == 0.0 {
                return None;
            }
            let mut point = [0.0; N];
            for (axis, value) in point.iter_mut().enumerate() {
                *value = work[degree][axis] / weight;
            }
            return Some(point);
        }
        let mut work = [[0.0; N]; 4];
        let pts = points.get(first..=active.span)?;
        for (dst, src) in work[..=degree].iter_mut().zip(pts) {
            *dst = *src;
        }
        for level in 1..=degree {
            for j in (level..=degree).rev() {
                let index = first + j;
                let denominator = knots[index + degree + 1 - level] - knots[index];
                let alpha = if denominator == 0.0 {
                    0.0
                } else {
                    (t - knots[index]) / denominator
                };
                let one_minus = 1.0 - alpha;
                let prev = work[j - 1];
                for (dst, prev_val) in work[j].iter_mut().zip(prev) {
                    *dst = alpha * *dst + one_minus * prev_val;
                }
            }
        }
        Some(work[degree])
    }
}

#[cfg(test)]
fn within_points<const N: usize>(
    curve: &Nurbs<N>,
    domain: [f64; 2],
    step: f64,
    points: &[(f64, [f64; N])],
    infallible: bool,
    target: [f64; N],
    limit: f64,
) -> bool {
    let bracket = bracket_points(domain, step, points, target);
    let ((_, least), _) = bracket;
    if infallible && limit >= 0.0 {
        let limit_lo = (limit * (1.0 - 4.0 * f64::EPSILON)).max(0.0);
        let limit_hi = limit * (1.0 + 4.0 * f64::EPSILON);
        if within_squared(least, limit, limit_lo * limit_lo, limit_hi * limit_hi) {
            return true;
        }
    }
    distance_from_bracket_curve(curve, target, bracket, infallible.then_some(limit))
        .is_some_and(|gap| gap <= limit)
}

impl<const N: usize> Seeds<'_, N> {
    /// The parameter and squared distance of the seed nearest `target`, and
    /// the bracket of the domain one seed step either side of it.
    fn bracket(&self, target: [f64; N]) -> ((f64, f64), [f64; 2]) {
        bracket_points(self.domain, self.step, &self.points, target)
    }

    /// Whether an evaluated curve point proves the distance is within `limit`.
    #[cfg(test)]
    pub(crate) fn within(&self, target: [f64; N], limit: f64) -> bool {
        within_points(
            self.curve,
            self.domain,
            self.step,
            &self.points,
            self.curve.infallible_points(),
            target,
            limit,
        )
    }

    /// The parameter of the curve's domain whose point is nearest `target`.
    pub(crate) fn nearest(&self, target: [f64; N]) -> Option<f64> {
        let distance = |t: f64| {
            self.curve
                .point_at(t)
                .map(|point| squared_distance(point, target))
        };
        let (_, [mut left, mut right]) = self.bracket(target);
        for _ in 0..NEAREST_ITERATIONS {
            let first = left + (right - left) / 3.0;
            let second = right - (right - left) / 3.0;
            if distance(first)? <= distance(second)? {
                right = second;
            } else {
                left = first;
            }
        }
        Some(f64::midpoint(left, right))
    }

    /// An upper bound on the distance from `target` to the curve: the least
    /// distance from `target` to a curve point evaluated by a golden-section
    /// search about the nearest seed. Each evaluated point lies on the
    /// curve, so the bound holds wherever the search ends. Where the
    /// distance has one minimum in the bracket, the bound exceeds it by at
    /// most the curve's movement over 1e-9 of the bracket.
    #[cfg(test)]
    pub(crate) fn distance(&self, target: [f64; N]) -> Option<f64> {
        distance_from_bracket_curve(self.curve, target, self.bracket(target), None)
    }
}

/// The squared distance between two points.
fn squared_distance<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f64>()
}

/// Homogeneous values that [`point_at`] holds on the stack.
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
    let last = points.len().checked_sub(1)?;
    let span = if t >= high {
        last
    } else {
        knots
            .partition_point(|knot| *knot <= t)
            .checked_sub(1)?
            .clamp(degree, last)
    };
    let first = span.checked_sub(degree)?;
    if degree <= 3
        && weights
            .get(first..=span)
            .is_some_and(|w| w.iter().all(|v| *v == 1.0))
    {
        let mut work = [[0.0; N]; 4];
        let pts = points.get(first..=span)?;
        for (dst, src) in work[..=degree].iter_mut().zip(pts) {
            *dst = *src;
        }
        for level in 1..=degree {
            for j in (level..=degree).rev() {
                let index = first + j;
                let denominator = knots[index + degree + 1 - level] - knots[index];
                let alpha = if denominator == 0.0 {
                    0.0
                } else {
                    (t - knots[index]) / denominator
                };
                let one_minus = 1.0 - alpha;
                let prev = work[j - 1];
                for (dst, prev_val) in work[j].iter_mut().zip(prev) {
                    *dst = alpha * *dst + one_minus * prev_val;
                }
            }
        }
        return Some(work[degree]);
    }
    let width = N + 1;
    let len = (degree + 1) * width;
    let mut stack = [0.0; STACK_VALUES];
    let mut heap = Vec::new();
    let work = if len <= STACK_VALUES {
        &mut stack[..len]
    } else {
        heap.resize(len, 0.0);
        heap.as_mut_slice()
    };
    for (row, index) in (first..=span).enumerate() {
        let weight = *weights.get(index)?;
        let values = &mut work[row * width..(row + 1) * width];
        for (value, coordinate) in values.iter_mut().zip(points.get(index)?) {
            *value = coordinate * weight;
        }
        values[N] = weight;
    }
    for level in 1..=degree {
        for j in (level..=degree).rev() {
            let index = first + j;
            let denominator = knots[index + degree + 1 - level] - knots[index];
            let alpha = if denominator == 0.0 {
                0.0
            } else {
                (t - knots[index]) / denominator
            };
            for axis in 0..width {
                let before = work[(j - 1) * width + axis];
                let value = &mut work[j * width + axis];
                *value = alpha * *value + (1.0 - alpha) * before;
            }
        }
    }
    let row = work.get(degree * width..)?;
    let weight = *row.get(N)?;
    if weight == 0.0 {
        return None;
    }
    let mut point = [0.0; N];
    for (axis, value) in point.iter_mut().enumerate() {
        *value = row[axis] / weight;
    }
    Some(point)
}

/// The distance between two homogeneous rows.
fn row_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// `a · x + b · y` of two homogeneous rows.
fn combined(a: f64, x: &[f64], b: f64, y: &[f64]) -> Vec<f64> {
    x.iter().zip(y).map(|(x, y)| a * x + b * y).collect()
}

/// Removes the knot at index `last` (its last occurrence, of multiplicity
/// `multiplicity`) up to `multiplicity` times from `knots` and `rows`, while
/// each removal changes the homogeneous control polygon by at most
/// `tolerance` (The NURBS Book, A5.8). Returns the number of removals.
fn remove_knot(
    degree: usize,
    knots: &mut Vec<f64>,
    rows: &mut Vec<Vec<f64>>,
    last: usize,
    multiplicity: usize,
    tolerance: f64,
) -> Option<usize> {
    let value = *knots.get(last)?;
    let order = degree + 1;
    let mut first = last.checked_sub(degree)?;
    let mut end = last.checked_sub(multiplicity)?;
    if first == 0 || end + 1 >= rows.len() {
        return Some(0);
    }
    let mut removed = 0;
    while removed < multiplicity {
        let offset = first - 1;
        let width = end + 2 - offset;
        let mut temp: Vec<Vec<f64>> = (0..width).map(|_| Vec::new()).collect();
        temp[0].clone_from(&rows[offset]);
        temp[width - 1].clone_from(&rows[end + 1]);
        let (mut i, mut j) = (first, end);
        let (mut ii, mut jj) = (1, end - offset);
        while j > i + removed {
            let alpha_i = (value - knots[i]) / (knots[i + order + removed] - knots[i]);
            let alpha_j = (value - knots[j - removed]) / (knots[j + order] - knots[j - removed]);
            temp[ii] = combined(
                1.0 / alpha_i,
                &rows[i],
                -(1.0 - alpha_i) / alpha_i,
                &temp[ii - 1],
            );
            temp[jj] = combined(
                1.0 / (1.0 - alpha_j),
                &rows[j],
                -alpha_j / (1.0 - alpha_j),
                &temp[jj + 1],
            );
            i += 1;
            ii += 1;
            j -= 1;
            jj -= 1;
        }
        let removable = if j < i + removed {
            row_distance(&temp[ii - 1], &temp[jj + 1]) <= tolerance
        } else {
            let alpha_i = (value - knots[i]) / (knots[i + order + removed] - knots[i]);
            let blend = combined(
                alpha_i,
                temp.get(ii + removed + 1)?,
                1.0 - alpha_i,
                &temp[ii - 1],
            );
            row_distance(&rows[i], &blend) <= tolerance
        };
        if !removable {
            break;
        }
        let (mut i, mut j) = (first, end);
        while j > i + removed {
            rows[i].clone_from(&temp[i - offset]);
            rows[j].clone_from(&temp[j - offset]);
            i += 1;
            j -= 1;
        }
        removed += 1;
        first = first.checked_sub(1)?;
        end += 1;
        if first == 0 || end + 1 >= rows.len() {
            break;
        }
    }
    if removed == 0 {
        return Some(0);
    }
    knots.drain(last + 1 - removed..=last);
    let fout = (2 * last - multiplicity - degree) / 2;
    let (mut i, mut j) = (fout, fout);
    for step in 1..removed {
        if step % 2 == 1 {
            i += 1;
        } else {
            j -= 1;
        }
    }
    rows.drain(j..=i);
    Some(removed)
}

/// A NURBS curve of `N` coordinates with one weight per control point.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Nurbs<const N: usize> {
    pub(crate) degree: usize,
    pub(crate) knots: Vec<f64>,
    pub(crate) points: Vec<[f64; N]>,
    pub(crate) weights: Vec<f64>,
}

impl<const N: usize> Nurbs<N> {
    /// `record` as a curve of the NURBS helpers.
    pub(crate) fn from_record(record: &super::NurbsCurveRecord<N>) -> Option<Self> {
        Some(Self {
            degree: record.order.checked_sub(1)?,
            knots: record.knots.clone(),
            points: record.points.clone(),
            weights: record.weights.clone(),
        })
    }

    /// The parameter domain `[knots[p], knots[n]]`.
    pub(crate) fn domain(&self) -> Option<[f64; 2]> {
        Some([
            *self.knots.get(self.degree)?,
            *self.knots.get(self.points.len())?,
        ])
    }

    /// The same curve traversed the other way, on the reflected knot vector
    /// `a + b − k`.
    pub(crate) fn reversed(&self) -> Option<Self> {
        let [first, last] = [*self.knots.first()?, *self.knots.last()?];
        Some(Self {
            degree: self.degree,
            knots: self
                .knots
                .iter()
                .rev()
                .map(|knot| first + last - knot)
                .collect(),
            points: self.points.iter().rev().copied().collect(),
            weights: self.weights.iter().rev().copied().collect(),
        })
    }

    fn homogeneous(&self) -> Vec<Vec<f64>> {
        self.points
            .iter()
            .zip(&self.weights)
            .map(|(point, weight)| {
                let mut row: Vec<f64> = point.iter().map(|value| value * weight).collect();
                row.push(*weight);
                row
            })
            .collect()
    }

    fn from_homogeneous(degree: usize, knots: Vec<f64>, rows: &[Vec<f64>]) -> Option<Self> {
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for row in rows {
            let weight = *row.get(N)?;
            if weight == 0.0 || !weight.is_finite() {
                return None;
            }
            let mut point = [0.0; N];
            for (axis, value) in point.iter_mut().enumerate() {
                *value = row[axis] / weight;
            }
            points.push(point);
            weights.push(weight);
        }
        Some(Self {
            degree,
            knots,
            points,
            weights,
        })
    }

    /// Inserts knot `value` until its multiplicity is the degree, each time
    /// in the last span `[knots[s], knots[s + 1]]` with a control point `s`
    /// that holds `value`.
    fn saturate(degree: usize, knots: &mut Vec<f64>, rows: &mut Vec<Vec<f64>>, value: f64) {
        let multiplicity = knots.iter().filter(|knot| **knot == value).count();
        for _ in multiplicity..degree {
            let Some(span) = knots
                .windows(2)
                .enumerate()
                .take(rows.len())
                .rev()
                .find(|(_, pair)| pair[0] <= value && value <= pair[1])
                .map(|(index, _)| index)
            else {
                return;
            };
            let mut inserted = Vec::new();
            for index in 0..=rows.len() {
                let row = if index + degree <= span {
                    rows[index].clone()
                } else if index > span {
                    rows[index - 1].clone()
                } else {
                    let denominator = knots[index + degree] - knots[index];
                    let alpha = if denominator == 0.0 {
                        0.0
                    } else {
                        (value - knots[index]) / denominator
                    };
                    rows[index]
                        .iter()
                        .zip(&rows[index - 1])
                        .map(|(current, previous)| alpha * current + (1.0 - alpha) * previous)
                        .collect()
                };
                inserted.push(row);
            }
            *rows = inserted;
            knots.insert(span + 1, value);
        }
    }

    /// The same curve with each interior knot removed as often as the curve
    /// allows within `tolerance`, or the curve itself when no knot can be
    /// removed or the reduced curve departs from it by more than
    /// `tolerance`.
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
        let mut removed = 0;
        for value in interior {
            let first = knots.partition_point(|k| *k < value);
            let end = knots.partition_point(|k| *k <= value);
            let last = end.checked_sub(1)?;
            let multiplicity = end - first;
            removed += remove_knot(
                self.degree,
                &mut knots,
                &mut rows,
                last,
                multiplicity,
                row_tolerance,
            )?;
        }
        if removed == 0 {
            return None;
        }
        let reduced = Self::from_homogeneous(self.degree, knots, &rows)?;
        if reduced.knots.len() != reduced.points.len() + self.degree + 1 {
            return None;
        }
        let spans = self.points.len().checked_sub(self.degree)?.max(1);
        let count = spans.checked_mul(REMOVAL_CHECKS)?;
        let count_value = cadmpeg_core::convert::f64_from_index(count)?;
        for index in 0..=count {
            let t =
                low + (high - low) * cadmpeg_core::convert::f64_from_index(index)? / count_value;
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

    /// The part of the curve on `[start, end]`, `start < end`, clamped at
    /// both ends.
    pub(crate) fn segment(&self, start: f64, end: f64) -> Option<Self> {
        let [low, high] = self.domain()?;
        if !(low <= start && start < end && end <= high) {
            return None;
        }
        let degree = self.degree;
        let mut knots = self.knots.clone();
        let mut rows = self.homogeneous();
        Self::saturate(degree, &mut knots, &mut rows, start);
        Self::saturate(degree, &mut knots, &mut rows, end);
        // With a knot of multiplicity `degree` at indices `r..` the curve
        // passes through control point `r - 1` there.
        let last_start = knots.iter().rposition(|knot| *knot == start)?;
        let first_end = knots.iter().position(|knot| *knot == end)?;
        let point_start = last_start.checked_sub(degree)?;
        let point_end = first_end.checked_sub(1)?;
        if point_end < point_start {
            return None;
        }
        let mut segment_knots: Vec<f64> = std::iter::repeat_n(start, degree + 1).collect();
        segment_knots.extend_from_slice(knots.get(last_start + 1..first_end)?);
        segment_knots.extend(std::iter::repeat_n(end, degree + 1));
        let segment_rows = rows.get(point_start..=point_end)?;
        let curve = Self::from_homogeneous(degree, segment_knots, segment_rows)?;
        (curve.knots.len() == curve.points.len() + degree + 1).then_some(curve)
    }

    /// The point at parameter `t` of the domain, by de Boor's algorithm.
    pub(crate) fn point_at(&self, t: f64) -> Option<[f64; N]> {
        point_at(self.degree, &self.knots, &self.points, &self.weights, t)
    }

    /// The parameter of the domain whose point is nearest `target`.
    pub(crate) fn nearest(&self, target: [f64; N]) -> Option<f64> {
        self.seeds()?.nearest(target)
    }

    pub(crate) fn seeds(&self) -> Option<Seeds<'_, N>> {
        let (domain, step, points, _) = self.seed_samples()?;
        Some(Seeds {
            curve: self,
            domain,
            step,
            points,
        })
    }

    /// Consumes `self` into owned spaced seed samples shareable across threads.
    pub(crate) fn into_owned_seeds(self) -> Option<OwnedSeeds<N>> {
        let (domain, step, points, infallible) = self.seed_samples()?;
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
            step,
            ts,
            coords,
            blocks,
            infallible,
        })
    }

    fn seed_samples(&self) -> Option<SeedSamples<N>> {
        let [low, high] = self.domain()?;
        let samples = 4 * (self.points.len() + 1) * (self.degree + 1);
        let step = (high - low) / cadmpeg_core::convert::f64_from_index(samples)?;
        let mut points = Vec::with_capacity(samples + 1);
        points.push((low, self.point_at(low)?));
        for sample in 1..=samples {
            let t = low + step * cadmpeg_core::convert::f64_from_index(sample)?;
            points.push((t, self.point_at(t)?));
        }
        Some(([low, high], step, points, self.infallible_points()))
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
            || !(self.knots[self.knots.len() - 1] - self.knots[0]).is_finite()
        {
            return false;
        }
        self.weights
            .iter()
            .take(self.points.len())
            .all(|weight| *weight >= f64::MIN_POSITIVE && *weight <= f64::MAX / 4.0)
    }

    /// Maps each control point; weights and knots are unchanged.
    pub(crate) fn map(&self, map: impl Fn([f64; N]) -> [f64; N]) -> Self {
        Self {
            degree: self.degree,
            knots: self.knots.clone(),
            points: self.points.iter().map(|point| map(*point)).collect(),
            weights: self.weights.clone(),
        }
    }
}

/// The rational quadratic form of the harmonic arc
/// `center + cos t · a + sin t · b` for `t` from `start` to `end`.
pub(crate) fn harmonic_arc<const N: usize>(
    center: [f64; N],
    a: [f64; N],
    b: [f64; N],
    start: f64,
    end: f64,
) -> Option<Nurbs<N>> {
    let sweep = end - start;
    if sweep == 0.0 || !sweep.is_finite() {
        return None;
    }
    let pieces = (sweep.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
    let count = cadmpeg_core::convert::truncate_f64_to_usize(pieces)?;
    let step = sweep / pieces;
    let at = |angle: f64, scale: f64| {
        let mut point = center;
        for axis in 0..N {
            point[axis] +=
                scale * (angle.portable_cos() * a[axis] + angle.portable_sin() * b[axis]);
        }
        point
    };
    let half = step / 2.0;
    let middle_weight = half.portable_cos();
    let mut points = vec![at(start, 1.0)];
    let mut weights = vec![1.0];
    let mut knots = vec![0.0, 0.0, 0.0];
    for piece in 0..count {
        let from = start + step * cadmpeg_core::convert::f64_from_index(piece)?;
        points.push(at(from + half, 1.0 / middle_weight));
        weights.push(middle_weight);
        points.push(at(from + step, 1.0));
        weights.push(1.0);
        let knot = cadmpeg_core::convert::f64_from_index(piece + 1)?;
        knots.push(knot);
        knots.push(knot);
    }
    if let Some(last) = knots.last().copied() {
        knots.push(last);
    }
    Some(Nurbs {
        degree: 2,
        knots,
        points,
        weights,
    })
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

            // Verify SpanPointCache matches point_at bit-for-bit across all spans.
            let mut cache = super::SpanPointCache::new(&nurbs);
            for step in 0..=80 {
                let t = f64::from(step) / 80.0;
                let cached = cache.point_at(t).unwrap();
                let direct = nurbs.point_at(t).unwrap();
                for axis in 0..3 {
                    assert_eq!(cached[axis].to_bits(), direct[axis].to_bits());
                }
            }

            // Verify rational (non-unit weight) SpanPointCache and AABB-pruned OwnedSeeds match bit-for-bit.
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
