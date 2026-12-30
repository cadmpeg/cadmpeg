// SPDX-License-Identifier: Apache-2.0
//! Cubic B-spline approximation of planar offsets.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit, WorkBudget};

use super::admission::EvaluationAdmission;
use super::decode::curve_point;
use super::{curve_derivative, finite_or_refusal, projected_curve, EvaluationFailure};
use crate::eval::approximation::{distinct_knots, follow_spans, TOLERANCE_FRACTION};
use crate::geometry::curve_offsets::PlaneOffset;
use crate::geometry::legacy_cache::FitTolerance;
use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use crate::geometry::SolvedCurveGeometry;
use crate::scalar::FinitePoint3;
use crate::scalar::PositiveLength;

/// A B-spline that replaces an offset curve.
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetFit {
    /// The clamped cubic spline with the parameter of the source. It is
    /// periodic where the source is and the ends of the offset meet.
    pub curve: NurbsCurve,
    /// The largest distance measured between the spline and the offset at the
    /// same parameter.
    pub error: FitTolerance,
}

/// The cubic spline that follows the offset of `source` over the whole domain
/// of `source`, within a share of the linear tolerance `linear` of the
/// document.
///
/// Each span between two knots of a spline source is divided until the
/// tolerance is met there, so the number of spans does not limit the fit.
/// There is no fit for a source without a bounded domain, or where the offset
/// has no point or jumps, as at a corner of the source. A fit draws its
/// evaluations from `work`, and there is none once that runs out.
///
/// # Errors
///
/// Returns the resource limit that an evaluation reaches.
pub fn offset_nurbs(
    ctx: &DecodeContext<'_>,
    offset: &PlaneOffset<'_>,
    source: &SolvedCurveGeometry,
    linear: PositiveLength,
    work: &WorkBudget,
) -> Result<Option<OffsetFit>, ResourceLimit> {
    let Some(domain) = source.closed_traversal_range() else {
        return Ok(None);
    };
    let tolerance = linear.get() * TOLERANCE_FRACTION;
    let mut refusal = None;
    let mut evaluate = |parameter: f64| {
        if !work.charge_by(1) {
            return None;
        }
        let point = EvaluationAdmission::Decode(ctx).within_work_slice(work, |admission| {
            let point = curve_point(admission, source, parameter)?.get();
            let tangent = curve_derivative(
                admission,
                source,
                parameter,
                crate::eval::CurveDerivative::First,
            )
            .map_err(|failure| failure.map(|()| point))?;
            projected_curve::offset(point, tangent.get(), offset.normal, offset.distance)
                .ok_or(EvaluationFailure::NoValue)
        });
        match finite_or_refusal(point) {
            Ok(point) => point.map(FinitePoint3::get),
            Err(limit) => {
                refusal = Some(limit);
                None
            }
        }
    };
    let fitted = follow_spans(
        domain.endpoints(),
        &distinct_knots(source),
        tolerance,
        &mut evaluate,
    );
    if let Some(limit) = refusal {
        return Err(limit);
    }
    Ok(fitted.and_then(|(curve, miss)| {
        Some(OffsetFit {
            curve: if source.period().is_some() {
                closed(curve, tolerance)?
            } else {
                curve
            },
            error: FitTolerance::try_new(miss).ok()?,
        })
    }))
}

fn closed(curve: NurbsCurve, tolerance: f64) -> Option<NurbsCurve> {
    let (degree, knots, mut poles, _) = curve.into_parts();
    let mut meets = false;
    if let NurbsPoles3::Polynomial { points } = &mut poles {
        if let [first, .., last] = points.as_mut_slice() {
            meets = first.get().distance(last.get()) <= tolerance;
            if meets {
                *last = *first;
            }
        }
    }
    NurbsCurve::new(degree, knots.into_values(), poles, meets).ok()
}

#[cfg(test)]
mod tests;
