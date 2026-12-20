// SPDX-License-Identifier: Apache-2.0
//! Attach a closed negative shell that lies inside a positive shell of the same body.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Edge, Face, Loop, Sense};
use cadmpeg_ir::CadIr;

/// Triangles one shell may carry into the containment test.
/// A shell past this cap stays its own region.
// resource-cap: MAX_VOID_SHELL_TRIANGLES = N
const MAX_VOID_SHELL_TRIANGLES: usize = 65_536;
const MIN_CLOSED_SOLID_VOLUME_MM3: f64 = 1.0e-3;
const EPS_WITNESS_SEPARATION_FRACTION: f64 = 1.0e-4;
const MIN_WITNESS_SEPARATION_MM: f64 = 1.0e-6;
const EPS_BOX_CONTAINMENT_FRACTION: f64 = 1.0e-6;
const MIN_BOX_CONTAINMENT_MM: f64 = 1.0e-9;
const EPS_RAY_ORIGIN_FRACTION: f64 = 1.0e-8;
const EPS_RAY_HIT_MERGE_FRACTION: f64 = 1.0e-7;
const EPS_RAY_PARALLEL: f64 = 1.0e-12;
const RAYS: [[f64; 3]; 3] = [[1.0, 0.37, 0.13], [0.19, 1.0, 0.41], [0.23, -0.17, 1.0]];

struct ShellMetric {
    shell: ShellId,
    region: RegionId,
    body: String,
    volume: f64,
    min: Point3,
    max: Point3,
    diagonal: f64,
    triangles: Vec<[Point3; 3]>,
    witnesses: Vec<Point3>,
}

struct Move {
    shell: ShellId,
    void_region: RegionId,
    host_region: RegionId,
}

/// Move each closed negative shell into the smallest positive shell of the same body that contains it.
pub(crate) fn attach(ir: &mut CadIr, annotations: &mut Annotations) {
    let metrics = measure(ir);
    let moves = decide(&metrics);
    if moves.is_empty() {
        return;
    }
    let mut removed = HashSet::new();
    for relocation in moves {
        let Some(host) = ir
            .geometry
            .regions
            .iter_mut()
            .find(|region| region.id == relocation.host_region)
        else {
            continue;
        };
        host.push_shell(relocation.shell.clone());
        if let Some(shell) = ir
            .geometry
            .shells
            .iter_mut()
            .find(|shell| shell.id == relocation.shell)
        {
            shell.region = relocation.host_region;
        }
        removed.insert(relocation.void_region.as_str().to_owned());
    }
    if removed.is_empty() {
        return;
    }
    ir.geometry
        .regions
        .retain(|region| !removed.contains(region.id.as_str()));
    annotations.retain_entities(|id| !removed.contains(id));
}

struct Draft {
    shell: ShellId,
    region: RegionId,
    body: String,
    faces: Vec<usize>,
}

fn measure(ir: &CadIr) -> Vec<ShellMetric> {
    let stored = stored_surface_ids(ir);
    // A stored surface makes the vertex fan the wrong solid. A part whose
    // faces all name a stored surface has nothing this pass can measure.
    if ir
        .geometry
        .faces
        .iter()
        .all(|face| stored.contains(face.surface.as_str()))
    {
        return Vec::new();
    }
    let index = GeometryIndex::collect(ir);
    let (drafts, per_body) = closed_drafts(ir, &index);
    shell_metrics(ir, &stored, &index, drafts, &per_body)
}

fn stored_surface_ids(ir: &CadIr) -> HashSet<&str> {
    ir.geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect()
}

struct GeometryIndex<'a> {
    coedges: HashMap<&'a str, &'a cadmpeg_ir::topology::Coedge>,
    edges: HashMap<&'a str, &'a Edge>,
    loops: HashMap<&'a str, &'a Loop>,
    vertex_at: HashMap<&'a str, Point3>,
    faces_of: HashMap<&'a str, Vec<usize>>,
    shells: HashMap<&'a str, &'a cadmpeg_ir::topology::Shell>,
}

