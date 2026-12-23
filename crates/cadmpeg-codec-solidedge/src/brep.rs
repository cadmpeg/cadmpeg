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

mod surface_carriers;
use surface_carriers::{
    construction_surface, drop_unused_surfaces, spun_lineage, spun_surface, CarrierSource,
};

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
/// The role number of a copy of an occurrence body.
const ROLE_OCCURRENCE_COPY: u32 = 94;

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

/// Role fields grouped by owner, preserving stored order.
fn role_values<'a>(nodes: &Nodes<'a>) -> BTreeMap<u32, Vec<Node<'a>>> {
    let mut roles = BTreeMap::<u32, Vec<Node<'a>>>::new();
    for attribute in nodes
        .values()
        .copied()
        .filter(|node| node.kind() == kind::ATTRIBUTE)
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
    {
        let Some(owner) = ptr(attribute, "owner") else {
            continue;
        };
        roles.entry(owner).or_default().extend(
            attribute
                .pointer_list("fields")
                .unwrap_or_default()
                .into_iter()
                .filter(|index| *index > 1)
                .filter_map(|index| nodes.get(&index).copied()),
        );
    }
    roles
}

/// The stored bodies that the feature projections read.
#[derive(Default)]
pub(crate) struct StoredBodies {
    /// Body role identifiers mapped to their partition-scoped IR identities.
    pub(crate) keys: BTreeMap<u32, BodyId>,
    /// The primary partitions store one body, in one region, and it is not a
    /// construction body.
    pub(crate) sole: bool,
    /// The number of stored bodies without the construction role.
    pub(crate) design: usize,
}

/// The role number of a body, and whether the kind of its older
/// `PartsLiteData` entry states it because no role string does.
fn stated_role(
    roles: &BTreeMap<u32, Vec<Node<'_>>>,
    body: u32,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
) -> Option<(u32, bool)> {
    if let Some(number) = body_role(roles, body) {
        return Some((number, false));
    }
    let number = match displays.get(&body_identifier(roles, body)?)?.older_role? {
        crate::parts_lite::OlderRole::Design => ROLE_DESIGN,
        crate::parts_lite::OlderRole::Construction => ROLE_CONSTRUCTION,
    };
    Some((number, true))
}

/// The numbers of bodies of the partition without and with the construction role.
pub(crate) fn body_roles(
    records: &PrimaryRecords<'_>,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
) -> (usize, usize) {
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let roles = role_values(&nodes);
    let (construction, design): (Vec<u32>, Vec<u32>) = nodes
        .values()
        .filter(|node| node.kind() == kind::BODY)
        .map(Node::index)
        .partition(|&body| {
            stated_role(&roles, body, displays)
                .is_some_and(|(number, _)| number == ROLE_CONSTRUCTION)
        });
    (design.len(), construction.len())
}

/// Charges `body.construction` for each of the admitted `bodies` of a
/// construction partition that does not state the construction role.
/// [`project`] charges the bodies that state it.
pub(crate) fn construction_partition_losses(
    records: &PrimaryRecords<'_>,
    stream: u32,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
    bodies: &[BodyId],
    losses: &mut Vec<LossNote>,
) {
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let roles = role_values(&nodes);
    let admitted: std::collections::BTreeSet<&BodyId> = bodies.iter().collect();
    for node in nodes.values().filter(|node| node.kind() == kind::BODY) {
        let index = node.index();
        let stated = stated_role(&roles, index, displays)
            .is_some_and(|(number, _)| number == ROLE_CONSTRUCTION);
        if !stated && admitted.contains(&body_id(stream, index)) {
            losses.push(SolidEdgeLossCode::BodyConstruction.note(format!(
                "the body of node {index} of partition {stream} is a construction body: its \
                 construction partition holds it without the construction role"
            )));
        }
    }
}

/// Body role identifiers mapped to their partition-scoped IR identities.
pub(crate) fn body_keys(records: &PrimaryRecords<'_>, stream: u32) -> BTreeMap<u32, BodyId> {
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let roles = role_values(&nodes);
    nodes
        .values()
        .filter(|node| node.kind() == kind::BODY)
        .filter_map(|node| {
            Some((
                body_identifier(&roles, node.index())?,
                body_id(stream, node.index()),
            ))
        })
        .collect()
}

