// SPDX-License-Identifier: Apache-2.0
//! Body intersection, touching, and closure walks.

use super::topology_rows::ShellRanks;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::KeyedRows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalRelation, AsmHistoricalRowDelta,
    AsmHistoricalTopology, AsmHistoricalTopologyDelta, AsmHistoricalTransition,
};
#[cfg(test)]
use std::collections::BTreeSet;

#[inline]
pub(crate) fn parse_ascii_i64(bytes: &[u8]) -> Option<i64> {
    let (neg, digits) = match bytes {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    if digits.is_empty() {
        return None;
    }
    let mut acc: i64 = 0;
    if neg {
        for &b in digits {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc.checked_mul(10)?.checked_sub(i64::from(b - b'0'))?;
        }
    } else {
        for &b in digits {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        }
    }
    Some(acc)
}

#[inline]
pub(crate) fn stable_ref(id: &str) -> Option<i64> {
    let bytes = id.as_bytes();
    let mut i = bytes.len();
    let tail = loop {
        if i == 0 {
            return None;
        }
        i -= 1;
        if bytes[i] == b'#' {
            break &bytes[i + 1..];
        }
    };
    let mut end = 0;
    while end < tail.len() && tail[end] != b':' {
        end += 1;
    }
    parse_ascii_i64(&tail[..end])
}

pub(crate) fn changed_topology_family_refs(
    delta: &AsmHistoricalTopologyDelta,
    deleted: bool,
) -> Vec<i64> {
    let families = [
        &delta.bodies,
        &delta.regions,
        &delta.shells,
        &delta.faces,
        &delta.loops,
        &delta.coedges,
        &delta.edges,
        &delta.vertices,
        &delta.points,
        &delta.surfaces,
        &delta.curves,
        &delta.pcurves,
    ];
    let mut changed = Vec::new();
    for family in families {
        let members = if deleted {
            family.deleted.iter().chain([].iter())
        } else {
            family.inserted.iter().chain(family.updated.iter())
        };
        for &member in members {
            changed.push(member);
        }
    }
    changed.sort_unstable();
    changed.dedup();
    changed
}

#[cfg(test)]
pub(super) fn bodies_intersecting(
    topology: &AsmHistoricalTopology,
    changed: &BTreeSet<i64>,
) -> Option<BTreeSet<i64>> {
    bodies_touching(topology, &[&changed.iter().copied().collect::<Vec<_>>()])
        .and_then(|touched| touched.into_iter().next())
        .map(|v| v.into_iter().collect())
}

fn collect_queries_and_run(
    queries: &[&[i64]],
    mut walk: impl FnMut(&mut dyn FnMut(i64, i64)) -> Option<()>,
) -> Option<Vec<Vec<i64>>> {
    let mut touched = vec![Vec::new(); queries.len()];
    let cap: usize = queries.iter().map(|entities| entities.len()).sum();
    if queries.len() <= 32 {
        let mut queried =
            cadmpeg_f3d_native::history_records::fast_map::FastMap::<i64, u32>::with_capacity_and_hasher(
                cap,
                std::hash::BuildHasherDefault::default(),
            );
        for (query, entities) in queries.iter().enumerate() {
            let bit = 1_u32 << query;
            for &entity in *entities {
                *queried.entry(entity).or_default() |= bit;
            }
        }
        walk(&mut |body, entity| {
            if let Some(&mask) = queried.get(&entity) {
                let mut bits = mask;
                while bits != 0 {
                    if let Ok(query) = usize::try_from(bits.trailing_zeros()) {
                        if let Some(list) = touched.get_mut(query) {
                            if list.last() != Some(&body) {
                                list.push(body);
                            }
                        }
                    }
                    bits &= bits - 1;
                }
            }
        })?;
    } else {
        let mut queried =
            cadmpeg_f3d_native::history_records::fast_map::FastMap::<i64, Vec<usize>>::with_capacity_and_hasher(
                cap,
                std::hash::BuildHasherDefault::default(),
            );
        for (query, entities) in queries.iter().enumerate() {
            for &entity in *entities {
                queried.entry(entity).or_default().push(query);
            }
        }
        walk(&mut |body, entity| {
            if let Some(matches) = queried.get(&entity) {
                for &query in matches {
                    if touched[query].last() != Some(&body) {
                        touched[query].push(body);
                    }
                }
            }
        })?;
    }
    for bodies in &mut touched {
        bodies.sort_unstable();
        bodies.dedup();
    }
    Some(touched)
}

fn walk_body_faces(
    topology: &AsmHistoricalTopology,
    mut reach: impl FnMut(i64, i64),
) -> Option<()> {
    let body_regions = KeyedRows::new(&topology.body_regions);
    let region_shells = KeyedRows::new(&topology.region_shells);
    let shell_faces = KeyedRows::new(&topology.shell_faces);
    for &body in &topology.bodies {
        reach(body, body);
        for &region in body_regions.members(body)? {
            reach(body, region);
            for &shell in region_shells.members(region)? {
                reach(body, shell);
                for &face in shell_faces.members(shell)? {
                    reach(body, face);
                }
            }
        }
    }
    Some(())
}

/// Face-scoped body lookup walking only `body_regions -> region_shells -> shell_faces`.
///
/// Intentionally checks completeness only down to `shell_faces` (not lower loop, coedge,
/// edge, vertex, or carrier tables). Used by `body_recipe_operands`, which only resolves
/// face slots to owning bodies.
pub(super) fn bodies_touching_faces(
    topology: &AsmHistoricalTopology,
    queries: &[&[i64]],
) -> Option<Vec<Vec<i64>>> {
    collect_queries_and_run(queries, |reach| walk_body_faces(topology, reach))
}

pub(super) fn bodies_touching(
    topology: &AsmHistoricalTopology,
    queries: &[&[i64]],
) -> Option<Vec<Vec<i64>>> {
    if queries.iter().all(|query| query.is_empty()) {
        BodyClosures::new(topology).walk_completeness(&topology.bodies)?;
        return Some(vec![Vec::new(); queries.len()]);
    }
    collect_queries_and_run(queries, |reach| {
        BodyClosures::new(topology).walk(&topology.bodies, reach)
    })
}

pub(super) struct BodyClosures<'t> {
    body_regions: KeyedRows<'t, AsmHistoricalRelation>,
    region_shells: KeyedRows<'t, AsmHistoricalRelation>,
    shell_faces: KeyedRows<'t, AsmHistoricalRelation>,
    shell_wire_edges: KeyedRows<'t, AsmHistoricalRelation>,
    shell_free_vertices: KeyedRows<'t, AsmHistoricalRelation>,
    face_loops: KeyedRows<'t, AsmHistoricalRelation>,
    loop_coedges: KeyedRows<'t, AsmHistoricalRelation>,
    coedges: KeyedRows<'t, AsmHistoricalCoedge>,
    edges: KeyedRows<'t, AsmHistoricalEdge>,
    face_surfaces: KeyedRows<'t, AsmHistoricalCarrierBinding>,
    edge_curves: KeyedRows<'t, AsmHistoricalOptionalCarrierBinding>,
    coedge_pcurves: KeyedRows<'t, AsmHistoricalOptionalCarrierBinding>,
    vertex_points: KeyedRows<'t, AsmHistoricalCarrierBinding>,
    shell_edges: ShellRanks,
    shell_vertices: ShellRanks,
}