impl<'a> GeometryIndex<'a> {
    fn collect(ir: &'a CadIr) -> Self {
        let mut coedges = HashMap::new();
        for coedge in &ir.geometry.coedges {
            coedges.insert(coedge.id.as_str(), coedge);
        }
        let mut edges = HashMap::new();
        for edge in &ir.geometry.edges {
            edges.insert(edge.id.as_str(), edge);
        }
        let mut points = HashMap::new();
        for point in &ir.geometry.points {
            points.insert(point.id.as_str(), point.position().get());
        }
        let mut vertex_at = HashMap::new();
        for vertex in &ir.geometry.vertices {
            if let Some(position) = points.get(vertex.point.as_str()) {
                vertex_at.insert(vertex.id.as_str(), *position);
            }
        }
        let mut loops = HashMap::new();
        for boundary in &ir.geometry.loops {
            loops.insert(boundary.id.as_str(), boundary);
        }
        let mut faces_of: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, face) in ir.geometry.faces.iter().enumerate() {
            faces_of.entry(face.shell.as_str()).or_default().push(index);
        }
        let mut shells = HashMap::new();
        for shell in &ir.geometry.shells {
            shells.insert(shell.id.as_str(), shell);
        }
        Self {
            coedges,
            edges,
            loops,
            vertex_at,
            faces_of,
            shells,
        }
    }
}

fn closed_drafts<'a>(
    ir: &'a CadIr,
    index: &GeometryIndex<'a>,
) -> (Vec<Draft>, HashMap<&'a str, usize>) {
    let mut drafts = Vec::new();
    let mut per_body: HashMap<&str, usize> = HashMap::new();
    for region in &ir.geometry.regions {
        if region.unstated.is_some() {
            continue;
        }
        let shell_ids: Vec<_> = region.stated_shells().cloned().collect();
        let [shell_id] = shell_ids.as_slice() else {
            continue;
        };
        let Some(shell) = index.shells.get(shell_id.as_str()) else {
            continue;
        };
        if shell.unstated.is_some() || !shell.members.is_empty() {
            continue;
        }
        let Some(face_indices) = index.faces_of.get(shell.id.as_str()) else {
            continue;
        };
        let faces = face_list(ir, face_indices);
        if faces.len() != face_indices.len()
            || !manifold_closed(&faces, &index.loops, &index.coedges)
        {
            continue;
        }
        *per_body.entry(region.body.as_str()).or_default() += 1;
        drafts.push(Draft {
            shell: shell.id.clone(),
            region: region.id.clone(),
            body: region.body.as_str().to_owned(),
            faces: face_indices.clone(),
        });
    }
    (drafts, per_body)
}

fn shell_metrics(
    ir: &CadIr,
    stored: &HashSet<&str>,
    index: &GeometryIndex<'_>,
    drafts: Vec<Draft>,
    per_body: &HashMap<&str, usize>,
) -> Vec<ShellMetric> {
    let mut metrics = Vec::new();
    for draft in drafts {
        if per_body.get(draft.body.as_str()).copied().unwrap_or(0) < 2 {
            continue;
        }
        let faces = face_list(ir, &draft.faces);
        let Some(triangles) = shell_triangles(
            stored,
            &faces,
            &index.loops,
            &index.coedges,
            &index.edges,
            &index.vertex_at,
        ) else {
            continue;
        };
        let Some(metric) = metric_from_triangles(draft, triangles) else {
            continue;
        };
        metrics.push(metric);
    }
    metrics
}

fn face_list<'a>(ir: &'a CadIr, indices: &[usize]) -> Vec<&'a Face> {
    indices
        .iter()
        .filter_map(|index| ir.geometry.faces.get(*index))
        .collect()
}

