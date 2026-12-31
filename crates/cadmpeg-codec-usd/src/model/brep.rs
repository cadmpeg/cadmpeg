// SPDX-License-Identifier: Apache-2.0
//! The neutral topology and carriers of B-rep records: the B-reps of a
//! B-rep prim (spec §17) and of the intrinsic primitives (spec §11.5).
//!
//! Lengths are scaled to millimetres and angles to radians. Each analytic
//! carrier keeps its record parameterization, so a parameter maps to the
//! IR parameter by a positive factor: the length scale, the angle scale, or
//! one.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, EllipseCurve, HyperbolaCurve, LineCurve,
    ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, EllipsePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs,
};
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
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, HypotDirection2, UnitVector3};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{
    radial_rings, AnchoredVertexUse, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};

use crate::brep::{
    finite_point, rational, scale as brep_scale, Brep, Catalog, CurveKind, Frame, PcurveKind,
    Reference, SurfaceKind,
};
use crate::ids::brep as id;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};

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
    pub(crate) face_ids: BTreeMap<i64, FaceId>,
    pub(crate) unstated: Vec<String>,
}

type Refusal = String;

type PoleUse = (Option<usize>, usize, Option<(Reference, PcurveId)>);

fn vector(values: [f64; 3]) -> Vector3 {
    Vector3::new(values[0], values[1], values[2])
}

fn unit(values: [f64; 3]) -> Option<UnitVector3> {
    UnitVector3::normalized_nonzero(FiniteVector3::new(vector(values))?)
}

fn orthonormal(frame: &Frame, scale: f64) -> Result<(Point3, Vector3, Vector3), Refusal> {
    let axis = unit(frame.axis).ok_or("a frame axis is zero or not finite")?;
    let reference = axis
        .perpendicular_direction(vector(frame.ref_direction))
        .ok_or("a frame reference direction is parallel to its axis")?;
    let [x, y, z] = frame.position.map(|value| value * scale);
    Ok((Point3::new(x, y, z), *axis.as_raw(), *reference.as_raw()))
}

fn is_periodic_conic(brep: &Brep, curve: Reference) -> bool {
    matches!(curve, (Catalog::Analytic, index)
    if matches!(
        brep.analytic_curves.get(index).map(|curve| curve.kind),
        Some(CurveKind::Circle | CurveKind::Ellipse)
    ))
}

fn chart(brep: &Brep, surface: Reference, scale: f64) -> [f64; 2] {
    brep_scale::chart_units(brep, surface).map(|unit| unit.scale(scale, brep.angle_scale))
}

