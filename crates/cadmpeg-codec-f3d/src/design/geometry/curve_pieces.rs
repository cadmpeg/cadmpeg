// SPDX-License-Identifier: Apache-2.0
//! The pieces into which points divide a sketch curve. A stored piece number
//! counts them along the curve.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    elliptical_arcs, point_distance, sketch_geometry_parameter_range, sketch_geometry_speed_bound,
    Point2,
};
use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::numeric::planar::line_projection_parameter;
use cadmpeg_ir::numeric::planar::segment::{directed_angle_parameter, point_chord_distance};
use cadmpeg_ir::scalar::PositiveLength;

use std::f64::consts::TAU;

pub(super) struct CurvePieces {
    pub(super) ranges: Vec<[f64; 2]>,
    pub(super) parameter_tolerance: f64,
    pub(super) periodic: bool,
    /// Whether the curve is a spline whose first and last point are one point.
    closed_spline: bool,
}

impl CurvePieces {
    pub(super) fn of(entity: &SketchEntity, cuts: &[Point2], tolerance: f64) -> Option<Self> {
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry {
            let parameter_tolerance = tolerance / radius.get().max(tolerance);
            let angles = node_angles(cuts, center.get(), parameter_tolerance);
            return Some(Self {
                ranges: circle_pieces(&angles, parameter_tolerance),
                parameter_tolerance,
                periodic: true,
                closed_spline: false,
            });
        }
        let range = sketch_geometry_parameter_range(&entity.geometry)?;
        let speed = sketch_geometry_speed_bound(&entity.geometry)?;
        let parameters = split_parameters(&entity.geometry, range, cuts, tolerance)?;
        Some(Self {
            ranges: windows(&parameters),
            parameter_tolerance: tolerance / speed.max(tolerance),
            periodic: false,
            closed_spline: is_closed_spline(&entity.geometry, tolerance),
        })
    }

    pub(super) fn numbered(&self, ordinal: u32, count: u32) -> Option<[f64; 2]> {
        numbered(&self.ranges, ordinal, count)
    }

    /// As [`Self::numbered`], for a closed spline that `count` nodes away from
    /// its ends divide. The first of its `count` pieces runs through the ends
    /// of its parameter range, and `ranges` has the two parts of this piece. A
    /// ring along this piece lists the parts as two entries. When two nodes
    /// divide the spline, the entries have the ordinals one and two, and the
    /// second is the part before the end of the range when `runs` holds for it.
    pub(super) fn numbered_through_ends(
        &self,
        ordinal: u32,
        count: u32,
        runs: impl FnOnce([f64; 2]) -> bool,
    ) -> Option<[f64; 2]> {
        let with_both_parts = count.checked_add(1)?;
        if !self.closed_spline || count < 2 || ordinal > count {
            return None;
        }
        if (ordinal, count) == (2, 2) {
            let part = numbered(&self.ranges, with_both_parts, with_both_parts)?;
            if runs(part) {
                return Some(part);
            }
        }
        numbered(&self.ranges, ordinal, with_both_parts)
    }
}

fn is_closed_spline(geometry: &SketchGeometry, tolerance: f64) -> bool {
    let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = geometry else {
        return false;
    };
    PlanarSpans::of_period(curve).is_some_and(|spans| {
        let [start, end] = spans.domain().map(|parameter| spans.point_at(parameter));
        point_distance(start, end) <= tolerance
    })
}

pub(super) fn numbered(pieces: &[[f64; 2]], ordinal: u32, count: u32) -> Option<[f64; 2]> {
    if usize::try_from(count).ok()? != pieces.len() {
        return None;
    }
    let index = usize::try_from(ordinal).ok()?.checked_sub(1)?;
    pieces.get(index).copied()
}

fn windows(parameters: &[f64]) -> Vec<[f64; 2]> {
    parameters
        .windows(2)
        .map(|pair| [pair[0], pair[1]])
        .collect()
}

pub(super) fn circle_pieces(angles: &[f64], tolerance: f64) -> Vec<[f64; 2]> {
    let (Some(&first), Some(&last)) = (angles.first(), angles.last()) else {
        return vec![[0.0, TAU]];
    };
    if angles.len() == 1 {
        return vec![[first, first + TAU]];
    }
    let mut pieces = windows(angles);
    if first <= tolerance {
        pieces.push([last, TAU]);
    } else {
        pieces.insert(0, [last, first + TAU]);
    }
    pieces
}

pub(super) fn circle_angles(
    nodes: &[Point2],
    center: Point2,
    radius: PositiveLength,
    tolerance: f64,
) -> Vec<f64> {
    let on_circle = nodes
        .iter()
        .filter(|point| (point_distance(**point, center) - radius.get()).abs() <= tolerance);
    node_angles(on_circle, center, tolerance / radius.get())
}

fn node_angles<'a>(
    nodes: impl IntoIterator<Item = &'a Point2>,
    center: Point2,
    tolerance: f64,
) -> Vec<f64> {
    let mut angles = nodes
        .into_iter()
        .map(|point| f64::rem_euclid((point.v - center.v).atan2(point.u - center.u), TAU))
        .collect::<Vec<_>>();
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|next, kept| *next - *kept <= tolerance);
    if let [first, .., last] = angles[..] {
        if first + TAU - last <= tolerance {
            angles.pop();
        }
    }
    angles
}

pub(super) fn split_parameters(
    geometry: &SketchGeometry,
    range: [f64; 2],
    nodes: &[Point2],
    tolerance: f64,
) -> Option<Vec<f64>> {
    if let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = geometry {
        return PlanarSpans::of_period(curve)?.split_parameters(range, nodes, tolerance);
    }
    let mut parameters = Vec::new();
    parameters.extend(range);
    match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            if point_distance(start.get(), end.get()) <= tolerance {
                return None;
            }
            for point in nodes {
                let parameter = line_projection_parameter(start.get(), end.get(), *point)?.get();
                if parameter > 0.0
                    && parameter < 1.0
                    && point_chord_distance(*point, (start.get(), end.get())) <= tolerance
                {
                    parameters.push(parameter);
                }
            }
        }
        SketchGeometry::Curve(PlanarCurve::Arc { center, radius, .. }) => {
            for point in nodes {
                if (point_distance(*point, center.get()) - radius.get()).abs() > tolerance {
                    continue;
                }
                let angle = (point.v - center.v).atan2(point.u - center.u);
                if let Some(parameter) = directed_angle_parameter(angle, range[0], range[1]) {
                    if parameter > 0.0 && parameter < 1.0 {
                        parameters.push(range[0] + parameter * (range[1] - range[0]));
                    }
                }
            }
        }
        SketchGeometry::Curve(curve @ PlanarCurve::Ellipse { .. }) => {
            parameters.extend(elliptical_arcs::node_angles(curve, range, nodes, tolerance));
        }
        _ => {}
    }
    parameters.sort_by(|left, right| {
        ((left - range[0]) / (range[1] - range[0]))
            .total_cmp(&((right - range[0]) / (range[1] - range[0])))
    });
    let parameter_tolerance = tolerance / sketch_geometry_speed_bound(geometry)?.max(tolerance);
    parameters.dedup_by(|left, right| (*left - *right).abs() <= parameter_tolerance);
    (parameters.len() >= 2).then_some(parameters)
}

#[cfg(test)]
mod tests;
