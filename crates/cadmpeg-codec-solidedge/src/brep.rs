// SPDX-License-Identifier: Apache-2.0
//! Primary partition topology and carrier projection.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ProceduralCurveId, RegionId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{Magnification, PositiveLength};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, RegionUnstated, Sense, Shell, Unstated, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{CadIr, SourceProvenance, StreamName};
use cadmpeg_parasolid::precision;
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::records::{node_type as kind, PrimaryRecords};

use crate::geometry::{self, Nodes};
use crate::loss::SolidEdgeLossCode;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpRecord};

const MM_PER_METRE: f64 = Magnification::MILLIMETERS_PER_METER.get();

/// The loss text of a tolerant edge whose carrier does not sample.
const UNSAMPLED: &str =
    "a tolerant edge's parameter-space curve does not sample to a model-space carrier";

macro_rules! ids {
    ($($fn:ident: $ty:ident, $name:literal);* $(;)?) => {$ (
        fn $fn(stream: u32, node: u32) -> $ty {
            $ty::compose(&cadmpeg_ir::identity_namespace!("solidedge", "brep", $name),
                (u64::from(stream) << 32) | u64::from(node))
        }
    )*};
}
ids! { body_id: BodyId, "body"; region_id: RegionId, "region"; shell_id: ShellId, "shell";
face_id: FaceId, "face"; loop_id: LoopId, "loop"; coedge_id: CoedgeId, "coedge";
edge_id: EdgeId, "edge"; vertex_id: VertexId, "vertex"; point_id: PointId, "point";
curve_id: CurveId, "curve"; construction_id: ProceduralCurveId, "curve-construction"; surface_id: SurfaceId, "surface"; }

fn resolved_surface(nodes: &Nodes<'_>, stream: u32, mut index: u32) -> SurfaceId {
    let mut seen = BTreeSet::new();
    while seen.insert(index) {
        let Some(node) = nodes
            .get(&index)
            .filter(|node| node.kind() == kind::BLEND_BOUND)
        else {
            break;
        };
        let Some(blend) = node.pointer("blend") else {
            break;
        };
        index = blend;
    }
    surface_id(stream, index)
}

/// Identities already pushed to the model, so a repeated carrier or point is
/// recognised without scanning the arena.
#[derive(Default)]
struct Emitted {
    curves: BTreeMap<CurveId, usize>,
    surfaces: BTreeMap<SurfaceId, usize>,
    surface_count: usize,
    points: BTreeSet<PointId>,
}

impl Emitted {
    fn surface<'ir>(&mut self, ir: &'ir CadIr, id: &SurfaceId) -> Option<&'ir Surface> {
        for (slot, surface) in ir
            .geometry
            .surfaces
            .iter()
            .enumerate()
            .skip(self.surface_count)
        {
            self.surfaces.insert(surface.id.clone(), slot);
        }
        self.surface_count = ir.geometry.surfaces.len();
        ir.geometry.surfaces.get(*self.surfaces.get(id)?)
    }

    fn push_curve(&mut self, ir: &mut CadIr, curve: Curve) {
        self.curves
            .insert(curve.id.clone(), ir.geometry.curves.len());
        ir.geometry.curves.push(curve);
    }
    fn curve<'ir>(&self, ir: &'ir CadIr, id: &CurveId) -> Option<&'ir Curve> {
        ir.geometry.curves.get(*self.curves.get(id)?)
    }
}

/// Where the nodes of a partition lie: the partition's stream, and the
/// offset in it of the first byte of the node sequence.
pub(crate) struct Origin {
    stream: StreamName,
    offset: u64,
}

impl Origin {
    pub(crate) fn new(stream: StreamName, offset: u64) -> Self {
        Self { stream, offset }
    }

    /// `record` at the span of `node` in the partition's stream.
    fn span(&self, record: GivenUpRecord, node: Option<Node<'_>>) -> GivenUpRecord {
        let Some(range) = node.map(|node| node.range()) else {
            return record;
        };
        let Some(offset) = self.offset.checked_add(u64_from_index(range.start)) else {
            return record;
        };
        record
            .at(SourceProvenance::in_stream(
                "solidedge",
                self.stream.clone(),
                offset,
            ))
            .spanning(u64_from_index(range.len()))
    }

    /// The give-up of `record`, read from `node` and dropped for `cause`
    /// with the text `why`.
    fn given_up(
        &self,
        record: impl Into<Identity>,
        node: Option<Node<'_>>,
        cause: Cause,
        why: impl std::fmt::Display,
    ) -> LossNote {
        self.span(GivenUpRecord::new(record, cause, why), node)
            .loss()
    }
}

fn malformed(message: &str) -> CodecError {
    CodecError::Malformed(message.into())
}
fn ptr(node: Node<'_>, field: &str) -> Option<u32> {
    node.pointer(field).filter(|index| *index > 1)
}
/// The key of the attribute definition that holds the role string of a body.
const ROLE_DEFINITION: &[u8] = b"MONIKER/BODY_ID_ATTRIB";
/// The role number of a design body.
const ROLE_DESIGN: u32 = 86;
/// The role number of a construction body.
const ROLE_CONSTRUCTION: u32 = 96;

/// The number of a role string, `SE <build> Type<number>`.
fn role_number(text: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(text).ok()?;
    let (head, number) = text.rsplit_once("Type")?;
    (head.len() > 3 && head.starts_with("SE ") && head.ends_with(' ')).then_some(())?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

/// The value nodes in the `fields` lists of the attributes of the role
/// definition that `body` owns, in stored order.
fn role_values<'a>(nodes: &Nodes<'a>, body: u32) -> Vec<Node<'a>> {
    nodes
        .values()
        .copied()
        .filter(|node| node.kind() == kind::ATTRIBUTE && ptr(*node, "owner") == Some(body))
        .filter(|attribute| {
            let definition = ptr(*attribute, "definition").and_then(|index| nodes.get(&index));
            let key = definition
                .and_then(|definition| ptr(*definition, "identifier"))
                .and_then(|index| nodes.get(&index));
            matches!((definition, key), (Some(definition), Some(key))
                if definition.kind() == kind::ATTRIB_DEF
                    && key.kind() == kind::ATT_DEF_ID
                    && key.chars("string").as_deref() == Some(ROLE_DEFINITION))
        })
        .flat_map(|attribute| attribute.pointer_list("fields").unwrap_or_default())
        .filter(|index| *index > 1)
        .filter_map(|index| nodes.get(&index).copied())
        .collect()
}

/// The role number that an attribute of the role definition on `body` states.
fn body_role(nodes: &Nodes<'_>, body: u32) -> Option<u32> {
    role_values(nodes, body)
        .into_iter()
        .filter(|values| values.kind() == kind::CHAR_VALUES)
        .find_map(|values| role_number(&values.chars("values")?))
}

/// The body identifier: the first value of the `REAL_VALUES` node of the role
/// attribute on `body` (`docs/formats/solidedge.md` §12.1).
fn body_identifier(nodes: &Nodes<'_>, body: u32) -> Option<u32> {
    role_values(nodes, body)
        .into_iter()
        .filter(|values| values.kind() == kind::REAL_VALUES)
        .find_map(|values| {
            let first = *values.reals("values")?.first()?;
            (first.trunc().to_bits() == first.to_bits())
                .then(|| cadmpeg_core::convert::truncate_f64_to_u32(first))
                .flatten()
        })
}
fn sense(node: Node<'_>) -> Option<Sense> {
    match node.char("sense") {
        Some(b'+') => Some(Sense::Forward),
        Some(b'-') => Some(Sense::Reversed),
        _ => None,
    }
}
fn reverse(value: Sense) -> Sense {
    match value {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    }
}
fn tolerance(node: Node<'_>, losses: &mut Vec<LossNote>) -> Option<PositiveLength> {
    if node.is_null("tolerance") == Some(true) {
        return None;
    }
    let raw = node.real("tolerance");
    if raw == Some(0.0) {
        return None;
    }
    let value = raw.and_then(|value| PositiveLength::new(value * MM_PER_METRE));
    if value.is_none() {
        losses.push(
            SolidEdgeLossCode::TopologyToleranceInvalid
                .note("invalid topology tolerance uses the document tolerance"),
        );
    }
    value
}

/// The stated tolerance, widened to the departure of the edge's carrier from
/// its faces when that departure exceeds the document tolerance.
fn widened(
    stated: Option<PositiveLength>,
    departure: Option<f64>,
    document: f64,
) -> Option<PositiveLength> {
    let Some(departure) = departure.filter(|value| *value > document) else {
        return stated;
    };
    let wide = stated.map_or(departure, |value| value.get().max(departure));
    PositiveLength::new(wide).or(stated)
}

/// A vertex's position in millimetres.
fn vertex_position(nodes: &Nodes<'_>, vertex: u32) -> Option<Point3> {
    vertex_point(nodes, vertex).map(FinitePoint3::get)
}

fn vertex_point(nodes: &Nodes<'_>, vertex: u32) -> Option<FinitePoint3> {
    let point = nodes.get(&ptr(*nodes.get(&vertex)?, "point")?)?;
    let [x, y, z] = point.vector("pvec")?;
    FinitePoint3::new(Point3::new(
        x * MM_PER_METRE,
        y * MM_PER_METRE,
        z * MM_PER_METRE,
    ))
}

/// The link at which an ownership chain stops.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainDefect {
    /// The link repeats a node of the chain.
    Cyclic,
    /// The link names a node that the partition does not hold.
    Unresolved,
}

impl ChainDefect {
    const fn text(self) -> &'static str {
        match self {
            Self::Cyclic => "cyclic Parasolid ownership chain",
            Self::Unresolved => "unresolved Parasolid ownership chain",
        }
    }
}

/// The nodes of an ownership chain, ending at the first link that does not
/// resolve or that repeats a node. The second value names that defect.
fn chain(nodes: &Nodes<'_>, start: Option<u32>, link: &str) -> (Vec<u32>, Option<ChainDefect>) {
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    let mut current = start;
    while let Some(index) = current {
        if !seen.insert(index) {
            return (result, Some(ChainDefect::Cyclic));
        }
        let Some(node) = nodes.get(&index).copied() else {
            return (result, Some(ChainDefect::Unresolved));
        };
        result.push(index);
        current = ptr(node, link);
    }
    (result, None)
}

fn chain_losses(defect: Option<ChainDefect>, owner: &str, losses: &mut Vec<LossNote>) {
    if let Some(defect) = defect {
        losses.push(SolidEdgeLossCode::ChainTruncated.note(format!(
            "{} of {owner}; the records after the defect are not transferred",
            defect.text()
        )));
    }
}

