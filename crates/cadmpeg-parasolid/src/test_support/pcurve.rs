// SPDX-License-Identifier: Apache-2.0
//! Models with parameter-space curve uses.

use super::{FixtureError, Stated};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PolarNurbsPole, PolarNurbsPoles,
    PolarPcurveNurbs,
};
use cadmpeg_ir::ids::PcurveId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{PcurveUse, Sense};

/// The example cube with a line pcurve use on its first coedge, with no
/// range. The line runs parallel to the coedge edge in the face plane,
/// `offset` millimetres across it, and its parameters 0 and 1 lie nearest
/// the edge start and end.
pub fn offset_line_pcurve_cube(offset: f64) -> Result<CadIr, FixtureError> {
    let mut ir = cadmpeg_ir::examples::unit_cube().stated("the example cube")?;
    let [start, end] = first_coedge_ends(&ir)?;
    let direction = Point2::new(end.u - start.u, end.v - start.v);
    let length = direction.u.hypot(direction.v);
    let across = Point2::new(-direction.v / length, direction.u / length);
    let origin = Point2::new(start.u + offset * across.u, start.v + offset * across.v);
    let id = PcurveId::mint("test:cube:pcurve#offset-line").stated("identity grammar")?;
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(origin, direction).stated("a line pcurve")?,
        ),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves = vec![PcurveUse {
        pcurve: id,
        isoparametric: None,
        parameter_range: None,
    }];
    Ok(ir)
}

/// The example cube with a line pcurve use on each coedge. Parameters 0 and 1 of
/// each line lie at the start and end of its edge, so the line of a reversed
/// coedge runs against it. Where `stated`, each use states its interval in the
/// direction of its coedge.
///
/// # Errors
///
/// Returns a [`FixtureError`] when a coedge states no such line.
pub fn edge_line_pcurves_cube(stated: bool) -> Result<CadIr, FixtureError> {
    let mut ir = cadmpeg_ir::examples::unit_cube().stated("the example cube")?;
    for index in 0..ir.geometry.coedges.len() {
        let [start, end] = coedge_ends(&ir, index)?;
        let id = PcurveId::mint(format!("test:cube:pcurve#edge-line-{index}"))
            .stated("identity grammar")?;
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(start, Point2::new(end.u - start.u, end.v - start.v))
                    .stated("a line pcurve")?,
            ),
            metadata: PcurveMetadata::default(),
        });
        let coedge = &mut ir.geometry.coedges[index];
        coedge.pcurves = vec![if stated {
            PcurveUse::over(id, [0.0, 1.0], coedge.sense == Sense::Reversed)
                .stated("a directed range")?
        } else {
            PcurveUse {
                pcurve: id,
                isoparametric: None,
                parameter_range: None,
            }
        }];
    }
    Ok(ir)
}

/// The example cube with a circle pcurve use on its first coedge, with no
/// range. The ends of the coedge edge lie on the circle as a diameter.
#[cfg(test)]
#[must_use]
pub fn diameter_circle_pcurve_cube() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube()
        .unwrap_or_else(|error| panic!("the example cube: {error:?}"));
    let [start, end] = first_coedge_ends(&ir).expect("the first coedge ends");
    let center = Point2::new(0.5 * (start.u + end.u), 0.5 * (start.v + end.v));
    let radius = 0.5 * (end.u - start.u).hypot(end.v - start.v);
    let id = PcurveId::mint("test:model:pcurve#circle")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::Circle(
            cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
                center,
                Point2::new(1.0, 0.0),
                Point2::new(0.0, 1.0),
                radius,
            )
            .unwrap_or_else(|error| panic!("a circle pcurve: {error:?}")),
        ),
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[0].pcurves = vec![PcurveUse {
        pcurve: id,
        isoparametric: None,
        parameter_range: None,
    }];
    ir
}

