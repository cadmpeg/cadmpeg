// SPDX-License-Identifier: Apache-2.0
//! Radial-ring, child-list, wire ownership and shell connectivity checks.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_core::CodecError;

use crate::document::CadIr;
use crate::geometry::SurfaceGeometry;
use crate::index::identities::BorrowedIdentities;
use crate::index::{FastBuildHasher, ModelIndex, StandardIndex};
use crate::report::{
    check::{Check, Finding},
    Severity,
};
use crate::topology::RegionUnstated;
use crate::validate::{record_finding, record_related_finding};

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;

const STATUS_UNCLASSIFIED: u8 = 0;
const STATUS_DOES_NOT_CLOSE: u8 = 1;
const STATUS_CROSSES_EDGE: u8 = 2;
const STATUS_CLOSED_OTHER: u8 = 3;
const STATUS_CLOSED_TWO: u8 = 4;

const PARALLEL_THRESHOLD: usize = 8192;

fn run_indexed_chunks<T: Send>(
    total: usize,
    chunk_size: usize,
    workers: usize,
    f: impl Fn(usize, usize) -> T + Sync,
) -> Vec<T> {
    let chunk_count = total.div_ceil(chunk_size);
    if chunk_count <= 1 || workers <= 1 {
        return vec![f(0, total)];
    }
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<Option<T>>> = Mutex::new((0..chunk_count).map(|_| None).collect());
    let helper = || loop {
        let idx = next.fetch_add(1, Ordering::Relaxed);
        if idx >= chunk_count {
            break;
        }
        let start = idx * chunk_size;
        let end = (start + chunk_size).min(total);
        let value = f(start, end);
        out.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)[idx] = Some(value);
    };
    cadmpeg_core::parallelism::join_pool(workers.min(chunk_count) - 1, &helper, helper);
    out.into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .into_iter()
        .flatten()
        .collect()
}

