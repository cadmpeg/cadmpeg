// SPDX-License-Identifier: Apache-2.0
//! Body intersection, touching, and closure walks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
pub(crate) fn stable_ref(id: &str) -> Option<i64> {
    let bytes = id.as_bytes();
    let mut i = bytes.len();
    let tail = loop {
        i = i.checked_sub(1)?;
        if bytes[i] == b'#' {
            break &bytes[i.checked_add(1)?..];
        }
    };
    let mut end = 0_usize;
    while end < tail.len() && tail[end] != b':' {
        end = end.checked_add(1)?;
    }
    cadmpeg_f3d_native::ids::parse_ascii_i64(&tail[..end])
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
            let bit = 1_u32.checked_shl(u32::try_from(query).ok()?)?;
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
                    let Some(prev) = bits.checked_sub(1) else {
                        break;
                    };
                    bits &= prev;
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

/// Face-scoped body lookup walking only `body_regions -> region_shells -> shell_faces`.
///
/// Intentionally checks completeness only down to `shell_faces` (not lower loop, coedge,
/// edge, vertex, or carrier tables). Used by `body_recipe_operands`, which only resolves
/// face slots to owning bodies.
pub(super) fn bodies_touching_faces(
    topology: &AsmHistoricalTopology,
    queries: &[&[i64]],
) -> Option<Vec<Vec<i64>>> {
    let index = cadmpeg_f3d_native::history_records::body_index::CompleteBodyIndex::new(topology);
    collect_queries_and_run(queries, |reach| index.walk_body_faces(reach))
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
    rows: BodyClosureRows<'t>,
    shells: (ShellRanks, ShellRanks),
}

struct BodyClosureRows<'t> {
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
}

trait BodyClosureLookup {
    type Shell;
    fn regions(&self, body: i64) -> Option<&[i64]>;
    fn shells(&self, region: i64) -> Option<&[i64]>;
    fn faces(&self, shell: i64) -> Option<&[i64]>;
    fn wire_edges(&self, shell: i64) -> Option<&[i64]>;
    fn free_vertices(&self, shell: i64) -> Option<&[i64]>;
    fn surface(&self, face: i64) -> Option<i64>;
    fn loops(&self, face: i64) -> Option<&[i64]>;
    fn coedges(&self, loop_: i64) -> Option<&[i64]>;
    fn coedge_edge(&self, coedge: i64) -> Option<i64>;
    fn edge_ends(&self, edge: i64) -> Option<[i64; 2]>;
    fn vertex_point(&self, vertex: i64) -> Option<i64>;
    fn pcurve(&self, coedge: i64) -> Option<i64>;
    fn has_pcurves(&self) -> bool;
    fn start_shell(&self, buf: &mut Self::Shell);
    fn visit_edge(&self, buf: &mut Self::Shell, edge: i64) -> Option<()>;
    fn visit_vertex(&self, buf: &mut Self::Shell, vertex: i64) -> Option<()>;
    fn finish_shell(&self, buf: &mut Self::Shell, reach: &mut impl FnMut(i64)) -> Option<()>;
}

fn walk_body_closure<const EMIT: bool, L: BodyClosureLookup>(
    lookup: &L,
    buf: &mut L::Shell,
    body: i64,
    mut reach: impl FnMut(i64),
) -> Option<()> {
    let has_pcurves = EMIT && lookup.has_pcurves();
    if EMIT {
        reach(body);
    }
    let regions = lookup.regions(body)?;
    for &region in regions {
        if EMIT {
            reach(region);
        }
        let shells = lookup.shells(region)?;
        for &shell in shells {
            if EMIT {
                reach(shell);
            }
            lookup.start_shell(buf);
            for &edge in lookup.wire_edges(shell)? {
                if EMIT {
                    lookup.visit_edge(buf, edge)?;
                } else {
                    let [start, end] = lookup.edge_ends(edge)?;
                    lookup.vertex_point(start)?;
                    lookup.vertex_point(end)?;
                }
            }
            for &vertex in lookup.free_vertices(shell)? {
                if EMIT {
                    lookup.visit_vertex(buf, vertex)?;
                } else {
                    lookup.vertex_point(vertex)?;
                }
            }
            for &face in lookup.faces(shell)? {
                if EMIT {
                    reach(face);
                }
                let surface = lookup.surface(face)?;
                if EMIT {
                    reach(surface);
                }
                for &loop_ in lookup.loops(face)? {
                    if EMIT {
                        reach(loop_);
                    }
                    for &coedge in lookup.coedges(loop_)? {
                        if EMIT {
                            reach(coedge);
                        }
                        let edge = lookup.coedge_edge(coedge)?;
                        if EMIT {
                            lookup.visit_edge(buf, edge)?;
                            if has_pcurves {
                                if let Some(pcurve) = lookup.pcurve(coedge) {
                                    reach(pcurve);
                                }
                            }
                        } else {
                            let [start, end] = lookup.edge_ends(edge)?;
                            lookup.vertex_point(start)?;
                            lookup.vertex_point(end)?;
                        }
                    }
                }
            }
            if EMIT {
                lookup.finish_shell(buf, &mut reach)?;
            }
        }
    }
    Some(())
}

