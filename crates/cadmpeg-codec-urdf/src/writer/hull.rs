// SPDX-License-Identifier: Apache-2.0
//! Bounded 3D convex hull for oversized URDF collision meshes.
//!
//! `MuJoCo` refuses binary STL files with more than 200,000 triangles and
//! computes the convex hull of each collision mesh itself. When a collision
//! mesh exceeds that limit, computing its 3D convex hull here produces an
//! equivalent collision mesh that usually fits well below the limit.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::array;
use cadmpeg_mechanism::robot::Mesh;

/// The most triangles a binary STL file may have for `MuJoCo`.
// resource-cap: MAX_STL_TRIANGLES = N
pub(super) const MAX_STL_TRIANGLES: usize = 200_000;

/// Maximum simultaneously active faces permitted while building a hull.
// resource-cap: MAX_HULL_WORKING_FACES = 4
const MAX_HULL_WORKING_FACES: usize = 250_000;

/// Maximum point-plane and horizon steps per convex hull computation.
// resource-cap: MAX_HULL_WORK = 4
const MAX_HULL_WORK: usize = 32_000_000;

/// Relative distance above which a point counts as outside a hull face.
const OUTSIDE_TOLERANCE: f64 = 1e-9;

/// Relative distance within which a point counts as coplanar with a face.
const COPLANAR_TOLERANCE: f64 = 1e-11;

/// Relative squared-length floor for a non-degenerate triangle cross product.
const AREA_TOLERANCE: f64 = 1e-18;

/// Scale-adjusted tolerances for one hull computation.
#[derive(Debug, Clone, Copy)]
struct Tolerances {
    outside: f64,
    coplanar: f64,
    area: f64,
}

/// Computes the outward-oriented 3D convex hull of `mesh` when it has at most
/// `max_triangles` faces.
pub(super) fn convex_hull_within(mesh: &Mesh, max_triangles: usize) -> Option<Mesh> {
    if max_triangles < 4 || mesh.triangles.is_empty() {
        return None;
    }
    let work_cap = max_triangles
        .checked_add(50_000)
        .unwrap_or(MAX_HULL_WORKING_FACES)
        .min(MAX_HULL_WORKING_FACES);
    let extracted = extract_points(mesh)?;
    let tolerances = Tolerances {
        outside: OUTSIDE_TOLERANCE * extracted.extent,
        coplanar: COPLANAR_TOLERANCE * extracted.extent,
        area: AREA_TOLERANCE * extracted.extent * extracted.extent,
    };
    let budget = WorkBudget::new(MAX_HULL_WORK);

    let simplex = initial_simplex(&extracted.points, tolerances, &budget)?;
    let mut hull = QuickHull::new(&extracted.points, simplex, tolerances, work_cap, budget)?;
    hull.expand()?;
    hull.into_mesh(&mesh.name, &extracted.raw_verts, max_triangles)
}

/// Unique referenced mesh vertices centered in `f64` for hull predicates.
struct ExtractedPoints {
    raw_verts: Vec<[f32; 3]>,
    points: Vec<[f64; 3]>,
    extent: f64,
}

/// Collects unique finite vertices referenced by `mesh.triangles`, centers them
/// in `f64` about their bounding-box midpoint, and returns the raw `f32`
/// coordinates, centered `f64` coordinates, and maximum bounding-box extent.
fn extract_points(mesh: &Mesh) -> Option<ExtractedPoints> {
    let mut used: Vec<bool> = (0..mesh.vertices.len()).map(|_| false).collect();
    for triangle in &mesh.triangles {
        for &vertex_idx in triangle {
            let index = usize::try_from(vertex_idx).ok()?;
            *used.get_mut(index)? = true;
        }
    }

    let mut seen: HashSet<[u32; 3]> = HashSet::new();
    let mut raw_verts: Vec<[f32; 3]> = Vec::new();
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];

    for (vertex, is_used) in mesh.vertices.iter().zip(used) {
        if !is_used {
            continue;
        }
        if !vertex.iter().all(|c| c.is_finite()) {
            return None;
        }
        let canonical = vertex.map(|c| c + 0.0);
        if !seen.insert(canonical.map(f32::to_bits)) {
            continue;
        }
        for axis in 0..3 {
            let value = f64::from(canonical[axis]);
            if value < min[axis] {
                min[axis] = value;
            }
            if value > max[axis] {
                max[axis] = value;
            }
        }
        raw_verts.push(canonical);
    }

    if raw_verts.len() < 4 {
        return None;
    }
    let span = array::sub(max, min);
    let extent = span[0].max(span[1]).max(span[2]);
    if !extent.is_finite() || extent <= 0.0 {
        return None;
    }
    let origin = array::scale(array::add(min, max), 0.5);
    let points: Vec<[f64; 3]> = raw_verts
        .iter()
        .map(|vertex| array::sub(vertex.map(f64::from), origin))
        .collect();
    Some(ExtractedPoints {
        raw_verts,
        points,
        extent,
    })
}

