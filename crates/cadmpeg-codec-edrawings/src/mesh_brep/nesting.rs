// SPDX-License-Identifier: Apache-2.0
//! Edge-connected components of a mesh, their containment, and orientation.
//!
//! A closed component bounds a solid region when it is not inside another
//! closed component (even depth) and a void when it is inside one (odd
//! depth). Triangles wind counter-clockwise seen from outside the material, so
//! an outer component has a positive signed volume and a void a negative one.

use std::collections::HashMap;

use super::geom::{dot, sub, to_u32, to_usize, FastBuildHasher, Slot, NONE, V3};
use super::mesh::Mesh;
use super::{
    MeshBrepError, MAX_NESTING_RAY_TESTS, MIN_REVERSAL_VOLUME_MM3, NESTING_BBOX_SLACK_MM,
    PLANE_DISTANCE_TOLERANCE_MM, THIN_COMPONENT_FACTOR,
};
use cadmpeg_ir::math::array::cross;

/// Ray directions of the parity test; a majority of the hits decides.
const RAY_DIRECTIONS: [V3; 3] = [
    [0.371_5, 0.516_3, 0.770_1],
    [-0.618_3, 0.279_1, 0.735_7],
    [0.145_7, -0.884_3, 0.442_9],
];

/// Edge-connected triangles.
pub(super) struct Component {
    /// A triangle of the component.
    pub(super) first: u32,
    #[cfg(test)]
    pub(super) triangles: usize,
    /// Every half-edge has a twin.
    pub(super) closed: bool,
    /// Signed volume in cubic millimetres.
    pub(super) volume: f64,
    /// Surface area in square millimetres.
    area: f64,
    bbox: [V3; 2],
    /// Number of closed components that contain this one.
    pub(super) depth: usize,
    /// The innermost closed component that contains this one.
    pub(super) parent: Option<usize>,
}

impl Component {
    /// A closed component whose volume is too small to give it an orientation.
    pub(super) fn zero_volume(&self) -> bool {
        self.closed && self.volume.abs() < MIN_REVERSAL_VOLUME_MM3
    }

    /// A void whose volume is below what merging its triangles into planes of
    /// `PLANE_DISTANCE_TOLERANCE_MM` can move on both sides of its surface; the
    /// merged faces then give the void no reliable volume sign, so reversal is
    /// skipped while keeping the geometry.
    fn thin_void(&self) -> bool {
        self.closed
            && !self.depth.is_multiple_of(2)
            && self.volume.abs() < THIN_COMPONENT_FACTOR * PLANE_DISTANCE_TOLERANCE_MM * self.area
    }

    /// A closed component that takes part in containment.
    fn solid(&self) -> bool {
        self.closed && !self.zero_volume()
    }

    /// The sign of the volume that the depth requires.
    fn wrong_sign(&self) -> bool {
        self.solid() && !self.thin_void() && (self.volume > 0.0) != self.depth.is_multiple_of(2)
    }
}

pub(super) struct Nesting {
    pub(super) component_of: Vec<u32>,
    pub(super) components: Vec<Component>,
}

/// The triangles after deduplicating double-sided zero-volume components and
/// reversing components of the wrong sign.
pub(super) struct Rewrite {
    pub(super) tris: Vec<[u32; 3]>,
    /// Old triangle index of every new triangle.
    pub(super) old_of_new: Vec<u32>,
    pub(super) deduped_double_sided: usize,
    pub(super) reversed_components: usize,
}

fn find(parent: &mut [u32], item: u32) -> Result<u32, MeshBrepError> {
    let mut root = item;
    while *parent.slot(to_usize(root)?)? != root {
        root = *parent.slot(to_usize(root)?)?;
    }
    let mut walk = item;
    while *parent.slot(to_usize(walk)?)? != root {
        let next = *parent.slot(to_usize(walk)?)?;
        *parent.slot_mut(to_usize(walk)?)? = root;
        walk = next;
    }
    Ok(root)
}

