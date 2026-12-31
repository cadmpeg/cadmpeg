// SPDX-License-Identifier: Apache-2.0
//! Edge-connected components of a mesh, their containment, and orientation.
//!
//! A closed component bounds a solid region when it is not inside another
//! closed component (even depth) and a void when it is inside one (odd
//! depth). Triangles wind counter-clockwise seen from outside the material, so
//! an outer component has a positive signed volume and a void a negative one.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_ir::disjoint_set::{root, union_to_least};
use cadmpeg_ir::identity_hash::FastBuildHasher;

use super::geom::{to_u32, to_usize, Slot, NONE, V3};
use super::mesh::Mesh;
use super::{
    MeshBrepError, MAX_NESTING_RAY_TESTS, MIN_REVERSAL_VOLUME_MM3, NESTING_BBOX_SLACK_MM,
    THIN_COMPONENT_FACTOR,
};
use cadmpeg_ir::math::array::{cross, dot, sub};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::shell_volume::{
    bbox_encloses, largest_triangle_center, point_containment, ShellContainment,
};

pub(super) struct Component {
    pub(super) first: u32,
    pub(super) closed: bool,
    pub(super) volume: f64,
    area: f64,
    bbox: [V3; 2],
    pub(super) depth: usize,
    pub(super) parent: Option<usize>,
    unnested: bool,
}

impl Component {
    pub(super) fn zero_volume(&self) -> bool {
        self.closed && self.volume.abs() < MIN_REVERSAL_VOLUME_MM3
    }

    fn solid(&self) -> bool {
        self.closed && !self.zero_volume()
    }

    fn wrong_sign(&self, plane_tol: f64) -> bool {
        let thin_void = !self.depth.is_multiple_of(2)
            && self.volume.abs() < THIN_COMPONENT_FACTOR * plane_tol * self.area;
        self.solid()
            && !self.unnested
            && !thin_void
            && (self.volume > 0.0) != self.depth.is_multiple_of(2)
    }
}

pub(super) struct Nesting {
    pub(super) component_of: Vec<u32>,
    pub(super) components: Vec<Component>,
    plane_tol: f64,
    bbox_slack: f64,
    pub(super) budget_exhausted: usize,
}

pub(super) struct Rewrite {
    pub(super) tris: Vec<[u32; 3]>,
    pub(super) old_of_new: Vec<u32>,
    pub(super) deduped_double_sided: usize,
    pub(super) reversed_components: usize,
}

