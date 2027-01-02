//! Loop direction and face sense from the stored display mesh, and the loop
//! direction from the stored sense of planar faces where no mesh decides.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set::{groups, labels};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, LoopId, VertexId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{Coedge, Face, PcurveUse, Sense};

use crate::closed_shell::Triangle;
use crate::mesh_boundary::{Outline, Welded};
use crate::mesh_index::MeshIndex;
use crate::places::Places;

const DISPLAY_VERTEX_TOLERANCE_MM: f64 = 2.0e-3;
const MIN_DISPLAY_NORMAL_DOT: f64 = 0.3;

pub(crate) fn orient_shells<'ctx, 'arena: 'ctx>(
    admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
    ir: &mut CadIr,
    families: &crate::face_family::FaceFamilies,
) -> Result<usize, CodecError> {
    let admission = admission.into();
    let index = Places::new(ir);
    let triangles = face_triangle_map(ir);
    let mut votes = HashMap::new();
    let mut selected = HashSet::new();
    for face in &ir.geometry.faces {
        let Some(group) = triangles.get(&face.id) else {
            continue;
        };
        let boundary = DisplayBoundary::new(ir, &index, face, group);
        for loop_id in face.loops.stated() {
            let vote = display_loop_votes(admission, ir, &index, &boundary, loop_id)?;
            if families.selected_sheets.contains(&face.shell) {
                selected.insert(loop_id);
            }
            votes.insert(loop_id.clone(), vote);
        }
    }
    let mut directed = HashSet::new();
    let mut undisplayed = Vec::new();
    let mut reverse = Vec::new();
    let mut conflicted = 0_usize;
    for component in loop_components(ir, &index) {
        let mut total = LoopVotes::default();
        for vote in component.iter().filter_map(|loop_id| votes.get(loop_id)) {
            total.add(vote)?;
        }
        if total.is_empty() {
            undisplayed.push(component);
            continue;
        }
        let has_roster = component.iter().any(|id| selected.contains(id));
        let Some(along) = total.along().filter(|along| *along || !has_roster) else {
            conflicted = conflicted
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("conflicted loop count overflow"))?;
            continue;
        };
        if has_roster {
            continue;
        }
        if !along {
            reverse.extend(component.iter().cloned());
        }
        directed.extend(component);
    }
    let wanted = undisplayed.iter().flatten().collect();
    let readings = planar_loop_readings(admission, ir, &index, &wanted)?;
    for component in undisplayed {
        let (mut saw_true, mut saw_false) = (false, false);
        for &follows in component.iter().filter_map(|loop_id| readings.get(loop_id)) {
            if follows {
                saw_true = true;
            } else {
                saw_false = true;
            }
        }
        if saw_true && saw_false {
            conflicted = conflicted
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("conflicted loop count overflow"))?;
        } else if saw_false {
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
    Ok(conflicted)
}

#[derive(Default)]
struct LoopVotes {
    with: usize,
    against: usize,
    near_with: usize,
    near_against: usize,
}

impl LoopVotes {
    fn add(&mut self, other: &Self) -> Result<(), CodecError> {
        self.with = self
            .with
            .checked_add(other.with)
            .ok_or_else(|| CodecError::malformed("loop vote count overflow"))?;
        self.against = self
            .against
            .checked_add(other.against)
            .ok_or_else(|| CodecError::malformed("loop vote count overflow"))?;
        self.near_with = self
            .near_with
            .checked_add(other.near_with)
            .ok_or_else(|| CodecError::malformed("loop vote count overflow"))?;
        self.near_against = self
            .near_against
            .checked_add(other.near_against)
            .ok_or_else(|| CodecError::malformed("loop vote count overflow"))?;
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.with == 0 && self.against == 0 && self.near_with == 0 && self.near_against == 0
    }

