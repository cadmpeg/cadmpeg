// SPDX-License-Identifier: Apache-2.0
//! Closed analytic solid from one or two point-run tables, and the neutral
//! form of every point-run solid.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set::flips;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::derive_reference_direction;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use super::mesh::circle_form;
use super::{
    centroid, distance, endpoint_box_matches, fit_plane, parse_count, parse_point_row,
    point_bounds, point_run_id, polygon_normal, unit, vertex_index, DisplaySpine, PointRunModel,
    MIN_ROW_BYTES,
};
use crate::boundary_roles::{outer_boundary, project_source_point, OuterBoundary};
use crate::face_family::FaceFamilies;
use crate::families::standard::decode::classify_surface_boundaries;
use crate::families::standard::fbb::{self, FbbFaceRun, EDGE_DELIMITER};
use crate::families::standard::records::{
    decode_curved, face_sense, standard_face_bounds, unique_surface_chain, StandardFaceBounds,
    StandardSurfaceRecord,
};
use crate::nurbs::LaneRefusals;
use crate::wire::records::vertex_table;
use cadmpeg_ir::math::array::{cross, sub};

pub(super) const CARRIER_TOL: f64 = 2.0e-3;
const NEWELL_PARALLEL: f64 = 1.0e-6;

pub(super) type CoedgeUse = (usize, bool);
pub(super) type FaceRing = Vec<CoedgeUse>;
pub(super) type FaceCycles = Vec<FaceRing>;
pub(super) type ShellCycles = Vec<FaceCycles>;

pub(super) struct Tables {
    pub(super) face_start: usize,
    pub(super) face_count: usize,
    pub(super) rows: Vec<Vec<[f64; 3]>>,
    pub(super) vertices: Vec<[f64; 3]>,
}

pub(super) struct FaceCarrier {
    pub(super) geometry: SurfaceGeometry,
    pub(super) forward: bool,
    pub(super) aabb_center: [f64; 3],
    pub(super) aabb_half: [f64; 3],
    pub(super) plane_origin: Option<[f64; 3]>,
}

pub(super) enum CurveForm {
    Line {
        origin: [f64; 3],
        direction: [f64; 3],
        length: f64,
    },
    Circle {
        curve: CircleCurve,
        range: [f64; 2],
    },
    Samples {
        points: Vec<[f64; 3]>,
        sag: f64,
    },
}

pub(super) struct SolidFace {
    pub(super) geometry: SurfaceGeometry,
    pub(super) forward: bool,
    pub(super) loops: FaceCycles,
}

impl SolidFace {
    pub(super) fn new(carrier: FaceCarrier, loops: FaceCycles) -> Self {
        Self {
            geometry: carrier.geometry,
            forward: carrier.forward,
            loops,
        }
    }
}

pub(super) struct ClosedSolid {
    pub(super) mesh_face_start: Option<usize>,
    pub(super) vertices: Vec<[f64; 3]>,
    pub(super) ends: Vec<(usize, usize)>,
    pub(super) rows: Vec<Vec<[f64; 3]>>,
    pub(super) curves: Vec<CurveForm>,
    pub(super) faces: Vec<SolidFace>,
}

pub(super) fn display_spine(main: &[u8]) -> Option<DisplaySpine> {
    let tables = parse_tables(main, &fbb::largest_fbb_run(main)?)?;
    Some(DisplaySpine {
        face_start: tables.face_start,
        vertices: tables.vertices,
    })
}

pub(super) fn parse_tables(main: &[u8], run: &FbbFaceRun) -> Option<Tables> {
    parse_tables_with_mode(main, run, false)
}