pub(super) fn components(mesh: &Mesh, twin: &[u32]) -> Result<Nesting, MeshBrepError> {
    let count = mesh.tris.len();
    let mut parent: Vec<usize> = (0..count).collect();
    for (he, &other) in twin.iter().enumerate() {
        if other != NONE {
            union_to_least(&mut parent, he / 3, to_usize(other)? / 3);
        }
    }
    let mut component_of: Vec<u32> = (0..count).map(|_| NONE).collect();
    let mut index_of_root: Vec<u32> = (0..count).map(|_| NONE).collect();
    let mut list: Vec<Component> = Vec::new();
    for t in 0..count {
        let slot = index_of_root.slot_mut(root(&mut parent, t))?;
        if *slot == NONE {
            *slot = to_u32(list.len())?;
            list.push(Component {
                first: to_u32(t)?,
                closed: true,
                volume: 0.0,
                area: 0.0,
                bbox: [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                depth: 0,
                parent: None,
                unnested: false,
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
            let he = t
                .checked_mul(3)
                .and_then(|base| base.checked_add(k))
                .ok_or(MeshBrepError::Internal("half-edge index overflow"))?;
            if *twin.slot(he)? == NONE {
                component.closed = false;
            }
        }
    }
    Ok(Nesting {
        component_of,
        components: list,
        plane_tol: mesh.plane_tolerance(),
        bbox_slack: NESTING_BBOX_SLACK_MM.max(mesh.tolerance),
        budget_exhausted: 0,
    })
}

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

const BOX_TREE_LEAF: usize = 4;

fn tri_points<'a>(mesh: &'a Mesh, tris: &'a [u32]) -> impl Iterator<Item = [Point3; 3]> + 'a {
    tris.iter().filter_map(|&t_u32| {
        let [a, b, c] = *mesh.tris.get(usize::try_from(t_u32).ok()?)?;
        Some([
            Point3::from(*mesh.pos.get(usize::try_from(a).ok()?)?),
            Point3::from(*mesh.pos.get(usize::try_from(b).ok()?)?),
            Point3::from(*mesh.pos.get(usize::try_from(c).ok()?)?),
        ])
    })
}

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

struct BoxTree {
    order: Vec<usize>,
    nodes: Vec<BoxNode>,
}

struct BoxNode {
    bbox: [V3; 2],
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
        let mut next = 0_usize;
        while let Some(node) = nodes.get(next) {
            let parent = next;
            let members = node.members.clone();
            let [low, high] = node.bbox;
            next = next
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("box tree node index overflow"))?;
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
            let middle = members
                .start
                .checked_add(members.len() / 2)
                .ok_or(MeshBrepError::Internal("box tree midpoint overflow"))?;
            if let Some(slice) = items.get_mut(members.clone()) {
                slice.sort_unstable_by(|a, b| {
                    center(a).total_cmp(&center(b)).then_with(|| a.0.cmp(&b.0))
                });
            }
            let right_index = nodes
                .len()
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("box tree child index overflow"))?;
            let children = [nodes.len(), right_index];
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
            nodes.slot_mut(parent)?.children = Some(children);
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

    fn containing(
        &self,
        components: &[Component],
        bbox: [V3; 2],
        bbox_slack: f64,
        found: &mut Vec<usize>,
    ) -> Result<(), MeshBrepError> {
        found.clear();
        let mut pending = vec![0];
        while let Some(index) = pending.pop() {
            let node = self.nodes.slot(index)?;
            if !bbox_encloses(bbox, node.bbox, bbox_slack) {
                continue;
            }
            if let Some(children) = node.children {
                pending.extend(children);
                continue;
            }
            for &component in self.order.get(node.members.clone()).into_iter().flatten() {
                if bbox_encloses(bbox, components.slot(component)?.bbox, bbox_slack) {
                    found.push(component);
                }
            }
        }
        Ok(())
    }
}

impl Nesting {
    fn inside(mesh: &Mesh, probe: Point3, triangles: &[u32], budget: &mut usize) -> Option<bool> {
        let Some(remaining) = budget.checked_sub(triangles.len()) else {
            *budget = 0;
            return None;
        };
        *budget = remaining;
        Some(matches!(
            point_containment(tri_points(mesh, triangles), probe),
            ShellContainment::Inside
        ))
    }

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
        let mut counts: Vec<u32> = (0..solids.len()).map(|_| 0).collect();
        for &component in &self.component_of {
            let s = *solid_slot.slot(to_usize(component)?)?;
            if s != NONE {
                let slot = counts.slot_mut(to_usize(s)?)?;
                *slot = slot
                    .checked_add(1)
                    .ok_or(MeshBrepError::Internal("component count overflow"))?;
            }
        }
        let starts_cap = solids
            .len()
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("solid offset capacity overflow"))?;
        let mut starts: Vec<u32> = Vec::with_capacity(starts_cap);
        let mut total = 0_u32;
        for &c in &counts {
            starts.push(total);
            total = total
                .checked_add(c)
                .ok_or(MeshBrepError::Internal("solid triangle offset overflow"))?;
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
            *pos = pos
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("solid triangle cursor overflow"))?;
        }
        drop(counts);
        drop(write_at);

        let boxes = BoxTree::of_components(&self.components, &solids)?;
        let mut outers = Vec::new();
        for (inner_slot, &inner) in solids.iter().enumerate() {
            let inner_start = to_usize(*starts.slot(inner_slot)?)?;
            let inner_end_slot = inner_slot
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("solid offset index overflow"))?;
            let inner_end = to_usize(*starts.slot(inner_end_slot)?)?;
            let inner_tris = solid_tris
                .get(inner_start..inner_end)
                .ok_or(MeshBrepError::Internal("solid triangle slice"))?;
            let Some(probe) = largest_triangle_center(tri_points(mesh, inner_tris)) else {
                continue;
            };
            let inner_box = self.components.slot(inner)?.bbox;
            let inner_volume = self.components.slot(inner)?.volume.abs();
            boxes.containing(&self.components, inner_box, self.bbox_slack, &mut outers)?;
            outers.sort_unstable();
            let (mut depth, mut parent, mut parent_volume) = (0_usize, None, f64::INFINITY);
            let mut exhausted = false;
            for &outer in &outers {
                let candidate = self.components.slot(outer)?;
                let volume = candidate.volume.abs();
                if outer == inner || volume <= inner_volume {
                    continue;
                }
                let outer_slot = to_usize(*solid_slot.slot(outer)?)?;
                let start = to_usize(*starts.slot(outer_slot)?)?;
                let end_slot = outer_slot
                    .checked_add(1)
                    .ok_or(MeshBrepError::Internal("solid offset index overflow"))?;
                let end = to_usize(*starts.slot(end_slot)?)?;
                let outer_tris = solid_tris
                    .get(start..end)
                    .ok_or(MeshBrepError::Internal("solid triangle slice"))?;
                let Some(enclosed) = (budget > 0)
                    .then(|| Self::inside(mesh, probe, outer_tris, &mut budget))
                    .flatten()
                else {
                    exhausted = true;
                    break;
                };
                if enclosed {
                    depth = depth
                        .checked_add(1)
                        .ok_or(MeshBrepError::Internal("nesting depth overflow"))?;
                    if volume < parent_volume {
                        parent_volume = volume;
                        parent = Some(outer);
                    }
                }
            }
            let component = self.components.slot_mut(inner)?;
            if exhausted {
                self.budget_exhausted = self
                    .budget_exhausted
                    .checked_add(1)
                    .ok_or(MeshBrepError::Internal("exhausted nesting count overflow"))?;
                component.depth = 0;
                component.parent = None;
                component.unnested = true;
            } else {
                component.depth = depth;
                component.parent = parent;
            }
        }
        Ok(())
    }

    pub(super) fn rewrite(&self, mesh: &Mesh) -> Result<Option<Rewrite>, MeshBrepError> {
        let has_zero = self
            .components
            .iter()
            .any(|c| c.volume.abs() < MIN_REVERSAL_VOLUME_MM3);
        let has_wrong = self.components.iter().any(|c| c.wrong_sign(self.plane_tol));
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
            let mut by_key: TriSideMap = HashMap::with_hasher(FastBuildHasher::default());
            let mut comp_tris: Vec<usize> = (0..self.components.len()).map(|_| 0).collect();
            for (t, &component) in self.component_of.iter().enumerate() {
                let comp_u = to_usize(component)?;
                if self.components.slot(comp_u)?.volume.abs() >= MIN_REVERSAL_VOLUME_MM3 {
                    continue;
                }
                let slot = comp_tris.slot_mut(comp_u)?;
                *slot = slot
                    .checked_add(1)
                    .ok_or(MeshBrepError::Internal("component triangle count overflow"))?;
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
                let paired = evens
                    .len()
                    .min(odds.len())
                    .checked_mul(2)
                    .ok_or(MeshBrepError::Internal("matched triangle count overflow"))?;
                let slot = matched_tris.slot_mut(to_usize(component)?)?;
                *slot = slot
                    .checked_add(paired)
                    .ok_or(MeshBrepError::Internal("matched triangle count overflow"))?;
            }
            for ((component, _), (evens, odds)) in by_key {
                let comp_u = to_usize(component)?;
                let c = self.components.slot(comp_u)?;
                let all_paired = *matched_tris.slot(comp_u)? == *comp_tris.slot(comp_u)?;
                if !c.closed && !all_paired {
                    continue;
                }
                for (&t_even, &t_odd) in evens.iter().zip(odds.iter()) {
                    let dropped = t_even.max(t_odd);
                    *drop_tri.slot_mut(dropped)? = true;
                    deduped_double_sided = deduped_double_sided
                        .checked_add(1)
                        .ok_or(MeshBrepError::Internal("deduped triangle count overflow"))?;
                }
            }
        }
        if deduped_double_sided == 0 && !has_wrong {
            return Ok(None);
        }
        let kept_cap = mesh
            .tris
            .len()
            .checked_sub(deduped_double_sided)
            .ok_or(MeshBrepError::Internal("kept triangle capacity underflow"))?;
        let mut rewrite = Rewrite {
            tris: Vec::with_capacity(kept_cap),
            old_of_new: Vec::with_capacity(kept_cap),
            deduped_double_sided,
            reversed_components: self
                .components
                .iter()
                .filter(|c| c.wrong_sign(self.plane_tol))
                .count(),
        };
        for (t, &component) in self.component_of.iter().enumerate() {
            if has_zero && *drop_tri.slot(t)? {
                continue;
            }
            let c = self.components.slot(to_usize(component)?)?;
            let [a, b, d] = *mesh.tris.slot(t)?;
            rewrite.tris.push(if c.wrong_sign(self.plane_tol) {
                [a, d, b]
            } else {
                [a, b, d]
            });
            rewrite.old_of_new.push(to_u32(t)?);
        }
        Ok(Some(rewrite))
    }

    pub(super) fn has_zero_volume(&self) -> bool {
        self.components.iter().any(Component::zero_volume)
    }
}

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
