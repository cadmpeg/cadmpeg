// SPDX-License-Identifier: Apache-2.0
//! The primary topology one transmit stream states beyond the face graph.

use std::collections::{BTreeMap, BTreeSet};

use crate::records::{node_type, PrimaryRecords};

pub(crate) struct PrimaryWireShell {
    pub(crate) shell_xmt: u32,
    pub(crate) body_xmt: u32,
    pub(crate) region_xmt: Option<u32>,
    pub(crate) pos: usize,
    pub(crate) edges: Vec<(u32, u32)>,
    pub(crate) vertices: Vec<u32>,
}

/// One GROUP record and the owner identities of its member records.
pub struct PrimaryGroup {
    pub(crate) node_id: u32,
    pub(crate) kind: u8,
    pub(crate) pos: usize,
    pub(crate) members: Vec<u32>,
}

/// The primary topology material one transmit stream states beyond the face graph.
#[derive(Default)]
pub struct PrimaryExtras {
    pub(crate) wire_bodies: BTreeSet<u32>,
    pub(crate) wire_shells: Vec<PrimaryWireShell>,
    pub(crate) coedge_curves: Vec<(u32, u32)>,
    pub(crate) unserialized_pcurves: BTreeSet<u32>,
    /// GROUP records with their member owner identities.
    pub groups: Vec<PrimaryGroup>,
    pub(crate) faceless_solid_regions: Vec<(u32, u32)>,
}

/// Read wire topology and groups from a framed primary stream.
#[must_use]
pub fn extras_from_records(primary: &PrimaryRecords<'_>) -> PrimaryExtras {
    let mut body_types = BTreeMap::<u32, u8>::new();
    let mut edges = BTreeMap::<u32, (u32, Option<u32>)>::new();
    let mut vertex_nodes = BTreeMap::<u32, (Option<u32>, Option<u32>)>::new();
    let mut coedge_curves = Vec::new();
    let mut unserialized_pcurves = BTreeSet::new();
    let mut shells = Vec::<(
        u32,
        usize,
        Option<u32>,
        Option<u32>,
        Option<u32>,
        Option<u32>,
    )>::new();
    let mut groups = BTreeMap::<u32, (u32, u8, usize)>::new();
    let mut faceless_solid_regions = Vec::new();
    let mut members = BTreeMap::<u32, Vec<u32>>::new();
    for node in primary.nodes() {
        match node.kind() {
            node_type::BODY => {
                if let Some(kind) = node
                    .byte("body_type")
                    .or_else(|| node.integer("body_type").and_then(|v| u8::try_from(v).ok()))
                {
                    body_types.insert(node.index(), kind);
                }
            }
            node_type::EDGE => {
                let node_id = node.integer("node_id").unwrap_or(0);
                edges.insert(node.index(), (node_id, node.pointer("next")));
            }
            node_type::VERTEX => {
                vertex_nodes.insert(
                    node.index(),
                    (
                        node.pointer("owner").filter(|owner| *owner != 1),
                        node.pointer("next"),
                    ),
                );
            }
            node_type::FIN => {
                if let Some(curve) = node.pointer("curve").filter(|curve| *curve != 1) {
                    coedge_curves.push((node.index(), curve));
                }
            }
            node_type::SP_CURVE => {
                if node.pointer("b_curve").is_none_or(|b_curve| b_curve == 1) {
                    unserialized_pcurves.insert(node.index());
                }
            }
            node_type::REGION => {
                let headless = node.pointer("shell").is_none_or(|shell| shell == 1);
                if let (true, Some(b'S'), Some(body)) = (
                    headless,
                    node.char("type"),
                    node.pointer("body").filter(|body| *body != 1),
                ) {
                    faceless_solid_regions.push((node.index(), body));
                }
            }
            node_type::SHELL => {
                shells.push((
                    node.index(),
                    node.range().start,
                    node.pointer("body"),
                    node.pointer("region"),
                    node.pointer("edge"),
                    node.pointer("vertex"),
                ));
            }
            node_type::GROUP => {
                groups.insert(
                    node.index(),
                    (
                        node.integer("node_id").unwrap_or(0),
                        node.byte("type").unwrap_or(0),
                        node.range().start,
                    ),
                );
            }
            node_type::MEMBER_OF_GROUP => {
                if let (Some(owning), Some(owner)) =
                    (node.pointer("owning_feature"), node.pointer("owner"))
                {
                    members.entry(owning).or_default().push(owner);
                }
            }
            _ => {}
        }
    }
    let wire_bodies = body_types
        .into_iter()
        .filter(|(_, kind)| {
            crate::records::stored_body_kind(*kind) == Some(cadmpeg_ir::topology::BodyKind::Wire)
        })
        .map(|(xmt, _)| xmt)
        .collect();
    let mut wire_shells = Vec::new();
    for (shell_xmt, pos, body, region, head, vertex_head) in shells {
        let Some(body_xmt) = body.filter(|body| *body != 1) else {
            continue;
        };
        let mut chain = Vec::new();
        let mut visited = BTreeSet::new();
        let mut at = head;
        while let Some(xmt) = at.filter(|xmt| *xmt != 1) {
            if !visited.insert(xmt) {
                break;
            }
            let Some((node_id, next)) = edges.get(&xmt) else {
                break;
            };
            chain.push((*node_id, xmt));
            at = *next;
        }
        let mut vertices = Vec::new();
        let mut vertex_visited = BTreeSet::new();
        let mut at = vertex_head;
        while let Some(xmt) = at.filter(|xmt| *xmt != 1) {
            if !vertex_visited.insert(xmt) {
                break;
            }
            let Some((_, next)) = vertex_nodes.get(&xmt) else {
                break;
            };
            vertices.push(xmt);
            at = *next;
        }
        if vertices
            .first()
            .and_then(|head| vertex_nodes.get(head))
            .is_some_and(|(owner, _)| *owner == Some(shell_xmt))
        {
            vertices.retain(|vertex| {
                vertex_nodes
                    .get(vertex)
                    .is_some_and(|(owner, _)| *owner == Some(shell_xmt))
            });
        }
        if chain.is_empty() && vertices.is_empty() {
            continue;
        }
        wire_shells.push(PrimaryWireShell {
            shell_xmt,
            body_xmt,
            region_xmt: region.filter(|region| *region != 1),
            pos,
            edges: chain,
            vertices,
        });
    }
    let groups = groups
        .into_iter()
        .map(|(xmt, (node_id, kind, pos))| PrimaryGroup {
            node_id,
            kind,
            pos,
            members: members.remove(&xmt).unwrap_or_default(),
        })
        .collect();
    PrimaryExtras {
        wire_bodies,
        wire_shells,
        coedge_curves,
        unserialized_pcurves,
        groups,
        faceless_solid_regions,
    }
}

#[cfg(test)]
mod tests;