/// Split the triangles into components joined by twin half-edges and measure
/// each one.
pub(super) fn components(mesh: &Mesh, twin: &[u32]) -> Result<Nesting, MeshBrepError> {
    let count = mesh.tris.len();
    let mut parent: Vec<u32> = (0..count).map(to_u32).collect::<Result<_, _>>()?;
    for (he, &other) in twin.iter().enumerate() {
        if other != NONE {
            let (a, b) = (
                find(&mut parent, to_u32(he / 3)?)?,
                find(&mut parent, to_u32(to_usize(other)? / 3)?)?,
            );
            if a != b {
                *parent.slot_mut(to_usize(a.max(b))?)? = a.min(b);
            }
        }
    }
    let mut component_of: Vec<u32> = (0..count).map(|_| NONE).collect();
    let mut index_of_root: Vec<u32> = (0..count).map(|_| NONE).collect();
    let mut list: Vec<Component> = Vec::new();
    for t in 0..count {
        let root = to_usize(find(&mut parent, to_u32(t)?)?)?;
        let slot = index_of_root.slot_mut(root)?;
        if *slot == NONE {
            *slot = to_u32(list.len())?;
            list.push(Component {
                first: to_u32(t)?,
                #[cfg(test)]
                triangles: 0,
                closed: true,
                volume: 0.0,
                area: 0.0,
                bbox: [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                depth: 0,
                parent: None,
            });
        }
        let index_u32 = *slot;
        *component_of.slot_mut(t)? = index_u32;
        let index = to_usize(index_u32)?;
        let tri = *mesh.tris.slot(t)?;
        let origin = {
            let first = to_usize(list.slot(index)?.first)?;
            *mesh
                .pos
                .slot(to_usize(super::geom::corner(mesh.tris.slot(first)?, 0)?)?)?
        };
        let component = list.slot_mut(index)?;
        #[cfg(test)]
        {
            component.triangles += 1;
        }
        component.area += *mesh.area.slot(t)?;
        let [a, b, c] = tri;
        let (pa, pb, pc) = (
            *mesh.pos.slot(to_usize(a)?)?,
            *mesh.pos.slot(to_usize(b)?)?,
            *mesh.pos.slot(to_usize(c)?)?,
        );
        component.volume += dot(sub(pa, origin), cross(sub(pb, origin), sub(pc, origin))) / 6.0;
        for p in [pa, pb, pc] {
            for k in 0..3 {
                let lo = component.bbox[0].slot_mut(k)?;
                *lo = lo.min(*p.slot(k)?);
                let hi = component.bbox[1].slot_mut(k)?;
                *hi = hi.max(*p.slot(k)?);
            }
        }
        for k in 0..3 {
            if *twin.slot(3 * t + k)? == NONE {
                component.closed = false;
            }
        }
    }
    Ok(Nesting {
        component_of,
        components: list,
    })
}

/// Canonical vertex triple (sorted ascending) and whether its winding is even.
fn canonical_tri([mut a, mut b, mut c]: [u32; 3]) -> ([u32; 3], bool) {
    let mut even = true;
    if a > b {
        std::mem::swap(&mut a, &mut b);
        even = !even;
    }
    if b > c {
        std::mem::swap(&mut b, &mut c);
        even = !even;
    }
    if a > b {
        std::mem::swap(&mut a, &mut b);
        even = !even;
    }
    ([a, b, c], even)
}

/// Whether the ray `origin + s * direction`, `s > 0`, crosses the triangle.
fn ray_hits(origin: V3, direction: V3, tri: [V3; 3]) -> bool {
    let [p0, p1, p2] = tri;
    let (edge1, edge2) = (sub(p1, p0), sub(p2, p0));
    let pivot = cross(direction, edge2);
    let det = dot(edge1, pivot);
    if det == 0.0 {
        return false;
    }
    let offset = sub(origin, p0);
    let along = dot(offset, pivot) / det;
    if !(0.0..=1.0).contains(&along) {
        return false;
    }
    let side = cross(offset, edge1);
    let across = dot(direction, side) / det;
    if across < 0.0 || along + across > 1.0 {
        return false;
    }
    dot(edge2, side) / det > 0.0
}

/// Whether `inner` lies within `outer`, within the slack.
fn box_within(inner: [V3; 2], outer: [V3; 2]) -> bool {
    let [inner_low, inner_high] = inner;
    let [outer_low, outer_high] = outer;
    inner_low
        .iter()
        .zip(outer_low)
        .all(|(i, o)| *i >= o - NESTING_BBOX_SLACK_MM)
        && inner_high
            .iter()
            .zip(outer_high)
            .all(|(i, o)| *i <= o + NESTING_BBOX_SLACK_MM)
}

/// The most components in a leaf of a component [`BoxTree`].
const BOX_TREE_LEAF: usize = 4;
/// Triangle count above which ray parity tests build a [`BoxTree`].
const TRI_TREE_THRESHOLD: usize = 128;
/// Most triangles in a leaf of a triangle [`BoxTree`].
const TRI_TREE_LEAF: usize = 8;

/// Computes the union bounding box of `items`.
fn union_box(items: &[(usize, [V3; 2])]) -> [V3; 2] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for &(_, [item_lo, item_hi]) in items {
        for (dst, src) in lo.iter_mut().zip(item_lo) {
            *dst = dst.min(src);
        }
        for (dst, src) in hi.iter_mut().zip(item_hi) {
            *dst = dst.max(src);
        }
    }
    [lo, hi]
}

