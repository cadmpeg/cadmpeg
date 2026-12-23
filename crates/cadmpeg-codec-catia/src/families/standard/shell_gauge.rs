//! Loop direction and face sense from the stored display mesh, and the loop
//! direction from the stored sense of planar faces where no mesh decides.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, SurfaceId, VertexId,
};
use cadmpeg_ir::topology::{AnchoredVertexUse, Coedge, Face, LoopBoundary, Sense};

const DISPLAY_VERTEX_TOLERANCE_MM: f64 = 2.0e-3;
const MIN_DISPLAY_NORMAL_DOT: f64 = 0.3;
const EDGE_SAMPLES: usize = 8;
const EDGE_SAMPLE_LAST: u32 = 7;

type SampledRing = Vec<[f64; 3]>;

/// Direct every boundary component by its display triangles, or by the stored
/// sense of its planar faces when it has none, and take each face sense from
/// the side its display triangles face.
pub(crate) fn orient_shells<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let admission = admission.into();
    let index = IrIndex::new(ir);
    let triangles = face_triangle_map(ir);
    let mut votes = HashMap::new();
    for face in &ir.geometry.faces {
        let Some(group) = triangles.get(&face.id) else {
            continue;
        };
        let boundary = DisplayBoundary::new(ir, &index, face, group);
        for loop_id in face.loops.stated() {
            let vote = display_loop_votes(admission, ir, &index, &boundary, loop_id)?;
            votes.insert(loop_id.clone(), vote);
        }
    }
    let mut directed = HashSet::new();
    let mut undisplayed = Vec::new();
    let mut reverse = Vec::new();
    for component in loop_components(ir, &index) {
        let mut total = LoopVotes::default();
        for vote in component.iter().filter_map(|loop_id| votes.get(loop_id)) {
            total.add(vote);
        }
        if total.is_empty() {
            undisplayed.push(component);
            continue;
        }
        let Some(along) = total.along() else {
            continue;
        };
        if !along {
            reverse.extend(component.iter().cloned());
        }
        directed.extend(component);
    }
    let wanted = undisplayed.iter().flatten().collect();
    let readings = planar_loop_readings(admission, ir, &index, &wanted)?;
    for component in undisplayed {
        let mut follows = component
            .iter()
            .filter_map(|loop_id| readings.get(loop_id))
            .peekable();
        if follows.peek().is_some() && follows.all(|follows| !follows) {
            reverse.extend(component);
        }
    }
    let mut senses = Vec::new();
    for (face_index, face) in ir.geometry.faces.iter().enumerate() {
        let Some(group) = triangles.get(&face.id) else {
            continue;
        };
        if !face
            .loops
            .stated()
            .all(|loop_id| directed.contains(loop_id))
        {
            continue;
        }
        if let Some(sense) = display_sense(admission, ir, &index, face, group)? {
            senses.push((face_index, sense));
        }
    }
    for loop_id in &reverse {
        reverse_loop(ir, &index, loop_id)?;
    }
    for (face_index, sense) in senses {
        ir.geometry.faces[face_index].sense = sense;
    }
    Ok(())
}

/// Readings of the loop direction, with and against the current direction.
#[derive(Default)]
struct LoopVotes {
    with: usize,
    against: usize,
    /// Weaker readings, which decide only when no other reading exists.
    near_with: usize,
    near_against: usize,
}

impl LoopVotes {
    fn add(&mut self, other: &Self) {
        self.with += other.with;
        self.against += other.against;
        self.near_with += other.near_with;
        self.near_against += other.near_against;
    }

    fn is_empty(&self) -> bool {
        self.with + self.against + self.near_with + self.near_against == 0
    }

    /// Whether the current direction holds, when every deciding reading gives
    /// one answer.
    fn along(&self) -> Option<bool> {
        let (with, against) = if self.with + self.against > 0 {
            (self.with, self.against)
        } else {
            (self.near_with, self.near_against)
        };
        match (with, against) {
            (0, 0) => None,
            (_, 0) => Some(true),
            (0, _) => Some(false),
            _ => None,
        }
    }
}

/// Whether each loop of every planar face with a loop in `wanted` follows the
/// stored sense: the largest loop of a face runs counterclockwise about the
/// oriented normal, and every other loop runs clockwise. A face with an
/// unsampled loop has no reading, and neither has a loop that encloses no
/// width.
fn planar_loop_readings<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    wanted: &HashSet<&LoopId>,
) -> Result<HashMap<LoopId, bool>, CodecError> {
    let mut readings = HashMap::new();
    for face in &ir.geometry.faces {
        if !face.loops.stated().any(|loop_id| wanted.contains(loop_id)) {
            continue;
        }
        let surface = index
            .surfaces
            .get(&face.surface)
            .and_then(|&position| ir.geometry.surfaces[position].geometry.solved());
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface else {
            continue;
        };
        let normal = plane.frame().axis().as_raw();
        let normal = match face.sense {
            Sense::Forward => [normal.x, normal.y, normal.z],
            Sense::Reversed => [-normal.x, -normal.y, -normal.z],
        };
        let mut rings = Vec::new();
        for loop_id in face.loops.stated() {
            let Some(ring) = loop_ring(admission, ir, index, loop_id)? else {
                rings.clear();
                break;
            };
            let doubled_area = dot(newell(&ring), normal);
            let width = doubled_area.abs() / perimeter(&ring);
            rings.push((loop_id, doubled_area, width));
        }
        let largest = rings
            .iter()
            .map(|(_, area, _)| area.abs())
            .fold(0.0, f64::max);
        readings.extend(
            rings
                .into_iter()
                .filter(|(_, _, width)| *width > DISPLAY_VERTEX_TOLERANCE_MM)
                .map(|(loop_id, area, _)| {
                    (loop_id.clone(), (area > 0.0) == (area.abs() >= largest))
                }),
        );
    }
    Ok(readings)
}

