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

use cadmpeg_ir::geometry::{periods, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::Sense;

use super::{loop_join_tolerance, solved_surface, spline_ends, CoedgePcurve, PcurveForm};

pub(super) enum RingBand {
    NotRings,
    Assumed { rings: [String; 2] },
    SameSide,
    Upper { index: usize, turns: f64 },
}

pub(super) fn ring_band(
    surface: &SurfaceGeometry,
    sense: Sense,
    pcurves: &[(String, Option<CoedgePcurve>)],
    loops: &[Range<usize>],
) -> RingBand {
    if !matches!(
        solved_surface(surface),
        Some(SolvedSurfaceGeometry::Torus(_))
    ) {
        return RingBand::NotRings;
    }
    let [first, second] = loops else {
        return RingBand::NotRings;
    };
    let tolerance = loop_join_tolerance(Some(TAU));
    let mut rings = Vec::with_capacity(2);
    for range in [first, second] {
        if range.len() != 1 {
            return RingBand::NotRings;
        }
        let index = range.start;
        let Some((
            coedge,
            Some(CoedgePcurve {
                form: PcurveForm::Stated(spline),
                directed,
                ..
            }),
        )) = pcurves.get(index)
        else {
            return RingBand::NotRings;
        };
        let [start, end] = spline_ends(spline);
        let travel = end[0] - start[0];
        if !cadmpeg_ir::scalar::is_full_turn(travel, tolerance)
            || spline
                .points()
                .any(|point| (point.y - start[1]).abs() > tolerance)
        {
            return RingBand::NotRings;
        }
        let above =
            directed.then(|| periods::band_above(0, travel > 0.0, sense == Sense::Reversed));
        rings.push((index, coedge.as_str(), start[1], above));
    }
    let [ring_a, ring_b] = rings.as_slice() else {
        return RingBand::NotRings;
    };
    let heights = [ring_a.2, ring_b.2];
    let above = [ring_a.3, ring_b.3];
    match periods::ring_band(heights, above, TAU, periods::RING_BAND_SLACK) {
        periods::RingBand::SameSide => RingBand::SameSide,
        periods::RingBand::Undecided => RingBand::Assumed {
            rings: [ring_a.1.to_owned(), ring_b.1.to_owned()],
        },
        periods::RingBand::Above { lower, turns } => RingBand::Upper {
            index: rings[1 - lower].0,
            turns,
        },
    }
}

/// Extends the `v` hull of a sphere face bounded by one latitude loop (with no
/// pole trim) to the enclosed pole (`+pi/2` or `-pi/2`).
pub(in crate::writer) fn sphere_cap_hull(
    surface: &SurfaceGeometry,
    sense: Sense,
    pcurves: &[(String, Option<CoedgePcurve>)],
    loops: &[Range<usize>],
) -> Option<([f64; 2], [f64; 2])> {
    if !matches!(
        solved_surface(surface),
        Some(SolvedSurfaceGeometry::Sphere(_))
    ) {
        return None;
    }
    let [only] = loops else {
        return None;
    };
    let mut travel = [0.0; 2];
    let mut u_span = [f64::INFINITY, f64::NEG_INFINITY];
    let mut v_span = [f64::INFINITY, f64::NEG_INFINITY];
    for index in only.clone() {
        let Some((
            _,
            Some(CoedgePcurve {
                form: PcurveForm::Stated(spline),
                directed: true,
                ..
            }),
        )) = pcurves.get(index)
        else {
            return None;
        };
        let [start, end] = spline_ends(spline);
        travel[0] += end[0] - start[0];
        travel[1] += end[1] - start[1];
        for point in spline.points() {
            u_span = [u_span[0].min(point.x), u_span[1].max(point.x)];
            v_span = [v_span[0].min(point.y), v_span[1].max(point.y)];
        }
    }
    let v = periods::sphere_pole_cap(
        travel,
        v_span,
        sense == Sense::Forward,
        periods::RING_BAND_SLACK,
    )?;
    (u_span[0] < u_span[1] && v[0] < v[1]).then_some((u_span, v))
}
