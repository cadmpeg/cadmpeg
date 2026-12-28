// SPDX-License-Identifier: Apache-2.0
//! Retain conservative geometry envelopes for transition certificates.

use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::AsmHistoricalEnvelope;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteVector;
use std::f64::consts::{PI, TAU};
use std::hash::Hash;

mod torus_patch;

fn index<'a, K: Eq + Hash + 'a, V: 'a>(
    rows: impl Iterator<Item = (&'a K, &'a V)>,
) -> FastMap<&'a K, Option<&'a V>> {
    let mut result = FastMap::default();
    cadmpeg_core::decode::extend_unique(&mut result, rows);
    result
}

fn coordinates(point: Point3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

fn envelope(
    entity: i64,
    points: impl IntoIterator<Item = Point3>,
) -> Option<AsmHistoricalEnvelope> {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in points {
        for (index, value) in coordinates(point).into_iter().enumerate() {
            if !value.is_finite() {
                return None;
            }
            low[index] = low[index].min(value);
            high[index] = high[index].max(value);
        }
    }
    low.iter()
        .zip(high)
        .all(|(low, high)| *low <= high)
        .then_some(AsmHistoricalEnvelope {
            entity,
            boundary: Vec::new(),
            low: Point3::new(low[0], low[1], low[2]),
            high: Point3::new(high[0], high[1], high[2]),
        })
}

fn ends(bounds: &AsmHistoricalEnvelope) -> [Point3; 2] {
    [bounds.low, bounds.high]
}

fn conic_points(
    center: Point3,
    mut u: Vector3,
    mut v: Vector3,
    mut range: [f64; 2],
    hyperbolic: bool,
) -> Vec<Point3> {
    if !hyperbolic {
        let [low, high] = range;
        if high - low >= TAU
            || (low + TAU).to_bits() == low.to_bits()
            || (high - TAU).to_bits() == high.to_bits()
        {
            let radius = Vector3::new(u.x.hypot(v.x), u.y.hypot(v.y), u.z.hypot(v.z));
            return vec![
                center.translated(radius, -1.0),
                center.translated(radius, 1.0),
            ];
        }
        let (sine, cosine) = low.sin_cos();
        (u, v) = (
            u.scale(cosine) + v.scale(sine),
            v.scale(cosine) - u.scale(sine),
        );
        range = [0.0, high - low];
    }
    let [low, high] = range;
    let mut parameters = vec![low, high];
    for (a, b) in [u.x, u.y, u.z].into_iter().zip([v.x, v.y, v.z]) {
        if hyperbolic {
            if a != 0.0 && (b / a).abs() < 1.0 {
                let t = (-b / a).atanh();
                if low < t && t < high {
                    parameters.push(t);
                }
            }
        } else {
            let t = b.atan2(a);
            for angle in [t, t + PI] {
                let first = low + (angle - low).rem_euclid(TAU);
                if first <= high {
                    parameters.push(first);
                }
            }
        }
    }
    parameters
        .into_iter()
        .map(|t| {
            let (a, b) = if hyperbolic {
                (t.cosh(), t.sinh())
            } else {
                (t.cos(), t.sin())
            };
            center.translated(u.scale(a) + v.scale(b), 1.0)
        })
        .collect()
}

type Curves<'a> = FastMap<&'a CurveId, Option<&'a Curve>>;
type NurbsBounds = FastMap<CurveId, Option<AsmHistoricalEnvelope>>;

fn edge_envelope(
    edge: &cadmpeg_ir::topology::Edge,
    curves: &Curves<'_>,
    nurbs_bounds: &mut NurbsBounds,
    endpoints: Option<[Point3; 2]>,
) -> Option<AsmHistoricalEnvelope> {
    let entity = super::body_closures::stable_ref(edge.id.as_str())?;
    let range = edge.param_range().map(FiniteVector::get);
    let mut points = curve_points(edge.curve()?, range, curves, nurbs_bounds, endpoints)?;
    points.extend(endpoints.into_iter().flatten());
    envelope(entity, points)
}

/// Points whose box holds a curve over `range`. A line without a range goes
/// through `endpoints`.
fn curve_points(
    curve: &CurveId,
    range: Option<[f64; 2]>,
    curves: &Curves<'_>,
    nurbs_bounds: &mut NurbsBounds,
    endpoints: Option<[Point3; 2]>,
) -> Option<Vec<Point3>> {
    let curve = curves.get(curve)?.as_ref()?;
    let CurveGeometry::Solved(geometry) = &curve.geometry else {
        return None;
    };
    Some(match geometry {
        SolvedCurveGeometry::Line(line) => match range {
            Some(range) => range
                .map(|t| {
                    line.origin()
                        .get()
                        .translated(*line.direction().as_raw(), t)
                })
                .to_vec(),
            None => endpoints?.to_vec(),
        },
        SolvedCurveGeometry::Circle(circle) => {
            let u = circle
                .frame()
                .reference()
                .as_raw()
                .scale(circle.radius().get());
            let v = circle.frame().axis().as_raw().cross(u);
            conic_points(
                circle.center().get(),
                u,
                v,
                range.unwrap_or([0.0, TAU]),
                false,
            )
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let reference = *ellipse.frame().reference().as_raw();
            let u = reference.scale(ellipse.major_radius().get());
            let v = ellipse
                .frame()
                .axis()
                .as_raw()
                .cross(reference)
                .scale(ellipse.minor_radius().get());
            conic_points(
                ellipse.center().get(),
                u,
                v,
                range.unwrap_or([0.0, TAU]),
                false,
            )
        }
        SolvedCurveGeometry::Hyperbola(hyperbola) => {
            let reference = *hyperbola.frame().reference().as_raw();
            let u = reference.scale(hyperbola.major_radius().get());
            let v = hyperbola
                .frame()
                .axis()
                .as_raw()
                .cross(reference)
                .scale(hyperbola.minor_radius().get());
            conic_points(hyperbola.center().get(), u, v, range?, true)
        }
        SolvedCurveGeometry::Nurbs(nurbs) => {
            if !nurbs.periodic() {
                let range = range?;
                let knots = nurbs.knots().as_slice();
                let low = *knots.get(usize::try_from(nurbs.degree()).ok()?)?;
                let high = *knots.get(nurbs.pole_count())?;
                if range[0] < low || range[1] > high {
                    return None;
                }
            }
            let bounds = nurbs_bounds
                .entry(curve.id.clone())
                .or_insert_with(|| {
                    if nurbs
                        .weights()
                        .is_some_and(|weights| weights.iter().any(|w| w.get() <= 0.0))
                    {
                        return None;
                    }
                    envelope(0, nurbs.control_points().into_iter().map(FinitePoint3::get))
                })
                .as_ref()?;
            ends(bounds).to_vec()
        }
        _ => return None,
    })
}

fn cone_envelope(
    mut bounds: AsmHistoricalEnvelope,
    cone: &cadmpeg_ir::geometry::analytic::ConeSurface,
) -> Option<AsmHistoricalEnvelope> {
    let slope = cone.half_angle().get().tan();
    if slope == 0.0 || !slope.is_finite() {
        return None;
    }
    let axis = *cone.frame().axis().as_raw();
    let apex = cone
        .origin()
        .get()
        .translated(axis, -cone.radius().get() / slope);
    let [u, v] = cone.frame().axis().derived_basis().map(Vector3::from);
    let excludes_apex = [u, v].into_iter().any(|radial| {
        let values: Vec<_> = [bounds.low.x, bounds.high.x]
            .into_iter()
            .flat_map(|x| {
                [bounds.low.y, bounds.high.y]
                    .into_iter()
                    .flat_map(move |y| {
                        [bounds.low.z, bounds.high.z]
                            .into_iter()
                            .map(move |z| Point3::new(x, y, z).vector_from(apex).dot(radial))
                    })
            })
            .collect();
        values.iter().all(|value| *value < 0.0) || values.iter().all(|value| *value > 0.0)
    });
    if !excludes_apex {
        bounds = envelope(bounds.entity, [bounds.low, bounds.high, apex])?;
    }
    Some(bounds)
}

/// The box of a whole torus. Along a unit vector `e` its center circle reaches
/// the major radius times the length of the part of `e` across the axis, and
/// the tube reaches the minor radius further.
fn torus_box(torus: &cadmpeg_ir::geometry::analytic::TorusSurface) -> [Point3; 2] {
    let axis = *torus.frame().axis().as_raw();
    let reach = [axis.x, axis.y, axis.z].map(|along| {
        torus.major_radius().get() * (1.0 - along * along).max(0.0).sqrt()
            + torus.minor_radius().get().abs()
    });
    let center = torus.center().get();
    [-1.0, 1.0].map(|side| center.translated(Vector3::from(reach), side))
}

/// The box of the poles of a NURBS surface, wider by the tolerance with which
/// the surface stands for its construction.
fn pole_box(nurbs: &NurbsSurface) -> Option<[Point3; 2]> {
    let weights = nurbs.pole_weights();
    if weights.is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0)) {
        return None;
    }
    let bounds = envelope(0, nurbs.poles().into_iter().map(FinitePoint3::get))?;
    let fit = nurbs.cache_fit_tolerance().map_or(0.0, FitTolerance::get);
    let reach = Vector3::new(fit, fit, fit);
    Some([
        bounds.low.translated(reach, -1.0),
        bounds.high.translated(reach, 1.0),
    ])
}

