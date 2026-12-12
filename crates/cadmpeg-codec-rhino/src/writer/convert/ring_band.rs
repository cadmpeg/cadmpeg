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
    exact::DOMAIN_END_SLACK, face_uses, loop_join_tolerance, runs_against_closed_edge,
    solved_surface, spline_ends, surface_image, CoedgePcurve, LoopTrims, PcurveForm,
};

/// What the ring directions and the face sense give for a torus face.
pub(super) enum RingBand {
    /// The face is not a torus face of two stated rings.
    NotRings,
    /// The directions of both rings along their coedges are not decided,
    /// and the rings do not lie at one `v`: the band between their stated
    /// `v` values is assumed.
    Assumed { rings: [String; 2] },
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
/// ring, and one ring whose direction is decided fixes which ring is which.
/// The upper ring moves by the whole periods of `v` that put it above the
/// lower ring by more than the slack of a written patch and at most one
/// period and that slack, so that two rings at one `v` bound the whole tube,
/// whatever their directions.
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
    let [ring_a, ring_b] = rings.as_slice() else {
        return Ok(RingBand::NotRings);
    };
    let slack = TAU * DOMAIN_END_SLACK;
    let lower_first = match (ring_a.3, ring_b.3) {
        (Some(above_a), Some(above_b)) if above_a == above_b => return Ok(RingBand::SameSide),
        (Some(true), _) | (_, Some(false)) => true,
        (Some(false), _) | (_, Some(true)) => false,
        (None, None) => {
            let gap = (ring_b.2 - ring_a.2).rem_euclid(TAU);
            if gap > slack && gap < TAU - slack {
                return Ok(RingBand::Assumed {
                    rings: [ring_a.1.to_owned(), ring_b.1.to_owned()],
                });
            }
            true
        }
    };
    let (lower, upper) = if lower_first {
        (ring_a, ring_b)
    } else {
        (ring_b, ring_a)
    };
    let rise = upper.2 - lower.2;
    let mut turns = (1.0 - rise / TAU).floor();
    if rise + turns * TAU <= slack {
        turns += 1.0;
    }
    Ok(RingBand::Upper {
        index: upper.0,
        turns,
    })
}