/// Each coedge is in a ring of coedges of its edge that closes, and the two of
/// a ring of two have opposite senses. A ring whose coedge is in a shell that
/// is marked or holds a partial face may not state each use of its edge, so
/// the senses are not checked.
pub(in crate::validate) fn check_coedge_pairing(
    ir: &CadIr,
    findings: &mut Vec<Finding>,
) -> Result<(), CodecError> {
    let coedges = &ir.geometry.coedges;
    let n = coedges.len();
    if n == 0 {
        return Ok(());
    }
    let workers = cadmpeg_core::parallelism();
    let mut by_id: FastMap<&str, u32> =
        HashMap::with_capacity_and_hasher(n, FastBuildHasher::default());
    for (idx, coedge) in coedges.iter().enumerate() {
        let idx_u32 = u32::try_from(idx)
            .map_err(|_| CodecError::malformed("coedge count exceeds dense index capacity"))?;
        by_id.insert(coedge.id.as_str(), idx_u32);
    }
    let partial_shells: FastSet<&str> = ir
        .geometry
        .shells
        .iter()
        .filter(|shell| shell.unstated.is_some())
        .map(|shell| shell.id.as_str())
        .chain(
            ir.geometry
                .faces
                .iter()
                .filter(|face| face.loops.is_partial())
                .map(|face| face.shell.as_str()),
        )
        .collect();
    let partial_loops: FastSet<&str> = if partial_shells.is_empty() {
        FastSet::default()
    } else {
        let partial_faces: FastSet<&str> = ir
            .geometry
            .faces
            .iter()
            .filter(|face| partial_shells.contains(face.shell.as_str()))
            .map(|face| face.id.as_str())
            .collect();
        if partial_faces.is_empty() {
            FastSet::default()
        } else {
            ir.geometry
                .loops
                .iter()
                .filter(|loop_| partial_faces.contains(loop_.face.as_str()))
                .map(|loop_| loop_.id.as_str())
                .collect()
        }
    };
    let (radial_next, same_edge): (Vec<u32>, Vec<bool>) = if n >= PARALLEL_THRESHOLD && workers > 1
    {
        let chunks = run_indexed_chunks(n, 4096, workers, |start, end| {
            let mut nexts = Vec::with_capacity(end - start);
            let mut same = Vec::with_capacity(end - start);
            for coedge in &coedges[start..end] {
                match by_id.get(coedge.radial_next.as_str()).copied() {
                    Some(next_idx) => {
                        let next_coedge = &coedges[index_from_u32(next_idx)];
                        nexts.push(next_idx);
                        same.push(next_coedge.edge == coedge.edge);
                    }
                    None => {
                        nexts.push(u32::MAX);
                        same.push(false);
                    }
                }
            }
            (nexts, same)
        });
        let mut nexts = Vec::with_capacity(n);
        let mut same = Vec::with_capacity(n);
        for (mut c_nexts, mut c_same) in chunks {
            nexts.append(&mut c_nexts);
            same.append(&mut c_same);
        }
        (nexts, same)
    } else {
        let mut nexts = Vec::with_capacity(n);
        let mut same = Vec::with_capacity(n);
        for coedge in coedges {
            match by_id.get(coedge.radial_next.as_str()).copied() {
                Some(next_idx) => {
                    let next_coedge = &coedges[index_from_u32(next_idx)];
                    nexts.push(next_idx);
                    same.push(next_coedge.edge == coedge.edge);
                }
                None => {
                    nexts.push(u32::MAX);
                    same.push(false);
                }
            }
        }
        (nexts, same)
    };
    drop(by_id);

    let mut statuses: Vec<u8> = std::iter::repeat_n(STATUS_UNCLASSIFIED, n).collect();
    let mut path: Vec<u32> = Vec::new();
    let mut pos_stamp: Vec<(u32, u32)> = std::iter::repeat_n((0, 0), n).collect();
    let mut epoch = 0_u32;
    for start in 0..n {
        if statuses[start] != STATUS_UNCLASSIFIED {
            continue;
        }
        if epoch == u32::MAX {
            pos_stamp.fill((0, 0));
            epoch = 1;
        } else {
            epoch += 1;
        }
        path.clear();
        let Ok(mut current) = u32::try_from(start) else {
            return Err(CodecError::malformed("coedge index exceeds dense capacity"));
        };
        loop {
            let cur_idx = index_from_u32(current);
            let existing = statuses[cur_idx];
            if existing != STATUS_UNCLASSIFIED {
                let status = if existing >= STATUS_CLOSED_OTHER {
                    STATUS_DOES_NOT_CLOSE
                } else {
                    existing
                };
                for &member in &path {
                    statuses[index_from_u32(member)] = status;
                }
                break;
            }
            if pos_stamp[cur_idx].0 == epoch {
                let cycle_start = index_from_u32(pos_stamp[cur_idx].1);
                let cycle_len = path.len() - cycle_start;
                let cycle_status = if cycle_len == 2 {
                    STATUS_CLOSED_TWO
                } else {
                    STATUS_CLOSED_OTHER
                };
                for &member in &path[cycle_start..] {
                    statuses[index_from_u32(member)] = cycle_status;
                }
                for &member in &path[..cycle_start] {
                    statuses[index_from_u32(member)] = STATUS_DOES_NOT_CLOSE;
                }
                break;
            }
            let pos_u32 = u32::try_from(path.len())
                .map_err(|_| CodecError::malformed("radial ring exceeds dense index capacity"))?;
            pos_stamp[cur_idx] = (epoch, pos_u32);
            path.push(current);
            let next = radial_next[cur_idx];
            if next == u32::MAX {
                for &member in &path {
                    statuses[index_from_u32(member)] = STATUS_DOES_NOT_CLOSE;
                }
                break;
            }
            if !same_edge[cur_idx] {
                for &member in &path {
                    statuses[index_from_u32(member)] = STATUS_CROSSES_EDGE;
                }
                break;
            }
            current = next;
        }
    }

    let emit_range = |start: usize, end: usize, out: &mut Vec<Finding>| {
        for idx in start..end {
            let coedge = &coedges[idx];
            let owner = Some(coedge.id.as_str());
            match statuses[idx] {
                STATUS_CROSSES_EDGE => {
                    record_finding(
                        out,
                        Check::CoedgePairing,
                        Severity::Error,
                        owner,
                        crate::rule!(
                            "topology.radial-ring-crosses-edges",
                            "radial ring crosses edges"
                        ),
                    );
                    record_finding(
                        out,
                        Check::CoedgePairing,
                        Severity::Error,
                        owner,
                        crate::rule!(
                            "topology.radial-ring-does-not-close",
                            "radial ring does not close"
                        ),
                    );
                }
                STATUS_DOES_NOT_CLOSE => {
                    record_finding(
                        out,
                        Check::CoedgePairing,
                        Severity::Error,
                        owner,
                        crate::rule!(
                            "topology.radial-ring-does-not-close",
                            "radial ring does not close"
                        ),
                    );
                }
                STATUS_CLOSED_TWO => {
                    let next_idx = radial_next[idx];
                    if next_idx != u32::MAX {
                        let other = &coedges[index_from_u32(next_idx)];
                        let partial = !partial_loops.is_empty()
                            && (partial_loops.contains(coedge.owner_loop.as_str())
                                || partial_loops.contains(other.owner_loop.as_str()));
                        if other.sense == coedge.sense && !partial {
                            record_finding(
                                out,
                                Check::CoedgePairing,
                                Severity::Warning,
                                owner,
                                crate::rule!(
                                    "topology.two-member-radial-ring-equal-coedge",
                                    "two-member radial ring has equal coedge senses"
                                ),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    };
    if n >= PARALLEL_THRESHOLD && workers > 1 {
        let chunks = run_indexed_chunks(n, 4096, workers, |start, end| {
            let mut local = Vec::new();
            emit_range(start, end, &mut local);
            local
        });
        for mut chunk in chunks {
            findings.append(&mut chunk);
        }
    } else {
        emit_range(0, n, findings);
    }
    Ok(())
}

pub(in crate::validate) fn check_wire_topology(ir: &CadIr, findings: &mut Vec<Finding>) {
    let workers = cadmpeg_core::parallelism();
    let (coedge_edges, edge_vertices, (loop_vertices, wire_owners, free_owners)) =
        if ir.geometry.coedges.len() >= PARALLEL_THRESHOLD && workers >= 2 {
            let build_coedge_edges = || {
                let mut set: FastSet<&str> = HashSet::with_capacity_and_hasher(
                    ir.geometry.coedges.len(),
                    FastBuildHasher::default(),
                );
                for coedge in &ir.geometry.coedges {
                    set.insert(coedge.edge.as_str());
                }
                set
            };
            let build_edge_vertices = || {
                let mut set: FastSet<&str> = HashSet::with_capacity_and_hasher(
                    ir.geometry.edges.len() * 2,
                    FastBuildHasher::default(),
                );
                for edge in &ir.geometry.edges {
                    for vertex in edge.vertices() {
                        set.insert(vertex.as_str());
                    }
                }
                set
            };
            let build_rest = || {
                let mut loop_vertices: FastSet<&str> = FastSet::default();
                for loop_ in &ir.geometry.loops {
                    for vertex in loop_.vertices() {
                        loop_vertices.insert(vertex.as_str());
                    }
                }
                let mut wire_owners: FastMap<&str, u32> = FastMap::default();
                let mut free_owners: FastMap<&str, u32> = FastMap::default();
                for shell in &ir.geometry.shells {
                    for edge in shell.wire_edges() {
                        *wire_owners.entry(edge.as_str()).or_insert(0) += 1;
                    }
                    for vertex in shell.free_vertices() {
                        *free_owners.entry(vertex.as_str()).or_insert(0) += 1;
                    }
                }
                (loop_vertices, wire_owners, free_owners)
            };
            let next = AtomicUsize::new(0);
            let s0 = Mutex::new(None);
            let s1 = Mutex::new(None);
            let s2 = Mutex::new(None);
            let task = || loop {
                match next.fetch_add(1, Ordering::Relaxed) {
                    0 => {
                        *s0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(build_coedge_edges());
                    }
                    1 => {
                        *s1.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(build_edge_vertices());
                    }
                    2 => {
                        *s2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                            Some(build_rest());
                    }
                    _ => break,
                }
            };
            cadmpeg_core::parallelism::join_pool(workers.min(3) - 1, &task, task);
            (
                s0.into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .unwrap_or_default(),
                s1.into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .unwrap_or_default(),
                s2.into_inner()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .unwrap_or_default(),
            )
        } else {
            let mut coedge_edges: FastSet<&str> = HashSet::with_capacity_and_hasher(
                ir.geometry.coedges.len(),
                FastBuildHasher::default(),
            );
            for coedge in &ir.geometry.coedges {
                coedge_edges.insert(coedge.edge.as_str());
            }
            let mut edge_vertices: FastSet<&str> = HashSet::with_capacity_and_hasher(
                ir.geometry.edges.len() * 2,
                FastBuildHasher::default(),
            );
            for edge in &ir.geometry.edges {
                for vertex in edge.vertices() {
                    edge_vertices.insert(vertex.as_str());
                }
            }
            let mut loop_vertices: FastSet<&str> = FastSet::default();
            for loop_ in &ir.geometry.loops {
                for vertex in loop_.vertices() {
                    loop_vertices.insert(vertex.as_str());
                }
            }
            let mut wire_owners: FastMap<&str, u32> = FastMap::default();
            let mut free_owners: FastMap<&str, u32> = FastMap::default();
            for shell in &ir.geometry.shells {
                for edge in shell.wire_edges() {
                    *wire_owners.entry(edge.as_str()).or_insert(0) += 1;
                }
                for vertex in shell.free_vertices() {
                    *free_owners.entry(vertex.as_str()).or_insert(0) += 1;
                }
            }
            (
                coedge_edges,
                edge_vertices,
                (loop_vertices, wire_owners, free_owners),
            )
        };
    let emit_shells = |start: usize, end: usize, out: &mut Vec<Finding>| {
        for shell in &ir.geometry.shells[start..end] {
            for edge in shell.wire_edges() {
                if coedge_edges.contains(edge.as_str()) {
                    record_finding(
                        out,
                        Check::WireTopology,
                        Severity::Error,
                        Some(shell.id.as_str()),
                        crate::rule!(
                            "topology.wire-edge-also-referenced-coedge",
                            "wire edge is also referenced by a coedge"
                        ),
                    );
                }
            }
            for vertex in shell.free_vertices() {
                if edge_vertices.contains(vertex.as_str()) {
                    record_finding(
                        out,
                        Check::WireTopology,
                        Severity::Error,
                        Some(shell.id.as_str()),
                        crate::rule!(
                            "topology.free-vertex-also-referenced-edge",
                            "free vertex is also referenced by an edge"
                        ),
                    );
                }
            }
        }
    };
    if ir.geometry.shells.len() >= PARALLEL_THRESHOLD && workers > 1 {
        for mut chunk in run_indexed_chunks(ir.geometry.shells.len(), 2048, workers, |s, e| {
            let mut local = Vec::new();
            emit_shells(s, e, &mut local);
            local
        }) {
            findings.append(&mut chunk);
        }
    } else {
        emit_shells(0, ir.geometry.shells.len(), findings);
    }
    let emit_edges = |start: usize, end: usize, out: &mut Vec<Finding>| {
        for edge in &ir.geometry.edges[start..end] {
            if !coedge_edges.contains(edge.id.as_str())
                && wire_owners.get(edge.id.as_str()).copied().unwrap_or(0) != 1
            {
                record_finding(
                    out,
                    Check::WireTopology,
                    Severity::Error,
                    Some(edge.id.as_str()),
                    crate::rule!(
                        "topology.wire-edge-must-belong-exactly-one",
                        "wire edge must belong to exactly one shell"
                    ),
                );
            }
        }
    };
    if ir.geometry.edges.len() >= PARALLEL_THRESHOLD && workers > 1 {
        for mut chunk in run_indexed_chunks(ir.geometry.edges.len(), 4096, workers, |s, e| {
            let mut local = Vec::new();
            emit_edges(s, e, &mut local);
            local
        }) {
            findings.append(&mut chunk);
        }
    } else {
        emit_edges(0, ir.geometry.edges.len(), findings);
    }
    let emit_vertices = |start: usize, end: usize, out: &mut Vec<Finding>| {
        for vertex in &ir.geometry.vertices[start..end] {
            let owner_count = free_owners.get(vertex.id.as_str()).copied().unwrap_or(0);
            if owner_count > 1
                || (!edge_vertices.contains(vertex.id.as_str())
                    && !loop_vertices.contains(vertex.id.as_str())
                    && owner_count != 1)
            {
                record_finding(
                    out,
                    Check::WireTopology,
                    Severity::Error,
                    Some(vertex.id.as_str()),
                    crate::rule!(
                        "topology.free-vertex-must-belong-exactly-one",
                        "free vertex must belong to exactly one shell"
                    ),
                );
            }
        }
    };
    if ir.geometry.vertices.len() >= PARALLEL_THRESHOLD && workers > 1 {
        for mut chunk in run_indexed_chunks(ir.geometry.vertices.len(), 4096, workers, |s, e| {
            let mut local = Vec::new();
            emit_vertices(s, e, &mut local);
            local
        }) {
            findings.append(&mut chunk);
        }
    } else {
        emit_vertices(0, ir.geometry.vertices.len(), findings);
    }
    let mut region_bodies: FastMap<&str, &str> =
        HashMap::with_capacity_and_hasher(ir.geometry.regions.len(), FastBuildHasher::default());
    for region in &ir.geometry.regions {
        region_bodies.insert(region.id.as_str(), region.body.as_str());
    }
    let mut shell_bodies: FastMap<&str, &str> =
        HashMap::with_capacity_and_hasher(ir.geometry.shells.len(), FastBuildHasher::default());
    for shell in &ir.geometry.shells {
        if let Some(&body) = region_bodies.get(shell.region.as_str()) {
            shell_bodies.insert(shell.id.as_str(), body);
        }
    }
    let mut bodies_with_faces: FastSet<&str> =
        HashSet::with_capacity_and_hasher(ir.geometry.bodies.len(), FastBuildHasher::default());
    for face in &ir.geometry.faces {
        if let Some(&body) = shell_bodies.get(face.shell.as_str()) {
            bodies_with_faces.insert(body);
        }
    }
    for body in &ir.geometry.bodies {
        if body.kind == crate::topology::BodyKind::Wire
            && bodies_with_faces.contains(body.id.as_str())
        {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Warning,
                Some(body.id.as_str()),
                crate::rule!(
                    "topology.wire-body-contains-faces",
                    "wire body contains faces"
                ),
            );
        }
    }
    check_cage_shells(ir, findings);
}

/// A subdivision cage belongs to exactly one shell, and a shell whose
/// `members` name a cage names nothing else, holds no face, and is the only
/// shell of its body's only region (§5.6).
fn check_cage_shells(ir: &CadIr, findings: &mut Vec<Finding>) {
    let has_any_cage = !ir.geometry.subds.is_empty()
        || ir
            .geometry
            .shells
            .iter()
            .any(|shell| shell.subds().next().is_some());
    if !has_any_cage {
        return;
    }
    let cage_owners = BorrowedIdentities::build(|add| {
        for shell in &ir.geometry.shells {
            for cage in shell.subds() {
                add(cage.as_str(), ());
            }
        }
    });
    for cage in &ir.geometry.subds {
        if cage_owners.match_count(cage.id.as_str()) != 1 {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Error,
                Some(cage.id.as_str()),
                crate::rule!(
                    "topology.cage-must-belong-exactly-one",
                    "subdivision cage must belong to exactly one shell"
                ),
            );
        }
    }
    let mut face_shells = BorrowedIdentities::new();
    for face in &ir.geometry.faces {
        face_shells.insert(face.shell.as_str(), ());
    }
    let mut distinct_regions = BorrowedIdentities::new();
    for shell in &ir.geometry.shells {
        distinct_regions.insert(shell.region.as_str(), ());
    }
    let each_region_one_shell = distinct_regions.len() == ir.geometry.shells.len();
    let region_shells = BorrowedIdentities::build(|add| {
        if !each_region_one_shell {
            for shell in &ir.geometry.shells {
                add(shell.region.as_str(), ());
            }
        }
    });
    let region_bodies = BorrowedIdentities::build(|add| {
        for region in &ir.geometry.regions {
            add(region.id.as_str(), region.body.as_str());
        }
    });
    let body_regions = BorrowedIdentities::build(|add| {
        for region in &ir.geometry.regions {
            add(region.body.as_str(), ());
        }
    });
    for shell in &ir.geometry.shells {
        if shell.subds().next().is_none() {
            continue;
        }
        let owner = Some(shell.id.as_str());
        if shell.members.len() > 1 {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Error,
                owner,
                crate::rule!(
                    "topology.cage-shell-holds-other-members",
                    "shell holding a subdivision cage holds other members"
                ),
            );
        }
        if face_shells.contains(shell.id.as_str()) {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Error,
                owner,
                crate::rule!(
                    "topology.cage-shell-holds-faces",
                    "shell holding a subdivision cage holds faces"
                ),
            );
        }
        let only_region = region_bodies
            .get(shell.region.as_str())
            .is_none_or(|body| body_regions.match_count(body) == 1);
        let shared_region =
            !each_region_one_shell && region_shells.match_count(shell.region.as_str()) > 1;
        if shared_region || !only_region {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Error,
                owner,
                crate::rule!(
                    "topology.cage-shell-not-only-shell-body",
                    "shell holding a subdivision cage is not the only shell of its body's only region"
                ),
            );
        }
    }
}

/// Checks whether `item` was already seen, using a linear scan for small
/// lists (`<= 8`) and a reused `FastSet` for larger ones.
#[inline]
fn dup_check<'a>(
    item: &'a str,
    small: &mut Vec<&'a str>,
    large: &mut FastSet<&'a str>,
    use_large: bool,
) -> bool {
    if use_large {
        !large.insert(item)
    } else if small.contains(&item) {
        true
    } else {
        small.push(item);
        false
    }
}