/// The directed boundary of one face's display triangles, cut at the vertices
/// of the face.
struct DisplayBoundary {
    corners: HashMap<VertexId, usize>,
    /// The boundary points from each corner to the next corner.
    runs: HashMap<usize, Vec<usize>>,
    points: Vec<[f64; 3]>,
}

impl DisplayBoundary {
    fn new(ir: &CadIr, index: &IrIndex, face: &Face, triangles: &[Triangle]) -> Self {
        let mut ordinals = HashMap::new();
        let mut points = Vec::new();
        let mut edges = HashSet::new();
        for triangle in triangles {
            let [first, second, third] = triangle.map(|point| {
                *ordinals
                    .entry(point.map(|value| (value + 0.0).to_bits()))
                    .or_insert_with(|| {
                        points.push(point);
                        points.len() - 1
                    })
            });
            for edge in [(first, second), (second, third), (third, first)] {
                if edge.0 != edge.1 {
                    edges.insert(edge);
                }
            }
        }
        let mut next = HashMap::<usize, Option<usize>>::new();
        for &(from, to) in &edges {
            if !edges.contains(&(to, from)) {
                next.entry(from)
                    .and_modify(|branch| *branch = None)
                    .or_insert(Some(to));
            }
        }
        let mut corners = HashMap::new();
        for vertex in loop_vertices(ir, index, face) {
            let Some(position) = vertex_point(ir, index, vertex) else {
                continue;
            };
            let nearest = next
                .keys()
                .map(|&node| (distance(points[node], position), node))
                .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
            if let Some((gap, node)) = nearest {
                if gap <= DISPLAY_VERTEX_TOLERANCE_MM {
                    corners.insert(vertex.clone(), node);
                }
            }
        }
        let stops: HashSet<usize> = corners.values().copied().collect();
        let mut runs = HashMap::new();
        for &corner in &stops {
            let mut run = vec![corner];
            let mut node = corner;
            while let Some(&Some(following)) = next.get(&node) {
                run.push(following);
                node = following;
                if stops.contains(&node) {
                    runs.insert(corner, run);
                    break;
                }
                if run.len() > points.len() {
                    break;
                }
            }
        }
        Self {
            corners,
            runs,
            points,
        }
    }

    fn run(&self, from: usize, to: usize) -> Option<&[usize]> {
        self.runs
            .get(&from)
            .filter(|run| run.last() == Some(&to))
            .map(Vec::as_slice)
    }

    fn distance(&self, run: &[usize], point: [f64; 3]) -> f64 {
        run.windows(2)
            .map(|pair| segment_distance(self.points[pair[0]], self.points[pair[1]], point))
            .fold(f64::INFINITY, f64::min)
    }
}

fn loop_vertices<'ir>(
    ir: &'ir CadIr,
    index: &'ir IrIndex,
    face: &'ir Face,
) -> impl Iterator<Item = &'ir VertexId> {
    face.loops
        .stated()
        .flat_map(move |loop_id| loop_coedges(ir, index, loop_id))
        .filter_map(move |coedge| coedge_ends(ir, index, coedge))
        .flat_map(|(start, end)| [start, end])
}

fn loop_coedges<'ir>(
    ir: &'ir CadIr,
    index: &'ir IrIndex,
    loop_id: &LoopId,
) -> impl Iterator<Item = &'ir Coedge> {
    index
        .loops
        .get(loop_id)
        .map(|&position| ir.geometry.loops[position].coedges())
        .unwrap_or_default()
        .iter()
        .filter_map(move |coedge| ir.geometry.coedges.get(*index.coedges.get(coedge)?))
}

/// The start and end vertex of `coedge` in its own direction.
fn coedge_ends<'ir>(
    ir: &'ir CadIr,
    index: &IrIndex,
    coedge: &Coedge,
) -> Option<(&'ir VertexId, &'ir VertexId)> {
    let edge = ir.geometry.edges.get(*index.edges.get(&coedge.edge)?)?;
    let ends = edge.ends.as_ref()?;
    Some(match coedge.sense {
        Sense::Forward => (&ends.start, &ends.end),
        Sense::Reversed => (&ends.end, &ends.start),
    })
}

fn display_loop_votes<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    boundary: &DisplayBoundary,
    loop_id: &LoopId,
) -> Result<LoopVotes, CodecError> {
    let mut votes = LoopVotes::default();
    for coedge in loop_coedges(ir, index, loop_id) {
        let Some((start, end)) = coedge_ends(ir, index, coedge) else {
            continue;
        };
        let (Some(&start), Some(&end)) = (boundary.corners.get(start), boundary.corners.get(end))
        else {
            continue;
        };
        if start == end {
            continue;
        }
        match (boundary.run(start, end), boundary.run(end, start)) {
            (Some(_), None) => votes.with += 1,
            (None, Some(_)) => votes.against += 1,
            (None, None) => {}
            (Some(with), Some(against)) => {
                let Some((samples, true)) = sample_coedge(admission, ir, index, &coedge.id)? else {
                    continue;
                };
                let middle = samples[samples.len() / 2];
                match boundary
                    .distance(with, middle)
                    .total_cmp(&boundary.distance(against, middle))
                {
                    std::cmp::Ordering::Less => votes.near_with += 1,
                    std::cmp::Ordering::Greater => votes.near_against += 1,
                    std::cmp::Ordering::Equal => {}
                }
            }
        }
    }
    Ok(votes)
}

