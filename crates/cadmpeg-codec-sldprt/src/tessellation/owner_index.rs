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
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::transform::Transform;

use super::{charge_product, identity_point, SurfaceCandidate};

/// Minimum cylinders sharing an axis to build a dedicated 2D cluster BVH.
const MIN_CLUSTER_SIZE: usize = 16;
/// Maximum leaf size for flat BVHs.
const BVH_LEAF_SIZE: usize = 8;
/// Cosine tolerance for clustering nearly parallel cylinder axes (`1 - |dot|`).
const CLUSTER_AXIS_ONE_MINUS_DOT: f64 = 1.0e-12;
/// Maximum unit-norm drift allowed for an indexed cylinder axis (in `f64::EPSILON`).
/// `UnitVector3` admits `EPS_UNIT_FRAME = 1e-9`, which `nearest.rs` does not
/// renormalize; non-unit axes route to `fallback` so tight cylinder bounds hold.
const CYLINDER_AXIS_NORM_ULPS: f64 = 8.0;
/// Relative rounding allowance matching `cadmpeg_ir::eval::pole_box`.
const EPS_HULL_ROUNDING: f64 = 1.0e-9;
/// Maximum rigid deviation admitted by `Transform::is_proper_rigid`
/// (`cadmpeg_ir::transform::similarity::EPS_RIGID`).
const EPS_RIGID_STRETCH: f64 = 1.0e-9;
/// Conservative tolerance stretch factor per proper-rigid transform layer.
const RIGID_TOL_STRETCH: f64 = 1.0 + 2.0 * EPS_RIGID_STRETCH;
/// Conservative rounding multiplier for proper-rigid transforms and projections.
const ROUNDING_ULPS: f64 = 64.0;
/// Above this coordinate scale, disable spatial pruning completely.
const INDEXED_SCALE_LIMIT: f64 = 1.0e150;
/// Upper bound on `|dot(cylinder_axis, mesh_normal)|` whenever
/// `|dot(surface_normal, mesh_normal)| >= MIN_TESSELLATION_NORMAL_ALIGNMENT`.
/// `sqrt(1 - (1 - 1e-4)^2) ≈ 0.0141418`, rounded up conservatively.
const CYLINDER_NORMAL_AXIS_DOT_LIMIT: f64 = 0.014_2;

/// Reusable traversal scratch buffer shared across `OwnerIndex` queries for a mesh.
#[derive(Default)]
pub(super) struct QueryScratch {
    stack: Vec<usize>,
}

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
    max_origin_norm: f64,
    min_r: f64,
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
    origin_norm: f64,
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
    max_origin_norm: f64,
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
    tol_scale: f64,
}

