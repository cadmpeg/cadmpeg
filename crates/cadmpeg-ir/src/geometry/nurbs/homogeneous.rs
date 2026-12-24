// SPDX-License-Identifier: Apache-2.0
//! A spline by its homogeneous poles, and the exact edits that keep its
//! shape: a cut to a range, a higher degree, and a join end to end.

use super::arc::parabola_poles;
use super::bezier::{
    homogeneous_spans, insert_knot, knot_multiplicity, BezierWorkingSpline, HomogeneousBezierSpan,
};
use super::{
    require_curve_cardinality, KnotVector, NurbsCurve, NurbsError, NurbsPoles3, NurbsSurface,
    NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use crate::geometry::pcurve::{PcurveNurbs, PcurveNurbsPoles};
use crate::math::{multiply_divide, power_of_two_bound, power_of_two_product, reflected_knots};
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::FiniteReal;
use cadmpeg_core::decode::index_from_u32;

/// The slack of a range end that misses a knot by the rounding of its source.
pub const RANGE_ROUNDING: f64 = 1e-12;

/// The gap, relative to the size of the end point, within which a periodic
/// spline is closed.
const SEAM_GAP: f64 = 1e-9;

/// Why a spline has no part over a range.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RestrictionError {
    /// The range is not finite or does not increase.
    #[error("the range [{}, {}] is empty", .range[0], .range[1])]
    Empty {
        /// The stated range.
        range: [f64; 2],
    },
    /// The range leaves the domain of a spline that is not periodic.
    #[error(
        "the range [{}, {}] leaves the knot domain [{}, {}]",
        .range[0], .range[1], .domain[0], .domain[1]
    )]
    OutsideDomain {
        /// The stated range.
        range: [f64; 2],
        /// The domain of the spline.
        domain: [f64; 2],
    },
    /// The range is wider than one period.
    #[error("the range [{}, {}] exceeds one period of the periodic curve", .range[0], .range[1])]
    ExceedsPeriod {
        /// The stated range.
        range: [f64; 2],
    },
    /// The range crosses the seam of a periodic spline that is not closed.
    #[error("the ends of the periodic curve are {gap} apart at its seam")]
    OpenSeam {
        /// The distance between the two ends.
        gap: f64,
    },
    /// The poles of the part leave the finite range.
    #[error("the poles over the range [{}, {}] are not finite", .range[0], .range[1])]
    NotFinite {
        /// The stated range.
        range: [f64; 2],
    },
    /// The part is no spline carrier.
    #[error(transparent)]
    Carrier(#[from] NurbsError),
}

/// A spline with homogeneous poles `[x w, y w, z w, w]`.
///
/// Knot insertion, a cut, a higher degree and a join are affine in these
/// lanes, so each of them keeps the points of a rational spline.
#[derive(Clone, Debug, PartialEq)]
pub struct HomogeneousSpline {
    degree: u32,
    knots: Vec<f64>,
    poles: Vec<[f64; 4]>,
    rational: bool,
    periodic: bool,
}

/// The rows `[x w, y w, z w, w]` of weighted points.
///
/// Where a product overflows or disappears, all weights are divided by one
/// power of two, which keeps their digits and brings the largest below one.
fn homogeneous_poles(poles: impl Iterator<Item = (Point3, f64)> + Clone) -> Vec<[f64; 4]> {
    let row =
        |point: Point3, weight: f64| [point.x * weight, point.y * weight, point.z * weight, weight];
    let mut lost = false;
    let rows = poles
        .clone()
        .map(|(point, weight)| {
            let row = row(point, weight);
            lost |= [point.x, point.y, point.z]
                .iter()
                .zip(&row)
                .any(|(coordinate, product)| {
                    !product.is_finite() || (*product == 0.0 && *coordinate != 0.0)
                });
            row
        })
        .collect::<Vec<_>>();
    let largest = rows
        .iter()
        .fold(0.0_f64, |most, row| most.max(row[3].abs()));
    match power_of_two_bound(largest).filter(|_| lost) {
        None => rows,
        Some(exponent) => poles
            .map(|(point, weight)| row(point, power_of_two_product(weight, -exponent)))
            .collect(),
    }
}

