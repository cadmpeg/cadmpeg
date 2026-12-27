// SPDX-License-Identifier: Apache-2.0
//! Conservative spatial index for [`super::assign_unique_surface_owners`].
//!
//! Candidate faces are partitioned into:
//! - axis-aligned cylinder clusters indexed by a 2D BVH perpendicular to the
//!   shared axis (no trim assumption: infinite cylinder distance bounds are
//!   exact up to axis-alignment and rounding margins),
//! - bounded 3D surfaces (`Nurbs`, `Sphere`, `Torus`, and proper-rigid
//!   placements thereof) indexed by a world-space 3D AABB BVH, and
//! - a fallback list for everything else (untrimmed planes, cones, procedural
//!   surfaces, small cylinder clusters, or non-finite/extreme-scale bounds).
//!
//! Queries return candidate indices sorted in ascending original order so
//! exact, narrowed, and approximate owner selection match linear scanning.

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::eval::pole_box::PoleBox;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

use super::{charge_product, identity_point, SurfaceCandidate};

/// Minimum cylinders sharing an axis to build a dedicated 2D cluster BVH.
const MIN_CLUSTER_SIZE: usize = 16;
/// Maximum leaf size for flat BVHs.
const BVH_LEAF_SIZE: usize = 8;
/// Cosine tolerance for clustering nearly parallel cylinder axes (`1 - |dot|`).
const CLUSTER_AXIS_ONE_MINUS_DOT: f64 = 1.0e-12;
/// Relative rounding allowance matching `cadmpeg_ir::eval::pole_box`.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;
/// Conservative rounding multiplier for proper-rigid transforms and projections.
const ROUNDING_ULPS: f64 = 64.0;
/// Above this coordinate scale, disable spatial pruning completely.
const INDEXED_SCALE_LIMIT: f64 = 1.0e150;
/// Upper bound on `|dot(cylinder_axis, mesh_normal)|` whenever
/// `|dot(surface_normal, mesh_normal)| >= MIN_TESSELLATION_NORMAL_ALIGNMENT`.
/// `sqrt(1 - (1 - 1e-4)^2) ≈ 0.0141418`, rounded up conservatively.
const CYLINDER_NORMAL_AXIS_DOT_LIMIT: f64 = 0.014_2;

pub(super) struct OwnerIndex {
    cylinder_clusters: Vec<CylinderCluster>,
    bounded_3d: Box3dBvh,
    fallback: Vec<usize>,
}

struct CylinderCluster {
    inverse: Transform,
    identity_inverse: bool,
    axis: Vector3,
    u: Vector3,
    v: Vector3,
    max_eps: f64,
    items: Vec<CylinderItem>,
    nodes: Vec<CylNode>,
}

#[derive(Clone, Copy)]
struct CylinderItem {
    candidate_index: usize,
    o_u: f64,
    o_v: f64,
    radius: f64,
    o_norm: f64,
    eps: f64,
    tolerance: f64,
}

#[derive(Clone, Copy)]
struct CylNode {
    min_u: f64,
    max_u: f64,
    min_v: f64,
    max_v: f64,
    max_tol: f64,
    max_eps: f64,
    max_o_norm: f64,
    max_r: f64,
    subtree_count: usize,
    kind: NodeKind,
}

struct Box3dBvh {
    items: Vec<Box3dItem>,
    nodes: Vec<Box3dNode>,
}

#[derive(Clone, Copy)]
struct Box3dItem {
    candidate_index: usize,
    min: [f64; 3],
    max: [f64; 3],
    tolerance: f64,
}

#[derive(Clone, Copy)]
struct Box3dNode {
    min: [f64; 3],
    max: [f64; 3],
    max_tol: f64,
    subtree_count: usize,
    kind: NodeKind,
}

#[derive(Clone, Copy)]
enum NodeKind {
    Leaf { start: usize, len: usize },
    Internal { left: usize, right: usize },
}

