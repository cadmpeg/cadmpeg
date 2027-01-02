// SPDX-License-Identifier: Apache-2.0
//! Elliptical arcs as edges of a sketch arrangement.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{Bend, PlanarSpans, Point2, ProfileGeometryWork, FULL_CIRCLE_SPAN_TOLERANCE};
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::numeric::planar::segment::directed_angle_parameter;
use cadmpeg_ir::scalar::covers_full_turn;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

const ELLIPSE_DEPARTURE_STEP: f64 = 1.0e-3;

/// How an arrangement takes the elliptical arcs of its sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::design) enum EllipticalArcs {
    /// As edges that bound faces.
    Edges,
    /// As curves outside the arrangement. Every edge is then a line, a circular
    /// arc or a spline.
    Outside,
}

impl EllipticalArcs {
    /// `Edges` where the sketch has no elliptical arc, so that one arrangement
    /// serves both.
    pub(in crate::design) fn within(
        self,
        sketch: &Sketch,
        entities: &[SketchEntity],
        work: &ProfileGeometryWork,
    ) -> Self {
        if self == Self::Outside && holds_arc(sketch, entities, work) {
            Self::Outside
        } else {
            Self::Edges
        }
    }
}

pub(super) fn holds_arc(
    sketch: &Sketch,
    entities: &[SketchEntity],
    work: &ProfileGeometryWork,
) -> bool {
    work.sketch_members(sketch, entities)
        .into_iter()
        .any(|entity| !entity.construction && arc_range(&entity.geometry).is_some())
}

/// The parameters of the start and the end of an elliptical arc. `None` for
/// every other curve, which includes a full ellipse and an arc of a full turn.
pub(super) fn arc_range(geometry: &SketchGeometry) -> Option<[f64; 2]> {
    let SketchGeometry::Curve(PlanarCurve::Ellipse {
        range: Some(range), ..
    }) = geometry
    else {
        return None;
    };
    let range = range.map(Angle::get);
    let sweep = (range[1] - range[0]).abs();
    (sweep > 0.0 && !covers_full_turn(sweep, FULL_CIRCLE_SPAN_TOLERANCE)).then_some(range)
}

/// The part of an ellipse between two of its angles. The parameter of the
/// spans is not the angle.
pub(super) fn spans(curve: &PlanarCurve, range: [f64; 2]) -> Option<PlanarSpans> {
    let PlanarCurve::Ellipse { center, .. } = curve else {
        return None;
    };
    PlanarSpans::of_ellipse(center.get(), range, |angle| {
        curve
            .conic_point(angle)
            .map_or(Point2::new(f64::NAN, f64::NAN), Point2::from)
    })
}

/// The angles between the ends of `range` at which the ellipse passes within
/// `tolerance` of a node.
pub(super) fn node_angles(
    curve: &PlanarCurve,
    range: [f64; 2],
    nodes: &[Point2],
    tolerance: f64,
) -> Vec<f64> {
    let PlanarCurve::Ellipse {
        center,
        major,
        radii,
        ..
    } = curve
    else {
        return Vec::new();
    };
    let radii = radii.map(PositiveLength::get);
    nodes
        .iter()
        .filter_map(|node| ellipse::parameter(*node, center.get(), major.get(), radii, tolerance))
        .filter_map(|angle| directed_angle_parameter(angle, range[0], range[1]))
        .filter(|parameter| *parameter > 0.0 && *parameter < 1.0)
        .map(|parameter| range[0] + parameter * (range[1] - range[0]))
        .collect()
}

/// The direction, as an angle, and the bend with which a walk along an ellipse
/// leaves its point at the angle `at`.
pub(super) fn departure(
    [axis_u, axis_v]: [f64; 2],
    radii: [PositiveLength; 2],
    at: f64,
    counterclockwise: bool,
) -> (f64, Bend) {
    let turn = if counterclockwise { 1.0 } else { -1.0 };
    let (sin, cos) = at.portable_sin_cos();
    let [along, across] = radii.map(PositiveLength::get);
    let speed = ellipse::speed([along, across], at + turn * ELLIPSE_DEPARTURE_STEP);
    let (x, y) = (-turn * along * sin, turn * across * cos);
    (
        (x * axis_v + y * axis_u).portable_atan2(x * axis_u - y * axis_v),
        Bend::Curvature(turn * along * across / speed.powi(3)),
    )
}

#[cfg(test)]
mod tests;