    fn along(&self) -> Option<bool> {
        let (with, against) = if self.with != 0 || self.against != 0 {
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
    index: &Places,
    wanted: &HashSet<&LoopId>,
) -> Result<HashMap<LoopId, bool>, CodecError> {
    let mut readings = HashMap::new();
    for face in &ir.geometry.faces {
        if !face.loops.stated().any(|loop_id| wanted.contains(loop_id)) {
            continue;
        }
        let surface = index.surface(ir, &face.surface);
        let Some(SolvedSurfaceGeometry::Plane(plane)) = surface.and_then(SurfaceGeometry::solved)
        else {
            continue;
        };
        let normal = plane.frame().axis().as_raw();
        let normal = match face.sense {
            Sense::Forward => [normal.x, normal.y, normal.z],
            Sense::Reversed => [-normal.x, -normal.y, -normal.z],
        };
        let mut rings = Vec::new();
        for loop_id in face.loops.stated() {
            let Some(ring) = index
                .loop_ring(admission, ir, loop_id)?
                .filter(|ring| !ring.has_chord)
            else {
                rings.clear();
                break;
            };
            let ring: Vec<[f64; 3]> = ring.points.into_iter().map(Into::into).collect();
            let doubled_area = dot(newell(&ring), normal);
            let width = doubled_area.abs() / perimeter(&ring);
            rings.push((loop_id, doubled_area, width));
        }
        let largest = rings
            .iter()
            .map(|(_, area, _)| area.abs())
            .fold(0.0, f64::max);
        if rings
            .iter()
            .filter(|(_, area, _)| area.abs() >= largest)
            .count()
            != 1
        {
            continue;
        }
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

/// The runs of a face's display boundary from one stored vertex to the next.
struct DisplayBoundary {
    corners: HashMap<VertexId, u32>,
    runs: HashMap<(u32, u32), Vec<Vec<u32>>>,
    points: MeshIndex<'static>,
}

impl DisplayBoundary {
    fn new(ir: &CadIr, index: &Places, face: &Face, triangles: &[Triangle]) -> Self {
        let mut welded = Welded::default();
        let shown = triangles.iter().filter_map(|triangle| {
            let [a, b, c] = triangle.map(|point| welded.vertex(Point3::from(point)));
            Some([a?, b?, c?])
        });
        let outline = Outline::new(&shown.collect::<Vec<_>>());
        let points = welded.into_index();
        let mut corners = HashMap::new();
        for vertex in loop_vertices(ir, index, face) {
            let Some(position) = index.vertex_point(ir, vertex) else {
                continue;
            };
            if let Some(&site) = outline.sites(&points, position, || true).first() {
                corners.insert(vertex.clone(), site);
            }
        }
        let stops: HashSet<u32> = corners.values().copied().collect();
        let mut runs = HashMap::<_, Vec<_>>::new();
        for &corner in &stops {
            for walk in outline.walks(corner, true) {
                let mut run = vec![corner];
                for vertex in walk {
                    run.push(vertex);
                    if stops.contains(&vertex) {
                        runs.entry((corner, vertex)).or_default().push(run);
                        break;
                    }
                }
            }
        }
        Self {
            corners,
            runs,
            points,
        }
    }

    /// The distance of `point` from the nearest of `runs`.
    fn distance(&self, runs: &[Vec<u32>], point: [f64; 3]) -> f64 {
        let at = |vertex: u32| self.points.point(index_from_u32(vertex)).into();
        runs.iter()
            .flat_map(|run| run.windows(2))
            .map(|pair| segment_distance(point, at(pair[0]), at(pair[1])))
            .fold(f64::INFINITY, f64::min)
    }
}

fn loop_vertices<'ir>(
    ir: &'ir CadIr,
    index: &'ir Places,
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
    index: &'ir Places,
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

fn coedge_ends<'ir>(
    ir: &'ir CadIr,
    index: &Places,
    coedge: &Coedge,
) -> Option<(&'ir VertexId, &'ir VertexId)> {
    let edge = ir.geometry.edges.get(*index.edges.get(&coedge.edge)?)?;
    Some(edge.ends.as_ref()?.along(coedge.sense))
}

fn display_loop_votes<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &Places,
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
        match (
            boundary.runs.get(&(start, end)),
            boundary.runs.get(&(end, start)),
        ) {
            (Some(_), None) => {
                votes.with = votes
                    .with
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("display loop vote count overflow"))?;
            }
            (None, Some(_)) => {
                votes.against = votes
                    .against
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("display loop vote count overflow"))?;
            }
            (None, None) => {}
            (Some(with), Some(against)) => {
                let Some(&edge) = index.edges.get(&coedge.edge) else {
                    continue;
                };
                let Some(middle) = index.point_along(admission, ir, edge, 0.5)? else {
                    continue;
                };
                let middle = middle.into();
                match boundary
                    .distance(with, middle)
                    .total_cmp(&boundary.distance(against, middle))
                {
                    std::cmp::Ordering::Less => {
                        votes.near_with = votes.near_with.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("display loop vote count overflow")
                        })?;
                    }
                    std::cmp::Ordering::Greater => {
                        votes.near_against =
                            votes.near_against.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("display loop vote count overflow")
                            })?;
                    }
                    std::cmp::Ordering::Equal => {}
                }
            }
        }
    }
    Ok(votes)
}