/// Each stored child list names children whose parent pointer names its
/// owner, and each child is listed by the owner its parent pointer names: a
/// region's `shells`, a face's `loops`, and a loop ring's `coedges` (D29). A
/// shell's `members` name each wire edge, free vertex, and cage once.
pub(in crate::validate) fn check_child_list_reciprocity(ir: &CadIr, findings: &mut Vec<Finding>) {
    let run_regions_shells = || -> (Vec<Finding>, Vec<Finding>) {
        let mut parent_out = Vec::new();
        let mut child_out = Vec::new();
        let shells = &ir.geometry.shells;
        let mut shell_idx: FastMap<&str, u32> =
            HashMap::with_capacity_and_hasher(shells.len(), FastBuildHasher::default());
        let mut has_dup = false;
        for (i, shell) in shells.iter().enumerate() {
            if let Ok(i_u32) = u32::try_from(i) {
                if shell_idx.insert(shell.id.as_str(), i_u32).is_some() {
                    has_dup = true;
                }
            }
        }
        let mut listed: Vec<Option<&str>> = vec![None; shells.len()];
        let mut small = Vec::with_capacity(8);
        let mut large: FastSet<&str> = FastSet::default();
        for region in &ir.geometry.regions {
            let marked = matches!(
                region.unstated,
                Some(RegionUnstated::Exterior { .. } | RegionUnstated::Unclassified { .. })
            );
            let mut count = 0_usize;
            if marked {
                count = region.stated_shells().count();
                if count > 8 {
                    large.clear();
                } else {
                    small.clear();
                }
            }
            let use_large = count > 8;
            for shell in region.stated_shells() {
                let s_id = shell.as_str();
                if marked && dup_check(s_id, &mut small, &mut large, use_large) {
                    record_finding(
                        &mut parent_out,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(region.id.as_str()),
                        crate::rule!(
                            "topology.region-mark-names-shell-twice-one",
                            "region's mark names shell `{s_id}` twice, or one its `shells` names"
                        ),
                    );
                }
                if let Some(&idx) = shell_idx.get(s_id) {
                    let slot = index_from_u32(idx);
                    listed[slot] = Some(region.id.as_str());
                    if shells[slot].region.as_str() != region.id.as_str() {
                        reciprocity_error(&mut parent_out, region.id.as_str(), "shell", s_id);
                    }
                }
            }
        }
        for (i, shell) in shells.iter().enumerate() {
            let slot = if has_dup {
                shell_idx
                    .get(shell.id.as_str())
                    .copied()
                    .map_or(i, index_from_u32)
            } else {
                i
            };
            if listed[slot] != Some(shell.region.as_str()) {
                unlisted_error(
                    &mut child_out,
                    shell.id.as_str(),
                    "region",
                    shell.region.as_str(),
                );
            }
            let m_len = shell.members.len();
            if m_len > 1 {
                let use_large = m_len > 8;
                if use_large {
                    large.clear();
                } else {
                    small.clear();
                }
                for member in shell
                    .members
                    .iter()
                    .map(crate::topology::ShellMember::as_str)
                {
                    if dup_check(member, &mut small, &mut large, use_large) {
                        record_finding(
                            &mut child_out,
                            Check::WireTopology,
                            Severity::Error,
                            Some(shell.id.as_str()),
                            crate::rule!(
                                "topology.shell-lists-member-more-once",
                                "shell lists member `{member}` more than once"
                            ),
                        );
                    }
                }
            }
        }
        (parent_out, child_out)
    };

    let run_faces_loops = || -> (Vec<Finding>, Vec<Finding>) {
        let mut parent_out = Vec::new();
        let mut child_out = Vec::new();
        let loops = &ir.geometry.loops;
        let mut loop_idx: FastMap<&str, u32> =
            HashMap::with_capacity_and_hasher(loops.len(), FastBuildHasher::default());
        let mut has_dup = false;
        for (i, loop_) in loops.iter().enumerate() {
            if let Ok(i_u32) = u32::try_from(i) {
                if loop_idx.insert(loop_.id.as_str(), i_u32).is_some() {
                    has_dup = true;
                }
            }
        }
        let mut listed: Vec<Option<&str>> = vec![None; loops.len()];
        let mut small = Vec::with_capacity(8);
        let mut large: FastSet<&str> = FastSet::default();
        for face in &ir.geometry.faces {
            let stated = face.loops.stated();
            let use_large = stated.clone().nth(8).is_some();
            if use_large {
                large.clear();
            } else {
                small.clear();
            }
            for loop_ in stated {
                let l_id = loop_.as_str();
                if dup_check(l_id, &mut small, &mut large, use_large) {
                    record_finding(
                        &mut parent_out,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(face.id.as_str()),
                        crate::rule!(
                            "topology.face-lists-loop-more-once",
                            "face lists loop `{l_id}` more than once"
                        ),
                    );
                }
                if let Some(&idx) = loop_idx.get(l_id) {
                    let slot = index_from_u32(idx);
                    listed[slot] = Some(face.id.as_str());
                    if loops[slot].face.as_str() != face.id.as_str() {
                        reciprocity_error(&mut parent_out, face.id.as_str(), "loop", l_id);
                    }
                }
            }
        }
        for (i, loop_) in loops.iter().enumerate() {
            let slot = if has_dup {
                loop_idx
                    .get(loop_.id.as_str())
                    .copied()
                    .map_or(i, index_from_u32)
            } else {
                i
            };
            if listed[slot] != Some(loop_.face.as_str()) {
                unlisted_error(
                    &mut child_out,
                    loop_.id.as_str(),
                    "face",
                    loop_.face.as_str(),
                );
            }
        }
        (parent_out, child_out)
    };

    let workers = cadmpeg_core::parallelism();
    let run_loops_coedges = || -> (Vec<Finding>, Vec<Finding>) {
        let coedges = &ir.geometry.coedges;
        let loops = &ir.geometry.loops;
        let mut coedge_idx: FastMap<&str, u32> =
            HashMap::with_capacity_and_hasher(coedges.len(), FastBuildHasher::default());
        let mut has_dup = false;
        for (i, coedge) in coedges.iter().enumerate() {
            if let Ok(i_u32) = u32::try_from(i) {
                if coedge_idx.insert(coedge.id.as_str(), i_u32).is_some() {
                    has_dup = true;
                }
            }
        }
        if loops.len() >= PARALLEL_THRESHOLD
            && workers >= 2
            && u32::try_from(loops.len()).is_ok_and(|n| n < u32::MAX)
        {
            // `fetch_max(loop_idx + 1)` preserves exact last-writer-wins semantics
            // of the serial ascending loop scan without locking.
            let listed: Vec<AtomicU32> = (0..coedges.len()).map(|_| AtomicU32::new(0)).collect();
            let chunk_size = (loops.len() / (workers * 2)).max(1024);
            let mut parent_out = Vec::new();
            for mut chunk in run_indexed_chunks(loops.len(), chunk_size, workers, |s, e| {
                let mut local = Vec::new();
                for (offset, loop_) in loops[s..e].iter().enumerate() {
                    let Some(loop_tag) = u32::try_from(s + offset)
                        .ok()
                        .and_then(|idx| idx.checked_add(1))
                    else {
                        continue;
                    };
                    for coedge in loop_.coedges() {
                        let c_id = coedge.as_str();
                        if let Some(&idx) = coedge_idx.get(c_id) {
                            let slot = index_from_u32(idx);
                            listed[slot].fetch_max(loop_tag, Ordering::Relaxed);
                            if coedges[slot].owner_loop.as_str() != loop_.id.as_str() {
                                reciprocity_error(&mut local, loop_.id.as_str(), "coedge", c_id);
                            }
                        }
                    }
                }
                local
            }) {
                parent_out.append(&mut chunk);
            }
            let ce_chunk = (coedges.len() / (workers * 2)).max(2048);
            let mut child_out = Vec::new();
            for mut chunk in run_indexed_chunks(coedges.len(), ce_chunk, workers, |s, e| {
                let mut local = Vec::new();
                for (offset, coedge) in coedges[s..e].iter().enumerate() {
                    let i = s + offset;
                    let slot = if has_dup {
                        coedge_idx
                            .get(coedge.id.as_str())
                            .copied()
                            .map_or(i, index_from_u32)
                    } else {
                        i
                    };
                    let tag = listed[slot].load(Ordering::Relaxed);
                    let owner = (tag > 0).then(|| loops[index_from_u32(tag - 1)].id.as_str());
                    if owner != Some(coedge.owner_loop.as_str()) {
                        unlisted_error(
                            &mut local,
                            coedge.id.as_str(),
                            "loop",
                            coedge.owner_loop.as_str(),
                        );
                    }
                }
                local
            }) {
                child_out.append(&mut chunk);
            }
            return (parent_out, child_out);
        }
        let mut parent_out = Vec::new();
        let mut child_out = Vec::new();
        let mut listed: Vec<Option<&str>> = vec![None; coedges.len()];
        for loop_ in loops {
            for coedge in loop_.coedges() {
                let c_id = coedge.as_str();
                if let Some(&idx) = coedge_idx.get(c_id) {
                    let slot = index_from_u32(idx);
                    listed[slot] = Some(loop_.id.as_str());
                    if coedges[slot].owner_loop.as_str() != loop_.id.as_str() {
                        reciprocity_error(&mut parent_out, loop_.id.as_str(), "coedge", c_id);
                    }
                }
            }
        }
        for (i, coedge) in coedges.iter().enumerate() {
            let slot = if has_dup {
                coedge_idx
                    .get(coedge.id.as_str())
                    .copied()
                    .map_or(i, index_from_u32)
            } else {
                i
            };
            if listed[slot] != Some(coedge.owner_loop.as_str()) {
                unlisted_error(
                    &mut child_out,
                    coedge.id.as_str(),
                    "loop",
                    coedge.owner_loop.as_str(),
                );
            }
        }
        (parent_out, child_out)
    };

    let total = ir.geometry.coedges.len() + ir.geometry.loops.len() + ir.geometry.faces.len();
    let (mut d0, mut d1, mut d2) = if total >= 4096 && workers >= 2 {
        let next = AtomicUsize::new(0);
        let slot0 = Mutex::new(None);
        let slot1 = Mutex::new(None);
        let slot2 = Mutex::new(None);
        let worker = || loop {
            match next.fetch_add(1, Ordering::Relaxed) {
                0 => {
                    *slot0
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(run_regions_shells());
                }
                1 => {
                    *slot1
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(run_faces_loops());
                }
                2 => {
                    *slot2
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(run_loops_coedges());
                }
                _ => break,
            }
        };
        cadmpeg_core::parallelism::join_pool(workers.min(3) - 1, &worker, worker);
        (
            slot0
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .unwrap_or_default(),
            slot1
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .unwrap_or_default(),
            slot2
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .unwrap_or_default(),
        )
    } else {
        (run_regions_shells(), run_faces_loops(), run_loops_coedges())
    };
    findings.append(&mut d0.0);
    findings.append(&mut d1.0);
    findings.append(&mut d2.0);
    findings.append(&mut d0.1);
    findings.append(&mut d1.1);
    findings.append(&mut d2.1);
}

