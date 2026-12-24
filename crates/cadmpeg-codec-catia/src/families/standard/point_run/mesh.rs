// SPDX-License-Identifier: Apache-2.0
//! Closed solids whose display triangles name the two faces of every edge run.
//!
//! Every edge is a path through the vertices of the display mesh. The triangle
//! boundary of one face follows the path, and the boundary of a second face
//! follows it backward. The `52` rows after the surface chain state the kind of
//! each edge curve.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, PlaneSurface};
use cadmpeg_ir::geometry::{derive_reference_direction, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

use super::analytic::{
    aabb_of, collinear, decode_face, emit, in_aabb, line_form, normal_of, on_surface, parse_tables,
    ClosedSolid, CoedgeUse, CurveForm, FaceCarrier, FaceCycles, Tables, CARRIER_TOL,
};
use super::freeform::FreeformFace;
use super::{area_vector, cross, distance, dot, sub, unit, PointRunModel, Triangle};
use crate::families::standard::fbb::{self, FbbFaceRun};
use crate::families::standard::records::{
    cone_axis_without_angle, roster_uses_ffff_freeform, standard_face_bounds, PointRunPopulation,
    PointRunPopulations, StandardCurveGeometry, StandardSurfaceRecord,
};
use crate::families::standard::trim_packet::handle_width;
use crate::layout::fbb_face_row as fbb_row;
use crate::visualization_table::{VisualizationTable, VisualizationTables};

/// Stored coordinates closer to zero than this value are zero.
const ZERO_COORDINATE: f64 = 1.0e-9;

/// A mesh vertex, by the bits of its coordinates.
type Key = [u64; 3];
/// A directed side of a mesh triangle, by vertex ordinal.
type Segment = (u32, u32);

/// The display triangles of one face.
struct FaceMesh {
    triangles: Vec<Triangle>,
    /// The boundary cycles of the triangles, by vertex ordinal.
    cycles: Vec<Vec<u32>>,
}

/// The place of a boundary segment in the edge run that holds it.
struct RunStep {
    coedge: CoedgeUse,
    step: usize,
    steps: usize,
}

/// Mesh vertices by coordinates, in order of first use.
#[derive(Default)]
struct Vertices(HashMap<Key, u32>);

impl Vertices {
    fn ordinal(&mut self, point: [f64; 3]) -> Option<u32> {
        let next = u32::try_from(self.0.len()).ok()?;
        Some(*self.0.entry(key_of(point)).or_insert(next))
    }
}

pub(super) fn decode(main: &[u8], surfaces: &[u8]) -> Result<Option<PointRunModel>, CodecError> {
    let Some((solids, freeform, fitted_cones)) = assemble(main, surfaces) else {
        return Ok(None);
    };
    let sampled_edges = solids
        .iter()
        .flat_map(|solid| &solid.curves)
        .filter(|curve| matches!(curve, CurveForm::Samples { .. }))
        .count();
    let records: Vec<StandardSurfaceRecord> = freeform.iter().map(|face| face.record).collect();
    Ok(emit(&solids)?.map(|(ir, face_families)| PointRunModel {
        ir,
        face_families,
        freeform,
        assumed_freeform_core: roster_uses_ffff_freeform(surfaces, &records),
        sampled_edges,
        fitted_cones,
    }))
}

/// The solid of every face run, the faces that name a freeform carrier, and
/// the ordinals of the faces with a fitted cone.
fn assemble(
    main: &[u8],
    surfaces: &[u8],
) -> Option<(Vec<ClosedSolid>, Vec<FreeformFace>, Vec<usize>)> {
    let mut runs = Vec::new();
    for range in crate::container::fbb_run_ranges(main) {
        let run = FbbFaceRun::try_new(range.start, range.len() / fbb_row::LEN)?;
        runs.push(parse_tables(main, &run)?);
    }
    if runs.is_empty() {
        return None;
    }
    let populations = PointRunPopulations::read(surfaces);
    let displays = VisualizationTables::read(main);
    let mut solids = Vec::with_capacity(runs.len());
    let mut freeform = Vec::new();
    let mut fitted_cones = Vec::new();
    let mut faces_before = 0;
    for (index, tables) in runs.iter().enumerate() {
        let population = population_of(&runs, index, &populations.populations)?;
        let records = populations.records(population);
        let (display, chain) = displays.tables().iter().find_map(|table| {
            let chain = table.chains.iter().find(|chain| {
                chain.end == tables.face_start && chain.packets.len() == tables.face_count
            })?;
            Some((table, chain))
        })?;
        let sag = f64::from(chain.sag?);
        let mut vertices = Vertices::default();
        let mut meshes = Vec::with_capacity(chain.packets.len());
        for packet in &chain.packets {
            meshes.push(face_mesh(&mut vertices, display, packet)?);
        }
        let trims = fbb::parse_trim_chain(
            main,
            tables.face_start,
            tables.face_count,
            handle_width(display.rows.len()),
        );
        let mut faces = Vec::with_capacity(meshes.len());
        for (index, (record, mesh)) in records.iter().zip(&meshes).enumerate() {
            let frame = trims
                .as_ref()
                .and_then(|records| records.get(index)?.frame_vector)
                .map(cadmpeg_ir::units::FiniteVector::get);
            let (face, cone_is_fitted) = face_carrier(surfaces, record, mesh, frame, sag)?;
            faces.push(face);
            if cone_is_fitted {
                fitted_cones.push(faces_before + index);
            }
        }
        solids.push(solid(
            tables,
            &populations.curves(population),
            &mut vertices,
            &meshes,
            faces,
            sag,
        )?);
        for (ordinal, (record, mesh)) in records.iter().zip(meshes).enumerate() {
            if matches!(record, StandardSurfaceRecord::Freeform { .. }) {
                freeform.push(FreeformFace {
                    ordinal: faces_before + ordinal,
                    record: *record,
                    triangles: mesh.triangles,
                    sag,
                });
            }
        }
        faces_before += tables.face_count;
    }
    Some((solids, freeform, fitted_cones))
}

/// The population of run `index`: runs and populations of one key pair in
/// source order when their numbers are equal.
fn population_of<'a>(
    runs: &[Tables],
    index: usize,
    populations: &'a [PointRunPopulation],
) -> Option<&'a PointRunPopulation> {
    let key = |tables: &Tables| (tables.face_count, tables.rows.len(), tables.vertices.len());
    let wanted = key(runs.get(index)?);
    let ordinal = runs
        .get(..index)?
        .iter()
        .filter(|run| key(run) == wanted)
        .count();
    let matching: Vec<&PointRunPopulation> = populations
        .iter()
        .filter(|population| {
            (
                population.roster.faces,
                population.edges,
                population.vertices,
            ) == wanted
        })
        .collect();
    (matching.len() == runs.iter().filter(|run| key(run) == wanted).count())
        .then(|| matching.get(ordinal).copied())
        .flatten()
}

