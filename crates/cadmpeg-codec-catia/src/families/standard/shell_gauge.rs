//! Closed-shell loop gauge from signed volume.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, LoopId, PointId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::{AnchoredVertexUse, LoopBoundary, Sense};

const MIN_CLOSED_SHELL_VOLUME_MM3: f64 = 1.0e-3;
const DETERMINABLE_DOT: f64 = 0.9;
const EDGE_SAMPLES: usize = 8;
const EDGE_SAMPLE_LAST: u32 = 7;
const RAY_PARALLEL_DET: f64 = 1.0e-12;
const RAY_HIT_EPSILON: f64 = 1.0e-9;

/// Choose the remaining global reversal of every closed standard shell from
/// signed volume, after the planar and revolution winding repairs.
pub(super) fn orient_closed_shell_gauges<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let admission = admission.into();
    let index = IrIndex::new(ir);
    let mut shells = Vec::new();
    for shell in &ir.geometry.shells {
        let faces: Vec<usize> = ir
            .geometry
            .faces
            .iter()
            .enumerate()
            .filter(|(_, face)| face.shell == shell.id)
            .map(|(face_index, _)| face_index)
            .collect();
        if faces.is_empty() || !shell_closed(ir, &index, &faces) {
            continue;
        }
        let Some(rings) = shell_rings(admission, ir, &index, &faces)? else {
            continue;
        };
        let Some(volume) = signed_volume(&rings) else {
            continue;
        };
        let Some(centroid) = rings_centroid(&rings) else {
            continue;
        };
        let body = ir
            .geometry
            .regions
            .iter()
            .find(|region| region.id == shell.region)
            .map(|region| region.body.clone());
        shells.push(ClosedShell {
            id: shell.id.clone(),
            body,
            faces,
            rings,
            volume,
            centroid,
        });
    }
    let voids = void_shells(&shells);
    let mut reverse = Vec::new();
    for (shell_index, shell) in shells.iter().enumerate() {
        if shell.volume.abs() <= MIN_CLOSED_SHELL_VOLUME_MM3 {
            continue;
        }
        let want_positive = !voids[shell_index];
        if (shell.volume > 0.0) == want_positive {
            continue;
        }
        if !every_determinable_face_disagrees(admission, ir, &index, &shell.faces)? {
            continue;
        }
        reverse.push(shell.id.clone());
    }
    for shell_id in reverse {
        reverse_shell_loops(ir, &shell_id)?;
    }
    Ok(())
}

struct ClosedShell {
    id: ShellId,
    body: Option<BodyId>,
    faces: Vec<usize>,
    rings: Vec<Vec<[f64; 3]>>,
    volume: f64,
    centroid: [f64; 3],
}

struct IrIndex {
    loops: HashMap<LoopId, usize>,
    coedges: HashMap<CoedgeId, usize>,
    edges: HashMap<EdgeId, usize>,
    vertices: HashMap<VertexId, usize>,
    points: HashMap<PointId, usize>,
    curves: HashMap<CurveId, usize>,
    surfaces: HashMap<SurfaceId, usize>,
}

impl IrIndex {
    fn new(ir: &CadIr) -> Self {
        Self {
            loops: ir
                .geometry
                .loops
                .iter()
                .enumerate()
                .map(|(index, loop_)| (loop_.id.clone(), index))
                .collect(),
            coedges: ir
                .geometry
                .coedges
                .iter()
                .enumerate()
                .map(|(index, coedge)| (coedge.id.clone(), index))
                .collect(),
            edges: ir
                .geometry
                .edges
                .iter()
                .enumerate()
                .map(|(index, edge)| (edge.id.clone(), index))
                .collect(),
            vertices: ir
                .geometry
                .vertices
                .iter()
                .enumerate()
                .map(|(index, vertex)| (vertex.id.clone(), index))
                .collect(),
            points: ir
                .geometry
                .points
                .iter()
                .enumerate()
                .map(|(index, point)| (point.id.clone(), index))
                .collect(),
            curves: ir
                .geometry
                .curves
                .iter()
                .enumerate()
                .map(|(index, curve)| (curve.id.clone(), index))
                .collect(),
            surfaces: ir
                .geometry
                .surfaces
                .iter()
                .enumerate()
                .map(|(index, surface)| (surface.id.clone(), index))
                .collect(),
        }
    }
}