/// The point of a homogeneous pole.
fn point_of(pole: &[f64; 4]) -> Point3 {
    Point3::new(pole[0] / pole[3], pole[1] / pole[3], pole[2] / pole[3])
}

/// Raises a Bezier polygon from `degree` to `target` in place.
fn raise(poles: &mut Vec<[f64; 4]>, degree: u32, target: u32) {
    for current in degree..target {
        let last = poles.last().copied();
        poles.extend(last);
        for index in (1..=current).rev() {
            let before = f64::from(index) / f64::from(current + 1);
            let index = index_from_u32(index);
            let previous = poles[index - 1];
            poles[index] = std::array::from_fn(|lane| {
                before * previous[lane] + (1.0 - before) * poles[index][lane]
            });
        }
    }
}

impl From<&NurbsCurve> for HomogeneousSpline {
    fn from(curve: &NurbsCurve) -> Self {
        let rows = curve.pole_rows();
        let (poles, rational) = match rows {
            NurbsPoles3::Polynomial { points } => (
                homogeneous_poles(points.iter().map(|point| (point.get(), 1.0))),
                false,
            ),
            NurbsPoles3::Rational { points } => (
                homogeneous_poles(
                    points
                        .iter()
                        .map(|pole| (pole.point.get(), pole.weight.get())),
                ),
                true,
            ),
        };
        Self {
            degree: curve.degree(),
            knots: curve.knots().to_vec(),
            poles,
            rational,
            periodic: curve.periodic(),
        }
    }
}

impl From<&PcurveNurbs> for HomogeneousSpline {
    /// The spline of a pcurve in the plane `z = 0`.
    fn from(pcurve: &PcurveNurbs) -> Self {
        let lift = |point: Point2| Point3::new(point.u, point.v, 0.0);
        let (poles, rational) = match pcurve.pole_rows() {
            PcurveNurbsPoles::Polynomial { points } => (
                homogeneous_poles(points.iter().map(|point| (lift(point.get()), 1.0))),
                false,
            ),
            PcurveNurbsPoles::Rational { points } => (
                homogeneous_poles(
                    points
                        .iter()
                        .map(|pole| (lift(pole.point.get()), pole.weight.get())),
                ),
                true,
            ),
        };
        Self {
            degree: pcurve.degree(),
            knots: pcurve.knots().to_vec(),
            poles,
            rational,
            periodic: pcurve.periodic(),
        }
    }
}

impl HomogeneousSpline {
    /// A spline from its lanes, which does not repeat outside its domain. The
    /// weights of a spline that is not `rational` are all one.
    ///
    /// # Errors
    ///
    /// Refuses a pole or knot count that does not follow from the degree and
    /// a knot that is not finite or decreases.
    pub fn new(
        degree: u32,
        knots: Vec<f64>,
        poles: Vec<[f64; 4]>,
        rational: bool,
    ) -> Result<Self, NurbsError> {
        require_curve_cardinality(degree, knots.len(), poles.len(), "poles")?;
        Ok(Self {
            degree,
            knots: KnotVector::new(knots)?.into_values(),
            poles,
            rational,
            periodic: false,
        })
    }

    /// The line from `from` to `to` over `domain`.
    #[must_use]
    pub fn line(from: Point3, to: Point3, [start, end]: [f64; 2]) -> Self {
        Self {
            degree: 1,
            knots: vec![start, start, end, end],
            poles: vec![[from.x, from.y, from.z, 1.0], [to.x, to.y, to.z, 1.0]],
            rational: false,
            periodic: false,
        }
    }

    /// The parabola `vertex + x t² + 2 y t` over `domain`.
    #[must_use]
    pub fn parabola(vertex: Point3, x: Vector3, y: Vector3, domain: [f64; 2]) -> Self {
        let [start, end] = domain;
        Self {
            degree: 2,
            knots: vec![start, start, start, end, end, end],
            poles: parabola_poles([vertex.x, vertex.y, vertex.z], x.into(), y.into(), domain)
                .map(|[x, y, z]| [x, y, z, 1.0])
                .to_vec(),
            rational: false,
            periodic: false,
        }
    }