/// Finds four non-coplanar extreme points forming a positively-oriented
/// initial tetrahedron (where `v3` lies strictly behind face `(v0, v1, v2)`).
fn initial_simplex(
    points: &[[f64; 3]],
    tolerances: Tolerances,
    budget: &WorkBudget,
) -> Option<[usize; 4]> {
    // Collect axis and octant extremes so boxes immediately seed true corners.
    const DIRS: [[f64; 3]; 14] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, -1.0],
        [1.0, -1.0, 1.0],
        [1.0, -1.0, -1.0],
        [-1.0, 1.0, 1.0],
        [-1.0, 1.0, -1.0],
        [-1.0, -1.0, 1.0],
        [-1.0, -1.0, -1.0],
    ];
    let eps = tolerances.outside;
    let area_eps = tolerances.area;
    if !budget.charge_by(points.len()) {
        return None;
    }
    let mut extreme_idx = [0_usize; 14];
    let mut extreme_val = [f64::NEG_INFINITY; 14];
    for (index, &point) in points.iter().enumerate() {
        for (dir_idx, &dir) in DIRS.iter().enumerate() {
            let proj = array::dot(point, dir);
            if proj > extreme_val[dir_idx] {
                extreme_val[dir_idx] = proj;
                extreme_idx[dir_idx] = index;
            }
        }
    }

    let mut v0 = 0;
    let mut v1 = 0;
    let mut best_dist_sq = -1.0;
    for a in 0..extreme_idx.len() {
        for b in (a + 1)..extreme_idx.len() {
            let ia = extreme_idx[a];
            let ib = extreme_idx[b];
            let diff = array::sub(points[ib], points[ia]);
            let dist_sq = array::dot(diff, diff);
            if dist_sq > best_dist_sq {
                best_dist_sq = dist_sq;
                v0 = ia;
                v1 = ib;
            }
        }
    }
    if best_dist_sq <= eps * eps || v0 == v1 {
        return None;
    }

    let edge01 = array::sub(points[v1], points[v0]);
    let edge01_len = array::norm(edge01);
    if edge01_len <= eps {
        return None;
    }

    if !budget.charge_by(points.len()) {
        return None;
    }
    let mut v2 = v0;
    let mut best_cross = -1.0;
    for (index, &point) in points.iter().enumerate() {
        if index == v0 || index == v1 {
            continue;
        }
        let cross = array::norm(array::cross(array::sub(point, points[v0]), edge01));
        if cross > best_cross {
            best_cross = cross;
            v2 = index;
        }
    }
    if best_cross <= area_eps || best_cross / edge01_len <= eps {
        return None;
    }

    let plane_raw = array::cross(edge01, array::sub(points[v2], points[v0]));
    let plane_len = array::norm(plane_raw);
    if plane_len <= area_eps {
        return None;
    }
    let plane_normal = array::scale(plane_raw, 1.0 / plane_len);

    if !budget.charge_by(points.len()) {
        return None;
    }
    let mut v3 = v0;
    let mut best_signed = 0.0_f64;
    for (index, &point) in points.iter().enumerate() {
        if index == v0 || index == v1 || index == v2 {
            continue;
        }
        let signed = array::dot(plane_normal, array::sub(point, points[v0]));
        if signed.abs() > best_signed.abs() {
            best_signed = signed;
            v3 = index;
        }
    }
    if best_signed.abs() <= eps {
        return None;
    }
    if best_signed > 0.0 {
        std::mem::swap(&mut v1, &mut v2);
    }
    Some([v0, v1, v2, v3])
}