/// The loops joined by shared edges, in loop order.
fn loop_components(ir: &CadIr, index: &IrIndex) -> Vec<Vec<LoopId>> {
    let mut edge_loops = HashMap::<&EdgeId, Vec<&LoopId>>::new();
    for coedge in &ir.geometry.coedges {
        edge_loops
            .entry(&coedge.edge)
            .or_default()
            .push(&coedge.owner_loop);
    }
    let mut seen = HashSet::<&LoopId>::new();
    let mut components = Vec::new();
    for loop_ in &ir.geometry.loops {
        if !seen.insert(&loop_.id) {
            continue;
        }
        let mut component = vec![loop_.id.clone()];
        let mut position = 0;
        while let Some(loop_id) = component.get(position).cloned() {
            position += 1;
            for coedge in loop_coedges(ir, index, &loop_id) {
                for &neighbor in edge_loops.get(&coedge.edge).into_iter().flatten() {
                    if seen.insert(neighbor) {
                        component.push(neighbor.clone());
                    }
                }
            }
        }
        components.push(component);
    }
    components
}

/// The sense that turns the surface normal to the side the display triangles
/// face, read at the centroid of the largest triangle.
fn display_sense<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    face: &Face,
    triangles: &[Triangle],
) -> Result<Option<Sense>, CodecError> {
    let Some(&surface) = index.surfaces.get(&face.surface) else {
        return Ok(None);
    };
    let Some((triangle, normal)) = triangles
        .iter()
        .map(|triangle| {
            let [first, second, third] = *triangle;
            (triangle, cross(sub(second, first), sub(third, first)))
        })
        .max_by(|left, right| dot(left.1, left.1).total_cmp(&dot(right.1, right.1)))
    else {
        return Ok(None);
    };
    let [first, second, third] = *triangle;
    let base = distance(first, second)
        .max(distance(second, third))
        .max(distance(third, first));
    let height = dot(normal, normal).sqrt() / base;
    let Some(normal) = unit(normal).filter(|_| height > DISPLAY_VERTEX_TOLERANCE_MM) else {
        return Ok(None);
    };
    let centroid = [0, 1, 2].map(|axis| (first[axis] + second[axis] + third[axis]) / 3.0);
    let Some(outward) = surface_normal_at(
        admission,
        &ir.geometry.surfaces[surface].geometry,
        centroid,
        height,
    )?
    else {
        return Ok(None);
    };
    let alignment = dot(normal, outward);
    Ok(if alignment >= MIN_DISPLAY_NORMAL_DOT {
        Some(Sense::Forward)
    } else if alignment <= -MIN_DISPLAY_NORMAL_DOT {
        Some(Sense::Reversed)
    } else {
        None
    })
}

/// The unit normal of a solved surface at the parameters of `point`, on the
/// side a forward face takes. A NURBS surface answers only when it passes
/// within `reach` of the point.
fn surface_normal_at<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    geometry: &SurfaceGeometry,
    point: [f64; 3],
    reach: f64,
) -> Result<Option<[f64; 3]>, CodecError> {
    let target = cadmpeg_ir::math::Point3::new(point[0], point[1], point[2]);
    let (uv, side) = if let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = geometry.solved() {
        let near = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
            admission, nurbs, target, None,
        )?;
        let uv = near.and_then(|(uv, foot)| {
            let foot = foot.get();
            (distance([foot.x, foot.y, foot.z], point) <= reach).then(|| uv.get())
        });
        (uv, if nurbs.normal_reversed() { -1.0 } else { 1.0 })
    } else {
        let uv = cadmpeg_ir::eval::analytic_surface_parameters(geometry, target);
        (uv.map(cadmpeg_ir::units::FinitePoint2::get), 1.0)
    };
    let Some(uv) = uv else {
        return Ok(None);
    };
    let Some(partials) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::surface_partials(admission, geometry, uv.u, uv.v),
        )?)?
    else {
        return Ok(None);
    };
    let partials = partials.into_raw();
    let normal = partials.du.cross(partials.dv);
    Ok(unit([normal.x * side, normal.y * side, normal.z * side]))
}

struct IrIndex {
    loops: HashMap<LoopId, usize>,
    coedges: HashMap<CoedgeId, usize>,
    edges: HashMap<EdgeId, usize>,
    vertices: HashMap<VertexId, usize>,
    points: HashMap<PointId, usize>,
    curves: HashMap<CurveId, usize>,
    surfaces: HashMap<SurfaceId, usize>,
    pcurves: HashMap<PcurveId, usize>,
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
            pcurves: ir
                .geometry
                .pcurves
                .iter()
                .enumerate()
                .map(|(index, pcurve)| (pcurve.id.clone(), index))
                .collect(),
        }
    }
}

fn sample_coedge<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    coedge_id: &CoedgeId,
) -> Result<Option<(SampledRing, bool)>, CodecError> {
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
                return Ok(Some((samples, true)));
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
    Ok(Some((vec![start, end], false)))
}