fn loop_components(ir: &CadIr, index: &Places) -> Vec<Vec<LoopId>> {
    let loops = &ir.geometry.loops;
    let uses = loops.iter().enumerate().flat_map(|(position, loop_)| {
        loop_coedges(ir, index, &loop_.id).map(move |coedge| (position, &coedge.edge))
    });
    groups(&labels(loops.len(), uses))
        .into_iter()
        .map(|group| group.into_iter().map(|at| loops[at].id.clone()).collect())
        .collect()
}

fn display_sense<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    ir: &CadIr,
    index: &Places,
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

fn surface_normal_at<'ctx, 'arena: 'ctx>(
    admission: EvaluationAdmission<'ctx, 'arena>,
    geometry: &SurfaceGeometry,
    point: [f64; 3],
    reach: f64,
) -> Result<Option<[f64; 3]>, CodecError> {
    let target = Point3::new(point[0], point[1], point[2]);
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
        (uv.map(cadmpeg_ir::scalar::FinitePoint2::get), 1.0)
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

pub(crate) fn face_triangle_map(ir: &CadIr) -> HashMap<FaceId, Vec<Triangle>> {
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

fn reverse_loop(ir: &mut CadIr, index: &Places, loop_id: &LoopId) -> Result<(), CodecError> {
    let Some(&loop_index) = index.loops.get(loop_id) else {
        return Ok(());
    };
    let pcurves = &ir.geometry.pcurves;
    let unstated = |use_: &PcurveUse| -> Result<_, CodecError> {
        Ok(index
            .pcurves
            .get(&use_.pcurve)
            .and_then(|&at| pcurves[at].parameter_range())
            .and_then(|range| DirectedParameterRange::new(range.get()).ok()))
    };
    let loop_ = &mut ir.geometry.loops[loop_index];
    if loop_.coedges().iter().any(|coedge_id| {
        index
            .coedges
            .get(coedge_id)
            .is_some_and(|&ci| ir.geometry.coedges[ci].use_curve.is_some())
    }) {
        return Ok(());
    }
    for coedge_id in loop_.coedges() {
        let Some(&coedge_index) = index.coedges.get(coedge_id) else {
            return Err(CodecError::malformed(
                "closed-shell loop names a missing coedge",
            ));
        };
        let coedge = &mut ir.geometry.coedges[coedge_index];
        coedge.sense = coedge.sense.reversed();
        reverse_uses(&mut coedge.pcurves, unstated)?;
    }
    loop_.boundary.reverse(unstated)
}

fn newell(ring: &[[f64; 3]]) -> [f64; 3] {
    let mut normal = [0.0; 3];
    if ring.len() < 3 {
        return normal;
    }
    for (current, next) in ring.iter().zip(ring.iter().cycle().skip(1)) {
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

use cadmpeg_ir::math::array::{cross, distance, dot, scale, segment_distance, sub};

#[cfg(test)]
pub(crate) fn attach_loop_mesh(ir: &mut CadIr) {
    use cadmpeg_ir::ids::TessellationId;
    use cadmpeg_ir::tessellation::{
        fan_indices, Tessellation, TessellationMesh, TessellationTriangleGroup,
    };

    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    let mut groups = Vec::new();
    let index = Places::new(ir);
    for face in &ir.geometry.faces {
        let loop_id = face.loops.stated().next().expect("cube loop");
        let ring = index
            .loop_ring(EvaluationAdmission::Standard, ir, loop_id)
            .expect("cube ring")
            .expect("cube ring")
            .points;
        let start = u32::try_from(triangles.len()).expect("triangle ordinal");
        let base = u32::try_from(vertices.len()).expect("vertex ordinal");
        vertices.extend_from_slice(&ring);
        let count = u32::try_from(ring.len()).expect("ring length");
        triangles.extend(fan_indices(base..base + count));
        let end = u32::try_from(triangles.len()).expect("triangle ordinal");
        groups.push(
            TessellationTriangleGroup::new(None, (start..end).collect()).with_face(face.id.clone()),
        );
    }
    let mesh = TessellationMesh::from_list_lanes(vertices, triangles, None).expect("mesh");
    let tessellation = Tessellation::new(
        TessellationId::mint("catia:standard:tessellation#cube").expect("tessellation identity"),
        mesh,
        Vec::new(),
    )
    .expect("tessellation")
    .with_triangle_groups(groups)
    .expect("triangle groups");
    ir.model.tessellations.push(tessellation);
}

#[cfg(test)]
mod tests {
    use super::{
        attach_loop_mesh, orient_shells, reverse_loop, Places, DISPLAY_VERTEX_TOLERANCE_MM,
    };
    use crate::test_support::test_geometry::line_pcurve;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::examples::unit_cube;
    use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve, PlaneSurface, TorusSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::TessellationId;
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh, TessellationTriangleGroup};
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point,
        Sense, Vertex,
    };

    fn orient(ir: &mut CadIr) {
        orient_shells(
            EvaluationAdmission::Standard,
            ir,
            &crate::face_family::FaceFamilies::default(),
        )
        .expect("orient shells");
    }

    fn reverse_faces(ir: &mut CadIr, faces: std::ops::Range<usize>) {
        let index = Places::new(ir);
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
        use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveMetadata};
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
            geometry: line_pcurve(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)),
            metadata: PcurveMetadata::general(
                None,
                cadmpeg_ir::scalar::FiniteVector::new([0.25, 0.75]),
                None,
            ),
        });
        ir.geometry.coedges[index].pcurves = vec![PcurveUse::new(id)];
        let sense = ir.geometry.coedges[index].sense;
        let traversed = |ir: &CadIr| {
            ir.geometry.coedges[index].pcurves[0]
                .parameter_range
                .map(super::DirectedParameterRange::endpoints)
        };

        let lookup = Places::new(&ir);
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

    fn patch(
        surface: SolvedSurfaceGeometry,
        points: &[Point3],
        loops: &[&[(usize, usize, Option<CircleCurve>)]],
        triangles: Vec<[u32; 3]>,
    ) -> CadIr {
        let mut ir = CadIr::empty();
        let surface_id = SurfaceId::mint("catia:test:surface#0").expect("surface");
        ir.geometry.surfaces.push(Surface::new(
            surface_id.clone(),
            SurfaceGeometry::Solved(surface),
        ));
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
                ir.geometry.vertices.push(Vertex::new(vertex(*from), point));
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
                ir.geometry
                    .curves
                    .push(Curve::new(curve.clone(), CurveGeometry::Solved(geometry)));
                let edge = EdgeId::mint(format!("catia:test:edge#{ordinal}")).expect("edge");
                ir.geometry.edges.push(Edge {
                    ends: Some(EdgeEnds::new(vertex(*from), vertex(*to))),
                    ..Edge::new(
                        edge.clone(),
                        EdgeCarrier::new(Some(curve), Some([0.0, end])).expect("range"),
                    )
                });
                let coedge =
                    CoedgeId::mint(format!("catia:test:coedge#{ordinal}")).expect("coedge");
                ir.geometry.coedges.push(Coedge::new(
                    coedge.clone(),
                    loop_id.clone(),
                    edge,
                    coedge.clone(),
                    Sense::Forward,
                ));
                coedges.push(coedge);
            }
            ir.geometry.loops.push(Loop {
                id: loop_id.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("ring")),
            });
            loop_ids.push(loop_id);
        }
        ir.geometry.faces.push(Face::new(
            face.clone(),
            ShellId::mint("catia:test:shell#0").expect("shell"),
            surface_id,
            Sense::Forward,
            FaceLoops::unspecified(loop_ids),
        ));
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

    fn unit_plane() -> SolvedSurfaceGeometry {
        cadmpeg_test_support::model::xy_plane()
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
    fn a_boundary_that_touches_itself_at_a_vertex_keeps_its_runs() {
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
            Point3::new(1.5, -0.1, 0.0),
            Point3::new(1.5, 0.1, 0.0),
        ];
        for (triangles, sense) in [
            (vec![[0, 2, 3], [0, 3, 1], [0, 4, 5]], Sense::Forward),
            (vec![[0, 3, 2], [0, 1, 3], [0, 5, 4]], Sense::Reversed),
        ] {
            let mut ir = patch(
                unit_plane(),
                &points,
                &[&[(0, 1, Some(arc)), (1, 0, None)]],
                triangles,
            );
            orient(&mut ir);
            assert_eq!(coedge_senses(&ir), vec![sense; 2]);
        }
    }

    #[test]
    fn a_display_vertex_is_a_corner_within_the_rounding_of_its_coordinates() {
        let mut ir = patch(
            unit_plane(),
            &[
                Point3::new(100_000.0, 0.0, 0.0),
                Point3::new(100_002.0, 0.0, 0.0),
                Point3::new(100_001.0, 1.0, 0.0),
            ],
            &[&TRIANGLE],
            vec![[0, 2, 1]],
        );
        for point in &mut ir.geometry.points {
            let at = point.position().get();
            point.set_position(
                FinitePoint3::new(Point3::new(at.x + 0.003, at.y, at.z)).expect("finite"),
            );
        }
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), vec![Sense::Reversed; 3]);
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

    #[test]
    fn equal_area_planar_loops_do_not_both_count_as_outer() {
        let mut ir = patch(
            unit_plane(),
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.0),
                Point3::new(2.0, 1.0, 0.0),
                Point3::new(0.0, 0.0, 10.0),
                Point3::new(1.0, 0.0, 10.0),
                Point3::new(0.0, 1.0, 10.0),
            ],
            &[
                &[(0, 2, None), (2, 1, None), (1, 0, None)],
                &[(3, 5, None), (5, 4, None), (4, 3, None)],
            ],
            vec![[6, 7, 8]],
        );
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), vec![Sense::Forward; 6]);
    }

    #[test]
    fn reverse_loop_skips_loops_with_coedge_use_curve() {
        let mut ir = patch(
            unit_plane(),
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            &[&TRIANGLE],
            vec![[0, 1, 2]],
        );
        let curve = ir.geometry.edges[0].curve().cloned().expect("curve");
        ir.geometry.coedges[0].use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
            curve,
            parameter_range: cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0])
                .expect("interval"),
        });
        let loop_id = ir.geometry.loops[0].id.clone();
        let lookup = Places::new(&ir);
        reverse_loop(&mut ir, &lookup, &loop_id).expect("reverse skipped");
        assert_eq!(coedge_senses(&ir), vec![Sense::Forward; 3]);
    }

    #[test]
    fn a_planar_loop_with_a_chord_gives_no_reading() {
        let outer = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            10.0,
        )
        .expect("outer circle");
        let inner = CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("inner circle");
        let mut ir = patch(
            unit_plane(),
            &[
                Point3::new(10.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(0.0, 10.0, 0.0),
            ],
            &[&[(0, 0, Some(outer))], &[(1, 1, Some(inner))]],
            vec![[0, 1, 2]],
        );
        ir.model.tessellations.clear();
        ir.geometry.edges[0].carrier = EdgeCarrier::new(None, None).expect("no curve");
        ir.geometry.coedges[0].sense = Sense::Forward;
        ir.geometry.coedges[1].sense = Sense::Reversed;
        let before = coedge_senses(&ir);
        orient(&mut ir);
        assert_eq!(coedge_senses(&ir), before);
    }
}