/// Bounding-volume hierarchy over `(id, bbox)` entries, split at the median
/// of the longest axis.
struct BoxTree {
    order: Vec<usize>,
    nodes: Vec<BoxNode>,
}

struct BoxNode {
    /// The union of the boxes of the node.
    bbox: [V3; 2],
    /// The entries of the node, in `BoxTree::order`.
    members: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}

impl BoxTree {
    fn new(mut items: Vec<(usize, [V3; 2])>, leaf_size: usize) -> Result<Self, MeshBrepError> {
        let mut nodes = vec![BoxNode {
            bbox: union_box(&items),
            members: 0..items.len(),
            children: None,
        }];
        let mut next = 0;
        while let Some(node) = nodes.get(next) {
            let members = node.members.clone();
            let [low, high] = node.bbox;
            next += 1;
            if members.len() <= leaf_size {
                continue;
            }
            let extent = sub(high, low);
            let axis = (0..3)
                .max_by(|a, b| {
                    let length = |axis: usize| extent.get(axis).copied().unwrap_or(0.0);
                    length(*a).total_cmp(&length(*b))
                })
                .unwrap_or(0);
            let center = |item: &(usize, [V3; 2])| {
                item.1[0].get(axis).copied().unwrap_or(0.0)
                    + item.1[1].get(axis).copied().unwrap_or(0.0)
            };
            let middle = members.start + members.len() / 2;
            if let Some(slice) = items.get_mut(members.clone()) {
                slice.sort_unstable_by(|a, b| {
                    center(a).total_cmp(&center(b)).then_with(|| a.0.cmp(&b.0))
                });
            }
            let children = [nodes.len(), nodes.len() + 1];
            let left_box = union_box(items.get(members.start..middle).unwrap_or(&[]));
            let right_box = union_box(items.get(middle..members.end).unwrap_or(&[]));
            nodes.push(BoxNode {
                bbox: left_box,
                members: members.start..middle,
                children: None,
            });
            nodes.push(BoxNode {
                bbox: right_box,
                members: middle..members.end,
                children: None,
            });
            nodes.slot_mut(next - 1)?.children = Some(children);
        }
        let order = items.into_iter().map(|(id, _)| id).collect();
        Ok(Self { order, nodes })
    }

    fn of_components(components: &[Component], solids: &[usize]) -> Result<Self, MeshBrepError> {
        let mut items = Vec::with_capacity(solids.len());
        for &id in solids {
            items.push((id, components.slot(id)?.bbox));
        }
        Self::new(items, BOX_TREE_LEAF)
    }