fn manifold_closed(
    faces: &[&Face],
    loops: &HashMap<&str, &Loop>,
    coedges: &HashMap<&str, &cadmpeg_ir::topology::Coedge>,
) -> bool {
    if faces.is_empty() {
        return false;
    }
    let mut uses: HashMap<&str, u32> = HashMap::new();
    for face in faces {
        if face.loops.boundary().is_none() {
            return false;
        }
        for loop_id in face.loops.stated() {
            let Some(boundary) = loops.get(loop_id.as_str()) else {
                return false;
            };
            let ids = boundary.coedges();
            if ids.is_empty() {
                return false;
            }
            for id in ids {
                let Some(coedge) = coedges.get(id.as_str()) else {
                    return false;
                };
                *uses.entry(coedge.edge.as_str()).or_default() += 1;
            }
        }
    }
    !uses.is_empty() && uses.values().all(|count| *count == 2)
}

fn shell_triangles(
    stored: &HashSet<&str>,
    faces: &[&Face],
    loops: &HashMap<&str, &Loop>,
    coedges: &HashMap<&str, &cadmpeg_ir::topology::Coedge>,
    edges: &HashMap<&str, &Edge>,
    vertex_at: &HashMap<&str, Point3>,
) -> Option<Vec<[Point3; 3]>> {
    // A curved face fanned from its corners is the wrong solid. A shell
    // that names a stored surface stays its own region.
    if faces
        .iter()
        .any(|face| stored.contains(face.surface.as_str()))
    {
        return None;
    }
    if faces.iter().copied().all(single_loop) {
        return fan_shell(faces, loops, coedges, edges, vertex_at);
    }
    None
}

fn single_loop(face: &Face) -> bool {
    face.loops.stated().count() == 1
}

fn fan_shell(
    faces: &[&Face],
    loops: &HashMap<&str, &Loop>,
    coedges: &HashMap<&str, &cadmpeg_ir::topology::Coedge>,
    edges: &HashMap<&str, &Edge>,
    vertex_at: &HashMap<&str, Point3>,
) -> Option<Vec<[Point3; 3]>> {
    let mut triangles = Vec::new();
    for face in faces {
        for loop_id in face.loops.stated() {
            let boundary = loops.get(loop_id.as_str())?;
            let polygon = loop_polygon(boundary, coedges, edges, vertex_at)?;
            let added = polygon.len().checked_sub(2)?;
            let total = triangles.len().checked_add(added)?;
            if total > MAX_VOID_SHELL_TRIANGLES {
                return None;
            }
            let anchor = polygon[0];
            for index in 1..polygon.len() - 1 {
                triangles.push([anchor, polygon[index], polygon[index + 1]]);
            }
        }
    }
    (!triangles.is_empty()).then_some(triangles)
}

fn metric_from_triangles(draft: Draft, triangles: Vec<[Point3; 3]>) -> Option<ShellMetric> {
    let mut min = Point3::new(f64::MAX, f64::MAX, f64::MAX);
    let mut max = Point3::new(f64::MIN, f64::MIN, f64::MIN);
    for triangle in &triangles {
        for point in triangle {
            min.x = min.x.min(point.x);
            min.y = min.y.min(point.y);
            min.z = min.z.min(point.z);
            max.x = max.x.max(point.x);
            max.y = max.y.max(point.y);
            max.z = max.z.max(point.z);
        }
    }
    let volume = signed_volume(&triangles)?;
    if !volume.is_finite() || volume.abs() < MIN_CLOSED_SOLID_VOLUME_MM3 {
        return None;
    }
    let diagonal = max.vector_from(min).norm();
    let witnesses = witnesses(&triangles, diagonal);
    if witnesses.is_empty() {
        return None;
    }
    Some(ShellMetric {
        shell: draft.shell,
        region: draft.region,
        body: draft.body,
        volume,
        min,
        max,
        diagonal,
        triangles,
        witnesses,
    })
}

