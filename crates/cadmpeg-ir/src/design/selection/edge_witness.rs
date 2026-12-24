// SPDX-License-Identifier: Apache-2.0
//! The witness of a picked edge.

use cadmpeg_core::decode::ResourceLimit;

use super::Witness;
use crate::eval::edge_sample::{edge_interval, middle};
use crate::geometry::{Curve, SolvedCurveGeometry};
use crate::math::Point3;
use crate::topology::Edge;
use crate::units::{FinitePoint3, UnitVector3};

impl Witness {
    /// The witness of `edge` on `curve`, with the positions of its two
    /// vertices: the point in the middle of the edge, and the tangent of the
    /// curve there, which runs toward increasing parameter. An edge without an
    /// interval on a line has its middle between its vertices, and such an
    /// edge on another curve has no point.
    pub fn of_edge(
        edge: &Edge,
        curve: Option<&Curve>,
        endpoints: Option<[FinitePoint3; 2]>,
    ) -> Result<Self, ResourceLimit> {
        let mut sample = None;
        if let Some((curve, carrier)) =
            curve.and_then(|curve| Some((curve, curve.geometry.solved()?)))
        {
            if let Some(interval) = edge_interval(edge, curve).filter(|[start, end]| start < end) {
                sample = middle(carrier, interval)?;
            }
            if let (None, Some(ends)) = (&sample, endpoints) {
                sample = between(carrier, ends)?;
            }
        }
        let (point, direction) = sample.unzip();
        Ok(Self {
            point,
            direction: direction.flatten(),
            endpoints,
            ..Self::default()
        })
    }
}

/// The point between two distinct points of a line, and the direction of the
/// line.
fn between(
    mut carrier: &SolvedCurveGeometry,
    [start, end]: [FinitePoint3; 2],
) -> Result<Option<(FinitePoint3, Option<UnitVector3>)>, ResourceLimit> {
    let placed = carrier;
    while let SolvedCurveGeometry::Transformed(curve) = carrier {
        carrier = curve.basis();
    }
    if start == end || !matches!(carrier, SolvedCurveGeometry::Line(_)) {
        return Ok(None);
    }
    let (start, end) = (start.get(), end.get());
    let Some(point) = FinitePoint3::new(Point3::new(
        start.x.midpoint(end.x),
        start.y.midpoint(end.y),
        start.z.midpoint(end.z),
    )) else {
        return Ok(None);
    };
    let direction = middle(placed, [0.0; 2])?.and_then(|(_, direction)| direction);
    Ok(Some((point, direction)))
}

#[cfg(test)]
mod tests;