impl BodyClosureLookup for BodyClosureRows<'_> {
    type Shell = (ShellRanks, ShellRanks);
    fn regions(&self, body: i64) -> Option<&[i64]> {
        self.body_regions.members(body)
    }
    fn shells(&self, region: i64) -> Option<&[i64]> {
        self.region_shells.members(region)
    }
    fn faces(&self, shell: i64) -> Option<&[i64]> {
        self.shell_faces.members(shell)
    }
    fn wire_edges(&self, shell: i64) -> Option<&[i64]> {
        self.shell_wire_edges.members(shell)
    }
    fn free_vertices(&self, shell: i64) -> Option<&[i64]> {
        self.shell_free_vertices.members(shell)
    }
    fn surface(&self, face: i64) -> Option<i64> {
        Some(self.face_surfaces.sole(face)?.carrier)
    }
    fn loops(&self, face: i64) -> Option<&[i64]> {
        self.face_loops.members(face)
    }
    fn coedges(&self, loop_: i64) -> Option<&[i64]> {
        self.loop_coedges.members(loop_)
    }
    fn coedge_edge(&self, coedge: i64) -> Option<i64> {
        Some(self.coedges.sole(coedge)?.edge)
    }
    fn edge_ends(&self, edge: i64) -> Option<[i64; 2]> {
        let row = self.edges.sole(edge)?;
        Some([row.start_vertex, row.end_vertex])
    }
    fn vertex_point(&self, vertex: i64) -> Option<i64> {
        Some(self.vertex_points.sole(vertex)?.carrier)
    }
    fn pcurve(&self, coedge: i64) -> Option<i64> {
        self.coedge_pcurves.sole(coedge)?.carrier
    }
    fn has_pcurves(&self) -> bool {
        !self.coedge_pcurves.is_empty()
    }
    fn start_shell(&self, buf: &mut Self::Shell) {
        buf.0.start_shell();
        buf.1.start_shell();
    }
    fn visit_edge(&self, buf: &mut Self::Shell, edge: i64) -> Option<()> {
        buf.0.visit(self.edges.rank(edge)?);
        Some(())
    }
    fn visit_vertex(&self, buf: &mut Self::Shell, vertex: i64) -> Option<()> {
        buf.1.visit(self.vertex_points.rank(vertex)?);
        Some(())
    }
    fn finish_shell(&self, buf: &mut Self::Shell, reach: &mut impl FnMut(i64)) -> Option<()> {
        let has_curves = !self.edge_curves.is_empty();
        for &rank in &buf.0.ranks {
            let edge = self.edges.at(rank);
            reach(edge.edge);
            for vertex in [edge.start_vertex, edge.end_vertex] {
                buf.1.visit(self.vertex_points.rank(vertex)?);
            }
            if has_curves {
                if let Some(curve) = self
                    .edge_curves
                    .get_at_rank(edge.edge, rank)
                    .and_then(|binding| binding.carrier)
                {
                    reach(curve);
                }
            }
        }
        for &rank in &buf.1.ranks {
            let point = self.vertex_points.at(rank);
            reach(point.entity);
            reach(point.carrier);
        }
        Some(())
    }
}

impl<'t> BodyClosures<'t> {
    pub(super) fn new(topology: &'t AsmHistoricalTopology) -> Self {
        let edges = KeyedRows::indexed(&topology.edge_vertices);
        let vertex_points = KeyedRows::indexed(&topology.vertex_points);
        let shells = (ShellRanks::new(&edges), ShellRanks::new(&vertex_points));
        Self {
            rows: BodyClosureRows {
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
                edges,
                vertex_points,
            },
            shells,
        }
    }

    pub(super) fn walk_completeness(
        &mut self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
    ) -> Option<()> {
        for &body in bodies {
            walk_body_closure::<false, _>(&self.rows, &mut self.shells, body, |_| {})?;
        }
        Some(())
    }