fn reciprocity_error(findings: &mut Vec<Finding>, owner: &str, kind: &str, child: &str) {
    record_finding(
        findings,
        Check::ReferentialIntegrity,
        Severity::Error,
        Some(owner),
        crate::rule!(
            "topology.lists-parent-another-record",
            "lists {kind} `{child}`, whose parent is another record"
        ),
    );
}

fn unlisted_error(findings: &mut Vec<Finding>, child: &str, kind: &str, parent: &str) {
    record_finding(
        findings,
        Check::ReferentialIntegrity,
        Severity::Error,
        Some(child),
        crate::rule!(
            "topology.not-listed",
            "is not listed by its {kind} `{parent}`"
        ),
    );
}

/// An edge with no vertex has a carrier curve and no `param_range`, and each
/// of its coedges is the only coedge of its loop. The carrier's closure is
/// checked with the edge endpoints.
pub(in crate::validate) fn check_closed_edges(ir: &CadIr, findings: &mut Vec<Finding>) {
    if ir.geometry.edges.iter().all(|edge| edge.ends.is_some()) {
        return;
    }
    let vertexless_edges = BorrowedIdentities::build(|add| {
        for edge in &ir.geometry.edges {
            if edge.ends.is_none() {
                add(edge.id.as_str(), ());
            }
        }
    });
    for edge in &ir.geometry.edges {
        if edge.ends.is_none() && (edge.curve().is_none() || edge.param_range().is_some()) {
            record_finding(
                findings,
                Check::GeometricConsistency,
                Severity::Error,
                Some(edge.id.as_str()),
                crate::rule!(
                    "topology.edge-no-vertex-must-carrier-curve",
                    "edge with no vertex must have a carrier curve and no parameter range"
                ),
            );
        }
    }
    let ring_lengths = BorrowedIdentities::build(|add| {
        for loop_ in &ir.geometry.loops {
            add(loop_.id.as_str(), loop_.coedges().len());
        }
    });
    for coedge in &ir.geometry.coedges {
        if vertexless_edges.contains(coedge.edge.as_str())
            && ring_lengths
                .get(coedge.owner_loop.as_str())
                .is_some_and(|length| *length != 1)
        {
            record_finding(
                findings,
                Check::RingOrder,
                Severity::Error,
                Some(coedge.id.as_str()),
                crate::rule!(
                    "topology.coedge-edge-no-vertex-must-only",
                    "coedge of an edge with no vertex must be the only coedge of its loop"
                ),
            );
        }
    }
}