pub(super) fn parse_tables_with_mode(
    main: &[u8],
    run: &FbbFaceRun,
    only_kind_one: bool,
) -> Option<Tables> {
    let face_count = run.face_count();
    if face_count == 0 {
        return None;
    }
    let mut position = run.after_faces();
    let mut kinds = Vec::new();
    let mut rows = Vec::new();
    loop {
        let header = main.get(position..position.checked_add(2)?)?;
        let kind = match header {
            [0x01, 0x01] => 1u8,
            [0x01, 0x02] if !only_kind_one => 2u8,
            _ => break,
        };
        if kinds.len() == 2 {
            return None;
        }
        if kinds == [2] {
            return None;
        }
        if kinds == [1] && kind != 2 {
            return None;
        }
        kinds.push(kind);
        position = position.checked_add(2)?;
        let count = parse_count(main, &mut position)?;
        let rest = main.get(position..)?;
        let max_count = rest.len().checked_div(MIN_ROW_BYTES)?;
        if count == 0 || count > max_count || rest.first() != Some(&0x03) {
            return None;
        }
        for _ in 0..count {
            let (points, next) = parse_point_row(main, position)?;
            rows.push(points);
            position = next;
        }
        let mut delimiters = 0usize;
        while main.get(position..)?.starts_with(&EDGE_DELIMITER) {
            position = position.checked_add(EDGE_DELIMITER.len())?;
            delimiters = delimiters.checked_add(1)?;
        }
        if delimiters == 0 {
            return None;
        }
    }
    let valid_kinds = if only_kind_one {
        kinds.as_slice() == [1]
    } else {
        kinds.as_slice() == [1] || kinds.as_slice() == [2] || kinds.as_slice() == [1, 2]
    };
    if !valid_kinds {
        return None;
    }
    let (vertices, next) = vertex_table(main, position)?;
    if vertices.is_empty() {
        return None;
    }
    if matches!(
        main.get(next..next.checked_add(2)?),
        Some(&[0x01, 0x01] | &[0x01, 0x02])
    ) {
        return None;
    }
    Some(Tables {
        face_start: run.face_start(),
        face_count,
        rows,
        vertices: vertices.into_iter().map(|at| at.get().into()).collect(),
    })
}

pub(super) fn assemble(main: &[u8], surfaces: &[u8]) -> Option<ClosedSolid> {
    let tables = parse_tables(main, &fbb::largest_fbb_run(main)?)?;
    let roster = unique_surface_chain(surfaces, tables.face_count)?;
    if roster
        .iter()
        .any(|record| matches!(record, StandardSurfaceRecord::Freeform { .. }))
    {
        return None;
    }
    let mut faces = Vec::with_capacity(roster.len());
    for record in &roster {
        faces.push(decode_face(surfaces, record)?);
    }
    let trims = fbb::parse_trim_chain(main, tables.face_start, tables.face_count, 1);
    let mut ends = Vec::with_capacity(tables.rows.len());
    let mut incident = Vec::with_capacity(tables.rows.len());
    let mut curves = Vec::with_capacity(tables.rows.len());
    let mut face_x = faces
        .iter()
        .enumerate()
        .map(|(index, face)| {
            let (center, half) = (face.aabb_center[0], face.aabb_half[0]);
            let pad = CARRIER_TOL
                .max(3.0 * f64::from(f32::EPSILON) * 1.0_f64.max(center.abs()).max(half.abs()));
            (center - half - pad, center + half + pad, index)
        })
        .collect::<Vec<_>>();
    face_x.sort_by(|a, b| a.0.total_cmp(&b.0));
    for row in &tables.rows {
        let start = vertex_index(&tables.vertices, row.first()?)?;
        let end = vertex_index(&tables.vertices, row.last()?)?;
        if start == end || distance(tables.vertices[start], tables.vertices[end]) == 0.0 {
            return None;
        }
        ends.push((start, end));
        incident.push(bind_row(row, &faces, &face_x)?);
        curves.push(curve_form(row)?);
    }
    fill_plane_normals(&mut faces, &incident, &tables.rows, trims.as_deref())?;
    let loops = face_loops(&ends, &incident, &tables.rows, &mut faces)?;
    if !endpoint_box_matches(&tables.vertices, &ends) {
        return None;
    }
    Some(ClosedSolid {
        mesh_face_start: None,
        vertices: tables.vertices,
        ends,
        rows: tables.rows,
        curves,
        faces: faces
            .into_iter()
            .zip(loops)
            .map(|(face, loops)| SolidFace::new(face, loops))
            .collect(),
    })
}

pub(super) fn aabb_of(bounds: &StandardFaceBounds) -> ([f64; 3], [f64; 3]) {
    (
        bounds.aabb_center.map(FiniteReal::get),
        bounds.aabb_half_extents.map(NonNegativeLength::get),
    )
}

pub(super) fn decode_face(surfaces: &[u8], record: &StandardSurfaceRecord) -> Option<FaceCarrier> {
    let StandardSurfaceRecord::Analytic(prefix) = record else {
        return None;
    };
    let bounds = standard_face_bounds(surfaces, record)?;
    let (aabb_center, aabb_half) = aabb_of(&bounds);
    let forward = face_sense(surfaces, prefix)?;
    if prefix.kind == crate::families::standard::records::AnalyticSurfaceKind::Plane {
        let origin = [
            bounds.sphere_center[0].get(),
            bounds.sphere_center[1].get(),
            bounds.sphere_center[2].get(),
        ];
        return Some(FaceCarrier {
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(origin[0], origin[1], origin[2]),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .ok()?,
            )),
            forward,
            aabb_center,
            aabb_half,
            plane_origin: Some(origin),
        });
    }
    Some(FaceCarrier {
        geometry: decode_curved(surfaces, prefix)?,
        forward,
        aabb_center,
        aabb_half,
        plane_origin: None,
    })
}

