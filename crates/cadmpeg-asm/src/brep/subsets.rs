// SPDX-License-Identifier: Apache-2.0
//! Subset curves on the CADIR local parameter.
//!
//! ACIS states a `subset_int_cur` cache and the edge ranges on it on the
//! parameter of the curve it trims. A reversed record and an edge use that
//! reverses the curve each negate it once; the subset sense is false when the
//! net cache runs against that parameter. A CADIR
//! subset runs on its local parameter, which is 0 at its first trim and runs in
//! its sense.

use super::FastMap;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::topology::{Coedge, Edge, IncreasingParameterInterval, ParameterInterval};

fn shift_interval([start, end]: [f64; 2], shift: f64) -> Result<ParameterInterval, CodecError> {
    ParameterInterval::new([start + shift, end + shift]).map_err(CodecError::malformed)
}

fn shift_curve(curve: &mut Curve, shift: f64) -> Result<(), CodecError> {
    if let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cache)) = &mut curve.geometry {
        cache
            .edit_knots(|knots| knots.iter_mut().for_each(|knot| *knot += shift))
            .map_err(|error| {
                CodecError::malformed(format_args!("subset curve {}: {error}", curve.id))
            })?;
    }
    if let Some(range) = curve.parameter_range {
        curve.parameter_range =
            IncreasingParameterInterval::new(shift_interval(range.endpoints(), shift)?.endpoints());
    }
    Ok(())
}

/// Move each subset's spline cache and every interval on the subset onto its
/// local parameter.
pub(super) fn localize_subsets(
    curves: &mut [Curve],
    edges: &mut [Edge],
    coedges: &mut [Coedge],
    procedural_curves: &[(CurveId, ProceduralCurve)],
) -> Result<(), CodecError> {
    let mut shifts: Option<FastMap<&CurveId, f64>> = None;
    let mut single: Option<(&CurveId, f64)> = None;
    for (owner, procedural) in procedural_curves {
        let ProceduralCurveDefinition::Subset(subset) = procedural.definition() else {
            continue;
        };
        let [first, last] = subset.parameter_range().endpoints();
        let shift = if *subset.sense() { -first } else { last };
        if let Some(map) = &mut shifts {
            map.insert(owner, shift);
        } else if let Some((prev_owner, prev_shift)) = single.take() {
            let mut map = FastMap::default();
            map.insert(prev_owner, prev_shift);
            map.insert(owner, shift);
            shifts = Some(map);
        } else {
            single = Some((owner, shift));
        }
    }
    if let Some((owner, shift)) = single {
        for curve in curves.iter_mut().filter(|curve| curve.id == *owner) {
            shift_curve(curve, shift)?;
        }
        for edge in edges.iter_mut().filter(|edge| edge.curve() == Some(owner)) {
            if let Some(range) = edge.param_range() {
                edge.set_param_range(Some(shift_interval(range.get(), shift)?));
            }
        }
        for use_curve in coedges
            .iter_mut()
            .filter_map(|coedge| coedge.use_curve.as_mut())
            .filter(|use_curve| use_curve.curve == *owner)
        {
            use_curve.parameter_range =
                shift_interval(use_curve.parameter_range.endpoints(), shift)?;
        }
        return Ok(());
    }
    let Some(shifts) = shifts else {
        return Ok(());
    };
    for curve in curves {
        if let Some(&shift) = shifts.get(&curve.id) {
            shift_curve(curve, shift)?;
        }
    }
    for edge in edges {
        if let Some(shift) = edge.curve().and_then(|id| shifts.get(id).copied()) {
            if let Some(range) = edge.param_range() {
                edge.set_param_range(Some(shift_interval(range.get(), shift)?));
            }
        }
    }
    for use_curve in coedges
        .iter_mut()
        .filter_map(|coedge| coedge.use_curve.as_mut())
    {
        if let Some(&shift) = shifts.get(&use_curve.curve) {
            use_curve.parameter_range =
                shift_interval(use_curve.parameter_range.endpoints(), shift)?;
        }
    }
    Ok(())
}
