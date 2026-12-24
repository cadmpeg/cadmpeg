// SPDX-License-Identifier: Apache-2.0
//! Edge-connected components of a mesh, their containment, and orientation.
//!
//! A closed component bounds a solid region when it is not inside another
//! closed component (even depth) and a void when it is inside one (odd
//! depth). Triangles wind counter-clockwise seen from outside the material, so
//! an outer component has a positive signed volume and a void a negative one.

use super::geom::{dot, sub, Slot, NONE, V3};
use super::mesh::Mesh;
use super::{
    MeshBrepError, MAX_NESTING_RAY_TESTS, MIN_REVERSAL_VOLUME_MM3, MIN_SHEET_AREA_MM2,
    NESTING_BBOX_SLACK_MM, PLANE_DISTANCE_TOLERANCE_MM, THIN_COMPONENT_FACTOR,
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
    pub(super) first: usize,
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
    pub(super) fn degenerate(&self) -> bool {
        self.closed && self.volume.abs() < MIN_REVERSAL_VOLUME_MM3
    }

    /// An open component too small to be a part: a flap of a few tiny
    /// triangles.
    pub(super) fn sliver(&self) -> bool {
        !self.closed && self.area < MIN_SHEET_AREA_MM2
    }

    /// A void whose volume is below what merging its triangles into planes of
    /// `PLANE_DISTANCE_TOLERANCE_MM` can move on both sides of its surface; the
    /// merged faces then give the void no reliable volume sign.
    fn thin_void(&self) -> bool {
        self.closed
            && !self.depth.is_multiple_of(2)
            && self.volume.abs() < THIN_COMPONENT_FACTOR * PLANE_DISTANCE_TOLERANCE_MM * self.area
    }

    /// A closed component that takes part in containment.
    fn solid(&self) -> bool {
        self.closed && !self.degenerate()
    }

    /// The sign of the volume that the depth requires.
    fn wrong_sign(&self) -> bool {
        self.solid() && !self.thin_void() && (self.volume > 0.0) != self.depth.is_multiple_of(2)
    }
}

pub(super) struct Nesting {
    pub(super) component_of: Vec<usize>,
    pub(super) components: Vec<Component>,
}

/// The triangles after dropping degenerate components and reversing components
/// of the wrong sign.
pub(super) struct Rewrite {
    pub(super) tris: Vec<[usize; 3]>,
    /// Old triangle index of every new triangle.
    pub(super) old_of_new: Vec<usize>,
    pub(super) dropped_triangles: usize,
    pub(super) dropped_zero_components: usize,
    pub(super) dropped_thin_components: usize,
    pub(super) dropped_sliver_components: usize,
    pub(super) reversed_components: usize,
}

fn find(parent: &mut [usize], item: usize) -> Result<usize, MeshBrepError> {
    let mut root = item;
    while *parent.slot(root)? != root {
        root = *parent.slot(root)?;
    }
    let mut walk = item;
    while *parent.slot(walk)? != root {
        let next = *parent.slot(walk)?;
        *parent.slot_mut(walk)? = root;
        walk = next;
    }
    Ok(root)
}