fn fill_plane_normals(
    faces: &mut [FaceCarrier],
    incident: &[[usize; 2]],
    rows: &[Vec<[f64; 3]>],
    trims: Option<&[crate::trim_packet::TrimRecord]>,
) -> Option<()> {
    let frames = trims.filter(|records| {
        records.len() == faces.len()
            && faces.iter().enumerate().all(|(index, face)| {
                face.plane_origin.is_none() || records[index].frame_vector.is_some()
            })
    });
    for (index, face) in faces.iter_mut().enumerate() {
        let Some(origin) = face.plane_origin else {
            continue;
        };
        let normal = if let Some(records) = frames {
            let raw = records[index].frame_vector?.get();
            unit(raw)?
        } else {
            let mut samples = Vec::new();
            for (row, hits) in rows.iter().zip(incident) {
                if hits.contains(&index) {
                    samples.extend(row.iter().copied());
                }
            }
            let (_, normal) = fit_plane(&samples)?;
            normal
        };
        for (row, hits) in rows.iter().zip(incident) {
            if !hits.contains(&index) {
                continue;
            }
            for point in row {
                if plane_gap(*point, origin, normal) > CARRIER_TOL {
                    return None;
                }
            }
        }
        let normal_v = Vector3::new(normal[0], normal[1], normal[2]);
        let surface = PlaneSurface::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            normal_v,
            derive_reference_direction(normal_v),
        )
        .ok()?;
        face.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(surface));
    }
    Some(())
}

fn bind_row(
    row: &[[f64; 3]],
    faces: &[FaceCarrier],
    face_x: &[(f64, f64, usize)],
) -> Option<[usize; 2]> {
    let (row_min_x, row_max_x) = row
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[0]), hi.max(p[0]))
        });
    let row_pad = CARRIER_TOL
        .max(3.0 * f64::from(f32::EPSILON) * 1.0_f64.max(row_min_x.abs()).max(row_max_x.abs()));
    let (row_lo, row_hi) = (row_min_x - row_pad, row_max_x + row_pad);
    let mut hits = Vec::new();
    for &(face_lo, face_hi, index) in face_x {
        if face_lo > row_hi {
            break;
        }
        if face_hi >= row_lo && row.iter().all(|point| on_face(*point, &faces[index])) {
            hits.push(index);
        }
    }
    let first = *hits.first()?;
    let second = *hits.get(1)?;
    (hits.len() == 2).then_some([first, second])
}

fn on_face(point: [f64; 3], face: &FaceCarrier) -> bool {
    in_aabb(point, face) && on_carrier(point, face)
}

pub(super) fn in_aabb(point: [f64; 3], face: &FaceCarrier) -> bool {
    point.iter().enumerate().all(|(axis, coordinate)| {
        let scale = 1.0_f64
            .max(face.aabb_center[axis].abs())
            .max(face.aabb_half[axis].abs())
            .max(coordinate.abs());
        let allow = CARRIER_TOL.max(3.0 * f64::from(f32::EPSILON) * scale);
        (coordinate - face.aabb_center[axis]).abs() <= face.aabb_half[axis] + allow
    })
}

fn on_carrier(point: [f64; 3], face: &FaceCarrier) -> bool {
    if let Some(origin) = face.plane_origin {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &face.geometry else {
            return in_aabb(point, face);
        };
        let normal = plane.frame().axis().as_raw();
        return plane_gap(point, origin, [normal.x, normal.y, normal.z]) <= CARRIER_TOL
            || (normal.x == 0.0 && normal.y == 0.0 && normal.z == 1.0);
    }
    on_surface(point, &face.geometry)
}

fn plane_gap(point: [f64; 3], origin: [f64; 3], normal: [f64; 3]) -> f64 {
    ((point[0] - origin[0]) * normal[0]
        + (point[1] - origin[1]) * normal[1]
        + (point[2] - origin[2]) * normal[2])
        .abs()
}

fn curve_form(row: &[[f64; 3]]) -> Option<CurveForm> {
    if row.len() == 2 || collinear(row) {
        return line_form(row);
    }
    fit_circle_curve(row)
}