/// The notes of loop `loop_index`'s coedges, which the decode drops with
/// the loop. The fins are those of the loop's ring that name an edge, up to
/// the first link that does not resolve or that repeats a fin.
fn drop_fins(nodes: &Nodes<'_>, stream: u32, loop_index: u32, losses: &mut Vec<LossNote>) {
    let mut seen = BTreeSet::new();
    let mut current = nodes
        .get(&loop_index)
        .and_then(|loop_| ptr(*loop_, "halfedge"));
    while let Some(index) = current.filter(|index| seen.insert(*index)) {
        let Some(fin) = nodes.get(&index).copied() else {
            break;
        };
        if ptr(fin, "edge").is_some() {
            losses.push(dropped_with(
                coedge_id(stream, index),
                loop_id(stream, loop_index),
            ));
        }
        current = ptr(fin, "forward");
    }
}

/// The notes of the loops `loops` of face `face`, which the decode drops
/// with the face, and of their coedges.
fn drop_loops(
    nodes: &Nodes<'_>,
    stream: u32,
    face: &FaceId,
    loops: impl IntoIterator<Item = u32>,
    losses: &mut Vec<LossNote>,
) {
    for loop_index in loops {
        losses.push(dropped_with(loop_id(stream, loop_index), face));
        drop_fins(nodes, stream, loop_index, losses);
    }
}

/// What an edge states: its endpoint vertices in fin order and its carrier
/// node. An edge whose endpoints or carrier cannot be placed has no
/// admissible form, and the loops that use it are not transferred.
struct EdgeRead {
    /// Start and end vertex nodes before the carrier's sense applies; `None`
    /// is a vertexless ring edge.
    endpoints: Option<[u32; 2]>,
    /// The edge's fin that lies in a loop ring.
    fin: u32,
    /// The carrier node, when the edge names one that resolves.
    curve: Option<u32>,
    /// The edge names a carrier node that does not resolve.
    curve_unresolved: bool,
}

type EdgeReads = BTreeMap<u32, Result<EdgeRead, Unread>>;

/// Why a loop or an edge does not read: the cause of its give-up, the text
/// that states it, and whether a reference to a node that the partition
/// does not hold stops the read.
#[derive(Clone, Copy)]
struct Unread {
    cause: Cause,
    reason: &'static str,
    unresolved: bool,
}

impl Unread {
    /// The cause of the give-up in a partition whose node framing stopped
    /// early (`stopped`): a node that does not resolve can lie past the stop.
    const fn cause(self, stopped: bool) -> Cause {
        if stopped && self.unresolved {
            Cause::Undecoded
        } else {
            self.cause
        }
    }
}

/// A loop or an edge whose nodes break the Parasolid topology rules.
const fn broken(reason: &'static str) -> Unread {
    Unread {
        cause: Cause::Unreadable,
        reason,
        unresolved: false,
    }
}

/// A loop or an edge with a reference to a node that the partition does not
/// hold.
const fn unresolved(reason: &'static str) -> Unread {
    Unread {
        cause: Cause::Unreadable,
        reason,
        unresolved: true,
    }
}

/// Why the vertex `vertex` has no position: its vertex node or the point
/// node it names does not resolve, or its vertex names no point or a point
/// that is not finite.
fn position_defect(nodes: &Nodes<'_>, vertex: u32, reason: &'static str) -> Unread {
    match nodes.get(&vertex).map(|vertex| ptr(*vertex, "point")) {
        None => unresolved(reason),
        Some(Some(point)) if !nodes.contains_key(&point) => unresolved(reason),
        Some(_) => broken(reason),
    }
}

/// The fin of an edge that lies in a loop ring, with its predecessor. The
/// edge names one fin of its radial ring; a fin that belongs to no loop has
/// no predecessor, so the search continues around the ring through `other`.
fn loop_fin<'a>(nodes: &Nodes<'a>, start: Node<'a>) -> Option<(Node<'a>, Node<'a>)> {
    let mut seen = BTreeSet::new();
    let mut fin = start;
    while seen.insert(fin.index()) {
        if let Some(previous) = ptr(fin, "backward").and_then(|index| nodes.get(&index)) {
            return Some((fin, *previous));
        }
        fin = ptr(fin, "other")
            .and_then(|index| nodes.get(&index))
            .copied()?;
    }
    None
}

fn read_edge(nodes: &Nodes<'_>, edge: u32) -> Result<EdgeRead, Unread> {
    let node = *nodes.get(&edge).ok_or(unresolved("unresolved edge"))?;
    let halfedge = match ptr(node, "halfedge") {
        Some(index) => nodes
            .get(&index)
            .copied()
            .ok_or(unresolved("edge has no resolved fin"))?,
        None => return Err(broken("edge has no resolved fin")),
    };
    let (first, previous) =
        loop_fin(nodes, halfedge).ok_or(unresolved("edge fin has no resolved predecessor"))?;
    let endpoints = match (ptr(previous, "vertex"), ptr(first, "vertex")) {
        (Some(start), Some(end)) => {
            let sense = sense(first).ok_or(broken("edge fin has an invalid sense"))?;
            for vertex in [start, end] {
                if vertex_position(nodes, vertex).is_none() {
                    return Err(position_defect(
                        nodes,
                        vertex,
                        "edge vertex has no resolved position",
                    ));
                }
            }
            Some(if sense == Sense::Forward {
                [start, end]
            } else {
                [end, start]
            })
        }
        (None, None) => None,
        _ => return Err(broken("edge states one endpoint vertex")),
    };
    let named = ptr(node, "curve");
    let curve = named.filter(|index| nodes.contains_key(index));
    if endpoints.is_none() && curve.is_none() && crate::sp_curve::locate(nodes, first).is_none() {
        let reason = "vertexless edge has no carrier";
        return Err(if named.is_some() {
            unresolved(reason)
        } else {
            Unread {
                cause: Cause::Undecoded,
                reason,
                unresolved: false,
            }
        });
    }
    Ok(EdgeRead {
        fin: first.index(),
        endpoints,
        curve,
        curve_unresolved: named.is_some() && curve.is_none(),
    })
}

/// A fin of a loop's ring.
struct RingFin {
    fin: u32,
    edge: u32,
    vertex: Option<u32>,
}

enum LoopShape {
    Pole(u32),
    Ring(Vec<RingFin>),
}

/// Reads the boundary of a loop from its fin ring.
fn read_loop(
    nodes: &Nodes<'_>,
    edges: &mut EdgeReads,
    loop_index: u32,
) -> Result<LoopShape, Unread> {
    let loop_ = *nodes
        .get(&loop_index)
        .ok_or(unresolved("unresolved loop"))?;
    let first = ptr(loop_, "halfedge").ok_or(broken("loop has no fin"))?;
    let mut current = first;
    let mut ring = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(current) {
            return Err(broken("fin ring has a secondary cycle"));
        }
        let fin = *nodes.get(&current).ok_or(unresolved("unresolved fin"))?;
        if fin.char("sense") == Some(b'?')
            && ptr(fin, "forward") == Some(current)
            && ptr(fin, "backward") == Some(current)
            && ptr(fin, "edge").is_none()
        {
            let vertex = ptr(fin, "vertex").ok_or(broken("pole fin has no vertex"))?;
            if vertex_position(nodes, vertex).is_none() {
                return Err(position_defect(
                    nodes,
                    vertex,
                    "pole vertex has no resolved position",
                ));
            }
            return Ok(LoopShape::Pole(vertex));
        }
        let edge = ptr(fin, "edge").ok_or(broken("fin has no edge"))?;
        edges
            .entry(edge)
            .or_insert_with(|| read_edge(nodes, edge))
            .as_ref()
            .map_err(|unread| *unread)?;
        sense(fin).ok_or(broken("fin has an invalid sense"))?;
        ring.push(RingFin {
            fin: current,
            edge,
            vertex: ptr(fin, "vertex"),
        });
        current = ptr(fin, "forward").ok_or(broken("fin has no successor"))?;
        if current == first {
            return Ok(LoopShape::Ring(ring));
        }
    }
}

/// A face whose every loop read.
struct FaceRead {
    index: u32,
    shell: u32,
    /// The surface node, or the face's own node index for the unknown surface
    /// that stands for a missing reference.
    surface: u32,
    sense: Sense,
    loops: Vec<(u32, LoopShape)>,
}

