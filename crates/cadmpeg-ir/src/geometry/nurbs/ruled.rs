// SPDX-License-Identifier: Apache-2.0
//! The exact NURBS surface between two curves.

use super::bezier::{
    bernstein_product, bezier_blends, bezier_span_count, positive_spans, split,
    HomogeneousBezierSpan, MAX_BEZIER_BLENDS,
};
use super::{NurbsCurve, NurbsError, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole};
use crate::math::{interpolate, parameter_fraction, Point3};
use crate::scalar::NonZeroReal;
use crate::units::FinitePoint3;
use cadmpeg_core::decode::index_from_u32;

/// The poles that one exact ruled surface may state.
// resource-cap: MAX_RULED_POLES = 4
const MAX_RULED_POLES: usize = 1_000_000;

/// Why two curves state no exact ruled surface.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum RuledError {
    /// A curve has a weight that is not positive, or a pole of the surface is
    /// not finite.
    #[error("the two curves state no finite surface with positive weights")]
    NotFinite,
    /// The surface has more than [`MAX_RULED_POLES`] poles.
    #[error("the surface has {0} poles, which exceeds MAX_RULED_POLES")]
    Poles(usize),
    /// Multiplying the spans of the curves exceeds [`MAX_BEZIER_BLENDS`].
    #[error("degree {degree} over {spans} aligned Bézier spans exceeds MAX_BEZIER_BLENDS")]
    Blends {
        /// The degree along the curves.
        degree: usize,
        /// The largest number of spans that the two curves can share.
        spans: usize,
    },
    /// The surface states no NURBS carrier.
    #[error(transparent)]
    Nurbs(#[from] NurbsError),
}

impl NurbsSurface {
    /// The surface that is linear in `v` from `first` at the start of `range`
    /// to `second` at its end. `u` is the parameter of `first`, and a ruling
    /// joins the points at one fraction of the two knot domains.
    ///
    /// # Errors
    ///
    /// Refuses a range that does not increase, a surface over the limits, and
    /// curves on different bases with a weight that is not positive.
    pub fn ruled(
        first: &NurbsCurve,
        second: &NurbsCurve,
        range: [f64; 2],
    ) -> Result<Self, RuledError> {
        let [start, end] = range;
        if start.partial_cmp(&end) != Some(std::cmp::Ordering::Less) {
            return Err(RuledError::Nurbs(NurbsError::Structure(format!(
                "the rulings from {start} to {end} do not increase"
            ))));
        }
        let (degree, knots, rows) = match shared_basis_rows(first, second) {
            Some(rows) => (first.degree(), first.knots().to_vec(), rows),
            None => product_rows(first, second)?,
        };
        require_poles(rows.len())?;
        let polynomial = rows.iter().flatten().all(|pole| pole.weight.get() == 1.0);
        let poles = if polynomial {
            NurbsPoleGrid::Polynomial {
                rows: rows
                    .iter()
                    .map(|row| row.map(|pole| pole.point).to_vec())
                    .collect(),
            }
        } else {
            NurbsPoleGrid::Rational {
                rows: rows.iter().map(|row| row.to_vec()).collect(),
            }
        };
        Ok(Self::new(
            NurbsSurfaceAxis::new(degree, knots, first.periodic() && second.periodic()),
            NurbsSurfaceAxis::new(1, vec![start, start, end, end], false),
            poles,
            false,
        )?)
    }
}

/// The two poles of one row, on `first` and on `second`.
type Row = [WeightedPole<FinitePoint3>; 2];

fn require_poles(rows: usize) -> Result<(), RuledError> {
    match rows.checked_mul(2) {
        Some(poles) if poles <= MAX_RULED_POLES => Ok(()),
        poles => Err(RuledError::Poles(poles.unwrap_or(usize::MAX))),
    }
}

/// The rows of two curves with one degree and knot vector whose weights differ
/// by one common factor.
fn shared_basis_rows(first: &NurbsCurve, second: &NurbsCurve) -> Option<Vec<Row>> {
    if first.degree() != second.degree() || first.knots() != second.knots() {
        return None;
    }
    let weight = |curve: &NurbsCurve, index| curve.pole_rows().weight_at(index).unwrap_or(1.0);
    let scale = weight(second, 0) / weight(first, 0);
    (0..first.pole_count())
        .map(|index| {
            let shared = weight(first, index);
            let pole = |curve: &NurbsCurve| {
                Some(WeightedPole {
                    point: curve.pole_rows().point_at(index)?,
                    weight: NonZeroReal::new(shared)?,
                })
            };
            (shared * scale == weight(second, index)).then_some(())?;
            Some([pole(first)?, pole(second)?])
        })
        .collect()
}