    /// The degree.
    #[must_use]
    pub fn degree(&self) -> u32 {
        self.degree
    }

    /// The full knot vector.
    #[must_use]
    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    /// The homogeneous poles.
    #[must_use]
    pub fn poles(&self) -> &[[f64; 4]] {
        &self.poles
    }

    /// The homogeneous poles, for an edit in place.
    pub fn poles_mut(&mut self) -> &mut [[f64; 4]] {
        &mut self.poles
    }

    /// The pole points.
    pub fn points(&self) -> impl DoubleEndedIterator<Item = Point3> + '_ {
        self.poles.iter().map(point_of)
    }

    /// The knot domain.
    #[must_use]
    pub fn domain(&self) -> [f64; 2] {
        [
            self.knots[index_from_u32(self.degree)],
            self.knots[self.poles.len()],
        ]
    }

    /// The Bezier polygon of each knot span of the domain, or `None` where
    /// the domain is empty or a pole is not finite.
    #[must_use]
    pub fn bezier_spans(&self) -> Option<Vec<HomogeneousBezierSpan>> {
        homogeneous_spans(index_from_u32(self.degree), &self.knots, &self.poles)
    }

    /// The clamped part of this spline over `range`, which becomes its domain.
    ///
    /// An end of the range within `slack` of a knot, relative to the largest
    /// parameter of the domain and at least to one, is that knot, unless both
    /// ends are then one knot. The part of a periodic spline may start in any
    /// period and cross the seam. At a break of the spline, each end takes the
    /// value from inside the range.
    ///
    /// # Errors
    ///
    /// Refuses an empty range, a range outside the domain or wider than one
    /// period, a seam that is open, and poles that are not finite.
    pub fn restricted(&self, range: [f64; 2], slack: f64) -> Result<Self, RestrictionError> {
        let [lo, hi] = range;
        let [start, end] = self.domain();
        if !(lo < hi && lo.is_finite() && hi.is_finite()) {
            return Err(RestrictionError::Empty { range });
        }
        let slack = slack * start.abs().max(end.abs()).max(1.0);
        let ends = |shift: f64| {
            let stated = range.map(|value| value - shift);
            let near = stated.map(|value| self.nearest(value, slack));
            if near[0] < near[1] {
                near
            } else {
                stated
            }
        };
        let period = end - start;
        let inside = start - slack <= lo && hi <= end + slack;
        let mut shift = 0.0;
        if !inside {
            if !self.periodic || !period.is_finite() || start >= end {
                return Err(RestrictionError::OutsideDomain {
                    range,
                    domain: [start, end],
                });
            }
            if hi - lo > period + slack {
                return Err(RestrictionError::ExceedsPeriod { range });
            }
            shift = ((lo - start) / period).floor() * period;
            if ends(shift)[0] >= end {
                shift += period;
            }
        }
        let [first, last] = ends(shift);
        let first = first.max(start);
        let seam = last.min(end);
        if first >= seam {
            return Err(RestrictionError::Empty { range });
        }
        let not_finite = || RestrictionError::NotFinite { range };
        let mut part = self.cut([first, seam]).ok_or_else(not_finite)?;
        if !inside && last > end {
            let rest = self.nearest(last - period, slack).min(first);
            if rest > start {
                let rest = self.cut([start, rest]).ok_or_else(not_finite)?;
                part.append_closed(rest).ok_or_else(not_finite)??;
            }
        }
        let degree = index_from_u32(self.degree);
        let upper = part.knots.len() - degree - 1;
        part.knots[..=degree].fill(lo);
        part.knots[upper..].fill(hi);
        for knot in &mut part.knots[degree + 1..upper] {
            *knot = (*knot + shift).clamp(lo, hi);
        }
        Ok(part)
    }

    /// The knot of the domain within `slack` of `value`, else `value`.
    fn nearest(&self, value: f64, slack: f64) -> f64 {
        let active = &self.knots[index_from_u32(self.degree)..=self.poles.len()];
        let above = active.partition_point(|knot| *knot < value);
        active[above.max(1) - 1..active.len().min(above + 1)]
            .iter()
            .copied()
            .filter(|knot| (knot - value).abs() <= slack)
            .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
            .unwrap_or(value)
    }

    /// The clamped part over `[lo, hi]`, a range that increases inside the
    /// domain, or `None` where a knot insertion has no finite value.
    fn cut(&self, [lo, hi]: [f64; 2]) -> Option<Self> {
        let degree = index_from_u32(self.degree);
        let last = self.poles.len() - 1;
        // Only the spans that the range meets take part in the insertion. At a
        // full knot they are the ones inside the range.
        let from = (self.knots.partition_point(|knot| *knot <= lo) - 1).clamp(degree, last);
        let to = (self.knots.partition_point(|knot| *knot < hi) - 1).clamp(degree, last);
        let mut part = BezierWorkingSpline {
            knots: self.knots[from - degree..=to + degree + 1].to_vec(),
            controls: self.poles[from - degree..=to].to_vec(),
        };
        for end in [lo, hi] {
            while knot_multiplicity(&part.knots, end) < degree {
                insert_knot(degree, &mut part, end)?;
            }
        }
        let inner = part.knots.partition_point(|knot| *knot <= lo)
            ..part.knots.partition_point(|knot| *knot < hi);
        let poles = part
            .controls
            .get(inner.start.checked_sub(degree + 1)?..inner.end)?
            .to_vec();
        if poles.iter().flatten().any(|lane| !lane.is_finite()) {
            return None;
        }
        let knots = std::iter::repeat_n(lo, degree + 1)
            .chain(part.knots[inner].iter().copied())
            .chain(std::iter::repeat_n(hi, degree + 1))
            .collect();
        Some(Self {
            degree: self.degree,
            knots,
            poles,
            rational: self.rational,
            periodic: false,
        })
    }

    /// The same spline as Bezier spans of `degree`: each inner knot has
    /// `degree` copies, and a knot where the spline jumps has one more, with
    /// both its poles. `None` where `degree` is below the present one or the
    /// spline has no Bezier spans.
    #[must_use]
    pub fn elevated(&self, degree: u32) -> Option<Self> {
        if degree < self.degree {
            return None;
        }
        let target = index_from_u32(degree);
        let mut spans = self.bezier_spans()?.into_iter();
        let HomogeneousBezierSpan {
            domain: [start, mut end],
            controls: mut poles,
        } = spans.next()?;
        raise(&mut poles, self.degree, degree);
        let mut knots: Vec<f64> = std::iter::repeat_n(start, target + 1).collect();
        for mut span in spans {
            raise(&mut span.controls, self.degree, degree);
            let joined = poles.last() == span.controls.first();
            knots.extend(std::iter::repeat_n(end, target + usize::from(!joined)));
            poles.extend_from_slice(&span.controls[usize::from(joined)..]);
            end = span.domain[1];
        }
        knots.extend(std::iter::repeat_n(end, target + 1));
        Some(Self {
            degree,
            knots,
            poles,
            rational: self.rational,
            periodic: self.periodic,
        })
    }

    /// Continues this clamped spline with `next`, a clamped spline of the same
    /// degree that starts where this one ends. The caller has tested the gap:
    /// the end point of this spline stays. The parameter of `next` moves to
    /// start at the end of this domain, and its weights take one factor that
    /// makes the two end weights equal.
    ///
    /// `None` where the degrees differ, or where a scaled pole leaves the finite
    /// range or loses its weight; this spline is then unchanged.
    #[must_use = "`None` leaves `next` out"]
    pub fn append(&mut self, next: Self) -> Option<()> {
        let [_, end] = self.domain();
        let mut next = next.starting_at(end);
        let previous = self.poles.last()?[3];
        let first = next.poles.first()?[3];
        if self.degree != next.degree {
            return None;
        }
        let factor = previous / first;
        for lane in next.poles.iter_mut().flatten() {
            let scaled = *lane * factor;
            *lane = if scaled.is_finite() && (scaled != 0.0 || *lane == 0.0) {
                scaled
            } else {
                let [lane, previous, first] = [*lane, previous, first].map(FiniteReal::new);
                multiply_divide(lane?, previous?, first?)?.get()
            };
        }
        if next.poles.iter().any(|pole| pole[3] == 0.0) {
            return None;
        }
        let degree = index_from_u32(self.degree);
        // A spline of degree zero has no pole at its ends to share.
        let shared = usize::from(degree > 0);
        self.knots.truncate(self.knots.len() - shared);
        self.knots.extend_from_slice(&next.knots[degree + 1..]);
        self.poles.extend_from_slice(&next.poles[shared..]);
        self.rational |= next.rational;
        self.periodic = false;
        Some(())
    }

    /// [`Self::append`] across the seam of a periodic spline.
    fn append_closed(&mut self, next: Self) -> Option<Result<(), RestrictionError>> {
        let [last, first] = [self.poles.last()?, next.poles.first()?].map(point_of);
        let gap = last.distance(first);
        let size = last.x.abs().max(last.y.abs()).max(last.z.abs()).max(1.0);
        if self.degree > 0 && (gap.is_nan() || gap > SEAM_GAP * size) {
            return Some(Err(RestrictionError::OpenSeam { gap }));
        }
        self.append(next).map(Ok)
    }

    /// The same spline with its parameter moved to start at `start`.
    #[must_use]
    pub fn starting_at(mut self, start: f64) -> Self {
        let [from, _] = self.domain();
        if from != start {
            for knot in &mut self.knots {
                *knot = (*knot - from) + start;
            }
        }
        self
    }

    /// The same spline traversed backward over the same domain.
    #[must_use]
    pub fn reversed(mut self) -> Self {
        self.knots = reflected_knots(&self.knots, self.domain());
        self.poles.reverse();
        self
    }

    /// The same spline without its weights where they are all equal.
    #[must_use]
    pub fn without_equal_weights(mut self) -> Self {
        let equal = |pole: &[f64; 4]| pole[3] == self.poles[0][3];
        if self.rational && self.poles.iter().all(equal) {
            for pole in &mut self.poles {
                let point = point_of(pole);
                *pole = [point.x, point.y, point.z, 1.0];
            }
            self.rational = false;
        }
        self
    }

    fn weights(&self) -> Option<Vec<f64>> {
        self.rational
            .then(|| self.poles.iter().map(|pole| pole[3]).collect())
    }

    /// The model curve of this spline.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite and a weight of zero.
    pub fn into_curve(self) -> Result<NurbsCurve, NurbsError> {
        let poles = NurbsPoles3::from_lanes(self.points().collect(), self.weights())?;
        NurbsCurve::new(self.degree, self.knots, poles, self.periodic)
    }

    /// The parameter curve of this spline, its first two coordinates.
    ///
    /// # Errors
    ///
    /// Refuses a pole that is not finite, a weight of zero and a degree of
    /// zero.
    pub fn into_pcurve(self) -> Result<PcurveNurbs, NurbsError> {
        let points = self
            .points()
            .map(|point| Point2::new(point.x, point.y))
            .collect();
        let poles = PcurveNurbsPoles::from_lanes(points, self.weights())?;
        PcurveNurbs::new(self.degree, self.knots, poles, self.periodic)
    }
}

