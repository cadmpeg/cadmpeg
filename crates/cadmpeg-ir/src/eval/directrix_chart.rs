// SPDX-License-Identifier: Apache-2.0
//! The directrix chart of a native extrusion or revolution.

use super::{admission, construction_curve_parameter, ConstructionParameter, EvaluationFailure};
use crate::geometry::revision_forms::RevisionSurfaceForm;
use crate::geometry::RecordBounds;
use crate::scalar::FiniteReal;

/// How far, as a fraction of the directrix interval width, a record bound may
/// stand past the interval and still lie on it.
const EPS_BOUND_ON_INTERVAL: f64 = 1.0e-9;

/// The directrix parameters at which a construction with a revision form has
/// a point, where its record U bounds lie inside the directrix interval and so
/// do not change the chart. These are the whole interval, not the bounds.
///
/// Returns `None` for absent or empty bounds and for bounds that reach past
/// the interval, whose meaning is not settled.
pub(crate) fn unchanged_chart_domain(
    [start, end]: [FiniteReal; 2],
    record_u: Option<[FiniteReal; 2]>,
) -> Option<[FiniteReal; 2]> {
    let [lower, upper] = record_u.filter(|[lower, upper]| lower.get() < upper.get())?;
    let slack = EPS_BOUND_ON_INTERVAL * (end.get() - start.get()).abs().max(1.0);
    if lower.get() < start.get() - slack || upper.get() > end.get() + slack {
        return None;
    }
    // A bound within the slack of an end keeps its point.
    Some([
        if lower.get() < start.get() {
            lower
        } else {
            start
        },
        if upper.get() > end.get() { upper } else { end },
    ])
}

/// Whether the record of a construction with a revision form states U bounds
/// that lie inside the directrix `interval`, so that a surface parameter is
/// the directrix parameter.
pub fn record_bounds_lie_on_directrix_chart(
    interval: [f64; 2],
    record_bounds: Option<RecordBounds>,
) -> bool {
    let Some([Some(lower), Some(upper), _, _]) = record_bounds.map(RecordBounds::finite_values)
    else {
        return false;
    };
    FiniteReal::array(interval)
        .is_some_and(|stated| unchanged_chart_domain(stated, Some([lower, upper])).is_some())
}

/// What a native extrusion or revolution states about the parameter of its
/// directrix.
#[derive(Clone, Copy)]
pub(super) struct NativeDirectrix<'a> {
    pub(super) revision_form: Option<&'a RevisionSurfaceForm<Vec<bool>, FiniteReal>>,
    /// The directrix interval.
    pub(super) interval: Option<[FiniteReal; 2]>,
    /// The record U bounds.
    pub(super) record_u: Option<[FiniteReal; 2]>,
    pub(super) reversed: bool,
}

impl NativeDirectrix<'_> {
    /// The carrier parameter at `parameter`.
    ///
    /// With a revision form, record bounds inside the directrix interval do
    /// not change the chart: the directrix is read as when the bounds equal
    /// the interval. Otherwise record bounds that differ from the interval
    /// map onto it.
    pub(super) fn native_carrier_parameter(
        self,
        admission: admission::EvaluationAdmission<'_, '_>,
        index: &crate::index::ModelIndex<'_>,
        directrix: &crate::ids::CurveId,
        parameter: f64,
    ) -> Result<ConstructionParameter, EvaluationFailure<()>> {
        let (mut surface, mut carrier) = (self.interval, self.record_u);
        if let (Some(_), Some(stated)) = (self.revision_form, self.interval) {
            if let Some(domain) = unchanged_chart_domain(stated, self.record_u) {
                (surface, carrier) = (Some(domain), Some(domain));
            }
        }
        construction_curve_parameter(
            admission,
            index,
            directrix,
            parameter,
            surface,
            carrier,
            self.reversed,
        )
    }
}