fn shell_closed(ir: &CadIr, index: &IrIndex, faces: &[usize]) -> bool {
    let mut uses = HashMap::<EdgeId, usize>::new();
    for &face_index in faces {
        let Some(face) = ir.geometry.faces.get(face_index) else {
            return false;
        };
        for loop_id in face.loops.stated() {
            let Some(&loop_index) = index.loops.get(loop_id) else {
                return false;
            };
            let LoopBoundary::Ring(ring) = &ir.geometry.loops[loop_index].boundary else {
                continue;
            };
            for coedge_id in ring.coedges() {
                let Some(&coedge_index) = index.coedges.get(coedge_id) else {
                    return false;
                };
                *uses
                    .entry(ir.geometry.coedges[coedge_index].edge.clone())
                    .or_default() += 1;
            }
        }
    }
    !uses.is_empty() && uses.values().all(|&count| count == 2)
}

fn shell_rings<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    faces: &[usize],
) -> Result<Option<Vec<Vec<[f64; 3]>>>, CodecError> {
    let mut rings = Vec::new();
    for &face_index in faces {
        let Some(face) = ir.geometry.faces.get(face_index) else {
            return Ok(None);
        };
        for loop_id in face.loops.stated() {
            let Some(ring) = loop_ring(admission, ir, index, loop_id)? else {
                return Ok(None);
            };
            rings.push(ring);
        }
    }
    Ok((!rings.is_empty()).then_some(rings))
}

fn loop_ring<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    loop_id: &LoopId,
) -> Result<Option<Vec<[f64; 3]>>, CodecError> {
    let Some(&loop_index) = index.loops.get(loop_id) else {
        return Ok(None);
    };
    let LoopBoundary::Ring(ring) = &ir.geometry.loops[loop_index].boundary else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for coedge_id in ring.coedges() {
        let Some(mut samples) = sample_coedge(admission, ir, index, coedge_id)? else {
            return Ok(None);
        };
        if !points.is_empty() {
            samples.remove(0);
        }
        points.extend(samples);
    }
    if points.len() >= 2 && points.first() == points.last() {
        points.pop();
    }
    Ok((points.len() >= 3).then_some(points))
}

fn sample_coedge<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    coedge_id: &CoedgeId,
) -> Result<Option<Vec<[f64; 3]>>, CodecError> {
    let Some(&coedge_index) = index.coedges.get(coedge_id) else {
        return Ok(None);
    };
    let Some(coedge) = ir.geometry.coedges.get(coedge_index) else {
        return Ok(None);
    };
    let Some(&edge_index) = index.edges.get(&coedge.edge) else {
        return Ok(None);
    };
    let Some(edge) = ir.geometry.edges.get(edge_index) else {
        return Ok(None);
    };
    let reversed = matches!(coedge.sense, Sense::Reversed);
    if let (Some(curve_id), Some(range)) = (edge.curve(), edge.param_range()) {
        if let Some(curve) = index.curves.get(curve_id).map(|&i| &ir.geometry.curves[i]) {
            let [start, end] = range.get();
            let mut samples = Vec::with_capacity(EDGE_SAMPLES);
            let mut sampled = true;
            for step in 0..EDGE_SAMPLES {
                let Ok(step) = u32::try_from(step) else {
                    sampled = false;
                    break;
                };
                let fraction = f64::from(step) / f64::from(EDGE_SAMPLE_LAST);
                let parameter = start + (end - start) * fraction;
                match cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(admission, &curve.geometry, parameter),
                )?) {
                    Ok(Some(point)) => {
                        let point = point.get();
                        samples.push([point.x, point.y, point.z]);
                    }
                    Ok(None) => {
                        sampled = false;
                        break;
                    }
                    Err(limit) => return Err(limit.into()),
                }
            }
            if sampled {
                if reversed {
                    samples.reverse();
                }
                return Ok(Some(samples));
            }
        }
    }
    let Some(ends) = edge.ends.as_ref() else {
        return Ok(None);
    };
    let (start, end) = if reversed {
        (&ends.end, &ends.start)
    } else {
        (&ends.start, &ends.end)
    };
    let (Some(start), Some(end)) = (vertex_point(ir, index, start), vertex_point(ir, index, end))
    else {
        return Ok(None);
    };
    Ok(Some(vec![start, end]))
}

