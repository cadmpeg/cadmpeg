// SPDX-License-Identifier: Apache-2.0
//! The point and the tangent that describe an edge.

use cadmpeg_core::decode::ResourceLimit;

use super::admission::EvaluationAdmission;
use super::decode::curve_point;
use super::edge_range::stated_interval;
use super::{curve_derivative, finite_or_refusal};
use crate::geometry::{Curve, ProceduralCurve, SolvedCurveGeometry};
use crate::scalar::{FinitePoint3, UnitVector3};
use crate::topology::Edge;

/// The parameters at the two ends of `edge` on `curve`: those that the edge
/// states, else the domain over which an edge without a range runs, else the
/// ends of the closed curve for an edge that closes. `construction` is the
/// construction that owns the curve.
#[must_use]
pub fn edge_interval(
    edge: &Edge,
    curve: &Curve,
    construction: Option<&ProceduralCurve>,
) -> Option<[f64; 2]> {
    let closes = edge.ends.as_ref().is_none_or(|ends| ends.start == ends.end);
    edge.param_range()
        .map(crate::scalar::FiniteVector::get)
        .or_else(|| {
            stated_interval(curve, construction, false)
                .map(crate::scalar::IncreasingParameterInterval::endpoints)
        })
        .or_else(|| {
            let range = curve
                .parameter_geometry(construction)?
                .closed_traversal_range()?;
            closes.then(|| range.endpoints())
        })
}

/// The point of `carrier` in the middle of `interval`, and the unit tangent of
/// the carrier there, which runs toward increasing parameter.
pub fn middle(
    carrier: &SolvedCurveGeometry,
    [start, end]: [f64; 2],
) -> Result<Option<(FinitePoint3, Option<UnitVector3>)>, ResourceLimit> {
    let parameter = start.midpoint(end);
    let Some(point) = finite_or_refusal(curve_point(
        EvaluationAdmission::Standard,
        carrier,
        parameter,
    ))?
    else {
        return Ok(None);
    };
    let tangent = finite_or_refusal(curve_derivative(
        EvaluationAdmission::Standard,
        carrier,
        parameter,
        crate::eval::CurveDerivative::First,
    ))?
    .and_then(UnitVector3::normalized_nonzero);
    Ok(Some((point, tangent)))
}