pub(super) fn line_form(row: &[[f64; 3]]) -> Option<CurveForm> {
    let start = *row.first()?;
    let direction = sub(*row.last()?, start);
    Some(CurveForm::Line {
        origin: start,
        direction: unit(direction)?,
        length: distance(direction, [0.0; 3]),
    })
}

pub(super) fn collinear(row: &[[f64; 3]]) -> bool {
    let Some(start) = row.first().copied() else {
        return false;
    };
    let Some(end) = row.last().copied() else {
        return false;
    };
    let edge = sub(end, start);
    let length = distance(edge, [0.0; 3]);
    if length == 0.0 {
        return false;
    }
    row.iter().all(|point| {
        let offset = sub(*point, start);
        distance(cross(offset, edge), [0.0; 3]) <= CARRIER_TOL * length.max(1.0)
    })
}

fn fit_circle_curve(row: &[[f64; 3]]) -> Option<CurveForm> {
    let a = *row.first()?;
    let b = *row.get(row.len().checked_div(2)?)?;
    let c = *row.last()?;
    let ab = sub(b, a);
    let ac = sub(c, a);
    let normal = cross(ab, ac);
    let nn = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
    if nn <= 1.0e-18 {
        return None;
    }
    let ab2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
    let ac2 = ac[0] * ac[0] + ac[1] * ac[1] + ac[2] * ac[2];
    let term = [
        ab2 * ac[0] - ac2 * ab[0],
        ab2 * ac[1] - ac2 * ab[1],
        ab2 * ac[2] - ac2 * ab[2],
    ];
    let crossed = cross(term, normal);
    let center = [
        a[0] + crossed[0] / (2.0 * nn),
        a[1] + crossed[1] / (2.0 * nn),
        a[2] + crossed[2] / (2.0 * nn),
    ];
    let radius = distance(a, center);
    if radius <= CARRIER_TOL {
        return None;
    }
    circle_form(row, center, radius)
}

fn face_loops(
    ends: &[(usize, usize)],
    incident: &[[usize; 2]],
    rows: &[Vec<[f64; 3]>],
    faces: &mut [FaceCarrier],
) -> Option<ShellCycles> {
    let mut all = Vec::with_capacity(faces.len());
    let mut senses: Vec<Vec<bool>> = vec![Vec::new(); ends.len()];
    for (face_index, face) in faces.iter().enumerate() {
        let mut adjacent: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        let mut edges = Vec::new();
        for (edge, hits) in incident.iter().enumerate() {
            if !hits.contains(&face_index) {
                continue;
            }
            let (start, end) = ends[edge];
            adjacent.entry(start).or_default().push((edge, end));
            adjacent.entry(end).or_default().push((edge, start));
            edges.push(edge);
        }
        if edges.is_empty() || adjacent.values().any(|links| links.len() != 2) {
            return None;
        }
        let mut unused: BTreeSet<usize> = edges.iter().copied().collect();
        let mut loops = Vec::new();
        while let Some(&start_edge) = unused.iter().next() {
            let (start, mut next) = ends[start_edge];
            let mut edge = start_edge;
            let mut previous = start;
            let mut ring = Vec::new();
            let mut samples = Vec::new();
            loop {
                if !unused.remove(&edge) {
                    return None;
                }
                let forward = ends[edge].0 == previous;
                ring.push((edge, forward));
                append_samples(&mut samples, &rows[edge], forward);
                if next == start {
                    break;
                }
                let links = adjacent.get(&next)?;
                let step = links.iter().find(|(candidate, _)| *candidate != edge)?;
                previous = next;
                edge = step.0;
                next = step.1;
                if ring.len() > edges.len() {
                    return None;
                }
            }
            if ring.len() < 2 {
                return None;
            }
            orient_loop(&mut ring, &samples, face);
            loops.push(ring);
        }
        if loops.is_empty() {
            return None;
        }
        let outer = directing_ring(&face.geometry, &loops, rows)?;
        for (index, ring) in loops.iter_mut().enumerate() {
            if index != outer {
                reverse_ring(ring);
            }
        }
        all.push(loops);
    }
    orient_shell(&mut all, ends)?;
    for loops in &all {
        for ring in loops {
            for (edge, forward) in ring {
                senses.get_mut(*edge)?.push(*forward);
            }
        }
    }
    if senses
        .iter()
        .any(|pair| pair.len() != 2 || pair.first().copied() == pair.get(1).copied())
    {
        return None;
    }
    assign_face_senses(faces, &all, rows)?;
    Some(all)
}