/// The document of one partition, and the `res_linear` (metres) that each of
/// its bodies stores. `displays` maps a body identifier to its body entry
/// (§12.2); a body whose identifier it does not name has no stated display
/// state or name.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    records: &PrimaryRecords<'_>,
    stream: u32,
    origin: &Origin,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
    losses: &mut Vec<LossNote>,
) -> Result<(CadIr, BTreeMap<BodyId, Option<f64>>), CodecError> {
    let mut nodes = BTreeMap::new();
    for node in records.nodes() {
        if nodes.insert(node.index(), node).is_some() {
            return Err(malformed("duplicate Parasolid node index"));
        }
    }
    let stopped = !records.is_terminated();
    let mut ir = CadIr::empty();
    let mut selected_shells = BTreeMap::new();
    let mut stored_resolutions = BTreeMap::new();
    for body in nodes
        .values()
        .copied()
        .filter(|node| node.kind() == kind::BODY)
    {
        stored_resolutions.insert(body_id(stream, body.index()), body.real("res_linear"));
        let body_kind = match body.byte("body_type") {
            Some(1) => BodyKind::Solid,
            Some(2) => BodyKind::Wire,
            Some(3) => BodyKind::Sheet,
            Some(6) => BodyKind::General,
            _ => {
                losses.push(
                    SolidEdgeLossCode::BodyKindAssumed
                        .note("unknown body kind uses general topology"),
                );
                BodyKind::General
            }
        };
        // A primary partition holds the body in its own coordinates and
        // states no instance for it. An instance reference has no read
        // transform, so the body keeps those coordinates and the placement is
        // charged.
        if ptr(body, "ref_instance").is_some() {
            losses.push(SolidEdgeLossCode::BodyPlacementUnread.note(
                "a body names an instance whose transform is not read; the body keeps the coordinates of its partition",
            ));
        }
        // CADIR states no construction role for a body. The role stays in the
        // loss so that a consumer does not read the body as design geometry.
        let role = body_role(&nodes, body.index());
        if let Some(number) =
            role.filter(|number| *number != ROLE_DESIGN && *number != ROLE_CONSTRUCTION)
        {
            losses.push(
                SolidEdgeLossCode::BodyRoleAssumed
                    .note(format!("body role {number} is read as design geometry")),
            );
        }
        if role == Some(ROLE_CONSTRUCTION) {
            losses.push(SolidEdgeLossCode::BodyConstruction.note(format!(
                "the body of node {} is a construction body, not design geometry",
                body.index()
            )));
        }
        let entry =
            body_identifier(&nodes, body.index()).and_then(|identifier| displays.get(&identifier));
        let name = entry
            .and_then(|entry| entry.name.clone())
            .filter(|name| !name.is_empty());
        if name.is_some() {
            losses.push(SolidEdgeLossCode::BodyNameAssumed.note(format!(
                "the PartsLiteData body name of the body of node {} is read as the body name, not the display name",
                body.index()
            )));
        }
        ir.geometry.bodies.push(Body {
            id: body_id(stream, body.index()),
            kind: body_kind,
            transform: None,
            name,
            color: None,
            visible: entry.map(|entry| entry.displayed),
            unstated: None,
        });
        let mut candidates = Vec::new();
        for region in nodes
            .values()
            .copied()
            .filter(|node| node.kind() == kind::REGION && ptr(*node, "body") == Some(body.index()))
        {
            let (shells, defect) = chain(&nodes, ptr(region, "shell"), "next");
            chain_losses(defect, "a region's shells", losses);
            let truncated = defect.is_some();
            let owns_faces = shells.iter().any(|shell| {
                nodes
                    .get(shell)
                    .and_then(|shell| ptr(*shell, "face"))
                    .is_some_and(|face| nodes.contains_key(&face))
            });
            candidates.push((region, shells, owns_faces, truncated));
        }
        // A void region that owns no face has its boundary in the shell of a
        // neighbouring region and transfers no region of its own when the body
        // also has a solid region or a region that owns a face.
        let has_material = candidates
            .iter()
            .any(|(region, _, owns_faces, _)| *owns_faces || region.char("type") == Some(b'S'));
        let mut regions = Vec::new();
        for (region, shells, owns_faces, truncated) in candidates {
            if has_material && !owns_faces && region.char("type") != Some(b'S') {
                continue;
            }
            for shell in &shells {
                selected_shells.insert(*shell, region.index());
            }
            let mut record = Region::new(
                region_id(stream, region.index()),
                body_id(stream, body.index()),
                shells
                    .into_iter()
                    .map(|shell| shell_id(stream, shell))
                    .collect(),
            );
            if truncated {
                // The chain stops at its defect: the shells after it are not
                // stated.
                record.unstated = Some(if record.stated_shells().next().is_some() {
                    RegionUnstated::Voids
                } else {
                    RegionUnstated::Unclassified { shells: Vec::new() }
                });
            }
            regions.push(record);
        }
        if regions.is_empty() {
            let (shells, defect) = chain(&nodes, ptr(body, "shell"), "next");
            chain_losses(defect, "a body's shells", losses);
            for shell in &shells {
                selected_shells.insert(*shell, body.index());
            }
            let mut record = Region::new(
                region_id(stream, body.index()),
                body_id(stream, body.index()),
                shells
                    .into_iter()
                    .map(|shell| shell_id(stream, shell))
                    .collect(),
            );
            if defect.is_some() {
                record.unstated = Some(if record.stated_shells().next().is_some() {
                    RegionUnstated::Voids
                } else {
                    RegionUnstated::Unclassified { shells: Vec::new() }
                });
            }
            regions.push(record);
        }
        ir.geometry.regions.extend(regions);
    }
    let mut face_shells = BTreeMap::new();
    // Shells that do not state every member.
    let mut partial_shells: BTreeSet<ShellId> = BTreeSet::new();
    // The shells of each region that hold faces.
    let mut region_face_shells: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (shell_index, region) in selected_shells {
        let Some(shell) = nodes.get(&shell_index).copied() else {
            continue;
        };
        if ptr(shell, "edge").is_some() || ptr(shell, "vertex").is_some() {
            losses.push(
                SolidEdgeLossCode::WireTopologyUnsupported
                    .note("free shell edges and vertices remain undecoded"),
            );
            partial_shells.insert(shell_id(stream, shell_index));
        }
        ir.geometry.shells.push(Shell::new(
            shell_id(stream, shell_index),
            region_id(stream, region),
        ));
        let (shell_faces, defect) = chain(&nodes, ptr(shell, "face"), "next");
        if defect.is_some() {
            partial_shells.insert(shell_id(stream, shell_index));
        }
        chain_losses(defect, "a shell's faces", losses);
        if !shell_faces.is_empty() {
            region_face_shells
                .entry(region)
                .or_default()
                .push(shell_index);
        }
        for face in shell_faces {
            face_shells.entry(face).or_insert(shell_index);
        }
    }
    let mut edges = BTreeSet::new();
    let mut fit_tolerances: BTreeMap<CurveId, f64> = BTreeMap::new();
    // Largest departure of a carrier from the faces it bounds, where it
    // exceeds the document tolerance.
    let mut departures: BTreeMap<CurveId, f64> = BTreeMap::new();
    ir.tolerances = precision::part_tolerances(
        stored_resolutions
            .values()
            .filter_map(|res_linear| res_linear.and_then(precision::linear_precision)),
    );
    let document_linear = ir.tolerances.linear.get();
    let mut vertices = BTreeSet::new();
    let mut surfaces = BTreeSet::new();
    // Faces with no surface reference stand on an unknown surface that takes
    // the face's own node index.
    let mut surfaceless = Vec::new();
    // Surfaces that an intersection carrier names as a support.
    let mut supports = BTreeSet::new();
    let mut emitted = Emitted::default();
    let mut edge_reads = EdgeReads::new();
    let mut face_reads = Vec::new();
    for (face_index, shell) in &face_shells {
        let (face_index, shell) = (*face_index, *shell);
        let Some(face) = nodes.get(&face_index).copied() else {
            continue;
        };
        let (loop_nodes, defect) = chain(&nodes, ptr(face, "loop"), "next");
        let Some(face_sense) = sense(face) else {
            let id = face_id(stream, face_index);
            losses.push(origin.given_up(
                &id,
                Some(face),
                Cause::Unreadable,
                "a face states no orientation; the face and its loops are not transferred",
            ));
            drop_loops(&nodes, stream, &id, loop_nodes, losses);
            continue;
        };
        let mut complete = defect.is_none();
        let mut loops = Vec::new();
        let mut unreadable = None;
        for loop_index in loop_nodes {
            match read_loop(&nodes, &mut edge_reads, loop_index) {
                Ok(shape) => loops.push((loop_index, shape)),
                Err(unread) => {
                    complete = false;
                    losses.push(origin.given_up(
                        loop_id(stream, loop_index),
                        nodes.get(&loop_index).copied(),
                        unread.cause(stopped),
                        format_args!("a loop does not read: {}", unread.reason),
                    ));
                    drop_fins(&nodes, stream, loop_index, losses);
                    unreadable.get_or_insert(loop_index);
                }
            }
        }
        if !complete {
            let id = face_id(stream, face_index);
            if let Some(loop_index) = unreadable {
                chain_losses(defect, "a face's loops", losses);
                losses.push(dropped_with(&id, loop_id(stream, loop_index)));
            } else if let Some(defect) = defect {
                let cause = if stopped && defect == ChainDefect::Unresolved {
                    Cause::Undecoded
                } else {
                    Cause::Unreadable
                };
                losses.push(origin.given_up(
                    &id,
                    Some(face),
                    cause,
                    format_args!(
                        "{} of a face's loops; the face is not transferred",
                        defect.text()
                    ),
                ));
            }
            drop_loops(
                &nodes,
                stream,
                &id,
                loops.iter().map(|(loop_index, _)| *loop_index),
                losses,
            );
            continue;
        }
        let surface = if let Some(surface) = ptr(face, "surface") {
            surfaces.insert(surface);
            surface
        } else {
            surfaceless.push(face_index);
            face_index
        };
        for (_, shape) in &loops {
            match shape {
                LoopShape::Pole(vertex) => {
                    vertices.insert(*vertex);
                }
                LoopShape::Ring(ring) => {
                    for fin in ring {
                        edges.insert(fin.edge);
                        match fin.vertex {
                            Some(vertex) if vertex_position(&nodes, vertex).is_some() => {
                                vertices.insert(vertex);
                            }
                            Some(_) => losses.push(
                                SolidEdgeLossCode::VertexUnresolved
                                    .note("a fin names a vertex that has no resolved position"),
                            ),
                            None => {}
                        }
                    }
                }
            }
        }
        face_reads.push(FaceRead {
            index: face_index,
            shell,
            surface,
            sense: face_sense,
            loops,
        });
    }
    for edge in &edges {
        if let Some(Ok(EdgeRead {
            endpoints: Some(ends),
            ..
        })) = edge_reads.get(edge)
        {
            vertices.extend(ends);
        }
    }
    for edge in &edges {
        if let Some(source) = nodes
            .get(edge)
            .and_then(|edge| ptr(*edge, "curve"))
            .and_then(|curve| nodes.get(&curve))
            .copied()
            .map(|curve| geometry::trim_basis(&nodes, curve))
            .filter(|curve| curve.kind() == kind::INTERSECTION)
        {
            if let Some(pair) = source.pointer_array::<2>("surface") {
                supports.extend(
                    pair.into_iter()
                        .filter(|index| *index > 1 && nodes.contains_key(index)),
                );
            }
        }
    }
    surfaces.extend(&supports);
    for surface in surfaces {
        if emitted
            .surface(&ir, &resolved_surface(&nodes, stream, surface))
            .is_some()
        {
            continue;
        }
        let Some(node) = nodes.get(&surface).copied() else {
            losses.push(
                SolidEdgeLossCode::SurfaceUnresolved.note(
                    "a face names a surface node that does not resolve; its carrier is unknown",
                ),
            );
            ir.geometry.surfaces.push(Surface {
                id: resolved_surface(&nodes, stream, surface),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
                source_object: None,
            });
            continue;
        };
        if matches!(
            node.kind(),
            kind::BLEND_SURF | kind::BLEND_BOUND | kind::OFFSET_SURF
        ) {
            if construction_surface(ctx, &nodes, &mut ir, &mut emitted, stream, surface, 0)? {
                continue;
            }
        }
        if node.kind() == kind::SPUN_SURF {
            spun_surface(&nodes, &mut ir, &mut emitted, stream, surface, node, losses)?;
            continue;
        }
        if node.kind() == kind::SWEPT_SURF {
            swept_surface(&nodes, &mut ir, &mut emitted, stream, surface, node, losses)?;
            continue;
        }
        let geometry = geometry::surface(&nodes, node).unwrap_or_else(|| {
            let kind_at = |index: Option<u32>| {
                index.and_then(|index| nodes.get(&index)).map_or(0, |node| node.kind())
            };
            let supports = node.pointer_array::<2>("surface").unwrap_or_default();
            losses.push(SolidEdgeLossCode::SurfaceUnsupported.note(format!(
                "surface node type {} has an unsupported carrier: subtype {:?}, zero range {}, supports {} {}, spine {}",
                node.kind(),
                node.char("blend_type"),
                node.real_array::<2>("range").is_some_and(|r| r == [0.0, 0.0]),
                kind_at(Some(supports[0])),
                kind_at(Some(supports[1])),
                kind_at(node.pointer("spine")),
            )));
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        });
        ir.geometry.surfaces.push(Surface {
            id: resolved_surface(&nodes, stream, surface),
            geometry,
            source_object: None,
        });
    }
    for face in &surfaceless {
        losses.push(
            SolidEdgeLossCode::SurfaceUnresolved
                .note("a face names no surface; its carrier is unknown"),
        );
        ir.geometry.surfaces.push(Surface {
            id: surface_id(stream, *face),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
    }
    for vertex in vertices {
        let Some(position) = vertex_point(&nodes, vertex) else {
            continue;
        };
        let Some(point) = nodes.get(&vertex).and_then(|node| ptr(*node, "point")) else {
            continue;
        };
        let Some(node) = nodes.get(&vertex).copied() else {
            continue;
        };
        if emitted.points.insert(point_id(stream, point)) {
            ir.geometry
                .points
                .push(Point::new(point_id(stream, point), position, None));
        }
        ir.geometry.vertices.push(Vertex {
            id: vertex_id(stream, vertex),
            point: point_id(stream, point),
            tolerance: tolerance(node, losses),
        });
    }
    let mut dropped_edges = BTreeSet::new();
    for edge in edges {
        let (Some(node), Some(Ok(read))) = (nodes.get(&edge).copied(), edge_reads.get(&edge))
        else {
            continue;
        };
        let first = nodes.get(&read.fin).copied();
        let mut endpoints = read.endpoints;
        let mut carrier = EdgeCarrier::Free;
        let mut unsampled = false;
        if read.curve_unresolved {
            losses.push(
                SolidEdgeLossCode::CurveUnresolved
                    .note("an edge names a carrier node that does not resolve"),
            );
        }
        if let Some(curve_index) = read.curve {
            let Some(source) = nodes.get(&curve_index).copied() else {
                continue;
            };
            if geometry::runs_against_carrier(&nodes, source) {
                endpoints = endpoints.map(|[start, end]| [end, start]);
            }
            if !emitted.curves.contains_key(&curve_id(stream, curve_index)) {
                let mut definition = None;
                let mut reason = "carrier fields are unsupported";
                let mut projected = geometry::curve(&nodes, source);
                let mut interior_isoline = false;
                let construction = geometry::trim_basis(&nodes, source);
                if projected.is_none() && construction.kind() == kind::SP_CURVE {
                    let target = crate::sp_curve::FIT_TOLERANCE_MM.min(0.5 * document_linear);
                    if let Some(sampled) =
                        crate::sp_curve::edge_sample(ctx, &nodes, source, target)?
                    {
                        let owner = curve_id(stream, curve_index);
                        fit_tolerances.insert(owner.clone(), sampled.fit_tolerance);
                        if sampled.departure > document_linear {
                            departures.insert(owner, sampled.departure);
                            losses.push(SolidEdgeLossCode::EdgeToleranceWidened.note(
                                "a sampled edge carrier departs from its support surface by more than the document tolerance; the edge states that departure as its tolerance",
                            ));
                        }
                        projected = Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                            sampled.curve,
                        )));
                        losses.push(SolidEdgeLossCode::EdgeCarrierSampled.note(
                            "an edge states its curve in the parameter space of its support surface; the model-space carrier is that curve sampled through the support",
                        ));
                    }
                }
                if projected.is_none() && construction.kind() == kind::INTERSECTION {
                    projected = crate::intersection::nurbs_isoline(ctx, &nodes, construction)?;
                    interior_isoline = projected.is_some();
                    if interior_isoline {
                        losses.push(SolidEdgeLossCode::IntersectionNurbsIsolineAssumed.note(
                            "the unique NURBS isoline contained in the support plane and containing both chart witnesses supplies the intersection branch",
                        ));
                    }
                }
                if projected.is_none() && construction.kind() == kind::INTERSECTION {
                    match crate::chart::project(ctx, &nodes, construction) {
                        Ok(mut chart)
                            if chart.supports.iter().all(|index| nodes.contains_key(index)) =>
                        {
                            let owner = curve_id(stream, curve_index);
                            if let Some(fit) = &chart.fit {
                                fit_tolerances.insert(owner.clone(), fit.fit_tolerance().get());
                            }
                            if let Some((departure, moved)) = crate::trace::conform(
                                ctx,
                                &nodes,
                                &mut chart,
                                endpoints.and_then(|[start, end]| {
                                    Some([
                                        vertex_position(&nodes, start)?,
                                        vertex_position(&nodes, end)?,
                                    ])
                                }),
                                document_linear,
                            )? {
                                if moved {
                                    // The curve holds the vertex positions, so the
                                    // trim admits only the carrier's departure.
                                    fit_tolerances.insert(owner.clone(), departure);
                                }
                                if departure > document_linear {
                                    departures.insert(owner, departure);
                                    losses.push(SolidEdgeLossCode::EdgeToleranceWidened.note(
                                        "an intersection carrier departs from its support surfaces by more than the document tolerance; the edge states that departure as its tolerance",
                                    ));
                                }
                            }
                            match cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext::without_discontinuities(chart.supports.map(|support| {
                                    cadmpeg_ir::geometry::intersection_curves::IntcurveSupportSide {
                                        surface: Some(resolved_surface(&nodes, stream, support)),
                                        pcurve: None,
                                    }
                                }), chart.range) {
                                Ok(context) => {
                                    definition = Some(cadmpeg_ir::geometry::ProceduralCurve::new(
                                        construction_id(stream, curve_index),
                                        ProceduralCurveDefinition::Intersection {
                                            context,
                                            asm: None,
                                            cache: chart.fit,
                                        },
                                    ));
                                    projected = Some(CurveGeometry::Solved(
                                        SolvedCurveGeometry::Nurbs(chart.curve),
                                    ));
                                    losses.push(SolidEdgeLossCode::IntersectionChartReduced.note(
                                        "surface-intersection construction and chart cache are retained, the chart cache moved onto its support surfaces; angular and parameter error fields remain unmapped",
                                    ));
                                }
                                Err(_) => {
                                    reason = "intersection support context is invalid";
                                }
                            }
                        }
                        Ok(_) => reason = "intersection support references do not resolve",
                        Err(crate::chart::ChartError::Data(message)) => reason = message,
                        Err(crate::chart::ChartError::Refusal(error)) => return Err(error),
                    }
                } else if source.kind() == kind::INTERSECTION {
                    if !crate::intersection::frame_from_chart(&nodes, source) {
                        losses.push(SolidEdgeLossCode::IntersectionFrameFromSupportsAssumed.note(
                            "ordered oriented support normals set the curve direction because its chart is unresolved",
                        ));
                    }
                    if crate::intersection::planar_nurbs_support(&nodes, source) {
                        losses.push(SolidEdgeLossCode::IntersectionPlanarSupportAssumed.note(
                            "coplanar NURBS poles define a plane for the intersection carrier",
                        ));
                    } else if !interior_isoline
                        && crate::intersection::support_kinds(&nodes, source)
                            .contains(&kind::B_SURFACE)
                    {
                        losses.push(SolidEdgeLossCode::IntersectionNurbsBoundaryAssumed.note(
                            "the unique clamped NURBS boundary contained in the support plane supplies the intersection branch",
                        ));
                    }
                }
                let geometry = projected.unwrap_or_else(|| {
                    losses.push(SolidEdgeLossCode::CurveUnsupported.note(format!(
                        "curve node type {} has an unsupported carrier with support types {:?}: {reason}",
                        source.kind(), crate::intersection::support_kinds(&nodes, construction),
                    )));
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None })
                });
                let owner = curve_id(stream, curve_index);
                emitted.push_curve(
                    &mut ir,
                    Curve {
                        id: owner.clone(),
                        geometry,
                        parameter_range: None,
                        source_object: None,
                    },
                );
                if let Some(definition) = definition {
                    if let Err(error) =
                        cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
                            .add_curve(&mut ir.geometry, &owner, definition)?
                    {
                        losses.push(SolidEdgeLossCode::CurveConstructionDropped.note(format!(
                            "the surface-intersection construction is not admitted: {error}"
                        )));
                    }
                }
            }
            carrier = EdgeCarrier::Curve(curve_id(stream, curve_index));
        } else if let Some((sp, stated, range)) =
            first.and_then(|first| crate::sp_curve::locate(&nodes, first))
        {
            let target = crate::sp_curve::FIT_TOLERANCE_MM.min(0.5 * document_linear);
            if let Some(sampled) = crate::sp_curve::sample(ctx, &nodes, sp, range, target)? {
                let owner = curve_id(stream, stated);
                if !emitted.curves.contains_key(&owner) {
                    fit_tolerances.insert(owner.clone(), sampled.fit_tolerance);
                    if sampled.departure > document_linear {
                        departures.insert(owner.clone(), sampled.departure);
                        losses.push(SolidEdgeLossCode::EdgeToleranceWidened.note(
                            "a sampled tolerant-edge carrier departs from its curve by more than the document tolerance; the edge states that departure as its tolerance",
                        ));
                    }
                    emitted.push_curve(
                        &mut ir,
                        Curve {
                            id: owner.clone(),
                            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                sampled.curve,
                            )),
                            parameter_range: None,
                            source_object: None,
                        },
                    );
                    losses.push(SolidEdgeLossCode::EdgeCarrierSampled.note(
                        "a tolerant edge states its curve in the parameter space of its support surface; the model-space carrier is that curve sampled through the support",
                    ));
                }
                carrier = EdgeCarrier::Curve(owner);
            } else {
                unsampled = true;
            }
        }
        let ends = match endpoints {
            Some([start, end]) => Some(EdgeEnds::new(
                vertex_id(stream, start),
                vertex_id(stream, end),
            )),
            None => ring_vertex(ctx, &mut ir, &mut emitted, stream, edge, &carrier)?,
        };
        if ends.is_none() && carrier.curve().is_none() {
            // A vertexless edge bounds no extent without a carrier.
            losses.push(
                origin
                    .span(
                        GivenUpRecord::new(
                            edge_id(stream, edge),
                            Cause::Undecoded,
                            format_args!("a vertexless edge has no carrier: {UNSAMPLED}"),
                        ),
                        Some(node),
                    )
                    .loss(),
            );
            dropped_edges.insert(edge);
            continue;
        }
        if unsampled {
            losses.push(SolidEdgeLossCode::CurveUnsupported.note(UNSAMPLED));
        }
        let stated = tolerance(node, losses);
        let departure = carrier
            .curve()
            .and_then(|curve| departures.get(curve).copied());
        ir.geometry.edges.push(Edge {
            id: edge_id(stream, edge),
            carrier,
            ends,
            tolerance: widened(stated, departure, document_linear),
        });
    }
    let mut fins = BTreeMap::new();
    // Faces dropped after their surface was stated, with that surface.
    let mut dropped_faces = Vec::new();
    for face in face_reads {
        let mut loop_ids = Vec::new();
        let mut face_loops = Vec::new();
        let face_loop_indices = face
            .loops
            .iter()
            .map(|(loop_index, _)| *loop_index)
            .collect::<Vec<_>>();
        // The first loop the face cannot keep, and the dropped edge its ring
        // uses, if that is why.
        let mut unusable = None;
        for (loop_index, shape) in face.loops {
            let boundary = match shape {
                LoopShape::Pole(vertex) => LoopBoundary::Vertex {
                    vertex: vertex_id(stream, vertex),
                    pcurves: Vec::new(),
                },
                LoopShape::Ring(ring) => {
                    if let Some(fin) = ring.iter().find(|fin| dropped_edges.contains(&fin.edge)) {
                        unusable = Some((loop_index, Some(fin.edge)));
                        break;
                    }
                    let Ok(ring_boundary) = LoopRing::new(
                        ring.iter().map(|fin| coedge_id(stream, fin.fin)).collect(),
                        Vec::new(),
                    ) else {
                        unusable = Some((loop_index, None));
                        break;
                    };
                    face_loops.extend(ring.iter().map(|fin| (fin.fin, loop_index, fin.edge)));
                    LoopBoundary::Ring(ring_boundary)
                }
            };
            loop_ids.push(loop_id(stream, loop_index));
            ir.geometry.loops.push(Loop {
                id: loop_id(stream, loop_index),
                face: face_id(stream, face.index),
                boundary,
            });
        }
        if let Some((bad_loop, edge)) = unusable {
            let bad = loop_id(stream, bad_loop);
            match edge {
                Some(edge) => losses.push(dropped_with(&bad, edge_id(stream, edge))),
                None => losses.push(origin.given_up(
                    &bad,
                    nodes.get(&bad_loop).copied(),
                    Cause::Unreadable,
                    "the fins of a loop do not form a ring",
                )),
            }
            drop_fins(&nodes, stream, bad_loop, losses);
            let face_id = face_id(stream, face.index);
            losses.push(dropped_with(&face_id, &bad));
            drop_loops(
                &nodes,
                stream,
                &face_id,
                face_loop_indices
                    .into_iter()
                    .filter(|loop_index| *loop_index != bad_loop),
                losses,
            );
            // The loops already admitted for this face leave with it.
            ir.geometry.loops.retain(|loop_| loop_.face != face_id);
            dropped_faces.push((face_id, face.surface));
            continue;
        }
        fins.extend(
            face_loops
                .into_iter()
                .map(|(fin, loop_index, edge)| (fin, (loop_index, edge))),
        );
        let mut face_sense = face.sense;
        // The surface index is the face's own index when the face states no
        // surface, and the face then has no carrier sense to compose.
        let carrier = nodes
            .get(&face.surface)
            .copied()
            .filter(|_| face.surface != face.index);
        if let Some(carrier) = carrier {
            let negative_major = matches!(
                geometry::analytic(carrier),
                Some(cadmpeg_parasolid::geometry::Analytic::Surface {
                    negative_major: true,
                    ..
                })
            );
            if (carrier.char("sense") == Some(b'-')) != negative_major {
                face_sense = reverse(face_sense);
            }
            if carrier.kind() == kind::SPUN_SURF && std::env::var_os("SE_SPUN_NOFLIP").is_none() {
                face_sense = reverse(face_sense);
            }
        }
        let Some(face_node) = nodes.get(&face.index).copied() else {
            continue;
        };
        let surface = resolved_surface(&nodes, stream, face.surface);
        let carrier_geometry = if loop_ids.is_empty() {
            ir.geometry
                .surfaces
                .iter()
                .find(|candidate| candidate.id == surface)
                .map(|candidate| &candidate.geometry)
        } else {
            None
        };
        let (loops, unbounded) = FaceLoops::unspecified_on(loop_ids, carrier_geometry);
        let id = face_id(stream, face.index);
        if let Some(carrier_kind) = unbounded {
            losses.push(SolidEdgeLossCode::TopologyFaceBoundaryUnstated.note(format!(
                "partition {stream} FACE {} states no loop on a {carrier_kind}, which no face covers whole: face {} is stated partial",
                face.index,
                id.as_str()
            )));
        }
        ir.geometry.faces.push(Face {
            id,
            shell: shell_id(stream, face.shell),
            surface,
            sense: face_sense,
            loops,
            name: None,
            color: None,
            tolerance: tolerance(face_node, losses),
        });
    }
    drop_unused_surfaces(&nodes, &mut ir, stream, &supports, dropped_faces, losses);
    let transferred: BTreeSet<&FaceId> = ir.geometry.faces.iter().map(|face| &face.id).collect();
    for (face, shell) in &face_shells {
        if !transferred.contains(&face_id(stream, *face)) {
            partial_shells.insert(shell_id(stream, *shell));
        }
    }
    for shell in &mut ir.geometry.shells {
        if partial_shells.contains(&shell.id) {
            // A face that did not transfer leaves the shell open in the
            // model, so the shell states that its faces are incomplete.
            shell.unstated = Some(Unstated::Members);
        }
    }
    let populated: BTreeSet<&ShellId> = ir.geometry.faces.iter().map(|face| &face.shell).collect();
    for shells in region_face_shells.values() {
        if !shells
            .iter()
            .any(|shell| populated.contains(&shell_id(stream, *shell)))
        {
            losses.push(
                SolidEdgeLossCode::RegionFacesUntransferred
                    .note("a region owns faces and none of them is transferred"),
            );
        }
    }
    for (fin, (loop_index, edge)) in &fins {
        let (Some(node), Some(edge_node)) = (nodes.get(fin).copied(), nodes.get(edge).copied())
        else {
            continue;
        };
        let Some(mut use_sense) = sense(node) else {
            continue;
        };
        let curve = ptr(edge_node, "curve")
            .and_then(|index| nodes.get(&index))
            .copied();
        if curve.is_some_and(|curve| geometry::runs_against_carrier(&nodes, curve)) {
            use_sense = reverse(use_sense);
        }
        // The next fin around the edge that a transferred loop uses.
        let mut radial = *fin;
        let mut seen = BTreeSet::new();
        let mut walker = ptr(node, "other");
        while let Some(other) = walker {
            if fins.contains_key(&other) {
                radial = other;
                break;
            }
            if !seen.insert(other) {
                break;
            }
            walker = nodes.get(&other).and_then(|node| ptr(*node, "other"));
        }
        ir.geometry.coedges.push(Coedge {
            id: coedge_id(stream, *fin),
            owner_loop: loop_id(stream, *loop_index),
            edge: edge_id(stream, *edge),
            radial_next: coedge_id(stream, radial),
            sense: use_sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
    }
    trim_edges(ctx, &mut ir, &fit_tolerances, document_linear, losses)?;
    Ok((ir, stored_resolutions))
}

/// The surfaces and the curve that a construction names.
fn construction_inputs(
    definition: &ProceduralSurfaceDefinition,
) -> (Vec<SurfaceId>, Option<CurveId>) {
    match definition {
        ProceduralSurfaceDefinition::LinearSweep(sweep) => {
            (Vec::new(), Some(sweep.directrix().clone()))
        }
        ProceduralSurfaceDefinition::AxisRevolution(revolution) => {
            (Vec::new(), Some(revolution.directrix().clone()))
        }
        ProceduralSurfaceDefinition::Offset(offset) => (vec![offset.support().clone()], None),
        ProceduralSurfaceDefinition::Blend(blend) => (
            blend
                .supports()
                .iter()
                .flatten()
                .map(|support| support.surface.clone())
                .collect(),
            blend.spine().clone(),
        ),
        _ => (Vec::new(), None),
    }
}

/// Drops the surface of each face of `dropped`, and each surface of
/// `supports`, that no stated face uses and no stated construction names. Its
/// construction leaves with it, and so do the surfaces and the curve of that
/// construction where nothing else uses them. An intersection curve that is
/// stated without its construction names no support.
fn drop_unused_surfaces(
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    stream: u32,
    supports: &BTreeSet<u32>,
    dropped: Vec<(FaceId, u32)>,
    losses: &mut Vec<LossNote>,
) {
    let constructions: BTreeMap<_, _> = ir
        .geometry
        .procedural_surfaces
        .iter()
        .map(|procedural| (&procedural.id, procedural.definition()))
        .collect();
    let inputs: BTreeMap<SurfaceId, (Vec<SurfaceId>, Option<CurveId>)> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            let definition = constructions.get(surface.geometry.procedural_construction()?)?;
            Some((surface.id.clone(), construction_inputs(definition)))
        })
        .collect();
    let mut pending: Vec<SurfaceId> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.surface.clone())
        .collect();
    for procedural in &ir.geometry.procedural_curves {
        if let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() {
            pending.extend(
                context
                    .sides()
                    .iter()
                    .filter_map(|side| side.surface.clone()),
            );
        }
    }
    let mut named = BTreeSet::new();
    while let Some(surface) = pending.pop() {
        if let Some((surfaces, _)) = inputs.get(&surface) {
            if !named.contains(&surface) {
                pending.extend(surfaces.iter().cloned());
            }
        }
        named.insert(surface);
    }
    let mut unused: Vec<(Option<FaceId>, SurfaceId)> = supports
        .iter()
        .map(|index| (None, resolved_surface(nodes, stream, *index)))
        .chain(
            dropped
                .into_iter()
                .map(|(face, index)| (Some(face), resolved_surface(nodes, stream, index))),
        )
        .collect();
    while let Some((face, surface)) = unused.pop() {
        if named.contains(&surface) {
            continue;
        }
        let Some(slot) = ir
            .geometry
            .surfaces
            .iter()
            .position(|record| record.id == surface)
        else {
            continue;
        };
        let record = ir.geometry.surfaces.remove(slot);
        losses.push(match face {
            Some(face) => dropped_with(&surface, &face),
            None => SolidEdgeLossCode::IntersectionSupportDropped.note(format!(
                "surface {} supports only intersection curves that are stated without their construction",
                surface.as_str()
            )),
        });
        let Some(construction) = record.geometry.procedural_construction() else {
            continue;
        };
        ir.geometry
            .procedural_surfaces
            .retain(|procedural| &procedural.id != construction);
        losses.push(dropped_with(construction, &surface));
        let Some((surfaces, curve)) = inputs.get(&surface) else {
            continue;
        };
        unused.extend(surfaces.iter().map(|input| (None, input.clone())));
        let Some(curve) = curve else {
            continue;
        };
        let used = ir
            .geometry
            .edges
            .iter()
            .any(|edge| edge.carrier.curve() == Some(curve))
            || ir.geometry.procedural_surfaces.iter().any(|procedural| {
                construction_inputs(procedural.definition()).1.as_ref() == Some(curve)
            });
        if !used {
            ir.geometry.curves.retain(|record| &record.id != curve);
            losses.push(dropped_with(curve, &surface));
        }
    }
}