    fn of_triangles(mesh: &Mesh, triangles: &[u32]) -> Result<Self, MeshBrepError> {
        let mut items = Vec::with_capacity(triangles.len());
        for &t_u32 in triangles {
            let t = to_usize(t_u32)?;
            let mut lo = [f64::INFINITY; 3];
            let mut hi = [f64::NEG_INFINITY; 3];
            for &v in mesh.tris.slot(t)? {
                let p = *mesh.pos.slot(to_usize(v)?)?;
                for (dst, src) in lo.iter_mut().zip(p) {
                    *dst = dst.min(src);
                }
                for (dst, src) in hi.iter_mut().zip(p) {
                    *dst = dst.max(src);
                }
            }
            items.push((t, [lo, hi]));
        }
        Self::new(items, TRI_TREE_LEAF)
    }

    /// Replaces `found` with the components whose box contains `bbox`.
    fn containing(
        &self,
        components: &[Component],
        bbox: [V3; 2],
        found: &mut Vec<usize>,
    ) -> Result<(), MeshBrepError> {
        found.clear();
        let mut pending = vec![0];
        while let Some(index) = pending.pop() {
            let node = self.nodes.slot(index)?;
            if !box_within(bbox, node.bbox) {
                continue;
            }
            if let Some(children) = node.children {
                pending.extend(children);
                continue;
            }
            for &component in self.order.get(node.members.clone()).into_iter().flatten() {
                if box_within(bbox, components.slot(component)?.bbox) {
                    found.push(component);
                }
            }
        }
        Ok(())
    }

    /// Counts ray crossings against the indexed triangles, stopping and
    /// returning `None` if `budget` runs out of visited nodes or triangle
    /// tests.
    fn crossings(
        &self,
        mesh: &Mesh,
        probe: V3,
        direction: V3,
        budget: &mut usize,
    ) -> Result<Option<usize>, MeshBrepError> {
        let inv_dir = [1.0 / direction[0], 1.0 / direction[1], 1.0 / direction[2]];
        let mut hits = 0_usize;
        let mut stack = vec![0_usize];
        while let Some(index) = stack.pop() {
            if *budget == 0 {
                return Ok(None);
            }
            *budget -= 1;
            let node = self.nodes.slot(index)?;
            if !ray_hits_box(probe, inv_dir, node.bbox) {
                continue;
            }
            if let Some(children) = node.children {
                stack.extend(children);
                continue;
            }
            for &t in self.order.get(node.members.clone()).into_iter().flatten() {
                if *budget == 0 {
                    return Ok(None);
                }
                *budget -= 1;
                let [a, b, c] = *mesh.tris.slot(t)?;
                let tri = [
                    *mesh.pos.slot(to_usize(a)?)?,
                    *mesh.pos.slot(to_usize(b)?)?,
                    *mesh.pos.slot(to_usize(c)?)?,
                ];
                if ray_hits(probe, direction, tri) {
                    hits += 1;
                }
            }
        }
        Ok(Some(hits))
    }
}

/// Whether the ray `origin + s * direction`, `s > 0`, hits `bbox`.
fn ray_hits_box(origin: V3, inv_dir: V3, bbox: [V3; 2]) -> bool {
    let [lo, hi] = bbox;
    let mut tmin = 0.0_f64;
    let mut tmax = f64::INFINITY;
    for k in 0..3 {
        let t1 = (lo[k] - origin[k]) * inv_dir[k];
        let t2 = (hi[k] - origin[k]) * inv_dir[k];
        let (near, far) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
        tmin = tmin.max(near);
        tmax = tmax.min(far);
        if tmax < tmin {
            return false;
        }
    }
    true
}