/// The geometry of `curve`, and the amount by which a parameter of the stored
/// curve differs from the parameter of the geometry.
fn curve_geometry(
    brep: &Brep,
    curve: Reference,
    scale: f64,
) -> Result<(SolvedCurveGeometry, f64), Refusal> {
    match curve {
        (Catalog::Analytic, index) => {
            let record = &brep.analytic_curves[index];
            let (origin, axis, reference) = match record.kind {
                CurveKind::Line => {
                    let axis = unit(record.frame.axis).ok_or("a line direction is zero")?;
                    let [x, y, z] = record.frame.position.map(|value| value * scale);
                    (Point3::new(x, y, z), *axis.as_raw(), *axis.as_raw())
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
                CurveKind::Ellipse => {
                    let radii = [param(0) * scale, param(1) * scale];
                    return EllipseCurve::try_from_semiaxes(origin, axis, reference, radii)
                        .map(|(ellipse, shift)| (SolvedCurveGeometry::Ellipse(ellipse), shift))
                        .map_err(|error| format!("analytic curve {index}: {error}"));
                }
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
            geometry
                .map(|geometry| (geometry, 0.0))
                .map_err(|error| format!("analytic curve {index}: {error}"))
        }
        (Catalog::Nurbs, index) => {
            let record = &brep.nurbs_curves[index];
            let points = record
                .points
                .iter()
                .map(|point| finite_point(*point, scale).map(FinitePoint3::get))
                .collect::<Result<Vec<_>, _>>()?;
            let degree = record
                .order
                .checked_sub(1)
                .and_then(|order| u32::try_from(order).ok())
                .ok_or("a curve order exceeds u32")?;
            let build = |periodic| {
                NurbsPoles3::from_lanes(points.clone(), rational(&record.weights)).and_then(
                    |poles| NurbsCurve::new(degree, record.knots.clone(), poles, periodic),
                )
            };
            build(record.form == crate::brep::Form::Periodic)
                .or_else(|_| build(false))
                .map(|nurbs| (SolvedCurveGeometry::Nurbs(nurbs), 0.0))
                .map_err(|error| format!("NURBS curve {index}: {error}"))
        }
    }
}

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
                    return LinearSweepSurfaceConstruction::try_new(directrix, *axis.as_raw())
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
                    let direction = unit(record.frame.axis).ok_or("a revolution axis is zero")?;
                    let origin = finite_point(record.frame.position, scale)?;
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
            let periodic =
                [record.u_form, record.v_form].map(|form| form == crate::brep::Form::Periodic);
            record
                .surface(scale, periodic)
                .or_else(|_| record.surface(scale, [false; 2]))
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
            let (x, _) = HypotDirection2::normalized_with_length(record.ref_direction)
                .ok_or_else(|| format!("analytic pcurve {index} has a zero reference direction"))?;
            let [x, y] = [x, x.quarter_turn()].map(|axis| Point2::from(axis.get()));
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
            let degree = record
                .order
                .checked_sub(1)
                .and_then(|order| u32::try_from(order).ok())
                .ok_or("an order exceeds u32")?;
            let domain = [
                *record
                    .order
                    .checked_sub(1)
                    .and_then(|at| record.knots.get(at))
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
            crate::brep::stays_near(curve.points.iter().copied(), *position, brep.tolerance)
        }),
        Some((Catalog::Analytic, _)) => false,
    }
}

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
        parameter_range,
        ..PcurveUse::new(pcurve_id)
    })
}

fn catalog_name(catalog: Catalog) -> &'static str {
    catalog.token()
}

