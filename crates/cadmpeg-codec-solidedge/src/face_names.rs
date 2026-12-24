// SPDX-License-Identifier: Apache-2.0
//! Persistent Parasolid moniker and producer attributes (`MONIKER/*`,
//! `SolidEdge/MNKR_ATTR_CID`), projected into `Design.names` and used to
//! state `TopoName::Bounded` edge picks and face picks (`docs/formats/solidedge.md`
//! §7.6 and §12.1).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily, StoredOrigin};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{
    InstanceIndex, NameEntry, NameKind, NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::refs::{EntityRef, Member};
use cadmpeg_ir::design::selection::{MemberOrder, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, LoopId, RegionId, ShellId, VertexId};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;
use cadmpeg_parasolid::records::node_type as kind;
use cadmpeg_parasolid::records::primary::Node;

use crate::brep;
use crate::features::feature_id;
use crate::geometry::Nodes;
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

/// Recognized Parasolid attribute definition kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttrKind {
    GuidTable,
    MonikerData,
    ProducerCid,
}

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<K> = HashSet<K, FastBuildHasher>;

/// Persistent attributes attached to one face in a Parasolid partition.
#[derive(Debug, Default)]
struct FaceAttrs {
    monikers: BTreeSet<MonikerPair>,
    producers: BTreeSet<u32>,
    link_features: bool,
}

/// Persistent moniker and producer attributes read from one or more admitted
/// Parasolid body streams.
#[derive(Debug, Default)]
pub(crate) struct BodyNames {
    faces: BTreeMap<FaceId, FaceAttrs>,
    edges: BTreeMap<EdgeId, BTreeSet<MonikerPair>>,
    vertices: BTreeMap<VertexId, BTreeSet<MonikerPair>>,
    by_moniker: BTreeMap<MonikerPair, Vec<FaceId>>,
}