fn construction_surface(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    stream: u32,
    index: u32,
    depth: usize,
) -> Result<bool, CodecError> {
    let lengths = (
        ir.geometry.surfaces.len(),
        ir.geometry.curves.len(),
        ir.geometry.procedural_surfaces.len(),
        ir.geometry.procedural_curves.len(),
    );
    let result = construction_surface_inner(ctx, nodes, ir, emitted, stream, index, depth);
    if !matches!(result, Ok(true)) {
        ir.geometry.surfaces.truncate(lengths.0);
        ir.geometry.curves.truncate(lengths.1);
        ir.geometry.procedural_surfaces.truncate(lengths.2);
        ir.geometry.procedural_curves.truncate(lengths.3);
        emitted.curves.retain(|_, slot| *slot < lengths.1);
        emitted.surfaces.retain(|_, slot| *slot < lengths.0);
        emitted.surface_count = emitted.surface_count.min(lengths.0);
    }
    result
}

fn construction_surface_inner(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    stream: u32,
    index: u32,
    depth: usize,
) -> Result<bool, CodecError> {
    use cadmpeg_ir::geometry::{
        blends::{BlendCrossSection, BlendRadiusLaw},
        surface_payloads::{BlendSurfacePayload, OffsetSurfaceConstruction},
        ProceduralSurface,
    };
    let owner = resolved_surface(nodes, stream, index);
    if let Some(surface) = emitted.surface(ir, &owner) {
        return Ok(!matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Unknown { .. })
        ));
    }
    if depth >= 32 {
        return Ok(false);
    }
    let Some(node) = nodes.get(&index).copied() else {
        return Ok(false);
    };
    let dependency = |index, ir: &mut CadIr, emitted: &mut Emitted| {
        construction_surface(ctx, nodes, ir, emitted, stream, index, depth + 1)
    };
    let definition = match node.kind() {
        kind::BLEND_BOUND => {
            let Some(blend) = node.pointer("blend") else {
                return Ok(false);
            };
            return dependency(blend, ir, emitted);
        }
        kind::BLEND_SURF => {
            let (Some(supports), Some(spine), Some(radii)) = (
                node.pointer_array::<2>("surface"),
                node.pointer("spine"),
                node.real_array::<2>("range"),
            ) else {
                return Ok(false);
            };
            if node.char("blend_type") != Some(b'R')
                || radii.iter().any(|r| !r.is_finite() || *r == 0.0)
                || (radii[0].abs() - radii[1].abs()).abs() > 1.0e-9
            {
                return Ok(false);
            }
            for support in supports {
                if !dependency(support, ir, emitted)? {
                    return Ok(false);
                }
            }
            let spine_id = curve_id(stream, spine);
            if !emitted.curves.contains_key(&spine_id) {
                let Some(source) = nodes.get(&spine).copied() else {
                    return Ok(false);
                };
                let source = geometry::trim_basis(nodes, source);
                let mut projected = geometry::curve(nodes, source);
                if projected.is_none() && source.kind() == kind::INTERSECTION {
                    projected = crate::intersection::nurbs_isoline(ctx, nodes, source)?;
                    if projected.is_none() {
                        match crate::chart::project(ctx, nodes, source) {
                            Ok(chart) => {
                                projected = Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                                    chart.curve,
                                )))
                            }
                            Err(crate::chart::ChartError::Refusal(error)) => return Err(error),
                            Err(crate::chart::ChartError::Data(_)) => {}
                        }
                    }
                }
                let Some(geometry) = projected else {
                    return Ok(false);
                };
                emitted.push_curve(
                    ir,
                    Curve {
                        id: spine_id.clone(),
                        geometry,
                        parameter_range: None,
                        source_object: None,
                    },
                );
            }
            let Some(thumbs) = node.real_array::<2>("thumb_weight") else {
                return Ok(false);
            };
            let offsets = std::array::from_fn::<_, 2, _>(|side| {
                cadmpeg_parasolid::xt::carrier::blend::stated_support_offset(
                    radii[side],
                    thumbs[side],
                    nodes
                        .get(&supports[side])
                        .is_some_and(|n| n.char("sense") == Some(b'-')),
                )
            });
            let [Some(first), Some(second)] = offsets else {
                return Ok(false);
            };
            let offsets = [first, second];
            let Some(radius) = cadmpeg_ir::scalar::Length::new(radii[0] * MM_PER_METRE) else {
                return Ok(false);
            };
            let Ok(payload) = BlendSurfacePayload::try_new(
                std::array::from_fn(|side| {
                    Some(cadmpeg_parasolid::xt::carrier::blend::support_from_offset(
                        resolved_surface(nodes, stream, supports[side]),
                        offsets[side],
                    ))
                }),
                Some(spine_id),
                BlendRadiusLaw::Constant {
                    signed_radius: radius,
                },
                BlendCrossSection::Circular,
                None,
            ) else {
                return Ok(false);
            };
            ProceduralSurfaceDefinition::Blend(payload)
        }
        kind::OFFSET_SURF => {
            let (Some(support), Some(distance)) = (node.pointer("surface"), node.real("offset"))
            else {
                return Ok(false);
            };
            if !dependency(support, ir, emitted)? {
                return Ok(false);
            }
            let support = resolved_surface(nodes, stream, support);
            let factor = cadmpeg_parasolid::xt::carrier::offset::offset_distance_factor(
                ir,
                &support,
                node.char("sense") == Some(b'-'),
            );
            let Some(distance) =
                cadmpeg_ir::scalar::FiniteReal::new(distance * MM_PER_METRE * factor)
            else {
                return Ok(false);
            };
            ProceduralSurfaceDefinition::Offset(
                OffsetSurfaceConstruction::neutral(support, distance)
                    .with_linear_support_extension(true),
            )
        }
        _ => {
            let Some(geometry) = geometry::surface(nodes, node) else {
                return Ok(false);
            };
            ir.geometry.surfaces.push(Surface {
                id: owner,
                geometry,
                source_object: None,
            });
            return Ok(true);
        }
    };
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        (u64::from(stream) << 32) | u64::from(index),
    );
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let admitted = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
        .add_surface(
            &mut ir.geometry,
            &owner,
            ProceduralSurface::new(construction.clone(), definition, None),
        )?;
    let parameter = node
        .pointer("spine")
        .and_then(|spine| emitted.curve(ir, &curve_id(stream, spine)))
        .and_then(|curve| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let knots = nurbs.knots().as_slice();
                Some(0.5 * knots[nurbs.degree() as usize] + 0.5 * knots[nurbs.pole_count()])
            }
            _ => curve
                .parameter_range
                .map(|range| 0.5 * range.lower() + 0.5 * range.upper()),
        })
        .unwrap_or(0.0);
    let evaluated = admitted.is_ok()
        && cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
            ctx, ir, &owner, parameter, 0.5,
        )?
        .is_some_and(|p| p.is_finite());
    if !evaluated {
        ir.geometry.surfaces.pop();
        ir.geometry
            .procedural_surfaces
            .retain(|p| p.id != construction);
    }
    Ok(evaluated)
}