/// Whether `range` is the whole of a spline that is clamped at both ends.
fn is_clamped_over(degree: u32, knots: &[f64], [first, last]: [f64; 2]) -> bool {
    let repeats = index_from_u32(degree) + 1;
    knots.iter().take(repeats).all(|knot| *knot == first)
        && knots.iter().rev().take(repeats).all(|knot| *knot == last)
}

impl NurbsCurve {
    /// The clamped part of this curve over `range`, as
    /// [`HomogeneousSpline::restricted`] cuts it. The whole of a clamped curve
    /// is that curve.
    ///
    /// # Errors
    ///
    /// Refuses a range that has no part of the curve.
    pub fn restricted(&self, range: [f64; 2], slack: f64) -> Result<Self, RestrictionError> {
        if !self.periodic() && is_clamped_over(self.degree(), self.knots(), range) {
            return Ok(self.clone());
        }
        let spline = HomogeneousSpline::from(self);
        Ok(spline.restricted(range, slack)?.into_curve()?)
    }
}

impl PcurveNurbs {
    /// The clamped part of this pcurve over `range`, as
    /// [`HomogeneousSpline::restricted`] cuts it. The whole of a clamped pcurve
    /// is that pcurve.
    ///
    /// # Errors
    ///
    /// Refuses a range that has no part of the pcurve.
    pub fn restricted(&self, range: [f64; 2], slack: f64) -> Result<Self, RestrictionError> {
        if !self.periodic() && is_clamped_over(self.degree(), self.knots(), range) {
            return Ok(self.clone());
        }
        let spline = HomogeneousSpline::from(self);
        Ok(spline.restricted(range, slack)?.into_pcurve()?)
    }
}

