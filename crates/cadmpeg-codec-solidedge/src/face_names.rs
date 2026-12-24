// SPDX-License-Identifier: Apache-2.0
//! Persistent Parasolid moniker and producer attributes (`MONIKER/*`,
//! `SolidEdge/MNKR_ATTR_CID`), projected into `Design.names` and used to
//! state `TopoName::Bounded` edge picks and face picks (`docs/formats/solidedge.md`
//! §7.6 and §12.1).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NameEntry, NameKind, NativeName, NativeNameValue, TopoName};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::refs::{EntityRef, Member};
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::ids::{EdgeId, FaceId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::records::{node_type as kind, PrimaryRecords};

use crate::brep;
use crate::features::feature_id;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::monikers::{
    format_guid, parse_edge_moniker, parse_face_moniker, parse_guid_ascii, GUID_BYTES,
};

const GUID_TABLE_DEF: &[u8] = b"MONIKER/GUID_TABLE_ATTRIB";
const MONIKER_DATA_DEF: &[u8] = b"MONIKER/MONIKER_DATA_ATTRIB";
const PRODUCER_CID_DEF: &[u8] = b"SolidEdge/MNKR_ATTR_CID";
const GUID_TAG_SE: &[u8] = b"SE";

/// One resolved persistent moniker pair `(guid, index)`.
type MonikerPair = ([u8; GUID_BYTES], u32);

/// Persistent attributes attached to one face in a Parasolid partition.
#[derive(Debug, Default)]
struct FaceAttrs {
    monikers: BTreeSet<MonikerPair>,
    producers: BTreeSet<u32>,
    link_features: bool,
}

/// Persistent moniker and producer attributes read from one Parasolid stream.
#[derive(Debug, Default)]
pub(crate) struct PartitionNames {
    faces: BTreeMap<FaceId, FaceAttrs>,
    edges: BTreeMap<EdgeId, BTreeSet<MonikerPair>>,
    vertices: BTreeMap<VertexId, BTreeSet<MonikerPair>>,
    by_moniker: BTreeMap<MonikerPair, Vec<FaceId>>,
}

/// Persistent attributes aggregated over every admitted body stream of a
/// document.
#[derive(Debug, Default)]
pub(crate) struct BodyNames {
    faces: BTreeMap<FaceId, FaceAttrs>,
    edges: BTreeMap<EdgeId, BTreeSet<MonikerPair>>,
    vertices: BTreeMap<VertexId, BTreeSet<MonikerPair>>,
    by_moniker: BTreeMap<MonikerPair, Vec<FaceId>>,
}

impl BodyNames {
    pub(crate) fn extend(&mut self, part: PartitionNames) {
        self.faces.extend(part.faces);
        self.edges.extend(part.edges);
        self.vertices.extend(part.vertices);
        for (pair, faces) in part.by_moniker {
            self.by_moniker.entry(pair).or_default().extend(faces);
        }
    }
}

fn ptr(node: Node<'_>, field: &str) -> Option<u32> {
    node.pointer(field).filter(|index| *index > 1)
}

fn attr_def_name(nodes: &BTreeMap<u32, Node<'_>>, attribute: Node<'_>) -> Option<Vec<u8>> {
    let definition = ptr(attribute, "definition").and_then(|index| nodes.get(&index))?;
    if definition.kind() != kind::ATTRIB_DEF {
        return None;
    }
    let key = ptr(*definition, "identifier").and_then(|index| nodes.get(&index))?;
    (key.kind() == kind::ATT_DEF_ID)
        .then(|| key.chars("string"))
        .flatten()
}

fn follow_chain(nodes: &BTreeMap<u32, Node<'_>>, start: Option<u32>, link: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cur = start;
    while let Some(index) = cur.filter(|index| seen.insert(*index)) {
        let Some(node) = nodes.get(&index).copied() else {
            break;
        };
        out.push(index);
        cur = ptr(node, link);
    }
    out
}

type EntityBodyMaps = (
    BTreeMap<u32, u32>,
    BTreeMap<u32, BTreeSet<u32>>,
    BTreeMap<u32, BTreeSet<u32>>,
);

/// Map faces to their owning body node, and edges and vertices to the body
/// nodes that own them.
fn entity_bodies(nodes: &BTreeMap<u32, Node<'_>>) -> EntityBodyMaps {
    let mut body_shells: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for region in nodes.values().copied().filter(|n| n.kind() == kind::REGION) {
        if let Some(body) = ptr(region, "body") {
            let shells = follow_chain(nodes, ptr(region, "shell"), "next");
            body_shells.entry(body).or_default().extend(shells);
        }
    }
    for body in nodes.values().copied().filter(|n| n.kind() == kind::BODY) {
        let shells = follow_chain(nodes, ptr(body, "shell"), "next");
        body_shells.entry(body.index()).or_default().extend(shells);
    }
    let mut face_body = BTreeMap::new();
    let mut edge_bodies: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    let mut vertex_bodies: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for (body, shells) in body_shells {
        for shell in shells {
            let Some(shell_node) = nodes.get(&shell).copied() else {
                continue;
            };
            for edge in follow_chain(nodes, ptr(shell_node, "edge"), "next") {
                edge_bodies.entry(edge).or_default().insert(body);
                let Some(edge_node) = nodes.get(&edge).copied() else {
                    continue;
                };
                for fin in follow_chain(nodes, ptr(edge_node, "halfedge"), "other") {
                    let Some(fin_node) = nodes.get(&fin).copied() else {
                        continue;
                    };
                    if let Some(vertex) = ptr(fin_node, "vertex") {
                        vertex_bodies.entry(vertex).or_default().insert(body);
                    }
                }
            }
            for vertex in follow_chain(nodes, ptr(shell_node, "vertex"), "next") {
                vertex_bodies.entry(vertex).or_default().insert(body);
            }
            for face in follow_chain(nodes, ptr(shell_node, "face"), "next") {
                face_body.entry(face).or_insert(body);
                let Some(face_node) = nodes.get(&face).copied() else {
                    continue;
                };
                for lp in follow_chain(nodes, ptr(face_node, "loop"), "next") {
                    let Some(lp_node) = nodes.get(&lp).copied() else {
                        continue;
                    };
                    for fin in follow_chain(nodes, ptr(lp_node, "halfedge"), "forward") {
                        let Some(fin_node) = nodes.get(&fin).copied() else {
                            continue;
                        };
                        if let Some(edge) = ptr(fin_node, "edge") {
                            edge_bodies.entry(edge).or_default().insert(body);
                        }
                        if let Some(vertex) = ptr(fin_node, "vertex") {
                            vertex_bodies.entry(vertex).or_default().insert(body);
                        }
                    }
                }
            }
        }
    }
    (face_body, edge_bodies, vertex_bodies)
}

fn single_int(nodes: &BTreeMap<u32, Node<'_>>, field_id: u32) -> Option<u32> {
    if field_id <= 1 {
        return None;
    }
    let node = nodes.get(&field_id).copied()?;
    if node.kind() != kind::INT_VALUES {
        return None;
    }
    let values = node.integers("values")?;
    (values.len() == 1).then_some(values[0])
}

/// Read `MONIKER/GUID_TABLE_ATTRIB`, `MONIKER/MONIKER_DATA_ATTRIB`, and
/// `SolidEdge/MNKR_ATTR_CID` from a primary Parasolid partition or transmit
/// stream. When `link_features` is `false` (embedded documents), producer
/// identifiers are skipped because they belong to the embedded document's
/// feature cluster.
pub(crate) fn read_partition(
    records: &PrimaryRecords<'_>,
    stream: u32,
    link_features: bool,
) -> PartitionNames {
    let nodes: BTreeMap<u32, Node<'_>> = records.nodes().map(|node| (node.index(), node)).collect();
    let (face_body, edge_bodies, vertex_bodies) = entity_bodies(&nodes);
    let mut guid_tables: BTreeMap<u32, BTreeMap<u32, Option<[u8; GUID_BYTES]>>> = BTreeMap::new();
    let mut raw_face_monikers: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut raw_edge_monikers: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut raw_vertex_monikers: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut raw_face_cids: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();

    for attribute in nodes
        .values()
        .copied()
        .filter(|node| node.kind() == kind::ATTRIBUTE)
    {
        let Some(name) = attr_def_name(&nodes, attribute) else {
            continue;
        };
        let Some(owner) = ptr(attribute, "owner") else {
            continue;
        };
        let Some(owner_node) = nodes.get(&owner).copied() else {
            continue;
        };
        let fields = attribute.pointer_list("fields").unwrap_or_default();
        match name.as_slice() {
            GUID_TABLE_DEF if owner_node.kind() == kind::BODY && fields.len() >= 3 => {
                let (Some(gnode), Some(tnode)) = (nodes.get(&fields[0]), nodes.get(&fields[1]))
                else {
                    continue;
                };
                if gnode.kind() != kind::CHAR_VALUES
                    || tnode.kind() != kind::CHAR_VALUES
                    || tnode.chars("values").as_deref() != Some(GUID_TAG_SE)
                {
                    continue;
                }
                let (Some(guid_raw), Some(index)) =
                    (gnode.chars("values"), single_int(&nodes, fields[2]))
                else {
                    continue;
                };
                let Some(guid) = parse_guid_ascii(&guid_raw) else {
                    continue;
                };
                guid_tables
                    .entry(owner)
                    .or_default()
                    .entry(index)
                    .and_modify(|slot| {
                        if *slot != Some(guid) {
                            *slot = None;
                        }
                    })
                    .or_insert(Some(guid));
            }
            MONIKER_DATA_DEF if fields.len() >= 2 => {
                if fields.get(2).is_some_and(|&third| third > 1) {
                    continue;
                }
                let (Some(gi), Some(fi)) =
                    (single_int(&nodes, fields[0]), single_int(&nodes, fields[1]))
                else {
                    continue;
                };
                match owner_node.kind() {
                    kind::FACE => raw_face_monikers.entry(owner).or_default().push((gi, fi)),
                    kind::EDGE => raw_edge_monikers.entry(owner).or_default().push((gi, fi)),
                    kind::VERTEX => raw_vertex_monikers.entry(owner).or_default().push((gi, fi)),
                    _ => {}
                }
            }
            PRODUCER_CID_DEF
                if link_features && owner_node.kind() == kind::FACE && !fields.is_empty() =>
            {
                if let Some(cid) = single_int(&nodes, fields[0]) {
                    raw_face_cids.entry(owner).or_default().insert(cid);
                }
            }
            _ => {}
        }
    }

    let lookup_body = |body: u32, gi: u32| -> Option<[u8; GUID_BYTES]> {
        guid_tables.get(&body)?.get(&gi).copied().flatten()
    };
    let lookup_bodies = |bodies: &BTreeSet<u32>, gi: u32| -> Option<[u8; GUID_BYTES]> {
        let mut found: Option<[u8; GUID_BYTES]> = None;
        for &body in bodies {
            let Some(guid) = lookup_body(body, gi) else {
                continue;
            };
            if let Some(existing) = found {
                if existing != guid {
                    return None;
                }
            } else {
                found = Some(guid);
            }
        }
        found
    };

    let mut out = PartitionNames::default();
    for (face_node, pairs) in raw_face_monikers {
        let id = brep::face_id(stream, face_node);
        let Some(&body) = face_body.get(&face_node) else {
            continue;
        };
        let entry = out.faces.entry(id.clone()).or_insert_with(|| FaceAttrs {
            monikers: BTreeSet::new(),
            producers: BTreeSet::new(),
            link_features,
        });
        for (gi, fi) in pairs {
            if let Some(guid) = lookup_body(body, gi) {
                entry.monikers.insert((guid, fi));
                out.by_moniker
                    .entry((guid, fi))
                    .or_default()
                    .push(id.clone());
            }
        }
    }
    for (face_node, cids) in raw_face_cids {
        let id = brep::face_id(stream, face_node);
        let entry = out.faces.entry(id).or_insert_with(|| FaceAttrs {
            monikers: BTreeSet::new(),
            producers: BTreeSet::new(),
            link_features,
        });
        entry.producers.extend(cids);
    }
    for (edge_node, pairs) in raw_edge_monikers {
        let Some(bodies) = edge_bodies.get(&edge_node) else {
            continue;
        };
        let mut resolved = BTreeSet::new();
        for (gi, fi) in pairs {
            if let Some(guid) = lookup_bodies(bodies, gi) {
                resolved.insert((guid, fi));
            }
        }
        if !resolved.is_empty() {
            out.edges.insert(brep::edge_id(stream, edge_node), resolved);
        }
    }
    for (vertex_node, pairs) in raw_vertex_monikers {
        let Some(bodies) = vertex_bodies.get(&vertex_node) else {
            continue;
        };
        let mut resolved = BTreeSet::new();
        for (gi, fi) in pairs {
            if let Some(guid) = lookup_bodies(bodies, gi) {
                resolved.insert((guid, fi));
            }
        }
        if !resolved.is_empty() {
            out.vertices
                .insert(brep::vertex_id(stream, vertex_node), resolved);
        }
    }
    out
}

fn format_monikers(monikers: &BTreeSet<MonikerPair>) -> Option<NativeName> {
    if monikers.is_empty() {
        return None;
    }
    let text = monikers
        .iter()
        .map(|(guid, index)| format!("{}:{index}", format_guid(guid)))
        .collect::<Vec<_>>()
        .join(",");
    Some(NativeName::text(
        cadmpeg_ir::codec_id!("solidedge"),
        NonBlankString::new(text)?,
    ))
}

fn is_blend_operation(operation: &FeatureOperation) -> bool {
    matches!(
        operation,
        FeatureOperation::Fillet(_)
            | FeatureOperation::Chamfer(_)
            | FeatureOperation::Unresolved {
                family: OperationFamily::Fillet | OperationFamily::Chamfer,
                ..
            }
    )
}

fn face_topo_name(feature: FeatureId, is_blend: bool) -> TopoName {
    if is_blend {
        TopoName::Blend {
            feature,
            between: Vec::new(),
            index: None,
        }
    } else {
        TopoName::Generated {
            kind: NameKind::Face,
            feature,
            role: None,
            generator: None,
            index: None,
        }
    }
}

fn mentioned_features(name: &TopoName) -> Vec<&FeatureId> {
    let mut out = Vec::new();
    let mut stack = vec![name];
    while let Some(cur) = stack.pop() {
        match cur {
            TopoName::Generated { feature, .. }
            | TopoName::Blend { feature, .. }
            | TopoName::Instance { feature, .. }
            | TopoName::Modified { feature, .. } => out.push(feature),
            TopoName::Split { feature, from, .. } => {
                out.extend(feature.as_ref());
                stack.push(from);
            }
            TopoName::Merged { feature, from } => {
                out.extend(feature.as_ref());
                stack.extend(from);
            }
            TopoName::Bounded { faces, ends, .. } => {
                stack.extend(faces);
                stack.extend(ends);
            }
            TopoName::Meeting { faces, .. } => stack.extend(faces),
            TopoName::Root { .. } => {}
        }
    }
    out
}

/// What one moniker face list resolves to at a feature's input.
enum SideState {
    /// Every referenced surviving face agrees on one structured name built
    /// solely from features strictly before the selecting feature.
    Named(TopoName),
    /// No referenced face survives in the final body.
    Missing,
    /// At least one surviving face exists, but its structured name is absent,
    /// ambiguous, or mentions a feature not strictly before the selecting
    /// feature.
    Unresolved,
}

fn resolve_face_list(
    guids: &[[u8; GUID_BYTES]],
    pairs: &[(u32, u32)],
    names: &BodyNames,
    surviving_faces: &BTreeSet<FaceId>,
    face_topo: &BTreeMap<FaceId, TopoName>,
    feature_order: &BTreeMap<FeatureId, usize>,
    feature_pos: usize,
) -> SideState {
    let mut matched = BTreeSet::new();
    for &(gi, fi) in pairs {
        let Some(guid) = usize::try_from(gi).ok().and_then(|i| guids.get(i)) else {
            return SideState::Unresolved;
        };
        if let Some(faces) = names.by_moniker.get(&(*guid, fi)) {
            for face in faces {
                if surviving_faces.contains(face) {
                    matched.insert(face.clone());
                }
            }
        }
    }
    if matched.is_empty() {
        return SideState::Missing;
    }
    let mut agreed: Option<TopoName> = None;
    for face in matched {
        let Some(name) = face_topo.get(&face) else {
            return SideState::Unresolved;
        };
        let earlier = mentioned_features(name)
            .into_iter()
            .all(|fid| feature_order.get(fid).is_some_and(|&pos| pos < feature_pos));
        if !earlier {
            return SideState::Unresolved;
        }
        match &agreed {
            None => agreed = Some(name.clone()),
            Some(existing) if existing == name => {}
            Some(_) => return SideState::Unresolved,
        }
    }
    agreed.map_or(SideState::Unresolved, SideState::Named)
}

fn resolve_edge_pick(
    pick: &mut Picked,
    names: &BodyNames,
    surviving_faces: &BTreeSet<FaceId>,
    face_topo: &BTreeMap<FaceId, TopoName>,
    feature_order: &BTreeMap<FeatureId, usize>,
    feature_pos: usize,
) -> bool {
    let Some(NativeName {
        value: NativeNameValue::Bytes(raw),
        ..
    }) = &pick.native
    else {
        return false;
    };
    let Some(parsed) = parse_edge_moniker(&raw.0) else {
        return false;
    };
    let side0 = resolve_face_list(
        &parsed.guids,
        &parsed.sides[0],
        names,
        surviving_faces,
        face_topo,
        feature_order,
        feature_pos,
    );
    let side1 = resolve_face_list(
        &parsed.guids,
        &parsed.sides[1],
        names,
        surviving_faces,
        face_topo,
        feature_order,
        feature_pos,
    );
    match (side0, side1) {
        (SideState::Named(a), SideState::Named(b)) => {
            pick.target = PickTarget::Entity(TopoName::Bounded {
                faces: BTreeSet::from([a, b]),
                ends: BTreeSet::new(),
                index: None,
            });
            false
        }
        (SideState::Named(a), SideState::Missing) | (SideState::Missing, SideState::Named(a)) => {
            pick.target = PickTarget::Entity(TopoName::Bounded {
                faces: BTreeSet::from([a]),
                ends: BTreeSet::new(),
                index: None,
            });
            true
        }
        (SideState::Missing | SideState::Unresolved, SideState::Missing)
        | (SideState::Missing, SideState::Unresolved) => true,
        (SideState::Named(_) | SideState::Unresolved, SideState::Unresolved)
        | (SideState::Unresolved, SideState::Named(_)) => false,
    }
}

fn resolve_face_pick(
    pick: &mut Picked,
    names: &BodyNames,
    surviving_faces: &BTreeSet<FaceId>,
    face_topo: &BTreeMap<FaceId, TopoName>,
    feature_order: &BTreeMap<FeatureId, usize>,
    feature_pos: usize,
) -> bool {
    let Some(NativeName {
        value: NativeNameValue::Bytes(raw),
        ..
    }) = &pick.native
    else {
        return false;
    };
    let Some(parsed) = parse_face_moniker(&raw.0) else {
        return false;
    };
    match resolve_face_list(
        &parsed.guids,
        &parsed.pairs,
        names,
        surviving_faces,
        face_topo,
        feature_order,
        feature_pos,
    ) {
        SideState::Named(name) => {
            pick.target = PickTarget::Entity(name);
            false
        }
        SideState::Missing => true,
        SideState::Unresolved => false,
    }
}

fn for_each_named_pick<O: cadmpeg_ir::design::selection::MemberOrder>(
    selection: &mut Selection<O>,
    mut f: impl FnMut(&mut Picked),
) {
    let Picks::Named(members) = std::mem::replace(&mut selection.picks, Picks::Unread) else {
        return;
    };
    let original = members.into_vec();
    let mut updated = original.clone();
    for pick in &mut updated {
        f(pick);
    }
    let final_items = cadmpeg_ir::design::selection::Members::new(updated)
        .or_else(|_| cadmpeg_ir::design::selection::Members::new(original));
    if let Ok(rebuilt) = final_items {
        selection.picks = Picks::Named(rebuilt);
    }
}

/// Populate `Design.names` from Parasolid moniker and producer attributes, and
/// resolve round/chamfer edge picks and face picks to structured `TopoName`
/// targets where their referenced faces survive and link to earlier features.
pub(crate) fn project(names: &BodyNames, ir: &mut CadIr, losses: &mut Vec<LossNote>) {
    let (feature_order, rollback_cutoff) = timeline_positions(ir);
    let blend_features: BTreeSet<FeatureId> = ir
        .design
        .features
        .iter()
        .filter(|feature| is_blend_operation(&feature.definition.operation))
        .map(|feature| feature.id.clone())
        .collect();

    let surviving_faces: BTreeSet<FaceId> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .collect();
    let surviving_edges: BTreeSet<EdgeId> = ir
        .geometry
        .edges
        .iter()
        .map(|edge| edge.id.clone())
        .collect();
    let surviving_vertices: BTreeSet<VertexId> = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| vertex.id.clone())
        .collect();

    let mut entries = ir.design.names.entries().clone();
    let mut face_topo = BTreeMap::new();
    for face_id in &surviving_faces {
        let Some(attrs) = names.faces.get(face_id) else {
            continue;
        };
        let native = format_monikers(&attrs.monikers);
        let name = rollback_cutoff.and_then(|cutoff| {
            if !attrs.link_features || attrs.producers.is_empty() {
                return None;
            }
            let mut parts = BTreeSet::new();
            for &cid in &attrs.producers {
                let fid = feature_id(cid);
                let &pos = feature_order.get(&fid)?;
                if pos >= cutoff {
                    return None;
                }
                parts.insert(face_topo_name(fid.clone(), blend_features.contains(&fid)));
            }
            match parts.len() {
                0 => None,
                1 => parts.into_iter().next(),
                _ => Some(TopoName::Merged {
                    feature: None,
                    from: parts,
                }),
            }
        });
        if let Some(ref structured) = name {
            face_topo.insert(face_id.clone(), structured.clone());
        }
        if name.is_some() || native.is_some() {
            entries.insert(EntityRef::Face(face_id.clone()), NameEntry { name, native });
        }
    }
    for edge_id in &surviving_edges {
        if let Some(native) = names.edges.get(edge_id).and_then(format_monikers) {
            entries.insert(
                EntityRef::Edge(edge_id.clone()),
                NameEntry {
                    name: None,
                    native: Some(native),
                },
            );
        }
    }
    for vertex_id in &surviving_vertices {
        if let Some(native) = names.vertices.get(vertex_id).and_then(format_monikers) {
            entries.insert(
                EntityRef::Vertex(vertex_id.clone()),
                NameEntry {
                    name: None,
                    native: Some(native),
                },
            );
        }
    }
    ir.design.names = entries.into();

    let mut missing_face_picks = 0_usize;
    for feature in &mut ir.design.features {
        let Some(&feature_pos) = feature_order.get(&feature.id) else {
            continue;
        };
        match &mut feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                for set in &mut fillet.sets {
                    if let cadmpeg_ir::design::ops::dressup::FilletSet::Edges { edges, .. } = set {
                        for_each_named_pick(edges, |pick| {
                            missing_face_picks += usize::from(resolve_edge_pick(
                                pick,
                                names,
                                &surviving_faces,
                                &face_topo,
                                &feature_order,
                                feature_pos,
                            ));
                        });
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for set in &mut chamfer.sets {
                    for_each_named_pick(&mut set.edges, |pick| {
                        missing_face_picks += usize::from(resolve_edge_pick(
                            pick,
                            names,
                            &surviving_faces,
                            &face_topo,
                            &feature_order,
                            feature_pos,
                        ));
                    });
                }
            }
            FeatureOperation::Shell(shell) => {
                for_each_named_pick(&mut shell.removed, |pick| {
                    // discarded-value: shell removes its selected open faces, so absence is expected.
                    let _ = resolve_face_pick(
                        pick,
                        names,
                        &surviving_faces,
                        &face_topo,
                        &feature_order,
                        feature_pos,
                    );
                });
            }
            FeatureOperation::Offset(offset) => {
                for set in &mut offset.sets {
                    for_each_named_pick(&mut set.faces, |pick| {
                        missing_face_picks += usize::from(resolve_face_pick(
                            pick,
                            names,
                            &surviving_faces,
                            &face_topo,
                            &feature_order,
                            feature_pos,
                        ));
                    });
                }
            }
            FeatureOperation::Extrude(extrude) => {
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for limit in [start.as_mut(), end.as_mut()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            for_each_named_pick(target, |pick| {
                                missing_face_picks += usize::from(resolve_face_pick(
                                    pick,
                                    names,
                                    &surviving_faces,
                                    &face_topo,
                                    &feature_order,
                                    feature_pos,
                                ));
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if missing_face_picks > 0 {
        losses.push(SolidEdgeLossCode::FeaturePickFaceMissing.note(format!(
            "{missing_face_picks} pick(s) reference a face that does not survive in the final body; \
             each states the surviving face name when known and keeps its native moniker bytes"
        )));
    }
}

fn timeline_positions(ir: &CadIr) -> (BTreeMap<FeatureId, usize>, Option<usize>) {
    let mut positions = BTreeMap::new();
    let mut cutoff = None;
    for container in &ir.design.containers {
        let Container::Ordered {
            members, rollback, ..
        } = container
        else {
            continue;
        };
        for (index, member) in members.iter().enumerate() {
            if let Member::Feature(fid) = member {
                positions.insert(fid.clone(), index);
            }
        }
        cutoff = match rollback {
            Some(Rollback::End) => Some(members.len()),
            Some(Rollback::Before(target)) => members.iter().position(|member| member == target),
            None => None,
        };
        break;
    }
    (positions, cutoff)
}

#[cfg(test)]
mod tests;