impl<'t> BodyClosures<'t> {
    pub(super) fn new(topology: &'t AsmHistoricalTopology) -> Self {
        let edges = KeyedRows::indexed(&topology.edge_vertices);
        let vertex_points = KeyedRows::indexed(&topology.vertex_points);
        Self {
            body_regions: KeyedRows::new(&topology.body_regions),
            region_shells: KeyedRows::new(&topology.region_shells),
            shell_faces: KeyedRows::new(&topology.shell_faces),
            shell_wire_edges: KeyedRows::new(&topology.shell_wire_edges),
            shell_free_vertices: KeyedRows::new(&topology.shell_free_vertices),
            face_loops: KeyedRows::new(&topology.face_loops),
            loop_coedges: KeyedRows::indexed(&topology.loop_coedges),
            coedges: KeyedRows::indexed(&topology.coedge_topology),
            face_surfaces: KeyedRows::indexed(&topology.face_surfaces),
            edge_curves: KeyedRows::new(&topology.edge_curves),
            coedge_pcurves: KeyedRows::new(&topology.coedge_pcurves),
            shell_edges: ShellRanks::new(&edges),
            shell_vertices: ShellRanks::new(&vertex_points),
            edges,
            vertex_points,
        }
    }

    pub(super) fn walk_completeness(
        &mut self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
    ) -> Option<()> {
        self.walk_inner::<false>(bodies, |_, _| {})
    }

    pub(super) fn walk(
        &mut self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
        reach: impl FnMut(i64, i64),
    ) -> Option<()> {
        self.walk_inner::<true>(bodies, reach)
    }

    fn walk_inner<const EMIT: bool>(
        &mut self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
        mut reach: impl FnMut(i64, i64),
    ) -> Option<()> {
        let Self {
            body_regions,
            region_shells,
            shell_faces,
            shell_wire_edges,
            shell_free_vertices,
            face_loops,
            loop_coedges,
            coedges,
            edges,
            face_surfaces,
            edge_curves,
            coedge_pcurves,
            vertex_points,
            shell_edges,
            shell_vertices,
        } = self;
        let has_pcurves = EMIT && !coedge_pcurves.is_empty();
        let has_curves = EMIT && !edge_curves.is_empty();
        for &body in bodies {
            if EMIT {
                reach(body, body);
            }
            for &region in body_regions.members(body)? {
                if EMIT {
                    reach(body, region);
                }
                for &shell in region_shells.members(region)? {
                    if EMIT {
                        reach(body, shell);
                    }
                    shell_edges.start_shell();
                    shell_vertices.start_shell();
                    for &edge in shell_wire_edges.members(shell)? {
                        shell_edges.visit(edges.rank(edge)?);
                    }
                    for &vertex in shell_free_vertices.members(shell)? {
                        shell_vertices.visit(vertex_points.rank(vertex)?);
                    }
                    for &face in shell_faces.members(shell)? {
                        if EMIT {
                            reach(body, face);
                        }
                        let face_rank = face_surfaces.rank(face)?;
                        if EMIT {
                            reach(body, face_surfaces.at(face_rank).carrier);
                        }
                        for &loop_ in &face_loops.get_at_rank(face, face_rank)?.member_refs {
                            if EMIT {
                                reach(body, loop_);
                            }
                            for &coedge in loop_coedges.members(loop_)? {
                                if EMIT {
                                    reach(body, coedge);
                                }
                                let rank = coedges.rank(coedge)?;
                                shell_edges.visit(edges.rank(coedges.at(rank).edge)?);
                                if has_pcurves {
                                    if let Some(pcurve) = coedge_pcurves
                                        .get_at_rank(coedge, rank)
                                        .and_then(|binding| binding.carrier)
                                    {
                                        reach(body, pcurve);
                                    }
                                }
                            }
                        }
                    }
                    for &rank in &shell_edges.ranks {
                        let edge = edges.at(rank);
                        if EMIT {
                            reach(body, edge.edge);
                        }
                        for vertex in [edge.start_vertex, edge.end_vertex] {
                            shell_vertices.visit(vertex_points.rank(vertex)?);
                        }
                        if has_curves {
                            if let Some(curve) = edge_curves
                                .get_at_rank(edge.edge, rank)
                                .and_then(|binding| binding.carrier)
                            {
                                reach(body, curve);
                            }
                        }
                    }
                    for &rank in &shell_vertices.ranks {
                        if EMIT {
                            let point = vertex_points.at(rank);
                            reach(body, point.entity);
                            reach(body, point.carrier);
                        }
                    }
                }
            }
        }
        Some(())
    }
}

enum Parents {
    One(i64),
    Many(Vec<i64>),
}

impl Parents {
    #[inline]
    fn as_slice(&self) -> &[i64] {
        match self {
            Self::One(parent) => std::slice::from_ref(parent),
            Self::Many(parents) => parents.as_slice(),
        }
    }
}