#[derive(Debug)]
struct Face {
    verts: [usize; 3],
    neighbors: [usize; 3],
    normal: [f64; 3],
    offset: f64,
    outside: Vec<usize>,
    furthest: Option<(usize, f64)>,
    generation: u32,
    alive: bool,
}

impl Face {
    fn plane(points: &[[f64; 3]], verts: [usize; 3], area_eps: f64) -> Option<([f64; 3], f64)> {
        let [a, b, c] = verts.map(|index| points[index]);
        let raw = array::cross(array::sub(b, a), array::sub(c, a));
        let len = array::norm(raw);
        if !len.is_finite() || len <= area_eps {
            return None;
        }
        let normal = array::scale(raw, 1.0 / len);
        let centroid = array::scale(array::add(array::add(a, b), c), 1.0 / 3.0);
        let offset = array::dot(normal, centroid);
        Some((normal, offset))
    }

    #[inline]
    fn distance(&self, point: [f64; 3]) -> f64 {
        array::dot(self.normal, point) - self.offset
    }

    fn edge_of(&self, u: usize, v: usize) -> Option<usize> {
        (0..3).find(|&edge| self.verts[edge] == u && self.verts[(edge + 1) % 3] == v)
    }

    fn opposite_vertex(&self, u: usize, v: usize) -> Option<usize> {
        self.verts
            .into_iter()
            .find(|&vertex| vertex != u && vertex != v)
    }
}

#[derive(Debug, Clone, Copy)]
struct QueueEntry {
    dist: f64,
    face: usize,
    generation: u32,
}

impl PartialEq for QueueEntry {
    fn eq(&self, other: &Self) -> bool {
        self.face == other.face
            && self.generation == other.generation
            && self.dist.to_bits() == other.dist.to_bits()
    }
}

impl Eq for QueueEntry {}

impl PartialOrd for QueueEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QueueEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.dist
            .total_cmp(&other.dist)
            .then_with(|| other.face.cmp(&self.face))
            .then_with(|| other.generation.cmp(&self.generation))
    }
}

#[derive(Debug, Clone, Copy)]
struct HorizonEdge {
    u: usize,
    v: usize,
    outside_face: usize,
    outside_edge: usize,
}

struct QuickHull<'a> {
    points: &'a [[f64; 3]],
    center: [f64; 3],
    eps: f64,
    coplanar_eps: f64,
    area_eps: f64,
    max_working_faces: usize,
    budget: WorkBudget,
    faces: Vec<Face>,
    free_faces: Vec<usize>,
    alive_count: usize,
    vis_stamp: Vec<u32>,
    stamp: u32,
    heap: BinaryHeap<QueueEntry>,
}