impl BodyNames {
    pub(crate) fn extend(&mut self, part: Self) {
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

fn for_chain(
    nodes: &Nodes<'_>,
    seen: &mut FastSet<u32>,
    start: Option<u32>,
    link: &str,
    mut visit: impl FnMut(u32, Node<'_>),
) {
    seen.clear();
    let mut cur = start;
    while let Some(index) = cur.filter(|index| seen.insert(*index)) {
        let Some(node) = nodes.get(&index).copied() else {
            break;
        };
        visit(index, node);
        cur = ptr(node, link);
    }
}

struct EntityBodyMaps {
    face_body: FastMap<u32, u32>,
    edge_bodies: FastMap<u32, BTreeSet<u32>>,
    vertex_bodies: FastMap<u32, BTreeSet<u32>>,
}

/// Map faces to their owning body node, and (when `need_edges_vertices` is
/// set) edges and vertices to the body nodes that own them.
fn entity_bodies(
    nodes: &Nodes<'_>,
    regions: &[Node<'_>],
    bodies: &[Node<'_>],
    need_edges_vertices: bool,
) -> EntityBodyMaps {
    let mut body_shells: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut seen = FastSet::default();
    for &region in regions {
        if let Some(body) = ptr(region, "body") {
            let mut shells = Vec::new();
            for_chain(nodes, &mut seen, ptr(region, "shell"), "next", |id, _| {
                shells.push(id);
            });
            if !shells.is_empty() {
                body_shells.push((body, shells));
            }
        }
    }
    for &body in bodies {
        let mut shells = Vec::new();
        for_chain(nodes, &mut seen, ptr(body, "shell"), "next", |id, _| {
            shells.push(id);
        });
        if !shells.is_empty() {
            body_shells.push((body.index(), shells));
        }
    }
    let mut face_body = FastMap::default();
    let mut edge_bodies: FastMap<u32, BTreeSet<u32>> = FastMap::default();
    let mut vertex_bodies: FastMap<u32, BTreeSet<u32>> = FastMap::default();
    let mut seen_edges = FastSet::default();
    let mut seen_loops = FastSet::default();
    let mut seen_fins = FastSet::default();
    for (body, shells) in body_shells {
        for shell in shells {
            let Some(shell_node) = nodes.get(&shell).copied() else {
                continue;
            };
            if need_edges_vertices {
                for_chain(
                    nodes,
                    &mut seen_edges,
                    ptr(shell_node, "edge"),
                    "next",
                    |edge, edge_node| {
                        edge_bodies.entry(edge).or_default().insert(body);
                        for_chain(
                            nodes,
                            &mut seen_fins,
                            ptr(edge_node, "halfedge"),
                            "other",
                            |_, fin_node| {
                                if let Some(vertex) = ptr(fin_node, "vertex") {
                                    vertex_bodies.entry(vertex).or_default().insert(body);
                                }
                            },
                        );
                    },
                );
                for_chain(
                    nodes,
                    &mut seen_edges,
                    ptr(shell_node, "vertex"),
                    "next",
                    |vertex, _| {
                        vertex_bodies.entry(vertex).or_default().insert(body);
                    },
                );
            }
            for_chain(
                nodes,
                &mut seen,
                ptr(shell_node, "face"),
                "next",
                |face, face_node| {
                    face_body.entry(face).or_insert(body);
                    if !need_edges_vertices {
                        return;
                    }
                    for_chain(
                        nodes,
                        &mut seen_loops,
                        ptr(face_node, "loop"),
                        "next",
                        |_, lp_node| {
                            for_chain(
                                nodes,
                                &mut seen_fins,
                                ptr(lp_node, "halfedge"),
                                "forward",
                                |_, fin_node| {
                                    if let Some(edge) = ptr(fin_node, "edge") {
                                        edge_bodies.entry(edge).or_default().insert(body);
                                    }
                                    if let Some(vertex) = ptr(fin_node, "vertex") {
                                        vertex_bodies.entry(vertex).or_default().insert(body);
                                    }
                                },
                            );
                        },
                    );
                },
            );
        }
    }
    EntityBodyMaps {
        face_body,
        edge_bodies,
        vertex_bodies,
    }
}

fn single_int(nodes: &Nodes<'_>, field_id: u32) -> Option<u32> {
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

fn classify_attr_def(name: &[u8]) -> Option<AttrKind> {
    match name {
        GUID_TABLE_DEF => Some(AttrKind::GuidTable),
        MONIKER_DATA_DEF => Some(AttrKind::MonikerData),
        PRODUCER_CID_DEF => Some(AttrKind::ProducerCid),
        _ => None,
    }
}

/// Read `MONIKER/GUID_TABLE_ATTRIB`, `MONIKER/MONIKER_DATA_ATTRIB`, and
/// `SolidEdge/MNKR_ATTR_CID` from a primary Parasolid partition or transmit
/// stream. When `link_features` is `false` (embedded documents), producer
/// identifiers are skipped because they belong to the embedded document's
/// feature cluster.
pub(crate) fn read_partition(nodes: &Nodes<'_>, stream: u32, link_features: bool) -> BodyNames {
    let mut def_nodes = Vec::new();
    let mut attributes = Vec::new();
    let mut bodies = Vec::new();
    let mut regions = Vec::new();
    for &node in nodes.values() {
        match node.kind() {
            kind::BODY => bodies.push(node),
            kind::REGION => regions.push(node),
            kind::ATTRIB_DEF => def_nodes.push(node),
            kind::ATTRIBUTE => attributes.push(node),
            _ => {}
        }
    }
    if attributes.is_empty() || def_nodes.is_empty() {
        return BodyNames::default();
    }
    let mut def_kinds: FastMap<u32, AttrKind> = FastMap::default();
    for definition in def_nodes {
        let Some(key) = ptr(definition, "identifier").and_then(|id| nodes.get(&id).copied()) else {
            continue;
        };
        if key.kind() != kind::ATT_DEF_ID {
            continue;
        }
        let Some(kind) = key
            .chars("string")
            .and_then(|name| classify_attr_def(&name))
        else {
            continue;
        };
        def_kinds.insert(definition.index(), kind);
    }
    if def_kinds.is_empty() {
        return BodyNames::default();
    }

    let mut guid_tables: FastMap<u32, FastMap<u32, Option<[u8; GUID_BYTES]>>> = FastMap::default();
    let mut raw_face_monikers: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut raw_edge_monikers: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut raw_vertex_monikers: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut raw_face_cids: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();

    for attribute in attributes {
        let Some(&attr_kind) = ptr(attribute, "definition").and_then(|id| def_kinds.get(&id))
        else {
            continue;
        };
        let Some(owner) = ptr(attribute, "owner") else {
            continue;
        };
        let Some(owner_node) = nodes.get(&owner).copied() else {
            continue;
        };
        let fields = attribute.pointer_list("fields").unwrap_or_default();
        match attr_kind {
            AttrKind::GuidTable if owner_node.kind() == kind::BODY && fields.len() >= 3 => {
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
                    (gnode.chars("values"), single_int(nodes, fields[2]))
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
            AttrKind::MonikerData if fields.len() >= 2 => {
                if fields.get(2).is_some_and(|&third| third > 1) {
                    continue;
                }
                let (Some(gi), Some(fi)) =
                    (single_int(nodes, fields[0]), single_int(nodes, fields[1]))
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
            AttrKind::ProducerCid
                if link_features && owner_node.kind() == kind::FACE && !fields.is_empty() =>
            {
                if let Some(cid) = single_int(nodes, fields[0]) {
                    raw_face_cids.entry(owner).or_default().insert(cid);
                }
            }
            _ => {}
        }
    }

    let need_edges_vertices = !raw_edge_monikers.is_empty() || !raw_vertex_monikers.is_empty();
    let maps = (!raw_face_monikers.is_empty() || need_edges_vertices)
        .then(|| entity_bodies(nodes, &regions, &bodies, need_edges_vertices));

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

    let mut out = BodyNames::default();
    if let Some(maps) = &maps {
        for (face_node, pairs) in raw_face_monikers {
            let Some(&body) = maps.face_body.get(&face_node) else {
                continue;
            };
            let id = brep::face_id(stream, face_node);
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
        for (edge_node, pairs) in raw_edge_monikers {
            let Some(bodies) = maps.edge_bodies.get(&edge_node) else {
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
            let Some(bodies) = maps.vertex_bodies.get(&vertex_node) else {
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

/// How a non-timeline PSM carrier or copy object maps to the structured face
/// name of faces carrying its identifier in `SolidEdge/MNKR_ATTR_CID`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProducerLink {
    /// A carrier or unresolved-group copy whose faces belong to the emitted
    /// group feature without a proven copy coordinate or seed face.
    GroupFeature { group: FeatureId },
    /// A copy part created by a mirror or smart pattern with a proven copy
    /// index and seed name.
    Instance {
        group: FeatureId,
        instance: InstanceIndex,
        of: Box<TopoName>,
    },
}

impl ProducerLink {
    pub(crate) fn to_topo_name(&self, blend_features: &BTreeSet<FeatureId>) -> TopoName {
        match self {
            Self::GroupFeature { group } => {
                face_topo_name(group.clone(), blend_features.contains(group))
            }
            Self::Instance {
                group,
                instance,
                of,
            } => TopoName::Instance {
                feature: group.clone(),
                instance: instance.clone(),
                of: of.clone(),
            },
        }
    }
}

/// Non-timeline carrier, copy, and face-set object links collected during
/// `features::project`.
#[derive(Debug, Default)]
pub(crate) struct ProducerLinks {
    by_cid: BTreeMap<u32, ProducerLink>,
    conflicts: BTreeSet<u32>,
    face_sets: BTreeSet<u32>,
}

impl ProducerLinks {
    /// Record `link` for non-timeline object `cid`. A conflicting link from a
    /// different group clears the entry instead of choosing arbitrarily.
    pub(crate) fn insert(&mut self, cid: u32, link: ProducerLink) {
        if self.conflicts.contains(&cid) {
            return;
        }
        if let Some(existing) = self.by_cid.get(&cid) {
            if existing != &link {
                self.by_cid.remove(&cid);
                self.conflicts.insert(cid);
            }
            return;
        }
        self.by_cid.insert(cid, link);
    }

    pub(crate) fn get(&self, cid: u32) -> Option<&ProducerLink> {
        self.by_cid.get(&cid)
    }

    pub(crate) fn insert_face_set(&mut self, cid: u32) {
        self.face_sets.insert(cid);
    }

    pub(crate) fn is_face_set(&self, cid: u32) -> bool {
        self.face_sets.contains(&cid)
    }
}

pub(crate) fn is_blend_operation(operation: &FeatureOperation) -> bool {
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

pub(crate) fn face_topo_name(feature: FeatureId, is_blend: bool) -> TopoName {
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

fn all_features_before(
    name: &TopoName,
    feature_order: &BTreeMap<FeatureId, usize>,
    cutoff: usize,
) -> bool {
    let before = |fid: &FeatureId| feature_order.get(fid).is_some_and(|&pos| pos < cutoff);
    let mut stack = vec![name];
    while let Some(cur) = stack.pop() {
        match cur {
            TopoName::Generated { feature, .. }
            | TopoName::Blend { feature, .. }
            | TopoName::Instance { feature, .. }
            | TopoName::Modified { feature, .. } => {
                if !before(feature) {
                    return false;
                }
            }
            TopoName::Split { feature, from, .. } => {
                if feature.as_ref().is_some_and(|fid| !before(fid)) {
                    return false;
                }
                stack.push(from);
            }
            TopoName::Merged { feature, from } => {
                if feature.as_ref().is_some_and(|fid| !before(fid)) {
                    return false;
                }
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
    true
}

/// Counts of surviving faces per structured name and surviving edges per
/// ordered `(BodyId, min(name0, name1), max(name0, name1))` pair, used to
/// detect ambiguous `TopoName::Bounded` edge picks.
#[derive(Default)]
struct AmbiguityIndex {
    face_counts: BTreeMap<TopoName, usize>,
    edge_pair_counts: BTreeMap<(BodyId, TopoName, TopoName), usize>,
    face_body: BTreeMap<FaceId, BodyId>,
}

fn build_face_body_map(ir: &CadIr) -> BTreeMap<FaceId, BodyId> {
    let region_body: FastMap<&RegionId, &BodyId> = ir
        .geometry
        .regions
        .iter()
        .map(|r| (&r.id, &r.body))
        .collect();
    let shell_body: FastMap<&ShellId, &BodyId> = ir
        .geometry
        .shells
        .iter()
        .filter_map(|s| Some((&s.id, *region_body.get(&s.region)?)))
        .collect();
    let mut face_body = BTreeMap::new();
    for face in &ir.geometry.faces {
        if let Some(&body) = shell_body.get(&face.shell) {
            face_body.insert(face.id.clone(), body.clone());
        }
    }
    face_body
}

impl AmbiguityIndex {
    fn build(ir: &CadIr, face_topo: &BTreeMap<FaceId, TopoName>) -> Self {
        let mut face_counts = BTreeMap::new();
        for name in face_topo.values() {
            *face_counts.entry(name.clone()).or_default() += 1;
        }
        let face_body = build_face_body_map(ir);
        let loop_face: FastMap<&LoopId, &FaceId> = ir
            .geometry
            .loops
            .iter()
            .map(|lp| (&lp.id, &lp.face))
            .collect();
        let mut edge_faces: BTreeMap<&EdgeId, BTreeSet<&FaceId>> = BTreeMap::new();
        for coedge in &ir.geometry.coedges {
            if let Some(&face) = loop_face.get(&coedge.owner_loop) {
                edge_faces.entry(&coedge.edge).or_default().insert(face);
            }
        }
        let mut edge_pair_counts = BTreeMap::new();
        for faces in edge_faces.values() {
            let list: Vec<&FaceId> = faces.iter().copied().collect();
            for i in 0..list.len() {
                let (Some(body), Some(n0)) = (face_body.get(list[i]), face_topo.get(list[i]))
                else {
                    continue;
                };
                for &other in &list[i + 1..] {
                    let Some(n1) = face_topo.get(other) else {
                        continue;
                    };
                    let (lo, hi) = if n0 <= n1 { (n0, n1) } else { (n1, n0) };
                    *edge_pair_counts
                        .entry((body.clone(), lo.clone(), hi.clone()))
                        .or_default() += 1;
                }
            }
        }
        Self {
            face_counts,
            edge_pair_counts,
            face_body,
        }
    }

    fn is_ambiguous_pair(
        &self,
        a: &TopoName,
        b: &TopoName,
        faces0: &BTreeSet<FaceId>,
        faces1: &BTreeSet<FaceId>,
    ) -> bool {
        if self.face_counts.get(a).copied().unwrap_or(0) > 1
            || self.face_counts.get(b).copied().unwrap_or(0) > 1
        {
            return true;
        }
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let bodies0: BTreeSet<&BodyId> = faces0
            .iter()
            .filter_map(|face| self.face_body.get(face))
            .collect();
        let bodies1: BTreeSet<&BodyId> = faces1
            .iter()
            .filter_map(|face| self.face_body.get(face))
            .collect();
        let mut common = bodies0.intersection(&bodies1);
        let matching = match (common.next(), common.next()) {
            (Some(&body), None) => self
                .edge_pair_counts
                .get(&(body.clone(), lo.clone(), hi.clone()))
                .copied()
                .unwrap_or(0),
            _ => 0,
        };
        matching > 1
    }
}

/// Outcome of resolving one moniker face list at a feature's input.
enum SideState {
    /// Every referenced surviving face agrees on one structured name built
    /// solely from features strictly before the selecting feature.
    Named(TopoName, BTreeSet<FaceId>),
    /// No referenced face survives in the final body.
    Missing,
    /// At least one surviving face exists, but its structured name is absent,
    /// ambiguous, or mentions a feature not strictly before the selecting
    /// feature.
    Unresolved,
}

#[derive(Default)]
struct PickCounts {
    missing: usize,
    ambiguous: usize,
    unresolved: usize,
}

struct ResolveCtx<'a> {
    names: &'a BodyNames,
    surviving_faces: &'a BTreeSet<FaceId>,
    face_topo: &'a BTreeMap<FaceId, TopoName>,
    ambiguity: Option<&'a AmbiguityIndex>,
    feature_order: &'a BTreeMap<FeatureId, usize>,
}

fn resolve_face_list(
    ctx: &ResolveCtx<'_>,
    guids: &[[u8; GUID_BYTES]],
    pairs: &[(u32, u32)],
    feature_pos: usize,
) -> SideState {
    let mut matched = BTreeSet::new();
    for &(gi, fi) in pairs {
        let Some(guid) = usize::try_from(gi).ok().and_then(|i| guids.get(i)) else {
            return SideState::Unresolved;
        };
        if let Some(faces) = ctx.names.by_moniker.get(&(*guid, fi)) {
            for face in faces {
                if ctx.surviving_faces.contains(face) {
                    matched.insert(face.clone());
                }
            }
        }
    }
    if matched.is_empty() {
        return SideState::Missing;
    }
    let mut agreed: Option<TopoName> = None;
    for face in &matched {
        let Some(name) = ctx.face_topo.get(face) else {
            return SideState::Unresolved;
        };
        if !all_features_before(name, ctx.feature_order, feature_pos) {
            return SideState::Unresolved;
        }
        match &agreed {
            None => agreed = Some(name.clone()),
            Some(existing) if existing == name => {}
            Some(_) => return SideState::Unresolved,
        }
    }
    agreed.map_or(SideState::Unresolved, |name| {
        SideState::Named(name, matched)
    })
}

fn resolve_edge_pick(
    ctx: &ResolveCtx<'_>,
    pick: &mut Picked,
    feature_pos: usize,
    counts: &mut PickCounts,
) {
    let Some(NativeName {
        value: NativeNameValue::Bytes(raw),
        ..
    }) = &pick.native
    else {
        return;
    };
    let Some(parsed) = parse_edge_moniker(&raw.0) else {
        return;
    };
    let side0 = resolve_face_list(ctx, &parsed.guids, &parsed.sides[0], feature_pos);
    let side1 = resolve_face_list(ctx, &parsed.guids, &parsed.sides[1], feature_pos);
    match (side0, side1) {
        (SideState::Named(a, f0), SideState::Named(b, f1)) if a != b => {
            if ctx
                .ambiguity
                .is_some_and(|index| index.is_ambiguous_pair(&a, &b, &f0, &f1))
            {
                counts.ambiguous += 1;
            }
            pick.target = PickTarget::Entity(TopoName::Bounded {
                faces: BTreeSet::from([a, b]),
                ends: BTreeSet::new(),
                index: None,
            });
        }
        (SideState::Named(_, _), SideState::Named(_, _)) => {
            counts.ambiguous += 1;
        }
        (SideState::Missing, _) | (_, SideState::Missing) => {
            counts.missing += 1;
        }
        (SideState::Named(_, _) | SideState::Unresolved, SideState::Unresolved)
        | (SideState::Unresolved, SideState::Named(_, _)) => {
            counts.unresolved += 1;
        }
    }
}

enum FacePickOutcome {
    Named,
    Missing,
    Unresolved,
}

fn resolve_face_pick(
    ctx: &ResolveCtx<'_>,
    pick: &mut Picked,
    feature_pos: usize,
) -> FacePickOutcome {
    let Some(NativeName {
        value: NativeNameValue::Bytes(raw),
        ..
    }) = &pick.native
    else {
        return FacePickOutcome::Named;
    };
    let Some(parsed) = parse_face_moniker(&raw.0) else {
        return FacePickOutcome::Named;
    };
    match resolve_face_list(ctx, &parsed.guids, &parsed.pairs, feature_pos) {
        SideState::Named(name, _) => {
            pick.target = PickTarget::Entity(name);
            FacePickOutcome::Named
        }
        SideState::Missing => FacePickOutcome::Missing,
        SideState::Unresolved => FacePickOutcome::Unresolved,
    }
}

fn pick_has_bytes(pick: &Picked) -> bool {
    matches!(
        &pick.native,
        Some(NativeName {
            value: NativeNameValue::Bytes(_),
            ..
        })
    )
}

fn selection_has_bytes<O: MemberOrder>(selection: &Selection<O>) -> bool {
    match &selection.picks {
        Picks::Named(members) => members.as_slice().iter().any(pick_has_bytes),
        Picks::Rule { terms, .. } => terms
            .iter()
            .any(|term| term.seeds.as_slice().iter().any(pick_has_bytes)),
        Picks::Unread => false,
    }
}

fn has_edge_byte_picks(features: &[cadmpeg_ir::design::feature::Feature]) -> bool {
    features
        .iter()
        .any(|feature| match &feature.definition.operation {
            FeatureOperation::Fillet(fillet) => fillet.sets.iter().any(
                |set| matches!(set, FilletSet::Edges { edges, .. } if selection_has_bytes(edges)),
            ),
            FeatureOperation::Chamfer(chamfer) => chamfer
                .sets
                .iter()
                .any(|set| selection_has_bytes(&set.edges)),
            _ => false,
        })
}

fn update_members<O: MemberOrder>(
    members: Members<Picked, O>,
    mut f: impl FnMut(&mut Picked, &mut PickCounts),
) -> (Members<Picked, O>, PickCounts) {
    let original = members.into_vec();
    let mut updated = original.clone();
    let mut counts = PickCounts::default();
    for pick in &mut updated {
        f(pick, &mut counts);
    }
    if let Ok(rebuilt) = Members::new(updated) {
        (rebuilt, counts)
    } else if let Ok(restored) = Members::new(original) {
        (restored, PickCounts::default())
    } else {
        (Members::default(), PickCounts::default())
    }
}

fn for_each_named_pick<O: MemberOrder>(
    selection: &mut Selection<O>,
    mut f: impl FnMut(&mut Picked, &mut PickCounts),
) -> PickCounts {
    if !selection_has_bytes(selection) {
        return PickCounts::default();
    }
    match std::mem::replace(&mut selection.picks, Picks::Unread) {
        Picks::Named(members) => {
            let (rebuilt, counts) = update_members(members, f);
            selection.picks = Picks::Named(rebuilt);
            counts
        }
        Picks::Rule {
            mut terms,
            excluded,
            resolved,
        } => {
            let mut totals = PickCounts::default();
            for term in &mut terms {
                if term.seeds.as_slice().iter().any(pick_has_bytes) {
                    let seeds = std::mem::take(&mut term.seeds);
                    let (rebuilt, counts) = update_members(seeds, &mut f);
                    term.seeds = rebuilt;
                    totals.missing += counts.missing;
                    totals.ambiguous += counts.ambiguous;
                    totals.unresolved += counts.unresolved;
                }
            }
            selection.picks = Picks::Rule {
                terms,
                excluded,
                resolved,
            };
            totals
        }
        Picks::Unread => PickCounts::default(),
    }
}

/// The sole `StoredOrigin::Base` owner of a body when the ordered timeline is
/// built to its end and holds only one feature that can change a body.
pub(crate) fn sole_stored_body_owner(ir: &CadIr) -> Option<(BodyId, FeatureId)> {
    let at_end = ir.design.containers.iter().any(|container| {
        matches!(
            container,
            Container::Ordered {
                rollback: Some(Rollback::End),
                ..
            }
        )
    });
    if !at_end {
        return None;
    }
    let mut changing = ir
        .design
        .features
        .iter()
        .filter(|feature| !feature.definition.operation.cannot_change_state());
    let (Some(sole), None) = (changing.next(), changing.next()) else {
        return None;
    };
    let FeatureOperation::Stored {
        bodies: Some(bodies),
        origin: StoredOrigin::Base {},
        ..
    } = &sole.definition.operation
    else {
        return None;
    };
    match bodies.as_slice() {
        [body] => Some((body.clone(), sole.id.clone())),
        _ => None,
    }
}

fn collect_unstated_pattern_features(
    name: &TopoName,
    pattern_features: &BTreeSet<FeatureId>,
    found: &mut BTreeSet<FeatureId>,
) -> bool {
    match name {
        TopoName::Generated { feature, .. } => {
            if pattern_features.contains(feature) {
                found.insert(feature.clone());
                true
            } else {
                false
            }
        }
        TopoName::Instance { of, .. } => {
            collect_unstated_pattern_features(of, pattern_features, found)
        }
        TopoName::Modified { from, .. } | TopoName::Split { from, .. } => {
            collect_unstated_pattern_features(from, pattern_features, found)
        }
        TopoName::Bounded { faces, ends, .. } => {
            let mut hit = false;
            for part in faces.iter().chain(ends.iter()) {
                if collect_unstated_pattern_features(part, pattern_features, found) {
                    hit = true;
                }
            }
            hit
        }
        TopoName::Merged { from, .. } => {
            let mut hit = false;
            for part in from {
                if collect_unstated_pattern_features(part, pattern_features, found) {
                    hit = true;
                }
            }
            hit
        }
        _ => false,
    }
}

/// Resolve one `SolidEdge/MNKR_ATTR_CID` value to its structured `TopoName`
/// when every referenced feature lies in the ordered timeline before `cutoff`.
fn producer_topo_name(
    cid: u32,
    links: &ProducerLinks,
    feature_order: &BTreeMap<FeatureId, usize>,
    blend_features: &BTreeSet<FeatureId>,
    stored_owner: Option<&(BodyId, FeatureId)>,
    face_body: Option<&BodyId>,
    cutoff: usize,
) -> Option<TopoName> {
    let fid = feature_id(cid);
    if let Some(&pos) = feature_order.get(&fid) {
        return (pos < cutoff).then(|| face_topo_name(fid.clone(), blend_features.contains(&fid)));
    }
    let name = match links.get(cid) {
        Some(link) => link.to_topo_name(blend_features),
        None if links.is_face_set(cid) => {
            let (owned_body, owner_fid) = stored_owner?;
            (face_body == Some(owned_body)).then(|| face_topo_name(owner_fid.clone(), false))?
        }
        None => return None,
    };
    all_features_before(&name, feature_order, cutoff).then_some(name)
}

/// Populate `Design.names` from Parasolid moniker and producer attributes, and
/// resolve round/chamfer edge picks and face picks to structured `TopoName`
/// targets where their referenced faces survive and link to earlier features.
pub(crate) fn project(
    names: &BodyNames,
    links: &ProducerLinks,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let (feature_order, rollback_cutoff) = timeline_positions(ir);
    let blend_features: BTreeSet<FeatureId> = ir
        .design
        .features
        .iter()
        .filter(|feature| is_blend_operation(&feature.definition.operation))
        .map(|feature| feature.id.clone())
        .collect();
    let stored_owner = sole_stored_body_owner(ir);
    let face_body = stored_owner.as_ref().map(|_| build_face_body_map(ir));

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

    let mut entries = std::mem::take(&mut ir.design.names).into_entries();
    let mut face_topo = BTreeMap::new();
    let mut unlinked_faces = 0_usize;
    for face_id in &surviving_faces {
        let Some(attrs) = names.faces.get(face_id) else {
            unlinked_faces += 1;
            continue;
        };
        let native = format_monikers(&attrs.monikers);
        let name = rollback_cutoff.and_then(|cutoff| {
            if !attrs.link_features || attrs.producers.is_empty() {
                return None;
            }
            let mut parts = BTreeSet::new();
            for &cid in &attrs.producers {
                parts.insert(producer_topo_name(
                    cid,
                    links,
                    &feature_order,
                    &blend_features,
                    stored_owner.as_ref(),
                    face_body.as_ref().and_then(|map| map.get(face_id)),
                    cutoff,
                )?);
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
        } else {
            unlinked_faces += 1;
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

    let ambiguity =
        has_edge_byte_picks(&ir.design.features).then(|| AmbiguityIndex::build(ir, &face_topo));
    let ctx = ResolveCtx {
        names,
        surviving_faces: &surviving_faces,
        face_topo: &face_topo,
        ambiguity: ambiguity.as_ref(),
        feature_order: &feature_order,
    };
    let mut totals = PickCounts::default();
    for feature in &mut ir.design.features {
        let Some(&feature_pos) = feature_order.get(&feature.id) else {
            continue;
        };
        match &mut feature.definition.operation {
            FeatureOperation::Fillet(fillet) => {
                for set in &mut fillet.sets {
                    if let FilletSet::Edges { edges, .. } = set {
                        let c = for_each_named_pick(edges, |pick, counts| {
                            resolve_edge_pick(&ctx, pick, feature_pos, counts);
                        });
                        totals.missing += c.missing;
                        totals.ambiguous += c.ambiguous;
                        totals.unresolved += c.unresolved;
                    }
                }
            }
            FeatureOperation::Chamfer(chamfer) => {
                for set in &mut chamfer.sets {
                    let c = for_each_named_pick(&mut set.edges, |pick, counts| {
                        resolve_edge_pick(&ctx, pick, feature_pos, counts);
                    });
                    totals.missing += c.missing;
                    totals.ambiguous += c.ambiguous;
                    totals.unresolved += c.unresolved;
                }
            }
            FeatureOperation::Shell(shell) => {
                let c = for_each_named_pick(&mut shell.removed, |pick, counts| {
                    // Shell removes its selected open faces, so absence is expected.
                    if matches!(
                        resolve_face_pick(&ctx, pick, feature_pos),
                        FacePickOutcome::Unresolved
                    ) {
                        counts.unresolved += 1;
                    }
                });
                totals.unresolved += c.unresolved;
            }
            FeatureOperation::Offset(offset) => {
                for set in &mut offset.sets {
                    let c =
                        for_each_named_pick(
                            &mut set.faces,
                            |pick, counts| match resolve_face_pick(&ctx, pick, feature_pos) {
                                FacePickOutcome::Named => {}
                                FacePickOutcome::Missing => counts.missing += 1,
                                FacePickOutcome::Unresolved => counts.unresolved += 1,
                            },
                        );
                    totals.missing += c.missing;
                    totals.unresolved += c.unresolved;
                }
            }
            FeatureOperation::Extrude(extrude) => {
                if let Some(Span::Between { start, end }) = &mut extrude.span {
                    for limit in [start.as_mut(), end.as_mut()] {
                        if let Limit::ToGeometry { target, .. } = limit {
                            let c =
                                for_each_named_pick(
                                    target,
                                    |pick, counts| match resolve_face_pick(&ctx, pick, feature_pos)
                                    {
                                        FacePickOutcome::Named => {}
                                        FacePickOutcome::Missing => counts.missing += 1,
                                        FacePickOutcome::Unresolved => counts.unresolved += 1,
                                    },
                                );
                            totals.missing += c.missing;
                            totals.unresolved += c.unresolved;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let pattern_features: BTreeSet<FeatureId> = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Pattern(_)
                    | FeatureOperation::Unresolved {
                        family: OperationFamily::Pattern,
                        ..
                    }
            )
        })
        .map(|feature| feature.id.clone())
        .collect();
    let mut unstated_pattern_faces = 0_usize;
    let mut unstated_pattern_features = BTreeSet::new();
    for name in face_topo.values() {
        if collect_unstated_pattern_features(
            name,
            &pattern_features,
            &mut unstated_pattern_features,
        ) {
            unstated_pattern_faces += 1;
        }
    }
    if unlinked_faces > 0 {
        losses.push(SolidEdgeLossCode::FaceProducerUnlinked.note(format!(
            "{unlinked_faces} surviving face(s) carry no resolved producing feature in the \
             ordered timeline before rollback"
        )));
    }
    if unstated_pattern_faces > 0 {
        losses.push(SolidEdgeLossCode::FacePatternCopyUnstated.note(format!(
            "{unstated_pattern_faces} surviving face(s) across {} pattern or mirror feature(s) \
             do not identify which copy or seed produced them; those names record only the \
             feature, so faces of one feature can share the same name",
            unstated_pattern_features.len()
        )));
    }
    if totals.missing > 0 {
        losses.push(SolidEdgeLossCode::FeaturePickFaceMissing.note(format!(
            "{} pick(s) reference a face that does not survive in the final body; each stays \
             native and keeps its native moniker bytes",
            totals.missing
        )));
    }
    if totals.ambiguous > 0 {
        losses.push(SolidEdgeLossCode::FeaturePickNameAmbiguous.note(format!(
            "{} edge pick(s) lack unique per-face discriminators; picks whose sides name the \
             same feature stay native with moniker bytes, and ambiguous two-sided bounded picks \
             keep their moniker bytes",
            totals.ambiguous
        )));
    }
    if totals.unresolved > 0 {
        losses.push(SolidEdgeLossCode::FeaturePickUnresolved.note(format!(
            "{} pick(s) reference a surviving face whose structured name is absent, ambiguous, \
             or not strictly earlier than the selecting feature; each stays native and keeps its \
             native moniker bytes",
            totals.unresolved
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