impl OwnerIndex {
    pub(super) fn build(
        candidates: &[SurfaceCandidate<'_>],
        body_transforms: &[Option<Transform>],
    ) -> Self {
        let mut raw_clusters: Vec<(
            Transform,
            bool,
            Vector3,
            Vector3,
            Vector3,
            Vec<CylinderItem>,
        )> = Vec::new();
        let mut bounded_items = Vec::new();
        let mut fallback = Vec::new();

        for (candidate_index, (candidate, &body_transform)) in
            candidates.iter().zip(body_transforms).enumerate()
        {
            let Some(solved) = candidate.surface.solved() else {
                fallback.push(candidate_index);
                continue;
            };
            if let SolvedSurfaceGeometry::Cylinder(cylinder) = solved {
                if let Some((axis, o_i, o_norm, radius)) = cylinder_fields(cylinder) {
                    if let Some(cluster) = raw_clusters.iter_mut().find(|(inv, id_inv, ax, ..)| {
                        *id_inv == candidate.identity_inverse
                            && (*id_inv || *inv == candidate.inverse)
                            && 1.0 - axis.dot(*ax).abs() <= CLUSTER_AXIS_ONE_MINUS_DOT
                    }) {
                        let canon = if axis.dot(cluster.2) < 0.0 {
                            Vector3::new(-axis.x, -axis.y, -axis.z)
                        } else {
                            axis
                        };
                        let eps = canon.vector_distance(cluster.2);
                        cluster.5.push(CylinderItem {
                            candidate_index,
                            o_u: o_i.dot(cluster.3),
                            o_v: o_i.dot(cluster.4),
                            radius,
                            o_norm,
                            eps,
                            tolerance: candidate.tolerance,
                        });
                        continue;
                    }
                    if let Some((u, v)) = orthonormal_perp(axis) {
                        raw_clusters.push((
                            candidate.inverse,
                            candidate.identity_inverse,
                            axis,
                            u,
                            v,
                            vec![CylinderItem {
                                candidate_index,
                                o_u: o_i.dot(u),
                                o_v: o_i.dot(v),
                                radius,
                                o_norm,
                                eps: 0.0,
                                tolerance: candidate.tolerance,
                            }],
                        ));
                        continue;
                    }
                }
            }
            if let Some((min, max)) = world_bounds_3d(solved, body_transform) {
                bounded_items.push(Box3dItem {
                    candidate_index,
                    min,
                    max,
                    tolerance: candidate.tolerance,
                });
            } else {
                fallback.push(candidate_index);
            }
        }

        let mut cylinder_clusters = Vec::new();
        for (inverse, identity_inverse, axis, u, v, mut items) in raw_clusters {
            if items.len() < MIN_CLUSTER_SIZE {
                for item in items {
                    fallback.push(item.candidate_index);
                }
                continue;
            }
            let max_eps = items.iter().map(|item| item.eps).fold(0.0_f64, f64::max);
            let mut nodes = Vec::new();
            let count = items.len();
            build_cyl_node(&mut items, 0, count, &mut nodes);
            cylinder_clusters.push(CylinderCluster {
                inverse,
                identity_inverse,
                axis,
                u,
                v,
                max_eps,
                items,
                nodes,
            });
        }

        fallback.sort_unstable();
        let bounded_3d = Box3dBvh::build(bounded_items);
        Self {
            cylinder_clusters,
            bounded_3d,
            fallback,
        }
    }

    /// Collect candidate indices that cannot be ruled out by `p0` at
    /// `quantization_tolerance`, sorted in ascending original index order.
    ///
    /// Charges `2` work units per pruned candidate (matching the baseline
    /// loop's candidate charge + vertex-0 charge). Returns `false` if `work`
    /// exhausts while charging pruned candidates.
    pub(super) fn query_exact(
        &self,
        p0: FinitePoint3,
        quantization_tolerance: f64,
        work: &WorkBudget,
        out: &mut Vec<usize>,
    ) -> bool {
        out.clear();
        let p0_world = identity_point(p0);
        let mut pruned = 0_usize;
        let mut stack = Vec::new();

        for cluster in &self.cylinder_clusters {
            let local_p0 = if cluster.identity_inverse {
                p0_world
            } else {
                let Some(local) = cluster.inverse.apply_point(p0.get()) else {
                    let Some(next) = pruned.checked_add(cluster.items.len()) else {
                        work.exhaust();
                        return false;
                    };
                    pruned = next;
                    continue;
                };
                local.get()
            };
            let local_vec = Vector3::new(local_p0.x, local_p0.y, local_p0.z);
            let p_u = local_vec.dot(cluster.u);
            let p_v = local_vec.dot(cluster.v);
            let p_norm = local_vec.norm();
            let finite_query = local_p0.is_finite()
                && p_u.is_finite()
                && p_v.is_finite()
                && p_norm.is_finite()
                && p_norm < INDEXED_SCALE_LIMIT;
            if !finite_query {
                out.extend(cluster.items.iter().map(|item| item.candidate_index));
                continue;
            }
            stack.clear();
            stack.push(0_usize);
            while let Some(node_idx) = stack.pop() {
                let node = cluster.nodes[node_idx];
                if !node.may_contain(p_u, p_v, p_norm, quantization_tolerance) {
                    let Some(next) = pruned.checked_add(node.subtree_count) else {
                        work.exhaust();
                        return false;
                    };
                    pruned = next;
                    continue;
                }
                match node.kind {
                    NodeKind::Leaf { start, len } => {
                        for item in &cluster.items[start..start + len] {
                            if item.may_contain(p_u, p_v, p_norm, quantization_tolerance) {
                                out.push(item.candidate_index);
                            } else {
                                let Some(next) = pruned.checked_add(1) else {
                                    work.exhaust();
                                    return false;
                                };
                                pruned = next;
                            }
                        }
                    }
                    NodeKind::Internal { left, right } => {
                        stack.push(right);
                        stack.push(left);
                    }
                }
            }
        }

        if !self.bounded_3d.nodes.is_empty() {
            let finite_p0 = p0_world.is_finite()
                && p0_world.x.abs().max(p0_world.y.abs()).max(p0_world.z.abs())
                    < INDEXED_SCALE_LIMIT;
            if !finite_p0 {
                out.extend(
                    self.bounded_3d
                        .items
                        .iter()
                        .map(|item| item.candidate_index),
                );
            } else {
                stack.clear();
                stack.push(0_usize);
                while let Some(node_idx) = stack.pop() {
                    let node = self.bounded_3d.nodes[node_idx];
                    if !box3d_may_contain(
                        node.min,
                        node.max,
                        node.max_tol,
                        p0_world,
                        quantization_tolerance,
                    ) {
                        let Some(next) = pruned.checked_add(node.subtree_count) else {
                            work.exhaust();
                            return false;
                        };
                        pruned = next;
                        continue;
                    }
                    match node.kind {
                        NodeKind::Leaf { start, len } => {
                            for item in &self.bounded_3d.items[start..start + len] {
                                if box3d_may_contain(
                                    item.min,
                                    item.max,
                                    item.tolerance,
                                    p0_world,
                                    quantization_tolerance,
                                ) {
                                    out.push(item.candidate_index);
                                } else {
                                    let Some(next) = pruned.checked_add(1) else {
                                        work.exhaust();
                                        return false;
                                    };
                                    pruned = next;
                                }
                            }
                        }
                        NodeKind::Internal { left, right } => {
                            stack.push(right);
                            stack.push(left);
                        }
                    }
                }
            }
        }

        out.extend_from_slice(&self.fallback);
        if pruned > 0 && !charge_product(work, pruned, 2) {
            return false;
        }
        out.sort_unstable();
        true
    }

    /// Filter candidates for `approximate_surface_owner`: rejects cylinder
    /// clusters whose axis cannot be orthogonal to `n0`, and returns the
    /// surviving candidate indices in ascending original order alongside
    /// the count of pruned candidates (charged conservatively by caller).
    ///
    /// When `upper_bound` is `Some(bound)`, also prunes cylinder nodes/items
    /// whose distance lower bound at `p0` strictly exceeds `bound`.
    pub(super) fn query_approx_candidates(
        &self,
        p0: FinitePoint3,
        n0: Vector3,
        upper_bound: Option<f64>,
        quantization_tolerance: f64,
        out: &mut Vec<usize>,
    ) -> Option<usize> {
        out.clear();
        let p0_world = identity_point(p0);
        let mut pruned = 0_usize;
        let mut stack = Vec::new();
        let unit_n0 = n0.unit();

        for cluster in &self.cylinder_clusters {
            let local_n0 = if cluster.identity_inverse {
                unit_n0
            } else {
                cluster
                    .inverse
                    .apply_vector(n0)
                    .and_then(|v| v.get().unit())
            };
            let Some(local_n0) = local_n0 else {
                pruned = pruned.checked_add(cluster.items.len())?;
                continue;
            };
            let dot_limit =
                CYLINDER_NORMAL_AXIS_DOT_LIMIT + cluster.max_eps + ROUNDING_ULPS * f64::EPSILON;
            if local_n0.dot(cluster.axis).abs() > dot_limit {
                pruned = pruned.checked_add(cluster.items.len())?;
                continue;
            }
            let Some(bound) = upper_bound else {
                out.extend(cluster.items.iter().map(|item| item.candidate_index));
                continue;
            };
            let local_p0 = if cluster.identity_inverse {
                p0_world
            } else {
                let Some(local) = cluster.inverse.apply_point(p0.get()) else {
                    pruned = pruned.checked_add(cluster.items.len())?;
                    continue;
                };
                local.get()
            };
            let local_vec = Vector3::new(local_p0.x, local_p0.y, local_p0.z);
            let p_u = local_vec.dot(cluster.u);
            let p_v = local_vec.dot(cluster.v);
            let p_norm = local_vec.norm();
            let finite_query = local_p0.is_finite()
                && p_u.is_finite()
                && p_v.is_finite()
                && p_norm.is_finite()
                && p_norm < INDEXED_SCALE_LIMIT
                && bound.is_finite();
            if !finite_query {
                out.extend(cluster.items.iter().map(|item| item.candidate_index));
                continue;
            }
            let limit = bound + quantization_tolerance;
            stack.clear();
            stack.push(0_usize);
            while let Some(node_idx) = stack.pop() {
                let node = cluster.nodes[node_idx];
                if node.distance_lb(p_u, p_v, p_norm) > limit {
                    pruned = pruned.checked_add(node.subtree_count)?;
                    continue;
                }
                match node.kind {
                    NodeKind::Leaf { start, len } => {
                        for item in &cluster.items[start..start + len] {
                            if item.distance_lb(p_u, p_v, p_norm) <= limit {
                                out.push(item.candidate_index);
                            } else {
                                pruned = pruned.checked_add(1)?;
                            }
                        }
                    }
                    NodeKind::Internal { left, right } => {
                        stack.push(right);
                        stack.push(left);
                    }
                }
            }
        }

        out.extend(
            self.bounded_3d
                .items
                .iter()
                .map(|item| item.candidate_index),
        );
        out.extend_from_slice(&self.fallback);
        out.sort_unstable();
        Some(pruned)
    }

    /// Return candidate indices of normal-aligned cylinders ordered by
    /// increasing 2D distance lower bound to `p0` (capped to `limit` probes)
    /// to seed branch-and-bound in `approximate_surface_owner`.
    pub(super) fn nearest_cylinder_seed(&self, p0: FinitePoint3, n0: Vector3) -> Option<usize> {
        let p0_world = identity_point(p0);
        let unit_n0 = n0.unit();
        let mut best: Option<(f64, usize)> = None;
        let mut stack = Vec::new();
        for cluster in &self.cylinder_clusters {
            let local_n0 = if cluster.identity_inverse {
                unit_n0
            } else {
                cluster
                    .inverse
                    .apply_vector(n0)
                    .and_then(|v| v.get().unit())
            };
            let Some(local_n0) = local_n0 else {
                continue;
            };
            let dot_limit =
                CYLINDER_NORMAL_AXIS_DOT_LIMIT + cluster.max_eps + ROUNDING_ULPS * f64::EPSILON;
            if local_n0.dot(cluster.axis).abs() > dot_limit {
                continue;
            }
            let local_p0 = if cluster.identity_inverse {
                p0_world
            } else {
                let Some(local) = cluster.inverse.apply_point(p0.get()) else {
                    continue;
                };
                local.get()
            };
            let local_vec = Vector3::new(local_p0.x, local_p0.y, local_p0.z);
            let p_u = local_vec.dot(cluster.u);
            let p_v = local_vec.dot(cluster.v);
            let p_norm = local_vec.norm();
            if !(local_p0.is_finite()
                && p_u.is_finite()
                && p_v.is_finite()
                && p_norm.is_finite()
                && p_norm < INDEXED_SCALE_LIMIT)
            {
                continue;
            }
            stack.clear();
            stack.push(0_usize);
            while let Some(node_idx) = stack.pop() {
                let node = cluster.nodes[node_idx];
                let node_lb = node.distance_lb(p_u, p_v, p_norm);
                if best.is_some_and(|(d, _)| node_lb >= d) {
                    continue;
                }
                match node.kind {
                    NodeKind::Leaf { start, len } => {
                        for item in &cluster.items[start..start + len] {
                            let d = item.distance_lb(p_u, p_v, p_norm);
                            if best.is_none_or(|(bd, bi)| (d, item.candidate_index) < (bd, bi)) {
                                best = Some((d, item.candidate_index));
                            }
                        }
                    }
                    NodeKind::Internal { left, right } => {
                        let dl = cluster.nodes[left].distance_lb(p_u, p_v, p_norm);
                        let dr = cluster.nodes[right].distance_lb(p_u, p_v, p_norm);
                        if dl <= dr {
                            stack.push(right);
                            stack.push(left);
                        } else {
                            stack.push(left);
                            stack.push(right);
                        }
                    }
                }
            }
        }
        best.map(|(_, idx)| idx)
    }
}

trait VectorDistanceExt {
    fn vector_distance(self, other: Self) -> f64;
}

impl VectorDistanceExt for Vector3 {
    fn vector_distance(self, other: Self) -> f64 {
        Vector3::new(self.x - other.x, self.y - other.y, self.z - other.z).norm()
    }
}

fn canonical_axis(axis: Vector3) -> Option<Vector3> {
    let unit = axis.unit()?;
    if !unit.is_finite() {
        return None;
    }
    let ax = unit.x.abs();
    let ay = unit.y.abs();
    let az = unit.z.abs();
    let dominant = if ax >= ay && ax >= az {
        unit.x
    } else if ay >= az {
        unit.y
    } else {
        unit.z
    };
    Some(if dominant < 0.0 {
        Vector3::new(-unit.x, -unit.y, -unit.z)
    } else {
        unit
    })
}

fn orthonormal_perp(axis: Vector3) -> Option<(Vector3, Vector3)> {
    let helper = if axis.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let u = axis.cross(helper).unit()?;
    let v = axis.cross(u).unit()?;
    (u.is_finite() && v.is_finite()).then_some((u, v))
}

fn cylinder_fields(
    cylinder: &cadmpeg_ir::geometry::analytic::CylinderSurface,
) -> Option<(Vector3, Vector3, f64, f64)> {
    let axis = canonical_axis(*cylinder.frame().axis().as_raw())?;
    let origin = cylinder.origin().get();
    let radius = cylinder.radius().get();
    if !origin.is_finite() || !radius.is_finite() || radius < 0.0 {
        return None;
    }
    let origin_vec = Vector3::new(origin.x, origin.y, origin.z);
    let proj = origin_vec.dot(axis);
    let o_i = Vector3::new(
        origin_vec.x - proj * axis.x,
        origin_vec.y - proj * axis.y,
        origin_vec.z - proj * axis.z,
    );
    let o_norm = o_i.norm();
    let scale = o_norm.max(radius).max(origin_vec.norm());
    if !o_i.is_finite() || !o_norm.is_finite() || scale >= INDEXED_SCALE_LIMIT {
        return None;
    }
    Some((axis, o_i, o_norm, radius))
}

fn cyl_margin(eps: f64, p_norm: f64, o_norm: f64, radius: f64) -> f64 {
    let scale = p_norm + o_norm + radius + 1.0;
    2.0 * eps * (p_norm + o_norm) + ROUNDING_ULPS * f64::EPSILON * scale
}

impl CylinderItem {
    fn may_contain(self, p_u: f64, p_v: f64, p_norm: f64, q_tol: f64) -> bool {
        let dist = (p_u - self.o_u).hypot(p_v - self.o_v);
        let margin = cyl_margin(self.eps, p_norm, self.o_norm, self.radius);
        let eff = self.tolerance.max(q_tol) + margin;
        !dist.is_finite() || !eff.is_finite() || (dist - self.radius).abs() <= eff
    }