/// The example cube with a degree-one polar NURBS pcurve use, with no range,
/// on the first coedge whose edge ends have equal face `u` parameters within a
/// half turn of zero and distinct `v` parameters, and the index of that
/// coedge. The radial poles lie on the ray at angle `u` and the axial poles are
/// the end `v` parameters over the knots `[0, length]` of the edge interval,
/// so the pcurve runs along the edge in the face plane chart.
///
/// # Errors
///
/// Returns a [`FixtureError`] when no coedge of the cube has such an edge.
pub fn polar_ray_pcurve_cube() -> Result<(CadIr, usize), FixtureError> {
    let mut ir = cadmpeg_ir::examples::unit_cube().stated("the example cube")?;
    let mut along_v = None;
    for index in 0..ir.geometry.coedges.len() {
        let [start, end] = coedge_ends(&ir, index)?;
        if start.u == end.u && start.u.abs() < std::f64::consts::PI && start.v != end.v {
            along_v = Some((index, [start, end]));
            break;
        }
    }
    let (index, [start, end]) = along_v.stated("a coedge along the face v direction")?;
    let edge = &ir.geometry.coedges[index].edge;
    let length = ir
        .geometry
        .edges
        .iter()
        .find(|row| row.id == *edge)
        .and_then(cadmpeg_ir::topology::Edge::param_range)
        .stated("a bounded edge")?
        .get()[1];
    let ray = Point2::new(start.u.cos(), start.u.sin());
    let poles = [(1.0, start.v), (2.0, end.v)]
        .map(|(radius, axial)| PolarNurbsPole {
            radial: Point2::new(radius * ray.u, radius * ray.v),
            axial,
        })
        .to_vec();
    let nurbs = PolarPcurveNurbs::new(
        1,
        vec![0.0, 0.0, length, length],
        PolarNurbsPoles::from_lanes(poles, None).stated("a pole lane")?,
        false,
    )
    .stated("a polar NURBS pcurve")?;
    let id = PcurveId::mint("test:cube:pcurve#polar-ray").stated("identity grammar")?;
    ir.geometry.pcurves.push(Pcurve {
        id: id.clone(),
        geometry: PcurveGeometry::PolarNurbs { nurbs },
        metadata: PcurveMetadata::default(),
    });
    ir.geometry.coedges[index].pcurves = vec![PcurveUse {
        pcurve: id,
        isoparametric: None,
        parameter_range: None,
    }];
    Ok((ir, index))
}

/// The surface parameters of the start and end vertices of the first coedge
/// of `ir`, in edge order.
///
/// # Errors
///
/// Returns a [`FixtureError`] when the coedge does not lie on an analytic
/// face surface.
pub fn first_coedge_ends(ir: &CadIr) -> Result<[Point2; 2], FixtureError> {
    coedge_ends(ir, 0)
}

/// The surface parameters of the start and end vertices of coedge `index` of
/// `ir`, in edge order.
///
/// # Errors
///
/// Returns a [`FixtureError`] when the coedge does not lie on an analytic
/// face surface.
pub fn coedge_ends(ir: &CadIr, index: usize) -> Result<[Point2; 2], FixtureError> {
    let model = &ir.geometry;
    let coedge = &model.coedges[index];
    let edge = model
        .edges
        .iter()
        .find(|edge| edge.id == coedge.edge)
        .stated("the coedge edge")?;
    let surface = model
        .faces
        .iter()
        .find(|face| face.loops.contains(&coedge.owner_loop))
        .and_then(|face| {
            model
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
        })
        .stated("the face surface")?;
    let ends = edge.ends.as_ref().stated("the edge vertices")?;
    let parameters = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = model
            .vertices
            .iter()
            .find(|row| row.id == *vertex)
            .stated("the edge vertex")?;
        let point = model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .stated("the vertex point")?
            .position()
            .get();
        Ok::<_, FixtureError>(
            cadmpeg_ir::eval::analytic_surface_parameters(&surface.geometry, point)
                .stated("surface parameters")?
                .get(),
        )
    };
    Ok([parameters(&ends.start)?, parameters(&ends.end)?])
}