    pub(super) fn walk(
        &mut self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
        mut reach: impl FnMut(i64, i64),
    ) -> Option<()> {
        for &body in bodies {
            walk_body_closure::<true, _>(&self.rows, &mut self.shells, body, |slot| {
                reach(body, slot)
            })?;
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

#[inline]
fn set_kind_bit(kinds: &mut FastMap<i64, u16>, entity: i64, bit: u16) {
    *kinds.entry(entity).or_default() |= bit;
}

#[inline]
fn clear_kind_bit(kinds: &mut FastMap<i64, u16>, entity: i64, bit: u16) {
    if let std::collections::hash_map::Entry::Occupied(mut entry) = kinds.entry(entity) {
        let next = *entry.get() & !bit;
        if next == 0 {
            entry.remove();
        } else {
            *entry.get_mut() = next;
        }
    }
}

fn attach_parent(
    reverse: &mut FastMap<i64, Parents>,
    kinds: &mut FastMap<i64, u16>,
    bit: u16,
    child: i64,
    parent: i64,
) {
    match reverse.entry(child) {
        std::collections::hash_map::Entry::Vacant(slot) => {
            slot.insert(Parents::One(parent));
            set_kind_bit(kinds, child, bit);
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

fn detach_parent(
    reverse: &mut FastMap<i64, Parents>,
    kinds: &mut FastMap<i64, u16>,
    bit: u16,
    child: i64,
    parent: i64,
) {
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
        clear_kind_bit(kinds, child, bit);
    }
}

fn record_undo<V>(undo: &mut Option<&mut FastMap<i64, Option<V>>>, key: i64, old: Option<V>) {
    if let Some(undo) = undo.as_deref_mut() {
        undo.entry(key).or_insert(old);
    }
}

struct ReverseTarget<'a> {
    map: &'a mut FastMap<i64, Parents>,
    kinds: &'a mut FastMap<i64, u16>,
    bit: u16,
}

fn apply_relation_delta(
    forward: &mut FastMap<i64, Vec<i64>>,
    reverse: ReverseTarget<'_>,
    delta: &AsmHistoricalRowDelta<AsmHistoricalRelation>,
    touched_owners: &mut FastSet<i64>,
    touched_members: &mut FastSet<i64>,
    mut undo: Option<&mut FastMap<i64, Option<Vec<i64>>>>,
) {
    let ReverseTarget {
        map: reverse,
        kinds,
        bit,
    } = reverse;
    for &removed in &delta.removed {
        let old = forward.remove(&removed);
        if let Some(old_members) = &old {
            for &member in old_members {
                detach_parent(reverse, kinds, bit, member, removed);
            }
        }
        record_undo(&mut undo, removed, old);
        touched_owners.insert(removed);
    }
    for row in &delta.set {
        let old = forward.insert(row.owner_ref, row.member_refs.clone());
        if let Some(old_members) = &old {
            for &member in old_members {
                detach_parent(reverse, kinds, bit, member, row.owner_ref);
            }
        }
        record_undo(&mut undo, row.owner_ref, old);
        for &member in &row.member_refs {
            attach_parent(reverse, kinds, bit, member, row.owner_ref);
            touched_members.insert(member);
        }
        touched_owners.insert(row.owner_ref);
    }
}

fn apply_scalar_delta<T, F>(
    forward: &mut FastMap<i64, T>,
    reverse: ReverseTarget<'_>,
    delta: &AsmHistoricalRowDelta<AsmHistoricalCarrierBinding>,
    extract: F,
    touched_entities: &mut FastSet<i64>,
    mut undo: Option<&mut FastMap<i64, Option<T>>>,
) where
    F: Fn(&AsmHistoricalCarrierBinding) -> T,
    T: Into<i64> + Copy,
{
    let ReverseTarget {
        map: reverse,
        kinds,
        bit,
    } = reverse;
    for &removed in &delta.removed {
        let old = forward.remove(&removed);
        if let Some(old_val) = old {
            detach_parent(reverse, kinds, bit, old_val.into(), removed);
        }
        record_undo(&mut undo, removed, old);
        touched_entities.insert(removed);
    }
    for row in &delta.set {
        let next = extract(row);
        let old = forward.insert(row.entity, next);
        if let Some(old_val) = old {
            detach_parent(reverse, kinds, bit, old_val.into(), row.entity);
        }
        record_undo(&mut undo, row.entity, old);
        attach_parent(reverse, kinds, bit, next.into(), row.entity);
        touched_entities.insert(row.entity);
    }
}

fn apply_optional_carrier_delta(
    forward: &mut FastMap<i64, Option<i64>>,
    reverse: ReverseTarget<'_>,
    delta: &AsmHistoricalRowDelta<AsmHistoricalOptionalCarrierBinding>,
    mut undo: Option<&mut FastMap<i64, Option<i64>>>,
) {
    let ReverseTarget {
        map: reverse,
        kinds,
        bit,
    } = reverse;
    for &removed in &delta.removed {
        let old = forward.remove(&removed);
        if let Some(Some(old_val)) = old {
            detach_parent(reverse, kinds, bit, old_val, removed);
        }
        record_undo(&mut undo, removed, old.flatten());
    }
    for row in &delta.set {
        let old = forward.insert(row.entity, row.carrier);
        if let Some(Some(old_val)) = old {
            detach_parent(reverse, kinds, bit, old_val, row.entity);
        }
        record_undo(&mut undo, row.entity, old.flatten());
        if let Some(carrier) = row.carrier {
            attach_parent(reverse, kinds, bit, carrier, row.entity);
        }
    }
}

#[derive(Default)]
pub(super) struct ClosureUndo {
    body_regions: FastMap<i64, Option<Vec<i64>>>,
    region_shells: FastMap<i64, Option<Vec<i64>>>,
    shell_faces: FastMap<i64, Option<Vec<i64>>>,
    shell_wire_edges: FastMap<i64, Option<Vec<i64>>>,
    shell_free_vertices: FastMap<i64, Option<Vec<i64>>>,
    face_loops: FastMap<i64, Option<Vec<i64>>>,
    loop_coedges: FastMap<i64, Option<Vec<i64>>>,
    coedges: FastMap<i64, Option<i64>>,
    edges: FastMap<i64, Option<[i64; 2]>>,
    face_surfaces: FastMap<i64, Option<i64>>,
    edge_curves: FastMap<i64, Option<i64>>,
    coedge_pcurves: FastMap<i64, Option<i64>>,
    vertex_points: FastMap<i64, Option<i64>>,
}

fn get_with_undo<'a, V>(
    current: &'a FastMap<i64, V>,
    undo: &'a FastMap<i64, Option<V>>,
    key: i64,
) -> Option<&'a V> {
    if let Some(old) = undo.get(&key) {
        old.as_ref()
    } else {
        current.get(&key)
    }
}

#[derive(Default)]
pub(super) struct TopologyForwardMaps {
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
}

impl TopologyForwardMaps {
    fn with_capacity_for(topology: &AsmHistoricalTopology) -> Self {
        fn map<V>(cap: usize) -> FastMap<i64, V> {
            FastMap::with_capacity_and_hasher(cap, std::hash::BuildHasherDefault::default())
        }
        Self {
            body_regions: map(topology.body_regions.len()),
            region_shells: map(topology.region_shells.len()),
            shell_faces: map(topology.shell_faces.len()),
            shell_wire_edges: map(topology.shell_wire_edges.len()),
            shell_free_vertices: map(topology.shell_free_vertices.len()),
            face_loops: map(topology.face_loops.len()),
            loop_coedges: map(topology.loop_coedges.len()),
            coedges: map(topology.coedge_topology.len()),
            edges: map(topology.edge_vertices.len()),
            face_surfaces: map(topology.face_surfaces.len()),
            edge_curves: map(topology.edge_curves.len()),
            coedge_pcurves: map(topology.coedge_pcurves.len()),
            vertex_points: map(topology.vertex_points.len()),
        }
    }

    fn seed_core(&mut self, topology: &AsmHistoricalTopology) {
        let seed_rel =
            |rows: &cadmpeg_f3d_native::history_records::SharedVec<AsmHistoricalRelation>,
             fw: &mut FastMap<i64, Vec<i64>>| {
                for row in rows {
                    fw.insert(row.owner_ref, row.member_refs.clone());
                }
            };
        seed_rel(&topology.body_regions, &mut self.body_regions);
        seed_rel(&topology.region_shells, &mut self.region_shells);
        seed_rel(&topology.shell_faces, &mut self.shell_faces);
        seed_rel(&topology.shell_wire_edges, &mut self.shell_wire_edges);
        seed_rel(&topology.shell_free_vertices, &mut self.shell_free_vertices);
        seed_rel(&topology.face_loops, &mut self.face_loops);
        seed_rel(&topology.loop_coedges, &mut self.loop_coedges);
        for row in &topology.coedge_topology {
            self.coedges.insert(row.coedge, row.edge);
        }
        for row in &topology.edge_vertices {
            self.edges
                .insert(row.edge, [row.start_vertex, row.end_vertex]);
        }
        for row in &topology.face_surfaces {
            self.face_surfaces.insert(row.entity, row.carrier);
        }
        for row in &topology.vertex_points {
            self.vertex_points.insert(row.entity, row.carrier);
        }
    }

    fn seed_optional_carriers(&mut self, topology: &AsmHistoricalTopology) {
        for row in &topology.edge_curves {
            self.edge_curves.insert(row.entity, row.carrier);
        }
        for row in &topology.coedge_pcurves {
            self.coedge_pcurves.insert(row.entity, row.carrier);
        }
    }

    fn is_forward_complete(
        &self,
        bodies: &cadmpeg_f3d_native::history_records::PagedSlots,
    ) -> bool {
        let lookup = MapClosureLookup::new(self, None);
        let mut buf = (Vec::new(), Vec::new());
        bodies
            .iter()
            .all(|&body| walk_body_closure::<false, _>(&lookup, &mut buf, body, |_| {}).is_some())
    }

    pub(super) fn body_closure_with_undo(
        &self,
        undo: Option<&ClosureUndo>,
        topology: &AsmHistoricalTopology,
        body: i64,
    ) -> Option<Vec<i64>> {
        let mut slots = Vec::new();
        if !topology.bodies.contains(&body) {
            return Some(slots);
        }
        let lookup = MapClosureLookup::new(self, undo);
        let mut buf = (Vec::new(), Vec::new());
        walk_body_closure::<true, _>(&lookup, &mut buf, body, |slot| slots.push(slot))?;
        slots.sort_unstable();
        slots.dedup();
        Some(slots)
    }
}

struct MapClosureLookup<'a> {
    maps: &'a TopologyForwardMaps,
    undo: Option<&'a ClosureUndo>,
}

impl<'a> MapClosureLookup<'a> {
    fn new(maps: &'a TopologyForwardMaps, undo: Option<&'a ClosureUndo>) -> Self {
        Self { maps, undo }
    }

