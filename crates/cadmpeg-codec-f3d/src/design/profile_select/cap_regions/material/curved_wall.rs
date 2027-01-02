// SPDX-License-Identifier: Apache-2.0
//! Side walls that are no plane and no circular cylinder.
//!
//! A surface that consists of lines along the Sketch normal has one section
//! with each plane parallel to the Sketch. An edge on it projects onto this
//! section.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::history_records::HistoricalFaceSurface;
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::numeric::planar::segment::PlanarSegment;
use cadmpeg_ir::scalar::{FinitePoint3, NonZeroReal};
use std::f64::consts::TAU;

use super::{distance, parallel_vectors, PlaneFrame};

/// The relative difference up to which the weights of two pole rows count as
/// proportional.
const PROPORTIONAL_WEIGHTS: f64 = 1.0e-9;

/// The section of a side wall with the plane of the Sketch.
pub(super) struct Section(PlanarSpans);

impl Section {
    /// `None` when the surface is no spline surface and no elliptical cylinder
    /// along the Sketch normal.
    pub(super) fn of(
        surface: &HistoricalFaceSurface,
        frame: &PlaneFrame,
        tolerance: f64,
    ) -> Option<Self> {
        match surface {
            HistoricalFaceSurface::Nurbs(surface) => spline_section(surface, frame, tolerance),
            HistoricalFaceSurface::Cone(cone) => elliptical_section(cone, frame),
            _ => None,
        }
        .map(Self)
    }

    pub(super) fn passes(&self, point: Point2, tolerance: f64) -> bool {
        let Self(spans) = self;
        spans.passes(spans.domain(), point, tolerance)
    }

    /// The chords along the section between the projected ends of an edge, each
    /// off the section by at most `tolerance`. `None` when the ends leave more
    /// than one way, of which `interior` does not show one, or when more than
    /// `limit` chords are needed.
    pub(super) fn chords_between(
        &self,
        [start, end]: [Point2; 2],
        interior: Option<Point2>,
        tolerance: f64,
        limit: usize,
    ) -> Option<Vec<PlanarSegment>> {
        let Self(spans) = self;
        let mut ways = self.ways_between([start, end], tolerance)?;
        if ways.len() > 1 {
            let interior = interior?;
            ways.retain(|way| {
                way.iter()
                    .any(|part| spans.passes(*part, interior, tolerance))
            });
        }
        let [way] = ways.as_slice() else {
            return None;
        };
        let mut along = Vec::new();
        for part in way {
            let left = limit.checked_sub(along.len())?;
            along.extend(chords(spans, Some(*part), tolerance, left)?);
        }
        Some(along)
    }

    /// The ways along the section from one point to another, each as the
    /// parameter intervals that it holds. A closed section has two, and its whole
    /// turn from a point to itself.
    fn ways_between(
        &self,
        [start, end]: [Point2; 2],
        tolerance: f64,
    ) -> Option<Vec<Vec<[f64; 2]>>> {
        let Self(spans) = self;
        let meet = |a: Point2, b: Point2| distance(a, b) <= tolerance;
        let domain = spans.domain();
        let [first, last] = domain.map(|parameter| spans.point_at(parameter));
        let is_closed = meet(first, last);
        if meet(start, end) {
            return (is_closed && spans.passes(domain, start, tolerance))
                .then(|| vec![vec![domain]]);
        }
        let joins = |from: f64, to: f64| {
            let [a, b] = [from, to].map(|parameter| spans.point_at(parameter));
            (meet(a, start) && meet(b, end)) || (meet(a, end) && meet(b, start))
        };
        let parameters = spans.split_parameters(domain, &[start, end], tolerance)?;
        let mut ways = parameters
            .windows(2)
            .filter(|part| joins(part[0], part[1]))
            .map(|part| vec![[part[0], part[1]]])
            .collect::<Vec<_>>();
        if let (true, [low, from, to, high]) = (is_closed, parameters.as_slice()) {
            if joins(*from, *to) {
                ways.push(vec![[*low, *from], [*to, *high]]);
            }
        }
        Some(ways)
    }
}

pub(super) fn box_corners(low: Point3, high: Point3) -> Vec<Point3> {
    let mut corners = Vec::with_capacity(8);
    for x in [low.x, high.x] {
        for y in [low.y, high.y] {
            for z in [low.z, high.z] {
                corners.push(Point3::new(x, y, z));
            }
        }
    }
    corners
}

/// Points whose convex hull holds a surface. `None` for a surface without an
/// end and for a spline surface with a weight that is not positive.
pub(super) fn surface_hull(surface: &HistoricalFaceSurface) -> Option<Vec<Point3>> {
    let around = |center: Point3, reach: f64| {
        let corner = |reach: f64| Point3::new(center.x + reach, center.y + reach, center.z + reach);
        box_corners(corner(-reach), corner(reach))
    };
    match surface {
        HistoricalFaceSurface::Nurbs(surface) => {
            let weights = surface.pole_weights().unwrap_or_default();
            weights
                .iter()
                .all(|weight| weight.get() > 0.0)
                .then(|| surface.poles().into_iter().map(FinitePoint3::get).collect())
        }
        HistoricalFaceSurface::Sphere(sphere) => {
            Some(around(sphere.center().get(), sphere.radius().get().abs()))
        }
        HistoricalFaceSurface::Torus(torus) => Some(around(
            torus.center().get(),
            torus.major_radius().get() + torus.minor_radius().get().abs(),
        )),
        HistoricalFaceSurface::Plane(_)
        | HistoricalFaceSurface::Cylinder(_)
        | HistoricalFaceSurface::Cone(_) => None,
    }
}

