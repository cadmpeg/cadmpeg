// SPDX-License-Identifier: Apache-2.0
//! Models with polyline edge curves.

use super::{FixtureError, Stated};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;

/// The example cube with the curve of its first edge replaced by a polyline
/// from the edge start to the edge end through one offset midpoint.
///
/// The polyline parameters step by one from `base`.
pub fn polyline_cube(base: f64) -> Result<(CadIr, Vec<PolylineVertex>), FixtureError> {
    let mut ir = cadmpeg_ir::examples::unit_cube().stated("the example cube")?;
    let model = &mut ir.geometry;
    let edge = &model.edges[0];
    let curve = edge.carrier.curve().stated("an edge curve")?.clone();
    let position = |vertex: &cadmpeg_ir::ids::VertexId| -> Result<Point3, FixtureError> {
        let vertex = model
            .vertices
            .iter()
            .find(|v| &v.id == vertex)
            .stated("the fixture states the value")?;
        Ok(model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .stated("the fixture states the value")?
            .position()
            .get())
    };
    let start = position(edge.start().stated("the fixture states the value")?)?;
    let end = position(edge.end().stated("the fixture states the value")?)?;
    let middle = Point3::new(
        f64::midpoint(start.x, end.x) + 1.0,
        f64::midpoint(start.y, end.y),
        f64::midpoint(start.z, end.z) + 0.5,
    );
    let samples = vec![
        PolylineVertex {
            parameter: base,
            point: start,
        },
        PolylineVertex {
            parameter: base + 1.0,
            point: middle,
        },
        PolylineVertex {
            parameter: base + 2.0,
            point: end,
        },
    ];
    let geometry = PolylineCurve::new(
        PolylineSamples::Parameterized {
            vertices: samples
                .clone()
                .try_into()
                .stated("the fixture is admitted")?,
        },
        0.0,
    )
    .stated("the fixture is admitted")?;
    let carrier = model
        .curves
        .iter_mut()
        .find(|c| c.id == curve)
        .stated("the fixture states the value")?;
    carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(geometry));
    carrier.parameter_range = None;
    Ok((ir, samples))
}

/// [`polyline_cube`] with the polyline samples stated without parameters.
pub fn unparameterized_polyline_cube() -> Result<(CadIr, Vec<Point3>), FixtureError> {
    let (mut ir, samples) = polyline_cube(0.0)?;
    let points: Vec<Point3> = samples.iter().map(|sample| sample.point).collect();
    let geometry = PolylineCurve::new(
        PolylineSamples::Unparameterized {
            points: points
                .clone()
                .try_into()
                .stated("the fixture is admitted")?,
        },
        0.0,
    )
    .stated("the fixture is admitted")?;
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
            )
        })
        .stated("the fixture states the value")?;
    carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(geometry));
    Ok((ir, points))
}

/// The written transmit stream of [`polyline_cube`].
pub fn polyline_cube_stream(base: f64) -> Result<(Vec<u8>, Vec<PolylineVertex>), FixtureError> {
    let (ir, samples) = polyline_cube(base)?;
    let stream =
        crate::xt::encode::write_transmit_stream(&ir, &crate::test_support::mesh::profile())
            .stated("the fixture is admitted")?;
    Ok((stream, samples))
}