/// The degree, the knots along the curves and the rows of the product basis.
///
/// For homogeneous curves `A/a` and `B/b` the ruling from the one to the other
/// is `((1-v)·A·b + v·B·a) / (a·b)`, so each row has one weight.
fn product_rows(
    first: &NurbsCurve,
    second: &NurbsCurve,
) -> Result<(u32, Vec<f64>, Vec<Row>), RuledError> {
    let degree = first
        .degree()
        .checked_add(second.degree())
        .ok_or(RuledError::NotFinite)?;
    let order = index_from_u32(degree);
    let spans = span_count(first) + span_count(second) - 1;
    if bezier_blends(spans, order).is_none_or(|blends| blends > MAX_BEZIER_BLENDS) {
        return Err(RuledError::Blends {
            degree: order,
            spans,
        });
    }
    let aligned = aligned_spans(first, second).ok_or(RuledError::NotFinite)?;
    require_poles(aligned.len() * order + 1)?;
    let mut knots = Vec::new();
    let mut rows = Vec::new();
    for [first, second] in &aligned {
        let from_first = product_poles(first, second).ok_or(RuledError::NotFinite)?;
        let from_second = product_poles(second, first).ok_or(RuledError::NotFinite)?;
        let joined = usize::from(!rows.is_empty());
        rows.extend(
            from_first
                .into_iter()
                .zip(from_second)
                .skip(joined)
                .map(|(first, second)| [first, second]),
        );
        knots.extend(vec![first.domain[0]; order + 1 - joined]);
    }
    if let Some([last, _]) = aligned.last() {
        knots.extend(vec![last.domain[1]; order + 1]);
    }
    Ok((degree, knots, rows))
}

fn span_count(curve: &NurbsCurve) -> usize {
    let knots = curve.knots();
    knots
        .get(index_from_u32(curve.degree()))
        .zip(knots.get(curve.pole_count()))
        .map_or(1, |(start, end)| bezier_span_count(knots, [*start, *end]))
}

/// The poles of `carrier` raised by the weight polynomial of `other`.
fn product_poles(
    carrier: &HomogeneousBezierSpan,
    other: &HomogeneousBezierSpan,
) -> Option<Vec<WeightedPole<FinitePoint3>>> {
    let lane = |span: &HomogeneousBezierSpan, axis: usize| {
        let lane = span.controls.iter().map(|control| control[axis]);
        lane.collect::<Vec<_>>()
    };
    let weights = lane(other, 3);
    let product = |axis| bernstein_product(&lane(carrier, axis), &weights);
    let [x, y, z, w] = [product(0)?, product(1)?, product(2)?, product(3)?];
    x.iter()
        .zip(&y)
        .zip(&z)
        .zip(&w)
        .map(|(((x, y), z), w)| {
            (*w > 0.0).then_some(())?;
            Some(WeightedPole {
                point: FinitePoint3::new(Point3::new(x / w, y / w, z / w))?,
                weight: NonZeroReal::new(*w)?,
            })
        })
        .collect()
}

/// The Bézier spans of both curves, cut where either of them has a knot at that
/// fraction of its domain.
fn aligned_spans(
    first: &NurbsCurve,
    second: &NurbsCurve,
) -> Option<Vec<[HomogeneousBezierSpan; 2]>> {
    let first = positive_spans(first)?;
    let second = positive_spans(second)?;
    let mut boundaries = Vec::new();
    for spans in [&first, &second] {
        for span in spans {
            boundaries.extend(fractions(span, domain(spans)?)?);
        }
    }
    boundaries.sort_by(f64::total_cmp);
    boundaries.dedup();
    let first = cut_spans(first, &boundaries)?;
    let second = cut_spans(second, &boundaries)?;
    (first.len() == second.len()).then(|| {
        let pairs = first.into_iter().zip(second);
        pairs.map(|(first, second)| [first, second]).collect()
    })
}

fn domain(spans: &[HomogeneousBezierSpan]) -> Option<[f64; 2]> {
    Some([spans.first()?.domain[0], spans.last()?.domain[1]])
}

/// The ends of `span` as fractions of `domain`.
fn fractions(span: &HomogeneousBezierSpan, [start, end]: [f64; 2]) -> Option<[f64; 2]> {
    let [from, to] = span.domain;
    Some([
        parameter_fraction(from, start, end)?.get(),
        parameter_fraction(to, start, end)?.get(),
    ])
}

fn cut_spans(
    spans: Vec<HomogeneousBezierSpan>,
    boundaries: &[f64],
) -> Option<Vec<HomogeneousBezierSpan>> {
    let whole = domain(&spans)?;
    let mut cut = Vec::new();
    for mut span in spans {
        let [from, to] = fractions(&span, whole)?;
        let interior = boundaries.partition_point(|boundary| *boundary <= from)
            ..boundaries.partition_point(|boundary| *boundary < to);
        for boundary in boundaries.get(interior)? {
            let at = interpolate(whole[0], whole[1], *boundary)?.get();
            let [start, end] = span.domain;
            let fraction = parameter_fraction(at, start, end)?.get();
            if fraction <= 0.0 || fraction >= 1.0 {
                return None;
            }
            let [before, after] = split(&span.controls, fraction);
            cut.push(HomogeneousBezierSpan {
                controls: before,
                ..HomogeneousBezierSpan::new([start, at])
            });
            span = HomogeneousBezierSpan {
                controls: after,
                ..HomogeneousBezierSpan::new([at, end])
            };
        }
        cut.push(span);
    }
    Some(cut)
}

#[cfg(test)]
mod tests;