/// The root of `node`, halving the path on the way.
fn component_root(parents: &mut [u32], mut node: u32) -> u32 {
    let mut idx = index_from_u32(node);
    while parents[idx] != node {
        let p_idx = index_from_u32(parents[idx]);
        let grand = parents[p_idx];
        parents[idx] = grand;
        node = grand;
        idx = index_from_u32(node);
    }
    node
}

const VERTEX_TAG: u64 = 1_u64 << 63;

pub(in crate::validate) fn check_shell_connectivity(
    index: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    let ir = index.ir();
    let faces = &ir.geometry.faces;
    let face_count = faces.len();
    if face_count == 0 {
        return;
    }
    let workers = cadmpeg_core::parallelism();
    let (face_idx_by_id, pairs, next_edge_id, next_vertex_id) = if ir.geometry.coedges.len()
        >= PARALLEL_THRESHOLD
        && workers >= 2
    {
        let build_faces = || {
            let mut map: FastMap<&str, u32> =
                HashMap::with_capacity_and_hasher(face_count, FastBuildHasher::default());
            for (i, face) in faces.iter().enumerate() {
                if let Ok(i_u32) = u32::try_from(i) {
                    map.insert(face.id.as_str(), i_u32);
                }
            }
            map
        };
        let build_edges = || {
            let mut map: FastMap<&str, u32> = HashMap::with_capacity_and_hasher(
                ir.geometry.edges.len(),
                FastBuildHasher::default(),
            );
            for (i, edge) in ir.geometry.edges.iter().enumerate() {
                if let Ok(i_u32) = u32::try_from(i) {
                    map.entry(edge.id.as_str()).or_insert(i_u32);
                }
            }
            map
        };
        let build_verts = || {
            let mut map: FastMap<&str, u32> = HashMap::with_capacity_and_hasher(
                ir.geometry.vertices.len(),
                FastBuildHasher::default(),
            );
            for (i, vert) in ir.geometry.vertices.iter().enumerate() {
                if let Ok(i_u32) = u32::try_from(i) {
                    map.entry(vert.id.as_str()).or_insert(i_u32);
                }
            }
            map
        };
        let next = AtomicUsize::new(0);
        let s0 = Mutex::new(None);
        let s1 = Mutex::new(None);
        let s2 = Mutex::new(None);
        let task = || loop {
            match next.fetch_add(1, Ordering::Relaxed) {
                0 => {
                    *s0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(build_faces());
                }
                1 => {
                    *s1.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(build_edges());
                }
                2 => {
                    *s2.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some(build_verts());
                }
                _ => break,
            }
        };
        cadmpeg_core::parallelism::join_pool(workers.min(3) - 1, &task, task);
        let face_idx_by_id = s0
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unwrap_or_default();
        let mut edge_ids = s1
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unwrap_or_default();
        let mut vertex_ids = s2
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unwrap_or_default();
        let mut next_edge_id = u32::try_from(ir.geometry.edges.len()).unwrap_or(0);
        let mut next_vertex_id = u32::try_from(ir.geometry.vertices.len()).unwrap_or(0);
        let coedges = &ir.geometry.coedges;
        let chunk_size = (coedges.len() / (workers * 2)).max(2048);
        let chunks = run_indexed_chunks(coedges.len(), chunk_size, workers, |s, e| {
            let mut local_pairs: Vec<(u32, u64)> = Vec::with_capacity((e - s) * 3);
            let mut extra_edges: Vec<(u32, &str)> = Vec::new();
            let mut extra_verts: Vec<(u32, &str)> = Vec::new();
            for coedge in &coedges[s..e] {
                let Some(face_str) = index
                    .loops(coedge.owner_loop.as_str(), StandardIndex)
                    .map(|loop_| loop_.face.as_str())
                else {
                    continue;
                };
                let Some(&f_idx) = face_idx_by_id.get(face_str) else {
                    continue;
                };
                match edge_ids.get(coedge.edge.as_str()) {
                    Some(&e_id) => local_pairs.push((f_idx, u64::from(e_id))),
                    None => extra_edges.push((f_idx, coedge.edge.as_str())),
                }
                if let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) {
                    for vertex in edge.vertices() {
                        match vertex_ids.get(vertex.as_str()) {
                            Some(&v_id) => {
                                local_pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
                            }
                            None => extra_verts.push((f_idx, vertex.as_str())),
                        }
                    }
                }
            }
            (local_pairs, extra_edges, extra_verts)
        });
        let total_pairs: usize = chunks.iter().map(|(p, _, _)| p.len()).sum();
        let mut pairs: Vec<(u32, u64)> = Vec::with_capacity(total_pairs + ir.geometry.loops.len());
        for (mut local_pairs, extra_edges, extra_verts) in chunks {
            pairs.append(&mut local_pairs);
            for (f_idx, edge_str) in extra_edges {
                let e_id = *edge_ids.entry(edge_str).or_insert_with(|| {
                    let id = next_edge_id;
                    next_edge_id += 1;
                    id
                });
                pairs.push((f_idx, u64::from(e_id)));
            }
            for (f_idx, vert_str) in extra_verts {
                let v_id = *vertex_ids.entry(vert_str).or_insert_with(|| {
                    let id = next_vertex_id;
                    next_vertex_id += 1;
                    id
                });
                pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
            }
        }
        for loop_ in &ir.geometry.loops {
            let Some(face_str) = index
                .loops(loop_.id.as_str(), StandardIndex)
                .map(|l| l.face.as_str())
            else {
                continue;
            };
            let Some(&f_idx) = face_idx_by_id.get(face_str) else {
                continue;
            };
            match &loop_.boundary {
                crate::topology::LoopBoundary::Vertex { vertex, .. } => {
                    let v_id = *vertex_ids.entry(vertex.as_str()).or_insert_with(|| {
                        let id = next_vertex_id;
                        next_vertex_id += 1;
                        id
                    });
                    pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
                }
                crate::topology::LoopBoundary::Ring(ring) => {
                    for use_ in ring.vertex_uses() {
                        let v_id = *vertex_ids.entry(use_.vertex.as_str()).or_insert_with(|| {
                            let id = next_vertex_id;
                            next_vertex_id += 1;
                            id
                        });
                        pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
                    }
                }
            }
        }
        (face_idx_by_id, pairs, next_edge_id, next_vertex_id)
    } else {
        let mut face_idx_by_id: FastMap<&str, u32> =
            HashMap::with_capacity_and_hasher(face_count, FastBuildHasher::default());
        for (i, face) in faces.iter().enumerate() {
            if let Ok(i_u32) = u32::try_from(i) {
                face_idx_by_id.insert(face.id.as_str(), i_u32);
            }
        }
        let mut edge_ids: FastMap<&str, u32> =
            HashMap::with_capacity_and_hasher(ir.geometry.edges.len(), FastBuildHasher::default());
        let mut next_edge_id = 0_u32;
        let mut vertex_ids: FastMap<&str, u32> = HashMap::with_capacity_and_hasher(
            ir.geometry.vertices.len(),
            FastBuildHasher::default(),
        );
        let mut next_vertex_id = 0_u32;
        let mut pairs: Vec<(u32, u64)> =
            Vec::with_capacity(ir.geometry.coedges.len() * 3 + ir.geometry.loops.len());
        for coedge in &ir.geometry.coedges {
            let Some(face_str) = index
                .loops(coedge.owner_loop.as_str(), StandardIndex)
                .map(|loop_| loop_.face.as_str())
            else {
                continue;
            };
            let Some(&f_idx) = face_idx_by_id.get(face_str) else {
                continue;
            };
            let e_id = *edge_ids.entry(coedge.edge.as_str()).or_insert_with(|| {
                let id = next_edge_id;
                next_edge_id += 1;
                id
            });
            pairs.push((f_idx, u64::from(e_id)));
            if let Some(edge) = index.edges(coedge.edge.as_str(), StandardIndex) {
                for vertex in edge.vertices() {
                    let v_id = *vertex_ids.entry(vertex.as_str()).or_insert_with(|| {
                        let id = next_vertex_id;
                        next_vertex_id += 1;
                        id
                    });
                    pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
                }
            }
        }
        for loop_ in &ir.geometry.loops {
            let Some(face_str) = index
                .loops(loop_.id.as_str(), StandardIndex)
                .map(|l| l.face.as_str())
            else {
                continue;
            };
            let Some(&f_idx) = face_idx_by_id.get(face_str) else {
                continue;
            };
            match &loop_.boundary {
                crate::topology::LoopBoundary::Vertex { vertex, .. } => {
                    let v_id = *vertex_ids.entry(vertex.as_str()).or_insert_with(|| {
                        let id = next_vertex_id;
                        next_vertex_id += 1;
                        id
                    });
                    pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
                }
                crate::topology::LoopBoundary::Ring(ring) => {
                    for use_ in ring.vertex_uses() {
                        let v_id = *vertex_ids.entry(use_.vertex.as_str()).or_insert_with(|| {
                            let id = next_vertex_id;
                            next_vertex_id += 1;
                            id
                        });
                        pairs.push((f_idx, VERTEX_TAG | u64::from(v_id)));
                    }
                }
            }
        }
        (face_idx_by_id, pairs, next_edge_id, next_vertex_id)
    };
    // Build CSR of incidences per dense face index.
    let mut offsets: Vec<u32> = std::iter::repeat_n(0_u32, face_count + 1).collect();
    for &(f_idx, _) in &pairs {
        offsets[index_from_u32(f_idx) + 1] += 1;
    }
    let mut running = 0_u32;
    for slot in &mut offsets[1..] {
        running += *slot;
        *slot = running;
    }
    let mut csr = vec![0_u64; pairs.len()];
    let mut cursor = offsets[..face_count].to_vec();
    for (f_idx, inc) in pairs {
        let f_pos = index_from_u32(f_idx);
        let dst = index_from_u32(cursor[f_pos]);
        csr[dst] = inc;
        cursor[f_pos] += 1;
    }
    let child_lists = index.child_lists();
    let shells = &ir.geometry.shells;
    let dense_edge_len = index_from_u32(next_edge_id);
    let dense_vert_len = index_from_u32(next_vertex_id);
    let run_range = |start: usize, end: usize, out: &mut Vec<Finding>| {
        let mut owned: Vec<u32> = Vec::new();
        let mut owned_set: FastSet<u32> = FastSet::default();
        let mut parents: Vec<u32> = Vec::new();
        let mut first_map: FastMap<u64, u32> = FastMap::default();
        let mut first_edge: Vec<(u32, u32)> = Vec::new();
        let mut first_vert: Vec<(u32, u32)> = Vec::new();
        let mut epoch = 0_u32;
        for shell in &shells[start..end] {
            let Some(shell_faces) = child_lists.complete_shell_faces(&shell.id) else {
                continue;
            };
            if shell_faces.len() < 2
                || shell_faces.iter().any(|face| {
                    face.loops
                        .boundary()
                        .is_none_or(crate::topology::FaceBoundary::is_empty)
                })
            {
                continue;
            }
            owned.clear();
            let use_set = shell_faces.len() > 8;
            if use_set {
                owned_set.clear();
            }
            for face in shell_faces {
                let Some(&f_idx) = face_idx_by_id.get(face.id.as_str()) else {
                    continue;
                };
                if use_set {
                    if owned_set.insert(f_idx) {
                        owned.push(f_idx);
                    }
                } else if !owned.contains(&f_idx) {
                    owned.push(f_idx);
                }
            }
            let num_owned = owned.len();
            if num_owned <= 1 {
                continue;
            }
            let Ok(num_owned_u32) = u32::try_from(num_owned) else {
                continue;
            };
            parents.clear();
            parents.extend(0..num_owned_u32);
            let mut components = num_owned;
            let use_dense = num_owned >= 128 && dense_edge_len + dense_vert_len <= 1_000_000;
            if use_dense {
                if first_edge.is_empty() {
                    first_edge.resize(dense_edge_len, (0, 0));
                    first_vert.resize(dense_vert_len, (0, 0));
                }
                if epoch == u32::MAX {
                    first_edge.fill((0, 0));
                    first_vert.fill((0, 0));
                    epoch = 1;
                } else {
                    epoch += 1;
                }
                for (local_i, &f_idx) in owned.iter().enumerate() {
                    let Ok(local_u32) = u32::try_from(local_i) else {
                        break;
                    };
                    let f_pos = index_from_u32(f_idx);
                    let r_start = index_from_u32(offsets[f_pos]);
                    let r_end = index_from_u32(offsets[f_pos + 1]);
                    for &inc in &csr[r_start..r_end] {
                        let first = if (inc & VERTEX_TAG) != 0 {
                            let Ok(raw_id) = u32::try_from(inc & !VERTEX_TAG) else {
                                continue;
                            };
                            let id = index_from_u32(raw_id);
                            let entry = &mut first_vert[id];
                            if entry.0 == epoch {
                                entry.1
                            } else {
                                *entry = (epoch, local_u32);
                                local_u32
                            }
                        } else {
                            let Ok(raw_id) = u32::try_from(inc) else {
                                continue;
                            };
                            let id = index_from_u32(raw_id);
                            let entry = &mut first_edge[id];
                            if entry.0 == epoch {
                                entry.1
                            } else {
                                *entry = (epoch, local_u32);
                                local_u32
                            }
                        };
                        let r1 = component_root(&mut parents, first);
                        let r2 = component_root(&mut parents, local_u32);
                        if r1 != r2 {
                            parents[index_from_u32(r2)] = r1;
                            components -= 1;
                        }
                    }
                }
            } else {
                first_map.clear();
                for (local_i, &f_idx) in owned.iter().enumerate() {
                    let Ok(local_u32) = u32::try_from(local_i) else {
                        break;
                    };
                    let f_pos = index_from_u32(f_idx);
                    let r_start = index_from_u32(offsets[f_pos]);
                    let r_end = index_from_u32(offsets[f_pos + 1]);
                    for &inc in &csr[r_start..r_end] {
                        let first = *first_map.entry(inc).or_insert(local_u32);
                        let r1 = component_root(&mut parents, first);
                        let r2 = component_root(&mut parents, local_u32);
                        if r1 != r2 {
                            parents[index_from_u32(r2)] = r1;
                            components -= 1;
                        }
                    }
                }
            }
            if components > 1 {
                record_finding(
                    out,
                    Check::ShellTopology,
                    Severity::Error,
                    Some(shell.id.as_str()),
                    crate::rule!(
                        "topology.shell-faces-disconnected-through-shared-edges",
                        "shell faces are disconnected through shared edges or vertices"
                    ),
                );
            }
        }
    };
    if shells.len() >= 128 && workers > 1 {
        for mut chunk in run_indexed_chunks(shells.len(), 64, workers, |s, e| {
            let mut local = Vec::new();
            run_range(s, e, &mut local);
            local
        }) {
            findings.append(&mut chunk);
        }
    } else {
        run_range(0, shells.len(), findings);
    }
}