    fn rel(
        &self,
        current: &'a FastMap<i64, Vec<i64>>,
        u: Option<&'a FastMap<i64, Option<Vec<i64>>>>,
        key: i64,
    ) -> Option<&'a [i64]> {
        u.map_or_else(|| current.get(&key), |u| get_with_undo(current, u, key))
            .map(Vec::as_slice)
    }

    fn val(
        &self,
        current: &FastMap<i64, i64>,
        u: Option<&FastMap<i64, Option<i64>>>,
        key: i64,
    ) -> Option<i64> {
        u.map_or_else(|| current.get(&key), |u| get_with_undo(current, u, key))
            .copied()
    }

    fn opt(
        &self,
        current: &FastMap<i64, Option<i64>>,
        u: Option<&FastMap<i64, Option<i64>>>,
        key: i64,
    ) -> Option<i64> {
        if let Some(old) = u.and_then(|u| u.get(&key)) {
            *old
        } else {
            current.get(&key).copied().flatten()
        }
    }
}

impl BodyClosureLookup for MapClosureLookup<'_> {
    type Shell = (Vec<i64>, Vec<i64>);
    fn regions(&self, body: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.body_regions,
            self.undo.map(|u| &u.body_regions),
            body,
        )
    }
    fn shells(&self, region: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.region_shells,
            self.undo.map(|u| &u.region_shells),
            region,
        )
    }
    fn faces(&self, shell: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.shell_faces,
            self.undo.map(|u| &u.shell_faces),
            shell,
        )
    }
    fn wire_edges(&self, shell: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.shell_wire_edges,
            self.undo.map(|u| &u.shell_wire_edges),
            shell,
        )
    }
    fn free_vertices(&self, shell: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.shell_free_vertices,
            self.undo.map(|u| &u.shell_free_vertices),
            shell,
        )
    }
    fn surface(&self, face: i64) -> Option<i64> {
        self.val(
            &self.maps.face_surfaces,
            self.undo.map(|u| &u.face_surfaces),
            face,
        )
    }
    fn loops(&self, face: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.face_loops,
            self.undo.map(|u| &u.face_loops),
            face,
        )
    }
    fn coedges(&self, loop_: i64) -> Option<&[i64]> {
        self.rel(
            &self.maps.loop_coedges,
            self.undo.map(|u| &u.loop_coedges),
            loop_,
        )
    }
    fn coedge_edge(&self, coedge: i64) -> Option<i64> {
        self.val(&self.maps.coedges, self.undo.map(|u| &u.coedges), coedge)
    }
    fn edge_ends(&self, edge: i64) -> Option<[i64; 2]> {
        self.undo
            .map_or_else(
                || self.maps.edges.get(&edge),
                |u| get_with_undo(&self.maps.edges, &u.edges, edge),
            )
            .copied()
    }
    fn vertex_point(&self, vertex: i64) -> Option<i64> {
        self.val(
            &self.maps.vertex_points,
            self.undo.map(|u| &u.vertex_points),
            vertex,
        )
    }
    fn pcurve(&self, coedge: i64) -> Option<i64> {
        self.opt(
            &self.maps.coedge_pcurves,
            self.undo.map(|u| &u.coedge_pcurves),
            coedge,
        )
    }
    fn has_pcurves(&self) -> bool {
        true
    }
    fn start_shell(&self, buf: &mut Self::Shell) {
        buf.0.clear();
        buf.1.clear();
    }
    fn visit_edge(&self, buf: &mut Self::Shell, edge: i64) -> Option<()> {
        self.edge_ends(edge)?;
        buf.0.push(edge);
        Some(())
    }
    fn visit_vertex(&self, buf: &mut Self::Shell, vertex: i64) -> Option<()> {
        self.vertex_point(vertex)?;
        buf.1.push(vertex);
        Some(())
    }
    fn finish_shell(&self, buf: &mut Self::Shell, reach: &mut impl FnMut(i64)) -> Option<()> {
        buf.0.sort_unstable();
        buf.0.dedup();
        for &e in &buf.0 {
            reach(e);
            let [start, end] = self.edge_ends(e)?;
            self.vertex_point(start)?;
            self.vertex_point(end)?;
            buf.1.push(start);
            buf.1.push(end);
            if let Some(curve) =
                self.opt(&self.maps.edge_curves, self.undo.map(|u| &u.edge_curves), e)
            {
                reach(curve);
            }
        }
        buf.1.sort_unstable();
        buf.1.dedup();
        for &v in &buf.1 {
            reach(v);
            reach(self.vertex_point(v)?);
        }
        Some(())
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
        if let Some((at, mut closures)) = self.0.take() {
            if Some(at) == previous {
                closures.advance(transition, topology, false);
                self.0 = Some((index, closures));
            }
        }
    }

    pub(super) fn pass_with_undo(
        &mut self,
        previous: Option<usize>,
        index: usize,
        transition: &AsmHistoricalTransition,
        topology: &AsmHistoricalTopology,
    ) -> Option<ClosureUndo> {
        let (at, mut closures) = self.0.take()?;
        if Some(at) != previous {
            return None;
        }
        let undo = closures.advance(transition, topology, true);
        self.0 = Some((index, closures));
        undo
    }

    pub(super) fn held(&self, index: usize) -> Option<&EntityBodyCache> {
        self.0
            .as_ref()
            .filter(|(at, _)| *at == index)
            .map(|(_, closures)| closures)
    }

    pub(super) fn held_forward(&self, index: usize) -> Option<&TopologyForwardMaps> {
        self.held(index)
            .filter(|closures| closures.complete)
            .map(|closures| &closures.forward)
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

const K_BODY: u16 = 1 << 0;
const K_REGION: u16 = 1 << 1;
const K_SHELL: u16 = 1 << 2;
const K_FACE: u16 = 1 << 3;
const K_LOOP: u16 = 1 << 4;
const K_COEDGE: u16 = 1 << 5;
const K_EDGE_SHELL: u16 = 1 << 6;
const K_EDGE_COEDGE: u16 = 1 << 7;
const K_VERTEX_SHELL: u16 = 1 << 8;
const K_VERTEX_EDGE: u16 = 1 << 9;
const K_SURFACE: u16 = 1 << 10;
const K_CURVE: u16 = 1 << 11;
const K_PCURVE: u16 = 1 << 12;
const K_POINT: u16 = 1 << 13;

pub(super) struct EntityBodyCache {
    bodies: FastSet<i64>,
    forward: TopologyForwardMaps,
    kind_by_entity: FastMap<i64, u16>,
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

#[derive(Clone, Copy)]
enum OwnerKind {
    Region,
    Shell,
    Face,
    Loop,
    Coedge,
    Edge,
    Vertex,
}

impl EntityBodyCache {
    pub(super) fn from_topology(topology: &AsmHistoricalTopology) -> Self {
        let mut forward = TopologyForwardMaps::with_capacity_for(topology);
        forward.seed_core(topology);
        let bodies: FastSet<i64> = topology.bodies.iter().copied().collect();
        let mut cache = Self {
            bodies,
            forward,
            kind_by_entity: FastMap::default(),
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
        if !cache.forward.is_forward_complete(&topology.bodies) {
            return cache;
        }
        cache.complete = true;
        let kind_cap = topology
            .bodies
            .len()
            .checked_add(topology.regions.len())
            .and_then(|n| n.checked_add(topology.shells.len()))
            .and_then(|n| n.checked_add(topology.faces.len()))
            .and_then(|n| n.checked_add(topology.loops.len()))
            .and_then(|n| n.checked_add(topology.coedges.len()))
            .and_then(|n| n.checked_add(topology.edges.len()))
            .and_then(|n| n.checked_add(topology.vertices.len()))
            .and_then(|n| n.checked_add(topology.surfaces.len()))
            .and_then(|n| n.checked_add(topology.curves.len()))
            .and_then(|n| n.checked_add(topology.pcurves.len()))
            .and_then(|n| n.checked_add(topology.points.len()))
            .unwrap_or(0);
        cache.kind_by_entity.reserve(kind_cap);
        for &body in &cache.bodies {
            set_kind_bit(&mut cache.kind_by_entity, body, K_BODY);
        }
        let seed_rev = |fw: &FastMap<i64, Vec<i64>>,
                        rev: &mut FastMap<i64, Parents>,
                        kinds: &mut FastMap<i64, u16>,
                        bit: u16,
                        hint: usize| {
            rev.reserve(hint);
            for (&owner, members) in fw {
                for &member in members {
                    attach_parent(rev, kinds, bit, member, owner);
                }
            }
        };
        seed_rev(
            &cache.forward.body_regions,
            &mut cache.region_to_bodies,
            &mut cache.kind_by_entity,
            K_REGION,
            topology.regions.len(),
        );
        seed_rev(
            &cache.forward.region_shells,
            &mut cache.shell_to_regions,
            &mut cache.kind_by_entity,
            K_SHELL,
            topology.shells.len(),
        );
        seed_rev(
            &cache.forward.shell_faces,
            &mut cache.face_to_shells,
            &mut cache.kind_by_entity,
            K_FACE,
            topology.faces.len(),
        );
        seed_rev(
            &cache.forward.shell_wire_edges,
            &mut cache.edge_to_shells,
            &mut cache.kind_by_entity,
            K_EDGE_SHELL,
            0,
        );
        seed_rev(
            &cache.forward.shell_free_vertices,
            &mut cache.vertex_to_shells,
            &mut cache.kind_by_entity,
            K_VERTEX_SHELL,
            0,
        );
        seed_rev(
            &cache.forward.face_loops,
            &mut cache.loop_to_faces,
            &mut cache.kind_by_entity,
            K_LOOP,
            topology.loops.len(),
        );
        seed_rev(
            &cache.forward.loop_coedges,
            &mut cache.coedge_to_loops,
            &mut cache.kind_by_entity,
            K_COEDGE,
            topology.coedges.len(),
        );
        cache.edge_to_coedges.reserve(topology.edges.len());
        for (&coedge, &edge) in &cache.forward.coedges {
            attach_parent(
                &mut cache.edge_to_coedges,
                &mut cache.kind_by_entity,
                K_EDGE_COEDGE,
                edge,
                coedge,
            );
        }
        cache.vertex_to_edges.reserve(topology.vertices.len());
        for (&edge, &[start, end]) in &cache.forward.edges {
            attach_parent(
                &mut cache.vertex_to_edges,
                &mut cache.kind_by_entity,
                K_VERTEX_EDGE,
                start,
                edge,
            );
            attach_parent(
                &mut cache.vertex_to_edges,
                &mut cache.kind_by_entity,
                K_VERTEX_EDGE,
                end,
                edge,
            );
        }
        cache.surface_to_faces.reserve(topology.surfaces.len());
        for (&entity, &carrier) in &cache.forward.face_surfaces {
            attach_parent(
                &mut cache.surface_to_faces,
                &mut cache.kind_by_entity,
                K_SURFACE,
                carrier,
                entity,
            );
        }
        cache.forward.seed_optional_carriers(topology);
        cache.curve_to_edges.reserve(topology.curves.len());
        for (&entity, &carrier) in &cache.forward.edge_curves {
            if let Some(carrier) = carrier {
                attach_parent(
                    &mut cache.curve_to_edges,
                    &mut cache.kind_by_entity,
                    K_CURVE,
                    carrier,
                    entity,
                );
            }
        }
        cache.pcurve_to_coedges.reserve(topology.pcurves.len());
        for (&entity, &carrier) in &cache.forward.coedge_pcurves {
            if let Some(carrier) = carrier {
                attach_parent(
                    &mut cache.pcurve_to_coedges,
                    &mut cache.kind_by_entity,
                    K_PCURVE,
                    carrier,
                    entity,
                );
            }
        }
        cache.point_to_vertices.reserve(topology.points.len());
        for (&entity, &carrier) in &cache.forward.vertex_points {
            attach_parent(
                &mut cache.point_to_vertices,
                &mut cache.kind_by_entity,
                K_POINT,
                carrier,
                entity,
            );
        }
        cache
    }

    fn advance(
        &mut self,
        transition: &AsmHistoricalTransition,
        topology: &AsmHistoricalTopology,
        record_undo: bool,
    ) -> Option<ClosureUndo> {
        if !self.complete {
            *self = Self::from_topology(topology);
            return None;
        }
        let mut undo = record_undo.then(ClosureUndo::default);
        let mut touched_bodies = FastSet::default();
        for &deleted in &transition.topology.bodies.deleted {
            if self.bodies.remove(&deleted) {
                clear_kind_bit(&mut self.kind_by_entity, deleted, K_BODY);
            }
        }
        for &inserted in &transition.topology.bodies.inserted {
            if self.bodies.insert(inserted) {
                set_kind_bit(&mut self.kind_by_entity, inserted, K_BODY);
            }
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
            &mut self.forward.body_regions,
            ReverseTarget {
                map: &mut self.region_to_bodies,
                kinds: &mut self.kind_by_entity,
                bit: K_REGION,
            },
            &rows.body_regions,
            &mut touched_bodies,
            &mut touched_regions,
            undo.as_mut().map(|u| &mut u.body_regions),
        );
        apply_relation_delta(
            &mut self.forward.region_shells,
            ReverseTarget {
                map: &mut self.shell_to_regions,
                kinds: &mut self.kind_by_entity,
                bit: K_SHELL,
            },
            &rows.region_shells,
            &mut touched_regions,
            &mut touched_shells,
            undo.as_mut().map(|u| &mut u.region_shells),
        );
        apply_relation_delta(
            &mut self.forward.shell_faces,
            ReverseTarget {
                map: &mut self.face_to_shells,
                kinds: &mut self.kind_by_entity,
                bit: K_FACE,
            },
            &rows.shell_faces,
            &mut touched_shells,
            &mut touched_faces,
            undo.as_mut().map(|u| &mut u.shell_faces),
        );
        apply_relation_delta(
            &mut self.forward.shell_wire_edges,
            ReverseTarget {
                map: &mut self.edge_to_shells,
                kinds: &mut self.kind_by_entity,
                bit: K_EDGE_SHELL,
            },
            &rows.shell_wire_edges,
            &mut touched_shells,
            &mut touched_edges,
            undo.as_mut().map(|u| &mut u.shell_wire_edges),
        );
        apply_relation_delta(
            &mut self.forward.shell_free_vertices,
            ReverseTarget {
                map: &mut self.vertex_to_shells,
                kinds: &mut self.kind_by_entity,
                bit: K_VERTEX_SHELL,
            },
            &rows.shell_free_vertices,
            &mut touched_shells,
            &mut touched_vertices,
            undo.as_mut().map(|u| &mut u.shell_free_vertices),
        );
        apply_relation_delta(
            &mut self.forward.face_loops,
            ReverseTarget {
                map: &mut self.loop_to_faces,
                kinds: &mut self.kind_by_entity,
                bit: K_LOOP,
            },
            &rows.face_loops,
            &mut touched_faces,
            &mut touched_loops,
            undo.as_mut().map(|u| &mut u.face_loops),
        );
        apply_relation_delta(
            &mut self.forward.loop_coedges,
            ReverseTarget {
                map: &mut self.coedge_to_loops,
                kinds: &mut self.kind_by_entity,
                bit: K_COEDGE,
            },
            &rows.loop_coedges,
            &mut touched_loops,
            &mut touched_coedges,
            undo.as_mut().map(|u| &mut u.loop_coedges),
        );

        for &removed in &rows.coedge_topology.removed {
            let old = self.forward.coedges.remove(&removed);
            if let Some(old_edge) = old {
                detach_parent(
                    &mut self.edge_to_coedges,
                    &mut self.kind_by_entity,
                    K_EDGE_COEDGE,
                    old_edge,
                    removed,
                );
            }
            if let Some(u) = undo.as_mut() {
                u.coedges.entry(removed).or_insert(old);
            }
            touched_coedges.insert(removed);
        }
        for row in &rows.coedge_topology.set {
            let old = self.forward.coedges.insert(row.coedge, row.edge);
            if let Some(old_edge) = old {
                detach_parent(
                    &mut self.edge_to_coedges,
                    &mut self.kind_by_entity,
                    K_EDGE_COEDGE,
                    old_edge,
                    row.coedge,
                );
            }
            if let Some(u) = undo.as_mut() {
                u.coedges.entry(row.coedge).or_insert(old);
            }
            attach_parent(
                &mut self.edge_to_coedges,
                &mut self.kind_by_entity,
                K_EDGE_COEDGE,
                row.edge,
                row.coedge,
            );
            touched_coedges.insert(row.coedge);
            touched_edges.insert(row.edge);
        }

        for &removed in &rows.edge_vertices.removed {
            let old = self.forward.edges.remove(&removed);
            if let Some([s, e]) = old {
                detach_parent(
                    &mut self.vertex_to_edges,
                    &mut self.kind_by_entity,
                    K_VERTEX_EDGE,
                    s,
                    removed,
                );
                detach_parent(
                    &mut self.vertex_to_edges,
                    &mut self.kind_by_entity,
                    K_VERTEX_EDGE,
                    e,
                    removed,
                );
            }
            if let Some(u) = undo.as_mut() {
                u.edges.entry(removed).or_insert(old);
            }
            touched_edges.insert(removed);
        }
        for row in &rows.edge_vertices.set {
            let next = [row.start_vertex, row.end_vertex];
            let old = self.forward.edges.insert(row.edge, next);
            if let Some([s, e]) = old {
                detach_parent(
                    &mut self.vertex_to_edges,
                    &mut self.kind_by_entity,
                    K_VERTEX_EDGE,
                    s,
                    row.edge,
                );
                detach_parent(
                    &mut self.vertex_to_edges,
                    &mut self.kind_by_entity,
                    K_VERTEX_EDGE,
                    e,
                    row.edge,
                );
            }
            if let Some(u) = undo.as_mut() {
                u.edges.entry(row.edge).or_insert(old);
            }
            attach_parent(
                &mut self.vertex_to_edges,
                &mut self.kind_by_entity,
                K_VERTEX_EDGE,
                row.start_vertex,
                row.edge,
            );
            attach_parent(
                &mut self.vertex_to_edges,
                &mut self.kind_by_entity,
                K_VERTEX_EDGE,
                row.end_vertex,
                row.edge,
            );
            touched_edges.insert(row.edge);
            touched_vertices.insert(row.start_vertex);
            touched_vertices.insert(row.end_vertex);
        }

        apply_scalar_delta(
            &mut self.forward.face_surfaces,
            ReverseTarget {
                map: &mut self.surface_to_faces,
                kinds: &mut self.kind_by_entity,
                bit: K_SURFACE,
            },
            &rows.face_surfaces,
            |row| row.carrier,
            &mut touched_faces,
            undo.as_mut().map(|u| &mut u.face_surfaces),
        );
        apply_optional_carrier_delta(
            &mut self.forward.edge_curves,
            ReverseTarget {
                map: &mut self.curve_to_edges,
                kinds: &mut self.kind_by_entity,
                bit: K_CURVE,
            },
            &rows.edge_curves,
            undo.as_mut().map(|u| &mut u.edge_curves),
        );
        apply_optional_carrier_delta(
            &mut self.forward.coedge_pcurves,
            ReverseTarget {
                map: &mut self.pcurve_to_coedges,
                kinds: &mut self.kind_by_entity,
                bit: K_PCURVE,
            },
            &rows.coedge_pcurves,
            undo.as_mut().map(|u| &mut u.coedge_pcurves),
        );
        apply_scalar_delta(
            &mut self.forward.vertex_points,
            ReverseTarget {
                map: &mut self.point_to_vertices,
                kinds: &mut self.kind_by_entity,
                bit: K_POINT,
            },
            &rows.vertex_points,
            |row| row.carrier,
            &mut touched_vertices,
            undo.as_mut().map(|u| &mut u.vertex_points),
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
            return None;
        }
        undo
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
        let reaches = |kind, slot| self.visit_body_owners(kind, slot, &mut |_| true);
        if bodies
            .iter()
            .any(|b| self.bodies.contains(b) && !self.forward.body_regions.contains_key(b))
        {
            return false;
        }
        if regions
            .iter()
            .any(|&r| reaches(OwnerKind::Region, r) && !self.forward.region_shells.contains_key(&r))
        {
            return false;
        }
        if shells.iter().any(|&s| {
            reaches(OwnerKind::Shell, s)
                && (!self.forward.shell_faces.contains_key(&s)
                    || !self.forward.shell_wire_edges.contains_key(&s)
                    || !self.forward.shell_free_vertices.contains_key(&s))
        }) {
            return false;
        }
        if faces.iter().any(|&f| {
            reaches(OwnerKind::Face, f)
                && (!self.forward.face_surfaces.contains_key(&f)
                    || !self.forward.face_loops.contains_key(&f))
        }) {
            return false;
        }
        if loops
            .iter()
            .any(|&l| reaches(OwnerKind::Loop, l) && !self.forward.loop_coedges.contains_key(&l))
        {
            return false;
        }
        if coedges
            .iter()
            .any(|&c| reaches(OwnerKind::Coedge, c) && !self.forward.coedges.contains_key(&c))
        {
            return false;
        }
        if edges
            .iter()
            .any(|&e| reaches(OwnerKind::Edge, e) && !self.forward.edges.contains_key(&e))
        {
            return false;
        }
        if vertices
            .iter()
            .any(|&v| reaches(OwnerKind::Vertex, v) && !self.forward.vertex_points.contains_key(&v))
        {
            return false;
        }
        true
    }

    fn visit_body_owners(
        &self,
        start_kind: OwnerKind,
        start_entity: i64,
        mut on_body: impl FnMut(i64) -> bool,
    ) -> bool {
        const INLINE_CAP: usize = 16;
        let mut inline: [(OwnerKind, i64); INLINE_CAP] = [(start_kind, start_entity); INLINE_CAP];
        let mut inline_len = 1_usize;
        let mut spill: Vec<(OwnerKind, i64)> = Vec::new();
        let push_parents = |map: &FastMap<i64, Parents>,
                            entity: i64,
                            next_kind: OwnerKind,
                            inline: &mut [(OwnerKind, i64); INLINE_CAP],
                            inline_len: &mut usize,
                            spill: &mut Vec<(OwnerKind, i64)>| {
            if let Some(parents) = map.get(&entity) {
                for &p in parents.as_slice() {
                    if let Some(slot) = inline.get_mut(*inline_len) {
                        *slot = (next_kind, p);
                        if let Some(next) = inline_len.checked_add(1) {
                            *inline_len = next;
                        }
                    } else {
                        spill.push((next_kind, p));
                    }
                }
            }
        };
        while let Some((kind, entity)) = if let Some(item) = spill.pop() {
            Some(item)
        } else if let Some(next) = inline_len.checked_sub(1) {
            inline_len = next;
            Some(inline[next])
        } else {
            None
        } {
            match kind {
                OwnerKind::Region => {
                    if let Some(owners) = self.region_to_bodies.get(&entity) {
                        for &b in owners.as_slice() {
                            if self.bodies.contains(&b) && on_body(b) {
                                return true;
                            }
                        }
                    }
                }
                OwnerKind::Shell => {
                    push_parents(
                        &self.shell_to_regions,
                        entity,
                        OwnerKind::Region,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                }
                OwnerKind::Face => {
                    push_parents(
                        &self.face_to_shells,
                        entity,
                        OwnerKind::Shell,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                }
                OwnerKind::Loop => {
                    push_parents(
                        &self.loop_to_faces,
                        entity,
                        OwnerKind::Face,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                }
                OwnerKind::Coedge => {
                    push_parents(
                        &self.coedge_to_loops,
                        entity,
                        OwnerKind::Loop,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                }
                OwnerKind::Edge => {
                    push_parents(
                        &self.edge_to_shells,
                        entity,
                        OwnerKind::Shell,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                    push_parents(
                        &self.edge_to_coedges,
                        entity,
                        OwnerKind::Coedge,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                }
                OwnerKind::Vertex => {
                    push_parents(
                        &self.vertex_to_shells,
                        entity,
                        OwnerKind::Shell,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                    push_parents(
                        &self.vertex_to_edges,
                        entity,
                        OwnerKind::Edge,
                        &mut inline,
                        &mut inline_len,
                        &mut spill,
                    );
                }
            }
        }
        false
    }

    pub(super) fn bodies_touching(&self, queries: &[&[i64]]) -> Option<Vec<Vec<i64>>> {
        if !self.complete {
            return None;
        }
        let mut results = Vec::with_capacity(queries.len());
        for query in queries {
            let mut touched = Vec::new();
            let mut push = |body: i64| {
                touched.push(body);
                false
            };
            for &entity in *query {
                let Some(&mask) = self.kind_by_entity.get(&entity) else {
                    continue;
                };
                if mask & K_BODY != 0 {
                    push(entity);
                }
                if mask & K_REGION != 0 {
                    self.visit_body_owners(OwnerKind::Region, entity, &mut push);
                }
                if mask & K_SHELL != 0 {
                    self.visit_body_owners(OwnerKind::Shell, entity, &mut push);
                }
                if mask & K_FACE != 0 {
                    self.visit_body_owners(OwnerKind::Face, entity, &mut push);
                }
                if mask & K_LOOP != 0 {
                    self.visit_body_owners(OwnerKind::Loop, entity, &mut push);
                }
                if mask & K_COEDGE != 0 {
                    self.visit_body_owners(OwnerKind::Coedge, entity, &mut push);
                }
                if mask & K_EDGE_SHELL != 0 {
                    if let Some(parents) = self.edge_to_shells.get(&entity) {
                        for &parent in parents.as_slice() {
                            self.visit_body_owners(OwnerKind::Shell, parent, &mut push);
                        }
                    }
                }
                if mask & K_EDGE_COEDGE != 0 {
                    if let Some(parents) = self.edge_to_coedges.get(&entity) {
                        for &parent in parents.as_slice() {
                            self.visit_body_owners(OwnerKind::Coedge, parent, &mut push);
                        }
                    }
                }
                if mask & K_VERTEX_SHELL != 0 {
                    if let Some(parents) = self.vertex_to_shells.get(&entity) {
                        for &parent in parents.as_slice() {
                            self.visit_body_owners(OwnerKind::Shell, parent, &mut push);
                        }
                    }
                }
                if mask & K_VERTEX_EDGE != 0 {
                    if let Some(parents) = self.vertex_to_edges.get(&entity) {
                        for &parent in parents.as_slice() {
                            self.visit_body_owners(OwnerKind::Edge, parent, &mut push);
                        }
                    }
                }
                if mask & K_SURFACE != 0 {
                    if let Some(children) = self.surface_to_faces.get(&entity) {
                        for &child in children.as_slice() {
                            self.visit_body_owners(OwnerKind::Face, child, &mut push);
                        }
                    }
                }
                if mask & K_CURVE != 0 {
                    if let Some(children) = self.curve_to_edges.get(&entity) {
                        for &child in children.as_slice() {
                            self.visit_body_owners(OwnerKind::Edge, child, &mut push);
                        }
                    }
                }
                if mask & K_PCURVE != 0 {
                    if let Some(children) = self.pcurve_to_coedges.get(&entity) {
                        for &child in children.as_slice() {
                            self.visit_body_owners(OwnerKind::Coedge, child, &mut push);
                        }
                    }
                }
                if mask & K_POINT != 0 {
                    if let Some(children) = self.point_to_vertices.get(&entity) {
                        for &child in children.as_slice() {
                            self.visit_body_owners(OwnerKind::Vertex, child, &mut push);
                        }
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
                cache.advance(state.transition.as_ref().unwrap(), &topo, false);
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