fn vertex_point(ir: &CadIr, index: &IrIndex, vertex_id: &VertexId) -> Option<[f64; 3]> {
    let vertex = ir.geometry.vertices.get(*index.vertices.get(vertex_id)?)?;
    let point = ir.geometry.points.get(*index.points.get(&vertex.point)?)?;
    let position = point.position().get();
    Some([position.x, position.y, position.z])
}

fn signed_volume(rings: &[Vec<[f64; 3]>]) -> Option<f64> {
    let origin = rings_centroid(rings)?;
    let mut six = 0.0;
    for ring in rings {
        if ring.len() < 3 {
            continue;
        }
        let anchor = sub(ring[0], origin);
        for index in 0..ring.len() {
            let current = sub(ring[index], origin);
            let next = sub(ring[(index + 1) % ring.len()], origin);
            six += dot(anchor, cross(sub(current, anchor), sub(next, anchor)));
        }
    }
    six.is_finite().then_some(six / 6.0)
}

fn rings_centroid(rings: &[Vec<[f64; 3]>]) -> Option<[f64; 3]> {
    let mut sum = [0.0; 3];
    let mut count = 0usize;
    for ring in rings {
        for point in ring {
            sum[0] += point[0];
            sum[1] += point[1];
            sum[2] += point[2];
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let Ok(count) = u32::try_from(count) else {
        return None;
    };
    let inv = 1.0 / f64::from(count);
    Some([sum[0] * inv, sum[1] * inv, sum[2] * inv])
}

fn void_shells(shells: &[ClosedShell]) -> Vec<bool> {
    let mut voids = vec![false; shells.len()];
    for (index, shell) in shells.iter().enumerate() {
        for (other, candidate) in shells.iter().enumerate() {
            if index == other
                || shell.body.is_none()
                || candidate.body != shell.body
                || candidate.volume.abs() <= shell.volume.abs()
            {
                continue;
            }
            if point_in_rings(&candidate.rings, shell.centroid) {
                voids[index] = true;
                break;
            }
        }
    }
    voids
}

fn point_in_rings(rings: &[Vec<[f64; 3]>], point: [f64; 3]) -> bool {
    for direction in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        if let Some(inside) = ray_inside_rings(rings, point, direction) {
            return inside;
        }
    }
    false
}

fn ray_inside_rings(
    rings: &[Vec<[f64; 3]>],
    origin: [f64; 3],
    direction: [f64; 3],
) -> Option<bool> {
    let mut hits = 0usize;
    for ring in rings {
        if ring.len() < 3 {
            continue;
        }
        for index in 1..ring.len() - 1 {
            match ray_hits_triangle(origin, direction, ring[0], ring[index], ring[index + 1]) {
                TriangleHit::Miss => {}
                TriangleHit::Hit => hits += 1,
                TriangleHit::Unstable => return None,
            }
        }
    }
    Some(hits % 2 == 1)
}

enum TriangleHit {
    Miss,
    Hit,
    Unstable,
}

fn ray_hits_triangle(
    origin: [f64; 3],
    direction: [f64; 3],
    first: [f64; 3],
    second: [f64; 3],
    third: [f64; 3],
) -> TriangleHit {
    let edge_first = sub(second, first);
    let edge_second = sub(third, first);
    let pvec = cross(direction, edge_second);
    let det = dot(edge_first, pvec);
    if det.abs() <= RAY_PARALLEL_DET {
        return TriangleHit::Miss;
    }
    let inv = 1.0 / det;
    let tvec = sub(origin, first);
    let bary_first = dot(tvec, pvec) * inv;
    if !(0.0..=1.0).contains(&bary_first) {
        return TriangleHit::Miss;
    }
    let qvec = cross(tvec, edge_first);
    let bary_second = dot(direction, qvec) * inv;
    if bary_second < 0.0 || bary_first + bary_second > 1.0 {
        return TriangleHit::Miss;
    }
    let distance = dot(edge_second, qvec) * inv;
    if distance <= RAY_HIT_EPSILON {
        return TriangleHit::Miss;
    }
    if bary_first <= RAY_HIT_EPSILON
        || bary_second <= RAY_HIT_EPSILON
        || (bary_first + bary_second) >= 1.0 - RAY_HIT_EPSILON
    {
        return TriangleHit::Unstable;
    }
    TriangleHit::Hit
}

fn every_determinable_face_disagrees<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    faces: &[usize],
) -> Result<bool, CodecError> {
    let mut saw = false;
    for &face_index in faces {
        let Some(face) = ir.geometry.faces.get(face_index) else {
            continue;
        };
        let Some(loop_id) = face.loops.stated().next() else {
            continue;
        };
        let Some(ring) = loop_ring(admission, ir, index, loop_id)? else {
            continue;
        };
        let Some(loop_normal) = unit(newell(&ring)) else {
            continue;
        };
        let Some(oriented) = face_oriented_normal(ir, index, face_index, ring[0]) else {
            continue;
        };
        let alignment = dot(loop_normal, oriented);
        if alignment.abs() < DETERMINABLE_DOT {
            continue;
        }
        saw = true;
        if alignment > 0.0 {
            return Ok(false);
        }
    }
    Ok(saw)
}