fn reverse_ring(ring: &mut [CoedgeUse]) {
    ring.reverse();
    for step in ring.iter_mut() {
        step.1 = !step.1;
    }
}

fn loop_samples(ring: &[CoedgeUse], rows: &[Vec<[f64; 3]>]) -> Option<Vec<[f64; 3]>> {
    let mut samples = Vec::new();
    for &(edge, forward) in ring {
        append_samples(&mut samples, rows.get(edge)?, forward);
    }
    samples.pop();
    (samples.len() >= 3).then_some(samples)
}

fn ring_polygons(
    geometry: &SurfaceGeometry,
    loops: &[FaceRing],
    rows: &[Vec<[f64; 3]>],
) -> Vec<Vec<Point3>> {
    let plane = match geometry.solved() {
        Some(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
        _ => None,
    };
    loops
        .iter()
        .map(|ring| {
            loop_samples(ring, rows)
                .into_iter()
                .flatten()
                .map(Point3::from)
                .map(|point| match plane {
                    Some(plane) => project_source_point(point, plane),
                    None => Some(point),
                })
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
        })
        .collect()
}

fn directing_ring(
    geometry: &SurfaceGeometry,
    loops: &[FaceRing],
    rows: &[Vec<[f64; 3]>],
) -> Option<usize> {
    if let OuterBoundary::At(outer) =
        outer_boundary(geometry, &ring_polygons(geometry, loops, rows))
    {
        return Some(outer);
    }
    let span = |ring: &FaceRing| {
        loop_samples(ring, rows)
            .and_then(|samples| point_bounds(&samples))
            .map_or(0.0, |[x, y, z, u, v, w]| distance([x, y, z], [u, v, w]))
    };
    loops
        .iter()
        .map(span)
        .enumerate()
        .rev()
        .max_by(|left, right| left.1.total_cmp(&right.1))
        .map(|(index, _)| index)
}

fn assign_face_senses(
    faces: &mut [FaceCarrier],
    loops: &[FaceCycles],
    rows: &[Vec<[f64; 3]>],
) -> Option<()> {
    for (face, face_loops) in faces.iter_mut().zip(loops) {
        let outer = &face_loops[directing_ring(&face.geometry, face_loops, rows)?];
        let samples = loop_samples(outer, rows)?;
        let newell = polygon_normal(&samples)?;
        let normal = sense_normal(face, newell)?;
        let alignment = newell[0] * normal[0] + newell[1] * normal[1] + newell[2] * normal[2];
        if !alignment.is_finite() || alignment == 0.0 {
            return None;
        }
        face.forward = alignment > 0.0;
    }
    Some(())
}

fn sense_normal(face: &FaceCarrier, newell: [f64; 3]) -> Option<[f64; 3]> {
    let length = distance(newell, [0.0; 3]);
    if let Some(normal) = normal_of(face.aabb_center, &face.geometry) {
        let alignment = newell[0] * normal[0] + newell[1] * normal[1] + newell[2] * normal[2];
        if alignment.is_finite() && alignment.abs() > NEWELL_PARALLEL * length {
            return Some(normal);
        }
    }
    let direction = unit(newell)?;
    let step = face
        .aabb_half
        .iter()
        .copied()
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let offset = [
        face.aabb_center[0] + direction[0] * step,
        face.aabb_center[1] + direction[1] * step,
        face.aabb_center[2] + direction[2] * step,
    ];
    normal_of(offset, &face.geometry)
}

fn orient_shell(faces: &mut [FaceCycles], ends: &[(usize, usize)]) -> Option<()> {
    let mut uses: Vec<Vec<(usize, bool)>> = vec![Vec::new(); ends.len()];
    for (face, loops) in faces.iter().enumerate() {
        for ring in loops {
            for (edge, forward) in ring {
                uses.get_mut(*edge)?.push((face, *forward));
            }
        }
    }
    let pairs = uses
        .iter()
        .map(|uses| match uses[..] {
            [(first, along), (second, other)] => Some((first, second, along == other)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let unfixed = faces.iter().map(|_| None).collect::<Vec<_>>();
    let found = flips(&unfixed, pairs);
    if !found.conflicts.is_empty() || found.groups.iter().any(|group| *group != 0) {
        return None;
    }
    for (face, loops) in faces.iter_mut().enumerate() {
        if !found.flipped[face] {
            continue;
        }
        for ring in loops {
            reverse_ring(ring);
        }
    }
    Some(())
}

fn append_samples(samples: &mut Vec<[f64; 3]>, row: &[[f64; 3]], forward: bool) {
    if forward {
        if samples.is_empty() {
            samples.extend(row.iter().copied());
        } else {
            samples.extend(row.iter().skip(1).copied());
        }
    } else if samples.is_empty() {
        samples.extend(row.iter().rev().copied());
    } else {
        samples.extend(row.iter().rev().skip(1).copied());
    }
}

fn orient_loop(ring: &mut [CoedgeUse], samples: &[[f64; 3]], face: &FaceCarrier) {
    let Some(newell) = polygon_normal(samples) else {
        return;
    };
    let length = distance(newell, [0.0; 3]);
    let Some(center) = centroid(samples) else {
        return;
    };
    let Some(normal) = normal_of(center, &face.geometry) else {
        return;
    };
    let alignment = newell[0] * normal[0] + newell[1] * normal[1] + newell[2] * normal[2];
    if !alignment.is_finite() || alignment.abs() <= NEWELL_PARALLEL * length {
        return;
    }
    if alignment < 0.0 {
        reverse_ring(ring);
    }
}

pub(super) fn normal_of(point: [f64; 3], geometry: &SurfaceGeometry) -> Option<[f64; 3]> {
    let normal = geometry.solved()?.normal_at(point.into())?;
    Some((*normal.as_raw()).into())
}

#[derive(Default)]
struct Emitted {
    vertices: usize,
    edges: usize,
    faces: usize,
}

pub(super) fn emit(solids: &[ClosedSolid]) -> Result<Option<PointRunModel>, CodecError> {
    let mut ir = CadIr::empty();
    let mut refusal = LaneRefusals::new();
    let mut face_families = FaceFamilies::default();
    let mut emitted = Emitted::default();
    for (body, solid) in solids.iter().enumerate() {
        if emit_boundary(&mut ir, solid, &emitted)?.is_none()
            || emit_faces(
                &mut ir,
                &mut face_families,
                &mut refusal,
                solid,
                body,
                &emitted,
            )?
            .is_none()
        {
            return Ok(None);
        }
        emitted.vertices = emitted
            .vertices
            .checked_add(solid.vertices.len())
            .ok_or_else(|| CodecError::malformed("point-run vertex count overflow"))?;
        emitted.edges = emitted
            .edges
            .checked_add(solid.ends.len())
            .ok_or_else(|| CodecError::malformed("point-run edge count overflow"))?;
        emitted.faces = emitted
            .faces
            .checked_add(solid.faces.len())
            .ok_or_else(|| CodecError::malformed("point-run face count overflow"))?;
        let shell_id = point_run_id::<ShellId>("shell", body)?;
        let region_id = point_run_id::<RegionId>("region", body)?;
        let body_id = point_run_id::<BodyId>("body", body)?;
        ir.geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        ir.geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        ir.geometry.bodies.push(Body::new(body_id, BodyKind::Solid));
    }
    ir.finalize();
    Ok(Some(PointRunModel {
        ir,
        face_families,
        freeform: Vec::new(),
        assumed_freeform_core: false,
        sampled_edges: 0,
        fitted_cones: Vec::new(),
        losses: refusal.take_notes(),
    }))
}

fn emit_boundary(
    ir: &mut CadIr,
    solid: &ClosedSolid,
    before: &Emitted,
) -> Result<Option<()>, CodecError> {
    for (index, point) in solid.vertices.iter().enumerate() {
        let index = before
            .vertices
            .checked_add(index)
            .ok_or_else(|| CodecError::malformed("point-run vertex index overflow"))?;
        let Some(position) = FinitePoint3::new(Point3::new(point[0], point[1], point[2])) else {
            return Ok(None);
        };
        let point_id = point_run_id::<PointId>("point", index)?;
        ir.geometry
            .points
            .push(Point::new(point_id.clone(), position, None));
        ir.geometry.vertices.push(Vertex::new(
            point_run_id::<VertexId>("vertex", index)?,
            point_id,
        ));
    }
    for (index, (curve, (start, end))) in solid.curves.iter().zip(&solid.ends).enumerate() {
        let index = before
            .edges
            .checked_add(index)
            .ok_or_else(|| CodecError::malformed("point-run edge index overflow"))?;
        let curve_id = point_run_id::<CurveId>("curve", index)?;
        let Some((geometry, range)) = curve_geometry(curve) else {
            return Ok(None);
        };
        ir.geometry.curves.push(Curve::new(
            curve_id.clone(),
            CurveGeometry::Solved(geometry),
        ));
        let Ok(carrier) = EdgeCarrier::new(Some(curve_id), Some(range)) else {
            return Ok(None);
        };
        let start_vertex = before
            .vertices
            .checked_add(*start)
            .ok_or_else(|| CodecError::malformed("point-run edge start index overflow"))?;
        let end_vertex = before
            .vertices
            .checked_add(*end)
            .ok_or_else(|| CodecError::malformed("point-run edge end index overflow"))?;
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                point_run_id::<VertexId>("vertex", start_vertex)?,
                point_run_id::<VertexId>("vertex", end_vertex)?,
            )),
            ..Edge::new(point_run_id::<EdgeId>("edge", index)?, carrier)
        });
    }
    Ok(Some(()))
}

