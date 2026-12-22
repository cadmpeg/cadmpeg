// SPDX-License-Identifier: Apache-2.0
//! The neutral topology and carriers of B-rep records: the B-reps of a
//! `BrepArray` prim (spec §17) and of the intrinsic primitives (spec §11.5).
//!
//! Lengths are scaled to millimetres and angles to radians. Each analytic
//! carrier keeps its record parameterization, so a parameter maps to the
//! IR parameter by a positive factor: the length scale, the angle scale, or
//! one.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, HyperbolaCurve, LineCurve,
    ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, LoopId, PcurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{
    AnchoredVertexUse, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

use crate::brep::{
    AnalyticSurface, Brep, Catalog, CurveKind, Frame, PcurveKind, Reference, SurfaceKind,
};
use crate::ids::brep as id;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};

/// The entities of one B-rep, in arena order.
#[derive(Debug, Default)]
pub(crate) struct Imported {
    pub(crate) points: Vec<Point>,
    pub(crate) vertices: Vec<Vertex>,
    pub(crate) curves: Vec<Curve>,
    pub(crate) surfaces: Vec<Surface>,
    pub(crate) constructions: Vec<(SurfaceId, ProceduralSurface)>,
    pub(crate) pcurves: Vec<Pcurve>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) coedges: Vec<Coedge>,
    pub(crate) loops: Vec<Loop>,
    pub(crate) faces: Vec<Face>,
    pub(crate) shells: Vec<Shell>,
    pub(crate) regions: Vec<Region>,
    pub(crate) kind: Option<BodyKind>,
    /// The IR face of each `brep:face:id`.
    pub(crate) face_ids: BTreeMap<i64, FaceId>,
    /// Each face stated partial, with the reason its boundary is not stated
    /// in full.
    pub(crate) unstated: Vec<String>,
}

/// Why a B-rep has no neutral form.
type Refusal = String;

/// A pole of a loop: the position of the coedge before it, when one comes
/// before it, the pole vertex, and its pcurve with the pcurve's identity.
type PoleUse = (Option<usize>, usize, Option<(Reference, PcurveId)>);