/// Every edge that a face of a `Solid` body uses is used at least twice by
/// the faces of that body, unless the edge has no curve or a degenerate one
/// (Warning; part 10, Topology and model records). A body that holds a
/// partial face or a marked region or shell, or is marked itself, is not
/// read.
pub(in crate::validate) fn check_solid_edge_uses(
    index: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    use crate::geometry::{CurveGeometry, SolvedCurveGeometry};
    use crate::topology::{BodyKind, EdgeCarrier};
    let geometry = &index.ir().geometry;
    let child_lists = index.child_lists();
    let degenerate: FastSet<&str> = geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
            )
        })
        .map(|curve| curve.id.as_str())
        .collect();
    let mut bodies = Vec::new();
    let mut face_bodies: FastMap<&str, Vec<usize>> = FastMap::default();
    let mut faces: FastSet<&str> = FastSet::default();
    for body in geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
    {
        let Some(regions) = child_lists.complete_body_regions(&body.id) else {
            continue;
        };
        faces.clear();
        let complete = regions.iter().all(|region| {
            child_lists.complete_shells(region).is_some_and(|shells| {
                shells.iter().all(|shell| {
                    child_lists
                        .complete_shell_faces(shell)
                        .is_some_and(|shell_faces| {
                            shell_faces.iter().all(|face| {
                                faces.insert(face.id.as_str());
                                !face.loops.is_partial()
                            })
                        })
                })
            })
        });
        if !complete {
            continue;
        }
        let body_idx = bodies.len();
        for &face in &faces {
            face_bodies.entry(face).or_default().push(body_idx);
        }
        bodies.push(body);
    }
    if bodies.is_empty() {
        return;
    }
    let workers = cadmpeg_core::parallelism();
    let mut uses: Vec<FastMap<&str, usize>> =
        (0..bodies.len()).map(|_| FastMap::default()).collect();
    if geometry.coedges.len() >= PARALLEL_THRESHOLD && workers >= 2 {
        let chunk_size = (geometry.coedges.len() / (workers * 2)).max(2048);
        let partials = run_indexed_chunks(geometry.coedges.len(), chunk_size, workers, |s, e| {
            let mut local: Vec<FastMap<&str, usize>> =
                (0..bodies.len()).map(|_| FastMap::default()).collect();
            for coedge in &geometry.coedges[s..e] {
                let Some(owners) = index
                    .loops(coedge.owner_loop.as_str(), StandardIndex)
                    .and_then(|loop_| face_bodies.get(loop_.face.as_str()))
                else {
                    continue;
                };
                for &owner in owners {
                    *local[owner].entry(coedge.edge.as_str()).or_insert(0) += 1;
                }
            }
            local
        });
        for partial in partials {
            for (dst, src) in uses.iter_mut().zip(partial) {
                for (edge, count) in src {
                    *dst.entry(edge).or_insert(0) += count;
                }
            }
        }
    } else {
        for coedge in &geometry.coedges {
            let Some(owners) = index
                .loops(coedge.owner_loop.as_str(), StandardIndex)
                .and_then(|loop_| face_bodies.get(loop_.face.as_str()))
            else {
                continue;
            };
            for &owner in owners {
                *uses[owner].entry(coedge.edge.as_str()).or_insert(0) += 1;
            }
        }
    }
    let emit_body = |body: &crate::topology::Body,
                     body_uses: &FastMap<&str, usize>,
                     out: &mut Vec<Finding>| {
        let mut single_edges: Vec<&str> = body_uses
            .iter()
            .filter_map(|(&edge, &count)| (count == 1).then_some(edge))
            .collect();
        single_edges.sort_unstable();
        for edge in single_edges {
            let curved =
                index
                    .edges(edge, StandardIndex)
                    .is_some_and(|record| match &record.carrier {
                        EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _) => {
                            !degenerate.contains(curve.as_str())
                        }
                        EdgeCarrier::Free | EdgeCarrier::Endpoints(_) => false,
                    });
            if curved {
                super::super::record_related_finding(
                    out,
                    Check::ShellTopology,
                    Severity::Warning,
                    edge,
                    &[body.id.as_str()],
                    crate::rule!("topology.edge-used-once-faces-solid-body", "edge is used once by the faces of solid body {}; a solid's faces use each of its edges at least twice", body.id.as_str()),
                );
            }
        }
    };
    if bodies.len() >= 16 && workers > 1 {
        for mut chunk in run_indexed_chunks(bodies.len(), 8, workers, |s, e| {
            let mut local = Vec::new();
            for i in s..e {
                emit_body(bodies[i], &uses[i], &mut local);
            }
            local
        }) {
            findings.append(&mut chunk);
        }
    } else {
        for (body, body_uses) in bodies.iter().zip(&uses) {
            emit_body(body, body_uses, findings);
        }
    }
}

