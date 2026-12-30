// SPDX-License-Identifier: Apache-2.0
//! Radial-ring, child-list, wire ownership and shell connectivity checks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, insert_unique};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;

use crate::validate::{record_finding, record_related_finding};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::index::identities::BorrowedIdentities;
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::shell_components::{connected_faces, Join};
use cadmpeg_ir::topology::RegionUnstated;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;

const STATUS_UNCLASSIFIED: u8 = 0;
const STATUS_DOES_NOT_CLOSE: u8 = 1;
const STATUS_CROSSES_EDGE: u8 = 2;
const STATUS_CLOSED_OTHER: u8 = 3;
const STATUS_CLOSED_TWO: u8 = 4;

const PARALLEL_THRESHOLD: usize = 8192;

fn ceil_div(num: usize, den: usize) -> usize {
    if num == 0 || den == 0 {
        return 0;
    }
    num.checked_sub(1_usize)
        .and_then(|n| n.checked_div(den))
        .and_then(|q| q.checked_add(1_usize))
        .map_or(num, |q| q)
}

fn run_indexed_chunks<T: Send>(
    total: usize,
    chunk_size: usize,
    workers: usize,
    f: impl Fn(usize, usize) -> T + Sync,
) -> Vec<T> {
    if workers <= 1 || total <= chunk_size {
        return vec![f(0, total)];
    }
    Schedule::at_once(workers).map(ceil_div(total, chunk_size), |at| {
        let Some(start) = at.checked_mul(chunk_size) else {
            return f(total, total);
        };
        let end = start
            .checked_add(chunk_size)
            .map_or(total, |e| e.min(total));
        f(start.min(total), end)
    })
}