impl Nesting {
    /// Whether a point of `inner` lies inside the closed component `outer`.
    /// Returns `None` when `budget` runs out.
    fn inside(
        mesh: &Mesh,
        probe: V3,
        triangles: &[u32],
        tree: Option<&BoxTree>,
        budget: &mut usize,
    ) -> Result<Option<bool>, MeshBrepError> {
        if tree.is_none()
            && triangles
                .len()
                .checked_mul(RAY_DIRECTIONS.len())
                .is_none_or(|need| *budget < need)
        {
            *budget = 0;
            return Ok(None);
        }
        let mut votes = 0_usize;
        for direction in RAY_DIRECTIONS {
            let crossings = match tree {
                Some(tree) => match tree.crossings(mesh, probe, direction, budget)? {
                    Some(count) => count,
                    None => return Ok(None),
                },
                None => {
                    let mut crossings = 0_usize;
                    for &t_u32 in triangles {
                        let [a, b, c] = *mesh.tris.slot(to_usize(t_u32)?)?;
                        let tri = [
                            *mesh.pos.slot(to_usize(a)?)?,
                            *mesh.pos.slot(to_usize(b)?)?,
                            *mesh.pos.slot(to_usize(c)?)?,
                        ];
                        if ray_hits(probe, direction, tri) {
                            crossings += 1;
                        }
                    }
                    *budget = budget.checked_sub(triangles.len()).unwrap_or(0);
                    crossings
                }
            };
            if !crossings.is_multiple_of(2) {
                votes += 1;
            }
        }
        Ok(Some(votes * 2 > RAY_DIRECTIONS.len()))
    }

    /// Fill in depth and parent of every closed component with usable volume.
    ///
    /// A component is inside another when its bounding box lies within the
    /// other's and a point of its largest triangle has an odd number of ray
    /// crossings with the other. Past `MAX_NESTING_RAY_TESTS` visited nodes and
    /// triangle tests the bounding box and a larger volume decide instead.
    pub(super) fn nest(&mut self, mesh: &Mesh) -> Result<(), MeshBrepError> {
        self.nest_with_budget(mesh, MAX_NESTING_RAY_TESTS)
    }