/// The bodies of the partition that have the design role.
pub(crate) fn design_bodies(
    records: &PrimaryRecords<'_>,
    stream: u32,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
) -> Vec<BodyId> {
    let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
    let roles = role_values(&nodes);
    nodes
        .values()
        .filter(|node| {
            node.kind() == kind::BODY
                && stated_role(&roles, node.index(), displays)
                    .is_some_and(|(number, _)| number == ROLE_DESIGN)
        })
        .map(|node| body_id(stream, node.index()))
        .collect()
}

/// The role number that an attribute of the role definition on `body` states.
fn body_role(roles: &BTreeMap<u32, Vec<Node<'_>>>, body: u32) -> Option<u32> {
    roles
        .get(&body)?
        .iter()
        .filter(|values| values.kind() == kind::CHAR_VALUES)
        .find_map(|values| role_number(&values.chars("values")?))
}

/// The body identifier: the first value of the `REAL_VALUES` node of the role
/// attribute on `body` (`docs/formats/solidedge.md` §12.1).
fn body_identifier(roles: &BTreeMap<u32, Vec<Node<'_>>>, body: u32) -> Option<u32> {
    roles
        .get(&body)?
        .iter()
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
    /// The edge's fin used to read its endpoints and carrier.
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
    let (first, previous) = loop_fin(nodes, halfedge)
        .or_else(|| {
            ptr(halfedge, "other")
                .and_then(|index| nodes.get(&index).copied())
                .filter(|other| {
                    ptr(halfedge, "loop").is_none()
                        && ptr(*other, "loop").is_none()
                        && ptr(*other, "other") == Some(halfedge.index())
                        && ptr(*other, "edge") == Some(edge)
                })
                .map(|other| (halfedge, other))
        })
        .ok_or(unresolved("edge fin has no resolved predecessor"))?;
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
/// state or name. `embedded` says whether an assembly embeds the document that
/// holds the partition (§9.17).
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    records: &PrimaryRecords<'_>,
    stream: u32,
    origin: &Origin,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
    embedded: bool,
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
    let roles = role_values(&nodes);
    let mut body_regions: BTreeMap<u32, Vec<Node<'_>>> = BTreeMap::new();
    for region in nodes
        .values()
        .copied()
        .filter(|node| node.kind() == kind::REGION)
    {
        if let Some(body) = ptr(region, "body") {
            body_regions.entry(body).or_default().push(region);
        }
    }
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
        let stated = stated_role(&roles, body.index(), displays);
        if stated.is_some_and(|(_, older)| older) {
            losses.push(SolidEdgeLossCode::BodyRoleAssumed.note(format!(
                "the role of the body of node {} is read from the kind of its older PartsLiteData entry",
                body.index()
            )));
        }
        let role = stated.map(|(number, _)| number);
        let stated_use = |number: &u32| {
            matches!(*number, ROLE_DESIGN | ROLE_CONSTRUCTION)
                || (embedded && *number == ROLE_OCCURRENCE_COPY)
        };
        if let Some(number) = role.filter(|number| !stated_use(number)) {
            losses.push(SolidEdgeLossCode::BodyRoleAssumed.note(
                if number == ROLE_OCCURRENCE_COPY {
                    format!("body role {number} is read as a copy of an occurrence body")
                } else {
                    format!("body role {number} is read as design geometry")
                },
            ));
        }
        if role == Some(ROLE_CONSTRUCTION) {
            losses.push(SolidEdgeLossCode::BodyConstruction.note(format!(
                "the body of node {} of partition {stream} is a construction body, not design geometry",
                body.index()
            )));
        }
        let entry =
            body_identifier(&roles, body.index()).and_then(|identifier| displays.get(&identifier));
        let name = entry
            .and_then(|entry| entry.name.clone())
            .filter(|name| !name.is_empty());
        if name.is_some() {
            losses.push(SolidEdgeLossCode::BodyNameAssumed.note(format!(
                "the PartsLiteData body name of the body of node {} is read as the body name, not the display name",
                body.index()
            )));
        }
        if entry.is_some_and(|entry| entry.older_role.is_some()) {
            losses.push(SolidEdgeLossCode::BodyDisplayAssumed.note(format!(
                "the display bit of the older PartsLiteData entry of the body of node {} is read as the bit of the current entry",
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
        for region in body_regions.remove(&body.index()).unwrap_or_default() {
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
    // The wire edges and the free vertices of each shell, in shell order.
    let mut shell_members = Vec::new();
    for (shell_index, region) in selected_shells {
        let Some(shell) = nodes.get(&shell_index).copied() else {
            continue;
        };
        let [wire_edges, free_vertices] = ["edge", "vertex"].map(|field| {
            let (members, defect) = chain(&nodes, ptr(shell, field), "next");
            chain_losses(defect, &format!("a shell's {field} chain"), losses);
            if defect.is_some() {
                partial_shells.insert(shell_id(stream, shell_index));
            }
            members
        });
        shell_members.push((wire_edges, free_vertices));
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
    for (shell, (wire_edges, free_vertices)) in ir.geometry.shells.iter_mut().zip(shell_members) {
        for edge in wire_edges {
            match edge_reads
                .entry(edge)
                .or_insert_with(|| read_edge(&nodes, edge))
            {
                Ok(_) => {
                    edges.insert(edge);
                    shell.add_wire_edge(edge_id(stream, edge));
                }
                Err(unread) => {
                    partial_shells.insert(shell.id.clone());
                    losses.push(origin.given_up(
                        edge_id(stream, edge),
                        nodes.get(&edge).copied(),
                        unread.cause(stopped),
                        unread.reason,
                    ));
                }
            }
        }
        for vertex in free_vertices {
            if vertex_point(&nodes, vertex).is_some() {
                vertices.insert(vertex);
                shell.add_free_vertex(vertex_id(stream, vertex));
            } else {
                partial_shells.insert(shell.id.clone());
                let unread =
                    position_defect(&nodes, vertex, "free vertex has no resolved position");
                losses.push(origin.given_up(
                    vertex_id(stream, vertex),
                    nodes.get(&vertex).copied(),
                    unread.cause(stopped),
                    unread.reason,
                ));
            }
        }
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
        ) && construction_surface(
            ctx,
            CarrierSource {
                nodes: &nodes,
                stream,
            },
            &mut ir,
            &mut emitted,
            surface,
            0,
            losses,
        )? {
            continue;
        }
        if node.kind() == kind::SPUN_SURF {
            spun_surface(
                CarrierSource {
                    nodes: &nodes,
                    stream,
                },
                &mut ir,
                &mut emitted,
                surface,
                node,
                losses,
            )?;
            continue;
        }
        if node.kind() == kind::SWEPT_SURF {
            swept_surface(
                CarrierSource {
                    nodes: &nodes,
                    stream,
                },
                &mut ir,
                &mut emitted,
                surface,
                node,
                losses,
            )?;
            continue;
        }
        let geometry = geometry::surface(&nodes, node).unwrap_or_else(|| {
            let kind_at = |index: Option<u32>| {
                index.and_then(|index| nodes.get(&index)).map_or(0, Node::kind)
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
    let mut sampled_edges = sample_edges(
        ctx,
        &ir,
        CarrierSource {
            nodes: &nodes,
            stream,
        },
        &emitted,
        &edges,
        &edge_reads,
    )?;
    let mut admission = cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry);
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
                if construction.kind() == kind::SP_CURVE {
                    if let Some(EdgeSample { owner, sampled, .. }) = sampled_edges.remove(&edge) {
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
                let intersection_ends = endpoints.and_then(|ends| {
                    Some([
                        vertex_position(&nodes, ends[0])?,
                        vertex_position(&nodes, ends[1])?,
                    ])
                });
                let intersection_tolerance = endpoints
                    .into_iter()
                    .flatten()
                    .filter_map(|id| nodes.get(&id))
                    .chain(std::iter::once(&node))
                    .filter_map(|node| node.real("tolerance"))
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .map(|value| value * MM_PER_METRE)
                    .fold(document_linear, f64::max);
                let mut refused = None;
                let mut refused_isoline = false;
                if construction.kind() == kind::INTERSECTION {
                    if let Some(candidate) = &projected {
                        if !crate::intersection::reaches_vertices(
                            ctx,
                            candidate,
                            intersection_ends,
                            intersection_tolerance,
                        )? {
                            refused = projected.take();
                        }
                    }
                }
                if projected.is_none() && construction.kind() == kind::INTERSECTION {
                    projected = crate::intersection::nurbs_isoline(ctx, &nodes, construction)?;
                    if let Some(candidate) = &projected {
                        if !crate::intersection::reaches_vertices(
                            ctx,
                            candidate,
                            intersection_ends,
                            intersection_tolerance,
                        )? {
                            if refused.is_none() {
                                refused_isoline = true;
                                refused = projected.take();
                            } else {
                                projected = None;
                            }
                        }
                    }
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
                    charge_intersection_assumptions(&nodes, source, interior_isoline, losses);
                }
                if projected.is_none() && refused.is_some() && source.kind() == kind::INTERSECTION {
                    interior_isoline = refused_isoline;
                    if refused_isoline {
                        losses.push(SolidEdgeLossCode::IntersectionNurbsIsolineAssumed.note(
                            "the unique NURBS isoline contained in the support plane and containing both chart witnesses supplies the intersection branch",
                        ));
                    }
                    charge_intersection_assumptions(&nodes, source, interior_isoline, losses);
                }
                let geometry = projected.or(refused).unwrap_or_else(|| {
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
                    if let Err(error) = admission.add_curve(&mut ir.geometry, &owner, definition)? {
                        losses.push(SolidEdgeLossCode::CurveConstructionDropped.note(format!(
                            "the surface-intersection construction is not admitted: {error}"
                        )));
                    }
                }
            }
            carrier = EdgeCarrier::Curve(curve_id(stream, curve_index));
        } else if first.is_some_and(|first| crate::sp_curve::locate(&nodes, first).is_some()) {
            if let Some(EdgeSample {
                owner,
                sampled,
                blend_parameter_assumed,
            }) = sampled_edges.remove(&edge)
            {
                if blend_parameter_assumed {
                    losses.push(SolidEdgeLossCode::EdgeBlendParameterAssumed.note(
                        "a tolerant edge states its curve on a blend by a spine parameter that departs from the parameter of the spine chart; the departure is assumed to vary linearly between the edge vertices",
                    ));
                }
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
    let carriers: BTreeMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .rev()
        .map(|s| (&s.id, &s.geometry))
        .collect();
    for face in face_reads {
        let mut loop_ids = Vec::new();
        let mut face_loops = Vec::new();
        let face_loop_indices = face
            .loops
            .iter()
            .map(|(loop_index, _)| *loop_index)
            .collect::<Vec<_>>();
        let admitted_loops = ir.geometry.loops.len();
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
            ir.geometry.loops.truncate(admitted_loops);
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
            if spun_lineage(&nodes, carrier) {
                face_sense = reverse(face_sense);
            }
        }
        let Some(face_node) = nodes.get(&face.index).copied() else {
            continue;
        };
        let surface = resolved_surface(&nodes, stream, face.surface);
        let carrier_geometry = if loop_ids.is_empty() {
            carriers.get(&surface).copied()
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
    let transferred_edges: BTreeSet<_> = ir
        .geometry
        .edges
        .iter()
        .map(|edge| edge.id.clone())
        .collect();
    for shell in &mut ir.geometry.shells {
        if shell
            .wire_edges()
            .any(|edge| !transferred_edges.contains(edge))
        {
            partial_shells.insert(shell.id.clone());
            shell.members.retain(|member| match member {
                cadmpeg_ir::topology::ShellMember::WireEdge { id } => {
                    transferred_edges.contains(id)
                }
                _ => true,
            });
        }
        if partial_shells.contains(&shell.id) {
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
    cadmpeg_parasolid::xt::carrier::blend::state_blend_supports_in_rail_order(
        ctx,
        &mut ir,
        &cadmpeg_parasolid::xt::carrier::blend::CompletedRailOrders::default(),
    )?;
    select_spindle_sheets(ctx, &mut ir, stream, losses)?;
    Ok((ir, stored_resolutions))
}

fn select_spindle_sheets(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream: u32,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    use cadmpeg_ir::geometry::torus_sheet::spindle_sheet_selections;
    use cadmpeg_ir::geometry::ProceduralSurface;
    use cadmpeg_ir::ids::ProceduralSurfaceId;
    for selection in spindle_sheet_selections(ir, ctx)? {
        let surface = selection.surface;
        let sheet = match selection.sheet {
            Ok(sheet) => sheet,
            Err(reason) => {
                losses.push(SolidEdgeLossCode::SurfaceTorusSheetUnresolved.note(format!(
                    "torus surface {surface} carries no sheet selection: {reason}"
                )));
                continue;
            }
        };
        let id = ProceduralSurfaceId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "brep", "torus-sheet"),
            (u64::from(stream) << 32) | u64_from_index(ir.geometry.procedural_surfaces.len()),
        );
        let procedural = ProceduralSurface::new(
            id,
            ProceduralSurfaceDefinition::DegenerateTorus {
                select_outer: sheet.select_outer(),
            },
            None,
        );
        if let Err(error) = ir
            .geometry
            .add_procedural_surfaces(vec![(surface.clone(), procedural)])?
        {
            losses.push(SolidEdgeLossCode::SurfaceTorusSheetUnresolved.note(format!(
                "torus surface {surface}: sheet selection was refused: {error}"
            )));
        } else if let Some(reason) = selection.assumption {
            losses.push(SolidEdgeLossCode::SurfaceTorusSheetAssumed.note(format!(
                "torus surface {surface} is assumed to be the nearer, {} sheet: {reason}",
                sheet.name()
            )));
        }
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
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    index: u32,
    node: Node<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let CarrierSource { nodes, stream } = source;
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

/// The carrier sampled for an edge that states its curve in the parameter
/// space of its support surface.
struct EdgeSample {
    owner: CurveId,
    sampled: crate::sp_curve::Sampled,
    /// Whether the edge takes its spine parameter on a blend from its vertices.
    blend_parameter_assumed: bool,
}

/// The sampled carriers of `edges`, by edge. The first edge that names a curve
/// states its carrier. Each curve that a surface names is in `ir`, so the
/// carriers that edges add do not change the value of a support.
fn sample_edges(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source: CarrierSource<'_, '_>,
    emitted: &Emitted,
    edges: &BTreeSet<u32>,
    edge_reads: &EdgeReads,
) -> Result<BTreeMap<u32, EdgeSample>, CodecError> {
    let CarrierSource { nodes, stream } = source;
    let document_linear = ir.tolerances.linear.get();
    let target = crate::sp_curve::FIT_TOLERANCE_MM.min(0.5 * document_linear);
    let model = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let support_of = |sp: Node<'_>| {
        sp.pointer("surface")
            .map(|index| resolved_surface(nodes, stream, index))
    };
    let mut named = BTreeSet::new();
    let mut samples = BTreeMap::new();
    for &edge in edges {
        let (Some(node), Some(Ok(read))) = (nodes.get(&edge).copied(), edge_reads.get(&edge))
        else {
            continue;
        };
        let reaches = |sampled: &crate::sp_curve::Sampled| {
            sampled_reaches_vertices(nodes, node, read.endpoints, sampled, document_linear)
        };
        if let Some(curve_index) = read.curve {
            let Some(curve) = nodes.get(&curve_index).copied() else {
                continue;
            };
            let sp = geometry::trim_basis(nodes, curve);
            let owner = curve_id(stream, curve_index);
            if sp.kind() != kind::SP_CURVE
                || emitted.curves.contains_key(&owner)
                || !named.insert(curve_index)
            {
                continue;
            }
            let support = support_of(sp);
            let sampled = crate::sp_curve::edge_sample(
                ctx,
                nodes,
                curve,
                target,
                support.as_ref().map(|surface| (&model, surface)),
            )?;
            if let Some(sampled) = sampled.filter(reaches) {
                samples.insert(
                    edge,
                    EdgeSample {
                        owner,
                        sampled,
                        blend_parameter_assumed: false,
                    },
                );
            }
            continue;
        }
        let Some((sp, stated, range)) = nodes
            .get(&read.fin)
            .and_then(|first| crate::sp_curve::locate(nodes, *first))
        else {
            continue;
        };
        let support = support_of(sp);
        let on_support = crate::sp_curve::sample(
            ctx,
            nodes,
            sp,
            range,
            target,
            support.as_ref().map(|surface| (&model, surface)),
        )?;
        if let Some(sampled) = on_support.filter(reaches) {
            samples.insert(
                edge,
                EdgeSample {
                    owner: curve_id(stream, stated),
                    sampled,
                    blend_parameter_assumed: false,
                },
            );
            continue;
        }
        let ends = read.endpoints.and_then(|[start, end]| {
            Some([vertex_position(nodes, start)?, vertex_position(nodes, end)?])
        });
        let (Some(surface), Some(ends)) = (&support, ends) else {
            continue;
        };
        let on_blend = crate::sp_curve::sample_on_chart_blend(
            ctx,
            nodes,
            sp,
            range,
            target,
            (&model, surface),
            ends,
        )?;
        if let Some(sampled) = on_blend.filter(reaches) {
            samples.insert(
                edge,
                EdgeSample {
                    owner: curve_id(stream, edge),
                    sampled,
                    blend_parameter_assumed: true,
                },
            );
        }
    }
    Ok(samples)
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

/// The parameter of the point of an open polyline nearest to `target`, over all
/// of its spans. Absent unless exactly one run of adjacent spans passes within
/// `allowance` of the target.
fn polyline_endpoint_parameter(
    geometry: &CurveGeometry,
    target: Point3,
    allowance: f64,
) -> Option<f64> {
    let SolvedCurveGeometry::Nurbs(curve) = geometry.solved()? else {
        return None;
    };
    let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = curve.pole_rows() else {
        return None;
    };
    if curve.degree() != 1 || curve.periodic() || points.first() == points.last() {
        return None;
    }
    let knots = curve.knots().as_slice();
    let mut nearest: Option<(f64, f64)> = None;
    let mut runs = 0_usize;
    let mut previous_within = false;
    for (i, pair) in points.windows(2).enumerate() {
        let (start, end) = (knots[i + 1], knots[i + 2]);
        if end <= start {
            continue;
        }
        let origin = pair[0].get();
        let chord = pair[1].get().vector_from(origin);
        let squared = chord.dot(chord);
        let fraction = if squared > 0.0 {
            (target.vector_from(origin).dot(chord) / squared).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let distance = origin.translated(chord, fraction).distance(target);
        let within = distance <= allowance;
        if within && !previous_within {
            runs += 1;
        }
        previous_within = within;
        if distance.is_finite() && nearest.is_none_or(|(_, best)| distance < best) {
            nearest = Some((start + (end - start) * fraction, distance));
        }
    }
    (runs == 1)
        .then_some(nearest?)
        .map(|(parameter, _)| parameter)
}

/// Charges the losses of an intersection carrier read from its supports alone.
fn charge_intersection_assumptions(
    nodes: &Nodes<'_>,
    source: Node<'_>,
    interior_isoline: bool,
    losses: &mut Vec<LossNote>,
) {
    if !crate::intersection::frame_from_chart(nodes, source) {
        losses.push(SolidEdgeLossCode::IntersectionFrameFromSupportsAssumed.note(
            "ordered oriented support normals set the curve direction because its chart is unresolved",
        ));
    }
    if crate::intersection::planar_nurbs_support(nodes, source) {
        losses.push(
            SolidEdgeLossCode::IntersectionPlanarSupportAssumed
                .note("coplanar NURBS poles define a plane for the intersection carrier"),
        );
    } else if !interior_isoline
        && crate::intersection::support_kinds(nodes, source).contains(&kind::B_SURFACE)
    {
        losses.push(SolidEdgeLossCode::IntersectionNurbsBoundaryAssumed.note(
            "the unique clamped NURBS boundary contained in the support plane supplies the intersection branch",
        ));
    }
}

/// Whether a curve sampled through a construction support joins the vertices of
/// its edge, in either direction. A curve sampled through a solved support is
/// left to [`trim_edges`].
fn sampled_reaches_vertices(
    nodes: &Nodes<'_>,
    edge: Node<'_>,
    endpoints: Option<[u32; 2]>,
    sampled: &crate::sp_curve::Sampled,
    document_linear: f64,
) -> bool {
    if !sampled.through_construction {
        return true;
    }
    let Some(ends) = endpoints else { return true };
    let [Some(start), Some(end)] = ends.map(|id| vertex_position(nodes, id)) else {
        return false;
    };
    let stated = |node: Node<'_>| {
        node.real("tolerance")
            .filter(|value| value.is_finite() && *value > 0.0)
            .map_or(0.0, |value| value * MM_PER_METRE)
    };
    let allowances = ends.map(|id| {
        nodes
            .get(&id)
            .copied()
            .map_or(0.0, stated)
            .max(stated(edge))
            .max(sampled.fit_tolerance)
            .max(document_linear)
    });
    let points = sampled.curve.control_points();
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return false;
    };
    let (first, last) = (first.get(), last.get());
    (first.distance(start) <= allowances[0] && last.distance(end) <= allowances[1])
        || (last.distance(start) <= allowances[0] && first.distance(end) <= allowances[1])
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
            let geometry = index
                .curves(curve.as_str(), StandardIndex)
                .map(|c| &c.geometry);
            let projected = geometry.and_then(|geometry| {
                Some([
                    polyline_endpoint_parameter(geometry, positions[0], start_admitted)?,
                    polyline_endpoint_parameter(geometry, positions[1], end_admitted)?,
                ])
            });
            if projected.is_some() {
                projected
            } else {
                let start =
                    cadmpeg_ir::eval::model_curve_parameter_near_point_in_index_with_tolerance(
                        ctx,
                        &index,
                        curve,
                        positions[0],
                        0.0,
                        start_admitted,
                    )?;
                let end =
                    cadmpeg_ir::eval::model_curve_parameter_near_point_in_index_with_tolerance(
                        ctx,
                        &index,
                        curve,
                        positions[1],
                        start.map_or(0.0, cadmpeg_ir::scalar::FiniteReal::get),
                        end_admitted,
                    )?;
                start.zip(end).map(|(start, end)| [start.get(), end.get()])
            }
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
        let range = match range {
            None => {
                losses.push(
                    SolidEdgeLossCode::EdgeTrimUnresolved
                        .note("edge endpoints could not be inverted on the carrier"),
                );
                None
            }
            Some([start, end]) if start >= end => {
                losses.push(SolidEdgeLossCode::EdgeTrimUnresolved.note(
                    "edge endpoints give an empty parameter range on the carrier; the edge keeps the whole carrier",
                ));
                None
            }
            Some(range) => Some(range),
        };
        carriers.push(
            EdgeCarrier::new(Some(curve.clone()), range).unwrap_or_else(|_| {
                losses.push(SolidEdgeLossCode::EdgeTrimUnresolved.note(
                    "edge endpoints give no admissible parameter range on the carrier; the edge keeps the whole carrier",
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
        vertex_id, CarrierSource, Emitted,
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

    fn synthetic_polyline(points: &[[f64; 3]]) -> CurveGeometry {
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
        let mut knots = vec![0.0];
        let last = u32::try_from(points.len() - 1).expect("few points");
        knots.extend((0..=last).map(f64::from));
        knots.push(f64::from(last));
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                knots,
                NurbsPoles3::Polynomial {
                    points: points
                        .iter()
                        .map(|p| Point3::new(p[0], p[1], p[2]))
                        .collect(),
                },
                false,
            )
            .expect("curve"),
        ))
    }

    #[test]
    fn polyline_trim_uses_nearest_points_instead_of_tolerance_witnesses() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let mut ir = CadIr::empty();
        for (id, position) in [
            (1, Point3::new(0.0, 0.01, 0.0)),
            (2, Point3::new(10.0, 2.0, 0.0)),
        ] {
            ir.geometry.points.push(Point::new(
                point_id(0, id),
                FinitePoint3::new(position).expect("point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: vertex_id(0, id),
                point: point_id(0, id),
                tolerance: None,
            });
        }
        ir.geometry.curves.push(Curve {
            id: curve_id(0, 1),
            geometry: synthetic_polyline(&[
                [0.0, 0.0, 0.0],
                [0.0, 10.0, 0.0],
                [10.0, 10.0, 0.0],
                [10.0, 0.0, 0.0],
            ]),
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id(0, 1),
            carrier: EdgeCarrier::Curve(curve_id(0, 1)),
            ends: Some(EdgeEnds::new(vertex_id(0, 1), vertex_id(0, 2))),
            tolerance: PositiveLength::new(0.02),
        });
        let mut losses = Vec::new();
        trim_edges(&ctx, &mut ir, &BTreeMap::new(), 1e-6, &mut losses).expect("trim");
        assert!(losses.is_empty());
        let range = ir.geometry.edges[0].param_range().expect("range").get();
        assert!((range[0] - 0.001).abs() < 1e-12);
        assert!((range[1] - 2.8).abs() < 1e-12);
        ctx.finish_session().expect("session");
    }

    #[test]
    fn polyline_endpoint_search_covers_the_whole_knot_range() {
        let curve = synthetic_polyline(&[
            [0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
            [10.0, 0.0, 0.0],
        ]);
        let parameter =
            super::polyline_endpoint_parameter(&curve, Point3::new(10.0, 2.0, 0.0), 1e-6)
                .expect("parameter");
        assert!((parameter - 2.8).abs() < 1e-12);
    }

    #[test]
    fn polyline_endpoint_past_the_domain_clamps_within_allowance() {
        let curve = synthetic_polyline(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        assert_eq!(
            super::polyline_endpoint_parameter(&curve, Point3::new(1.01, 0.0, 0.0), 0.02),
            Some(1.0)
        );
    }

    #[test]
    fn polyline_endpoint_uses_the_stated_allowance() {
        let curve = synthetic_polyline(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        assert_eq!(
            super::polyline_endpoint_parameter(&curve, Point3::new(0.5, 0.01, 0.0), 0.02),
            Some(0.5)
        );
        assert_eq!(
            super::polyline_endpoint_parameter(&curve, Point3::new(0.5, 0.01, 0.0), 1e-6),
            None
        );
    }

    #[test]
    fn polyline_endpoint_does_not_repair_a_wrong_carrier() {
        let curve = synthetic_polyline(&[[0.0, 1.0, 0.0], [1.0, 1.0, 0.0]]);
        assert_eq!(
            super::polyline_endpoint_parameter(&curve, Point3::new(0.5, 0.0, 0.0), 0.02),
            None
        );
    }

    #[test]
    fn polyline_endpoint_truly_off_curve_has_no_parameter() {
        let curve = synthetic_polyline(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]);
        assert_eq!(
            super::polyline_endpoint_parameter(&curve, Point3::new(0.5, 0.03, 0.0), 0.02),
            None
        );
    }

    #[test]
    fn off_polyline_endpoint_keeps_the_trim_loss() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let mut ir = CadIr::empty();
        for (id, position) in [
            (1, Point3::new(0.0, 0.0, 0.0)),
            (2, Point3::new(0.5, 0.03, 0.0)),
        ] {
            ir.geometry.points.push(Point::new(
                point_id(0, id),
                FinitePoint3::new(position).expect("point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: vertex_id(0, id),
                point: point_id(0, id),
                tolerance: None,
            });
        }
        ir.geometry.curves.push(Curve {
            id: curve_id(0, 1),
            geometry: synthetic_polyline(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]),
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id(0, 1),
            carrier: EdgeCarrier::Curve(curve_id(0, 1)),
            ends: Some(EdgeEnds::new(vertex_id(0, 1), vertex_id(0, 2))),
            tolerance: PositiveLength::new(0.02),
        });
        let mut losses = Vec::new();
        trim_edges(&ctx, &mut ir, &BTreeMap::new(), 1e-6, &mut losses).expect("trim");
        assert_eq!(losses.len(), 1);
        assert!(ir.geometry.edges[0].param_range().is_none());
        ctx.finish_session().expect("session");
    }

    #[test]
    fn rejected_short_section_keeps_the_trim_loss() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let mut ir = CadIr::empty();
        let positions = [Point3::new(-1.0, 2.0, 0.0), Point3::new(2.0, 2.0, 0.0)];
        for (id, position) in (1..=2).zip(positions) {
            ir.geometry.points.push(Point::new(
                point_id(0, id),
                FinitePoint3::new(position).expect("point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                id: vertex_id(0, id),
                point: point_id(0, id),
                tolerance: None,
            });
        }
        let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            (0..4)
                .map(|i| Point3::new(f64::from(i) / 3.0, 0.0, 0.0))
                .collect(),
            None,
            false,
        )
        .expect("section");
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
        assert!(
            !crate::intersection::reaches_vertices(&ctx, &geometry, Some(positions), 1e-6)
                .expect("admission")
        );
        ir.geometry.curves.push(Curve {
            id: curve_id(0, 1),
            geometry,
            parameter_range: None,
            source_object: None,
        });
        ir.geometry.edges.push(Edge {
            id: edge_id(0, 1),
            carrier: EdgeCarrier::Curve(curve_id(0, 1)),
            ends: Some(EdgeEnds::new(vertex_id(0, 1), vertex_id(0, 2))),
            tolerance: None,
        });
        let mut losses = Vec::new();
        trim_edges(&ctx, &mut ir, &BTreeMap::new(), 1e-6, &mut losses).expect("trim");
        assert_eq!(losses.len(), 1);
        assert!(ir.geometry.edges[0].param_range().is_none());
        ctx.finish_session().expect("session");
    }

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
        assert_eq!(
            ir.geometry.edges[0].carrier,
            EdgeCarrier::Curve(curve_id(0, 1))
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            SolidEdgeLossCode::EdgeTrimUnresolved.note("").code
        );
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
        swept_surface(
            CarrierSource {
                nodes: &nodes,
                stream: 0,
            },
            &mut ir,
            &mut emitted,
            5,
            node,
            &mut losses,
        )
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