fn loop_polygon(
    boundary: &Loop,
    coedges: &HashMap<&str, &cadmpeg_ir::topology::Coedge>,
    edges: &HashMap<&str, &Edge>,
    vertex_at: &HashMap<&str, Point3>,
) -> Option<Vec<Point3>> {
    let ids = boundary.coedges();
    if ids.is_empty() {
        return None;
    }
    let mut polygon = Vec::with_capacity(ids.len());
    for id in ids {
        let coedge = coedges.get(id.as_str())?;
        let edge = edges.get(coedge.edge.as_str())?;
        let ends = edge.ends.as_ref()?;
        let vertex = match coedge.sense {
            Sense::Forward => ends.start.as_str(),
            Sense::Reversed => ends.end.as_str(),
        };
        let point = *vertex_at.get(vertex)?;
        if !point.x.is_finite() || !point.y.is_finite() || !point.z.is_finite() {
            return None;
        }
        let distinct = polygon
            .last()
            .is_none_or(|previous: &Point3| previous.distance(point) > 0.0);
        if distinct {
            polygon.push(point);
        }
    }
    if polygon.len() >= 2
        && polygon
            .last()
            .is_some_and(|last| polygon[0].distance(*last) == 0.0)
    {
        polygon.pop();
    }
    (polygon.len() >= 3).then_some(polygon)
}

fn signed_volume(triangles: &[[Point3; 3]]) -> Option<f64> {
    let mut count = 0.0_f64;
    let mut sum = Vector3::new(0.0, 0.0, 0.0);
    for triangle in triangles {
        for point in triangle {
            sum = Vector3::new(sum.x + point.x, sum.y + point.y, sum.z + point.z);
            count += 1.0;
        }
    }
    if count == 0.0 {
        return None;
    }
    let origin = sum.scale(count.recip());
    let mut six = 0.0;
    for [a, b, c] in triangles {
        let left = Vector3::new(a.x - origin.x, a.y - origin.y, a.z - origin.z);
        let middle = Vector3::new(b.x - origin.x, b.y - origin.y, b.z - origin.z);
        let right = Vector3::new(c.x - origin.x, c.y - origin.y, c.z - origin.z);
        six += left.dot(middle.cross(right));
    }
    six.is_finite().then_some(six / 6.0)
}

fn witnesses(triangles: &[[Point3; 3]], diagonal: f64) -> Vec<Point3> {
    let mut ranked = Vec::new();
    for triangle in triangles {
        let area = triangle_area(*triangle);
        if area > 0.0 {
            ranked.push((area, centroid(*triangle)));
        }
    }
    ranked.sort_by(|left, right| right.0.total_cmp(&left.0));
    let separation = (diagonal * EPS_WITNESS_SEPARATION_FRACTION).max(MIN_WITNESS_SEPARATION_MM);
    let mut picked = Vec::new();
    for (_, point) in ranked {
        if picked
            .iter()
            .any(|kept: &Point3| kept.distance(point) < separation)
        {
            continue;
        }
        picked.push(point);
        if picked.len() == 3 {
            break;
        }
    }
    picked
}

fn triangle_area([a, b, c]: [Point3; 3]) -> f64 {
    b.vector_from(a).cross(c.vector_from(a)).norm() * 0.5
}

fn centroid([a, b, c]: [Point3; 3]) -> Point3 {
    Point3::new(
        (a.x + b.x + c.x) / 3.0,
        (a.y + b.y + c.y) / 3.0,
        (a.z + b.z + c.z) / 3.0,
    )
}

fn decide(metrics: &[ShellMetric]) -> Vec<Move> {
    let mut moves = Vec::new();
    for void in metrics
        .iter()
        .filter(|metric| metric.volume < -MIN_CLOSED_SOLID_VOLUME_MM3)
    {
        let mut containers = Vec::new();
        let mut blocked = false;
        for other in metrics {
            if other.shell == void.shell || other.body != void.body {
                continue;
            }
            match relation(void, other) {
                Relation::Outside => {}
                Relation::Unknown if other.volume < -MIN_CLOSED_SOLID_VOLUME_MM3 => blocked = true,
                Relation::Unknown => {}
                Relation::Inside if other.volume > MIN_CLOSED_SOLID_VOLUME_MM3 => {
                    containers.push(other);
                }
                Relation::Inside => blocked = true,
            }
        }
        if blocked {
            continue;
        }
        let Some(host) = containers
            .iter()
            .min_by(|left, right| left.volume.abs().total_cmp(&right.volume.abs()))
        else {
            continue;
        };
        if void.volume.abs() >= host.volume.abs() {
            continue;
        }
        moves.push(Move {
            shell: void.shell.clone(),
            void_region: void.region.clone(),
            host_region: host.region.clone(),
        });
    }
    moves
}