fn vertex_point(ir: &CadIr, index: &IrIndex, vertex_id: &VertexId) -> Option<[f64; 3]> {
    let vertex = ir.geometry.vertices.get(*index.vertices.get(vertex_id)?)?;
    let point = ir.geometry.points.get(*index.points.get(&vertex.point)?)?;
    let position = point.position().get();
    Some([position.x, position.y, position.z])
}

type Triangle = [[f64; 3]; 3];

fn face_triangle_map(ir: &CadIr) -> HashMap<FaceId, Vec<Triangle>> {
    let mut triangles = HashMap::<FaceId, Vec<Triangle>>::new();
    for tessellation in &ir.model.tessellations {
        let vertices = tessellation.vertices();
        let mesh_triangles = tessellation.triangles();
        for group in tessellation.triangle_groups() {
            let Some(face_id) = group.face.as_ref() else {
                continue;
            };
            let entry = triangles.entry(face_id.clone()).or_default();
            for &triangle_index in &group.triangles {
                let Some(triangle) = usize::try_from(triangle_index)
                    .ok()
                    .and_then(|index| mesh_triangles.get(index))
                else {
                    continue;
                };
                let mut corners = [[0.0; 3]; 3];
                let mut resolved = true;
                for (corner, vertex) in corners.iter_mut().zip(triangle) {
                    let Some(point) = usize::try_from(*vertex)
                        .ok()
                        .and_then(|index| vertices.get(index))
                    else {
                        resolved = false;
                        break;
                    };
                    let point = point.get();
                    *corner = [point.x, point.y, point.z];
                }
                if resolved {
                    entry.push(corners);
                }
            }
        }
    }
    triangles.retain(|_, group| !group.is_empty());
    triangles
}