    fn distance_lb(self, p_u: f64, p_v: f64, p_norm: f64) -> f64 {
        let dist = (p_u - self.o_u).hypot(p_v - self.o_v);
        let margin = cyl_margin(self.eps, p_norm, self.o_norm, self.radius);
        let lb = (dist - self.radius).abs() - margin;
        if lb.is_finite() && lb > 0.0 {
            lb
        } else {
            0.0
        }
    }
}

impl CylNode {
    fn may_contain(self, p_u: f64, p_v: f64, p_norm: f64, q_tol: f64) -> bool {
        let margin = cyl_margin(self.max_eps, p_norm, self.max_o_norm, self.max_r);
        let eff = self.max_tol.max(q_tol) + margin;
        if !eff.is_finite() {
            return true;
        }
        p_u >= self.min_u - eff
            && p_u <= self.max_u + eff
            && p_v >= self.min_v - eff
            && p_v <= self.max_v + eff
    }

    fn distance_lb(self, p_u: f64, p_v: f64, p_norm: f64) -> f64 {
        let dx = (self.min_u - p_u).max(p_u - self.max_u).max(0.0);
        let dy = (self.min_v - p_v).max(p_v - self.max_v).max(0.0);
        let margin = cyl_margin(self.max_eps, p_norm, self.max_o_norm, self.max_r);
        let lb = dx.hypot(dy) - margin;
        if lb.is_finite() && lb > 0.0 {
            lb
        } else {
            0.0
        }
    }
}

fn build_cyl_node(
    items: &mut [CylinderItem],
    start: usize,
    len: usize,
    nodes: &mut Vec<CylNode>,
) -> usize {
    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut max_tol = 0.0_f64;
    let mut max_eps = 0.0_f64;
    let mut max_o_norm = 0.0_f64;
    let mut max_r = 0.0_f64;
    for item in &items[start..start + len] {
        min_u = min_u.min(item.o_u - item.radius);
        max_u = max_u.max(item.o_u + item.radius);
        min_v = min_v.min(item.o_v - item.radius);
        max_v = max_v.max(item.o_v + item.radius);
        max_tol = max_tol.max(item.tolerance);
        max_eps = max_eps.max(item.eps);
        max_o_norm = max_o_norm.max(item.o_norm);
        max_r = max_r.max(item.radius);
    }
    let idx = nodes.len();
    nodes.push(CylNode {
        min_u,
        max_u,
        min_v,
        max_v,
        max_tol,
        max_eps,
        max_o_norm,
        max_r,
        subtree_count: len,
        kind: NodeKind::Leaf { start, len },
    });
    if len <= BVH_LEAF_SIZE {
        return idx;
    }
    let split_u = (max_u - min_u) >= (max_v - min_v);
    let mid = len / 2;
    let slice = &mut items[start..start + len];
    slice.select_nth_unstable_by(mid, |a, b| {
        let key_a = if split_u { a.o_u } else { a.o_v };
        let key_b = if split_u { b.o_u } else { b.o_v };
        key_a
            .total_cmp(&key_b)
            .then_with(|| a.candidate_index.cmp(&b.candidate_index))
    });
    let left = build_cyl_node(items, start, mid, nodes);
    let right = build_cyl_node(items, start + mid, len - mid, nodes);
    nodes[idx].kind = NodeKind::Internal { left, right };
    idx
}

impl Box3dBvh {
    fn build(mut items: Vec<Box3dItem>) -> Self {
        let mut nodes = Vec::new();
        if !items.is_empty() {
            let count = items.len();
            build_box3d_node(&mut items, 0, count, &mut nodes);
        }
        Self { items, nodes }
    }
}

fn build_box3d_node(
    items: &mut [Box3dItem],
    start: usize,
    len: usize,
    nodes: &mut Vec<Box3dNode>,
) -> usize {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    let mut max_tol = 0.0_f64;
    for item in &items[start..start + len] {
        for axis in 0..3 {
            min[axis] = min[axis].min(item.min[axis]);
            max[axis] = max[axis].max(item.max[axis]);
        }
        max_tol = max_tol.max(item.tolerance);
    }
    let idx = nodes.len();
    nodes.push(Box3dNode {
        min,
        max,
        max_tol,
        subtree_count: len,
        kind: NodeKind::Leaf { start, len },
    });
    if len <= BVH_LEAF_SIZE {
        return idx;
    }
    let mut split_axis = 0_usize;
    let mut best_extent = max[0] - min[0];
    for axis in 1..3 {
        let extent = max[axis] - min[axis];
        if extent > best_extent {
            best_extent = extent;
            split_axis = axis;
        }
    }
    let mid = len / 2;
    let slice = &mut items[start..start + len];
    slice.select_nth_unstable_by(mid, |a, b| {
        let ca = a.min[split_axis] + a.max[split_axis];
        let cb = b.min[split_axis] + b.max[split_axis];
        ca.total_cmp(&cb)
            .then_with(|| a.candidate_index.cmp(&b.candidate_index))
    });
    let left = build_box3d_node(items, start, mid, nodes);
    let right = build_box3d_node(items, start + mid, len - mid, nodes);
    nodes[idx].kind = NodeKind::Internal { left, right };
    idx
}

fn box3d_may_contain(min: [f64; 3], max: [f64; 3], tol: f64, point: Point3, q_tol: f64) -> bool {
    let eff = tol.max(q_tol);
    if !eff.is_finite() {
        return true;
    }
    point.x >= min[0] - eff
        && point.x <= max[0] + eff
        && point.y >= min[1] - eff
        && point.y <= max[1] + eff
        && point.z >= min[2] - eff
        && point.z <= max[2] + eff
}

fn inflate_bounds(
    mut min: [f64; 3],
    mut max: [f64; 3],
    relative_margin: f64,
) -> Option<([f64; 3], [f64; 3])> {
    let mut scale = 1.0_f64;
    for axis in 0..3 {
        if !min[axis].is_finite() || !max[axis].is_finite() || min[axis] > max[axis] {
            return None;
        }
        scale = scale.max(min[axis].abs()).max(max[axis].abs());
    }
    if scale >= INDEXED_SCALE_LIMIT {
        return None;
    }
    let pad = relative_margin * scale;
    for axis in 0..3 {
        min[axis] -= pad;
        max[axis] += pad;
        if !min[axis].is_finite() || !max[axis].is_finite() {
            return None;
        }
    }
    Some((min, max))
}

fn transform_box(
    min: [f64; 3],
    max: [f64; 3],
    transform: Transform,
) -> Option<([f64; 3], [f64; 3])> {
    let mut out_min = [f64::INFINITY; 3];
    let mut out_max = [f64::NEG_INFINITY; 3];
    for ix in [min[0], max[0]] {
        for iy in [min[1], max[1]] {
            for iz in [min[2], max[2]] {
                let pt = transform.apply_point(Point3::new(ix, iy, iz))?.get();
                for (axis, coord) in [pt.x, pt.y, pt.z].into_iter().enumerate() {
                    if !coord.is_finite() {
                        return None;
                    }
                    out_min[axis] = out_min[axis].min(coord);
                    out_max[axis] = out_max[axis].max(coord);
                }
            }
        }
    }
    Some((out_min, out_max))
}

fn local_bounds_3d(surface: &SolvedSurfaceGeometry) -> Option<([f64; 3], [f64; 3], f64)> {
    match surface {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let b = PoleBox::of_surface(nurbs)?.bounds();
            Some((
                [b[0][0], b[1][0], b[2][0]],
                [b[0][1], b[1][1], b[2][1]],
                EPS_HULL_ROUNDING,
            ))
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let c = sphere.center().get();
            let r = sphere.radius().get().abs();
            Some((
                [c.x - r, c.y - r, c.z - r],
                [c.x + r, c.y + r, c.z + r],
                ROUNDING_ULPS * f64::EPSILON,
            ))
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let c = torus.center().get();
            let r = torus.major_radius().get().abs() + torus.minor_radius().get().abs();
            Some((
                [c.x - r, c.y - r, c.z - r],
                [c.x + r, c.y + r, c.z + r],
                ROUNDING_ULPS * f64::EPSILON,
            ))
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            if !placed.transform().is_proper_rigid() {
                return None;
            }
            let (min, max, margin) = local_bounds_3d(placed.basis())?;
            let (min, max) = transform_box(min, max, *placed.transform())?;
            Some((min, max, margin + ROUNDING_ULPS * f64::EPSILON))
        }
        _ => None,
    }
}