enum Relation {
    Inside,
    Outside,
    Unknown,
}

fn relation(inner: &ShellMetric, outer: &ShellMetric) -> Relation {
    let tolerance = (outer.diagonal * EPS_BOX_CONTAINMENT_FRACTION).max(MIN_BOX_CONTAINMENT_MM);
    if inner.min.x <= outer.min.x + tolerance
        || inner.min.y <= outer.min.y + tolerance
        || inner.min.z <= outer.min.z + tolerance
        || inner.max.x >= outer.max.x - tolerance
        || inner.max.y >= outer.max.y - tolerance
        || inner.max.z >= outer.max.z - tolerance
    {
        return Relation::Outside;
    }
    let mut unknown = false;
    for witness in &inner.witnesses {
        match contains(*witness, outer) {
            Some(true) => {}
            Some(false) => return Relation::Outside,
            None => unknown = true,
        }
    }
    if unknown {
        Relation::Unknown
    } else {
        Relation::Inside
    }
}

fn contains(origin: Point3, shell: &ShellMetric) -> Option<bool> {
    let scale = shell.diagonal.max(1.0);
    let near = EPS_RAY_ORIGIN_FRACTION * scale;
    let merge = EPS_RAY_HIT_MERGE_FRACTION * scale;
    let mut votes = [false; 3];
    for (index, direction) in ray_directions().into_iter().enumerate() {
        votes[index] = odd_crossings(origin, direction, &shell.triangles, near, merge)?;
    }
    if votes.iter().all(|inside| *inside) {
        Some(true)
    } else if votes.iter().all(|inside| !*inside) {
        Some(false)
    } else {
        None
    }
}

fn ray_directions() -> [Vector3; 3] {
    RAYS.map(|[x, y, z]| {
        Vector3::new(x, y, z)
            .unit()
            .unwrap_or(Vector3::new(1.0, 0.0, 0.0))
    })
}

fn odd_crossings(
    origin: Point3,
    direction: Vector3,
    triangles: &[[Point3; 3]],
    near: f64,
    merge: f64,
) -> Option<bool> {
    let mut hits = Vec::new();
    for triangle in triangles {
        let Some(distance) = ray_triangle(origin, direction, *triangle) else {
            continue;
        };
        if distance <= near {
            return None;
        }
        hits.push(distance);
    }
    hits.sort_by(f64::total_cmp);
    let mut count = 0_u32;
    let mut previous = f64::NEG_INFINITY;
    for distance in hits {
        if distance - previous > merge {
            count += 1;
            previous = distance;
        }
    }
    Some(count % 2 == 1)
}

fn ray_triangle(origin: Point3, direction: Vector3, triangle: [Point3; 3]) -> Option<f64> {
    let corner = Vector3::new(triangle[0].x, triangle[0].y, triangle[0].z);
    let left = Vector3::new(triangle[1].x, triangle[1].y, triangle[1].z);
    let right = Vector3::new(triangle[2].x, triangle[2].y, triangle[2].z);
    let from = Vector3::new(origin.x, origin.y, origin.z);
    let edge_u = sub(left, corner);
    let edge_v = sub(right, corner);
    let determinant_vector = direction.cross(edge_v);
    let determinant = edge_u.dot(determinant_vector);
    if determinant.abs() <= EPS_RAY_PARALLEL {
        return None;
    }
    let inverse = determinant.recip();
    let offset = sub(from, corner);
    let bary_u = offset.dot(determinant_vector) * inverse;
    if !(0.0..=1.0).contains(&bary_u) {
        return None;
    }
    let cross_offset = offset.cross(edge_u);
    let bary_v = direction.dot(cross_offset) * inverse;
    if bary_v < 0.0 || bary_u + bary_v > 1.0 {
        return None;
    }
    let distance = edge_v.dot(cross_offset) * inverse;
    distance
        .is_finite()
        .then_some(distance)
        .filter(|distance| *distance > 0.0)
}