fn curve_geometry(curve: &CurveForm) -> Option<(SolvedCurveGeometry, [f64; 2])> {
    match curve {
        CurveForm::Line {
            origin,
            direction,
            length,
        } => {
            let line = LineCurve::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(direction[0], direction[1], direction[2]),
            )
            .ok()?;
            Some((SolvedCurveGeometry::Line(line), [0.0, *length]))
        }
        CurveForm::Circle { curve, range } => Some((SolvedCurveGeometry::Circle(*curve), *range)),
        CurveForm::Samples { points, sag } => {
            let last = f64_from_index(points.len().checked_sub(1)?)?;
            let points: Vec<Point3> = points
                .iter()
                .map(|point| Point3::new(point[0], point[1], point[2]))
                .collect();
            let samples = PolylineSamples::Unparameterized {
                points: points.try_into().ok()?,
            };
            let polyline = PolylineCurve::new(samples, *sag).ok()?;
            Some((SolvedCurveGeometry::Polyline(polyline), [0.0, last]))
        }
    }
}

fn emit_faces(
    ir: &mut CadIr,
    face_families: &mut FaceFamilies,
    refusal: &mut LaneRefusals,
    solid: &ClosedSolid,
    body: usize,
    before: &Emitted,
) -> Result<Option<()>, CodecError> {
    let shell_id = point_run_id::<ShellId>("shell", body)?;
    let first_coedge = ir.geometry.coedges.len();
    for (ordinal, face) in solid.faces.iter().enumerate() {
        let face_index = before
            .faces
            .checked_add(ordinal)
            .ok_or_else(|| CodecError::malformed("point-run face index overflow"))?;
        let surface_id = point_run_id::<SurfaceId>("surface", face_index)?;
        ir.geometry
            .surfaces
            .push(Surface::new(surface_id.clone(), face.geometry.clone()));
        let face_id = point_run_id::<FaceId>("face", face_index)?;
        let mut boundaries = Vec::with_capacity(face.loops.len());
        let polygons = ring_polygons(&face.geometry, &face.loops, &solid.rows);
        for (loop_index, (ring, polygon)) in face.loops.iter().zip(polygons).enumerate() {
            let loop_id = point_run_id::<LoopId>("loop", format!("{face_index}:{loop_index}"))?;
            let mut coedge_ids = Vec::with_capacity(ring.len());
            for ordinal in 0..ring.len() {
                coedge_ids.push(point_run_id::<CoedgeId>(
                    "coedge",
                    format!("{face_index}:{loop_index}:{ordinal}"),
                )?);
            }
            let Ok(boundary) = LoopRing::new(coedge_ids.clone(), Vec::new()) else {
                return Ok(None);
            };
            for ((edge, forward), coedge_id) in ring.iter().zip(coedge_ids) {
                let edge_index = before
                    .edges
                    .checked_add(*edge)
                    .ok_or_else(|| CodecError::malformed("point-run coedge edge index overflow"))?;
                ir.geometry.coedges.push(Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    point_run_id::<EdgeId>("edge", edge_index)?,
                    coedge_id,
                    if *forward {
                        Sense::Forward
                    } else {
                        Sense::Reversed
                    },
                ));
            }
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face_id.clone(),
                boundary: LoopBoundary::Ring(boundary),
            });
            boundaries.push((loop_id, polygon));
        }
        let loops = classify_surface_boundaries(&face.geometry, &boundaries, refusal);
        match solid.mesh_face_start {
            Some(start) => {
                face_families.record_mesh_bound(face_id.clone(), start, ordinal, face_index)?;
            }
            None => face_families.record_point_run(face_id.clone(), face_index)?,
        }
        ir.geometry.faces.push(Face::new(
            face_id,
            shell_id.clone(),
            surface_id,
            if face.forward {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            loops,
        ));
    }
    radial_rings::link(&mut ir.geometry.coedges[first_coedge..]);
    Ok(Some(()))
}