fn solid(
    tables: &Tables,
    curves: &[StandardCurveGeometry],
    vertices: &mut Vertices,
    meshes: &[FaceMesh],
    faces: Vec<FaceCarrier>,
    sag: f64,
) -> Option<ClosedSolid> {
    let ends = vertex_pairs(tables)?;
    let steps = boundary_steps(vertices, &tables.rows, meshes)?;
    let mut loops = Vec::with_capacity(meshes.len());
    for (mesh, steps) in meshes.iter().zip(&steps) {
        loops.push(face_loops(mesh, steps)?);
    }
    if !is_one_closed_shell(&loops, tables.rows.len(), meshes) {
        return None;
    }
    let mut carriers = Vec::with_capacity(tables.rows.len());
    for (row, curve) in tables.rows.iter().zip(curves) {
        carriers.push(edge_curve(row, curve, sag)?);
    }
    Some(ClosedSolid {
        mesh_face_start: Some(tables.face_start),
        vertices: tables.vertices.clone(),
        ends,
        curves: carriers,
        faces,
        loops,
    })
}

fn key_of(point: [f64; 3]) -> Key {
    point.map(|value| {
        if value.abs() < ZERO_COORDINATE {
            0.0_f64.to_bits()
        } else {
            value.to_bits()
        }
    })
}