fn sub(left: Vector3, right: Vector3) -> Vector3 {
    Vector3::new(left.x - right.x, left.y - right.y, left.z - right.z)
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::annotations::Annotations;
    use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
        LoopRing, Region, Sense, Shell, Vertex,
    };
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::CadIr;

    const CORNERS: [[f64; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    const FACES: [[usize; 4]; 6] = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [3, 7, 6, 2],
        [0, 4, 7, 3],
        [1, 2, 6, 5],
    ];

    fn mint<T>(
        text: String,
        new: impl Fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>,
    ) -> T {
        new(text).expect("identity grammar")
    }

    fn add_cube(
        ir: &mut CadIr,
        body_name: &str,
        name: &str,
        origin: Point3,
        size: f64,
        outward: bool,
        face_limit: usize,
    ) {
        let body: BodyId = mint(format!("catia:test:body#{body_name}"), BodyId::mint);
        if !ir
            .geometry
            .bodies
            .iter()
            .any(|existing| existing.id == body)
        {
            ir.geometry.bodies.push(Body {
                id: body.clone(),
                kind: BodyKind::Solid,
                transform: None,
                name: None,
                color: None,
                visible: None,
                unstated: None,
            });
        }
        let region: RegionId = mint(format!("catia:test:region#{name}"), RegionId::mint);
        let shell: ShellId = mint(format!("catia:test:shell#{name}"), ShellId::mint);
        let surface = mint(
            format!("catia:test:surface#{name}"),
            cadmpeg_ir::ids::SurfaceId::mint,
        );
        ir.geometry
            .regions
            .push(Region::new(region.clone(), body, vec![shell.clone()]));
        ir.geometry.shells.push(Shell::new(shell.clone(), region));
        let mut edge_of: std::collections::HashMap<(usize, usize), (usize, usize, EdgeId)> =
            std::collections::HashMap::new();
        for (face_index, corners) in FACES.iter().enumerate().take(face_limit) {
            let order = if outward {
                *corners
            } else {
                [corners[0], corners[3], corners[2], corners[1]]
            };
            let face: FaceId = mint(format!("catia:test:face#{name}-{face_index}"), FaceId::mint);
            let boundary: LoopId =
                mint(format!("catia:test:loop#{name}-{face_index}"), LoopId::mint);
            let mut coedge_ids = Vec::new();
            for (slot, pair) in order.iter().zip(order.iter().cycle().skip(1)).enumerate() {
                let (start, end) = (*pair.0, *pair.1);
                let key = (start.min(end), start.max(end));
                let edge = if let Some((_, _, id)) = edge_of.get(&key) {
                    id.clone()
                } else {
                    let id: EdgeId = mint(
                        format!("catia:test:edge#{name}-{}", edge_of.len()),
                        EdgeId::mint,
                    );
                    let start_id: VertexId =
                        mint(format!("catia:test:vertex#{name}-{start}"), VertexId::mint);
                    let end_id: VertexId =
                        mint(format!("catia:test:vertex#{name}-{end}"), VertexId::mint);
                    ir.geometry.edges.push(Edge {
                        id: id.clone(),
                        carrier: EdgeCarrier::unbounded(None),
                        ends: Some(EdgeEnds::new(start_id, end_id)),
                        tolerance: None,
                    });
                    edge_of.insert(key, (start, end, id.clone()));
                    id
                };
                let (stored_start, _, _) = edge_of[&key].clone();
                let sense = if stored_start == start {
                    Sense::Forward
                } else {
                    Sense::Reversed
                };
                let coedge = mint(
                    format!("catia:test:coedge#{name}-{face_index}-{slot}"),
                    cadmpeg_ir::ids::CoedgeId::mint,
                );
                coedge_ids.push(coedge.clone());
                ir.geometry.coedges.push(Coedge {
                    id: coedge.clone(),
                    owner_loop: boundary.clone(),
                    edge,
                    radial_next: coedge,
                    sense,
                    pcurves: Vec::new(),
                    use_curve: None,
                });
            }
            ir.geometry.loops.push(Loop {
                id: boundary.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(coedge_ids, Vec::new()).expect("ring")),
            });
            ir.geometry.faces.push(Face {
                id: face,
                shell: shell.clone(),
                surface: surface.clone(),
                loops: FaceLoops::classified(boundary, Vec::new()),
                sense: Sense::Forward,
                name: None,
                color: None,
                tolerance: None,
            });
        }
        for (index, corner) in CORNERS.iter().enumerate() {
            let point: PointId = mint(format!("catia:test:point#{name}-{index}"), PointId::mint);
            let vertex: VertexId =
                mint(format!("catia:test:vertex#{name}-{index}"), VertexId::mint);
            ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
                point.clone(),
                FinitePoint3::new(Point3::new(
                    origin.x + corner[0] * size,
                    origin.y + corner[1] * size,
                    origin.z + corner[2] * size,
                ))
                .expect("finite corner"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: vertex,
                point,
                tolerance: None,
            });
        }
    }

    fn regions(ir: &CadIr) -> Vec<&str> {
        ir.geometry
            .regions
            .iter()
            .map(|region| region.id.as_str())
            .collect()
    }

    #[test]
    fn an_inward_cube_inside_an_outward_cube_becomes_a_void_shell() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "outer",
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "cavity",
            Point3::new(3.0, 3.0, 3.0),
            2.0,
            false,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir), ["catia:test:region#outer"]);
        let region = &ir.geometry.regions[0];
        let shells: Vec<_> = region.stated_shells().map(ShellId::as_str).collect();
        assert_eq!(
            shells,
            ["catia:test:shell#outer", "catia:test:shell#cavity"]
        );
        assert!(ir.geometry.shells.iter().any(|shell| {
            shell.id.as_str() == "catia:test:shell#cavity"
                && shell.region.as_str() == "catia:test:region#outer"
        }));
    }

    #[test]
    fn a_positive_cube_inside_another_stays_its_own_region() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "outer",
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "island",
            Point3::new(3.0, 3.0, 3.0),
            2.0,
            true,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
    }

    #[test]
    fn an_inward_cube_outside_the_outer_shell_stays_separate() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "outer",
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "other",
            Point3::new(20.0, 20.0, 20.0),
            2.0,
            false,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
    }

    #[test]
    fn side_by_side_outward_cubes_stay_separate() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "left",
            Point3::new(0.0, 0.0, 0.0),
            4.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "right",
            Point3::new(10.0, 0.0, 0.0),
            4.0,
            true,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
    }

    #[test]
    fn the_smallest_containing_shell_receives_the_void() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "large",
            Point3::new(0.0, 0.0, 0.0),
            30.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "medium",
            Point3::new(10.0, 10.0, 10.0),
            8.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "cavity",
            Point3::new(12.0, 12.0, 12.0),
            2.0,
            false,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
        assert!(ir.geometry.shells.iter().any(|shell| {
            shell.id.as_str() == "catia:test:shell#cavity"
                && shell.region.as_str() == "catia:test:region#medium"
        }));
        assert!(ir.geometry.regions.iter().any(|region| {
            region.id.as_str() == "catia:test:region#large" && region.stated_shells().count() == 1
        }));
    }

    #[test]
    fn a_negative_shell_inside_another_negative_shell_stays_separate() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "large",
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            false,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "small",
            Point3::new(3.0, 3.0, 3.0),
            2.0,
            false,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
    }

    #[test]
    fn an_inward_cube_in_another_body_stays_separate() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "host",
            "outer",
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "guest",
            "cavity",
            Point3::new(3.0, 3.0, 3.0),
            2.0,
            false,
            6,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
    }

    #[test]
    fn an_open_sheet_is_not_attached() {
        let mut ir = CadIr::empty();
        add_cube(
            &mut ir,
            "part",
            "outer",
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            true,
            6,
        );
        add_cube(
            &mut ir,
            "part",
            "sheet",
            Point3::new(3.0, 3.0, 3.0),
            2.0,
            false,
            1,
        );
        super::attach(&mut ir, &mut Annotations::default());
        assert_eq!(regions(&ir).len(), 2);
    }
}