pub(in crate::validate) fn check_coedge_pairing(
    ir: &CadIr,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) -> Result<(), CodecError> {
    let coedges = &ir.geometry.coedges;
    let n = coedges.len();
    if n == 0 {
        return Ok(());
    }
    let workers = workers.unwrap_or_else(cadmpeg_core::parallelism);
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
    let resolve_slice = |slice: &[cadmpeg_ir::topology::Coedge]| {
        let mut nexts = Vec::with_capacity(slice.len());
        let mut same = Vec::with_capacity(slice.len());
        for coedge in slice {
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
    let (radial_next, same_edge): (Vec<u32>, Vec<bool>) = if n >= PARALLEL_THRESHOLD && workers > 1
    {
        let chunks = run_indexed_chunks(n, 4096, workers, |start, end| {
            resolve_slice(&coedges[start..end])
        });
        let mut nexts = Vec::with_capacity(n);
        let mut same = Vec::with_capacity(n);
        for (mut c_nexts, mut c_same) in chunks {
            nexts.append(&mut c_nexts);
            same.append(&mut c_same);
        }
        (nexts, same)
    } else {
        resolve_slice(coedges)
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
        } else if let Some(next) = epoch.checked_add(1_u32) {
            epoch = next;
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
                let Some(cycle_len) = path.len().checked_sub(cycle_start) else {
                    return Err(CodecError::malformed("coedge cycle start out of bounds"));
                };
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
                        cadmpeg_ir::rule!(
                            "topology.radial-ring-crosses-edges",
                            "radial ring crosses edges"
                        ),
                    );
                    record_finding(
                        out,
                        Check::CoedgePairing,
                        Severity::Error,
                        owner,
                        cadmpeg_ir::rule!(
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
                        cadmpeg_ir::rule!(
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
                                cadmpeg_ir::rule!(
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

pub(in crate::validate) fn check_wire_topology(
    ir: &CadIr,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) {
    let workers = workers.unwrap_or_else(cadmpeg_core::parallelism);
    let mut coedge_edges: FastSet<&str> =
        HashSet::with_capacity_and_hasher(ir.geometry.coedges.len(), FastBuildHasher::default());
    for coedge in &ir.geometry.coedges {
        coedge_edges.insert(coedge.edge.as_str());
    }
    let edge_cap = ir
        .geometry
        .edges
        .len()
        .checked_mul(2_usize)
        .map_or(ir.geometry.edges.len(), |n| n);
    let mut edge_vertices: FastSet<&str> =
        HashSet::with_capacity_and_hasher(edge_cap, FastBuildHasher::default());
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
    let mut wire_owners: FastMap<&str, Option<()>> = FastMap::default();
    let mut free_owners: FastMap<&str, Option<()>> = FastMap::default();
    for shell in &ir.geometry.shells {
        for edge in shell.wire_edges() {
            insert_unique(&mut wire_owners, edge.as_str(), ());
        }
        for vertex in shell.free_vertices() {
            insert_unique(&mut free_owners, vertex.as_str(), ());
        }
    }
    let emit_shells = |start: usize, end: usize, out: &mut Vec<Finding>| {
        for shell in &ir.geometry.shells[start..end] {
            for edge in shell.wire_edges() {
                if coedge_edges.contains(edge.as_str()) {
                    record_finding(
                        out,
                        Check::WireTopology,
                        Severity::Error,
                        Some(shell.id.as_str()),
                        cadmpeg_ir::rule!(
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
                        cadmpeg_ir::rule!(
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
                && wire_owners.get(edge.id.as_str()) != Some(&Some(()))
            {
                record_finding(
                    out,
                    Check::WireTopology,
                    Severity::Error,
                    Some(edge.id.as_str()),
                    cadmpeg_ir::rule!(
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
            let owner = free_owners.get(vertex.id.as_str());
            if owner == Some(&None)
                || (!edge_vertices.contains(vertex.id.as_str())
                    && !loop_vertices.contains(vertex.id.as_str())
                    && owner.is_none())
            {
                record_finding(
                    out,
                    Check::WireTopology,
                    Severity::Error,
                    Some(vertex.id.as_str()),
                    cadmpeg_ir::rule!(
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
    let owners = ir.geometry.body_owners();
    let bodies_with_faces: FastSet<&BodyId> = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| owners.of_face(face))
        .collect();
    for body in &ir.geometry.bodies {
        if body.kind == cadmpeg_ir::topology::BodyKind::Wire && bodies_with_faces.contains(&body.id)
        {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Warning,
                Some(body.id.as_str()),
                cadmpeg_ir::rule!(
                    "topology.wire-body-contains-faces",
                    "wire body contains faces"
                ),
            );
        }
    }
    check_cage_shells(ir, &owners, findings);
}

/// A subdivision cage belongs to exactly one shell, and a shell whose
/// `members` name a cage names nothing else, holds no face, and is the only
/// shell of its body's only region (§5.6).
fn check_cage_shells(
    ir: &CadIr,
    owners: &cadmpeg_ir::topology::owners::BodyOwners<'_>,
    findings: &mut Vec<Finding>,
) {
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
                cadmpeg_ir::rule!(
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
                cadmpeg_ir::rule!(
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
                cadmpeg_ir::rule!(
                    "topology.cage-shell-holds-faces",
                    "shell holding a subdivision cage holds faces"
                ),
            );
        }
        let only_region = owners
            .body_of_region(&shell.region)
            .is_none_or(|body| body_regions.match_count(body.as_str()) == 1);
        let shared_region =
            !each_region_one_shell && region_shells.match_count(shell.region.as_str()) > 1;
        if shared_region || !only_region {
            record_finding(
                findings,
                Check::WireTopology,
                Severity::Error,
                owner,
                cadmpeg_ir::rule!(
                    "topology.cage-shell-not-only-shell-body",
                    "shell holding a subdivision cage is not the only shell of its body's only region"
                ),
            );
        }
    }
}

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

fn check_reciprocity<'a, P, C, I>(
    (parents, children): (&'a [P], &'a [C]),
    (parent_id, parent_children): (impl Fn(&'a P) -> &'a str, impl Fn(&'a P) -> I),
    (child_id, child_parent): (impl Fn(&'a C) -> &'a str, impl Fn(&'a C) -> &'a str),
    (parent_kind, child_kind): (&str, &str),
    mut on_parent_child: impl FnMut(&'a P, &'a str, &mut Vec<Finding>),
    mut on_child: impl FnMut(&'a C, &mut Vec<Finding>),
) -> (Vec<Finding>, Vec<Finding>)
where
    I: Iterator<Item = &'a str>,
{
    let mut parent_out = Vec::new();
    let mut child_out = Vec::new();
    let mut child_idx: FastMap<&str, u32> =
        HashMap::with_capacity_and_hasher(children.len(), FastBuildHasher::default());
    let mut has_dup = false;
    for (i, child) in children.iter().enumerate() {
        if let Ok(i_u32) = u32::try_from(i) {
            if child_idx.insert(child_id(child), i_u32).is_some() {
                has_dup = true;
            }
        }
    }
    let mut listed: Vec<Option<&str>> = vec![None; children.len()];
    for parent in parents {
        let p_id = parent_id(parent);
        for c_id in parent_children(parent) {
            on_parent_child(parent, c_id, &mut parent_out);
            if let Some(&idx) = child_idx.get(c_id) {
                let slot = index_from_u32(idx);
                listed[slot] = Some(p_id);
                if child_parent(&children[slot]) != p_id {
                    reciprocity_error(&mut parent_out, p_id, child_kind, c_id);
                }
            }
        }
    }
    for (i, child) in children.iter().enumerate() {
        let c_id = child_id(child);
        let slot = if has_dup {
            child_idx.get(c_id).copied().map_or(i, index_from_u32)
        } else {
            i
        };
        if listed[slot] != Some(child_parent(child)) {
            unlisted_error(&mut child_out, c_id, parent_kind, child_parent(child));
        }
        on_child(child, &mut child_out);
    }
    (parent_out, child_out)
}

pub(in crate::validate) fn check_child_list_reciprocity(
    ir: &CadIr,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) {
    let run_regions_shells = || {
        let mut small = Vec::with_capacity(8);
        let mut large: FastSet<&str> = FastSet::default();
        let mut current_region: Option<(&str, bool)> = None;
        let mut member_small = Vec::with_capacity(8);
        let mut member_large: FastSet<&str> = FastSet::default();
        check_reciprocity(
            (&ir.geometry.regions, &ir.geometry.shells),
            (
                |r| r.id.as_str(),
                |r| r.stated_shells().map(cadmpeg_ir::ids::ShellId::as_str),
            ),
            (|s| s.id.as_str(), |s| s.region.as_str()),
            ("region", "shell"),
            |region, s_id, parent_out| {
                let r_id = region.id.as_str();
                if current_region.map(|(id, _)| id) != Some(r_id) {
                    let marked = matches!(
                        region.unstated,
                        Some(RegionUnstated::Exterior { .. } | RegionUnstated::Unclassified { .. })
                    );
                    let use_large = marked && region.stated_shells().nth(8).is_some();
                    if marked {
                        if use_large {
                            large.clear();
                        } else {
                            small.clear();
                        }
                    }
                    current_region = Some((r_id, marked && use_large));
                    if marked && dup_check(s_id, &mut small, &mut large, use_large) {
                        record_finding(
                            parent_out,
                            Check::ReferentialIntegrity,
                            Severity::Error,
                            Some(r_id),
                            cadmpeg_ir::rule!(
                                "topology.region-mark-names-shell-twice-one",
                                "region's mark names shell `{s_id}` twice, or one its `shells` names"
                            ),
                        );
                    }
                    return;
                }
                let marked = matches!(
                    region.unstated,
                    Some(RegionUnstated::Exterior { .. } | RegionUnstated::Unclassified { .. })
                );
                let use_large = current_region.is_some_and(|(_, ul)| ul);
                if marked && dup_check(s_id, &mut small, &mut large, use_large) {
                    record_finding(
                        parent_out,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(r_id),
                        cadmpeg_ir::rule!(
                            "topology.region-mark-names-shell-twice-one",
                            "region's mark names shell `{s_id}` twice, or one its `shells` names"
                        ),
                    );
                }
            },
            |shell, child_out| {
                let m_len = shell.members.len();
                if m_len > 1 {
                    let use_large = m_len > 8;
                    if use_large {
                        member_large.clear();
                    } else {
                        member_small.clear();
                    }
                    for member in shell
                        .members
                        .iter()
                        .map(cadmpeg_ir::topology::ShellMember::as_str)
                    {
                        if dup_check(member, &mut member_small, &mut member_large, use_large) {
                            record_finding(
                                child_out,
                                Check::WireTopology,
                                Severity::Error,
                                Some(shell.id.as_str()),
                                cadmpeg_ir::rule!(
                                    "topology.shell-lists-member-more-once",
                                    "shell lists member `{member}` more than once"
                                ),
                            );
                        }
                    }
                }
            },
        )
    };

    let run_faces_loops = || {
        let mut small = Vec::with_capacity(8);
        let mut large: FastSet<&str> = FastSet::default();
        let mut current_face: Option<(&str, bool)> = None;
        check_reciprocity(
            (&ir.geometry.faces, &ir.geometry.loops),
            (
                |f| f.id.as_str(),
                |f| f.loops.stated().map(cadmpeg_ir::ids::LoopId::as_str),
            ),
            (|l| l.id.as_str(), |l| l.face.as_str()),
            ("face", "loop"),
            |face, l_id, parent_out| {
                let f_id = face.id.as_str();
                let use_large = if current_face.map(|(id, _)| id) == Some(f_id) {
                    current_face.is_some_and(|(_, ul)| ul)
                } else {
                    let ul = face.loops.stated().nth(8).is_some();
                    if ul {
                        large.clear();
                    } else {
                        small.clear();
                    }
                    current_face = Some((f_id, ul));
                    ul
                };
                if dup_check(l_id, &mut small, &mut large, use_large) {
                    record_finding(
                        parent_out,
                        Check::ReferentialIntegrity,
                        Severity::Error,
                        Some(f_id),
                        cadmpeg_ir::rule!(
                            "topology.face-lists-loop-more-once",
                            "face lists loop `{l_id}` more than once"
                        ),
                    );
                }
            },
            |_, _| {},
        )
    };

    let run_loops_coedges = || {
        check_reciprocity(
            (&ir.geometry.loops, &ir.geometry.coedges),
            (
                |l| l.id.as_str(),
                |l| l.coedges().iter().map(cadmpeg_ir::ids::CoedgeId::as_str),
            ),
            (|c| c.id.as_str(), |c| c.owner_loop.as_str()),
            ("loop", "coedge"),
            |_, _, _| {},
            |_, _| {},
        )
    };

    let total = ir
        .geometry
        .coedges
        .len()
        .checked_add(ir.geometry.loops.len())
        .and_then(|n| n.checked_add(ir.geometry.faces.len()));
    let workers = workers.unwrap_or_else(cadmpeg_core::parallelism);
    let checks: [&(dyn Fn() -> (Vec<Finding>, Vec<Finding>) + Sync); 3] =
        [&run_regions_shells, &run_faces_loops, &run_loops_coedges];
    let found = Schedule::at_once(workers)
        .when(total.is_none_or(|n| n >= 4096))
        .map(checks.len(), |at| checks[at]());
    let (parents, children): (Vec<_>, Vec<_>) = found.into_iter().unzip();
    findings.extend(parents.into_iter().chain(children).flatten());
}

fn reciprocity_error(findings: &mut Vec<Finding>, owner: &str, kind: &str, child: &str) {
    crate::validate::record_error(
        findings,
        Check::ReferentialIntegrity,
        owner,
        cadmpeg_ir::rule!(
            "topology.lists-parent-another-record",
            "lists {kind} `{child}`, whose parent is another record"
        ),
    );
}

fn unlisted_error(findings: &mut Vec<Finding>, child: &str, kind: &str, parent: &str) {
    crate::validate::record_error(
        findings,
        Check::ReferentialIntegrity,
        child,
        cadmpeg_ir::rule!(
            "topology.not-listed",
            "is not listed by its {kind} `{parent}`"
        ),
    );
}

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
                cadmpeg_ir::rule!(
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
                cadmpeg_ir::rule!(
                    "topology.coedge-edge-no-vertex-must-only",
                    "coedge of an edge with no vertex must be the only coedge of its loop"
                ),
            );
        }
    }
}

pub(in crate::validate) fn check_shell_connectivity(
    index: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
) {
    let geometry = &index.ir().geometry;
    let groups = connected_faces(
        &geometry.faces,
        &geometry.loops,
        &geometry.coedges,
        &geometry.edges,
        Join::EdgeOrVertex,
    );
    let groups: FastMap<&str, usize> = geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .zip(groups)
        .collect();
    let child_lists = index.child_lists();
    for shell in &geometry.shells {
        let Some(faces) = child_lists.complete_shell_faces(&shell.id) else {
            continue;
        };
        let bounded = faces
            .iter()
            .all(|face| face.loops.boundary().is_some_and(|loops| !loops.is_empty()));
        let mut groups = faces.iter().map(|face| groups[face.id.as_str()]);
        let first = groups.next();
        if bounded && groups.any(|group| Some(group) != first) {
            record_finding(
                findings,
                Check::ShellTopology,
                Severity::Error,
                Some(shell.id.as_str()),
                cadmpeg_ir::rule!(
                    "topology.shell-faces-disconnected-through-shared-edges",
                    "shell faces are disconnected through shared edges or vertices"
                ),
            );
        }
    }
}

pub(in crate::validate) fn check_solid_edge_uses(
    index: &ModelIndex<'_>,
    findings: &mut Vec<Finding>,
    workers: Option<usize>,
) {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::{BodyKind, EdgeCarrier};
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
        let Some(shells) = child_lists.complete_body_shells(&body.id) else {
            continue;
        };
        faces.clear();
        for shell in shells.into_iter().flatten() {
            let held = child_lists.stated_shell_faces(shell).iter();
            faces.extend(held.map(|face| face.id.as_str()));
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
    let mut uses: Vec<FastMap<&str, Option<()>>> =
        (0..bodies.len()).map(|_| FastMap::default()).collect();
    for coedge in &geometry.coedges {
        let Some(owners) = index
            .loops(coedge.owner_loop.as_str(), StandardIndex)
            .and_then(|loop_| face_bodies.get(loop_.face.as_str()))
        else {
            continue;
        };
        for &owner in owners {
            insert_unique(&mut uses[owner], coedge.edge.as_str(), ());
        }
    }
    let emit_body = |body: &cadmpeg_ir::topology::Body,
                     body_uses: &FastMap<&str, Option<()>>,
                     out: &mut Vec<Finding>| {
        let mut single_edges: Vec<&str> = body_uses
            .iter()
            .filter_map(|(&edge, once)| once.map(|()| edge))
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
                    cadmpeg_ir::rule!("topology.edge-used-once-faces-solid-body", "edge is used once by the faces of solid body {}; a solid's faces use each of its edges at least twice", body.id.as_str()),
                );
            }
        }
    };
    let workers = workers.unwrap_or_else(cadmpeg_core::parallelism);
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
                .is_some_and(cadmpeg_ir::topology::FaceBoundary::is_empty)
        }) {
            if complete && faces.len() > 1 {
                record_related_finding(
                    findings,
                    Check::ShellTopology,
                    Severity::Error,
                    face.id.as_str(),
                    &[shell.id.as_str()],
                    cadmpeg_ir::rule!(
                        "topology.loopless-face-shares-shell",
                        "a face with no loops shares its shell with {} other face(s); it is the only face of its shell",
                        faces.len().checked_sub(1_usize).map_or(0_usize, |n| n)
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
                    cadmpeg_ir::rule!(
                        "topology.loopless-face-bounded-surface",
                        "a face with no loops lies on a {kind}, which a face bounds with a loop"
                    ),
                );
            }
        }
    }
}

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
            cadmpeg_ir::rule!("topology.unstated-children", "{message}"),
        );
    }
}

#[cfg(test)]
mod tests;
