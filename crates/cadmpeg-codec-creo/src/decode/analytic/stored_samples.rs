// SPDX-License-Identifier: Apache-2.0
//! Model points of the samples that an edge stores in the charts of its faces.

use cadmpeg_core::{decode::DecodeContext, CodecError};
use cadmpeg_ir::eval::{decode, finite_or_refusal};
use cadmpeg_ir::geometry::SurfaceGeometry;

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