/// The mesh of one trim packet. A triangle with a repeated corner holds no
/// area and is left out.
fn face_mesh(
    vertices: &mut Vertices,
    display: &VisualizationTable,
    packet: &[[u32; 3]],
) -> Option<FaceMesh> {
    let mut triangles = Vec::with_capacity(packet.len());
    let mut corners = Vec::with_capacity(packet.len());
    for handles in packet {
        let mut triangle = [[0.0; 3]; 3];
        let mut ordinals = [0; 3];
        for ((corner, ordinal), handle) in triangle.iter_mut().zip(&mut ordinals).zip(handles) {
            let row = display.rows.get(usize::try_from(*handle).ok()?)?;
            *corner = row.map(f64::from);
            *ordinal = vertices.ordinal(*corner)?;
        }
        let [a, b, c] = ordinals;
        if a != b && b != c && c != a {
            triangles.push(triangle);
            corners.push(ordinals);
        }
    }
    let cycles = fbb::boundary_cycles(&corners)?;
    Some(FaceMesh { triangles, cycles })
}

/// The directed segments of a boundary cycle.
fn cycle_segments(cycle: &[u32]) -> impl Iterator<Item = Segment> + '_ {
    cycle
        .iter()
        .copied()
        .zip(cycle.iter().copied().cycle().skip(1))
}

/// The carrier of `record`, tested against every vertex of the face mesh, and
/// whether it is a cone that the mesh gives.
fn face_carrier(
    surfaces: &[u8],
    record: &StandardSurfaceRecord,
    mesh: &FaceMesh,
    frame: Option<[f64; 3]>,
    sag: f64,
) -> Option<(FaceCarrier, bool)> {
    let stored = decode_face(surfaces, record);
    let cone_is_fitted = stored.is_none() && matches!(record, StandardSurfaceRecord::Analytic(_));
    let mut face = if let Some(face) = stored {
        face
    } else {
        let (aabb_center, aabb_half) = aabb_of(&standard_face_bounds(surfaces, record)?);
        let (geometry, forward) = match record {
            StandardSurfaceRecord::Analytic(prefix) => {
                let (origin, axis) = cone_axis_without_angle(surfaces, prefix)?;
                (cone_through(mesh, origin.get(), *axis.as_raw())?, true)
            }
            StandardSurfaceRecord::Freeform { forward, .. } => (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                *forward,
            ),
        };
        FaceCarrier {
            geometry,
            forward,
            aabb_center,
            aabb_half,
            plane_origin: None,
        }
    };
    let corners = || mesh.triangles.iter().flatten();
    if !corners().all(|point| in_aabb(*point, &face)) {
        return None;
    }
    if matches!(record, StandardSurfaceRecord::Freeform { .. }) {
        return Some((face, false));
    }
    let mut tolerance = CARRIER_TOL.max(sag);
    if let Some(origin) = face.plane_origin {
        tolerance = CARRIER_TOL;
        let area = mesh.triangles.iter().fold([0.0; 3], |sum, triangle| {
            let area = area_vector(triangle);
            [sum[0] + area[0], sum[1] + area[1], sum[2] + area[2]]
        });
        let normal = unit(frame.unwrap_or(area))?;
        let normal = Vector3::new(normal[0], normal[1], normal[2]);
        face.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                normal,
                derive_reference_direction(normal),
            )
            .ok()?,
        ));
    }
    let carrier = face.geometry.solved()?;
    if !corners().all(|point| {
        carrier
            .signed_distance(Point3::from(*point))
            .is_some_and(|gap| gap.abs() <= tolerance)
    }) {
        return None;
    }
    let mut agreement = 0.0;
    for triangle in &mesh.triangles {
        let [a, b, c] = *triangle;
        let center = [
            (a[0] + b[0] + c[0]) / 3.0,
            (a[1] + b[1] + c[1]) / 3.0,
            (a[2] + b[2] + c[2]) / 3.0,
        ];
        if let Some(normal) = normal_of(center, &face.geometry) {
            agreement += dot(area_vector(triangle), normal);
        }
    }
    if agreement == 0.0 || !agreement.is_finite() {
        return None;
    }
    face.forward = agreement > 0.0;
    Some((face, cone_is_fitted))
}