pub(super) fn derive(brep: &AsmBrep) -> (Vec<AsmHistoricalEnvelope>, Vec<AsmHistoricalEnvelope>) {
    let curves = index(brep.curves.iter().map(|curve| (&curve.id, curve)));
    let mut nurbs_bounds = FastMap::default();
    let vertices = index(brep.vertices.iter().map(|row| (&row.id, row)));
    let points = index(brep.points.iter().map(|row| (&row.id, row)));
    let mut edges: Vec<_> = brep
        .edges
        .iter()
        .filter_map(|edge| {
            let position = |id: &cadmpeg_ir::ids::VertexId| {
                let vertex = vertices.get(id)?.as_ref()?;
                Some(points.get(&vertex.point)?.as_ref()?.position().get())
            };
            let endpoints = edge
                .ends
                .as_ref()
                .and_then(|ends| Some([position(&ends.start)?, position(&ends.end)?]));
            edge_envelope(edge, &curves, &mut nurbs_bounds, endpoints)
        })
        .collect();
    edges.sort_by_key(|bounds| bounds.entity);
    let edge_bounds: FastMap<_, _> = edges.iter().map(|row| (row.entity, row)).collect();
    let coedges = index(brep.coedges.iter().map(|row| (&row.id, row)));
    let edge_rows = index(brep.edges.iter().map(|row| (&row.id, row)));
    let loops = index(brep.loops.iter().map(|row| (&row.id, row)));
    let surfaces = index(brep.surfaces.iter().map(|row| (&row.id, row)));
    let side = |coedge: &cadmpeg_ir::ids::CoedgeId| {
        let coedge = coedges.get(coedge)?.as_ref()?;
        if coedge.use_curve.is_some() {
            return None;
        }
        let edge = edge_rows.get(&coedge.edge)?.as_ref()?;
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) =
            &curves.get(edge.curve()?)?.as_ref()?.geometry
        else {
            return None;
        };
        let (from, _) = edge.ends.as_ref()?.along(coedge.sense);
        let vertex = vertices.get(from)?.as_ref()?;
        let from = points.get(&vertex.point)?.as_ref()?.position().get();
        torus_patch::Side::of(circle, edge.param_range()?.get(), from)
    };
    let mut faces: Vec<_> = brep
        .faces
        .iter()
        .filter_map(|face| {
            let entity = super::body_closures::stable_ref(face.id.as_str())?;
            let mut boundary = Vec::new();
            let mut boundary_edges = Vec::new();
            for loop_id in face.loops.boundary()? {
                for coedge in loops.get(loop_id)?.as_ref()?.coedges() {
                    let coedge = coedges.get(coedge)?.as_ref()?;
                    if let Some(own) = &coedge.use_curve {
                        let range = Some(own.parameter_range.endpoints());
                        boundary.extend(curve_points(
                            &own.curve,
                            range,
                            &curves,
                            &mut nurbs_bounds,
                            None,
                        )?);
                    }
                    let edge = super::body_closures::stable_ref(coedge.edge.as_str())?;
                    boundary_edges.push(edge);
                    boundary.extend(ends(edge_bounds.get(&edge)?));
                }
            }
            let mut bounds = envelope(entity, boundary)?;
            let cadmpeg_ir::geometry::SurfaceGeometry::Solved(geometry) =
                &surfaces.get(&face.surface)?.as_ref()?.geometry
            else {
                return None;
            };
            match geometry {
                SolvedSurfaceGeometry::Plane(_) | SolvedSurfaceGeometry::Cylinder(_) => {}
                SolvedSurfaceGeometry::Cone(cone) => {
                    bounds = cone_envelope(bounds, cone)?;
                }
                SolvedSurfaceGeometry::Sphere(sphere) => {
                    let center = sphere.center().get();
                    let radius = sphere.radius().get().abs();
                    bounds = envelope(
                        entity,
                        [
                            bounds.low,
                            bounds.high,
                            center.translated(Vector3::new(-radius, -radius, -radius), 1.0),
                            center.translated(Vector3::new(radius, radius, radius), 1.0),
                        ],
                    )?;
                }
                SolvedSurfaceGeometry::Torus(torus) => {
                    let sides = match face.loops.boundary()?.to_vec().as_slice() {
                        [only] => (loops.get(only)?.as_ref()?.coedges().iter())
                            .map(side)
                            .collect::<Option<Vec<_>>>(),
                        _ => None,
                    };
                    let extremes =
                        sides.and_then(|sides| torus_patch::extremes(torus, face.sense, &sides));
                    let reach = extremes.unwrap_or_else(|| torus_box(torus).to_vec());
                    bounds = envelope(entity, ends(&bounds).into_iter().chain(reach))?;
                }
                SolvedSurfaceGeometry::Nurbs(nurbs) => {
                    let [low, high] = pole_box(nurbs)?;
                    bounds = envelope(entity, [bounds.low, bounds.high, low, high])?;
                }
                _ => return None,
            }
            boundary_edges.sort_unstable();
            bounds.boundary = boundary_edges;
            Some(bounds)
        })
        .collect();
    faces.sort_by_key(|bounds| bounds.entity);
    (faces, edges)
}

#[cfg(test)]
mod tests;