impl<'a> QuickHull<'a> {
    fn new(
        points: &'a [[f64; 3]],
        simplex: [usize; 4],
        tolerances: Tolerances,
        max_working_faces: usize,
        budget: WorkBudget,
    ) -> Option<Self> {
        let eps = tolerances.outside;
        let coplanar_eps = tolerances.coplanar;
        let area_eps = tolerances.area;
        let [v0, v1, v2, v3] = simplex;
        let center = array::scale(
            array::add(
                array::add(points[v0], points[v1]),
                array::add(points[v2], points[v3]),
            ),
            0.25,
        );
        let specs = [
            ([v0, v1, v2], [1, 2, 3]),
            ([v1, v0, v3], [0, 3, 2]),
            ([v2, v1, v3], [0, 1, 3]),
            ([v0, v2, v3], [0, 2, 1]),
        ];
        let mut faces = Vec::with_capacity(64);
        for (verts, neighbors) in specs {
            let (normal, offset) = Face::plane(points, verts, area_eps)?;
            if array::dot(normal, center) >= offset {
                return None;
            }
            faces.push(Face {
                verts,
                neighbors,
                normal,
                offset,
                outside: Vec::new(),
                furthest: None,
                generation: 1,
                alive: true,
            });
        }

        if !budget.charge_by(points.len().checked_mul(4)?) {
            return None;
        }
        for (point_idx, &point) in points.iter().enumerate() {
            if point_idx == v0 || point_idx == v1 || point_idx == v2 || point_idx == v3 {
                continue;
            }
            let mut best_face = None;
            let mut best_dist = eps;
            for (face_idx, face) in faces.iter().enumerate() {
                let dist = face.distance(point);
                if dist > best_dist {
                    best_dist = dist;
                    best_face = Some(face_idx);
                }
            }
            if let Some(face_idx) = best_face {
                let face = &mut faces[face_idx];
                face.outside.push(point_idx);
                if face.furthest.is_none_or(|(_, current)| best_dist > current) {
                    face.furthest = Some((point_idx, best_dist));
                }
            }
        }

        let mut heap = BinaryHeap::new();
        for (face_idx, face) in faces.iter().enumerate() {
            if let Some((_, dist)) = face.furthest {
                heap.push(QueueEntry {
                    dist,
                    face: face_idx,
                    generation: face.generation,
                });
            }
        }

        Some(Self {
            points,
            center,
            eps,
            coplanar_eps,
            area_eps,
            max_working_faces,
            budget,
            faces,
            free_faces: Vec::new(),
            alive_count: 4,
            vis_stamp: vec![0; 4],
            stamp: 0,
            heap,
        })
    }

    fn next_stamp(&mut self) -> u32 {
        if let Some(next) = self.stamp.checked_add(1) {
            self.stamp = next;
        } else {
            self.vis_stamp.fill(0);
            self.stamp = 1;
        }
        self.stamp
    }

    fn alloc_face(
        &mut self,
        verts: [usize; 3],
        neighbors: [usize; 3],
        normal: [f64; 3],
        offset: f64,
    ) -> Option<usize> {
        if let Some(slot) = self.free_faces.pop() {
            let generation = self.faces[slot].generation.checked_add(1)?;
            self.faces[slot] = Face {
                verts,
                neighbors,
                normal,
                offset,
                outside: Vec::new(),
                furthest: None,
                generation,
                alive: true,
            };
            Some(slot)
        } else {
            let slot = self.faces.len();
            self.faces.push(Face {
                verts,
                neighbors,
                normal,
                offset,
                outside: Vec::new(),
                furthest: None,
                generation: 1,
                alive: true,
            });
            self.vis_stamp.push(0);
            Some(slot)
        }
    }

    fn expand(&mut self) -> Option<()> {
        let mut visible = Vec::new();
        let mut horizon = Vec::new();
        let mut orphans = Vec::new();
        let mut new_faces = Vec::new();

        while let Some(entry) = self.heap.pop() {
            let face = &self.faces[entry.face];
            if !face.alive || face.generation != entry.generation {
                continue;
            }
            let Some((apex, _)) = face.furthest else {
                continue;
            };
            if face.distance(self.points[apex]) <= self.eps {
                continue;
            }

            visible.clear();
            horizon.clear();
            let mut absorbed_negative = false;
            self.collect_visible_and_horizon(
                entry.face,
                apex,
                &mut visible,
                &mut horizon,
                &mut absorbed_negative,
            )?;

            let projected = self
                .alive_count
                .checked_sub(visible.len())?
                .checked_add(horizon.len())?;
            if projected > self.max_working_faces {
                return None;
            }

            new_faces.clear();
            new_faces.reserve(horizon.len());
            for edge in &horizon {
                let verts = [edge.u, edge.v, apex];
                let (normal, offset) = Face::plane(self.points, verts, self.area_eps)?;
                if array::dot(normal, self.center) >= offset {
                    return None;
                }
                let face_id = self.alloc_face(verts, [edge.outside_face, 0, 0], normal, offset)?;
                new_faces.push(face_id);
            }

            let count = new_faces.len();
            for index in 0..count {
                let face_id = new_faces[index];
                let next_id = new_faces[(index + 1) % count];
                let prev_id = new_faces[(index + count - 1) % count];
                self.faces[face_id].neighbors[1] = next_id;
                self.faces[face_id].neighbors[2] = prev_id;

                let edge = horizon[index];
                self.faces[edge.outside_face].neighbors[edge.outside_edge] = face_id;
            }

            orphans.clear();
            for &vis_id in &visible {
                let vis_face = &mut self.faces[vis_id];
                vis_face.alive = false;
                vis_face.furthest = None;
                let moved = std::mem::take(&mut vis_face.outside);
                for pt in moved {
                    if pt != apex {
                        orphans.push(pt);
                    }
                }
                self.free_faces.push(vis_id);
            }
            self.alive_count = projected;

            self.reassign_orphans(&orphans, &new_faces, &horizon, absorbed_negative)?;

            for &face_id in &new_faces {
                let face = &self.faces[face_id];
                if let Some((_, dist)) = face.furthest {
                    self.heap.push(QueueEntry {
                        dist,
                        face: face_id,
                        generation: face.generation,
                    });
                }
            }
        }
        Some(())
    }