/// The cone on a stored axis through every vertex of the face mesh.
fn cone_through(mesh: &FaceMesh, on_axis: Point3, axis: Vector3) -> Option<SurfaceGeometry> {
    let corners = || mesh.triangles.iter().flatten();
    let section = |corner: &[f64; 3]| {
        let offset = Point3::new(corner[0], corner[1], corner[2]).vector_from(on_axis);
        let axial = offset.dot(axis);
        (axial, (offset - axis.scale(axial)).norm())
    };
    let low = corners().map(section).min_by(|a, b| a.0.total_cmp(&b.0))?;
    let high = corners().map(section).max_by(|a, b| a.0.total_cmp(&b.0))?;
    if high.0 - low.0 <= CARRIER_TOL || (high.1 - low.1).abs() <= CARRIER_TOL {
        return None;
    }
    let (small, axis_sign) = if low.1 < high.1 {
        (low, 1.0)
    } else {
        (high, -1.0)
    };
    let widening = axis.scale(axis_sign);
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        ConeSurface::try_new(
            on_axis.translated(axis, small.0),
            widening,
            derive_reference_direction(widening),
            small.1,
            1.0,
            (high.1 - low.1).abs().atan2(high.0 - low.0),
        )
        .ok()?,
    ));
    corners()
        .all(|corner| on_surface(*corner, &cone))
        .then_some(cone)
}

/// The vertex rows of both ends of every run. Each stored vertex is one point
/// and ends a run.
fn vertex_pairs(tables: &Tables) -> Option<Vec<(usize, usize)>> {
    let mut vertices = HashMap::new();
    for (index, vertex) in tables.vertices.iter().enumerate() {
        if vertices.insert(key_of(*vertex), index).is_some() {
            return None;
        }
    }
    let mut used = HashSet::new();
    let mut ends = Vec::with_capacity(tables.rows.len());
    for row in &tables.rows {
        let start = *vertices.get(&key_of(*row.first()?))?;
        let end = *vertices.get(&key_of(*row.last()?))?;
        if start == end {
            return None;
        }
        used.extend([start, end]);
        ends.push((start, end));
    }
    (used.len() == tables.vertices.len()).then_some(ends)
}

/// The edge run of every boundary segment of each face. One face boundary
/// follows every run forward, one follows it backward, and no segment is left.
fn boundary_steps(
    vertices: &mut Vertices,
    rows: &[Vec<[f64; 3]>],
    meshes: &[FaceMesh],
) -> Option<Vec<HashMap<Segment, RunStep>>> {
    let mut owners: HashMap<Segment, Vec<usize>> = HashMap::new();
    for (face, mesh) in meshes.iter().enumerate() {
        for segment in mesh.cycles.iter().flat_map(|cycle| cycle_segments(cycle)) {
            owners.entry(segment).or_default().push(face);
        }
    }
    let mut steps: Vec<HashMap<Segment, RunStep>> = meshes.iter().map(|_| HashMap::new()).collect();
    for (edge, row) in rows.iter().enumerate() {
        let mut path = Vec::with_capacity(row.len());
        for point in row {
            path.push(vertices.ordinal(*point)?);
        }
        path.dedup();
        for forward in [true, false] {
            let segments: Vec<Segment> = path.windows(2).map(|pair| (pair[0], pair[1])).collect();
            let face = one_owner(&segments, &owners)?;
            for (step, segment) in segments.iter().enumerate() {
                let place = RunStep {
                    coedge: (edge, forward),
                    step,
                    steps: segments.len(),
                };
                if steps.get_mut(face)?.insert(*segment, place).is_some() {
                    return None;
                }
            }
            path.reverse();
        }
    }
    meshes
        .iter()
        .zip(&steps)
        .all(|(mesh, steps)| mesh.cycles.iter().map(Vec::len).sum::<usize>() == steps.len())
        .then_some(steps)
}

/// The only face whose boundary holds every segment of a path.
fn one_owner(segments: &[Segment], owners: &HashMap<Segment, Vec<usize>>) -> Option<usize> {
    let mut faces = owners.get(segments.first()?)?.clone();
    for segment in segments {
        let holders = owners.get(segment)?;
        faces.retain(|face| holders.contains(face));
    }
    <[usize; 1]>::try_from(faces).ok().map(|[face]| face)
}

