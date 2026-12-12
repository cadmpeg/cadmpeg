// SPDX-License-Identifier: Apache-2.0
//! The tube band of a torus face whose two loops are stated rings about the
//! axis (spec §15.3).
//!
//! Two rings about the axis bound two bands of the tube, and the
//! stated `v` values alone do not tell which band is the face. The face
//! lies to the left of each ring in `(u, v)` where its sense is forward, and
//! to the right where it is reversed.

use std::f64::consts::TAU;
use std::ops::Range;

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::Sense;

use super::{
    face_uses, loop_join_tolerance, runs_against_closed_edge, solved_surface, spline_ends,
    surface_image, CoedgePcurve, LoopTrims, PcurveForm,
};

/// What the ring directions and the face sense give for a torus face.
pub(super) enum RingBand {
    /// The face is not a torus face of two stated rings.
    NotRings,
    /// The direction of the ring `ring` along its coedge is not decided:
    /// the band between the stated `v` values of the rings is assumed.
    Assumed { ring: String },
    /// Both rings put the face on the same side of them, so no band of the
    /// torus is the face.
    SameSide,
    /// The face is the band above the lower ring: the trim at `index`, the
    /// upper ring, moves by `turns` whole periods of `v`.
    Upper { index: usize, turns: f64 },
}

/// The band of a torus face, not under a placement, whose boundary is two
/// loops of one trim each, where each trim is a stated pcurve at one `v`
/// that runs one period of `u`. A ring has the face toward increasing `v`
/// where it runs toward increasing `u` along its coedge on a forward face,
/// or toward decreasing `u` on a reversed face; that ring is the lower
/// ring. The upper ring moves by the whole periods of `v` that put it above
/// the lower ring by more than zero and at most one period, so that two
/// rings at one `v` bound the whole tube.
pub(super) fn ring_band(
    ctx: &DecodeContext<'_>,
    surface: &SurfaceGeometry,
    sense: Sense,
    trims: &LoopTrims<'_, '_>,
    loops: &[Range<usize>],
) -> Result<RingBand, ResourceLimit> {
    if !matches!(
        solved_surface(surface),
        Some(SolvedSurfaceGeometry::Torus(_))
    ) {
        return Ok(RingBand::NotRings);
    }
    let [first, second] = loops else {
        return Ok(RingBand::NotRings);
    };
    let tolerance = loop_join_tolerance(Some(TAU));
    let image = |uv: [f64; 2]| surface_image(ctx, surface, uv);
    let mut rings = Vec::with_capacity(2);
    for range in [first, second] {
        if range.len() != 1 {
            return Ok(RingBand::NotRings);
        }
        let index = range.start;
        let (Some(coedge), Some((_, Some(pcurve)))) =
            (trims.coedges.get(index), trims.pcurves.get(index))
        else {
            return Ok(RingBand::NotRings);
        };
        let CoedgePcurve {
            form: PcurveForm::Stated(spline),
            ..
        } = pcurve
        else {
            return Ok(RingBand::NotRings);
        };
        let [start, end] = spline_ends(spline);
        let travel = end[0] - start[0];
        if (travel.abs() - TAU).abs() > tolerance
            || spline
                .points()
                .iter()
                .any(|point| (point.y - start[1]).abs() > tolerance)
        {
            return Ok(RingBand::NotRings);
        }
        let free = face_uses(coedge, trims.surface, trims.records)
            .iter()
            .all(|(use_, _)| use_.parameter_range.is_none());
        let against = if free {
            let Some(edge) = trims.edges.get(coedge.edge.as_str()) else {
                return Ok(RingBand::NotRings);
            };
            runs_against_closed_edge(ctx, spline, coedge.sense, edge, trims.curves, &image)?
        } else {
            Some(false)
        };
        let above = against.map(|against| ((travel > 0.0) != against) == (sense == Sense::Forward));
        rings.push((index, coedge.id.as_str(), start[1], above));
    }
    if let Some((_, ring, _, _)) = rings.iter().find(|(_, _, _, above)| above.is_none()) {
        return Ok(RingBand::Assumed {
            ring: (*ring).to_owned(),
        });
    }
    let [(index_a, _, v_a, Some(above_a)), (index_b, _, v_b, Some(above_b))] = rings.as_slice()
    else {
        return Ok(RingBand::NotRings);
    };
    if above_a == above_b {
        return Ok(RingBand::SameSide);
    }
    let ((_, lower), (upper_index, upper)) = if *above_a {
        ((*index_a, *v_a), (*index_b, *v_b))
    } else {
        ((*index_b, *v_b), (*index_a, *v_a))
    };
    let rise = upper - lower;
    let mut turns = (1.0 - rise / TAU).floor();
    if rise + turns * TAU <= tolerance {
        turns += 1.0;
    }
    Ok(RingBand::Upper {
        index: upper_index,
        turns,
    })
}