    /// Finds the visible face patch around `seed` for `apex` and orders its
    /// boundary into one simple closed horizon cycle of valid convex edges.
    fn collect_visible_and_horizon(
        &mut self,
        seed: usize,
        apex: usize,
        visible: &mut Vec<usize>,
        horizon: &mut Vec<HorizonEdge>,
        absorbed_negative: &mut bool,
    ) -> Option<()> {
        let stamp = self.next_stamp();
        let apex_pt = self.points[apex];
        visible.push(seed);
        self.vis_stamp[seed] = stamp;

        let mut bfs_cursor = 0;
        loop {
            while bfs_cursor < visible.len() {
                if !self.budget.charge() {
                    return None;
                }
                let face_id = visible[bfs_cursor];
                bfs_cursor = bfs_cursor.checked_add(1)?;
                let neighbors = self.faces[face_id].neighbors;
                for nb in neighbors {
                    if !self.faces[nb].alive || self.vis_stamp[nb] == stamp {
                        continue;
                    }
                    if self.faces[nb].distance(apex_pt) >= -self.coplanar_eps {
                        self.vis_stamp[nb] = stamp;
                        visible.push(nb);
                        if visible.len() >= self.alive_count {
                            return None;
                        }
                    }
                }
            }

            // Build raw horizon edges from visible faces to non-visible neighbors.
            let mut raw_edges = Vec::new();
            let mut absorb: Option<usize> = None;
            for &face_id in visible.as_slice() {
                if !self.budget.charge() {
                    return None;
                }
                let face = &self.faces[face_id];
                for edge_idx in 0..3 {
                    let nb = face.neighbors[edge_idx];
                    if self.vis_stamp[nb] == stamp {
                        continue;
                    }
                    if !self.faces[nb].alive {
                        return None;
                    }
                    let u = face.verts[edge_idx];
                    let v = face.verts[(edge_idx + 1) % 3];
                    let outside_edge = self.faces[nb].edge_of(v, u)?;
                    if !self.is_valid_horizon_edge(u, v, apex, nb) {
                        absorb = Some(nb);
                        break;
                    }
                    raw_edges.push(HorizonEdge {
                        u,
                        v,
                        outside_face: nb,
                        outside_edge,
                    });
                }
                if absorb.is_some() {
                    break;
                }
            }

            if let Some(nb) = absorb {
                self.absorb_face(nb, stamp, apex_pt, visible, absorbed_negative)?;
                continue;
            }

            if let Some(ordered) = order_single_horizon_cycle(&raw_edges) {
                horizon.clear();
                horizon.extend(ordered);
                return Some(());
            }

            // Repair non-simple or disconnected horizon by absorbing the best
            // unvisited face adjacent to the defect.
            let repair = self.pick_horizon_repair(&raw_edges, apex_pt)?;
            self.absorb_face(repair, stamp, apex_pt, visible, absorbed_negative)?;
        }
    }