/// The edge uses of each boundary cycle of one face.
fn face_loops(mesh: &FaceMesh, steps: &HashMap<Segment, RunStep>) -> Option<FaceCycles> {
    let mut loops = Vec::with_capacity(mesh.cycles.len());
    for cycle in &mesh.cycles {
        let places = cycle_segments(cycle)
            .map(|segment| steps.get(&segment))
            .collect::<Option<Vec<_>>>()?;
        let mut ring = Vec::new();
        for (place, next) in places.iter().zip(places.iter().cycle().skip(1)) {
            let continues = next.coedge == place.coedge && next.step == place.step + 1;
            let ends = place.step + 1 == place.steps && next.step == 0;
            if !continues && !ends {
                return None;
            }
            if place.step == 0 {
                ring.push(place.coedge);
            }
        }
        loops.push(ring);
    }
    Some(loops)
}

/// Whether the edges join all faces and the triangles hold a positive volume.
fn is_one_closed_shell(loops: &[FaceCycles], edge_count: usize, meshes: &[FaceMesh]) -> bool {
    let mut faces_of_edge: Vec<Vec<usize>> = (0..edge_count).map(|_| Vec::new()).collect();
    for (face, rings) in loops.iter().enumerate() {
        for (edge, _) in rings.iter().flatten() {
            if let Some(faces) = faces_of_edge.get_mut(*edge) {
                faces.push(face);
            }
        }
    }
    let mut reached = HashSet::from([0]);
    let mut stack = vec![0];
    while let Some(face) = stack.pop() {
        for (edge, _) in loops.get(face).into_iter().flatten().flatten() {
            for next in faces_of_edge.get(*edge).into_iter().flatten() {
                if reached.insert(*next) {
                    stack.push(*next);
                }
            }
        }
    }
    let triangles = || meshes.iter().flat_map(|mesh| &mesh.triangles);
    let Some([origin, _, _]) = triangles().next().copied() else {
        return false;
    };
    let volume: f64 = triangles()
        .map(|[a, b, c]| dot(sub(*a, origin), cross(sub(*b, origin), sub(*c, origin))))
        .sum();
    reached.len() == loops.len() && volume > 0.0
}

fn edge_curve(row: &[[f64; 3]], curve: &StandardCurveGeometry, sag: f64) -> Option<CurveForm> {
    match curve {
        StandardCurveGeometry::Line => collinear(row).then(|| line_form(row)).flatten(),
        StandardCurveGeometry::Circle { center, radius } => {
            let center = center.get();
            circle_form(row, [center.x, center.y, center.z], radius.get())
        }
        StandardCurveGeometry::Bspline => Some(CurveForm::Samples {
            points: row.to_vec(),
            sag,
        }),
    }
}

/// The arc of a stored circle that follows the samples of `row`.
fn circle_form(row: &[[f64; 3]], center: [f64; 3], radius: f64) -> Option<CurveForm> {
    if row
        .iter()
        .any(|point| (distance(*point, center) - radius).abs() > CARRIER_TOL)
    {
        return None;
    }
    let radials: Vec<[f64; 3]> = row.iter().map(|point| sub(*point, center)).collect();
    let turns: Vec<[f64; 3]> = radials
        .windows(2)
        .map(|pair| cross(pair[0], pair[1]))
        .collect();
    let axis = unit(turns.iter().fold([0.0; 3], |sum, turn| {
        [sum[0] + turn[0], sum[1] + turn[1], sum[2] + turn[2]]
    }))?;
    if radials
        .iter()
        .any(|radial| dot(*radial, axis).abs() > CARRIER_TOL)
    {
        return None;
    }
    let mut sweep = 0.0;
    for (pair, turn) in radials.windows(2).zip(&turns) {
        let step = dot(*turn, axis).atan2(dot(pair[0], pair[1]));
        if step <= 0.0 {
            return None;
        }
        sweep += step;
    }
    let first = *radials.first()?;
    let lift = dot(first, axis);
    let reference = unit([
        first[0] - lift * axis[0],
        first[1] - lift * axis[1],
        first[2] - lift * axis[2],
    ])?;
    let curve = CircleCurve::try_new(
        Point3::new(center[0], center[1], center[2]),
        Vector3::new(axis[0], axis[1], axis[2]),
        Vector3::new(reference[0], reference[1], reference[2]),
        radius,
    )
    .ok()?;
    (sweep < std::f64::consts::TAU).then_some(CurveForm::Circle {
        curve,
        range: [0.0, sweep],
    })
}

#[cfg(test)]
mod tests;