fn spun_surface(
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    stream: u32,
    index: u32,
    node: Node<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let read = || {
        let profile = ptr(node, "profile")?;
        let base = node.vector("base")?;
        let axis = node.vector("axis")?;
        let origin = FinitePoint3::new(Point3::new(
            base[0] * MM_PER_METRE,
            base[1] * MM_PER_METRE,
            base[2] * MM_PER_METRE,
        ))?;
        let axis = cadmpeg_ir::units::SumSquaresUnitVector3::new(cadmpeg_ir::math::Vector3::new(
            axis[0], axis[1], axis[2],
        ))?;
        let direction = cadmpeg_ir::units::UnitVector3::new(*axis.as_raw())?;
        let id = curve_id(stream, profile);
        let pending = if let Some(curve) = emitted.curve(ir, &id) {
            if matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Unknown { .. })
            ) {
                return None;
            }
            None
        } else {
            Some(Curve {
                id: id.clone(),
                geometry: geometry::curve(nodes, *nodes.get(&profile)?)?,
                parameter_range: None,
                source_object: None,
            })
        };
        Some((id, pending, origin, direction))
    };
    let owner = surface_id(stream, index);
    let Some((profile, pending, origin, direction)) = read() else {
        losses.push(
            SolidEdgeLossCode::SurfaceSpunUnsupported
                .note("SPUN_SURF profile or axis does not read; its carrier is unknown"),
        );
        ir.geometry.surfaces.push(Surface {
            id: owner,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
        return Ok(());
    };
    let pushed = pending.is_some();
    if let Some(curve) = pending {
        emitted.push_curve(ir, curve);
    }
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        (u64::from(stream) << 32) | u64::from(index),
    );
    ir.geometry.surfaces.push(Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    let definition =
        cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::from_parts(
            profile.clone(),
            origin,
            direction,
        );
    let admitted = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
        .add_surface(
            &mut ir.geometry,
            &owner,
            cadmpeg_ir::geometry::ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::AxisRevolution(definition),
                None,
            ),
        )?;
    if let Err(error) = admitted {
        ir.geometry.surfaces.pop();
        if pushed {
            ir.geometry.curves.pop();
            emitted.curves.remove(&profile);
        }
        losses.push(
            SolidEdgeLossCode::SurfaceSpunUnsupported
                .note(format!("SPUN_SURF construction is not admitted: {error}")),
        );
        ir.geometry.surfaces.push(Surface {
            id: owner,
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
    }
    Ok(())
}

/// A `SWEPT_SURF` as the linear sweep of its section curve along its unit
/// direction, at unit parameter speed. The section curve joins the model when
/// no edge has introduced it yet. A finite non-null `scale` uses that same
/// linear sweep reading and charges `surface.swept-scale-assumed` (DR-1053). A
/// non-finite or unreadable `scale`, a missing, unresolved, or unsupported
/// section curve, or an unreadable, non-unit, or degenerate sweep vector keeps
/// an unknown carrier with a specific loss.
fn swept_surface(
    nodes: &Nodes<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    stream: u32,
    index: u32,
    node: Node<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let owner = resolved_surface(nodes, stream, index);
    let push_unknown = |ir: &mut CadIr, losses: &mut Vec<LossNote>, note: LossNote| {
        losses.push(note);
        ir.geometry.surfaces.push(Surface {
            id: owner.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            source_object: None,
        });
    };

    let stated_scale = match (node.is_null("scale"), node.real("scale")) {
        (Some(true), _) => false,
        (Some(false), Some(scale)) if scale.is_finite() => true,
        _ => {
            push_unknown(
                ir,
                losses,
                SolidEdgeLossCode::SurfaceSweptScaleUnsupported.note(format!(
                    "SWEPT_SURF surface node {index} has a non-finite or unreadable scale"
                )),
            );
            return Ok(());
        }
    };

    let Some(raw_sweep) = node.vector("sweep") else {
        push_unknown(
            ir,
            losses,
            SolidEdgeLossCode::SurfaceSweptVectorUnsupported.note(format!(
                "SWEPT_SURF surface node {index} states no sweep vector"
            )),
        );
        return Ok(());
    };
    let sweep_vec = cadmpeg_ir::math::Vector3::new(raw_sweep[0], raw_sweep[1], raw_sweep[2]);
    let Some(unit_sweep) = cadmpeg_ir::units::SumSquaresUnitVector3::new(sweep_vec) else {
        let reason = if !sweep_vec.is_finite() {
            "non-finite"
        } else if sweep_vec.norm() <= f64::EPSILON {
            "degenerate"
        } else {
            "non-unit"
        };
        push_unknown(
            ir,
            losses,
            SolidEdgeLossCode::SurfaceSweptVectorUnsupported.note(format!(
                "SWEPT_SURF surface node {index} has a {reason} sweep vector"
            )),
        );
        return Ok(());
    };

    let Some(section) = ptr(node, "section") else {
        push_unknown(
            ir,
            losses,
            SolidEdgeLossCode::SurfaceSweptSectionUnsupported.note(format!(
                "SWEPT_SURF surface node {index} states no section curve"
            )),
        );
        return Ok(());
    };
    let Some(section_node) = nodes.get(&section).copied() else {
        push_unknown(
            ir,
            losses,
            SolidEdgeLossCode::SurfaceSweptSectionUnsupported.note(format!(
                "SWEPT_SURF surface node {index} names section curve node {section} that does not resolve"
            )),
        );
        return Ok(());
    };

    let curve = curve_id(stream, section);
    let pending_curve = if let Some(existing) = emitted.curve(ir, &curve) {
        if matches!(
            existing.geometry.solved(),
            Some(SolvedCurveGeometry::Unknown { .. })
        ) {
            push_unknown(
                ir,
                losses,
                SolidEdgeLossCode::SurfaceSweptSectionUnsupported.note(format!(
                    "SWEPT_SURF surface node {index} section curve node type {} has an unsupported carrier",
                    section_node.kind()
                )),
            );
            return Ok(());
        }
        None
    } else {
        let Some(geometry) = geometry::curve(nodes, section_node) else {
            push_unknown(
                ir,
                losses,
                SolidEdgeLossCode::SurfaceSweptSectionUnsupported.note(format!(
                    "SWEPT_SURF surface node {index} section curve node type {} has an unsupported carrier",
                    section_node.kind()
                )),
            );
            return Ok(());
        };
        Some(Curve {
            id: curve.clone(),
            geometry,
            parameter_range: None,
            source_object: None,
        })
    };

    let Ok(definition) =
        cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
            curve.clone(),
            *unit_sweep.as_raw(),
        )
    else {
        push_unknown(
            ir,
            losses,
            SolidEdgeLossCode::SurfaceSweptVectorUnsupported.note(format!(
                "SWEPT_SURF surface node {index} has a degenerate sweep vector"
            )),
        );
        return Ok(());
    };

    let pushed_curve = pending_curve.is_some();
    if let Some(pending) = pending_curve {
        emitted.push_curve(ir, pending);
    }

    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "brep", "surface-construction"),
        (u64::from(stream) << 32) | u64::from(index),
    );
    let carrier = Surface {
        id: owner.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    };
    ir.geometry.surfaces.push(carrier);
    let admitted = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry)
        .add_surface(
            &mut ir.geometry,
            &owner,
            cadmpeg_ir::geometry::ProceduralSurface::new(
                construction,
                cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep(
                    definition,
                ),
                None,
            ),
        )?;
    if let Err(error) = admitted {
        ir.geometry.surfaces.pop();
        if pushed_curve {
            ir.geometry.curves.pop();
            emitted.curves.remove(&curve);
        }
        push_unknown(
            ir,
            losses,
            SolidEdgeLossCode::SurfaceUnsupported.note(format!(
                "SWEPT_SURF surface node {index} construction is not admitted: {error}"
            )),
        );
        return Ok(());
    }
    if stated_scale {
        losses.push(
            SolidEdgeLossCode::SurfaceSweptScaleAssumed.note(
                "SWEPT_SURF stated scale is assumed not to scale the sweep parameter (DR-1053)",
            ),
        );
    }
    Ok(())
}