#[derive(Clone, Copy)]
struct Box3dNode {
    min: [f64; 3],
    max: [f64; 3],
    max_tol: f64,
    max_tol_scale: f64,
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
                if let Some((axis, o_i, o_norm, origin_norm, radius)) = cylinder_fields(cylinder) {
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
                            origin_norm,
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
                                origin_norm,
                                eps: 0.0,
                                tolerance: candidate.tolerance,
                            }],
                        ));
                        continue;
                    }
                }
            }
            if let Some((min, max, tol_scale)) = world_bounds_3d(solved, body_transform) {
                if candidate.tolerance.is_finite() && tol_scale.is_finite() {
                    bounded_items.push(Box3dItem {
                        candidate_index,
                        min,
                        max,
                        tolerance: candidate.tolerance,
                        tol_scale,
                    });
                } else {
                    fallback.push(candidate_index);
                }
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
            let max_origin_norm = items
                .iter()
                .map(|item| item.origin_norm)
                .fold(0.0_f64, f64::max);
            let min_r = items
                .iter()
                .map(|item| item.radius)
                .fold(f64::INFINITY, f64::min);
            let mut nodes = Vec::new();
            if build_cyl_node(&mut items, 0, &mut nodes).is_some() {
                cylinder_clusters.push(CylinderCluster {
                    inverse,
                    identity_inverse,
                    axis,
                    u,
                    v,
                    max_eps,
                    max_origin_norm,
                    min_r,
                    items,
                    nodes,
                });
            } else {
                for item in items {
                    fallback.push(item.candidate_index);
                }
            }
        }

        let bounded_3d = Box3dBvh::build(bounded_items, &mut fallback);
        fallback.sort_unstable();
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
        scratch: &mut QueryScratch,
        out: &mut Vec<usize>,
    ) -> bool {
        out.clear();
        let p0_world = identity_point(p0);
        let mut pruned = 0_usize;
        let stack = &mut scratch.stack;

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
                        for item in cluster.items[start..].iter().take(len) {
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
            if finite_p0 {
                stack.clear();
                stack.push(0_usize);
                while let Some(node_idx) = stack.pop() {
                    let node = self.bounded_3d.nodes[node_idx];
                    if !box3d_may_contain(
                        node.min,
                        node.max,
                        node.max_tol,
                        node.max_tol_scale,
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
                            for item in self.bounded_3d.items[start..].iter().take(len) {
                                if box3d_may_contain(
                                    item.min,
                                    item.max,
                                    item.tolerance,
                                    item.tol_scale,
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
            } else {
                out.extend(
                    self.bounded_3d
                        .items
                        .iter()
                        .map(|item| item.candidate_index),
                );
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
        scratch: &mut QueryScratch,
        out: &mut Vec<usize>,
    ) -> Option<usize> {
        out.clear();
        let p0_world = identity_point(p0);
        let mut pruned = 0_usize;
        let stack = &mut scratch.stack;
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
                && bound.is_finite()
                && quantization_tolerance.is_finite();
            if !finite_query {
                out.extend(cluster.items.iter().map(|item| item.candidate_index));
                continue;
            }
            let limit = bound + quantization_tolerance;
            if !limit.is_finite() {
                out.extend(cluster.items.iter().map(|item| item.candidate_index));
                continue;
            }
            // Only apply axis-normal filtering when `upper_bound` keeps `across`
            // strictly positive, so `normal_perturb / across_lb` covers axis drift.
            let root = cluster.nodes[0];
            let rounding_margin = cyl_margin(
                cluster.max_eps,
                p_norm,
                root.max_o_norm,
                cluster.max_origin_norm,
                root.max_r,
            );
            let across_lb = cluster.min_r - (limit + rounding_margin);
            if across_lb.is_finite() && across_lb > 0.0 {
                let normal_perturb =
                    ROUNDING_ULPS * f64::EPSILON * (p_norm + cluster.max_origin_norm) / across_lb;
                let dot_limit = CYLINDER_NORMAL_AXIS_DOT_LIMIT
                    + cluster.max_eps
                    + ROUNDING_ULPS * f64::EPSILON
                    + normal_perturb;
                if dot_limit.is_finite()
                    && dot_limit < 1.0
                    && local_n0.dot(cluster.axis).abs() > dot_limit
                {
                    pruned = pruned.checked_add(cluster.items.len())?;
                    continue;
                }
            }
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
                        for item in cluster.items[start..].iter().take(len) {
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

    /// Return the single normal-aligned cylinder candidate with the smallest
    /// 2D distance lower bound to `p0` to seed branch-and-bound in
    /// `approximate_surface_owner`.
    pub(super) fn nearest_cylinder_seed(
        &self,
        p0: FinitePoint3,
        n0: Vector3,
        scratch: &mut QueryScratch,
    ) -> Option<usize> {
        let p0_world = identity_point(p0);
        let unit_n0 = n0.unit();
        let mut best: Option<(f64, usize)> = None;
        let stack = &mut scratch.stack;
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
            if cluster.min_r > 0.0 {
                let normal_perturb =
                    ROUNDING_ULPS * f64::EPSILON * (p_norm + cluster.max_origin_norm)
                        / cluster.min_r;
                let dot_limit = CYLINDER_NORMAL_AXIS_DOT_LIMIT
                    + cluster.max_eps
                    + ROUNDING_ULPS * f64::EPSILON
                    + normal_perturb;
                if dot_limit.is_finite()
                    && dot_limit < 1.0
                    && local_n0.dot(cluster.axis).abs() > dot_limit
                {
                    continue;
                }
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
                        for item in cluster.items[start..].iter().take(len) {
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
    let unit = cadmpeg_ir::scalar::UnitVector3::normalized(axis)?;
    let u = *cadmpeg_ir::scalar::reference::ReferenceRule::SLDPRT_OWNER_INDEX
        .direction(unit)
        .as_raw();
    let v = axis.cross(u).unit()?;
    (u.is_finite() && v.is_finite()).then_some((u, v))
}

fn cylinder_fields(
    cylinder: &cadmpeg_ir::geometry::analytic::CylinderSurface,
) -> Option<(Vector3, Vector3, f64, f64, f64)> {
    let raw_axis = *cylinder.frame().axis().as_raw();
    let raw_axis_norm = raw_axis.norm();
    if !raw_axis_norm.is_finite()
        || (raw_axis_norm - 1.0).abs() > CYLINDER_AXIS_NORM_ULPS * f64::EPSILON
    {
        return None;
    }
    let axis = canonical_axis(raw_axis)?;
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
    let origin_norm = origin_vec.norm();
    let scale = o_norm.max(origin_norm).max(radius);
    if !o_i.is_finite()
        || !o_norm.is_finite()
        || !origin_norm.is_finite()
        || scale >= INDEXED_SCALE_LIMIT
    {
        return None;
    }
    Some((axis, o_i, o_norm, origin_norm, radius))
}

fn cyl_margin(eps: f64, p_norm: f64, o_norm: f64, origin_norm: f64, radius: f64) -> f64 {
    // Keep `o_norm` separate from `origin_norm` so axial offsets only widen the
    // rounding term (covering cancellation in `origin_vec - proj * axis`), not
    // the `2 * eps` axis-tilt term.
    let scale = p_norm + origin_norm + o_norm + radius + 1.0;
    2.0 * eps * (p_norm + o_norm) + ROUNDING_ULPS * f64::EPSILON * scale
}

impl CylinderItem {
    fn may_contain(self, p_u: f64, p_v: f64, p_norm: f64, q_tol: f64) -> bool {
        let dist = (p_u - self.o_u).hypot(p_v - self.o_v);
        let margin = cyl_margin(self.eps, p_norm, self.o_norm, self.origin_norm, self.radius);
        let eff = self.tolerance.max(q_tol) + margin;
        !dist.is_finite() || !eff.is_finite() || (dist - self.radius).abs() <= eff
    }

    fn distance_lb(self, p_u: f64, p_v: f64, p_norm: f64) -> f64 {
        let dist = (p_u - self.o_u).hypot(p_v - self.o_v);
        let margin = cyl_margin(self.eps, p_norm, self.o_norm, self.origin_norm, self.radius);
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
        let margin = cyl_margin(
            self.max_eps,
            p_norm,
            self.max_o_norm,
            self.max_origin_norm,
            self.max_r,
        );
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
        let margin = cyl_margin(
            self.max_eps,
            p_norm,
            self.max_o_norm,
            self.max_origin_norm,
            self.max_r,
        );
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
    nodes: &mut Vec<CylNode>,
) -> Option<usize> {
    let len = items.len();
    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut max_tol = 0.0_f64;
    let mut max_eps = 0.0_f64;
    let mut max_o_norm = 0.0_f64;
    let mut max_origin_norm = 0.0_f64;
    let mut max_r = 0.0_f64;
    for item in items.iter() {
        min_u = min_u.min(item.o_u - item.radius);
        max_u = max_u.max(item.o_u + item.radius);
        min_v = min_v.min(item.o_v - item.radius);
        max_v = max_v.max(item.o_v + item.radius);
        max_tol = max_tol.max(item.tolerance);
        max_eps = max_eps.max(item.eps);
        max_o_norm = max_o_norm.max(item.o_norm);
        max_origin_norm = max_origin_norm.max(item.origin_norm);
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
        max_origin_norm,
        max_r,
        subtree_count: len,
        kind: NodeKind::Leaf { start, len },
    });
    if len <= BVH_LEAF_SIZE {
        return Some(idx);
    }
    let split_u = (max_u - min_u) >= (max_v - min_v);
    let mid = len / 2;
    items.select_nth_unstable_by(mid, |a, b| {
        let key_a = if split_u { a.o_u } else { a.o_v };
        let key_b = if split_u { b.o_u } else { b.o_v };
        key_a
            .total_cmp(&key_b)
            .then_with(|| a.candidate_index.cmp(&b.candidate_index))
    });
    let right_start = start.checked_add(mid)?;
    let (left_items, right_items) = items.split_at_mut(mid);
    let left = build_cyl_node(left_items, start, nodes)?;
    let right = build_cyl_node(right_items, right_start, nodes)?;
    nodes[idx].kind = NodeKind::Internal { left, right };
    Some(idx)
}

impl Box3dBvh {
    fn build(mut items: Vec<Box3dItem>, fallback: &mut Vec<usize>) -> Self {
        let mut nodes = Vec::new();
        if !items.is_empty() && build_box3d_node(&mut items, 0, &mut nodes).is_none() {
            for item in items {
                fallback.push(item.candidate_index);
            }
            return Self {
                items: Vec::new(),
                nodes: Vec::new(),
            };
        }
        Self { items, nodes }
    }
}

fn build_box3d_node(
    items: &mut [Box3dItem],
    start: usize,
    nodes: &mut Vec<Box3dNode>,
) -> Option<usize> {
    let len = items.len();
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    let mut max_tol = 0.0_f64;
    let mut max_tol_scale = 1.0_f64;
    for item in items.iter() {
        for axis in 0..3 {
            min[axis] = min[axis].min(item.min[axis]);
            max[axis] = max[axis].max(item.max[axis]);
        }
        max_tol = max_tol.max(item.tolerance);
        max_tol_scale = max_tol_scale.max(item.tol_scale);
    }
    let idx = nodes.len();
    nodes.push(Box3dNode {
        min,
        max,
        max_tol,
        max_tol_scale,
        subtree_count: len,
        kind: NodeKind::Leaf { start, len },
    });
    if len <= BVH_LEAF_SIZE {
        return Some(idx);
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
    items.select_nth_unstable_by(mid, |a, b| {
        let ca = a.min[split_axis] + a.max[split_axis];
        let cb = b.min[split_axis] + b.max[split_axis];
        ca.total_cmp(&cb)
            .then_with(|| a.candidate_index.cmp(&b.candidate_index))
    });
    let right_start = start.checked_add(mid)?;
    let (left_items, right_items) = items.split_at_mut(mid);
    let left = build_box3d_node(left_items, start, nodes)?;
    let right = build_box3d_node(right_items, right_start, nodes)?;
    nodes[idx].kind = NodeKind::Internal { left, right };
    Some(idx)
}

fn box3d_may_contain(
    min: [f64; 3],
    max: [f64; 3],
    tol: f64,
    tol_scale: f64,
    point: Point3,
    q_tol: f64,
) -> bool {
    if !tol.is_finite() || !q_tol.is_finite() || !tol_scale.is_finite() {
        return true;
    }
    let eff = tol.max(q_tol) * tol_scale;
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

fn box_scale(min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    let mut scale = 1.0_f64;
    for axis in 0..3 {
        if !min[axis].is_finite() || !max[axis].is_finite() || min[axis] > max[axis] {
            return None;
        }
        scale = scale.max(min[axis].abs()).max(max[axis].abs());
    }
    (scale.is_finite() && scale < INDEXED_SCALE_LIMIT).then_some(scale)
}

fn inflate_bounds(
    mut min: [f64; 3],
    mut max: [f64; 3],
    relative_margin: f64,
    max_scale: f64,
) -> Option<([f64; 3], [f64; 3])> {
    let scale = max_scale.max(box_scale(min, max)?);
    if !scale.is_finite() || scale >= INDEXED_SCALE_LIMIT {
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
) -> Option<([f64; 3], [f64; 3], f64)> {
    let pre_scale = box_scale(min, max)?;
    let origin = transform.apply_point(Point3::new(0.0, 0.0, 0.0))?.get();
    let t_scale = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
    if !t_scale.is_finite() || t_scale >= INDEXED_SCALE_LIMIT {
        return None;
    }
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
    let post_scale = box_scale(out_min, out_max)?;
    Some((out_min, out_max, pre_scale.max(t_scale).max(post_scale)))
}

/// A box around a surface, and what the rounding of its construction asks of a
/// query against it.
struct LocalBounds {
    min: [f64; 3],
    max: [f64; 3],
    /// Relative widening of the box.
    margin: f64,
    /// The largest scale that the box had on its way.
    max_scale: f64,
    /// Factor on the tolerance of a query.
    tol_scale: f64,
}

impl LocalBounds {
    /// The bounds after `transform`, which moves the surface rigidly.
    fn moved(self, transform: Transform) -> Option<Self> {
        let (min, max, step_scale) = transform_box(self.min, self.max, transform)?;
        let tol_scale = self.tol_scale * RIGID_TOL_STRETCH;
        tol_scale.is_finite().then_some(Self {
            min,
            max,
            margin: self.margin + ROUNDING_ULPS * f64::EPSILON,
            max_scale: self.max_scale.max(step_scale),
            tol_scale,
        })
    }
}

fn local_bounds_3d(surface: &SolvedSurfaceGeometry) -> Option<LocalBounds> {
    let stated = |min, max, margin| {
        Some(LocalBounds {
            min,
            max,
            margin,
            max_scale: box_scale(min, max)?,
            tol_scale: 1.0,
        })
    };
    match surface {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let b = PoleBox::of_surface(nurbs)?.bounds();
            let min = [b[0][0], b[1][0], b[2][0]];
            let max = [b[0][1], b[1][1], b[2][1]];
            stated(min, max, EPS_HULL_ROUNDING)
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let c = sphere.center().get();
            let r = sphere.radius().get().abs();
            let min = [c.x - r, c.y - r, c.z - r];
            let max = [c.x + r, c.y + r, c.z + r];
            stated(min, max, ROUNDING_ULPS * f64::EPSILON)
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let c = torus.center().get();
            let r = torus.major_radius().get().abs() + torus.minor_radius().get().abs();
            let min = [c.x - r, c.y - r, c.z - r];
            let max = [c.x + r, c.y + r, c.z + r];
            stated(min, max, ROUNDING_ULPS * f64::EPSILON)
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            if !placed.transform().is_proper_rigid() {
                return None;
            }
            local_bounds_3d(placed.basis())?.moved(*placed.transform())
        }
        _ => None,
    }
}

fn world_bounds_3d(
    surface: &SolvedSurfaceGeometry,
    body_transform: Option<Transform>,
) -> Option<([f64; 3], [f64; 3], f64)> {
    let mut bounds = local_bounds_3d(surface)?;
    if let Some(transform) = body_transform {
        bounds = bounds.moved(transform)?;
    }
    let (min, max) = inflate_bounds(bounds.min, bounds.max, bounds.margin, bounds.max_scale)?;
    Some((min, max, bounds.tol_scale))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, SphereSurface, TorusSurface};
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::ids::{BodyId, FaceId, Identity};
    use cadmpeg_ir::scalar::FinitePoint3;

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
        let Some(SolvedSurfaceGeometry::Cylinder(base_cyl)) = geometries[17].solved() else {
            panic!("the row holds cylinders");
        };
        let radial = *base_cyl.frame().reference().as_raw();
        let on_17 = FinitePoint3::new(Point3::new(170.0 + radial.x, radial.y, radial.z))
            .expect("finite point");
        let work = WorkBudget::new(1000);
        let mut scratch = QueryScratch::default();
        let mut hits = Vec::new();
        assert!(index.query_exact(on_17, 1.0e-5, &work, &mut scratch, &mut hits));
        assert!(
            hits.contains(&17),
            "target cylinder 17 must survive pruning"
        );
        assert!(
            hits.len() <= 4,
            "expected strong pruning on 32 parallel cylinders, got {hits:?}"
        );
        assert!(hits.windows(2).all(|pair| pair[0] < pair[1]));
        // Verify approximate normal filter rejects an axis-aligned normal when `across_lb > 0`,
        // but skips filtering when `upper_bound` is `None`, allows `across <= 0`, or `q_tol` is NaN.
        let axis_vec = *base_cyl.frame().axis().as_raw();
        let mut approx_hits = Vec::new();
        let pruned_aligned = index
            .query_approx_candidates(
                on_17,
                axis_vec,
                Some(0.01),
                1.0e-5,
                &mut scratch,
                &mut approx_hits,
            )
            .expect("pruned count");
        assert_eq!(pruned_aligned, 32);
        assert!(approx_hits.is_empty());
        let pruned_unbounded = index
            .query_approx_candidates(
                on_17,
                axis_vec,
                None,
                1.0e-5,
                &mut scratch,
                &mut approx_hits,
            )
            .expect("unbounded pruned count");
        assert_eq!(pruned_unbounded, 0);
        assert_eq!(approx_hits.len(), 32);
        index
            .query_approx_candidates(
                on_17,
                axis_vec,
                Some(1.0),
                1.0e-5,
                &mut scratch,
                &mut approx_hits,
            )
            .expect("wide-bound pruned count");
        assert!(approx_hits.contains(&17));
        index
            .query_approx_candidates(
                on_17,
                axis_vec,
                Some(0.01),
                f64::NAN,
                &mut scratch,
                &mut approx_hits,
            )
            .expect("nan-qtol pruned count");
        assert_eq!(approx_hits.len(), 32);
        // Verify approximate query accepts a perpendicular normal and seeds cylinder #17.
        let seed = index.nearest_cylinder_seed(on_17, radial, &mut scratch);
        assert_eq!(seed, Some(17));
        let pruned_perp = index
            .query_approx_candidates(
                on_17,
                radial,
                Some(0.01),
                1.0e-5,
                &mut scratch,
                &mut approx_hits,
            )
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
            cadmpeg_ir::scalar::FiniteVector3::new(Vector3::new(20.0, -30.0, 40.0))
                .expect("finite translation"),
        );
        let (s_min, s_max, _) = world_bounds_3d(&sphere, Some(shift)).expect("sphere bounds");
        assert!(s_min[0] <= 18.5 && s_max[0] >= 23.5);
        assert!(s_min[1] <= -30.5 && s_max[1] >= -25.5);
        assert!(s_min[2] <= 40.5 && s_max[2] >= 45.5);

        let (t_min, t_max, _) = world_bounds_3d(&torus, Some(shift)).expect("torus bounds");
        assert!(t_min[0] <= 4.5 && t_max[0] >= 27.5);
        assert!(t_min[1] <= -41.5 && t_max[1] >= -18.5);
        assert!(t_min[2] <= 33.5 && t_max[2] >= 56.5);
    }

    #[test]
    fn mixed_surfaces_preserve_linear_scan_hits_including_large_axial_offsets() {
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::PlacedSurface;
        use cadmpeg_ir::scalar::FiniteVector3;

        let face_id: FaceId = Identity::new("test:bvh:mix#0").expect("face id").into();
        let body_id: BodyId = Identity::new("test:bvh:body#0").expect("body id").into();
        let ref_dir = Vector3::new(0.0, 1.0, 0.0);
        let radius = 1.25_f64;

        let mut geometries = Vec::new();
        let mut transforms = Vec::new();
        let shift = Transform::identity()
            .with_translation(FiniteVector3::new(Vector3::new(15.0, -4.0, 2.0)).expect("shift"));

        // 20 cylinders sharing `diag` axis, including huge axial offsets that cancel in `o_i`.
        for i in 0..20_u32 {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            let jitter = 1.0e-13 * f64::from(i);
            let axis = Vector3::new(sign * (1.0 + jitter), 0.0, sign * (1.0 - jitter))
                .unit()
                .expect("axis");
            let origin = if i == 3 {
                // Huge axial offset along `diag`: perpendicular offset cancels down near zero.
                Point3::new(1.0e10, 0.0, 1.0e10)
            } else if i == 7 {
                Point3::new(-1.0e9, 0.0, -1.0e9)
            } else {
                Point3::new(0.0, f64::from(i) * 8.0, 0.0)
            };
            let cyl = CylinderSurface::try_new(origin, axis, ref_dir, radius).expect("cyl");
            geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cyl,
            )));
            transforms.push(None);
        }
        // Sphere, torus, proper-rigid transformed sphere, and fallback plane.
        let sphere = SphereSurface::try_new(
            Point3::new(0.0, 5.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("sphere");
        geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            sphere,
        )));
        transforms.push(None);

        let torus = TorusSurface::try_new(
            Point3::new(-10.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
            0.5,
        )
        .expect("torus");
        geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)));
        transforms.push(None);

        let placed = PlacedSurface::try_new(Box::new(SolvedSurfaceGeometry::Sphere(sphere)), shift)
            .expect("transformed sphere");
        geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            placed,
        )));
        transforms.push(None);

        let plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("plane");
        geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)));
        transforms.push(None);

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
        let index = OwnerIndex::build(&candidates, &transforms);
        assert_eq!(index.cylinder_clusters.len(), 1);
        assert_eq!(index.fallback.len(), 1);

        let q_tol = 1.0e-5;
        let queries = [
            // On cylinder #3 (cancelled 1e10 axial offset) with normal = ref_dir.
            (Point3::new(0.0, radius, 0.0), ref_dir, 3_usize),
            // On cylinder #7 (cancelled -1e9 axial offset) with normal = ref_dir.
            (Point3::new(5.0, radius, 5.0), ref_dir, 7_usize),
            // On cylinder #15 (y = 120) with normal = ref_dir.
            (Point3::new(0.0, 120.0 + radius, 0.0), ref_dir, 15_usize),
            // On sphere (idx 20).
            (Point3::new(2.0, 5.0, 0.0), Vector3::new(1.0, 0.0, 0.0), 20),
            // On torus (idx 21).
            (Point3::new(-5.5, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0), 21),
            // On transformed sphere (idx 22): center (15, 1, 2), radius 2.
            (Point3::new(17.0, 1.0, 2.0), Vector3::new(1.0, 0.0, 0.0), 22),
            // On fallback plane (idx 23).
            (
                Point3::new(50.0, 50.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                23,
            ),
        ];

        let mut scratch = QueryScratch::default();
        for (pt, nrm, must_hit) in queries {
            let p0 = FinitePoint3::new(pt).expect("finite point");
            let work = WorkBudget::new(1000);
            let mut exact_hits = Vec::new();
            assert!(index.query_exact(p0, q_tol, &work, &mut scratch, &mut exact_hits));
            assert!(exact_hits.windows(2).all(|w| w[0] < w[1]));
            assert!(
                exact_hits.contains(&must_hit),
                "query {pt:?} missed target {must_hit}: {exact_hits:?}"
            );
            // Verify brute-force linear-scan exact hits are a subset of indexed hits.
            let p_vec = Vector3::new(pt.x, pt.y, pt.z);
            for (idx, geom) in geometries.iter().enumerate() {
                let on_surface = match geom.solved().expect("solved") {
                    SolvedSurfaceGeometry::Cylinder(c) => {
                        let o = c.origin().get();
                        let ax = *c.frame().axis().as_raw();
                        let d = Vector3::new(pt.x - o.x, pt.y - o.y, pt.z - o.z);
                        let proj = d.dot(ax);
                        let perp =
                            Vector3::new(d.x - proj * ax.x, d.y - proj * ax.y, d.z - proj * ax.z)
                                .norm();
                        (perp - c.radius().get()).abs() <= q_tol
                    }
                    SolvedSurfaceGeometry::Sphere(s) => {
                        let c = s.center().get();
                        (Vector3::new(pt.x - c.x, pt.y - c.y, pt.z - c.z).norm() - s.radius().get())
                            .abs()
                            <= q_tol
                    }
                    SolvedSurfaceGeometry::Torus(t) => {
                        let c = t.center().get();
                        let d = Vector3::new(pt.x - c.x, pt.y - c.y, pt.z - c.z);
                        let r_xy = d.x.hypot(d.z);
                        ((r_xy - t.major_radius().get()).hypot(d.y) - t.minor_radius().get()).abs()
                            <= q_tol
                    }
                    SolvedSurfaceGeometry::Transformed(tr) => {
                        let inv = tr.transform().try_inverse_affine().expect("inv");
                        let lp = inv.apply_point(pt).expect("lp").get();
                        let SolvedSurfaceGeometry::Sphere(s) = tr.basis() else {
                            continue;
                        };
                        let c = s.center().get();
                        (Vector3::new(lp.x - c.x, lp.y - c.y, lp.z - c.z).norm() - s.radius().get())
                            .abs()
                            <= q_tol
                    }
                    SolvedSurfaceGeometry::Plane(pl) => {
                        let o = pl.origin().get();
                        let n = *pl.frame().axis().as_raw();
                        (p_vec.dot(n) - Vector3::new(o.x, o.y, o.z).dot(n)).abs() <= q_tol
                    }
                    _ => continue,
                };
                if on_surface {
                    assert!(
                        exact_hits.contains(&idx),
                        "query {pt:?} dropped brute-force hit {idx}: {exact_hits:?}"
                    );
                }
            }

            let mut approx_hits = Vec::new();
            let pruned = index
                .query_approx_candidates(p0, nrm, Some(0.05), q_tol, &mut scratch, &mut approx_hits)
                .expect("approx pruned");
            assert!(approx_hits.windows(2).all(|w| w[0] < w[1]));
            assert!(
                approx_hits.contains(&must_hit),
                "approx query {pt:?} missed target {must_hit}: {approx_hits:?} (pruned={pruned})"
            );
        }

        // Tiny work budget must exhaust rather than bypass `work_limit`.
        let tiny_work = WorkBudget::new(1);
        let far_point = FinitePoint3::new(Point3::new(0.0, 120.0 + radius, 0.0)).expect("far");
        let mut out = Vec::new();
        assert!(!index.query_exact(far_point, q_tol, &tiny_work, &mut scratch, &mut out));
        assert!(tiny_work.exhausted());
    }

    #[test]
    fn eps_unit_frame_cylinder_routes_to_fallback_and_survives_queries() {
        let face_id: FaceId = Identity::new("test:bvh:unit#0").expect("face id").into();
        let body_id: BodyId = Identity::new("test:bvh:body#0").expect("body id").into();
        let mut geometries = Vec::new();
        for i in 0..16_u32 {
            let cyl = CylinderSurface::try_new(
                Point3::new(0.0, f64::from(i) * 10.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                1.0,
            )
            .expect("unit cylinder");
            geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cyl,
            )));
        }
        // Admitted by `EPS_UNIT_FRAME = 1e-9` but non-unit beyond `8 * EPSILON`.
        let non_unit_cyl = CylinderSurface::try_new(
            Point3::new(1.0e6, 0.0, 0.0),
            Vector3::new(1.0 + 0.5e-9, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            1.0,
        )
        .expect("non-unit cylinder admitted by EPS_UNIT_FRAME");
        geometries.push(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            non_unit_cyl,
        )));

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
        assert_eq!(index.fallback, vec![16]);

        let p0 = FinitePoint3::new(Point3::new(0.0, 1.0 - 2.0e-6, 0.0)).expect("p0");
        let n0 = Vector3::new(0.0, 1.0, 0.0);
        let work = WorkBudget::new(1000);
        let mut scratch = QueryScratch::default();
        let mut hits = Vec::new();
        assert!(index.query_exact(p0, 1.0e-6, &work, &mut scratch, &mut hits));
        assert!(hits.contains(&16));

        let mut approx_hits = Vec::new();
        index
            .query_approx_candidates(p0, n0, Some(1.0e-6), 1.0e-6, &mut scratch, &mut approx_hits)
            .expect("approx pruned");
        assert!(approx_hits.contains(&16));
    }

    #[test]
    fn pre_transform_cancellation_and_extreme_scale_stay_conservative() {
        use cadmpeg_ir::geometry::PlacedSurface;
        use cadmpeg_ir::scalar::FiniteVector3;

        let big_sphere = SphereSurface::try_new(
            Point3::new(1.0e12, 1.0e12, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("big sphere");
        let cancel_shift = Transform::identity().with_translation(
            FiniteVector3::new(Vector3::new(-1.0e12, -1.0e12, 0.0)).expect("cancel shift"),
        );
        let placed_big = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(
                Box::new(SolvedSurfaceGeometry::Sphere(big_sphere)),
                cancel_shift,
            )
            .expect("placed big"),
        );
        let (min, max, _) = world_bounds_3d(&placed_big, None).expect("cancelled bounds");
        assert!(
            min[0] <= -1.0 - 1.0e-4 && max[0] >= 1.0 + 1.0e-4,
            "pre-transform cancellation must widen margin: {min:?}..{max:?}"
        );

        let huge_sphere = SphereSurface::try_new(
            Point3::new(1.0e155, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("huge sphere");
        let huge_cancel = Transform::identity()
            .with_translation(FiniteVector3::new(Vector3::new(-1.0e155, 0.0, 0.0)).expect("shift"));
        let placed_huge = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(
                Box::new(SolvedSurfaceGeometry::Sphere(huge_sphere)),
                huge_cancel,
            )
            .expect("placed huge"),
        );
        assert!(
            world_bounds_3d(&placed_huge, None).is_none(),
            "extreme pre-transform scale must disable pruning even when translated back near origin"
        );
    }

    #[test]
    fn transformed_box_tolerance_covers_eps_rigid_stretch() {
        use cadmpeg_ir::geometry::PlacedSurface;

        let face_id: FaceId = Identity::new("test:bvh:rigid#0").expect("face id").into();
        let body_id: BodyId = Identity::new("test:bvh:body#0").expect("body id").into();
        let sphere = SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("sphere");
        let stretched = Transform::from_columns([
            Vector3::new(1.0 + 0.2e-9, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ])
        .expect("stretched transform");
        assert!(stretched.is_proper_rigid());
        let placed = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(SolvedSurfaceGeometry::Sphere(sphere)), stretched)
                .expect("placed stretched"),
        ));
        let candidates = [SurfaceCandidate {
            face: &face_id,
            body: &body_id,
            surface: &placed,
            tolerance: 1.0,
            inverse: Transform::identity(),
            identity_inverse: true,
            trim: None,
            patch_boxes: None,
        }];
        let index = OwnerIndex::build(&candidates, &[None]);
        assert_eq!(index.bounded_3d.items.len(), 1);
        let item = index.bounded_3d.items[0];
        assert!(
            item.tol_scale >= 1.0 + 1.0e-9,
            "stored tol_scale {} must cover EPS_RIGID stretch",
            item.tol_scale
        );
        // Verify `q_tol > tolerance` is also stretched by `tol_scale`.
        let q_tol = 2.0;
        let stretched_pt = FinitePoint3::new(Point3::new(item.max[0] + q_tol + 1.0e-9, 0.0, 0.0))
            .expect("stretched query");
        let work = WorkBudget::new(100);
        let mut scratch = QueryScratch::default();
        let mut hits = Vec::new();
        assert!(index.query_exact(stretched_pt, q_tol, &work, &mut scratch, &mut hits));
        assert_eq!(hits, vec![0]);
    }
}