fn world_bounds_3d(
    surface: &SolvedSurfaceGeometry,
    body_transform: Option<Transform>,
) -> Option<([f64; 3], [f64; 3])> {
    let (min, max, margin) = local_bounds_3d(surface)?;
    let (min, max, margin) = match body_transform {
        Some(transform) => {
            let (min, max) = transform_box(min, max, transform)?;
            (min, max, margin + ROUNDING_ULPS * f64::EPSILON)
        }
        None => (min, max, margin),
    };
    inflate_bounds(min, max, margin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, SphereSurface, TorusSurface};
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::ids::{BodyId, FaceId, Identity};
    use cadmpeg_ir::units::FinitePoint3;

    #[test]
    fn cylinder_cluster_prunes_far_struts_and_preserves_signed_jittered_hits() {
        let face_id: FaceId = Identity::new("test:bvh:face#0").expect("face id").into();
        let body_id: BodyId = Identity::new("test:bvh:body#0").expect("body id").into();
        let mut geometries = Vec::new();
        for i in 0..32_u32 {
            let x = f64::from(i) * 10.0;
            // Alternate +axis / -axis and inject 1e-13 direction jitter.
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            let axis = Vector3::new(
                sign * (1.0 + 1.0e-13 * f64::from(i)),
                sign * (1.0 - 1.0e-13 * f64::from(i)),
                sign * 1.0,
            )
            .unit()
            .expect("unit axis");
            let ref_dir = Vector3::new(0.0, -axis.z, axis.y)
                .unit()
                .expect("unit ref_dir");
            let cyl = CylinderSurface::try_new(Point3::new(x, 0.0, 0.0), axis, ref_dir, 1.0)
                .expect("cylinder");
            geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cyl,
            )));
        }
        let candidates: Vec<_> = geometries
            .iter()
            .map(|surface| SurfaceCandidate {
                face: &face_id,
                body: &body_id,
                surface,
                tolerance: 1.0e-6,
                inverse: Transform::identity(),
                identity_inverse: true,
                trim: None,
                patch_boxes: None,
            })
            .collect();
        let transforms = vec![None; candidates.len()];
        let index = OwnerIndex::build(&candidates, &transforms);
        assert_eq!(index.cylinder_clusters.len(), 1);
        assert!(index.fallback.is_empty());

        // Query a point on cylinder #17 (x=170, offset perpendicular by radius=1.0).
        let base_cyl = match geometries[17].solved() {
            Some(SolvedSurfaceGeometry::Cylinder(c)) => c,
            _ => unreachable!(),
        };
        let radial = *base_cyl.frame().reference().as_raw();
        let on_17 = FinitePoint3::new(Point3::new(170.0 + radial.x, radial.y, radial.z))
            .expect("finite point");
        let work = WorkBudget::new(1000);
        let mut hits = Vec::new();
        assert!(index.query_exact(on_17, 1.0e-5, &work, &mut hits));
        assert!(
            hits.contains(&17),
            "target cylinder 17 must survive pruning"
        );
        assert!(
            hits.len() <= 4,
            "expected strong pruning on 32 parallel cylinders, got {hits:?}"
        );
        assert!(hits.windows(2).all(|pair| pair[0] < pair[1]));
        // Verify approximate normal filter rejects a normal aligned with the cylinder axis.
        let axis_vec = *base_cyl.frame().axis().as_raw();
        let mut approx_hits = Vec::new();
        let pruned_aligned = index
            .query_approx_candidates(on_17, axis_vec, None, 1.0e-5, &mut approx_hits)
            .expect("pruned count");
        assert_eq!(pruned_aligned, 32);
        assert!(approx_hits.is_empty());
        // Verify approximate query accepts a perpendicular normal and seeds cylinder #17.
        let seed = index.nearest_cylinder_seed(on_17, radial);
        assert_eq!(seed, Some(17));
        let pruned_perp = index
            .query_approx_candidates(on_17, radial, Some(0.01), 1.0e-5, &mut approx_hits)
            .expect("pruned count");
        assert!(pruned_perp >= 28);
        assert!(approx_hits.contains(&17));
    }

    #[test]
    fn world_bounds_3d_covers_sphere_torus_and_proper_rigid_body_transform() {
        let sphere = SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.5,
            )
            .expect("sphere"),
        );
        let torus = SolvedSurfaceGeometry::Torus(
            TorusSurface::try_new(
                Point3::new(-4.0, 0.0, 5.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                10.0,
                1.5,
            )
            .expect("torus"),
        );
        let shift = Transform::identity().with_translation(
            cadmpeg_ir::units::FiniteVector3::new(Vector3::new(20.0, -30.0, 40.0))
                .expect("finite translation"),
        );
        let (s_min, s_max) = world_bounds_3d(&sphere, Some(shift)).expect("sphere bounds");
        assert!(s_min[0] <= 18.5 && s_max[0] >= 23.5);
        assert!(s_min[1] <= -30.5 && s_max[1] >= -25.5);
        assert!(s_min[2] <= 40.5 && s_max[2] >= 45.5);

        let (t_min, t_max) = world_bounds_3d(&torus, Some(shift)).expect("torus bounds");
        assert!(t_min[0] <= 4.5 && t_max[0] >= 27.5);
        assert!(t_min[1] <= -41.5 && t_max[1] >= -18.5);
        assert!(t_min[2] <= 33.5 && t_max[2] >= 56.5);
    }
}