fn vector(values: [f64; 3]) -> Vector3 {
    Vector3::new(values[0], values[1], values[2])
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(values: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(values, values).sqrt();
    (length.is_finite() && length > 0.0).then(|| values.map(|value| value / length))
}

/// A frame's origin, unit axis, and unit reference direction, with the
/// reference direction made orthogonal to the axis.
fn orthonormal(frame: &Frame, scale: f64) -> Result<(Point3, Vector3, Vector3), Refusal> {
    let axis = unit(frame.axis).ok_or("a frame axis is zero or not finite")?;
    let along = dot(frame.ref_direction, axis);
    let reference = unit([
        frame.ref_direction[0] - along * axis[0],
        frame.ref_direction[1] - along * axis[1],
        frame.ref_direction[2] - along * axis[2],
    ])
    .ok_or("a frame reference direction is parallel to its axis")?;
    let [x, y, z] = frame.position.map(|value| value * scale);
    Ok((Point3::new(x, y, z), vector(axis), vector(reference)))
}

/// The factor from a record curve parameter to its IR parameter.
fn curve_factor(brep: &Brep, curve: Reference, scale: f64) -> f64 {
    match curve {
        (Catalog::Analytic, index) => match brep.analytic_curves.get(index).map(|curve| curve.kind)
        {
            Some(CurveKind::Line) => scale,
            Some(CurveKind::Circle | CurveKind::Ellipse) => brep.angle_scale,
            Some(CurveKind::Parabola | CurveKind::Hyperbola) | None => 1.0,
        },
        (Catalog::Nurbs, _) => 1.0,
    }
}

/// Whether a curve is a circle or an ellipse, whose parameter has period
/// `2π`.
fn is_periodic_conic(brep: &Brep, curve: Reference) -> bool {
    matches!(curve, (Catalog::Analytic, index)
    if matches!(
        brep.analytic_curves.get(index).map(|curve| curve.kind),
        Some(CurveKind::Circle | CurveKind::Ellipse)
    ))
}

/// The factors from the `(u, v)` of a record surface to its IR
/// parameters.
fn chart(brep: &Brep, surface: Reference, scale: f64) -> [f64; 2] {
    let angle = brep.angle_scale;
    let profile = |record: &AnalyticSurface| {
        record
            .profile
            .map_or(1.0, |profile| curve_factor(brep, profile, scale))
    };
    match surface {
        (Catalog::Analytic, index) => match brep.analytic_surfaces.get(index) {
            Some(record) => match record.kind {
                SurfaceKind::Plane => [scale, scale],
                SurfaceKind::Cylinder | SurfaceKind::Cone => [angle, scale],
                SurfaceKind::Sphere | SurfaceKind::Torus => [angle, angle],
                SurfaceKind::Extrusion => [profile(record), scale],
                SurfaceKind::Revolution => [angle, profile(record)],
            },
            None => [1.0, 1.0],
        },
        (Catalog::Nurbs, _) => [1.0, 1.0],
    }
}

/// The weights of a rational record, or `None` when every weight is one.
fn rational(weights: &[f64]) -> Option<Vec<f64>> {
    weights
        .iter()
        .any(|weight| *weight != 1.0)
        .then(|| weights.to_vec())
}

fn finite_point(point: [f64; 3], scale: f64) -> Result<FinitePoint3, Refusal> {
    FinitePoint3::new(Point3::new(
        point[0] * scale,
        point[1] * scale,
        point[2] * scale,
    ))
    .ok_or_else(|| "a position is not finite".to_owned())
}

fn curve_geometry(
    brep: &Brep,
    curve: Reference,
    scale: f64,
) -> Result<SolvedCurveGeometry, Refusal> {
    match curve {
        (Catalog::Analytic, index) => {
            let record = &brep.analytic_curves[index];
            let (origin, axis, reference) = match record.kind {
                CurveKind::Line => {
                    let axis = unit(record.frame.axis).ok_or("a line direction is zero")?;
                    let [x, y, z] = record.frame.position.map(|value| value * scale);
                    (Point3::new(x, y, z), vector(axis), vector(axis))
                }
                _ => orthonormal(&record.frame, scale)?,
            };
            let param = |position: usize| record.params.get(position).copied().unwrap_or_default();
            let geometry = match record.kind {
                CurveKind::Line => LineCurve::try_new(origin, axis).map(SolvedCurveGeometry::Line),
                CurveKind::Circle => {
                    CircleCurve::try_new(origin, axis, reference, param(0) * scale)
                        .map(SolvedCurveGeometry::Circle)
                }
                CurveKind::Ellipse => EllipseCurve::try_new(
                    origin,
                    axis,
                    reference,
                    param(0) * scale,
                    param(1) * scale,
                )
                .map(SolvedCurveGeometry::Ellipse),
                CurveKind::Parabola => {
                    ParabolaCurve::try_new(origin, axis, reference, param(0) * scale)
                        .map(SolvedCurveGeometry::Parabola)
                }
                CurveKind::Hyperbola => HyperbolaCurve::try_new(
                    origin,
                    axis,
                    reference,
                    param(0) * scale,
                    param(1) * scale,
                )
                .map(SolvedCurveGeometry::Hyperbola),
            };
            geometry.map_err(|error| format!("analytic curve {index}: {error}"))
        }
        (Catalog::Nurbs, index) => {
            let record = &brep.nurbs_curves[index];
            let points = record
                .points
                .iter()
                .map(|point| finite_point(*point, scale).map(FinitePoint3::get))
                .collect::<Result<Vec<_>, _>>()?;
            let degree =
                u32::try_from(record.order - 1).map_err(|_| "a curve order exceeds u32")?;
            let build = |periodic| {
                NurbsPoles3::from_lanes(points.clone(), rational(&record.weights)).and_then(
                    |poles| NurbsCurve::new(degree, record.knots.clone(), poles, periodic),
                )
            };
            build(record.form == crate::brep::Form::Periodic)
                .or_else(|_| build(false))
                .map(SolvedCurveGeometry::Nurbs)
                .map_err(|error| format!("NURBS curve {index}: {error}"))
        }
    }
}

/// The surface geometry of an analytic or NURBS record. An extrusion or a
/// revolution returns its construction.
enum SurfaceShape {
    Solved(SolvedSurfaceGeometry),
    Constructed(Box<ProceduralSurfaceDefinition>),
}

fn surface_shape(
    brep: &Brep,
    surface: Reference,
    scale: f64,
    profile: impl Fn(Reference) -> Option<CurveId>,
) -> Result<SurfaceShape, Refusal> {
    let angle = brep.angle_scale;
    match surface {
        (Catalog::Analytic, index) => {
            let record = &brep.analytic_surfaces[index];
            let param = |position: usize| record.params.get(position).copied().unwrap_or_default();
            let solved = match record.kind {
                SurfaceKind::Extrusion => {
                    let directrix = record
                        .profile
                        .and_then(&profile)
                        .ok_or("an extrusion has no profile curve")?;
                    let axis = unit(record.frame.axis).ok_or("an extrusion direction is zero")?;
                    return LinearSweepSurfaceConstruction::try_new(directrix, vector(axis))
                        .map(|construction| {
                            SurfaceShape::Constructed(Box::new(
                                ProceduralSurfaceDefinition::LinearSweep(construction),
                            ))
                        })
                        .map_err(|error| format!("extrusion {index}: {error}"));
                }
                SurfaceKind::Revolution => {
                    let directrix = record
                        .profile
                        .and_then(&profile)
                        .ok_or("a revolution has no profile curve")?;
                    let axis = unit(record.frame.axis).ok_or("a revolution axis is zero")?;
                    let origin = finite_point(record.frame.position, scale)?;
                    let direction = cadmpeg_ir::units::UnitVector3::new(vector(axis))
                        .ok_or("a revolution axis is not a unit vector")?;
                    return Ok(SurfaceShape::Constructed(Box::new(
                        ProceduralSurfaceDefinition::AxisRevolution(
                            AxisRevolutionSurfaceConstruction::from_parts(
                                directrix, origin, direction,
                            ),
                        ),
                    )));
                }
                kind => {
                    let (origin, axis, reference) = orthonormal(&record.frame, scale)?;
                    match kind {
                        SurfaceKind::Plane => PlaneSurface::try_new(origin, axis, reference)
                            .map(SolvedSurfaceGeometry::Plane),
                        SurfaceKind::Cylinder => {
                            CylinderSurface::try_new(origin, axis, reference, param(0) * scale)
                                .map(SolvedSurfaceGeometry::Cylinder)
                        }
                        SurfaceKind::Cone => ConeSurface::try_new(
                            origin,
                            axis,
                            reference,
                            param(0) * scale,
                            1.0,
                            param(1) * angle,
                        )
                        .map(SolvedSurfaceGeometry::Cone),
                        SurfaceKind::Sphere => {
                            SphereSurface::try_new(origin, axis, reference, param(0) * scale)
                                .map(SolvedSurfaceGeometry::Sphere)
                        }
                        _ => TorusSurface::try_new(
                            origin,
                            axis,
                            reference,
                            param(0) * scale,
                            param(1) * scale,
                        )
                        .map(SolvedSurfaceGeometry::Torus),
                    }
                }
            };
            solved
                .map(SurfaceShape::Solved)
                .map_err(|error| format!("analytic surface {index}: {error}"))
        }
        (Catalog::Nurbs, index) => {
            let record = &brep.nurbs_surfaces[index];
            let mut rows = Vec::new();
            let mut weights = Vec::new();
            for i in 0..record.u_count {
                let mut row = Vec::new();
                let mut weight_row = Vec::new();
                for j in 0..record.v_count {
                    let at = i * record.v_count + j;
                    row.push(finite_point(record.points[at], scale)?.get());
                    weight_row.push(record.weights[at]);
                }
                rows.push(row);
                weights.push(weight_row);
            }
            let degree =
                |order: usize| u32::try_from(order - 1).map_err(|_| "an order exceeds u32");
            let (u_degree, v_degree) = (degree(record.u_order)?, degree(record.v_order)?);
            let build = |periodic: [bool; 2]| {
                let lanes = rational(&record.weights).map(|_| weights.clone());
                NurbsPoleGrid::from_lanes(rows.clone(), lanes).and_then(|poles| {
                    NurbsSurface::new(
                        NurbsSurfaceAxis::new(u_degree, record.u_knots.clone(), periodic[0]),
                        NurbsSurfaceAxis::new(v_degree, record.v_knots.clone(), periodic[1]),
                        poles,
                        false,
                    )
                })
            };
            let periodic =
                [record.u_form, record.v_form].map(|form| form == crate::brep::Form::Periodic);
            build(periodic)
                .or_else(|_| build([false, false]))
                .map(|surface| SurfaceShape::Solved(SolvedSurfaceGeometry::Nurbs(surface)))
                .map_err(|error| format!("NURBS surface {index}: {error}"))
        }
    }
}

fn pcurve_geometry(
    brep: &Brep,
    pcurve: Reference,
    chart: [f64; 2],
    scale: f64,
) -> Result<(PcurveGeometry, Option<DirectedParameterRange>), Refusal> {
    match pcurve {
        (Catalog::Analytic, index) => {
            let record = &brep.analytic_pcurves[index];
            let center = Point2::new(record.position[0] * scale, record.position[1] * scale);
            let length = (record.ref_direction[0].powi(2) + record.ref_direction[1].powi(2)).sqrt();
            if !(length.is_finite() && length > 0.0) {
                return Err(format!(
                    "analytic pcurve {index} has a zero reference direction"
                ));
            }
            let x = Point2::new(
                record.ref_direction[0] / length,
                record.ref_direction[1] / length,
            );
            let y = Point2::new(-x.v, x.u);
            let param = |position: usize| record.params.get(position).copied().unwrap_or_default();
            let geometry = match record.kind {
                PcurveKind::Circle => CirclePcurve::try_new(center, x, y, param(0) * scale)
                    .map(PcurveGeometry::Circle),
                PcurveKind::Ellipse => {
                    EllipsePcurve::try_new(center, x, y, param(0) * scale, param(1) * scale)
                        .map(PcurveGeometry::Ellipse)
                }
            }
            .map_err(|error| format!("analytic pcurve {index}: {error}"))?;
            let range =
                DirectedParameterRange::new(record.range.map(|value| value * brep.angle_scale))
                    .map_err(|_| format!("analytic pcurve {index} has an empty range"))?;
            Ok((geometry, Some(range)))
        }
        (Catalog::Nurbs, index) => {
            let record = &brep.nurbs_pcurves[index];
            let points = record
                .points
                .iter()
                .map(|[u, v]| Point2::new(u * chart[0], v * chart[1]))
                .collect::<Vec<_>>();
            let degree = u32::try_from(record.order - 1).map_err(|_| "an order exceeds u32")?;
            let domain = [
                *record
                    .knots
                    .get(record.order - 1)
                    .ok_or("a pcurve has too few knots")?,
                *record
                    .knots
                    .get(record.points.len())
                    .ok_or("a pcurve has too few knots")?,
            ];
            let range = DirectedParameterRange::new(domain)
                .map_err(|_| format!("NURBS pcurve {index} has an empty domain"))?;
            PcurveNurbs::from_lanes(
                degree,
                record.knots.clone(),
                points,
                rational(&record.weights),
                false,
            )
            .map(|nurbs| (PcurveGeometry::Nurbs { nurbs }, Some(range)))
            .map_err(|error| format!("NURBS pcurve {index}: {error}"))
        }
    }
}

/// Whether edge `edge` is degenerate (spec §17.2): its ends are one vertex
/// and its curve, when it has one, stays within the tolerance of that vertex.
fn degenerate(brep: &Brep, edge: usize) -> bool {
    let Some(record) = brep.edges.get(edge) else {
        return false;
    };
    let [start, end] = record.vertices;
    if start != end {
        return false;
    }
    let Some(position) = brep.vertices.get(start) else {
        return false;
    };
    match record.curve {
        None => true,
        Some((Catalog::Nurbs, curve)) => brep.nurbs_curves.get(curve).is_some_and(|curve| {
            curve.points.iter().all(|point| {
                (0..3)
                    .map(|axis| (point[axis] - position[axis]).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    <= brep.tolerance
            })
        }),
        Some((Catalog::Analytic, _)) => false,
    }
}

/// Adds pcurve `pcurve` as `pcurve_id` and returns its use.
fn pcurve_use(
    out: &mut Imported,
    brep: &Brep,
    pcurve: Reference,
    pcurve_id: PcurveId,
    chart: [f64; 2],
    scale: f64,
) -> Result<PcurveUse, Refusal> {
    let (geometry, parameter_range) = pcurve_geometry(brep, pcurve, chart, scale)?;
    out.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry,
        metadata: PcurveMetadata::General {
            form: cadmpeg_ir::geometry::pcurve::PcurveGeneralForm::default(),
        },
    });
    Ok(PcurveUse {
        pcurve: pcurve_id,
        isoparametric: None,
        parameter_range,
    })
}