fn face_oriented_normal(
    ir: &CadIr,
    index: &IrIndex,
    face_index: usize,
    point: [f64; 3],
) -> Option<[f64; 3]> {
    let face = ir.geometry.faces.get(face_index)?;
    let surface = ir
        .geometry
        .surfaces
        .get(*index.surfaces.get(&face.surface)?)?;
    let chart = chart_normal(&surface.geometry, point)?;
    let sense = if matches!(face.sense, Sense::Reversed) {
        -1.0
    } else {
        1.0
    };
    unit(scale(chart, sense))
}

fn chart_normal(geometry: &SurfaceGeometry, point: [f64; 3]) -> Option<[f64; 3]> {
    let solved = geometry.solved()?;
    match solved {
        SolvedSurfaceGeometry::Plane(plane) => {
            let normal = plane.frame().axis().as_raw();
            Some([normal.x, normal.y, normal.z])
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => radial_normal(
            point,
            cylinder.origin().get(),
            cylinder.frame().axis().as_raw(),
        ),
        SolvedSurfaceGeometry::Cone(cone) => {
            radial_normal(point, cone.origin().get(), cone.frame().axis().as_raw())
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let center = sphere.center().get();
            unit([
                point[0] - center.x,
                point[1] - center.y,
                point[2] - center.z,
            ])
        }
        _ => None,
    }
}

fn radial_normal(
    point: [f64; 3],
    origin: cadmpeg_ir::math::Point3,
    axis: &cadmpeg_ir::math::Vector3,
) -> Option<[f64; 3]> {
    let axis = unit([axis.x, axis.y, axis.z])?;
    let delta = [
        point[0] - origin.x,
        point[1] - origin.y,
        point[2] - origin.z,
    ];
    let axial = dot(delta, axis);
    unit([
        delta[0] - axis[0] * axial,
        delta[1] - axis[1] * axial,
        delta[2] - axis[2] * axial,
    ])
}

fn reverse_shell_loops(ir: &mut CadIr, shell_id: &ShellId) -> Result<(), CodecError> {
    let loop_ids: Vec<LoopId> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| &face.shell == shell_id)
        .flat_map(|face| face.loops.stated().cloned())
        .collect();
    for loop_id in loop_ids {
        reverse_loop(ir, &loop_id)?;
    }
    Ok(())
}