pub(super) fn import(brep: &Brep, key: &str, scale: f64) -> Result<Imported, Refusal> {
    let mut out = Imported::default();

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
    let sheets = regions
        .len()
        .checked_sub(solids)
        .ok_or_else(|| "region count shrank below solid count".to_owned())?;
    out.kind = Some(match (solids, sheets) {
        (0, _) => BodyKind::Sheet,
        (_, 0) => BodyKind::Solid,
        _ => BodyKind::General,
    });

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
    // The curves that are the profile of a surface.
    let profiles: BTreeSet<(u8, usize)> = brep
        .faces
        .iter()
        .filter_map(|face| match face.surface {
            (Catalog::Analytic, index) => brep.analytic_surfaces[index].profile,
            (Catalog::Nurbs, _) => None,
        })
        .map(|(catalog, curve)| (catalog_key(catalog), curve))
        .collect();
    let mut curve_ids: BTreeMap<(u8, usize), CurveId> = BTreeMap::new();
    let mut curve_shifts: BTreeMap<(u8, usize), f64> = BTreeMap::new();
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
        let (geometry, shift) = curve_geometry(brep, reference, scale)?;
        // The chart of a surface takes the parameters of its stored profile.
        if shift != 0.0 && profiles.contains(&(catalog, index)) {
            return Err(format!(
                "analytic curve {index}: a surface profile has its second radius above its first"
            ));
        }
        curve_shifts.insert((catalog, index), shift);
        out.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(geometry),
        ));
        curve_ids.insert((catalog, index), curve_id);
    }
    let mut surface_ids: BTreeMap<(u8, usize), (SurfaceId, usize)> = BTreeMap::new();
    for reference in surface_refs {
        let surface_id = id::surface(key, catalog_name(reference.0), reference.1);
        let shape = surface_shape(brep, reference, scale, |profile| {
            curve_ids.get(&(catalog_key(profile.0), profile.1)).cloned()
        })?;
        let surface_slot = out.surfaces.len();
        match shape {
            SurfaceShape::Solved(geometry) => out.surfaces.push(Surface::new(
                surface_id.clone(),
                SurfaceGeometry::Solved(geometry),
            )),
            SurfaceShape::Constructed(definition) => {
                out.surfaces.push(Surface::new(
                    surface_id.clone(),
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                ));
                out.constructions.push((
                    surface_id.clone(),
                    ProceduralSurface::new(id::construction(key, reference.1), *definition, None),
                ));
            }
        }
        surface_ids.insert(
            (catalog_key(reference.0), reference.1),
            (surface_id, surface_slot),
        );
    }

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
        out.vertices
            .push(Vertex::new(id::vertex(key, *vertex), point));
    }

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
                let factor =
                    brep_scale::curve_param_unit(brep, curve).scale(scale, brep.angle_scale);
                let shift = curve_shifts
                    .get(&(catalog_key(curve.0), curve.1))
                    .copied()
                    .unwrap_or(0.0);
                let mut range = record.range.map(|value| value * factor + shift);
                if is_periodic_conic(brep, curve) {
                    range = crate::brep::convert::first_turn(range);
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
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id::vertex(key, start),
                id::vertex(key, end),
            )),
            tolerance,
            ..Edge::new(edge_id.clone(), carrier)
        });
    }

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
            out.coedges.push(Coedge {
                pcurves,
                ..Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    id::edge(key, use_.edge),
                    coedge_id.clone(),
                    if edge.same_sense == use_.orientation {
                        Sense::Forward
                    } else {
                        Sense::Reversed
                    },
                )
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
                pcurves,
                ..AnchoredVertexUse::new(id::vertex(key, vertex), after)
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
    radial_rings::link(&mut out.coedges);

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
        out.faces.push(Face::new(
            face_id.clone(),
            id::shell(key, shell),
            surface.clone(),
            if record.same_sense {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            loops,
        ));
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

pub(super) struct CachedBrep {
    has_breps: bool,
    breps: usize,
    decoded: Option<Result<crate::brep::solid::Decoded, crate::brep::solid::Fault>>,
    pub(super) issues: Option<crate::schema::Issues>,
}

fn decode_brep(
    prim: &crate::stage::Prim<'_>,
) -> (
    Result<crate::brep::solid::Decoded, crate::brep::solid::Fault>,
    usize,
    crate::schema::Issues,
) {
    let mut issues = crate::schema::Issues::default();
    let (decoded, breps) = match crate::brep::solid::read(prim, &mut issues) {
        Ok(packed) => (
            crate::brep::solid::decode(&packed),
            packed.region_count.len().max(1),
        ),
        Err(fault) => (Err(fault), 1),
    };
    (decoded, breps, issues)
}

/// The path of the B-rep prim that `prim` is a fallback of (spec §17.5,
/// §17.6).
fn shown_brep(prim: &crate::stage::Prim<'_>) -> Option<String> {
    if let Some(path) = prim
        .relationship_targets(crate::brep::solid::MESH_SOURCE)
        .into_iter()
        .next()
    {
        return Some(path);
    }
    let name = prim.custom_data_text(crate::brep::solid::FALLBACK_KEY)?;
    let (parent, _) = prim.path.rsplit_once('/')?;
    Some(format!("{parent}/{name}"))
}

pub(super) fn merge_issues(dst: &mut crate::schema::Issues, src: Option<crate::schema::Issues>) {
    if let Some(issues) = src {
        dst.malformed.extend(issues.malformed);
        dst.animated.extend(issues.animated);
        dst.color_spaces.extend(issues.color_spaces);
    }
}

fn has_breps(cache: &mut BTreeMap<String, CachedBrep>, prim: &crate::stage::Prim<'_>) -> bool {
    if let Some(cached) = cache.get(&prim.path) {
        return cached.has_breps;
    }
    let (decoded, breps, issues) = decode_brep(prim);
    let has_breps = decoded
        .as_ref()
        .is_ok_and(|decoded| !decoded.breps.is_empty());
    cache.insert(
        prim.path.clone(),
        CachedBrep {
            has_breps,
            breps,
            decoded: Some(decoded),
            issues: Some(issues),
        },
    );
    has_breps
}

fn brep_key(key: &str, ordinal: usize) -> String {
    if ordinal == 0 {
        key.to_owned()
    } else {
        format!("{key}#brep{ordinal}")
    }
}

impl super::Builder<'_, '_, '_, '_> {
    pub(super) fn is_fallback_brep(&mut self, prim: &crate::stage::Prim<'_>) -> bool {
        let Some(source) = shown_brep(prim).and_then(|path| self.stage.find(&path)) else {
            return false;
        };
        crate::brep::solid::is_brep_type(source.type_name()) && has_breps(&mut self.breps, source)
    }

    /// The B-rep child of a group prim whose other children are all its
    /// fallbacks (spec §17.5), when its B-reps decode.
    pub(super) fn folded_brep(&mut self, prim: &crate::stage::Prim<'_>) -> Option<usize> {
        if !matches!(prim.type_name(), None | Some("Xform")) {
            return None;
        }
        let stage = self.stage;
        let mut source = None;
        for child in &prim.children {
            let child_prim = stage.prims.get(*child)?;
            if crate::brep::solid::is_brep_type(child_prim.type_name()) && source.is_none() {
                source = Some(*child);
            }
        }
        let source = source?;
        let source_prim = stage.prims.get(source)?;
        let all_fallbacks = prim.children.iter().all(|child| {
            *child == source
                || stage.prims.get(*child).is_some_and(|child| {
                    shown_brep(child).as_ref() == Some(&source_prim.path)
                        || crate::schema::physics::is_primitive_collider(child, &mut self.issues)
                })
        });
        (all_fallbacks && has_breps(&mut self.breps, source_prim)).then_some(source)
    }

    pub(super) fn brep_array(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        fallbacks: &[usize],
        key: &str,
        folded: bool,
    ) -> Result<Vec<cadmpeg_ir::ids::BodyId>, cadmpeg_core::CodecError> {
        let since = self.issues.malformed.len();
        let (decoded, breps) = match self.breps.get_mut(&prim.path) {
            Some(entry) => match entry.decoded.take() {
                Some(decoded) => {
                    merge_issues(&mut self.issues, entry.issues.take());
                    (decoded, entry.breps)
                }
                None => {
                    let (decoded, breps, issues) = decode_brep(prim);
                    merge_issues(&mut self.issues, Some(issues));
                    (decoded, breps)
                }
            },
            None => {
                let (decoded, breps, issues) = decode_brep(prim);
                let has_breps = decoded
                    .as_ref()
                    .is_ok_and(|decoded| !decoded.breps.is_empty());
                self.breps.insert(
                    prim.path.clone(),
                    CachedBrep {
                        has_breps,
                        breps,
                        decoded: None,
                        issues: None,
                    },
                );
                merge_issues(&mut self.issues, Some(issues));
                (decoded, breps)
            }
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
            let entry = self
                .tallies
                .brep_elements
                .entry(prim.path.clone())
                .or_default();
            *entry = entry.checked_add(decoded.untransferred).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("brep element tally overflows")
            })?;
        }
        if decoded.carriers > 0 {
            let entry = self
                .tallies
                .brep_carriers
                .entry(prim.path.clone())
                .or_default();
            *entry = entry.checked_add(decoded.carriers).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("brep carrier tally overflows")
            })?;
        }
        if decoded.untraced_pcurves > 0 {
            let entry = self
                .tallies
                .brep_untraced_pcurves
                .entry(prim.path.clone())
                .or_default();
            *entry = entry.checked_add(decoded.untraced_pcurves).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("brep untraced pcurve tally overflows")
            })?;
        }
        if decoded.underived_pcurves > 0 {
            let entry = self
                .tallies
                .brep_underived_pcurves
                .entry(prim.path.clone())
                .or_default();
            *entry = entry
                .checked_add(decoded.underived_pcurves)
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("brep underived pcurve tally overflows")
                })?;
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
                    if self.reads_design() {
                        let elements = self.elements.entry(prim.path.clone()).or_default();
                        if let Some(places) = decoded.places.get(ordinal) {
                            elements.add(&body_key, places);
                        }
                        elements.body.get_or_insert_with(|| body.to_string());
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
        self.brep_subsets(prim, key, &decoded.places, &keys, folded)?;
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

    /// Binds the materials of the face and B-rep subsets of the B-rep
    /// prim `prim` (spec §17.4). `places` gives the array face of each record
    /// face of each B-rep, and `keys` the body key of each imported B-rep.
    fn brep_subsets(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        key: &str,
        places: &[crate::brep::solid::Places],
        keys: &BTreeMap<usize, String>,
        folded: bool,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let by_face = std::cell::LazyCell::new(|| {
            let mut lookup = std::collections::HashMap::new();
            for (brep, places) in places.iter().enumerate() {
                if let Some(key) = keys.get(&brep) {
                    for (record, &face) in places.faces.iter().enumerate() {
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
            if folded && self.covers_subset(prim, child) {
                continue;
            }
            let element = crate::schema::token(child, "elementType", &mut self.issues);
            let indices =
                crate::schema::integers(child, "indices", &mut self.issues).unwrap_or_default();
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
            let bound = crate::schema::shading::direct_binding(child);
            let (Some(targets), Some((material, _))) = (targets, bound) else {
                let entry = self
                    .tallies
                    .brep_subsets
                    .entry(prim.path.clone())
                    .or_default();
                *entry = entry.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("brep subset tally overflows")
                })?;
                continue;
            };
            let Some(surface) = self.bound_surface(child, &material) else {
                continue;
            };
            let appearance = self.appearance(&surface)?;
            for (ordinal, target) in targets.into_iter().enumerate() {
                self.bind(
                    appearance.clone(),
                    crate::ids::subset_binding(key, &format!("{}#{ordinal}", child.path)),
                    target,
                    None,
                    &child.path,
                )?;
            }
        }
        Ok(())
    }

    fn body_material(
        &mut self,
        prim: &crate::stage::Prim<'_>,
        key: &str,
        body: &cadmpeg_ir::ids::BodyId,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some((target, _)) = crate::schema::shading::direct_binding(prim) else {
            return Ok(());
        };
        let Some(surface) = self.bound_surface(prim, &target) else {
            return Ok(());
        };
        self.bind_surface(
            &surface,
            crate::ids::appearance_binding(&format!("{key}#brep")),
            cadmpeg_ir::appearance::AppearanceTarget::Body(body.clone()),
            None,
            &prim.path,
        )
    }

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
        let id = crate::ids::tessellation(&tessellation_key);
        self.fallback_ids.insert(prim.path.clone(), id.to_string());
        let binding = crate::ids::appearance_binding(&format!("{tessellation_key}#fallback"));
        self.unconsumed_primvars(prim, super::Role::Mesh);
        let since = self.issues.malformed.len();
        let built = match crate::schema::mesh::read(self.stage, prim, &mut self.issues) {
            Ok(mesh) => self
                .mesh_tessellation(prim, &tessellation_key, &mesh)?
                .map(|(tessellation, color)| (tessellation, color, mesh)),
            Err(cause) => {
                self.give_up_unread_mesh(&tessellation_key, cause, since);
                None
            }
        };
        let Some((tessellation, color, mesh)) = built else {
            self.drop_binding_with(prim, binding, &id);
            return Ok(());
        };
        let of_body = self
            .ir
            .geometry
            .bodies
            .iter()
            .rfind(|held| held.id == *body);
        if color.is_some() && color != of_body.and_then(|body| body.color) {
            self.tallies.display_colors.insert(prim.path.clone());
        }
        self.ir
            .model
            .tessellations
            .push(tessellation.with_of(Meshed::Body {
                body: body.clone(),
                faces: Vec::new(),
            }));
        if let Some((target, _)) = crate::schema::shading::direct_binding(prim) {
            if let Some(surface) = self.bound_surface(prim, &target) {
                self.bind_surface(
                    &surface,
                    binding,
                    cadmpeg_ir::appearance::AppearanceTarget::Tessellation(id),
                    None,
                    &prim.path,
                )?;
            }
        }
        for subset in &mesh.subsets {
            let Some(child) = self.stage.find(&subset.path) else {
                continue;
            };
            if !self.covers_subset(prim, child) {
                self.subset_material(&subset.path, &tessellation_key)?;
            }
        }
        self.admit("usd_mesh")
    }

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
        let kept = (
            geometry.curves.len(),
            geometry.surfaces.len(),
            geometry.procedural_surfaces.len(),
        );
        geometry.curves.extend(curves);
        geometry.surfaces.extend(surfaces);
        if let Err(error) = geometry.add_procedural_batch(constructions)? {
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
        self.admit("usd_brep")?;
        Ok(Ok(body))
    }
}