impl NurbsSurface {
    /// The part of this surface over a range of one or both of its
    /// parameters, as [`HomogeneousSpline::restricted`] cuts it. A parameter
    /// without a range keeps its knots.
    ///
    /// # Errors
    ///
    /// Refuses a range that has no part of the surface.
    pub fn restricted(
        &self,
        u_range: Option<[f64; 2]>,
        v_range: Option<[f64; 2]>,
        slack: f64,
    ) -> Result<Self, RestrictionError> {
        let (rows, columns) = (self.u_count(), self.v_count());
        let rational = self.weight(0, 0).is_some();
        let mut poles = homogeneous_poles((0..rows).flat_map(|u| {
            (0..columns).filter_map(move |v| {
                let weight = self
                    .weight(u, v)
                    .map_or(1.0, crate::scalar::NonZeroReal::get);
                Some((self.pole(u, v)?.get(), weight))
            })
        }));
        // Each cut takes the lines of one parameter and gives them back as the
        // columns of the next grid, so two passes keep the order of the grid.
        let mut cut = |width: usize,
                       degree: u32,
                       knots: &KnotVector,
                       periodic: bool,
                       range: Option<[f64; 2]>|
         -> Result<(Vec<f64>, bool), RestrictionError> {
            let mut lane = knots.to_vec();
            let mut lines = Vec::new();
            for line in poles.chunks(width) {
                let Some(range) = range else {
                    lines.push(line.to_vec());
                    continue;
                };
                let mut line =
                    HomogeneousSpline::new(degree, knots.to_vec(), line.to_vec(), rational)?;
                line.periodic = periodic;
                let part = line.restricted(range, slack)?;
                lane = part.knots;
                lines.push(part.poles);
            }
            let width = lines.first().map_or(0, Vec::len);
            poles = (0..width)
                .flat_map(|index| lines.iter().map(move |line| line[index]))
                .collect();
            Ok((lane, periodic && range.is_none()))
        };
        let (v_knots, v_periodic) = cut(
            columns,
            self.v_degree(),
            self.v_knots(),
            self.v_periodic(),
            v_range,
        )?;
        let (u_knots, u_periodic) = cut(
            rows,
            self.u_degree(),
            self.u_knots(),
            self.u_periodic(),
            u_range,
        )?;
        let columns = v_knots.len() - index_from_u32(self.v_degree()) - 1;
        let points = poles
            .chunks(columns)
            .map(|row| row.iter().map(point_of).collect())
            .collect();
        let weights = rational.then(|| {
            poles
                .chunks(columns)
                .map(|row| row.iter().map(|pole| pole[3]).collect())
                .collect()
        });
        Ok(Self::from_lanes(
            NurbsSurfaceAxis::new(self.u_degree(), u_knots, u_periodic),
            NurbsSurfaceAxis::new(self.v_degree(), v_knots, v_periodic),
            NurbsSurfaceLanes::new(points, weights),
            self.normal_reversed(),
        )?)
    }
}

#[cfg(test)]
mod tests;