fn catalog_name(catalog: Catalog) -> &'static str {
    catalog.token()
}

/// Imports the B-rep of definition `key`, its lengths multiplied by `scale`.
pub(super) fn import(brep: &Brep, key: &str, scale: f64) -> Result<Imported, Refusal> {
    let mut out = Imported::default();

    // Ownership: each loop in one face, each oriented edge in one loop, each
    // face in one shell, each shell in at most one solid.
    let mut loop_face = vec![None; brep.loops.len()];
    for (face, record) in brep.faces.iter().enumerate() {
        for loop_ in &record.loops {
            if loop_face[*loop_].replace(face).is_some() {
                return Err(format!("loop {loop_} bounds more than one face"));
            }
        }
    }
    let mut oriented_loop = vec![None; brep.oriented_edges.len()];
    for (loop_, record) in brep.loops.iter().enumerate() {
        for oriented in &record.oriented_edges {
            if oriented_loop[*oriented].replace(loop_).is_some() {
                return Err(format!("oriented edge {oriented} is in more than one loop"));
            }
        }
    }
    let mut face_shell = vec![None; brep.faces.len()];
    for (shell, record) in brep.shells.iter().enumerate() {
        for face in &record.faces {
            if face_shell[*face].replace(shell).is_some() {
                return Err(format!("face {face} is in more than one shell"));
            }
        }
    }
    if let Some(face) = face_shell.iter().position(Option::is_none) {
        return Err(format!("face {face} is in no shell"));
    }
    let mut shell_region = vec![None; brep.shells.len()];
    let mut regions: Vec<Vec<usize>> = Vec::new();
    for solid in &brep.solids {
        let region = regions.len();
        let mut shells = vec![solid.outer];
        shells.extend(solid.voids.iter().copied());
        for shell in &shells {
            if shell_region[*shell].replace(region).is_some() {
                return Err(format!("shell {shell} bounds more than one solid"));
            }
        }
        regions.push(shells);
    }
    let solids = regions.len();
    for (shell, region) in shell_region.iter_mut().enumerate() {
        if region.is_none() {
            *region = Some(regions.len());
            regions.push(vec![shell]);
        }
    }
    out.kind = Some(match (solids, regions.len() - solids) {
        (0, _) => BodyKind::Sheet,
        (_, 0) => BodyKind::Solid,
        _ => BodyKind::General,
    });

    // Carriers that the topology reaches.
    let mut curve_refs: BTreeSet<(u8, usize)> = BTreeSet::new();
    let catalog_key = |catalog: Catalog| match catalog {
        Catalog::Analytic => 0_u8,
        Catalog::Nurbs => 1_u8,
    };
    let mut used_edges = BTreeSet::new();
    for oriented in &brep.oriented_edges {
        if !degenerate(brep, oriented.edge) {
            used_edges.insert(oriented.edge);
        }
    }
    for edge in &used_edges {
        if let Some((catalog, index)) = brep.edges[*edge].curve {
            curve_refs.insert((catalog_key(catalog), index));
        }
    }
    let mut surface_refs = BTreeSet::new();
    for face in &brep.faces {
        surface_refs.insert(face.surface);
        if let (Catalog::Analytic, index) = face.surface {
            if let Some((catalog, curve)) = brep.analytic_surfaces[index].profile {
                curve_refs.insert((catalog_key(catalog), curve));
            }
        }
    }
    let mut curve_ids: BTreeMap<(u8, usize), CurveId> = BTreeMap::new();
    for (catalog, index) in curve_refs {
        let reference = (
            if catalog == 0 {
                Catalog::Analytic
            } else {
                Catalog::Nurbs
            },
            index,
        );
        let curve_id = id::curve(key, catalog_name(reference.0), index);
        let geometry = curve_geometry(brep, reference, scale)?;
        out.curves.push(Curve {
            id: curve_id.clone(),
            geometry: CurveGeometry::Solved(geometry),
            parameter_range: None,
            source_object: None,
        });
        curve_ids.insert((catalog, index), curve_id);
    }
    let mut surface_ids: BTreeMap<(u8, usize), (SurfaceId, usize)> = BTreeMap::new();
    for reference in surface_refs {
        let surface_id = id::surface(key, catalog_name(reference.0), reference.1);
        let shape = surface_shape(brep, reference, scale, |profile| {
            curve_ids.get(&(catalog_key(profile.0), profile.1)).cloned()
        })?;
        match shape {
            SurfaceShape::Solved(geometry) => out.surfaces.push(Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Solved(geometry),
                source_object: None,
            }),
            SurfaceShape::Constructed(definition) => {
                out.surfaces.push(Surface {
                    id: surface_id.clone(),
                    geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: None,
                    }),
                    source_object: None,
                });
                out.constructions.push((
                    surface_id.clone(),
                    ProceduralSurface::new(id::construction(key, reference.1), *definition, None),
                ));
            }
        }
        surface_ids.insert(
            (catalog_key(reference.0), reference.1),
            (surface_id, out.surfaces.len() - 1),
        );
    }

    // Vertices that edges or vertex loops reach.
    let mut used_vertices = BTreeSet::new();
    for edge in &used_edges {
        used_vertices.extend(brep.edges[*edge].vertices);
    }
    for loop_ in &brep.loops {
        used_vertices.extend(loop_.vertex);
        used_vertices.extend(loop_.poles.iter().map(|pole| pole.vertex));
    }
    for oriented in &brep.oriented_edges {
        if degenerate(brep, oriented.edge) {
            used_vertices.insert(brep.edges[oriented.edge].vertices[0]);
        }
    }
    for vertex in &used_vertices {
        let point = id::point(key, *vertex);
        out.points.push(Point::new(
            point.clone(),
            finite_point(brep.vertices[*vertex], scale)?,
            None,
        ));
        out.vertices.push(Vertex {
            id: id::vertex(key, *vertex),
            point,
            tolerance: None,
        });
    }

    // Edges. The IR edge runs from its start to its end in the direction of
    // increasing curve parameter.
    let edge_ids: BTreeMap<usize, EdgeId> = used_edges
        .iter()
        .map(|edge| (*edge, id::edge(key, *edge)))
        .collect();
    for (edge, edge_id) in &edge_ids {
        let record = &brep.edges[*edge];
        let [first, second] = record.vertices;
        let (start, end) = if record.same_sense {
            (first, second)
        } else {
            (second, first)
        };
        let carrier = match record.curve {
            Some(curve) => {
                let factor = curve_factor(brep, curve, scale);
                let mut range = record.range.map(|value| value * factor);
                if is_periodic_conic(brep, curve) {
                    // The IR anchors a conic range in one turn; whole turns
                    // name the same points.
                    let turns = (range[0] / std::f64::consts::TAU).floor();
                    range = range.map(|value| value - turns * std::f64::consts::TAU);
                }
                if range[0].partial_cmp(&range[1]) != Some(std::cmp::Ordering::Less) {
                    return Err(format!(
                        "edge {edge} has the range ({}, {})",
                        record.range[0], record.range[1]
                    ));
                }
                EdgeCarrier::new(
                    curve_ids.get(&(catalog_key(curve.0), curve.1)).cloned(),
                    Some(range),
                )
                .map_err(|error| format!("edge {edge}: {error}"))?
            }
            None => EdgeCarrier::unbounded(None),
        };
        let tolerance = record
            .tolerance
            .filter(|tolerance| *tolerance > brep.tolerance)
            .and_then(|tolerance| cadmpeg_ir::scalar::PositiveLength::new(tolerance * scale));
        out.edges.push(Edge {
            id: edge_id.clone(),
            carrier,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id::vertex(key, start),
                id::vertex(key, end),
            )),
            tolerance,
        });
    }

    // Loops and their coedges.
    let mut radial: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (loop_, record) in brep.loops.iter().enumerate() {
        let Some(face) = loop_face[loop_] else {
            continue;
        };
        let loop_id = id::loop_(key, loop_);
        let face_id = id::face(key, face);
        if record.oriented_edges.is_empty() {
            if let Some(vertex) = record.vertex {
                out.loops.push(Loop {
                    id: loop_id,
                    face: face_id,
                    boundary: LoopBoundary::Vertex {
                        vertex: id::vertex(key, vertex),
                        pcurves: Vec::new(),
                    },
                });
            }
            continue;
        }
        let face_record = &brep.faces[face];
        let surface_chart = chart(brep, face_record.surface, scale);
        let mut coedge_ids = Vec::new();
        let mut poles: Vec<PoleUse> = record
            .poles
            .iter()
            .enumerate()
            .map(|(position, pole)| {
                let pcurve = pole
                    .pcurve
                    .map(|pcurve| (pcurve, id::pole_pcurve(key, loop_, position)));
                (Some(pole.after), pole.vertex, pcurve)
            })
            .collect();
        for oriented in &record.oriented_edges {
            let use_ = &brep.oriented_edges[*oriented];
            let edge = &brep.edges[use_.edge];
            if degenerate(brep, use_.edge) {
                let pcurve = use_
                    .pcurve
                    .map(|pcurve| (pcurve, id::pcurve(key, catalog_name(pcurve.0), *oriented)));
                poles.push((coedge_ids.len().checked_sub(1), edge.vertices[0], pcurve));
                continue;
            }
            let coedge_id = id::coedge(key, *oriented);
            let mut pcurves = Vec::new();
            if let Some(pcurve) = use_.pcurve {
                let pcurve_id: PcurveId = id::pcurve(key, catalog_name(pcurve.0), *oriented);
                pcurves.push(pcurve_use(
                    &mut out,
                    brep,
                    pcurve,
                    pcurve_id,
                    surface_chart,
                    scale,
                )?);
            }
            radial.entry(use_.edge).or_default().push(out.coedges.len());
            out.coedges.push(Coedge {
                id: coedge_id.clone(),
                owner_loop: loop_id.clone(),
                edge: id::edge(key, use_.edge),
                radial_next: coedge_id.clone(),
                sense: if edge.same_sense == use_.orientation {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                pcurves,
                use_curve: None,
            });
            coedge_ids.push(coedge_id);
        }
        let mut vertex_uses = Vec::new();
        for (after, vertex, pcurve) in poles {
            let mut pcurves = Vec::new();
            if let Some((pcurve, pcurve_id)) = pcurve {
                pcurves.push(pcurve_use(
                    &mut out,
                    brep,
                    pcurve,
                    pcurve_id,
                    surface_chart,
                    scale,
                )?);
            }
            let Some(last) = coedge_ids.len().checked_sub(1) else {
                out.loops.push(Loop {
                    id: loop_id.clone(),
                    face: face_id.clone(),
                    boundary: LoopBoundary::Vertex {
                        vertex: id::vertex(key, vertex),
                        pcurves,
                    },
                });
                break;
            };
            let after = coedge_ids
                .get(after.unwrap_or(last))
                .cloned()
                .ok_or_else(|| format!("loop {loop_} has a pole after no oriented edge"))?;
            vertex_uses.push(AnchoredVertexUse {
                vertex: id::vertex(key, vertex),
                after,
                pcurves,
            });
        }
        if coedge_ids.is_empty() {
            continue;
        }
        let ring = LoopRing::new(coedge_ids, vertex_uses)
            .map_err(|error| format!("loop {loop_}: {error}"))?;
        out.loops.push(Loop {
            id: loop_id,
            face: face_id,
            boundary: LoopBoundary::Ring(ring),
        });
    }
    for members in radial.values() {
        for (position, member) in members.iter().enumerate() {
            let next = out.coedges[members[(position + 1) % members.len()]]
                .id
                .clone();
            out.coedges[*member].radial_next = next;
        }
    }

    // Faces, shells, regions.
    let written_loops: BTreeSet<LoopId> = out.loops.iter().map(|loop_| loop_.id.clone()).collect();
    for (face, record) in brep.faces.iter().enumerate() {
        let face_id = id::face(key, face);
        let (surface, position) = &surface_ids[&(catalog_key(record.surface.0), record.surface.1)];
        let loops: Vec<LoopId> = record
            .loops
            .iter()
            .map(|loop_| id::loop_(key, *loop_))
            .filter(|loop_| written_loops.contains(loop_))
            .collect();
        // A loop with no edge and no vertex, or only degenerate edges, is not
        // written. A face left with no loop on a closed surface is whole; on
        // a plane, cylinder, or cone it states no extent and is partial.
        let loops = match loops.split_first() {
            Some((outer, inner)) => FaceLoops::classified(outer.clone(), inner.to_vec()),
            None => {
                let geometry = out
                    .surfaces
                    .get(*position)
                    .map(|candidate| &candidate.geometry);
                let (loops, unbounded) = FaceLoops::unspecified_on(Vec::new(), geometry);
                if let Some(kind) = unbounded {
                    out.unstated.push(format!(
                        "{face_id}: no loop with an edge or vertex on a {kind}, which no face \
                         covers whole"
                    ));
                }
                loops
            }
        };
        let shell = face_shell[face].unwrap_or_default();
        out.faces.push(Face {
            non_boundary_wires: Vec::new(),
            id: face_id.clone(),
            shell: id::shell(key, shell),
            surface: surface.clone(),
            sense: if record.same_sense {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            loops,
            name: None,
            color: None,
            tolerance: None,
        });
        out.face_ids.insert(record.id, face_id);
    }
    for (shell, record) in brep.shells.iter().enumerate() {
        let region = shell_region[shell].unwrap_or_default();
        if record.faces.is_empty() {
            return Err(format!("shell {shell} holds no face"));
        }
        let shell_record = Shell::new(id::shell(key, shell), id::region(key, region));
        out.shells.push(shell_record);
    }
    for (region, shells) in regions.iter().enumerate() {
        out.regions.push(Region::new(
            id::region(key, region),
            crate::ids::body(key),
            shells.iter().map(|shell| id::shell(key, *shell)).collect(),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;

/// The B-reps of the `BrepArray` prim `prim`.
pub(super) fn decoded(
    prim: &crate::stage::Prim<'_>,
    issues: &mut crate::schema::Issues,
) -> Result<crate::brep::solid::Decoded, crate::brep::solid::Fault> {
    let packed = crate::brep::solid::read(prim, issues)?;
    crate::brep::solid::decode(&packed)
}

/// Whether `prim` is a fallback of a sibling `BrepArray` prim whose B-reps
/// decode.
pub(super) fn is_fallback(
    stage: &crate::stage::Stage<'_>,
    prim: &crate::stage::Prim<'_>,
    issues: &mut crate::schema::Issues,
) -> bool {
    let Some(name) = prim.custom_data_text(crate::brep::solid::FALLBACK_KEY) else {
        return false;
    };
    let Some((parent, _)) = prim.path.rsplit_once('/') else {
        return false;
    };
    let sibling = format!("{}/{name}", if parent.is_empty() { "" } else { parent });
    stage.find(&sibling).is_some_and(|sibling| {
        sibling.type_name() == Some(crate::brep::solid::PRIM_TYPE)
            && decoded(sibling, issues).is_ok_and(|decoded| !decoded.breps.is_empty())
    })
}

/// The `BrepArray` child of a group prim whose other children are all its
/// fallbacks (spec §17.5), when its B-reps decode.
pub(super) fn folded(
    stage: &crate::stage::Stage<'_>,
    prim: &crate::stage::Prim<'_>,
    issues: &mut crate::schema::Issues,
) -> Option<usize> {
    if !matches!(prim.type_name(), None | Some("Xform")) {
        return None;
    }
    let mut source = None;
    for child in &prim.children {
        let child_prim = stage.prims.get(*child)?;
        if child_prim.type_name() == Some(crate::brep::solid::PRIM_TYPE) && source.is_none() {
            source = Some(*child);
        }
    }
    let source = source?;
    let name = &stage.prims.get(source)?.name;
    let all_fallbacks = prim.children.iter().all(|child| {
        *child == source
            || stage.prims.get(*child).is_some_and(|child| {
                child.custom_data_text(crate::brep::solid::FALLBACK_KEY) == Some(name.as_str())
                    || crate::schema::physics::is_primitive_collider(child, issues)
            })
    });
    (all_fallbacks
        && decoded(stage.prims.get(source)?, issues).is_ok_and(|decoded| !decoded.breps.is_empty()))
    .then_some(source)
}

/// The body key of the B-rep at `ordinal` of the `BrepArray` keyed `key`.
fn brep_key(key: &str, ordinal: usize) -> String {
    if ordinal == 0 {
        key.to_owned()
    } else {
        format!("{key}#brep{ordinal}")
    }
}

impl super::Builder<'_, '_, '_, '_> {
    /// Adds a body for each B-rep of the `BrepArray` prim `prim`, and the
    /// fallback meshes of `fallbacks` as tessellations of its first body.
    pub(super) fn brep_array(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        fallbacks: &[usize],
        key: &str,
        folded: bool,
    ) -> Result<Vec<cadmpeg_ir::ids::BodyId>, cadmpeg_core::CodecError> {
        let since = self.issues.malformed.len();
        let (decoded, breps) = match crate::brep::solid::read(prim, &mut self.issues) {
            Ok(packed) => (
                crate::brep::solid::decode(&packed),
                packed.region_count.len().max(1),
            ),
            Err(fault) => (Err(fault), 1),
        };
        let decoded = match decoded {
            Ok(decoded) => decoded,
            Err(fault) => {
                let error = self.charge_malformed(since, &fault.reason);
                for ordinal in 0..breps {
                    let body_key = brep_key(key, ordinal);
                    let reason = if ordinal == 0 { &error } else { &fault.reason };
                    self.tallies.given_up.push(GivenUpRecord::new(
                        crate::ids::body(&body_key),
                        fault.cause,
                        reason,
                    ));
                }
                return Ok(Vec::new());
            }
        };
        if decoded.untransferred > 0 {
            *self
                .tallies
                .brep_elements
                .entry(prim.path.clone())
                .or_default() += decoded.untransferred;
        }
        let mut bodies = Vec::new();
        let mut keys: BTreeMap<usize, String> = BTreeMap::new();
        for (ordinal, records) in decoded.breps.iter().enumerate() {
            let body_key = brep_key(key, ordinal);
            match self.brep_body(prim, &body_key, records)? {
                Ok(body) => {
                    if folded {
                        self.body_material(prim, &body_key, &body)?;
                    }
                    bodies.push(body);
                    keys.insert(ordinal, body_key);
                }
                Err(reason) => {
                    let cause = if crate::brep::solid::breaks_rules(records) {
                        Cause::Unreadable
                    } else {
                        Cause::Undecoded
                    };
                    self.tallies.given_up.push(GivenUpRecord::new(
                        crate::ids::body(&body_key),
                        cause,
                        reason,
                    ));
                }
            }
        }
        self.brep_subsets(prim, key, &decoded.faces, &keys, folded)?;
        if let Some(body) = bodies.first() {
            for (ordinal, fallback) in fallbacks.iter().enumerate() {
                let Some(fallback) = self.stage.prims.get(*fallback) else {
                    continue;
                };
                if fallback.type_name() != Some("Mesh") {
                    continue;
                }
                self.fallback_mesh(fallback, key, ordinal, body)?;
                if fallback.api_schemas().contains("PhysicsCollisionAPI") {
                    self.collider(fallback, key, super::physics::PhysicsOwner::Body)?;
                }
            }
        }
        Ok(bodies)
    }

    /// Binds the materials of the face and B-rep subsets of the `BrepArray`
    /// prim `prim` (spec §17.4). `faces` gives the array face of each record
    /// face of each B-rep, and `keys` the body key of each imported B-rep.
    fn brep_subsets(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        key: &str,
        faces: &[Vec<usize>],
        keys: &BTreeMap<usize, String>,
        folded: bool,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let by_face = std::cell::LazyCell::new(|| {
            let mut lookup = std::collections::HashMap::new();
            for (brep, list) in faces.iter().enumerate() {
                if let Some(key) = keys.get(&brep) {
                    for (record, &face) in list.iter().enumerate() {
                        lookup.entry(face).or_insert((key, record));
                    }
                }
            }
            lookup
        });
        let stage = self.stage;
        for child in prim
            .children
            .iter()
            .filter_map(|child| stage.prims.get(*child))
        {
            if child.type_name() != Some("GeomSubset") {
                continue;
            }
            if let (true, Some((parent_material, outer)), Some((child_material, _))) = (
                folded,
                crate::schema::shading::direct_binding(prim),
                crate::schema::shading::direct_binding(child),
            ) {
                let parent_preview = !prim
                    .relationship_targets("material:binding:preview")
                    .is_empty();
                let child_preview = !child
                    .relationship_targets("material:binding:preview")
                    .is_empty();
                if (parent_preview && !child_preview)
                    || (outer && (parent_preview || !child_preview))
                {
                    self.tallies.binding_drops.insert(format!(
                        "{}: material {child_material}, material {parent_material} from {} takes priority",
                        child.path, prim.path
                    ));
                    continue;
                }
            }
            if child
                .relationship_targets("material:binding:preview")
                .is_empty()
            {
                if let (Some((target, _)), Some((preview, ancestor))) = (
                    crate::schema::shading::direct_binding(child),
                    crate::schema::shading::inherited_preview(stage, child),
                ) {
                    self.tallies.binding_drops.insert(format!(
                        "{}: material:binding {target}, preview {preview} from {ancestor} takes priority",
                        child.path
                    ));
                    if child.in_instance.is_none() {
                        continue;
                    }
                }
            }
            let element = crate::schema::token(child, "elementType", &mut self.issues);
            let indices =
                crate::schema::integers(child, "indices", &mut self.issues).unwrap_or_default();
            let bound = crate::schema::shading::direct_binding(child).map(|(target, _)| {
                crate::schema::shading::material(stage, &target, &mut self.issues)
            });
            let targets: Option<Vec<cadmpeg_ir::appearance::AppearanceTarget>> =
                match element.as_deref() {
                    Some("face") => indices
                        .iter()
                        .map(|index| {
                            let index = usize::try_from(*index).ok()?;
                            let &(body_key, record) = by_face.get(&index)?;
                            Some(cadmpeg_ir::appearance::AppearanceTarget::Face(
                                crate::ids::brep::face(body_key, record),
                            ))
                        })
                        .collect(),
                    Some("brep") => indices
                        .iter()
                        .map(|index| {
                            let body_key = keys.get(&usize::try_from(*index).ok()?)?;
                            Some(cadmpeg_ir::appearance::AppearanceTarget::Body(
                                crate::ids::body(body_key),
                            ))
                        })
                        .collect(),
                    _ => None,
                };
            let (Some(targets), Some(crate::schema::shading::Bound::Surface(surface))) =
                (targets, bound)
            else {
                *self
                    .tallies
                    .brep_subsets
                    .entry(prim.path.clone())
                    .or_default() += 1;
                continue;
            };
            let appearance = self.appearance(&surface)?;
            for (ordinal, target) in targets.into_iter().enumerate() {
                self.ir
                    .model
                    .appearance_bindings
                    .push(cadmpeg_ir::appearance::AppearanceBinding {
                        id: crate::ids::subset_binding(key, &format!("{}#{ordinal}", child.path)),
                        target: target.into(),
                        appearance: appearance.clone(),
                        precedence: None,
                        source_entity_id: Some(child.path.clone()),
                        visible: None,
                        channels: BTreeMap::new(),
                        native_ref: None,
                    });
                self.admit("usd_appearance")?;
            }
        }
        Ok(())
    }

    /// Binds the material of `prim` to `body`.
    fn body_material(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        key: &str,
        body: &cadmpeg_ir::ids::BodyId,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some((target, _)) = crate::schema::shading::direct_binding(prim) else {
            return Ok(());
        };
        if prim
            .relationship_targets("material:binding:preview")
            .is_empty()
        {
            if let Some((preview, ancestor)) =
                crate::schema::shading::inherited_preview(self.stage, prim)
            {
                self.tallies.binding_drops.insert(format!(
                    "{}: material:binding {target}, preview {preview} from {ancestor} takes priority", prim.path
                ));
                if prim.in_instance.is_none() {
                    return Ok(());
                }
            }
        }
        let crate::schema::shading::Bound::Surface(surface) =
            crate::schema::shading::material(self.stage, &target, &mut self.issues)
        else {
            self.tallies
                .binding_drops
                .insert(format!("{}: {target}", prim.path));
            return Ok(());
        };
        let appearance = self.appearance(&surface)?;
        self.ir
            .model
            .appearance_bindings
            .push(cadmpeg_ir::appearance::AppearanceBinding {
                id: crate::ids::appearance_binding(&format!("{key}#brep")),
                target: cadmpeg_ir::appearance::AppearanceTarget::Body(body.clone()).into(),
                appearance,
                precedence: None,
                source_entity_id: Some(prim.path.clone()),
                visible: None,
                channels: BTreeMap::new(),
                native_ref: None,
            });
        self.admit("usd_appearance")
    }

    /// Adds fallback mesh `ordinal` of definition `key` as a tessellation of
    /// `body`.
    fn fallback_mesh(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        key: &str,
        ordinal: usize,
        body: &cadmpeg_ir::ids::BodyId,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let tessellation_key = if ordinal == 0 {
            key.to_owned()
        } else {
            format!("{key}/{}", prim.name)
        };
        let since = self.issues.malformed.len();
        let mesh = match crate::schema::mesh::read(self.stage, prim, &mut self.issues) {
            Ok(mesh) => mesh,
            Err(cause) => {
                let error = self.charge_malformed(
                    since,
                    "the mesh states no points, or no face of three points",
                );
                self.tallies.given_up.push(GivenUpRecord::new(
                    crate::ids::tessellation(&tessellation_key),
                    cause,
                    error,
                ));
                return Ok(());
            }
        };
        self.ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(
                mesh.points.len() * super::MESH_VERTEX_BYTES
                    + mesh.triangles.len() * super::MESH_TRIANGLE_BYTES,
            ),
            super::RETAIN_MESH,
        )?;
        let space = match self.display_color_space(prim) {
            crate::color::ColorSpace::Unsupported => None,
            space => Some(space),
        };
        let tessellation = match self.tessellation(&tessellation_key, &mesh, space) {
            Ok(tessellation) => tessellation,
            Err(reason) => {
                self.tallies.given_up.push(GivenUpRecord::new(
                    crate::ids::tessellation(&tessellation_key),
                    Cause::Undecoded,
                    reason,
                ));
                return Ok(());
            }
        };
        self.ir
            .model
            .tessellations
            .push(tessellation.with_of(Meshed::Body {
                body: body.clone(),
                faces: Vec::new(),
            }));
        let own_binding = crate::schema::shading::direct_binding(prim);
        if let Some((target, _)) = &own_binding {
            let inherited = if prim
                .relationship_targets("material:binding:preview")
                .is_empty()
            {
                crate::schema::shading::inherited_preview(self.stage, prim)
            } else {
                None
            };
            let emit = if let Some((preview, ancestor)) = inherited {
                self.tallies.binding_drops.insert(format!(
                    "{}: material:binding {target}, preview {preview} from {ancestor} takes priority", prim.path
                ));
                prim.in_instance.is_some()
            } else {
                true
            };
            if emit {
                if let crate::schema::shading::Bound::Surface(surface) =
                    crate::schema::shading::material(self.stage, target, &mut self.issues)
                {
                    let appearance = self.appearance(&surface)?;
                    self.ir.model.appearance_bindings.push(
                        cadmpeg_ir::appearance::AppearanceBinding {
                            id: crate::ids::appearance_binding(&format!(
                                "{tessellation_key}#fallback"
                            )),
                            target: cadmpeg_ir::appearance::AppearanceTarget::Tessellation(
                                crate::ids::tessellation(&tessellation_key),
                            )
                            .into(),
                            appearance,
                            precedence: None,
                            source_entity_id: Some(prim.path.clone()),
                            visible: None,
                            channels: BTreeMap::new(),
                            native_ref: None,
                        },
                    );
                    self.admit("usd_appearance")?;
                } else {
                    self.tallies
                        .binding_drops
                        .insert(format!("{}: material {target}", prim.path));
                }
            }
        }
        for subset in &mesh.subsets {
            let Some(child) = self.stage.find(&subset.path) else {
                continue;
            };
            let parent_preview = !prim
                .relationship_targets("material:binding:preview")
                .is_empty();
            let child_preview = !child
                .relationship_targets("material:binding:preview")
                .is_empty();
            if let (Some((parent, true)), Some((target, _))) =
                (&own_binding, crate::schema::shading::direct_binding(child))
            {
                if parent_preview || !child_preview {
                    self.tallies.binding_drops.insert(format!(
                        "{}: material {target}, material {parent} from {} takes priority",
                        child.path, prim.path
                    ));
                    continue;
                }
            }
            self.subset_material(&subset.path, &tessellation_key)?;
        }
        self.admit("usd_mesh")
    }

    /// Adds the body of B-rep records `records`, which `prim` defines, or
    /// gives the reason that the records have no neutral form.
    pub(super) fn brep_body(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        key: &str,
        records: &crate::brep::Brep,
    ) -> Result<Result<cadmpeg_ir::ids::BodyId, String>, cadmpeg_core::CodecError> {
        let imported = match import(records, key, self.scale) {
            Ok(imported) => imported,
            Err(reason) => return Ok(Err(reason)),
        };
        let Imported {
            points,
            vertices,
            curves,
            surfaces,
            constructions,
            pcurves,
            edges,
            coedges,
            loops,
            faces,
            shells,
            regions,
            kind,
            face_ids: _,
            unstated,
        } = imported;
        let geometry = &mut self.ir.geometry;
        // A construction that does not attach gives the body up, so none of
        // its records may stay.
        let kept = (
            geometry.curves.len(),
            geometry.surfaces.len(),
            geometry.procedural_surfaces.len(),
        );
        geometry.curves.extend(curves);
        geometry.surfaces.extend(surfaces);
        if let Err(error) = geometry.add_procedural_surfaces(constructions)? {
            geometry.curves.truncate(kept.0);
            geometry.surfaces.truncate(kept.1);
            geometry.procedural_surfaces.truncate(kept.2);
            return Ok(Err(error.to_string()));
        }
        geometry.points.extend(points);
        geometry.vertices.extend(vertices);
        geometry.pcurves.extend(pcurves);
        geometry.edges.extend(edges);
        geometry.coedges.extend(coedges);
        geometry.loops.extend(loops);
        geometry.faces.extend(faces);
        geometry.shells.extend(shells);
        geometry.regions.extend(regions);
        self.tallies.unstated_boundaries.extend(
            unstated
                .into_iter()
                .map(|face| format!("{}: {face}", prim.path)),
        );
        let tolerance = records.tolerance * self.scale;
        if tolerance > self.ir.tolerances.linear.get() {
            if let Some(tolerance) = cadmpeg_ir::scalar::PositiveLength::new(tolerance) {
                self.ir.tolerances.linear = tolerance;
            }
        }
        let body = crate::ids::body(key);
        self.body(prim, key, kind.unwrap_or(BodyKind::General));
        self.transferred = true;
        self.admit("usd_brep")?;
        Ok(Ok(body))
    }
}