/// A face `Unspecified` with no loops is the only face of its shell, and its surface is no
/// plane, cylinder, or cone, and no placed surface whose basis, through every
/// placement, is one (part 10, Topology and model records; §5.6). Each face
/// is checked by itself: a partial face states no boundary and is not one,
/// and a marked shell does not state how many faces it holds, so only the
/// surface is checked there. A procedural surface is read through its
/// construction, which this rule does not evaluate.
pub(in crate::validate) fn check_loopless_faces(
    index: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    let geometry = &index.ir().geometry;
    let child_lists = index.child_lists();
    for shell in &geometry.shells {
        let faces = child_lists.stated_shell_faces(&shell.id);
        let complete = child_lists.complete_shell_faces(&shell.id).is_some();
        for face in faces.iter().filter(|face| {
            face.loops
                .boundary()
                .is_some_and(crate::topology::FaceBoundary::is_empty)
        }) {
            if complete && faces.len() > 1 {
                record_related_finding(
                    findings,
                    Check::ShellTopology,
                    Severity::Error,
                    face.id.as_str(),
                    &[shell.id.as_str()],
                    crate::rule!(
                        "topology.loopless-face-shares-shell",
                        "a face with no loops shares its shell with {} other face(s); it is the only face of its shell",
                        faces.len() - 1
                    ),
                );
            }
            let kind = index
                .surfaces(face.surface.as_str(), StandardIndex)
                .and_then(|surface| match &surface.geometry {
                    SurfaceGeometry::Solved(solved) => solved.plane_cylinder_or_cone(),
                    SurfaceGeometry::Procedural { .. } => None,
                });
            if let Some(kind) = kind {
                record_finding(
                    findings,
                    Check::ShellTopology,
                    Severity::Error,
                    Some(face.id.as_str()),
                    crate::rule!(
                        "topology.loopless-face-bounded-surface",
                        "a face with no loops lies on a {kind}, which a face bounds with a loop"
                    ),
                );
            }
        }
    }
}

/// A partial face and a marked region, shell, or body are reported at
/// Warning (part 10, Topology and model records).
pub(in crate::validate) fn check_partial_topology(ir: &CadIr, findings: &mut Vec<Finding>) {
    let geometry = &ir.geometry;
    let partial = geometry
        .bodies
        .iter()
        .filter(|body| body.unstated.is_some())
        .map(|body| (body.id.as_str(), "body does not state every region"))
        .chain(
            geometry
                .regions
                .iter()
                .filter(|region| region.unstated.is_some())
                .map(|region| (region.id.as_str(), "region does not state every shell")),
        )
        .chain(
            geometry
                .shells
                .iter()
                .filter(|shell| shell.unstated.is_some())
                .map(|shell| (shell.id.as_str(), "shell does not state every member")),
        )
        .chain(
            geometry
                .faces
                .iter()
                .filter(|face| face.loops.is_partial())
                .map(|face| (face.id.as_str(), "face does not state its boundary in full")),
        );
    for (id, message) in partial {
        record_finding(
            findings,
            Check::TopologyPartial,
            Severity::Warning,
            Some(id),
            crate::rule!("topology.unstated-children", "{message}"),
        );
    }
}

#[cfg(test)]
mod tests;