    pub(super) fn nest_with_budget(
        &mut self,
        mesh: &Mesh,
        mut budget: usize,
    ) -> Result<(), MeshBrepError> {
        let solids: Vec<usize> = (0..self.components.len())
            .filter(|&i| self.components.get(i).is_some_and(Component::solid))
            .collect();
        if solids.len() < 2 {
            return Ok(());
        }
        let mut solid_slot: Vec<u32> = (0..self.components.len()).map(|_| NONE).collect();
        for (pos, &id) in solids.iter().enumerate() {
            *solid_slot.slot_mut(id)? = to_u32(pos)?;
        }
        // Build flat CSR triangle lists only for solid components.
        let mut counts: Vec<u32> = (0..solids.len()).map(|_| 0).collect();
        let mut largest: Vec<u32> = (0..solids.len()).map(|_| NONE).collect();
        for (t, &component) in self.component_of.iter().enumerate() {
            let s = *solid_slot.slot(to_usize(component)?)?;
            if s == NONE {
                continue;
            }
            let s_u = to_usize(s)?;
            *counts.slot_mut(s_u)? += 1;
            let best = largest.slot_mut(s_u)?;
            if *best == NONE || *mesh.area.slot(t)? > *mesh.area.slot(to_usize(*best)?)? {
                *best = to_u32(t)?;
            }
        }
        let mut starts: Vec<u32> = Vec::with_capacity(solids.len() + 1);
        let mut total = 0_u32;
        for &c in &counts {
            starts.push(total);
            total += c;
        }
        starts.push(total);
        let mut write_at = starts[..solids.len()].to_vec();
        let mut solid_tris: Vec<u32> = (0..to_usize(total)?).map(|_| 0).collect();
        for (t, &component) in self.component_of.iter().enumerate() {
            let s = *solid_slot.slot(to_usize(component)?)?;
            if s == NONE {
                continue;
            }
            let pos = write_at.slot_mut(to_usize(s)?)?;
            *solid_tris.slot_mut(to_usize(*pos)?)? = to_u32(t)?;
            *pos += 1;
        }
        drop(counts);
        drop(write_at);

        let boxes = BoxTree::of_components(&self.components, &solids)?;
        let mut trees: Vec<Option<BoxTree>> = (0..solids.len()).map(|_| None).collect();
        let mut outers = Vec::new();
        for (inner_slot, &inner) in solids.iter().enumerate() {
            let tri = *mesh.tris.slot(to_usize(*largest.slot(inner_slot)?)?)?;
            let mut probe = [0.0; 3];
            for corner in tri {
                let p = *mesh.pos.slot(to_usize(corner)?)?;
                for (sum, value) in probe.iter_mut().zip(p) {
                    *sum += value / 3.0;
                }
            }
            let inner_box = self.components.slot(inner)?.bbox;
            let inner_volume = self.components.slot(inner)?.volume.abs();
            boxes.containing(&self.components, inner_box, &mut outers)?;
            outers.sort_unstable();
            let (mut depth, mut parent, mut parent_volume) = (0, None, f64::INFINITY);
            for &outer in &outers {
                let candidate = self.components.slot(outer)?;
                let volume = candidate.volume.abs();
                if outer == inner || volume <= inner_volume {
                    continue;
                }
                let outer_slot = to_usize(*solid_slot.slot(outer)?)?;
                let start = to_usize(*starts.slot(outer_slot)?)?;
                let end = to_usize(*starts.slot(outer_slot + 1)?)?;
                let outer_tris = solid_tris
                    .get(start..end)
                    .ok_or(MeshBrepError::Internal("solid triangle slice"))?;
                if budget > 0
                    && outer_tris.len() > TRI_TREE_THRESHOLD
                    && trees.slot(outer_slot)?.is_none()
                {
                    *trees.slot_mut(outer_slot)? = Some(BoxTree::of_triangles(mesh, outer_tris)?);
                }
                let tree = trees.slot(outer_slot)?.as_ref();
                let enclosed = if budget == 0 {
                    true
                } else {
                    Self::inside(mesh, probe, outer_tris, tree, &mut budget)?.unwrap_or(true)
                };
                if enclosed {
                    depth += 1;
                    if volume < parent_volume {
                        parent_volume = volume;
                        parent = Some(outer);
                    }
                }
            }
            let component = self.components.slot_mut(inner)?;
            component.depth = depth;
            component.parent = parent;
        }
        Ok(())
    }