pub(crate) fn on_surface(point: [f64; 3], geometry: &SurfaceGeometry) -> bool {
    geometry
        .solved()
        .and_then(|solved| solved.signed_distance(Point3::from(point)))
        .is_some_and(|gap| gap.abs() <= CARRIER_TOL)
}

#[cfg(test)]
mod tests {
    use super::{emit, ClosedSolid, CurveForm, SolidFace};
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface, TorusSurface};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::FaceLoops;

    const ORIGIN: Point3 = Point3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    fn axes() -> [Vector3; 2] {
        [Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)]
    }

    fn arc(radius: f64, z: f64, from: f64, to: f64) -> Vec<[f64; 3]> {
        (0..=16)
            .map(|step| {
                let angle = from + (to - from) * f64::from(step) / 16.0;
                [radius * angle.cos(), radius * angle.sin(), z]
            })
            .collect()
    }

    fn full_circle(radius: f64, z: f64) -> Vec<Vec<[f64; 3]>> {
        let half = std::f64::consts::PI;
        vec![arc(radius, z, 0.0, half), arc(radius, z, half, 2.0 * half)]
    }

    fn roles(
        geometry: SolvedSurfaceGeometry,
        rings: &[Vec<Vec<[f64; 3]>>],
    ) -> Option<(usize, Vec<usize>)> {
        let mut solid = ClosedSolid {
            mesh_face_start: None,
            vertices: Vec::new(),
            ends: Vec::new(),
            rows: Vec::new(),
            curves: Vec::new(),
            faces: Vec::new(),
        };
        let mut loops = Vec::new();
        for ring in rings {
            let first = solid.vertices.len();
            loops.push((0..ring.len()).map(|edge| (first + edge, true)).collect());
            for (edge, row) in ring.iter().enumerate() {
                solid.vertices.push(row[0]);
                solid
                    .ends
                    .push((first + edge, first + (edge + 1) % ring.len()));
                solid.curves.push(CurveForm::Samples {
                    points: row.clone(),
                    sag: 0.1,
                });
                solid.rows.push(row.clone());
            }
        }
        solid.faces.push(SolidFace {
            geometry: SurfaceGeometry::Solved(geometry),
            forward: true,
            loops,
        });
        let model = emit(&[solid]).expect("identities").expect("solid");
        let geometry = &model.ir.geometry;
        let place = |id: &cadmpeg_ir::ids::LoopId| {
            geometry
                .loops
                .iter()
                .position(|item| item.id == *id)
                .expect("loop")
        };
        match &geometry.faces[0].loops {
            FaceLoops::Classified { outer, inner } => {
                Some((place(outer), inner.iter().map(place).collect()))
            }
            loops => {
                assert_eq!(loops.stated().count(), rings.len());
                None
            }
        }
    }

    #[test]
    fn a_hole_with_a_wider_box_of_vertices_than_the_outer_loop_is_a_hole() {
        let [axis, reference] = axes();
        let plane = PlaneSurface::try_new(ORIGIN, axis, reference).expect("plane");
        let flat = 0.1_f64.asin();
        let round = arc(10.0, 0.0, flat, std::f64::consts::TAU - flat);
        let chord = vec![round[16], round[0]];
        let corners = [
            [-2.5, -2.5, 0.0],
            [2.5, -2.5, 0.0],
            [2.5, 2.5, 0.0],
            [-2.5, 2.5, 0.0],
        ];
        let hole = (0..4)
            .map(|side| vec![corners[side], corners[(side + 1) % 4]])
            .collect();
        assert_eq!(
            roles(
                SolvedSurfaceGeometry::Plane(plane),
                &[hole, vec![round, chord]]
            ),
            Some((1, vec![0]))
        );
    }

    #[test]
    fn a_band_between_two_rims_states_no_outer_loop() {
        let [axis, reference] = axes();
        let cylinder = CylinderSurface::try_new(ORIGIN, axis, reference, 1.0).expect("cylinder");
        let rims = [full_circle(1.0, 0.0), full_circle(1.0, 3.0)];
        assert_eq!(
            roles(SolvedSurfaceGeometry::Cylinder(cylinder), &rims),
            None
        );

        let torus = TorusSurface::try_new(ORIGIN, axis, reference, 5.0, 1.0).expect("torus");
        let rims = [full_circle(5.0, -1.0), full_circle(5.0, 1.0)];
        assert_eq!(roles(SolvedSurfaceGeometry::Torus(torus), &rims), None);
    }
}