/// Split the triangles into components joined by twin half-edges and measure
/// each one.
pub(super) fn components(mesh: &Mesh, twin: &[Option<usize>]) -> Result<Nesting, MeshBrepError> {
    let count = mesh.tris.len();
    let mut parent: Vec<usize> = (0..count).collect();
    for (he, other) in twin.iter().enumerate() {
        if let Some(other) = other {
            let (a, b) = (find(&mut parent, he / 3)?, find(&mut parent, other / 3)?);
            if a != b {
                *parent.slot_mut(a.max(b))? = a.min(b);
            }
        }
    }
    let mut component_of = mesh.tris.iter().map(|_| NONE).collect::<Vec<_>>();
    let mut index_of_root = component_of.clone();
    let mut list: Vec<Component> = Vec::new();
    for t in 0..count {
        let root = find(&mut parent, t)?;
        let slot = index_of_root.slot_mut(root)?;
        if *slot == NONE {
            *slot = list.len();
            list.push(Component {
                first: t,
                triangles: 0,
                closed: true,
                volume: 0.0,
                area: 0.0,
                bbox: [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                depth: 0,
                parent: None,
            });
        }
        let index = *slot;
        *component_of.slot_mut(t)? = index;
        let tri = *mesh.tris.slot(t)?;
        let origin = {
            let first = list.slot(index)?.first;
            *mesh
                .pos
                .slot(super::geom::corner(mesh.tris.slot(first)?, 0)?)?
        };
        let component = list.slot_mut(index)?;
        component.triangles += 1;
        component.area += *mesh.area.slot(t)?;
        let [a, b, c] = tri;
        let (pa, pb, pc) = (*mesh.pos.slot(a)?, *mesh.pos.slot(b)?, *mesh.pos.slot(c)?);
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
            if twin.slot(3 * t + k)?.is_none() {
                component.closed = false;
            }
        }
    }
    Ok(Nesting {
        component_of,
        components: list,
    })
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

/// The most components in a leaf of a [`BoxTree`].
const BOX_TREE_LEAF: usize = 4;

/// A hierarchy of the bounding boxes of components.
struct BoxTree {
    order: Vec<usize>,
    nodes: Vec<BoxNode>,
}

struct BoxNode {
    /// The union of the boxes of the node.
    bbox: [V3; 2],
    /// The components of the node, in `BoxTree::order`.
    members: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}

impl BoxTree {
    fn new(components: &[Component], mut order: Vec<usize>) -> Result<Self, MeshBrepError> {
        let mut nodes = vec![BoxNode::of(components, &order, 0..order.len())?];
        let mut next = 0;
        while let Some(node) = nodes.get(next) {
            let members = node.members.clone();
            let [low, high] = node.bbox;
            next += 1;
            if members.len() <= BOX_TREE_LEAF {
                continue;
            }
            let extent = sub(high, low);
            let axis = (0..3)
                .max_by(|a, b| {
                    let length = |axis: usize| extent.get(axis).copied().unwrap_or(0.0);
                    length(*a).total_cmp(&length(*b))
                })
                .unwrap_or(0);
            let center = |component: &usize| {
                components
                    .get(*component)
                    .and_then(|component| {
                        let [low, high] = component.bbox;
                        Some(low.get(axis)? + high.get(axis)?)
                    })
                    .unwrap_or(0.0)
            };
            let middle = members.start + members.len() / 2;
            if let Some(slice) = order.get_mut(members.clone()) {
                slice.sort_unstable_by(|a, b| {
                    center(a).total_cmp(&center(b)).then_with(|| a.cmp(b))
                });
            }
            let children = [nodes.len(), nodes.len() + 1];
            nodes.push(BoxNode::of(components, &order, members.start..middle)?);
            nodes.push(BoxNode::of(components, &order, middle..members.end)?);
            nodes.slot_mut(next - 1)?.children = Some(children);
        }
        Ok(Self { order, nodes })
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
}

impl BoxNode {
    fn of(
        components: &[Component],
        order: &[usize],
        members: std::ops::Range<usize>,
    ) -> Result<Self, MeshBrepError> {
        let mut bbox = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for &component in order.get(members.clone()).into_iter().flatten() {
            let [low, high] = components.slot(component)?.bbox;
            for (bound, value) in bbox[0].iter_mut().zip(low) {
                *bound = bound.min(value);
            }
            for (bound, value) in bbox[1].iter_mut().zip(high) {
                *bound = bound.max(value);
            }
        }
        Ok(Self {
            bbox,
            members,
            children: None,
        })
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

/// Triangle count above which ray parity tests build a bounding-volume tree.
const TRI_TREE_THRESHOLD: usize = 128;
/// Most triangles in a leaf of a [`TriTree`].
const TRI_TREE_LEAF: usize = 8;

/// Bounding-volume hierarchy over the triangles of one closed component.
struct TriTree {
    order: Vec<usize>,
    nodes: Vec<BoxNode>,
}

impl TriTree {
    fn new(mesh: &Mesh, mut order: Vec<usize>) -> Result<Self, MeshBrepError> {
        let tri_box = |t: usize| -> Result<[V3; 2], MeshBrepError> {
            let mut bbox = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
            for &v in mesh.tris.slot(t)? {
                let p = *mesh.pos.slot(v)?;
                for k in 0..3 {
                    *bbox[0].slot_mut(k)? = bbox[0][k].min(p[k]);
                    *bbox[1].slot_mut(k)? = bbox[1][k].max(p[k]);
                }
            }
            Ok(bbox)
        };
        let mut boxes = Vec::with_capacity(order.len());
        let mut centers = Vec::with_capacity(order.len());
        for &t in &order {
            let b = tri_box(t)?;
            centers.push([b[0][0] + b[1][0], b[0][1] + b[1][1], b[0][2] + b[1][2]]);
            boxes.push(b);
        }
        let mut indices: Vec<usize> = (0..order.len()).collect();
        let node_box =
            |indices: &[usize], range: std::ops::Range<usize>| -> Result<[V3; 2], MeshBrepError> {
                let mut bbox = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
                for &idx in indices.get(range).into_iter().flatten() {
                    let b = *boxes.slot(idx)?;
                    for k in 0..3 {
                        *bbox[0].slot_mut(k)? = bbox[0][k].min(b[0][k]);
                        *bbox[1].slot_mut(k)? = bbox[1][k].max(b[1][k]);
                    }
                }
                Ok(bbox)
            };
        let mut nodes = vec![BoxNode {
            bbox: node_box(&indices, 0..indices.len())?,
            members: 0..indices.len(),
            children: None,
        }];
        let mut next = 0;
        while let Some(node) = nodes.get(next) {
            let members = node.members.clone();
            let [low, high] = node.bbox;
            next += 1;
            if members.len() <= TRI_TREE_LEAF {
                continue;
            }
            let extent = sub(high, low);
            let axis = (0..3)
                .max_by(|&a, &b| extent[a].total_cmp(&extent[b]))
                .unwrap_or(0);
            let middle = members.start + members.len() / 2;
            if let Some(slice) = indices.get_mut(members.clone()) {
                slice.sort_unstable_by(|&a, &b| {
                    centers
                        .get(a)
                        .zip(centers.get(b))
                        .map_or(std::cmp::Ordering::Equal, |(ca, cb)| {
                            ca[axis].total_cmp(&cb[axis])
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
            let children = [nodes.len(), nodes.len() + 1];
            nodes.push(BoxNode {
                bbox: node_box(&indices, members.start..middle)?,
                members: members.start..middle,
                children: None,
            });
            nodes.push(BoxNode {
                bbox: node_box(&indices, middle..members.end)?,
                members: middle..members.end,
                children: None,
            });
            nodes.slot_mut(next - 1)?.children = Some(children);
        }
        order = indices.iter().map(|&i| order[i]).collect();
        Ok(Self { order, nodes })
    }

    fn crossings(
        &self,
        mesh: &Mesh,
        probe: V3,
        direction: V3,
        budget: &mut usize,
    ) -> Result<usize, MeshBrepError> {
        let inv_dir = [1.0 / direction[0], 1.0 / direction[1], 1.0 / direction[2]];
        let mut hits = 0_usize;
        let mut stack = vec![0_usize];
        while let Some(index) = stack.pop() {
            let node = self.nodes.slot(index)?;
            if !ray_hits_box(probe, inv_dir, node.bbox) {
                continue;
            }
            if let Some(children) = node.children {
                stack.extend(children);
                continue;
            }
            for &t in self.order.get(node.members.clone()).into_iter().flatten() {
                let [a, b, c] = *mesh.tris.slot(t)?;
                let tri = [*mesh.pos.slot(a)?, *mesh.pos.slot(b)?, *mesh.pos.slot(c)?];
                if ray_hits(probe, direction, tri) {
                    hits += 1;
                }
                *budget = budget.checked_sub(1).unwrap_or(0);
            }
        }
        Ok(hits)
    }
}

impl Nesting {
    /// Whether a point of `inner` lies inside the closed component `outer`.
    fn inside(
        mesh: &Mesh,
        probe: V3,
        triangles: &[usize],
        tree: Option<&TriTree>,
        budget: &mut usize,
    ) -> Result<bool, MeshBrepError> {
        let mut votes = 0_usize;
        for direction in RAY_DIRECTIONS {
            let crossings = match tree {
                Some(tree) => tree.crossings(mesh, probe, direction, budget)?,
                None => {
                    let mut crossings = 0_usize;
                    for &t in triangles {
                        let [a, b, c] = *mesh.tris.slot(t)?;
                        let tri = [*mesh.pos.slot(a)?, *mesh.pos.slot(b)?, *mesh.pos.slot(c)?];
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
        Ok(votes * 2 > RAY_DIRECTIONS.len())
    }

    /// Fill in depth and parent of every closed component.
    ///
    /// A component is inside another when its bounding box lies within the
    /// other's and a point of its largest triangle has an odd number of ray
    /// crossings with the other. Past `MAX_NESTING_RAY_TESTS` triangle tests the
    /// bounding box and a larger volume decide instead.
    pub(super) fn nest(&mut self, mesh: &Mesh) -> Result<(), MeshBrepError> {
        let solids: Vec<usize> = (0..self.components.len())
            .filter(|&i| self.components.get(i).is_some_and(Component::solid))
            .collect();
        if solids.len() < 2 {
            return Ok(());
        }
        let mut groups = vec![Vec::new(); self.components.len()];
        let mut largest = vec![NONE; self.components.len()];
        for (t, &component) in self.component_of.iter().enumerate() {
            groups.slot_mut(component)?.push(t);
            let best = largest.slot_mut(component)?;
            if *best == NONE || *mesh.area.slot(t)? > *mesh.area.slot(*best)? {
                *best = t;
            }
        }
        let mut budget = MAX_NESTING_RAY_TESTS;
        let boxes = BoxTree::new(&self.components, solids.clone())?;
        let mut trees: Vec<Option<TriTree>> = (0..self.components.len()).map(|_| None).collect();
        let mut outers = Vec::new();
        for &inner in &solids {
            let tri = *mesh.tris.slot(*largest.slot(inner)?)?;
            let mut probe = [0.0; 3];
            for corner in tri {
                let p = *mesh.pos.slot(corner)?;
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
                let bigger = volume > inner_volume;
                if outer == inner || !bigger {
                    continue;
                }
                let outer_tris = groups.slot(outer)?;
                if outer_tris.len() > TRI_TREE_THRESHOLD && trees.slot(outer)?.is_none() {
                    *trees.slot_mut(outer)? = Some(TriTree::new(mesh, outer_tris.clone())?);
                }
                let tree = trees.slot(outer)?.as_ref();
                let exhausted = tree.is_none()
                    && candidate
                        .triangles
                        .checked_mul(RAY_DIRECTIONS.len())
                        .is_none_or(|need| budget < need);
                if exhausted || Self::inside(mesh, probe, outer_tris, tree, &mut budget)? {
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

    /// Triangles after dropping degenerate components and reversing components
    /// whose volume sign contradicts their depth; `None` when nothing changes.
    pub(super) fn rewrite(&self, mesh: &Mesh) -> Result<Option<Rewrite>, MeshBrepError> {
        // A mesh made only of slivers keeps them: dropping them leaves no body.
        let drop_slivers = self.components.iter().any(|c| !c.sliver());
        let dropped =
            |c: &Component| c.degenerate() || c.thin_void() || (drop_slivers && c.sliver());
        let changes = self.components.iter().any(|c| dropped(c) || c.wrong_sign());
        if !changes {
            return Ok(None);
        }
        let mut rewrite = Rewrite {
            tris: Vec::with_capacity(mesh.tris.len()),
            old_of_new: Vec::with_capacity(mesh.tris.len()),
            dropped_triangles: 0,
            dropped_zero_components: 0,
            dropped_thin_components: 0,
            dropped_sliver_components: 0,
            reversed_components: 0,
        };
        for c in &self.components {
            if c.wrong_sign() {
                rewrite.reversed_components += 1;
            }
            if c.degenerate() {
                rewrite.dropped_zero_components += 1;
            } else if c.thin_void() {
                rewrite.dropped_thin_components += 1;
            } else if dropped(c) {
                rewrite.dropped_sliver_components += 1;
            }
        }
        for (t, &component) in self.component_of.iter().enumerate() {
            let c = self.components.slot(component)?;
            let [a, b, d] = *mesh.tris.slot(t)?;
            if dropped(c) {
                rewrite.dropped_triangles += 1;
                continue;
            }
            rewrite
                .tris
                .push(if c.wrong_sign() { [a, d, b] } else { [a, b, d] });
            rewrite.old_of_new.push(t);
        }
        Ok(Some(rewrite))
    }
}

/// For every component of `current`, the component of `current` that holds it
/// as a void; `None` for an outer component. `old` is the nesting of the mesh
/// before `rewrite`, and `old_of_new` maps the triangles of `current` to it.
pub(super) fn void_parents(
    old: &Nesting,
    current: &Nesting,
    old_of_new: Option<&[usize]>,
) -> Result<Vec<Option<usize>>, MeshBrepError> {
    let mut new_of_old = vec![NONE; old.component_of.len()];
    if let Some(map) = old_of_new {
        for (new, &previous) in map.iter().enumerate() {
            *new_of_old.slot_mut(previous)? = new;
        }
    } else {
        for (t, slot) in new_of_old.iter_mut().enumerate() {
            *slot = t;
        }
    }
    let mut result = Vec::with_capacity(current.components.len());
    for component in &current.components {
        let previous = match old_of_new {
            Some(map) => *map.slot(component.first)?,
            None => component.first,
        };
        let before = old.components.slot(*old.component_of.slot(previous)?)?;
        let parent = match before.parent {
            Some(p) if !before.depth.is_multiple_of(2) => {
                let moved = *new_of_old.slot(old.components.slot(p)?.first)?;
                (moved != NONE)
                    .then(|| current.component_of.get(moved).copied())
                    .flatten()
            }
            _ => None,
        };
        result.push(parent);
    }
    Ok(result)
}
