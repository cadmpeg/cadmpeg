// SPDX-License-Identifier: Apache-2.0
//! Model points of the samples that an edge stores in the charts of its faces.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::{decode, finite_or_refusal};
use cadmpeg_ir::geometry::SurfaceGeometry;

use crate::curve::TwoChartPcurveSamples;

/// The relative precision of a stored sample.
pub(in crate::decode) const EPS_STORED_SAMPLE: f64 = 1.0e-5;

/// The model point at a stored chart parameter, or `None` where the surface
/// has no finite point.
pub(in crate::decode) fn chart_point(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    [u, v]: [f64; 2],
) -> Result<Option<[f64; 3]>, CodecError> {
    let point = finite_or_refusal(decode::surface_point(ctx, surface, u, v))?;
    Ok(point.map(|point| point.get().into()))
}

/// The model points that the charts of the two faces of an edge give to one
/// stored sample, or `None` where a chart has no finite point.
pub(in crate::decode) fn paired_points(
    ctx: &DecodeContext<'_>,
    surfaces: [&SurfaceGeometry; 2],
    sample: [[f64; 2]; 2],
) -> Result<Option<[[f64; 3]; 2]>, CodecError> {
    let Some(first) = chart_point(ctx, surfaces[0], sample[0])? else {
        return Ok(None);
    };
    let second = chart_point(ctx, surfaces[1], sample[1])?;
    Ok(second.map(|second| [first, second]))
}

/// The model points of the stored samples of an edge, or `None` where a sample
/// has no point. `reconciled` gives the one point for the points that the two
/// charts give to the sample with this index.
pub(in crate::decode) fn record_points(
    ctx: &DecodeContext<'_>,
    record: &TwoChartPcurveSamples,
    surfaces: [&SurfaceGeometry; 2],
    reconciled: impl Fn(usize, [[f64; 3]; 2]) -> Option<[f64; 3]>,
) -> Result<Option<Vec<[f64; 3]>>, CodecError> {
    let mut points = ctx.alloc_filled(
        record.samples.len(),
        [0.0; 3],
        "Creo stored edge sample points",
    )?;
    for (index, (sample, target)) in record.samples.iter().zip(&mut points).enumerate() {
        let Some(point) =
            paired_points(ctx, surfaces, *sample)?.and_then(|pair| reconciled(index, pair))
        else {
            return Ok(None);
        };
        *target = point;
    }
    Ok(Some(points))
}