fn reverse_loop(ir: &mut CadIr, loop_id: &LoopId) -> Result<(), CodecError> {
    let Some(loop_index) = ir
        .geometry
        .loops
        .iter()
        .position(|loop_| &loop_.id == loop_id)
    else {
        return Ok(());
    };
    let LoopBoundary::Ring(ring) = &ir.geometry.loops[loop_index].boundary else {
        return Ok(());
    };
    let mut coedge_ids = ring.coedges().to_vec();
    let had_vertex_uses = !ring.vertex_uses().is_empty();
    let previous_uses = ring.vertex_uses().to_vec();
    coedge_ids.reverse();
    let coedge_index: HashMap<_, _> = ir
        .geometry
        .coedges
        .iter()
        .enumerate()
        .map(|(index, coedge)| (coedge.id.clone(), index))
        .collect();
    let edge_index: HashMap<_, _> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .map(|(index, edge)| (edge.id.clone(), index))
        .collect();
    for coedge_id in &coedge_ids {
        let Some(&index) = coedge_index.get(coedge_id) else {
            return Err(CodecError::malformed(
                "closed-shell loop names a missing coedge",
            ));
        };
        let coedge = &mut ir.geometry.coedges[index];
        coedge.sense = match coedge.sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
        for pcurve in &mut coedge.pcurves {
            if let Some(range) = pcurve.parameter_range {
                let [start, end] = range.endpoints();
                pcurve.parameter_range = DirectedParameterRange::new([end, start]).ok();
            }
        }
    }
    let vertex_uses = if had_vertex_uses {
        let mut uses = Vec::new();
        for coedge_id in &coedge_ids {
            let Some(&index) = coedge_index.get(coedge_id) else {
                return Err(CodecError::malformed(
                    "closed-shell loop names a missing coedge",
                ));
            };
            let coedge = &ir.geometry.coedges[index];
            let vertex = if let Some(&edge) = edge_index.get(&coedge.edge) {
                match (coedge.sense, ir.geometry.edges[edge].ends.as_ref()) {
                    (Sense::Forward, Some(ends)) => ends.end.clone(),
                    (Sense::Reversed, Some(ends)) => ends.start.clone(),
                    (_, None) => previous_uses
                        .iter()
                        .find(|vertex_use| vertex_use.after == *coedge_id)
                        .map(|vertex_use| vertex_use.vertex.clone())
                        .ok_or_else(|| {
                            CodecError::malformed("closed-shell loop has no vertex for a coedge")
                        })?,
                }
            } else {
                return Err(CodecError::malformed(
                    "closed-shell coedge names a missing edge",
                ));
            };
            uses.push(AnchoredVertexUse {
                vertex,
                after: coedge_id.clone(),
                pcurves: Vec::new(),
            });
        }
        uses
    } else {
        Vec::new()
    };
    ir.geometry.loops[loop_index]
        .replace_ring(coedge_ids, vertex_uses)
        .map_err(|error| CodecError::malformed(error.to_string()))
}

fn newell(ring: &[[f64; 3]]) -> [f64; 3] {
    let mut normal = [0.0; 3];
    if ring.len() < 3 {
        return normal;
    }
    for index in 0..ring.len() {
        let current = ring[index];
        let next = ring[(index + 1) % ring.len()];
        normal[0] += (current[1] - next[1]) * (current[2] + next[2]);
        normal[1] += (current[2] - next[2]) * (current[0] + next[0]);
        normal[2] += (current[0] - next[0]) * (current[1] + next[1]);
    }
    normal
}

fn unit(vector: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(vector, vector).sqrt();
    if length <= 0.0 {
        None
    } else {
        Some(scale(vector, 1.0 / length))
    }
}

fn scale(vector: [f64; 3], factor: f64) -> [f64; 3] {
    [vector[0] * factor, vector[1] * factor, vector[2] * factor]
}

fn sub(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [left[0] - right[0], left[1] - right[1], left[2] - right[2]]
}

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left[0] * right[0] + left[1] * right[1] + left[2] * right[2]
}