/// The vertex that bounds a vertexless ring edge. Parasolid states a closed
/// edge on a periodic carrier without a vertex; the neutral topology bounds it
/// at the carrier's origin parameter, one vertex serving as both ends.
fn ring_vertex(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    stream: u32,
    edge: u32,
    carrier: &EdgeCarrier,
) -> Result<Option<EdgeEnds>, CodecError> {
    let Some(curve) = carrier.curve() else {
        return Ok(None);
    };
    let Some(geometry) = emitted
        .curve(ir, curve)
        .and_then(|value| value.geometry.solved())
    else {
        return Ok(None);
    };
    let parameter = match geometry {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => 0.0,
        SolvedCurveGeometry::Nurbs(nurbs) if nurbs.periodic() => {
            match cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs) {
                Some(domain) => domain.endpoints()[0],
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    let Some(position) = cadmpeg_ir::eval::finite_or_refusal(
        cadmpeg_ir::eval::decode::curve_point_solved(ctx, geometry, parameter),
    )?
    else {
        return Ok(None);
    };
    let point = point_id(stream, edge);
    let vertex = vertex_id(stream, edge);
    emitted.points.insert(point.clone());
    ir.geometry
        .points
        .push(Point::new(point.clone(), position, None));
    ir.geometry.vertices.push(Vertex {
        id: vertex.clone(),
        point,
        tolerance: None,
    });
    Ok(Some(EdgeEnds::new(vertex.clone(), vertex)))
}

/// Places each edge's endpoints on its carrier. The endpoint residual is
/// admitted up to the largest of the document tolerance, the tolerance the
/// edge states, the tolerance the vertex states, and the fit tolerance of a
/// carrier fitted through a native chart, because the chart polyline departs
/// from the exact intersection by that amount.
fn trim_edges(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    fit_tolerances: &BTreeMap<CurveId, f64>,
    document_linear: f64,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let mut carriers = Vec::new();
    let mut reversed = BTreeSet::new();
    for edge in &ir.geometry.edges {
        let Some(curve) = edge.carrier.curve() else {
            carriers.push(edge.carrier.clone());
            continue;
        };
        let Some(ends) = &edge.ends else {
            carriers.push(edge.carrier.clone());
            continue;
        };
        let positions: Option<Vec<_>> = [&ends.start, &ends.end]
            .into_iter()
            .map(|id| {
                let vertex = index.vertices(id.as_str(), StandardIndex)?;
                Some(
                    index
                        .points(vertex.point.as_str(), StandardIndex)?
                        .position()
                        .get(),
                )
            })
            .collect();
        let range = if let Some(positions) = positions {
            let stated = edge
                .tolerance
                .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get);
            let fit = fit_tolerances.get(curve).copied().unwrap_or(0.0);
            let [start_admitted, end_admitted] = [&ends.start, &ends.end].map(|id| {
                index
                    .vertices(id.as_str(), StandardIndex)
                    .and_then(|vertex| vertex.tolerance)
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get)
                    .max(stated)
                    .max(fit)
                    .max(document_linear)
            });
            let start = cadmpeg_ir::eval::model_curve_parameter_near_point_in_index_with_tolerance(
                ctx,
                &index,
                curve,
                positions[0],
                0.0,
                start_admitted,
            )?;
            let end = cadmpeg_ir::eval::model_curve_parameter_near_point_in_index_with_tolerance(
                ctx,
                &index,
                curve,
                positions[1],
                start.map_or(0.0, cadmpeg_ir::scalar::FiniteReal::get),
                end_admitted,
            )?;
            start.zip(end).map(|(start, end)| [start.get(), end.get()])
        } else {
            None
        };
        let range = range.map(|[mut start, mut end]| {
            let period = index
                .curves(curve.as_str(), StandardIndex)
                .and_then(|value| match value.geometry.solved()? {
                    SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
                        Some([0.0, std::f64::consts::TAU])
                    }
                    SolvedCurveGeometry::Nurbs(nurbs) if nurbs.periodic() => {
                        cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
                    }
                    _ => None,
                });
            if let Some([lower, upper]) = period {
                [start, end] = periodic_range([start, end], lower, upper - lower);
            }
            if end < start {
                reversed.insert(edge.id.clone());
            }
            [start.min(end), start.max(end)]
        });
        if range.is_none() {
            losses.push(
                SolidEdgeLossCode::EdgeTrimUnresolved
                    .note("edge endpoints could not be inverted on the carrier"),
            );
        }
        carriers.push(
            EdgeCarrier::new(Some(curve.clone()), range).unwrap_or_else(|_| {
                // A closed or zero-length edge on a nonperiodic carrier has
                // equal parameters at both ends; the carrier stays unbounded.
                losses.push(SolidEdgeLossCode::EdgeTrimUnresolved.note(
                    "edge endpoints give an empty parameter range on the carrier; the edge keeps the whole carrier",
                ));
                EdgeCarrier::Curve(curve.clone())
            }),
        );
    }
    for (edge, carrier) in ir.geometry.edges.iter_mut().zip(carriers) {
        edge.carrier = carrier;
        if reversed.contains(&edge.id) {
            if let Some(ends) = &mut edge.ends {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
        }
    }
    for coedge in &mut ir.geometry.coedges {
        if reversed.contains(&coedge.edge) {
            coedge.sense = reverse(coedge.sense);
        }
    }
    Ok(())
}