    /// Triangles after deduplicating exact opposite-winding pairs in
    /// zero-volume components and reversing components whose volume sign
    /// contradicts their depth; `None` when nothing changes.
    pub(super) fn rewrite(&self, mesh: &Mesh) -> Result<Option<Rewrite>, MeshBrepError> {
        let has_zero = self
            .components
            .iter()
            .any(|c| c.volume.abs() < MIN_REVERSAL_VOLUME_MM3);
        let has_wrong = self.components.iter().any(Component::wrong_sign);
        if !has_zero && !has_wrong {
            return Ok(None);
        }
        let mut drop_tri: Vec<bool> = if has_zero {
            (0..mesh.tris.len()).map(|_| false).collect()
        } else {
            Vec::new()
        };
        let mut deduped_double_sided = 0_usize;
        if has_zero {
            type TriSideMap = HashMap<(u32, [u32; 3]), (Vec<usize>, Vec<usize>), FastBuildHasher>;
            let mut by_key: TriSideMap = HashMap::with_hasher(FastBuildHasher);
            let mut comp_tris: Vec<usize> = (0..self.components.len()).map(|_| 0).collect();
            for (t, &component) in self.component_of.iter().enumerate() {
                let comp_u = to_usize(component)?;
                if self.components.slot(comp_u)?.volume.abs() >= MIN_REVERSAL_VOLUME_MM3 {
                    continue;
                }
                *comp_tris.slot_mut(comp_u)? += 1;
                let (key, even) = canonical_tri(*mesh.tris.slot(t)?);
                let entry = by_key.entry((component, key)).or_default();
                if even {
                    entry.0.push(t);
                } else {
                    entry.1.push(t);
                }
            }
            let mut matched_tris: Vec<usize> = (0..self.components.len()).map(|_| 0).collect();
            for (&(component, _), (evens, odds)) in &by_key {
                *matched_tris.slot_mut(to_usize(component)?)? += evens.len().min(odds.len()) * 2;
            }
            for ((component, _), (evens, odds)) in by_key {
                let comp_u = to_usize(component)?;
                let c = self.components.slot(comp_u)?;
                let all_paired = *matched_tris.slot(comp_u)? == *comp_tris.slot(comp_u)?;
                if !c.closed && !all_paired {
                    continue;
                }
                // Keep one side of each exact opposite-winding pair so the
                // double-sided surface survives once as an open sheet.
                for (&t_even, &t_odd) in evens.iter().zip(odds.iter()) {
                    let dropped = t_even.max(t_odd);
                    *drop_tri.slot_mut(dropped)? = true;
                    deduped_double_sided += 1;
                }
            }
        }
        if deduped_double_sided == 0 && !has_wrong {
            return Ok(None);
        }
        let mut rewrite = Rewrite {
            tris: Vec::with_capacity(mesh.tris.len() - deduped_double_sided),
            old_of_new: Vec::with_capacity(mesh.tris.len() - deduped_double_sided),
            deduped_double_sided,
            reversed_components: self.components.iter().filter(|c| c.wrong_sign()).count(),
        };
        for (t, &component) in self.component_of.iter().enumerate() {
            if has_zero && *drop_tri.slot(t)? {
                continue;
            }
            let c = self.components.slot(to_usize(component)?)?;
            let [a, b, d] = *mesh.tris.slot(t)?;
            rewrite
                .tris
                .push(if c.wrong_sign() { [a, d, b] } else { [a, b, d] });
            rewrite.old_of_new.push(to_u32(t)?);
        }
        Ok(Some(rewrite))
    }

    /// Whether any component is closed with zero volume (and therefore cannot
    /// be classified as a solid region).
    pub(super) fn has_zero_volume(&self) -> bool {
        self.components.iter().any(Component::zero_volume)
    }
}

/// For every component of `current`, the component of `current` that holds it
/// as a void; `None` for an outer component.
pub(super) fn void_parents(
    old: &Nesting,
    current: &Nesting,
    old_of_new: Option<&[u32]>,
) -> Result<Vec<Option<usize>>, MeshBrepError> {
    if old_of_new.is_none() {
        return Ok(old
            .components
            .iter()
            .map(|c| c.parent.filter(|_| !c.depth.is_multiple_of(2)))
            .collect());
    }
    let has_void = old
        .components
        .iter()
        .any(|c| c.parent.is_some() && !c.depth.is_multiple_of(2));
    if !has_void {
        return Ok((0..current.components.len()).map(|_| None).collect());
    }
    let map = old_of_new.ok_or(MeshBrepError::Internal("missing triangle map"))?;
    let mut new_of_old: Vec<u32> = (0..old.component_of.len()).map(|_| NONE).collect();
    for (new, &previous) in map.iter().enumerate() {
        *new_of_old.slot_mut(to_usize(previous)?)? = to_u32(new)?;
    }
    let mut result = Vec::with_capacity(current.components.len());
    for component in &current.components {
        let previous = to_usize(*map.slot(to_usize(component.first)?)?)?;
        let before = old
            .components
            .slot(to_usize(*old.component_of.slot(previous)?)?)?;
        let parent = match before.parent {
            Some(p) if !before.depth.is_multiple_of(2) => {
                let moved = *new_of_old.slot(to_usize(old.components.slot(p)?.first)?)?;
                (moved != NONE)
                    .then(|| {
                        usize::try_from(moved)
                            .ok()
                            .and_then(|m| current.component_of.get(m).copied())
                            .and_then(|c| usize::try_from(c).ok())
                    })
                    .flatten()
            }
            _ => None,
        };
        result.push(parent);
    }
    Ok(result)
}