    fn absorb_face(
        &mut self,
        face_id: usize,
        stamp: u32,
        apex_pt: [f64; 3],
        visible: &mut Vec<usize>,
        absorbed_negative: &mut bool,
    ) -> Option<()> {
        if self.vis_stamp[face_id] == stamp || !self.faces[face_id].alive {
            return None;
        }
        if self.faces[face_id].distance(apex_pt) < -self.coplanar_eps {
            *absorbed_negative = true;
        }
        self.vis_stamp[face_id] = stamp;
        visible.push(face_id);
        if visible.len() >= self.alive_count {
            return None;
        }
        Some(())
    }

    fn is_valid_horizon_edge(&self, u: usize, v: usize, apex: usize, nb: usize) -> bool {
        let Some((normal, offset)) = Face::plane(self.points, [u, v, apex], self.area_eps) else {
            return false;
        };
        if array::dot(normal, self.center) >= offset {
            return false;
        }
        let Some(opposite) = self.faces[nb].opposite_vertex(v, u) else {
            return false;
        };
        array::dot(normal, self.points[opposite]) - offset <= self.coplanar_eps
    }

    fn pick_horizon_repair(&self, raw_edges: &[HorizonEdge], apex_pt: [f64; 3]) -> Option<usize> {
        if raw_edges.is_empty() {
            return None;
        }
        // First prefer an unvisited face touching the visible set on 2+ edges
        // (an unvisited ear or enclosed island face).
        let mut face_counts: HashMap<usize, usize> = HashMap::new();
        for edge in raw_edges {
            let count = face_counts.entry(edge.outside_face).or_insert(0);
            *count = count.checked_add(1)?;
        }
        let mut best_ear: Option<(usize, f64)> = None;
        for (&face_id, &count) in &face_counts {
            if count >= 2 {
                let dist = self.faces[face_id].distance(apex_pt);
                if best_ear.is_none_or(|(best_id, best)| {
                    dist > best || (dist.to_bits() == best.to_bits() && face_id < best_id)
                }) {
                    best_ear = Some((face_id, dist));
                }
            }
        }
        if let Some((face_id, _)) = best_ear {
            return Some(face_id);
        }

        // Next prefer an unvisited face incident to a pinch vertex (out-degree > 1).
        let mut out_degree: HashMap<usize, usize> = HashMap::new();
        for edge in raw_edges {
            let count = out_degree.entry(edge.u).or_insert(0);
            *count = count.checked_add(1)?;
        }
        let mut best_pinch: Option<(usize, f64)> = None;
        for edge in raw_edges {
            if out_degree.get(&edge.u).copied().unwrap_or(0) > 1 {
                let dist = self.faces[edge.outside_face].distance(apex_pt);
                if best_pinch.is_none_or(|(best_id, best)| {
                    dist > best || (dist.to_bits() == best.to_bits() && edge.outside_face < best_id)
                }) {
                    best_pinch = Some((edge.outside_face, dist));
                }
            }
        }
        if let Some((face_id, _)) = best_pinch {
            return Some(face_id);
        }

        // Otherwise there are multiple disjoint cycles; absorb the best face
        // from the boundary to shrink any enclosed island.
        let mut best_any: Option<(usize, f64)> = None;
        for &face_id in face_counts.keys() {
            let dist = self.faces[face_id].distance(apex_pt);
            if best_any.is_none_or(|(best_id, best)| {
                dist > best || (dist.to_bits() == best.to_bits() && face_id < best_id)
            }) {
                best_any = Some((face_id, dist));
            }
        }
        best_any.map(|(face_id, _)| face_id)
    }

