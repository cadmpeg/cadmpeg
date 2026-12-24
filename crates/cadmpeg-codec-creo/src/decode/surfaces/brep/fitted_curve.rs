// SPDX-License-Identifier: Apache-2.0
//! A spline through exact points of an intersection curve.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::{decode, finite_or_refusal};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;

use crate::decode::sweep::nurbs::interpolation_nurbs_curve;
use crate::vecmath::points_agree_within;

/// The first spline over the parameters 0 to 1, with one of the numbers of
/// `intervals`, that goes through the stored `samples` within
/// `sample_tolerance` and holds at the middle of each of its intervals.
///
/// `exact` sets the points of the curve at increasing parameters and gives its
/// derivatives at both ends. `holds` tells whether a point of the spline lies
/// on the curve.
pub(super) fn fitted_spline(
    ctx: &DecodeContext<'_>,
    intervals: &[u32],
    samples: &[(f64, [f64; 3])],
    sample_tolerance: f64,
    mut exact: impl FnMut(&[f64], &mut [[f64; 3]]) -> Result<Option<[[f64; 3]; 2]>, CodecError>,
    mut holds: impl FnMut(f64, [f64; 3]) -> Result<bool, CodecError>,
) -> Result<Option<NurbsCurve>, CodecError> {
    let point_at = |curve: &NurbsCurve, parameter: f64| -> Result<Option<[f64; 3]>, CodecError> {
        let point = finite_or_refusal(decode::nurbs_curve_point_at(ctx, curve, parameter))?;
        Ok(point.map(|point| point.get().into()))
    };
    'fits: for &intervals in intervals {
        let count = f64::from(intervals);
        let parameters: Vec<f64> = (0..=intervals)
            .map(|index| f64::from(index) / count)
            .collect();
        let mut points =
            ctx.alloc_filled(parameters.len(), [0.0; 3], "Creo intersection curve points")?;
        let Some(derivatives) = exact(&parameters, &mut points)? else {
            return Ok(None);
        };
        let Some(curve) = interpolation_nurbs_curve(ctx, &points, &parameters, derivatives)? else {
            return Ok(None);
        };
        for &(parameter, sample) in samples {
            let Some(point) = point_at(&curve, parameter)? else {
                continue 'fits;
            };
            if !points_agree_within(point, sample, sample_tolerance) {
                continue 'fits;
            }
        }
        for index in 0..intervals {
            let parameter = (f64::from(index) + 0.5) / count;
            let Some(point) = point_at(&curve, parameter)? else {
                continue 'fits;
            };
            if !holds(parameter, point)? {
                continue 'fits;
            }
        }
        return Ok(Some(curve));
    }
    Ok(None)
}