fn periodic_range([start, end]: [f64; 2], lower: f64, period: f64) -> [f64; 2] {
    let mut start = lower + (start - lower).rem_euclid(period);
    // A start a rounding step below `lower` wraps to exactly one period above
    // it, outside the canonical turn `[lower, lower + period)`.
    if start >= lower + period {
        start -= period;
    }
    let mut end = lower + (end - lower).rem_euclid(period);
    if end <= start {
        end += period;
    }
    [start, end]
}

#[cfg(test)]
mod tests {
    use super::{
        curve_id, edge_id, periodic_range, point_id, role_number, swept_surface, trim_edges,
        vertex_id, Emitted,
    };
    use crate::geometry::Nodes;
    use crate::loss::SolidEdgeLossCode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::report::loss::LossNote;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
    use cadmpeg_ir::units::FinitePoint3;
    use cadmpeg_ir::CadIr;
    use cadmpeg_parasolid::records::{node_type as kind, PrimaryRecords};
    use std::collections::BTreeMap;
    use std::ops::Range;

    #[test]
    fn closed_edge_on_a_nonperiodic_carrier_trims_without_failing() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let mut ir = CadIr::empty();
        let point = point_id(0, 1);
        ir.geometry.points.push(Point::new(
            point.clone(),
            FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("finite"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex_id(0, 1),
            point,
            tolerance: None,
        });
        ir.geometry.curves.push(Curve {
            id: curve_id(0, 1),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                    .expect("line"),
            )),
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id(0, 1),
            carrier: EdgeCarrier::Curve(curve_id(0, 1)),
            ends: Some(EdgeEnds::new(vertex_id(0, 1), vertex_id(0, 1))),
            tolerance: None,
        });
        let mut losses = Vec::new();
        trim_edges(&ctx, &mut ir, &BTreeMap::new(), 1.0e-6, &mut losses).expect("trim");
        assert_eq!(ir.geometry.edges[0].carrier.curve(), Some(&curve_id(0, 1)));
        assert!(losses.is_empty());
        ctx.finish_session().expect("session");
    }

    #[test]
    fn an_end_point_off_its_carrier_is_placed_within_the_stated_tolerance() {
        // The end vertex lies 0.01 mm off the line, 2 mm along it.
        for (edge_tolerance, vertex_tolerance, placed) in [
            (None, None, false),
            (Some(0.02), None, true),
            (None, Some(0.02), true),
            (Some(0.005), Some(0.005), false),
        ] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
            let mut ir = CadIr::empty();
            for (id, position, tolerance) in [
                (1, Point3::new(0.0, 0.0, 0.0), None),
                (2, Point3::new(2.0, 0.01, 0.0), vertex_tolerance),
            ] {
                ir.geometry.points.push(Point::new(
                    point_id(0, id),
                    FinitePoint3::new(position).expect("finite"),
                    None,
                ));
                ir.geometry.vertices.push(Vertex {
                    id: vertex_id(0, id),
                    point: point_id(0, id),
                    tolerance: tolerance.and_then(PositiveLength::new),
                });
            }
            ir.geometry.curves.push(Curve {
                id: curve_id(0, 1),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                        .expect("line"),
                )),
                parameter_range: None,
                source_object: None,
            });
            ir.geometry.edges.push(Edge {
                id: edge_id(0, 1),
                carrier: EdgeCarrier::Curve(curve_id(0, 1)),
                ends: Some(EdgeEnds::new(vertex_id(0, 1), vertex_id(0, 2))),
                tolerance: edge_tolerance.and_then(PositiveLength::new),
            });
            let mut losses = Vec::new();
            trim_edges(&ctx, &mut ir, &BTreeMap::new(), 1.0e-6, &mut losses).expect("trim");
            assert_eq!(losses.is_empty(), placed);
            let range = ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get);
            assert_eq!(range.is_some(), placed);
            if let Some([start, end]) = range {
                assert!(start.abs() <= 1.0e-6 && (end - 2.0).abs() <= 1.0e-6);
            }
            ctx.finish_session().expect("session");
        }
    }

    #[test]
    fn role_string_states_its_trailing_number() {
        assert_eq!(role_number(b"SE 7.0.0.1 Type96"), Some(96));
        assert_eq!(role_number(b"SE 7.0.0.1 Type86"), Some(86));
        assert_eq!(role_number(b"SE 1 Type0"), Some(0));
        assert_eq!(role_number(b"SE 7.0.0.1 Type"), None);
        assert_eq!(role_number(b"SE 7.0.0.1 Type9x"), None);
        assert_eq!(role_number(b"SE 7.0.0.1 Type+9"), None);
        assert_eq!(role_number(b"7.0.0.1 Type96"), None);
        assert_eq!(role_number(b"SE Type96"), None);
        assert_eq!(role_number(b"SE 1 Type99999999999"), None);
        assert_eq!(role_number(&[0xff, 0xfe]), None);
    }
    #[test]
    fn periodic_trim_starts_in_the_canonical_turn() {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        assert_eq!(
            periodic_range([-FRAC_PI_2, FRAC_PI_2], 0.0, TAU),
            [PI + FRAC_PI_2, TAU + FRAC_PI_2]
        );
        assert_eq!(periodic_range([-PI, PI], 0.0, TAU), [PI, PI + TAU]);
        assert_eq!(periodic_range([0.0, TAU], 0.0, TAU), [0.0, TAU]);
        assert_eq!(periodic_range([-1.0, 6.0], 5.0, 4.0), [7.0, 10.0]);
        assert_eq!(
            periodic_range([-1.0e-17, FRAC_PI_2], 0.0, TAU),
            [0.0, FRAC_PI_2]
        );
        assert_eq!(periodic_range([-1.0e-17, TAU], 0.0, TAU), [0.0, TAU]);
    }

    #[test]
    fn blend_and_offset_carriers_use_shared_evaluation() {
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let mut builder = XtNodes::new();
        builder
            .plane(20, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(21, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
            .line(22, [0.0, 2.0, 2.0], [1.0, 0.0, 0.0])
            .blend_surface(23, [20, 21], 22, 2.0)
            .offset_surface(24, 20, 3.0)
            .blend_bound(25, 23)
            .blend_surface(26, [20, 21], 99, 2.0);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"PS");
        for text in [
            b": TRANSMIT FILE (partition) node sequence".as_slice(),
            b"SCH_999_999_13006",
        ] {
            bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
            bytes.extend_from_slice(text);
        }
        bytes.extend(builder.stream_body());
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let nodes: Nodes<'_> = records.nodes().map(|n| (n.index(), n)).collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        assert!(
            super::construction_surface(&ctx, &nodes, &mut ir, &mut emitted, 0, 23, 0).unwrap()
        );
        let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
            &ctx,
            &ir,
            &super::surface_id(0, 23),
            0.0,
            0.5,
        )
        .unwrap()
        .unwrap();
        let expected = (2.0 - 2.0_f64.sqrt()) * super::MM_PER_METRE;
        assert!(point.x.abs() < 1.0e-10);
        assert!((point.y - expected).abs() < 1.0e-10);
        assert!((point.z - expected).abs() < 1.0e-10);
        assert!(
            super::construction_surface(&ctx, &nodes, &mut ir, &mut emitted, 0, 24, 0).unwrap()
        );
        let point = cadmpeg_parasolid::xt::carrier::blend::decoded_surface_point(
            &ctx,
            &ir,
            &super::surface_id(0, 24),
            0.0,
            0.0,
        )
        .unwrap()
        .unwrap();
        assert!((point.z - 3.0 * super::MM_PER_METRE).abs() < 1.0e-10);
        assert!(
            !super::construction_surface(&ctx, &nodes, &mut ir, &mut emitted, 0, 99, 0).unwrap()
        );
        assert!(
            super::construction_surface(&ctx, &nodes, &mut ir, &mut emitted, 0, 25, 0).unwrap()
        );
        assert!(!ir
            .geometry
            .surfaces
            .iter()
            .any(|s| s.id == super::surface_id(0, 25)));
        assert_eq!(
            super::resolved_surface(&nodes, 0, 25),
            super::surface_id(0, 23)
        );
        let before = (
            ir.geometry.surfaces.len(),
            ir.geometry.curves.len(),
            ir.geometry.procedural_surfaces.len(),
        );
        assert!(
            !super::construction_surface(&ctx, &nodes, &mut ir, &mut emitted, 0, 26, 0).unwrap()
        );
        assert_eq!(
            before,
            (
                ir.geometry.surfaces.len(),
                ir.geometry.curves.len(),
                ir.geometry.procedural_surfaces.len()
            )
        );
    }

    #[test]
    fn spun_surface_revolves_line_and_arc_and_keeps_unreadable_profile_unknown() {
        for (arc, profile) in [(false, 9), (true, 9), (false, 1), (false, 99)] {
            let bytes = crate::test_support::spun_partition(arc, profile);
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
            let mut ir = CadIr::empty();
            let mut emitted = Emitted::default();
            let mut losses = Vec::new();
            super::spun_surface(&nodes, &mut ir, &mut emitted, 0, 5, nodes[&5], &mut losses)
                .unwrap();
            if profile != 9 {
                assert!(matches!(
                    ir.geometry.surfaces[0].geometry.solved(),
                    Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. })
                ));
                assert_eq!(losses.len(), 1);
                assert!(ir.geometry.curves.is_empty());
                continue;
            }
            assert!(losses.is_empty());
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
            let index = cadmpeg_ir::index::ModelIndex::build(&ir);
            for (u, radius, height) in if arc {
                [(0.0, 6.0, 3.0), (std::f64::consts::FRAC_PI_2, 4.0, 5.0)]
            } else {
                [(0.0, 4.0, 3.0), (2.0, 4.0, 5.0)]
            } {
                for v in [0.0_f64, std::f64::consts::FRAC_PI_2, std::f64::consts::PI] {
                    let point = cadmpeg_ir::eval::model_surface_point(
                        (&ctx).into(),
                        &index,
                        &ir.geometry.surfaces[0].geometry,
                        u,
                        v,
                    )
                    .unwrap()
                    .get();
                    let expected =
                        Point3::new(1.0 + radius * v.cos(), 2.0 + radius * v.sin(), height);
                    assert!((point - expected).norm() < 1.0e-10);
                }
            }
        }
    }

    struct SweptFields {
        section: Range<usize>,
        sweep: usize,
        scale: Range<usize>,
    }

    fn decode_swept_case(patch: impl FnOnce(&mut [u8], SweptFields)) -> (CadIr, Vec<LossNote>) {
        let mut partition = crate::test_support::swept_ring_partition(-3.14158e13);
        let fields = {
            let records = PrimaryRecords::read(&partition)
                .expect("header")
                .expect("partition");
            let swept = records
                .nodes()
                .find(|node| node.kind() == kind::SWEPT_SURF)
                .expect("swept node");
            SweptFields {
                section: swept.field_range("section").expect("section field"),
                sweep: swept.field_range("sweep").expect("sweep field").start,
                scale: swept.field_range("scale").expect("scale field"),
            }
        };
        patch(&mut partition, fields);
        let records = PrimaryRecords::read(&partition)
            .expect("header")
            .expect("partition");
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        let node = nodes[&5];
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        let mut losses = Vec::new();
        swept_surface(&nodes, &mut ir, &mut emitted, 0, 5, node, &mut losses)
            .expect("swept_surface");
        (ir, losses)
    }

    #[test]
    fn swept_surface_solves_null_and_finite_scale_and_rejects_invalid_fields() {
        let (ir, losses) = decode_swept_case(|_, _| {});
        assert_eq!(ir.geometry.surfaces.len(), 1);
        assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
        assert_eq!(ir.geometry.curves.len(), 1);
        assert!(losses.is_empty());

        for scale in [0.0_f64, 0.02, -1.5] {
            let (ir, losses) = decode_swept_case(|bytes, fields| {
                bytes[fields.scale].copy_from_slice(&scale.to_be_bytes());
            });
            assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                SolidEdgeLossCode::SurfaceSweptScaleAssumed.note("").code
            );
        }

        for scale in [f64::NAN, f64::INFINITY] {
            let (ir, losses) = decode_swept_case(|bytes, fields| {
                bytes[fields.scale].copy_from_slice(&scale.to_be_bytes());
            });
            assert!(ir.geometry.procedural_surfaces.is_empty());
            assert!(ir.geometry.curves.is_empty());
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                SolidEdgeLossCode::SurfaceSweptScaleUnsupported
                    .note("")
                    .code
            );
        }

        for vector in [[0.0_f64, 0.0, 0.0], [f64::NAN, 0.0, 0.0], [0.0, 0.0, 2.0]] {
            let (ir, losses) = decode_swept_case(|bytes, fields| {
                for (slot, value) in vector.into_iter().enumerate() {
                    let offset = fields.sweep + slot * 8;
                    bytes[offset..offset + 8].copy_from_slice(&value.to_be_bytes());
                }
            });
            assert!(ir.geometry.procedural_surfaces.is_empty());
            assert!(ir.geometry.curves.is_empty());
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                SolidEdgeLossCode::SurfaceSweptVectorUnsupported
                    .note("")
                    .code
            );
        }

        for target in [1u16, 999u16, 2u16] {
            let (ir, losses) = decode_swept_case(|bytes, fields| {
                bytes[fields.section].copy_from_slice(&target.to_be_bytes());
            });
            assert!(ir.geometry.procedural_surfaces.is_empty());
            assert!(ir.geometry.curves.is_empty());
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                SolidEdgeLossCode::SurfaceSweptSectionUnsupported
                    .note("")
                    .code
            );
        }
    }
}