    fn reassign_orphans(
        &mut self,
        orphans: &[usize],
        new_faces: &[usize],
        horizon: &[HorizonEdge],
        check_outside_neighbors: bool,
    ) -> Option<()> {
        if orphans.is_empty() {
            return Some(());
        }
        let charge_per_orphan = if check_outside_neighbors {
            new_faces.len().checked_add(horizon.len())?
        } else {
            new_faces.len()
        };
        if !self
            .budget
            .charge_by(orphans.len().checked_mul(charge_per_orphan)?)
        {
            return None;
        }
        for &pt in orphans {
            let point = self.points[pt];
            let mut best_face = None;
            let mut best_dist = self.eps;
            for &face_id in new_faces {
                let dist = self.faces[face_id].distance(point);
                if dist > best_dist {
                    best_dist = dist;
                    best_face = Some(face_id);
                }
            }
            if best_face.is_none() && check_outside_neighbors {
                for edge in horizon {
                    let nb = edge.outside_face;
                    if !self.faces[nb].alive {
                        continue;
                    }
                    let dist = self.faces[nb].distance(point);
                    if dist > best_dist {
                        best_dist = dist;
                        best_face = Some(nb);
                    }
                }
                if let Some(nb) = best_face {
                    let face = &mut self.faces[nb];
                    face.outside.push(pt);
                    if face.furthest.is_none_or(|(_, current)| best_dist > current) {
                        face.furthest = Some((pt, best_dist));
                        self.heap.push(QueueEntry {
                            dist: best_dist,
                            face: nb,
                            generation: face.generation,
                        });
                    }
                    continue;
                }
            }
            if let Some(face_id) = best_face {
                let face = &mut self.faces[face_id];
                face.outside.push(pt);
                if face.furthest.is_none_or(|(_, current)| best_dist > current) {
                    face.furthest = Some((pt, best_dist));
                }
            }
        }
        Some(())
    }

    fn into_mesh(self, name: &str, raw_verts: &[[f32; 3]], max_triangles: usize) -> Option<Mesh> {
        if self.alive_count < 4 || self.alive_count > max_triangles {
            return None;
        }
        // Verify closed 2-manifold orientation invariant across all live faces.
        let mut live_faces = 0_usize;
        for (face_id, face) in self.faces.iter().enumerate() {
            if !face.alive {
                continue;
            }
            live_faces = live_faces.checked_add(1)?;
            if array::dot(face.normal, self.center) >= face.offset {
                return None;
            }
            for edge in 0..3 {
                let nb_id = face.neighbors[edge];
                let nb = self.faces.get(nb_id)?;
                if !nb.alive {
                    return None;
                }
                let u = face.verts[edge];
                let v = face.verts[(edge + 1) % 3];
                let rev = nb.edge_of(v, u)?;
                if nb.neighbors[rev] != face_id {
                    return None;
                }
            }
        }
        if live_faces != self.alive_count {
            return None;
        }

        let mut remap: HashMap<usize, u32> = HashMap::new();
        let mut vertices: Vec<[f32; 3]> = Vec::new();
        let mut triangles: Vec<[u32; 3]> = Vec::with_capacity(self.alive_count);

        for face in &self.faces {
            if !face.alive {
                continue;
            }
            let mut tri = [0_u32; 3];
            for (slot, &orig_idx) in tri.iter_mut().zip(&face.verts) {
                if let Some(&mapped) = remap.get(&orig_idx) {
                    *slot = mapped;
                } else {
                    let next = u32::try_from(vertices.len()).ok()?;
                    vertices.push(raw_verts[orig_idx]);
                    remap.insert(orig_idx, next);
                    *slot = next;
                }
            }
            triangles.push(tri);
        }

        Some(Mesh {
            name: name.to_owned(),
            vertices,
            triangles,
        })
    }
}

/// Orders `raw_edges` into one single simple closed directed cycle, returning
/// `None` if any vertex has out-degree != 1 or multiple cycles exist.
fn order_single_horizon_cycle(raw_edges: &[HorizonEdge]) -> Option<Vec<HorizonEdge>> {
    if raw_edges.len() < 3 {
        return None;
    }
    let mut outgoing: HashMap<usize, usize> = HashMap::with_capacity(raw_edges.len());
    for (idx, edge) in raw_edges.iter().enumerate() {
        if outgoing.insert(edge.u, idx).is_some() {
            return None;
        }
    }
    let mut ordered = Vec::with_capacity(raw_edges.len());
    let start_u = raw_edges[0].u;
    let mut current_u = start_u;
    for _ in 0..raw_edges.len() {
        let &edge_idx = outgoing.get(&current_u)?;
        let edge = raw_edges[edge_idx];
        ordered.push(edge);
        current_u = edge.v;
    }
    if current_u != start_u || ordered.len() != raw_edges.len() {
        return None;
    }
    Some(ordered)
}