fn loop_ring<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &IrIndex,
    loop_id: &LoopId,
) -> Result<Option<SampledRing>, CodecError> {
    let Some(&loop_index) = index.loops.get(loop_id) else {
        return Ok(None);
    };
    let LoopBoundary::Ring(ring) = &ir.geometry.loops[loop_index].boundary else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for coedge_id in ring.coedges() {
        let Some((mut samples, _)) = sample_coedge(admission, ir, index, coedge_id)? else {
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

fn reverse_loop(ir: &mut CadIr, index: &IrIndex, loop_id: &LoopId) -> Result<(), CodecError> {
    let Some(&loop_index) = index.loops.get(loop_id) else {
        return Ok(());
    };
    let LoopBoundary::Ring(ring) = &ir.geometry.loops[loop_index].boundary else {
        return Ok(());
    };
    let mut coedge_ids = ring.coedges().to_vec();
    let had_vertex_uses = !ring.vertex_uses().is_empty();
    let previous_uses = ring.vertex_uses().to_vec();
    coedge_ids.reverse();
    for coedge_id in &coedge_ids {
        let Some(&coedge_index) = index.coedges.get(coedge_id) else {
            return Err(CodecError::malformed(
                "closed-shell loop names a missing coedge",
            ));
        };
        let coedge = &mut ir.geometry.coedges[coedge_index];
        coedge.sense = match coedge.sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
        for pcurve in &mut coedge.pcurves {
            let traversed = pcurve
                .parameter_range
                .map(DirectedParameterRange::endpoints)
                .or_else(|| {
                    let carrier = ir
                        .geometry
                        .pcurves
                        .get(*index.pcurves.get(&pcurve.pcurve)?)?;
                    Some(carrier.parameter_range()?.get())
                });
            if let Some([start, end]) = traversed {
                pcurve.parameter_range = DirectedParameterRange::new([end, start]).ok();
            }
        }
    }
    let vertex_uses = if had_vertex_uses {
        let mut uses = Vec::new();
        for coedge_id in &coedge_ids {
            let Some(&coedge_index) = index.coedges.get(coedge_id) else {
                return Err(CodecError::malformed(
                    "closed-shell loop names a missing coedge",
                ));
            };
            let coedge = &ir.geometry.coedges[coedge_index];
            let vertex = if let Some(&edge_index) = index.edges.get(&coedge.edge) {
                match (coedge.sense, ir.geometry.edges[edge_index].ends.as_ref()) {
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

fn perimeter(ring: &[[f64; 3]]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    ring.iter()
        .zip(next)
        .map(|(point, next)| distance(*point, *next))
        .sum()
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

fn distance(left: [f64; 3], right: [f64; 3]) -> f64 {
    let delta = sub(left, right);
    dot(delta, delta).sqrt()
}

fn segment_distance(start: [f64; 3], end: [f64; 3], point: [f64; 3]) -> f64 {
    let along = sub(end, start);
    let length = dot(along, along);
    let fraction = if length > 0.0 {
        (dot(sub(point, start), along) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    distance(
        point,
        [0, 1, 2].map(|axis| start[axis] + fraction * along[axis]),
    )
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
    use super::{orient_shells, reverse_loop, IrIndex, DISPLAY_VERTEX_TOLERANCE_MM};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::examples::unit_cube;
    use cadmpeg_ir::geometry::analytic::{
        CircleCurve, ConeSurface, LineCurve, PlaneSurface, TorusSurface,
    };
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::tessellation::{
        Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
    };
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
        Sense, Vertex,
    };
    use cadmpeg_ir::units::FinitePoint3;

    fn orient(ir: &mut CadIr) {
        orient_shells(EvaluationAdmission::Standard, ir).expect("orient shells");
    }

    fn reverse_faces(ir: &mut CadIr, faces: std::ops::Range<usize>) {
        let index = IrIndex::new(ir);
        let loops: Vec<LoopId> = ir.geometry.faces[faces]
            .iter()
            .flat_map(|face| face.loops.stated().cloned())
            .collect();
        for loop_id in loops {
            reverse_loop(ir, &index, &loop_id).expect("reverse loop");
        }
    }

    fn coedge_senses(ir: &CadIr) -> Vec<Sense> {
        ir.geometry
            .coedges
            .iter()
            .map(|coedge| coedge.sense)
            .collect()
    }

    fn face_senses(ir: &CadIr) -> Vec<Sense> {
        ir.geometry.faces.iter().map(|face| face.sense).collect()
    }

    #[test]
    fn a_reversed_loop_traverses_each_pcurve_backwards() {
        use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
        use cadmpeg_ir::ids::PcurveId;
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::topology::PcurveUse;

        let mut ir = unit_cube().expect("cube");
        let loop_id = ir.geometry.loops[0].id.clone();
        let index = ir
            .geometry
            .coedges
            .iter()
            .position(|coedge| coedge.owner_loop == loop_id)
            .expect("coedge");
        let id = PcurveId::mint("catia:test:pcurve#0").expect("pcurve id");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("line"),
            ),
            metadata: PcurveMetadata::general(
                None,
                cadmpeg_ir::units::FiniteVector::new([0.25, 0.75]),
                None,
            ),
        });
        ir.geometry.coedges[index].pcurves = vec![PcurveUse {
            pcurve: id,
            isoparametric: None,
            parameter_range: None,
        }];
        let sense = ir.geometry.coedges[index].sense;
        let traversed = |ir: &CadIr| {
            ir.geometry.coedges[index].pcurves[0]
                .parameter_range
                .map(super::DirectedParameterRange::endpoints)
        };

        let lookup = IrIndex::new(&ir);
        reverse_loop(&mut ir, &lookup, &loop_id).expect("reverse loop");
        assert_ne!(ir.geometry.coedges[index].sense, sense);
        assert_eq!(traversed(&ir), Some([0.75, 0.25]));

        reverse_loop(&mut ir, &lookup, &loop_id).expect("reverse loop again");
        assert_eq!(ir.geometry.coedges[index].sense, sense);
        assert_eq!(traversed(&ir), Some([0.25, 0.75]));
    }

    #[test]
    fn loops_without_a_mesh_turn_to_the_stored_planar_senses() {
        let mut ir = unit_cube().expect("cube");
        let expected = (coedge_senses(&ir), face_senses(&ir));
        orient(&mut ir);
        assert_eq!((coedge_senses(&ir), face_senses(&ir)), expected);
        reverse_faces(&mut ir, 0..6);
        orient(&mut ir);
        assert_eq!((coedge_senses(&ir), face_senses(&ir)), expected);
    }

    #[test]
    fn a_component_with_contradicting_planar_senses_stays() {
        let mut ir = unit_cube().expect("cube");
        reverse_faces(&mut ir, 0..6);
        ir.geometry.faces[0].sense = Sense::Reversed;
        let before = coedge_senses(&ir);
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), before);
    }

    #[test]
    fn a_planar_loop_without_width_has_no_reading() {
        for (height, sense) in [
            (DISPLAY_VERTEX_TOLERANCE_MM, Sense::Forward),
            (4.0 * DISPLAY_VERTEX_TOLERANCE_MM, Sense::Reversed),
        ] {
            let points = [
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(1.0, -height, 0.0),
            ];
            let mut ir = patch(unit_plane(), &points, &[&TRIANGLE], vec![[0, 1, 2]]);
            ir.model.tessellations.clear();
            orient(&mut ir);
            assert_eq!(coedge_senses(&ir), vec![sense; 3]);
        }
    }

    #[test]
    fn an_inner_planar_loop_runs_against_the_outer_loop() {
        let points = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(9.0, 0.0, 0.0),
            Point3::new(0.0, 9.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(2.0, 1.0, 0.0),
            Point3::new(1.0, 2.0, 0.0),
        ];
        let inner = [(3, 4, None), (4, 5, None), (5, 3, None)];
        let mut ir = patch(unit_plane(), &points, &[&TRIANGLE, &inner], vec![[0, 1, 2]]);
        ir.model.tessellations.clear();
        orient(&mut ir);
        let senses = coedge_senses(&ir);
        assert_eq!(senses[..3], [Sense::Forward; 3]);
        assert_eq!(senses[3..], [Sense::Reversed; 3]);
    }

    #[test]
    fn the_mesh_decides_over_the_stored_senses() {
        let mut ir = unit_cube().expect("cube");
        reverse_faces(&mut ir, 0..6);
        attach_loop_mesh(&mut ir);
        let before = coedge_senses(&ir);
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), before);
        assert_eq!(face_senses(&ir), vec![Sense::Reversed; 6]);
    }

    #[test]
    fn a_face_of_every_family_takes_the_side_of_its_triangles() {
        for family in [
            "standard",
            "point_run",
            "b5",
            "e5",
            "zero-entity",
            "owned-patch",
        ] {
            let mut ir = torus_patch([0, 2, 1]);
            let named = FaceId::mint(format!("catia:{family}:face#7")).expect("face");
            ir.geometry.faces[0].id = named.clone();
            for ring in &mut ir.geometry.loops {
                ring.face = named.clone();
            }
            let mesh = ir.model.tessellations.remove(0);
            let group = mesh.triangle_groups()[0].clone().with_face(named);
            ir.model
                .tessellations
                .push(mesh.with_triangle_groups(vec![group]).expect("group"));
            orient(&mut ir);
            assert_eq!(ir.geometry.faces[0].sense, Sense::Reversed);
            assert_eq!(coedge_senses(&ir), vec![Sense::Reversed; 3]);
        }
    }

    #[test]
    fn a_shell_that_follows_its_mesh_stays() {
        let mut ir = unit_cube().expect("cube");
        attach_loop_mesh(&mut ir);
        let before = (coedge_senses(&ir), face_senses(&ir));
        orient(&mut ir);
        assert_eq!((coedge_senses(&ir), face_senses(&ir)), before);
    }

    #[test]
    fn loops_and_senses_turn_to_the_mesh() {
        let mut ir = unit_cube().expect("cube");
        attach_loop_mesh(&mut ir);
        let expected = (coedge_senses(&ir), face_senses(&ir));
        reverse_faces(&mut ir, 0..6);
        ir.geometry.faces[2].sense = Sense::Reversed;
        orient(&mut ir);
        assert_eq!((coedge_senses(&ir), face_senses(&ir)), expected);
    }

    #[test]
    fn a_component_with_contradicting_loops_stays() {
        let mut ir = unit_cube().expect("cube");
        attach_loop_mesh(&mut ir);
        reverse_faces(&mut ir, 0..1);
        ir.geometry.faces[2].sense = Sense::Reversed;
        let before = (coedge_senses(&ir), face_senses(&ir));
        orient(&mut ir);
        assert_eq!((coedge_senses(&ir), face_senses(&ir)), before);
    }

    #[test]
    fn each_boundary_component_turns_by_itself() {
        let mut ir = unit_cube().expect("cube");
        append_translated_cube(&mut ir, 30.0);
        attach_loop_mesh(&mut ir);
        let expected = coedge_senses(&ir);
        reverse_faces(&mut ir, 6..12);
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), expected);
    }

    #[test]
    fn a_face_without_a_mesh_turns_with_its_neighbors() {
        let mut ir = unit_cube().expect("cube");
        attach_loop_mesh(&mut ir);
        let expected = coedge_senses(&ir);
        let mesh = ir.model.tessellations.remove(0);
        let mut groups = mesh.triangle_groups().to_vec();
        groups[0] = TessellationTriangleGroup::new(None, groups[0].triangles.clone());
        ir.model
            .tessellations
            .push(mesh.with_triangle_groups(groups).expect("triangle groups"));
        reverse_faces(&mut ir, 0..6);
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), expected);
    }

    fn append_translated_cube(ir: &mut CadIr, dx: f64) {
        macro_rules! remap {
            ($id:expr, $ty:ty) => {
                <$ty>::mint(format!("{}-b", $id.as_str())).expect("remap")
            };
        }

        let mut extra = unit_cube().expect("cube");
        let shell = ir.geometry.shells[0].id.clone();
        for point in &mut extra.geometry.points {
            let position = point.position().get();
            point.set_position(
                FinitePoint3::new(Point3::new(position.x + dx, position.y, position.z))
                    .expect("finite"),
            );
            point.id = remap!(point.id, PointId);
        }
        for vertex in &mut extra.geometry.vertices {
            vertex.id = remap!(vertex.id, VertexId);
            vertex.point = remap!(vertex.point, PointId);
        }
        for curve in &mut extra.geometry.curves {
            curve.id = remap!(curve.id, CurveId);
            if let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) = &curve.geometry {
                let origin = line.origin().get();
                curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                    FinitePoint3::new(Point3::new(origin.x + dx, origin.y, origin.z))
                        .expect("finite"),
                    line.direction(),
                )));
            }
        }
        for surface in &mut extra.geometry.surfaces {
            surface.id = remap!(surface.id, SurfaceId);
            if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry
            {
                let origin = plane.origin().get();
                surface.geometry =
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
                        FinitePoint3::new(Point3::new(origin.x + dx, origin.y, origin.z))
                            .expect("finite"),
                        *plane.frame(),
                    )));
            }
        }
        for edge in &mut extra.geometry.edges {
            edge.id = remap!(edge.id, EdgeId);
            edge.map_curve(|curve| remap!(curve, CurveId));
            if let Some(ends) = &mut edge.ends {
                ends.start = remap!(ends.start, VertexId);
                ends.end = remap!(ends.end, VertexId);
            }
        }
        for coedge in &mut extra.geometry.coedges {
            coedge.id = remap!(coedge.id, CoedgeId);
            coedge.owner_loop = remap!(coedge.owner_loop, LoopId);
            coedge.edge = remap!(coedge.edge, EdgeId);
            coedge.radial_next = remap!(coedge.radial_next, CoedgeId);
        }
        for loop_ in &mut extra.geometry.loops {
            loop_.id = remap!(loop_.id, LoopId);
            loop_.face = remap!(loop_.face, FaceId);
            if let LoopBoundary::Ring(ring) = &loop_.boundary {
                let coedges = ring
                    .coedges()
                    .iter()
                    .map(|coedge| remap!(coedge, CoedgeId))
                    .collect();
                loop_
                    .replace_ring(coedges, Vec::new())
                    .expect("remap loop ring");
            }
        }
        for face in &mut extra.geometry.faces {
            face.id = remap!(face.id, FaceId);
            face.shell = shell.clone();
            face.surface = remap!(face.surface, SurfaceId);
            face.loops = FaceLoops::unspecified(
                face.loops
                    .stated()
                    .map(|loop_id| remap!(loop_id, LoopId))
                    .collect(),
            );
        }
        ir.geometry.points.extend(extra.geometry.points);
        ir.geometry.vertices.extend(extra.geometry.vertices);
        ir.geometry.curves.extend(extra.geometry.curves);
        ir.geometry.surfaces.extend(extra.geometry.surfaces);
        ir.geometry.edges.extend(extra.geometry.edges);
        ir.geometry.coedges.extend(extra.geometry.coedges);
        ir.geometry.loops.extend(extra.geometry.loops);
        ir.geometry.faces.extend(extra.geometry.faces);
    }

    fn attach_loop_mesh(ir: &mut CadIr) {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut groups = Vec::new();
        let index = IrIndex::new(ir);
        for face in &ir.geometry.faces {
            let loop_id = face.loops.stated().next().expect("cube loop");
            let ring = super::loop_ring(EvaluationAdmission::Standard, ir, &index, loop_id)
                .expect("cube ring")
                .expect("cube ring");
            let start = u32::try_from(triangles.len()).expect("triangle ordinal");
            let base = u32::try_from(vertices.len()).expect("vertex ordinal");
            for point in &ring {
                vertices.push(Point3::new(point[0], point[1], point[2]));
            }
            let count = u32::try_from(ring.len()).expect("ring length");
            for offset in 1..count - 1 {
                triangles.push([base, base + offset, base + offset + 1]);
            }
            let end = u32::try_from(triangles.len()).expect("triangle ordinal");
            groups.push(
                TessellationTriangleGroup::new(None, (start..end).collect())
                    .with_face(face.id.clone()),
            );
        }
        let mesh = TessellationMesh::from_list_lanes(vertices, triangles, None).expect("mesh");
        let tessellation = Tessellation::new(
            TessellationId::mint("catia:standard:tessellation#cube")
                .expect("tessellation identity"),
            mesh,
            Vec::new(),
        )
        .expect("tessellation")
        .with_triangle_groups(groups)
        .expect("triangle groups");
        ir.model.tessellations.push(tessellation);
    }

    /// One face over `points` with one loop through the edges of each entry of
    /// `loops`, with the display triangles `triangles` over the same points.
    fn patch(
        surface: SolvedSurfaceGeometry,
        points: &[Point3],
        loops: &[&[(usize, usize, Option<CircleCurve>)]],
        triangles: Vec<[u32; 3]>,
    ) -> CadIr {
        let mut ir = CadIr::empty();
        let surface_id = SurfaceId::mint("catia:test:surface#0").expect("surface");
        ir.geometry.surfaces.push(Surface {
            id: surface_id.clone(),
            geometry: SurfaceGeometry::Solved(surface),
            source_object: None,
        });
        let face = FaceId::mint("catia:test:face#0").expect("face");
        let vertex = |ordinal: usize| {
            VertexId::mint(format!("catia:test:vertex#{ordinal}")).expect("vertex")
        };
        let mut loop_ids = Vec::new();
        for (loop_ordinal, edges) in loops.iter().enumerate() {
            let loop_id = LoopId::mint(format!("catia:test:loop#{loop_ordinal}")).expect("loop");
            let mut coedges = Vec::new();
            for (from, to, arc) in *edges {
                let ordinal = ir.geometry.edges.len();
                let point = PointId::mint(format!("catia:test:point#{from}")).expect("point");
                ir.geometry.points.push(Point::new(
                    point.clone(),
                    FinitePoint3::new(points[*from]).expect("finite"),
                    None,
                ));
                ir.geometry.vertices.push(Vertex {
                    id: vertex(*from),
                    point,
                    tolerance: None,
                });
                let delta = Vector3::new(
                    points[*to].x - points[*from].x,
                    points[*to].y - points[*from].y,
                    points[*to].z - points[*from].z,
                );
                let length = (delta.x * delta.x + delta.y * delta.y + delta.z * delta.z).sqrt();
                let (geometry, end) = match arc {
                    Some(arc) => (SolvedCurveGeometry::Circle(*arc), std::f64::consts::PI),
                    None => (
                        SolvedCurveGeometry::Line(
                            LineCurve::try_new(
                                points[*from],
                                Vector3::new(delta.x / length, delta.y / length, delta.z / length),
                            )
                            .expect("line"),
                        ),
                        length,
                    ),
                };
                let curve = CurveId::mint(format!("catia:test:curve#{ordinal}")).expect("curve");
                ir.geometry.curves.push(Curve {
                    id: curve.clone(),
                    parameter_range: None,
                    geometry: CurveGeometry::Solved(geometry),
                    source_object: None,
                });
                let edge = EdgeId::mint(format!("catia:test:edge#{ordinal}")).expect("edge");
                ir.geometry.edges.push(Edge {
                    id: edge.clone(),
                    ends: Some(EdgeEnds::new(vertex(*from), vertex(*to))),
                    carrier: EdgeCarrier::new(Some(curve), Some([0.0, end])).expect("range"),
                    tolerance: None,
                });
                let coedge =
                    CoedgeId::mint(format!("catia:test:coedge#{ordinal}")).expect("coedge");
                ir.geometry.coedges.push(Coedge {
                    id: coedge.clone(),
                    owner_loop: loop_id.clone(),
                    edge,
                    radial_next: coedge.clone(),
                    sense: Sense::Forward,
                    pcurves: Vec::new(),
                    use_curve: None,
                });
                coedges.push(coedge);
            }
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("ring")),
            });
            loop_ids.push(loop_id);
        }
        ir.geometry.faces.push(Face {
            id: face.clone(),
            shell: ShellId::mint("catia:test:shell#0").expect("shell"),
            surface: surface_id,
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(loop_ids),
            name: None,
            color: None,
            tolerance: None,
        });
        let group = (0..u32::try_from(triangles.len()).expect("triangle count")).collect();
        let mesh =
            TessellationMesh::from_list_lanes(points.to_vec(), triangles, None).expect("mesh");
        ir.model.tessellations.push(
            Tessellation::new(
                TessellationId::mint("catia:test:tessellation#0").expect("tessellation"),
                mesh,
                Vec::new(),
            )
            .expect("tessellation")
            .with_triangle_groups(vec![
                TessellationTriangleGroup::new(None, group).with_face(face)
            ])
            .expect("group"),
        );
        ir
    }

    const TRIANGLE: [(usize, usize, Option<CircleCurve>); 3] =
        [(0, 1, None), (1, 2, None), (2, 0, None)];

    fn torus_patch(triangle: [u32; 3]) -> CadIr {
        let (major, minor) = (3.0, 1.0);
        let point = |u: f64, v: f64| {
            let radial = major + minor * v.cos();
            Point3::new(radial * u.cos(), radial * u.sin(), minor * v.sin())
        };
        let torus = TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            major,
            minor,
        )
        .expect("torus");
        patch(
            SolvedSurfaceGeometry::Torus(torus),
            &[point(0.0, 0.0), point(0.15, 0.0), point(0.0, 0.15)],
            &[&TRIANGLE],
            vec![triangle],
        )
    }

    #[test]
    fn a_torus_face_takes_the_side_of_its_triangles() {
        let mut outward = torus_patch([0, 1, 2]);
        orient(&mut outward);
        assert_eq!(outward.geometry.faces[0].sense, Sense::Forward);
        assert_eq!(coedge_senses(&outward), vec![Sense::Forward; 3]);

        let mut inward = torus_patch([0, 2, 1]);
        orient(&mut inward);
        assert_eq!(inward.geometry.faces[0].sense, Sense::Reversed);
        assert_eq!(coedge_senses(&inward), vec![Sense::Reversed; 3]);
    }

    #[test]
    fn a_cone_face_takes_the_side_of_its_triangles() {
        let half_angle = std::f64::consts::FRAC_PI_6;
        let point = |u: f64, v: f64| {
            let radius = 2.0 + v * half_angle.tan();
            Point3::new(radius * u.cos(), radius * u.sin(), v)
        };
        let cone = ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
            half_angle,
        )
        .expect("cone");
        let points = [point(0.0, 1.0), point(0.2, 1.0), point(0.0, 1.2)];
        for (triangle, sense) in [([0, 1, 2], Sense::Forward), ([0, 2, 1], Sense::Reversed)] {
            let mut ir = patch(
                SolvedSurfaceGeometry::Cone(cone),
                &points,
                &[&TRIANGLE],
                vec![triangle],
            );
            orient(&mut ir);
            assert_eq!(ir.geometry.faces[0].sense, sense);
            assert_eq!(coedge_senses(&ir), vec![sense; 3]);
        }
    }

    fn unit_plane() -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("plane"),
        )
    }

    #[test]
    fn the_nearer_boundary_run_directs_a_loop_of_two_vertices() {
        let arc = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("circle");
        let points = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(-1.0, 0.0, 0.0),
            Point3::new(0.6, 0.8, 0.0),
            Point3::new(-0.6, 0.8, 0.0),
        ];
        for (triangles, sense) in [
            (vec![[0, 2, 3], [0, 3, 1]], Sense::Forward),
            (vec![[0, 3, 2], [0, 1, 3]], Sense::Reversed),
        ] {
            let mut ir = patch(
                unit_plane(),
                &points,
                &[&[(0, 1, Some(arc)), (1, 0, None)]],
                triangles,
            );
            orient(&mut ir);
            assert_eq!(coedge_senses(&ir), vec![sense; 2]);
            assert_eq!(ir.geometry.faces[0].sense, sense);
        }
    }

    #[test]
    fn a_triangle_within_the_display_tolerance_leaves_the_sense() {
        for (height, sense) in [
            (0.5 * DISPLAY_VERTEX_TOLERANCE_MM, Sense::Forward),
            (2.0 * DISPLAY_VERTEX_TOLERANCE_MM, Sense::Reversed),
        ] {
            let mut ir = patch(
                unit_plane(),
                &[
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(2.0, 0.0, 0.0),
                    Point3::new(1.0, height, 0.0),
                ],
                &[&TRIANGLE],
                vec![[0, 2, 1]],
            );
            orient(&mut ir);
            assert_eq!(ir.geometry.faces[0].sense, sense);
        }
    }
}