fn attach_parent(reverse: &mut FastMap<i64, Parents>, child: i64, parent: i64) {
    match reverse.entry(child) {
        std::collections::hash_map::Entry::Vacant(slot) => {
            slot.insert(Parents::One(parent));
        }
        std::collections::hash_map::Entry::Occupied(mut slot) => match slot.get_mut() {
            Parents::One(existing) => {
                if *existing != parent {
                    let prev = *existing;
                    *slot.get_mut() = Parents::Many(vec![prev, parent]);
                }
            }
            Parents::Many(parents) => {
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
        },
    }
}

fn detach_parent(reverse: &mut FastMap<i64, Parents>, child: i64, parent: i64) {
    let remove = match reverse.get_mut(&child) {
        Some(Parents::One(existing)) => *existing == parent,
        Some(Parents::Many(parents)) => {
            parents.retain(|&existing| existing != parent);
            if parents.len() == 1 {
                let sole = parents[0];
                reverse.insert(child, Parents::One(sole));
                false
            } else {
                parents.is_empty()
            }
        }
        None => false,
    };
    if remove {
        reverse.remove(&child);
    }
}

fn apply_relation_delta(
    forward: &mut FastMap<i64, Vec<i64>>,
    reverse: &mut FastMap<i64, Parents>,
    delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>,
    touched_owners: &mut FastSet<i64>,
    touched_members: &mut FastSet<i64>,
) {
    for &removed in &delta.removed {
        if let Some(old_members) = forward.remove(&removed) {
            for member in old_members {
                detach_parent(reverse, member, removed);
            }
        }
        touched_owners.insert(removed);
    }
    for row in &delta.set {
        if let Some(old_members) = forward.insert(row.owner_ref, row.member_refs.clone()) {
            for member in old_members {
                detach_parent(reverse, member, row.owner_ref);
            }
        }
        for &member in &row.member_refs {
            attach_parent(reverse, member, row.owner_ref);
            touched_members.insert(member);
        }
        touched_owners.insert(row.owner_ref);
    }
}

fn apply_scalar_delta<T, F>(
    forward: &mut FastMap<i64, T>,
    reverse: &mut FastMap<i64, Parents>,
    delta: &AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    extract: F,
    touched_entities: &mut FastSet<i64>,
) where
    F: Fn(&AsmHistoricalCarrierBinding) -> T,
    T: Into<i64> + Copy,
{
    for &removed in &delta.removed {
        if let Some(old) = forward.remove(&removed) {
            detach_parent(reverse, old.into(), removed);
        }
        touched_entities.insert(removed);
    }
    for row in &delta.set {
        let next = extract(row);
        if let Some(old) = forward.insert(row.entity, next) {
            detach_parent(reverse, old.into(), row.entity);
        }
        attach_parent(reverse, next.into(), row.entity);
        touched_entities.insert(row.entity);
    }
}

fn apply_optional_carrier_delta(
    forward: &mut FastMap<i64, Option<i64>>,
    reverse: &mut FastMap<i64, Parents>,
    delta: &AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
) {
    for &removed in &delta.removed {
        if let Some(Some(old)) = forward.remove(&removed) {
            detach_parent(reverse, old, removed);
        }
    }
    for row in &delta.set {
        if let Some(Some(old)) = forward.insert(row.entity, row.carrier) {
            detach_parent(reverse, old, row.entity);
        }
        if let Some(carrier) = row.carrier {
            attach_parent(reverse, carrier, row.entity);
        }
    }
}

#[derive(Default)]
pub(super) struct WalkedClosures(Option<(usize, EntityBodyCache)>);

impl WalkedClosures {
    pub(super) fn pass(
        &mut self,
        previous: Option<usize>,
        index: usize,
        transition: &AsmHistoricalTransition,
        topology: &AsmHistoricalTopology,
    ) {
        self.0 = self
            .0
            .take()
            .filter(|(at, _)| Some(*at) == previous)
            .map(|(_, mut closures)| {
                closures.advance(transition, topology);
                (index, closures)
            });
    }

    pub(super) fn held(&self, index: usize) -> Option<&EntityBodyCache> {
        self.0
            .as_ref()
            .filter(|(at, _)| *at == index)
            .map(|(_, closures)| closures)
    }

    pub(super) fn hold(&mut self, index: usize, topology: &AsmHistoricalTopology) {
        if self.held(index).is_none() {
            self.0 = Some((index, EntityBodyCache::from_topology(topology)));
        }
    }

    pub(super) fn bodies_touching(
        &mut self,
        index: usize,
        topology: &AsmHistoricalTopology,
        queries: &[&[i64]],
    ) -> Option<Vec<Vec<i64>>> {
        self.hold(index, topology);
        self.held(index)
            .and_then(|closures| closures.bodies_touching(queries))
            .or_else(|| bodies_touching(topology, queries))
    }
}

pub(super) struct EntityBodyCache {
    bodies: FastSet<i64>,
    body_regions: FastMap<i64, Vec<i64>>,
    region_shells: FastMap<i64, Vec<i64>>,
    shell_faces: FastMap<i64, Vec<i64>>,
    shell_wire_edges: FastMap<i64, Vec<i64>>,
    shell_free_vertices: FastMap<i64, Vec<i64>>,
    face_loops: FastMap<i64, Vec<i64>>,
    loop_coedges: FastMap<i64, Vec<i64>>,
    coedges: FastMap<i64, i64>,
    edges: FastMap<i64, [i64; 2]>,
    face_surfaces: FastMap<i64, i64>,
    edge_curves: FastMap<i64, Option<i64>>,
    coedge_pcurves: FastMap<i64, Option<i64>>,
    vertex_points: FastMap<i64, i64>,
    region_to_bodies: FastMap<i64, Parents>,
    shell_to_regions: FastMap<i64, Parents>,
    face_to_shells: FastMap<i64, Parents>,
    loop_to_faces: FastMap<i64, Parents>,
    coedge_to_loops: FastMap<i64, Parents>,
    edge_to_shells: FastMap<i64, Parents>,
    edge_to_coedges: FastMap<i64, Parents>,
    vertex_to_shells: FastMap<i64, Parents>,
    vertex_to_edges: FastMap<i64, Parents>,
    surface_to_faces: FastMap<i64, Parents>,
    curve_to_edges: FastMap<i64, Parents>,
    pcurve_to_coedges: FastMap<i64, Parents>,
    point_to_vertices: FastMap<i64, Parents>,
    complete: bool,
}

impl EntityBodyCache {
    fn is_forward_complete(
        &self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
    ) -> bool {
        for &body in bodies {
            let Some(regions) = self.body_regions.get(&body) else {
                return false;
            };
            for &region in regions {
                let Some(shells) = self.region_shells.get(&region) else {
                    return false;
                };
                for &shell in shells {
                    let (Some(wire_edges), Some(free_vertices), Some(faces)) = (
                        self.shell_wire_edges.get(&shell),
                        self.shell_free_vertices.get(&shell),
                        self.shell_faces.get(&shell),
                    ) else {
                        return false;
                    };
                    for &edge in wire_edges {
                        let Some(&[start, end]) = self.edges.get(&edge) else {
                            return false;
                        };
                        if !self.vertex_points.contains_key(&start)
                            || !self.vertex_points.contains_key(&end)
                        {
                            return false;
                        }
                    }
                    for &vertex in free_vertices {
                        if !self.vertex_points.contains_key(&vertex) {
                            return false;
                        }
                    }
                    for &face in faces {
                        if !self.face_surfaces.contains_key(&face) {
                            return false;
                        }
                        let Some(loops) = self.face_loops.get(&face) else {
                            return false;
                        };
                        for &loop_ in loops {
                            let Some(coedges) = self.loop_coedges.get(&loop_) else {
                                return false;
                            };
                            for &coedge in coedges {
                                let Some(&edge) = self.coedges.get(&coedge) else {
                                    return false;
                                };
                                let Some(&[start, end]) = self.edges.get(&edge) else {
                                    return false;
                                };
                                if !self.vertex_points.contains_key(&start)
                                    || !self.vertex_points.contains_key(&end)
                                {
                                    return false;
                                }
                            }
                        }
                    }
                }
            }
        }
        true
    }

    pub(super) fn from_topology(topology: &AsmHistoricalTopology) -> Self {
        let mut cache = Self {
            bodies: topology.bodies.iter().copied().collect(),
            body_regions: FastMap::with_capacity_and_hasher(
                topology.body_regions.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            region_shells: FastMap::with_capacity_and_hasher(
                topology.region_shells.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            shell_faces: FastMap::with_capacity_and_hasher(
                topology.shell_faces.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            shell_wire_edges: FastMap::with_capacity_and_hasher(
                topology.shell_wire_edges.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            shell_free_vertices: FastMap::with_capacity_and_hasher(
                topology.shell_free_vertices.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            face_loops: FastMap::with_capacity_and_hasher(
                topology.face_loops.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            loop_coedges: FastMap::with_capacity_and_hasher(
                topology.loop_coedges.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            coedges: FastMap::with_capacity_and_hasher(
                topology.coedge_topology.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            edges: FastMap::with_capacity_and_hasher(
                topology.edge_vertices.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            face_surfaces: FastMap::with_capacity_and_hasher(
                topology.face_surfaces.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            edge_curves: FastMap::with_capacity_and_hasher(
                topology.edge_curves.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            coedge_pcurves: FastMap::with_capacity_and_hasher(
                topology.coedge_pcurves.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            vertex_points: FastMap::with_capacity_and_hasher(
                topology.vertex_points.len(),
                std::hash::BuildHasherDefault::default(),
            ),
            region_to_bodies: FastMap::default(),
            shell_to_regions: FastMap::default(),
            face_to_shells: FastMap::default(),
            loop_to_faces: FastMap::default(),
            coedge_to_loops: FastMap::default(),
            edge_to_shells: FastMap::default(),
            edge_to_coedges: FastMap::default(),
            vertex_to_shells: FastMap::default(),
            vertex_to_edges: FastMap::default(),
            surface_to_faces: FastMap::default(),
            curve_to_edges: FastMap::default(),
            pcurve_to_coedges: FastMap::default(),
            point_to_vertices: FastMap::default(),
            complete: false,
        };
        let seed_fw =
            |rows: &cadmpeg_f3d_native::history_records::SharedVec<AsmHistoricalRelation>,
             fw: &mut FastMap<i64, Vec<i64>>| {
                for row in rows {
                    fw.insert(row.owner_ref, row.member_refs.clone());
                }
            };
        seed_fw(&topology.body_regions, &mut cache.body_regions);
        seed_fw(&topology.region_shells, &mut cache.region_shells);
        seed_fw(&topology.shell_faces, &mut cache.shell_faces);
        seed_fw(&topology.shell_wire_edges, &mut cache.shell_wire_edges);
        seed_fw(
            &topology.shell_free_vertices,
            &mut cache.shell_free_vertices,
        );
        seed_fw(&topology.face_loops, &mut cache.face_loops);
        seed_fw(&topology.loop_coedges, &mut cache.loop_coedges);
        for row in &topology.coedge_topology {
            cache.coedges.insert(row.coedge, row.edge);
        }
        for row in &topology.edge_vertices {
            cache
                .edges
                .insert(row.edge, [row.start_vertex, row.end_vertex]);
        }
        for row in &topology.face_surfaces {
            cache.face_surfaces.insert(row.entity, row.carrier);
        }
        for row in &topology.vertex_points {
            cache.vertex_points.insert(row.entity, row.carrier);
        }
        if !cache.is_forward_complete(&topology.bodies) {
            return cache;
        }
        cache.complete = true;
        let seed_rev =
            |fw: &FastMap<i64, Vec<i64>>, rev: &mut FastMap<i64, Parents>, hint: usize| {
                rev.reserve(hint);
                for (&owner, members) in fw {
                    for &member in members {
                        attach_parent(rev, member, owner);
                    }
                }
            };
        seed_rev(
            &cache.body_regions,
            &mut cache.region_to_bodies,
            topology.regions.len(),
        );
        seed_rev(
            &cache.region_shells,
            &mut cache.shell_to_regions,
            topology.shells.len(),
        );
        seed_rev(
            &cache.shell_faces,
            &mut cache.face_to_shells,
            topology.faces.len(),
        );
        seed_rev(&cache.shell_wire_edges, &mut cache.edge_to_shells, 0);
        seed_rev(&cache.shell_free_vertices, &mut cache.vertex_to_shells, 0);
        seed_rev(
            &cache.face_loops,
            &mut cache.loop_to_faces,
            topology.loops.len(),
        );
        seed_rev(
            &cache.loop_coedges,
            &mut cache.coedge_to_loops,
            topology.coedges.len(),
        );
        cache.edge_to_coedges.reserve(topology.edges.len());
        for (&coedge, &edge) in &cache.coedges {
            attach_parent(&mut cache.edge_to_coedges, edge, coedge);
        }
        cache.vertex_to_edges.reserve(topology.vertices.len());
        for (&edge, &[start, end]) in &cache.edges {
            attach_parent(&mut cache.vertex_to_edges, start, edge);
            attach_parent(&mut cache.vertex_to_edges, end, edge);
        }
        cache.surface_to_faces.reserve(topology.surfaces.len());
        for (&entity, &carrier) in &cache.face_surfaces {
            attach_parent(&mut cache.surface_to_faces, carrier, entity);
        }
        for row in &topology.edge_curves {
            cache.edge_curves.insert(row.entity, row.carrier);
        }
        cache.curve_to_edges.reserve(topology.curves.len());
        for (&entity, &carrier) in &cache.edge_curves {
            if let Some(carrier) = carrier {
                attach_parent(&mut cache.curve_to_edges, carrier, entity);
            }
        }
        for row in &topology.coedge_pcurves {
            cache.coedge_pcurves.insert(row.entity, row.carrier);
        }
        cache.pcurve_to_coedges.reserve(topology.pcurves.len());
        for (&entity, &carrier) in &cache.coedge_pcurves {
            if let Some(carrier) = carrier {
                attach_parent(&mut cache.pcurve_to_coedges, carrier, entity);
            }
        }
        cache.point_to_vertices.reserve(topology.points.len());
        for (&entity, &carrier) in &cache.vertex_points {
            attach_parent(&mut cache.point_to_vertices, carrier, entity);
        }
        cache
    }

    pub(super) fn advance(
        &mut self,
        transition: &AsmHistoricalTransition,
        topology: &AsmHistoricalTopology,
    ) {
        if !self.complete {
            *self = Self::from_topology(topology);
            return;
        }
        let mut touched_bodies = FastSet::default();
        for &deleted in &transition.topology.bodies.deleted {
            self.bodies.remove(&deleted);
        }
        for &inserted in &transition.topology.bodies.inserted {
            self.bodies.insert(inserted);
            touched_bodies.insert(inserted);
        }
        for &updated in &transition.topology.bodies.updated {
            if self.bodies.contains(&updated) {
                touched_bodies.insert(updated);
            }
        }

        let mut touched_regions = FastSet::default();
        let mut touched_shells = FastSet::default();
        let mut touched_faces = FastSet::default();
        let mut touched_loops = FastSet::default();
        let mut touched_coedges = FastSet::default();
        let mut touched_edges = FastSet::default();
        let mut touched_vertices = FastSet::default();

        let rows = &transition.rows;
        apply_relation_delta(
            &mut self.body_regions,
            &mut self.region_to_bodies,
            &rows.body_regions,
            &mut touched_bodies,
            &mut touched_regions,
        );
        apply_relation_delta(
            &mut self.region_shells,
            &mut self.shell_to_regions,
            &rows.region_shells,
            &mut touched_regions,
            &mut touched_shells,
        );
        apply_relation_delta(
            &mut self.shell_faces,
            &mut self.face_to_shells,
            &rows.shell_faces,
            &mut touched_shells,
            &mut touched_faces,
        );
        apply_relation_delta(
            &mut self.shell_wire_edges,
            &mut self.edge_to_shells,
            &rows.shell_wire_edges,
            &mut touched_shells,
            &mut touched_edges,
        );
        apply_relation_delta(
            &mut self.shell_free_vertices,
            &mut self.vertex_to_shells,
            &rows.shell_free_vertices,
            &mut touched_shells,
            &mut touched_vertices,
        );
        apply_relation_delta(
            &mut self.face_loops,
            &mut self.loop_to_faces,
            &rows.face_loops,
            &mut touched_faces,
            &mut touched_loops,
        );
        apply_relation_delta(
            &mut self.loop_coedges,
            &mut self.coedge_to_loops,
            &rows.loop_coedges,
            &mut touched_loops,
            &mut touched_coedges,
        );

        for &removed in &rows.coedge_topology.removed {
            if let Some(old_edge) = self.coedges.remove(&removed) {
                detach_parent(&mut self.edge_to_coedges, old_edge, removed);
            }
            touched_coedges.insert(removed);
        }
        for row in &rows.coedge_topology.set {
            if let Some(old_edge) = self.coedges.insert(row.coedge, row.edge) {
                detach_parent(&mut self.edge_to_coedges, old_edge, row.coedge);
            }
            attach_parent(&mut self.edge_to_coedges, row.edge, row.coedge);
            touched_coedges.insert(row.coedge);
            touched_edges.insert(row.edge);
        }

        for &removed in &rows.edge_vertices.removed {
            if let Some([s, e]) = self.edges.remove(&removed) {
                detach_parent(&mut self.vertex_to_edges, s, removed);
                detach_parent(&mut self.vertex_to_edges, e, removed);
            }
            touched_edges.insert(removed);
        }
        for row in &rows.edge_vertices.set {
            let next = [row.start_vertex, row.end_vertex];
            if let Some([s, e]) = self.edges.insert(row.edge, next) {
                detach_parent(&mut self.vertex_to_edges, s, row.edge);
                detach_parent(&mut self.vertex_to_edges, e, row.edge);
            }
            attach_parent(&mut self.vertex_to_edges, row.start_vertex, row.edge);
            attach_parent(&mut self.vertex_to_edges, row.end_vertex, row.edge);
            touched_edges.insert(row.edge);
            touched_vertices.insert(row.start_vertex);
            touched_vertices.insert(row.end_vertex);
        }

        apply_scalar_delta(
            &mut self.face_surfaces,
            &mut self.surface_to_faces,
            &rows.face_surfaces,
            |row| row.carrier,
            &mut touched_faces,
        );
        apply_optional_carrier_delta(
            &mut self.edge_curves,
            &mut self.curve_to_edges,
            &rows.edge_curves,
        );
        apply_optional_carrier_delta(
            &mut self.coedge_pcurves,
            &mut self.pcurve_to_coedges,
            &rows.coedge_pcurves,
        );
        apply_scalar_delta(
            &mut self.vertex_points,
            &mut self.point_to_vertices,
            &rows.vertex_points,
            |row| row.carrier,
            &mut touched_vertices,
        );

        let complete = self.verify_touched(
            (
                &touched_bodies,
                &touched_regions,
                &touched_shells,
                &touched_faces,
            ),
            (
                &touched_loops,
                &touched_coedges,
                &touched_edges,
                &touched_vertices,
            ),
        );
        if !complete {
            *self = Self::from_topology(topology);
        }
    }

    fn verify_touched(
        &self,
        (bodies, regions, shells, faces): (
            &FastSet<i64>,
            &FastSet<i64>,
            &FastSet<i64>,
            &FastSet<i64>,
        ),
        (loops, coedges, edges, vertices): (
            &FastSet<i64>,
            &FastSet<i64>,
            &FastSet<i64>,
            &FastSet<i64>,
        ),
    ) -> bool {
        if bodies
            .iter()
            .any(|b| self.bodies.contains(b) && !self.body_regions.contains_key(b))
        {
            return false;
        }
        if regions
            .iter()
            .any(|&r| self.reaches_body_from_region(r) && !self.region_shells.contains_key(&r))
        {
            return false;
        }
        if shells.iter().any(|&s| {
            self.reaches_body_from_shell(s)
                && (!self.shell_faces.contains_key(&s)
                    || !self.shell_wire_edges.contains_key(&s)
                    || !self.shell_free_vertices.contains_key(&s))
        }) {
            return false;
        }
        if faces.iter().any(|&f| {
            self.reaches_body_from_face(f)
                && (!self.face_surfaces.contains_key(&f) || !self.face_loops.contains_key(&f))
        }) {
            return false;
        }
        if loops
            .iter()
            .any(|&l| self.reaches_body_from_loop(l) && !self.loop_coedges.contains_key(&l))
        {
            return false;
        }
        if coedges
            .iter()
            .any(|&c| self.reaches_body_from_coedge(c) && !self.coedges.contains_key(&c))
        {
            return false;
        }
        if edges
            .iter()
            .any(|&e| self.reaches_body_from_edge(e) && !self.edges.contains_key(&e))
        {
            return false;
        }
        if vertices
            .iter()
            .any(|&v| self.reaches_body_from_vertex(v) && !self.vertex_points.contains_key(&v))
        {
            return false;
        }
        true
    }

    fn reaches_body_from_region(&self, region: i64) -> bool {
        self.region_to_bodies
            .get(&region)
            .is_some_and(|owners| owners.as_slice().iter().any(|b| self.bodies.contains(b)))
    }

    fn reaches_body_from_shell(&self, shell: i64) -> bool {
        self.shell_to_regions.get(&shell).is_some_and(|regions| {
            regions
                .as_slice()
                .iter()
                .any(|&r| self.reaches_body_from_region(r))
        })
    }

    fn reaches_body_from_face(&self, face: i64) -> bool {
        self.face_to_shells.get(&face).is_some_and(|shells| {
            shells
                .as_slice()
                .iter()
                .any(|&s| self.reaches_body_from_shell(s))
        })
    }

    fn reaches_body_from_loop(&self, loop_: i64) -> bool {
        self.loop_to_faces.get(&loop_).is_some_and(|faces| {
            faces
                .as_slice()
                .iter()
                .any(|&f| self.reaches_body_from_face(f))
        })
    }

    fn reaches_body_from_coedge(&self, coedge: i64) -> bool {
        self.coedge_to_loops.get(&coedge).is_some_and(|loops| {
            loops
                .as_slice()
                .iter()
                .any(|&l| self.reaches_body_from_loop(l))
        })
    }

    fn reaches_body_from_edge(&self, edge: i64) -> bool {
        self.edge_to_shells.get(&edge).is_some_and(|shells| {
            shells
                .as_slice()
                .iter()
                .any(|&s| self.reaches_body_from_shell(s))
        }) || self.edge_to_coedges.get(&edge).is_some_and(|coedges| {
            coedges
                .as_slice()
                .iter()
                .any(|&c| self.reaches_body_from_coedge(c))
        })
    }

    fn reaches_body_from_vertex(&self, vertex: i64) -> bool {
        self.vertex_to_shells.get(&vertex).is_some_and(|shells| {
            shells
                .as_slice()
                .iter()
                .any(|&s| self.reaches_body_from_shell(s))
        }) || self.vertex_to_edges.get(&vertex).is_some_and(|edges| {
            edges
                .as_slice()
                .iter()
                .any(|&e| self.reaches_body_from_edge(e))
        })
    }

    fn collect_bodies_from_region(&self, region: i64, out: &mut Vec<i64>) {
        if let Some(owners) = self.region_to_bodies.get(&region) {
            for &b in owners.as_slice() {
                if self.bodies.contains(&b) {
                    out.push(b);
                }
            }
        }
    }

    fn collect_bodies_from_shell(&self, shell: i64, out: &mut Vec<i64>) {
        if let Some(regions) = self.shell_to_regions.get(&shell) {
            for &r in regions.as_slice() {
                self.collect_bodies_from_region(r, out);
            }
        }
    }

    fn collect_bodies_from_face(&self, face: i64, out: &mut Vec<i64>) {
        if let Some(shells) = self.face_to_shells.get(&face) {
            for &s in shells.as_slice() {
                self.collect_bodies_from_shell(s, out);
            }
        }
    }

    fn collect_bodies_from_loop(&self, loop_: i64, out: &mut Vec<i64>) {
        if let Some(faces) = self.loop_to_faces.get(&loop_) {
            for &f in faces.as_slice() {
                self.collect_bodies_from_face(f, out);
            }
        }
    }

    fn collect_bodies_from_coedge(&self, coedge: i64, out: &mut Vec<i64>) {
        if let Some(loops) = self.coedge_to_loops.get(&coedge) {
            for &l in loops.as_slice() {
                self.collect_bodies_from_loop(l, out);
            }
        }
    }

    fn collect_bodies_from_edge(&self, edge: i64, out: &mut Vec<i64>) {
        if let Some(shells) = self.edge_to_shells.get(&edge) {
            for &s in shells.as_slice() {
                self.collect_bodies_from_shell(s, out);
            }
        }
        if let Some(coedges) = self.edge_to_coedges.get(&edge) {
            for &c in coedges.as_slice() {
                self.collect_bodies_from_coedge(c, out);
            }
        }
    }

    fn collect_bodies_from_vertex(&self, vertex: i64, out: &mut Vec<i64>) {
        if let Some(shells) = self.vertex_to_shells.get(&vertex) {
            for &s in shells.as_slice() {
                self.collect_bodies_from_shell(s, out);
            }
        }
        if let Some(edges) = self.vertex_to_edges.get(&vertex) {
            for &e in edges.as_slice() {
                self.collect_bodies_from_edge(e, out);
            }
        }
    }

    pub(super) fn bodies_touching(&self, queries: &[&[i64]]) -> Option<Vec<Vec<i64>>> {
        if !self.complete {
            return None;
        }
        let mut results = Vec::with_capacity(queries.len());
        for query in queries {
            let mut touched = Vec::new();
            for &entity in *query {
                if self.bodies.contains(&entity) {
                    touched.push(entity);
                }
                self.collect_bodies_from_region(entity, &mut touched);
                self.collect_bodies_from_shell(entity, &mut touched);
                self.collect_bodies_from_face(entity, &mut touched);
                self.collect_bodies_from_loop(entity, &mut touched);
                self.collect_bodies_from_coedge(entity, &mut touched);
                self.collect_bodies_from_edge(entity, &mut touched);
                self.collect_bodies_from_vertex(entity, &mut touched);
                if let Some(faces) = self.surface_to_faces.get(&entity) {
                    for &f in faces.as_slice() {
                        self.collect_bodies_from_face(f, &mut touched);
                    }
                }
                if let Some(edges) = self.curve_to_edges.get(&entity) {
                    for &e in edges.as_slice() {
                        self.collect_bodies_from_edge(e, &mut touched);
                    }
                }
                if let Some(coedges) = self.pcurve_to_coedges.get(&entity) {
                    for &c in coedges.as_slice() {
                        self.collect_bodies_from_coedge(c, &mut touched);
                    }
                }
                if let Some(vertices) = self.point_to_vertices.get(&entity) {
                    for &v in vertices.as_slice() {
                        self.collect_bodies_from_vertex(v, &mut touched);
                    }
                }
            }
            touched.sort_unstable();
            touched.dedup();
            results.push(touched);
        }
        Some(results)
    }
}

#[cfg(test)]
mod prh16b_tests {
    use super::*;

    fn two_body_topology() -> AsmHistoricalTopology {
        AsmHistoricalTopology {
            bodies: vec![1, 2].into(),
            regions: vec![10, 20].into(),
            shells: vec![100, 200].into(),
            faces: vec![1000, 2000].into(),
            surfaces: vec![10000, 20000].into(),
            loops: vec![1100, 2100].into(),
            coedges: vec![1200, 2200].into(),
            edges: vec![1300, 2300].into(),
            vertices: vec![1400, 2400].into(),
            points: vec![1500, 2500].into(),
            body_regions: vec![
                AsmHistoricalRelation {
                    owner_ref: 1,
                    member_refs: vec![10],
                },
                AsmHistoricalRelation {
                    owner_ref: 2,
                    member_refs: vec![20],
                },
            ]
            .into(),
            region_shells: vec![
                AsmHistoricalRelation {
                    owner_ref: 10,
                    member_refs: vec![100],
                },
                AsmHistoricalRelation {
                    owner_ref: 20,
                    member_refs: vec![200],
                },
            ]
            .into(),
            shell_faces: vec![
                AsmHistoricalRelation {
                    owner_ref: 100,
                    member_refs: vec![1000],
                },
                AsmHistoricalRelation {
                    owner_ref: 200,
                    member_refs: vec![2000],
                },
            ]
            .into(),
            shell_wire_edges: vec![
                AsmHistoricalRelation {
                    owner_ref: 100,
                    member_refs: Vec::new(),
                },
                AsmHistoricalRelation {
                    owner_ref: 200,
                    member_refs: Vec::new(),
                },
            ]
            .into(),
            shell_free_vertices: vec![
                AsmHistoricalRelation {
                    owner_ref: 100,
                    member_refs: Vec::new(),
                },
                AsmHistoricalRelation {
                    owner_ref: 200,
                    member_refs: Vec::new(),
                },
            ]
            .into(),
            face_surfaces: vec![
                AsmHistoricalCarrierBinding {
                    entity: 1000,
                    carrier: 10000,
                },
                AsmHistoricalCarrierBinding {
                    entity: 2000,
                    carrier: 20000,
                },
            ]
            .into(),
            face_loops: vec![
                AsmHistoricalRelation {
                    owner_ref: 1000,
                    member_refs: vec![1100],
                },
                AsmHistoricalRelation {
                    owner_ref: 2000,
                    member_refs: vec![2100],
                },
            ]
            .into(),
            loop_coedges: vec![
                AsmHistoricalRelation {
                    owner_ref: 1100,
                    member_refs: vec![1200],
                },
                AsmHistoricalRelation {
                    owner_ref: 2100,
                    member_refs: vec![2200],
                },
            ]
            .into(),
            coedge_topology: vec![
                AsmHistoricalCoedge {
                    coedge: 1200,
                    owner_loop: 1100,
                    edge: 1300,
                    next: 1200,
                    previous: 1200,
                    radial_next: 1200,
                },
                AsmHistoricalCoedge {
                    coedge: 2200,
                    owner_loop: 2100,
                    edge: 2300,
                    next: 2200,
                    previous: 2200,
                    radial_next: 2200,
                },
            ]
            .into(),
            edge_vertices: vec![
                AsmHistoricalEdge {
                    edge: 1300,
                    start_vertex: 1400,
                    end_vertex: 1400,
                },
                AsmHistoricalEdge {
                    edge: 2300,
                    start_vertex: 2400,
                    end_vertex: 2400,
                },
            ]
            .into(),
            vertex_points: vec![
                AsmHistoricalCarrierBinding {
                    entity: 1400,
                    carrier: 1500,
                },
                AsmHistoricalCarrierBinding {
                    entity: 2400,
                    carrier: 2500,
                },
            ]
            .into(),
            ..Default::default()
        }
    }

    #[test]
    fn bodies_touching_faces_matches_full_closure() {
        let topology = two_body_topology();
        let face_queries: [&[i64]; 3] = [&[1000], &[2000], &[1000, 2000]];
        let full = collect_queries_and_run(&face_queries, |reach| {
            BodyClosures::new(&topology).walk(&topology.bodies, reach)
        });
        assert_eq!(bodies_touching_faces(&topology, &face_queries), full);
        assert_eq!(bodies_touching(&topology, &face_queries), full);

        let mixed_queries: [&[i64]; 4] = [&[10000], &[2200], &[1300], &[2500]];
        let expected_mixed = collect_queries_and_run(&mixed_queries, |reach| {
            BodyClosures::new(&topology).walk(&topology.bodies, reach)
        });
        assert_eq!(bodies_touching(&topology, &mixed_queries), expected_mixed);

        let incomplete_shell = AsmHistoricalTopology {
            bodies: vec![1].into(),
            body_regions: vec![AsmHistoricalRelation {
                owner_ref: 1,
                member_refs: vec![10],
            }]
            .into(),
            ..Default::default()
        };
        assert_eq!(
            bodies_touching_faces(&incomplete_shell, &face_queries),
            None
        );
        assert_eq!(bodies_touching(&incomplete_shell, &face_queries), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_body_cache_matches_bodies_touching_across_transitions_and_incomplete_fallback() {
        let mut t0 = AsmHistoricalTopology {
            bodies: vec![101].into(),
            regions: vec![102].into(),
            shells: vec![103].into(),
            faces: vec![104].into(),
            loops: vec![105].into(),
            coedges: vec![106].into(),
            edges: vec![107].into(),
            vertices: vec![108].into(),
            surfaces: vec![109].into(),
            points: vec![110].into(),
            curves: vec![700].into(),
            pcurves: vec![800].into(),
            body_regions: vec![AsmHistoricalRelation {
                owner_ref: 101,
                member_refs: vec![102],
            }]
            .into(),
            region_shells: vec![AsmHistoricalRelation {
                owner_ref: 102,
                member_refs: vec![103],
            }]
            .into(),
            shell_faces: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![104],
            }]
            .into(),
            shell_wire_edges: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![],
            }]
            .into(),
            shell_free_vertices: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![],
            }]
            .into(),
            face_loops: vec![AsmHistoricalRelation {
                owner_ref: 104,
                member_refs: vec![105],
            }]
            .into(),
            loop_coedges: vec![AsmHistoricalRelation {
                owner_ref: 105,
                member_refs: vec![106],
            }]
            .into(),
            coedge_topology: vec![AsmHistoricalCoedge {
                coedge: 106,
                owner_loop: 105,
                edge: 107,
                next: 106,
                previous: 106,
                radial_next: 106,
            }]
            .into(),
            edge_vertices: vec![AsmHistoricalEdge {
                edge: 107,
                start_vertex: 108,
                end_vertex: 108,
            }]
            .into(),
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 104,
                carrier: 109,
            }]
            .into(),
            edge_curves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 107,
                carrier: Some(700),
            }]
            .into(),
            coedge_pcurves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 106,
                carrier: Some(800),
            }]
            .into(),
            vertex_points: vec![AsmHistoricalCarrierBinding {
                entity: 108,
                carrier: 110,
            }]
            .into(),
            ..Default::default()
        };
        let _ = &mut t0;

        let mut t1 = t0.clone();
        t1.bodies.push(901);
        t1.regions.push(902);
        t1.shells.push(903);
        t1.faces.push(904);
        t1.loops.push(905);
        t1.coedges.push(906);
        t1.edges.push(907);
        t1.vertices.push(908);
        t1.surfaces.push(909);
        t1.points.push(910);
        t1.body_regions.push(AsmHistoricalRelation {
            owner_ref: 901,
            member_refs: vec![902],
        });
        t1.region_shells.push(AsmHistoricalRelation {
            owner_ref: 902,
            member_refs: vec![903],
        });
        t1.shell_faces.push(AsmHistoricalRelation {
            owner_ref: 903,
            member_refs: vec![904],
        });
        t1.shell_wire_edges.push(AsmHistoricalRelation {
            owner_ref: 903,
            member_refs: vec![],
        });
        t1.shell_free_vertices.push(AsmHistoricalRelation {
            owner_ref: 903,
            member_refs: vec![],
        });
        t1.face_loops.push(AsmHistoricalRelation {
            owner_ref: 904,
            member_refs: vec![905],
        });
        t1.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: 905,
            member_refs: vec![906],
        });
        t1.coedge_topology.push(AsmHistoricalCoedge {
            coedge: 906,
            owner_loop: 905,
            edge: 907,
            next: 906,
            previous: 906,
            radial_next: 906,
        });
        t1.edge_vertices.push(AsmHistoricalEdge {
            edge: 907,
            start_vertex: 908,
            end_vertex: 908,
        });
        t1.face_surfaces.push(AsmHistoricalCarrierBinding {
            entity: 904,
            carrier: 909,
        });
        t1.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: 908,
            carrier: 910,
        });

        let mut t2 = t1.clone();
        t2.face_surfaces.retain(|row| row.entity != 904);

        let mut head = crate::test_support::history::linked_state(3, Some(2));
        head.1 = Some(t2);
        let mut mid = crate::test_support::history::linked_state(2, Some(1));
        mid.1 = Some(t1);
        let mut oldest = crate::test_support::history::linked_state(1, None);
        oldest.1 = Some(t0);

        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![head, mid, oldest],
        );
        let order = history.states_oldest_first().unwrap();
        let mut cache =
            EntityBodyCache::from_topology(&history.topology(&history.states()[order[0]]).unwrap());
        assert!(cache.complete);
        let probe: Vec<i64> = vec![104, 109, 700, 800, 901, 904, 907, 909, 910, 9999];
        for (pos, &idx) in order.iter().enumerate() {
            let state = &history.states()[idx];
            let topo = history.topology(state).unwrap();
            if pos > 0 {
                cache.advance(state.transition.as_ref().unwrap(), &topo);
            }
            let expected = bodies_touching(&topo, &[&probe]);
            if expected.is_none() {
                assert_eq!(cache.bodies_touching(&[&probe]), None);
            } else {
                assert_eq!(cache.bodies_touching(&[&probe]), expected);
            }
        }
    }

    #[test]
    fn bodies_touching_keeps_lower_completeness_checks_while_bodies_touching_faces_stops_at_faces()
    {
        let mut topology = AsmHistoricalTopology {
            bodies: vec![101].into(),
            regions: vec![102].into(),
            shells: vec![103].into(),
            faces: vec![104].into(),
            loops: vec![105].into(),
            coedges: vec![106].into(),
            edges: vec![107].into(),
            vertices: vec![108].into(),
            surfaces: vec![109].into(),
            points: vec![110].into(),
            body_regions: vec![AsmHistoricalRelation {
                owner_ref: 101,
                member_refs: vec![102],
            }]
            .into(),
            region_shells: vec![AsmHistoricalRelation {
                owner_ref: 102,
                member_refs: vec![103],
            }]
            .into(),
            shell_faces: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![104],
            }]
            .into(),
            shell_wire_edges: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![],
            }]
            .into(),
            shell_free_vertices: vec![AsmHistoricalRelation {
                owner_ref: 103,
                member_refs: vec![],
            }]
            .into(),
            face_loops: vec![AsmHistoricalRelation {
                owner_ref: 104,
                member_refs: vec![105],
            }]
            .into(),
            loop_coedges: vec![AsmHistoricalRelation {
                owner_ref: 105,
                member_refs: vec![106],
            }]
            .into(),
            coedge_topology: vec![AsmHistoricalCoedge {
                coedge: 106,
                owner_loop: 105,
                edge: 107,
                next: 106,
                previous: 106,
                radial_next: 106,
            }]
            .into(),
            edge_vertices: vec![AsmHistoricalEdge {
                edge: 107,
                start_vertex: 108,
                end_vertex: 108,
            }]
            .into(),
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 104,
                carrier: 109,
            }]
            .into(),
            vertex_points: vec![AsmHistoricalCarrierBinding {
                entity: 108,
                carrier: 110,
            }]
            .into(),
            ..Default::default()
        };

        assert_eq!(bodies_touching(&topology, &[&[104]]), Some(vec![vec![101]]));
        assert_eq!(
            bodies_touching_faces(&topology, &[&[104]]),
            Some(vec![vec![101]])
        );

        let mut missing_surface = topology.clone();
        missing_surface.face_surfaces.clear();
        assert_eq!(bodies_touching(&missing_surface, &[&[104]]), None);
        assert_eq!(
            bodies_touching_faces(&missing_surface, &[&[104]]),
            Some(vec![vec![101]])
        );

        let mut missing_point = topology.clone();
        missing_point.vertex_points.clear();
        assert_eq!(bodies_touching(&missing_point, &[&[104]]), None);
        assert_eq!(
            bodies_touching_faces(&missing_point, &[&[104]]),
            Some(vec![vec![101]])
        );

        topology.shell_faces.clear();
        assert_eq!(bodies_touching_faces(&topology, &[&[104]]), None);
    }
}