/// The chords along an arc, each off it by at most `tolerance`.
pub(super) fn arc_chords(
    arc: &PlanarSegment,
    tolerance: f64,
    limit: usize,
) -> Option<Vec<PlanarSegment>> {
    chords(&PlanarSpans::of_segment(arc)?, None, tolerance, limit)
}

fn chords(
    spans: &PlanarSpans,
    range: Option<[f64; 2]>,
    tolerance: f64,
    limit: usize,
) -> Option<Vec<PlanarSegment>> {
    let chords = spans.chords(range, tolerance, limit)?;
    (!chords.is_empty()).then(|| {
        chords
            .into_iter()
            .map(|((start, end), _)| PlanarSegment::Line { start, end })
            .collect()
    })
}

fn elliptical_section(cone: &ConeSurface, frame: &PlaneFrame) -> Option<PlanarSpans> {
    let axis = *cone.frame().axis().as_raw();
    if cone.half_angle().get() != 0.0 || !parallel_vectors(axis, frame.normal) {
        return None;
    }
    let center = frame.project(cone.origin().get());
    let major = *cone.frame().reference().as_raw();
    let minor = axis.cross(major);
    let radius = cone.radius().get();
    let minor_radius = radius * cone.ratio().get();
    PlanarSpans::of_ellipse(center, [0.0, TAU], |angle| {
        let [[along, across], _] = ellipse::offsets([radius, minor_radius], angle);
        Point2::new(
            center.u + along * major.dot(frame.u) + across * minor.dot(frame.u),
            center.v + along * major.dot(frame.v) + across * minor.dot(frame.v),
        )
    })
}

/// The poles of a spline surface in rows that the surface can take together.
struct PoleRows<'a> {
    surface: &'a NurbsSurface,
    frame: &'a PlaneFrame,
    /// Whether a row runs along the second parameter.
    is_along_v: bool,
}

impl PoleRows<'_> {
    /// The number of rows and of poles in a row.
    fn counts(&self) -> [usize; 2] {
        let counts = [self.surface.u_count(), self.surface.v_count()];
        if self.is_along_v {
            counts
        } else {
            [counts[1], counts[0]]
        }
    }

    /// The projection of a pole, and its weight.
    fn pole(&self, row: usize, at: usize) -> Option<(Point2, f64)> {
        let (u, v) = if self.is_along_v {
            (row, at)
        } else {
            (at, row)
        };
        let weight = self.surface.weight(u, v).map_or(1.0, NonZeroReal::get);
        let pole = self.frame.project(self.surface.pole(u, v)?.get());
        Some((pole, weight))
    }

    /// One pole for each row, when the poles of each row project onto one point
    /// and the weights of all rows are proportional.
    fn projected(&self, tolerance: f64) -> Option<(Vec<Point2>, Vec<f64>)> {
        let [rows, length] = self.counts();
        let along = (0..length)
            .map(|at| self.pole(0, at).map(|(_, weight)| weight))
            .collect::<Option<Vec<_>>>()?;
        let first = *along.first()?;
        let mut points = Vec::with_capacity(rows);
        let mut weights = Vec::with_capacity(rows);
        for row in 0..rows {
            let (point, weight) = self.pole(row, 0)?;
            for (at, along) in along.iter().enumerate() {
                let (other, other_weight) = self.pole(row, at)?;
                let [left, right] = [other_weight * first, weight * along];
                if distance(point, other) > tolerance
                    || (left - right).abs() > PROPORTIONAL_WEIGHTS * right.abs()
                {
                    return None;
                }
            }
            points.push(point);
            weights.push(weight);
        }
        Some((points, weights))
    }
}

fn spline_section(
    surface: &NurbsSurface,
    frame: &PlaneFrame,
    tolerance: f64,
) -> Option<PlanarSpans> {
    [true, false].into_iter().find_map(|is_along_v| {
        let rows = PoleRows {
            surface,
            frame,
            is_along_v,
        };
        let (points, weights) = rows.projected(tolerance)?;
        let (degree, knots, periodic) = if is_along_v {
            (surface.u_degree(), surface.u_knots(), surface.u_periodic())
        } else {
            (surface.v_degree(), surface.v_knots(), surface.v_periodic())
        };
        let section =
            PcurveNurbs::from_lanes(degree, knots.to_vec(), points, Some(weights), periodic);
        PlanarSpans::of_period(&section.ok()?)
    })
}

#[cfg(test)]
mod tests;
