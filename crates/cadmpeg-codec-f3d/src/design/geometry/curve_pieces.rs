// SPDX-License-Identifier: Apache-2.0
//! The pieces into which points divide a sketch curve. A stored piece number
//! counts them along the curve.

use super::{point_distance, sketch_geometry_parameter_range, sketch_geometry_speed_bound, Point2};
use crate::design::sketches::{SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::math::planar::line_projection_parameter;
use cadmpeg_ir::math::planar::segment::{directed_angle_parameter, point_chord_distance};
use cadmpeg_ir::scalar::PositiveLength;

use std::f64::consts::TAU;

/// The pieces of one curve, in the order of their numbers.
pub(super) struct CurvePieces {
    pub(super) ranges: Vec<[f64; 2]>,
    pub(super) parameter_tolerance: f64,
    /// The parameter is an angle modulo a full turn.
    pub(super) periodic: bool,
}

impl CurvePieces {
    /// The pieces into which `cuts` divide `entity`. Every cut counts on a
    /// circle, and those within `tolerance` of any other curve.
    pub(super) fn of(entity: &SketchEntity, cuts: &[Point2], tolerance: f64) -> Option<Self> {
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = entity.geometry {
            let parameter_tolerance = tolerance / radius.get().max(tolerance);
            let angles = node_angles(cuts, center.get(), parameter_tolerance);
            return Some(Self {
                ranges: circle_pieces(&angles, parameter_tolerance),
                parameter_tolerance,
                periodic: true,
            });
        }
        let range = sketch_geometry_parameter_range(&entity.geometry)?;
        let speed = sketch_geometry_speed_bound(&entity.geometry, range)?;
        let parameters = split_parameters(&entity.geometry, range, cuts, tolerance)?;
        Some(Self {
            ranges: windows(&parameters),
            parameter_tolerance: tolerance / speed.max(tolerance),
            periodic: false,
        })
    }

    pub(super) fn numbered(&self, ordinal: u32, count: u32) -> Option<[f64; 2]> {
        numbered(&self.ranges, ordinal, count)
    }
}

/// Piece `ordinal`, counted from 1, when there are `count` pieces.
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

/// The pieces into which nodes at the ascending `angles` divide a circle. The
/// first piece holds angle zero, or starts there.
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

/// The ascending angles, in `0..TAU`, of the nodes on a circle.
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
        .map(|point| {
            (point.v - center.v)
                .atan2(point.u - center.u)
                .rem_euclid(TAU)
        })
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

/// The parameters at which the nodes on a curve divide the interval `range`,
/// with the ends of the interval, in the direction of the interval.
pub(super) fn split_parameters(
    geometry: &SketchGeometry,
    range: [f64; 2],
    nodes: &[Point2],
    tolerance: f64,
) -> Option<Vec<f64>> {
    if let SketchGeometry::Curve(PlanarCurve::Nurbs(curve)) = geometry {
        return PlanarSpans::build(curve)?.split_parameters(range, nodes, tolerance);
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
        _ => {}
    }
    parameters.sort_by(|left, right| {
        ((left - range[0]) / (range[1] - range[0]))
            .total_cmp(&((right - range[0]) / (range[1] - range[0])))
    });
    let parameter_tolerance =
        tolerance / sketch_geometry_speed_bound(geometry, range)?.max(tolerance);
    parameters.dedup_by(|left, right| (*left - *right).abs() <= parameter_tolerance);
    (parameters.len() >= 2).then_some(parameters)
}

#[cfg(test)]
mod tests;