fn cross(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [
        left[1] * right[2] - left[2] * right[1],
        left[2] * right[0] - left[0] * right[2],
        left[0] * right[1] - left[1] * right[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        orient_closed_shell_gauges, reverse_shell_loops, signed_volume, void_shells, ClosedShell,
        IrIndex,
    };
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::examples::unit_cube;
    use cadmpeg_ir::ids::{BodyId, ShellId};
    use cadmpeg_ir::topology::Sense;

    fn cube_volume(ir: &cadmpeg_ir::document::CadIr) -> f64 {
        let index = IrIndex::new(ir);
        let faces: Vec<usize> = (0..ir.geometry.faces.len()).collect();
        let rings = super::shell_rings(EvaluationAdmission::Standard, ir, &index, &faces)
            .expect("cube rings")
            .expect("cube rings");
        signed_volume(&rings).expect("cube volume")
    }

    fn invert_cube_loops(ir: &mut cadmpeg_ir::document::CadIr) {
        let shell = ir.geometry.shells[0].id.clone();
        reverse_shell_loops(ir, &shell).expect("invert cube loops");
    }

    #[test]
    fn inverted_closed_shell_reverses_when_every_face_disagrees() {
        let mut ir = unit_cube().expect("cube");
        invert_cube_loops(&mut ir);
        assert!(cube_volume(&ir) < 0.0);
        orient_closed_shell_gauges(EvaluationAdmission::Standard, &mut ir).expect("gauge");
        assert!(cube_volume(&ir) > 0.0);
    }

    #[test]
    fn outward_closed_shell_keeps_its_loop_gauge() {
        let mut ir = unit_cube().expect("cube");
        let before = cube_volume(&ir);
        assert!(before > 0.0);
        orient_closed_shell_gauges(EvaluationAdmission::Standard, &mut ir).expect("gauge");
        let after = cube_volume(&ir);
        assert!((after - before).abs() < 1.0e-9);
    }

    #[test]
    fn inverted_shell_stays_when_face_senses_already_agree() {
        let mut ir = unit_cube().expect("cube");
        invert_cube_loops(&mut ir);
        for face in &mut ir.geometry.faces {
            face.sense = Sense::Reversed;
        }
        orient_closed_shell_gauges(EvaluationAdmission::Standard, &mut ir).expect("gauge");
        assert!(cube_volume(&ir) < 0.0);
    }

    fn box_shell(id: &str, body: &str, half: f64) -> ClosedShell {
        let corners = |x: f64, y: f64, z: f64| [x * half, y * half, z * half];
        let quads = [
            [
                corners(-1., -1., -1.),
                corners(-1., 1., -1.),
                corners(1., 1., -1.),
                corners(1., -1., -1.),
            ],
            [
                corners(-1., -1., 1.),
                corners(1., -1., 1.),
                corners(1., 1., 1.),
                corners(-1., 1., 1.),
            ],
            [
                corners(-1., -1., -1.),
                corners(1., -1., -1.),
                corners(1., -1., 1.),
                corners(-1., -1., 1.),
            ],
            [
                corners(-1., 1., -1.),
                corners(-1., 1., 1.),
                corners(1., 1., 1.),
                corners(1., 1., -1.),
            ],
            [
                corners(-1., -1., -1.),
                corners(-1., -1., 1.),
                corners(-1., 1., 1.),
                corners(-1., 1., -1.),
            ],
            [
                corners(1., -1., -1.),
                corners(1., 1., -1.),
                corners(1., 1., 1.),
                corners(1., -1., 1.),
            ],
        ];
        let rings: Vec<Vec<[f64; 3]>> = quads.iter().map(|quad| quad.to_vec()).collect();
        let volume = signed_volume(&rings).expect("box volume");
        ClosedShell {
            id: ShellId::mint(format!("catia:test:shell#{id}")).expect("identity grammar"),
            body: Some(BodyId::mint(format!("catia:test:body#{body}")).expect("identity grammar")),
            faces: Vec::new(),
            rings,
            volume,
            centroid: [0.13 * half, 0.27 * half, 0.31 * half],
        }
    }

    #[test]
    fn a_shell_inside_another_body_is_not_a_void() {
        let outer = box_shell("outer", "a", 2.0);
        let same_body = box_shell("inner", "a", 1.0);
        let other_body = box_shell("inner", "b", 1.0);
        assert_eq!(void_shells(&[outer, same_body]), vec![false, true]);
        let outer = box_shell("outer", "a", 2.0);
        assert_eq!(void_shells(&[outer, other_body]), vec![false, false]);
    }
}
