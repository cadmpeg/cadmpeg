// SPDX-License-Identifier: Apache-2.0
//! Primary partition topology and carrier projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::ids::ProceduralSurfaceId;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::degree_one::DegreeOneSpline;
use cadmpeg_ir::eval::edge_range::{
    closure, directed_range, model_curve_period, vertex_parameters,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, ProceduralCurveId,
    RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, RegionUnstated, Sense, Shell, Unstated, Vertex,
};
use cadmpeg_ir::{CadIr, SourceProvenance, StreamName};
use cadmpeg_parasolid::precision;
use cadmpeg_parasolid::records::primary::Node;
use cadmpeg_parasolid::records::{node_type as kind, stored_body_kind, PrimaryRecords};
use cadmpeg_parasolid::xt::carrier::geometry_work::{
    GeometryWorkBudget, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK,
};
use cadmpeg_parasolid::xt::carrier::pcurves::pcurve_matches_edge_range_with_index_and_budget;
use cadmpeg_parasolid::xt::project::{
    classify_body_kinds, ends_along_curve, snap_pcurve_use_range, traverses_closed_curve_once,
};

use crate::carrier;
use crate::carrier::Nodes;
use crate::geometry;
use crate::loss::SolidEdgeLossCode;
use crate::units::MM_PER_M;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{dropped_with, Cause, GivenUpRecord};

mod surface_carriers;
use surface_carriers::{
    construction_surface, drop_unused_surfaces, spun_lineage, spun_surface, CarrierSource,
};

const UNSAMPLED: &str =
    "a tolerant edge's parameter-space curve does not sample to a model-space carrier";

macro_rules! ids {
    ($($fn:ident: $ty:ident, $name:literal);* $(;)?) => {$ (
        pub(crate) fn $fn(stream: u32, node: u32) -> $ty {
            $ty::compose(&cadmpeg_ir::identity_namespace!("solidedge", "brep", $name),
                (u64::from(stream) << 32) | u64::from(node))
        }
    )*};
}
ids! { body_id: BodyId, "body"; region_id: RegionId, "region"; shell_id: ShellId, "shell";
face_id: FaceId, "face"; loop_id: LoopId, "loop"; coedge_id: CoedgeId, "coedge";
edge_id: EdgeId, "edge"; vertex_id: VertexId, "vertex"; point_id: PointId, "point";
curve_id: CurveId, "curve"; pcurve_id: PcurveId, "pcurve"; construction_id: ProceduralCurveId, "curve-construction"; surface_id: SurfaceId, "surface"; }

fn resolved_surface(nodes: &Nodes<'_>, stream: u32, mut index: u32) -> SurfaceId {
    if nodes
        .get(&index)
        .is_some_and(|node| node.kind() == kind::BLEND_BOUND)
    {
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
    }
    surface_id(stream, index)
}

#[derive(Default)]
struct Emitted {
    curves: BTreeMap<CurveId, usize>,
    surfaces: BTreeMap<SurfaceId, usize>,
    surface_count: usize,
    surface_constructions: BTreeMap<ProceduralSurfaceId, usize>,
    surface_construction_count: usize,
    points: BTreeSet<PointId>,
    /// The vertices and the tolerance of the first edge on each intersection
    /// curve.
    ends: BTreeMap<u32, (Option<[Point3; 2]>, f64)>,
    fit_tolerances: BTreeMap<CurveId, f64>,
    departures: BTreeMap<CurveId, f64>,
    /// The refined charts of the edge curves that have a support without a
    /// solved carrier, keyed by curve node.
    model_charts: BTreeMap<u32, crate::trace::Traced>,
    constructions: Vec<ChartConstruction>,
}

/// The construction of an emitted chart curve. It is admitted when the
/// surfaces of its supports are stated.
struct ChartConstruction {
    curve: CurveId,
    supports: [u32; 2],
    construction: cadmpeg_ir::geometry::ProceduralCurve,
}

impl Emitted {
    fn surface<'ir>(&mut self, ir: &'ir CadIr, id: &SurfaceId) -> Option<&'ir Surface> {
        self.place_surfaces(ir);
        self.stated_surface(ir, id)
    }

    /// The places of the records that `ir` appended since the last call, for
    /// [`Self::stated_surface`] and [`Self::surface_construction`].
    fn place_surfaces(&mut self, ir: &CadIr) {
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
        for (slot, procedural) in ir
            .geometry
            .procedural_surfaces
            .iter()
            .enumerate()
            .skip(self.surface_construction_count)
        {
            self.surface_constructions
                .insert(procedural.id.clone(), slot);
        }
        self.surface_construction_count = ir.geometry.procedural_surfaces.len();
    }

    fn stated_surface<'ir>(&self, ir: &'ir CadIr, id: &SurfaceId) -> Option<&'ir Surface> {
        ir.geometry.surfaces.get(*self.surfaces.get(id)?)
    }

    fn surface_construction<'ir>(
        &self,
        ir: &'ir CadIr,
        id: &ProceduralSurfaceId,
    ) -> Option<&'ir ProceduralSurface> {
        let slot = *self.surface_constructions.get(id)?;
        ir.geometry.procedural_surfaces.get(slot)
    }

    fn push_curve(&mut self, ir: &mut CadIr, id: CurveId, geometry: CurveGeometry) {
        self.curves.insert(id.clone(), ir.geometry.curves.len());
        ir.geometry.curves.push(Curve::new(id, geometry));
    }

    fn curve<'ir>(&self, ir: &'ir CadIr, id: &CurveId) -> Option<&'ir Curve> {
        ir.geometry.curves.get(*self.curves.get(id)?)
    }
}

pub(crate) struct Origin {
    stream: StreamName,
    offset: u64,
}

impl Origin {
    pub(crate) fn new(stream: StreamName, offset: u64) -> Self {
        Self { stream, offset }
    }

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
const ROLE_DEFINITION: &[u8] = b"MONIKER/BODY_ID_ATTRIB";
const ROLE_DESIGN: u32 = 86;
const ROLE_CONSTRUCTION: u32 = 96;
const ROLE_OCCURRENCE_COPY: u32 = 94;

fn role_number(text: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(text).ok()?;
    let (head, number) = text.rsplit_once("Type")?;
    (head.len() > 3 && head.starts_with("SE ") && head.ends_with(' ')).then_some(())?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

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

#[derive(Default)]
pub(crate) struct StoredBodies {
    pub(crate) keys: BTreeMap<u32, BodyId>,
    pub(crate) sole: bool,
    pub(crate) design: usize,
}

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

pub(crate) struct Projected {
    pub(crate) ir: CadIr,
    pub(crate) resolutions: BTreeMap<BodyId, Option<f64>>,
    pub(crate) keys: BTreeMap<u32, BodyId>,
    pub(crate) face_node_ids: BTreeMap<BodyId, BTreeMap<u32, FaceId>>,
    pub(crate) design_bodies: Vec<BodyId>,
    pub(crate) design: usize,
    pub(crate) construction: usize,
}

pub(crate) fn construction_partition_losses(
    nodes: &Nodes<'_>,
    stream: u32,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
    bodies: &[BodyId],
    losses: &mut Vec<LossNote>,
) {
    let roles = role_values(nodes);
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

fn body_role(roles: &BTreeMap<u32, Vec<Node<'_>>>, body: u32) -> Option<u32> {
    roles
        .get(&body)?
        .iter()
        .filter(|values| values.kind() == kind::CHAR_VALUES)
        .find_map(|values| role_number(&values.chars("values")?))
}

/// The identifier of each body of a partition that states one.
pub(crate) fn body_identifiers(nodes: &Nodes<'_>) -> Vec<u32> {
    let roles = role_values(nodes);
    nodes
        .values()
        .filter(|node| node.kind() == kind::BODY)
        .filter_map(|node| body_identifier(&roles, node.index()))
        .collect()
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

fn tolerance(node: Node<'_>, losses: &mut Vec<LossNote>) -> Option<PositiveLength> {
    if node.is_null("tolerance") == Some(true) {
        return None;
    }
    let raw = node.real("tolerance");
    if raw == Some(0.0) {
        return None;
    }
    let value = raw.and_then(|value| PositiveLength::new(value * MM_PER_M));
    if value.is_none() {
        losses.push(
            SolidEdgeLossCode::TopologyToleranceInvalid
                .note("invalid topology tolerance uses the document tolerance"),
        );
    }
    value
}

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

fn vertex_position(nodes: &Nodes<'_>, vertex: u32) -> Option<Point3> {
    vertex_point(nodes, vertex).map(FinitePoint3::get)
}

fn vertex_point(nodes: &Nodes<'_>, vertex: u32) -> Option<FinitePoint3> {
    let point = nodes.get(&ptr(*nodes.get(&vertex)?, "point")?)?;
    let [x, y, z] = point.vector("pvec")?;
    FinitePoint3::new(Point3::new(x * MM_PER_M, y * MM_PER_M, z * MM_PER_M))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChainDefect {
    Cyclic,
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

struct EdgeRead {
    endpoints: Option<[u32; 2]>,
    fin: u32,
    curve: Option<u32>,
    curve_unresolved: bool,
    /// The limits, in ascending order, of the trim that bounds a vertexless
    /// edge.
    ring: Option<[f64; 2]>,
    /// Whether a trimmed intersection ring lacked a chart able to verify a
    /// full-turn traversal and kept the full closed curve by assumption.
    ring_unverified: bool,
}

type EdgeReads = BTreeMap<u32, Result<EdgeRead, Unread>>;

#[derive(Clone, Copy)]
struct Unread {
    cause: Cause,
    reason: &'static str,
    unresolved: bool,
}

impl Unread {
    const fn cause(self, stopped: bool) -> Cause {
        if stopped && self.unresolved {
            Cause::Undecoded
        } else {
            self.cause
        }
    }
}

const fn broken(reason: &'static str) -> Unread {
    Unread {
        cause: Cause::Unreadable,
        reason,
        unresolved: false,
    }
}

const fn unresolved(reason: &'static str) -> Unread {
    Unread {
        cause: Cause::Unreadable,
        reason,
        unresolved: true,
    }
}

fn position_defect(nodes: &Nodes<'_>, vertex: u32, reason: &'static str) -> Unread {
    match nodes.get(&vertex).map(|vertex| ptr(*vertex, "point")) {
        None => unresolved(reason),
        Some(Some(point)) if !nodes.contains_key(&point) => unresolved(reason),
        Some(_) => broken(reason),
    }
}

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
            Some(ends_along_curve(sense, None, end, start))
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
    let (ring, ring_unverified) = match curve.and_then(|index| nodes.get(&index)) {
        Some(curve) if endpoints.is_none() => ring_limits(nodes, *curve)?,
        _ => (None, false),
    };
    Ok(EdgeRead {
        ring,
        ring_unverified,
        fin: first.index(),
        endpoints,
        curve,
        curve_unresolved: named.is_some() && curve.is_none(),
    })
}

fn ring_limits<'a>(nodes: &Nodes<'a>, curve: Node<'a>) -> Result<(Option<[f64; 2]>, bool), Unread> {
    let Some(limits) = geometry::trim_limits(curve) else {
        return Ok((None, false));
    };
    let basis = geometry::trim_basis(nodes, curve);
    if basis.kind() == kind::INTERSECTION {
        let solved_curve = geometry::curve(nodes, basis);
        let Some(solved) = solved_curve.as_ref().and_then(CurveGeometry::solved) else {
            return Ok((None, false));
        };
        if solved.closed_traversal_range().is_none() {
            return Ok((None, false));
        }
        return match crate::chart::closed_trim_range(nodes, basis, limits, solved) {
            crate::chart::ClosedTrim::OneTurn(range) => Ok((Some(range), false)),
            crate::chart::ClosedTrim::NotOneTurn => Err(broken(
                "vertexless edge has a trimmed intersection range that does not traverse its closed curve once",
            )),
            crate::chart::ClosedTrim::Unverifiable => Ok((None, true)),
        };
    }
    if !matches!(basis.kind(), kind::CIRCLE | kind::ELLIPSE | kind::B_CURVE) {
        return Ok((None, false));
    }
    let once = geometry::curve(nodes, basis)
        .as_ref()
        .and_then(CurveGeometry::solved)
        .and_then(|solved| traverses_closed_curve_once(solved, limits));
    if once == Some(false) {
        return Err(broken(
            "vertexless edge has a range that does not traverse its closed curve once",
        ));
    }
    Ok((once.map(|_| crate::sp_curve::ascending(limits)), false))
}

struct RingFin {
    fin: u32,
    edge: u32,
    vertex: Option<u32>,
}

enum LoopShape {
    Pole(u32),
    Ring(Vec<RingFin>),
}

fn read_loop(
    nodes: &Nodes<'_>,
    edges: &mut EdgeReads,
    loop_index: u32,
) -> Result<(LoopShape, bool), Unread> {
    let loop_ = *nodes
        .get(&loop_index)
        .ok_or(unresolved("unresolved loop"))?;
    let first = ptr(loop_, "halfedge").ok_or(broken("loop has no fin"))?;
    forward_fin_ring(nodes, edges, loop_index, first)
        .map(|shape| (shape, false))
        .or_else(|failure| {
            backward_fin_ring(nodes, edges, loop_index, first)
                .map(|shape| (shape, true))
                .ok_or(failure)
        })
}

fn validate_fin_partner(nodes: &Nodes<'_>, fin: Node<'_>, current: u32, edge: u32) -> bool {
    let Some(other_index) = ptr(fin, "other") else {
        return true;
    };
    let Some(other) = nodes.get(&other_index).copied() else {
        return false;
    };
    ptr(other, "other") == Some(current) && ptr(other, "edge") == Some(edge)
}

fn forward_fin_ring(
    nodes: &Nodes<'_>,
    edges: &mut EdgeReads,
    loop_index: u32,
    first: u32,
) -> Result<LoopShape, Unread> {
    let mut current = first;
    let mut previous = None;
    let mut ring = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        if !seen.insert(current) {
            return Err(broken("fin ring has a secondary cycle"));
        }
        let fin = *nodes.get(&current).ok_or(unresolved("unresolved fin"))?;
        if ptr(fin, "loop") != Some(loop_index) {
            return Err(broken("fin names a different loop"));
        }
        if fin.char("sense") == Some(b'?')
            && ptr(fin, "forward") == Some(current)
            && ptr(fin, "backward") == Some(current)
            && ptr(fin, "edge").is_none()
        {
            if current != first {
                return Err(broken("pole fin is not the only fin of its loop"));
            }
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
        if let Some(prev) = previous {
            if ptr(fin, "backward") != Some(prev) {
                return Err(broken("fin backward link does not match its predecessor"));
            }
        }
        let edge = ptr(fin, "edge").ok_or(broken("fin has no edge"))?;
        edges
            .entry(edge)
            .or_insert_with(|| read_edge(nodes, edge))
            .as_ref()
            .map_err(|unread| *unread)?;
        if !validate_fin_partner(nodes, fin, current, edge) {
            return Err(broken("fin radial partner is not reciprocal"));
        }
        sense(fin).ok_or(broken("fin has an invalid sense"))?;
        ring.push(RingFin {
            fin: current,
            edge,
            vertex: ptr(fin, "vertex"),
        });
        previous = Some(current);
        current = ptr(fin, "forward").ok_or(broken("fin has no successor"))?;
        if current == first {
            let first_fin = nodes.get(&first).copied();
            if first_fin.and_then(|node| ptr(node, "backward")) != previous {
                return Err(broken(
                    "loop start fin backward link does not match its predecessor",
                ));
            }
            return Ok(LoopShape::Ring(ring));
        }
    }
}

fn backward_fin_ring(
    nodes: &Nodes<'_>,
    edges: &mut EdgeReads,
    loop_index: u32,
    first: u32,
) -> Option<LoopShape> {
    let mut current = first;
    let mut seen = BTreeSet::new();
    let mut walked = Vec::new();
    loop {
        if seen.contains(&current) {
            if current != first {
                return None;
            }
            let leaves_out = walked.iter().any(|item: &RingFin| {
                nodes
                    .get(&item.fin)
                    .and_then(|node| ptr(*node, "forward"))
                    .filter(|forward| !seen.contains(forward))
                    .and_then(|forward| nodes.get(&forward))
                    .is_some_and(|next| ptr(*next, "loop") == Some(loop_index))
            });
            if leaves_out {
                return None;
            }
            walked[1..].reverse();
            return Some(LoopShape::Ring(walked));
        }
        seen.insert(current);
        let fin = *nodes.get(&current)?;
        if ptr(fin, "loop") != Some(loop_index) || ptr(fin, "forward").is_none() {
            return None;
        }
        let vertex = ptr(fin, "vertex");
        if let Some(v) = vertex {
            vertex_position(nodes, v)?;
        }
        let edge = ptr(fin, "edge")?;
        edges
            .entry(edge)
            .or_insert_with(|| read_edge(nodes, edge))
            .as_ref()
            .ok()?;
        if !validate_fin_partner(nodes, fin, current, edge) {
            return None;
        }
        sense(fin)?;
        walked.push(RingFin {
            fin: current,
            edge,
            vertex,
        });
        current = ptr(fin, "backward")?;
    }
}

struct FaceRead {
    index: u32,
    shell: u32,
    surface: u32,
    sense: Sense,
    loops: Vec<(u32, LoopShape)>,
    partial: bool,
}

pub(crate) fn index_nodes<'a>(records: &'a PrimaryRecords<'a>) -> Result<Nodes<'a>, CodecError> {
    let mut nodes = BTreeMap::new();
    for node in records.nodes() {
        if nodes.insert(node.index(), node).is_some() {
            return Err(malformed("duplicate Parasolid node index"));
        }
    }
    Ok(nodes)
}

#[derive(Clone, Copy)]
pub(crate) struct Partition<'a> {
    pub(crate) nodes: &'a Nodes<'a>,
    pub(crate) terminated: bool,
}

/// The document of one partition, and the `res_linear` (metres) that each of
/// its bodies stores. `displays` maps a body identifier to its body entry
/// (§12.2); a body whose identifier it does not name has no stated display
/// state or name. `embedded` says whether an assembly embeds the document that
/// holds the partition (§9.17).
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    partition: Partition<'_>,
    stream: u32,
    origin: &Origin,
    displays: &BTreeMap<u32, crate::parts_lite::Entry>,
    embedded: bool,
    losses: &mut Vec<LossNote>,
) -> Result<Projected, CodecError> {
    let Partition { nodes, terminated } = partition;
    let stopped = !terminated;
    let mut ir = CadIr::empty();
    let mut selected_shells = BTreeMap::new();
    let mut stored_resolutions = BTreeMap::new();
    let mut stated_kinds = Vec::new();
    let mut keys = BTreeMap::new();
    let mut design_bodies = Vec::new();
    let mut design = 0_usize;
    let mut construction = 0_usize;
    let mut body_shell_order: Vec<(u32, Vec<u32>)> = Vec::new();
    let roles = role_values(nodes);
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
    let single_body = nodes
        .values()
        .filter(|node| node.kind() == kind::BODY)
        .count()
        == 1;
    for body in nodes
        .values()
        .copied()
        .filter(|node| node.kind() == kind::BODY)
    {
        let current_body_id = body_id(stream, body.index());
        stored_resolutions.insert(current_body_id.clone(), body.real("res_linear"));
        let body_kind = body.byte("body_type").and_then(stored_body_kind);
        stated_kinds.push(body_kind);
        if ptr(body, "ref_instance").is_some() {
            losses.push(SolidEdgeLossCode::BodyPlacementUnread.note(
                "a body names an instance whose transform is not read; the body keeps the coordinates of its partition",
            ));
        }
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
        } else if role.is_none() {
            let counted_as = if single_body {
                "counted as design geometry for sole-body checks, though style fallback treats \
                 it as construction"
            } else {
                "treated as a construction body"
            };
            losses.push(SolidEdgeLossCode::BodyRoleAssumed.note(format!(
                "the body of node {} stores no body role; it is {counted_as}",
                body.index()
            )));
        }
        match role {
            Some(ROLE_CONSTRUCTION) => {
                construction = construction
                    .checked_add(1)
                    .ok_or_else(|| malformed("construction body count overflow"))?;
                losses.push(SolidEdgeLossCode::BodyConstruction.note(format!(
                    "the body of node {} of partition {stream} is a construction body, not design geometry",
                    body.index()
                )));
            }
            None if !single_body => {
                construction = construction
                    .checked_add(1)
                    .ok_or_else(|| malformed("construction body count overflow"))?;
            }
            _ => {
                design = design
                    .checked_add(1)
                    .ok_or_else(|| malformed("design body count overflow"))?;
            }
        }
        if role == Some(ROLE_DESIGN) {
            design_bodies.push(current_body_id.clone());
        }
        let identifier = body_identifier(&roles, body.index());
        if let Some(identifier) = identifier {
            keys.insert(identifier, current_body_id.clone());
        }
        let entry = identifier.and_then(|identifier| displays.get(&identifier));
        let name = entry
            .and_then(|entry| entry.name.clone())
            .filter(|name| !name.is_empty());
        if name.is_some() && !entry.is_some_and(|entry| entry.owner_states_name) {
            losses.push(SolidEdgeLossCode::BodyNameAssumed.note(format!(
                "the body name of node {} is read from its PartsLiteData body entry, and no \
                 owner object record states the same name",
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
            name,
            visible: entry.map(|entry| entry.displayed),
            ..Body::new(current_body_id, body_kind.unwrap_or(BodyKind::General))
        });
        let mut candidates = Vec::new();
        for region in body_regions.remove(&body.index()).unwrap_or_default() {
            let (shells, defect) = chain(nodes, ptr(region, "shell"), "next");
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
        let has_material = candidates
            .iter()
            .any(|(region, _, owns_faces, _)| *owns_faces || region.char("type") == Some(b'S'));
        let mut regions = Vec::new();
        let mut shell_order = Vec::new();
        for (region, shells, owns_faces, truncated) in candidates {
            if has_material && !owns_faces && region.char("type") != Some(b'S') {
                continue;
            }
            for shell in &shells {
                selected_shells.insert(*shell, region.index());
                shell_order.push(*shell);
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
                record.unstated = Some(if record.stated_shells().next().is_some() {
                    RegionUnstated::Voids
                } else {
                    RegionUnstated::Unclassified { shells: Vec::new() }
                });
            }
            regions.push(record);
        }
        if regions.is_empty() {
            let (shells, defect) = chain(nodes, ptr(body, "shell"), "next");
            chain_losses(defect, "a body's shells", losses);
            for shell in &shells {
                selected_shells.insert(*shell, body.index());
                shell_order.push(*shell);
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
        body_shell_order.push((body.index(), shell_order));
        ir.geometry.regions.extend(regions);
    }
    let mut face_shells = BTreeMap::new();
    let mut face_shell_collision = false;
    let mut shell_face_node_ids: BTreeMap<u32, Vec<(u32, FaceId)>> = BTreeMap::new();
    let mut partial_shells: BTreeSet<ShellId> = BTreeSet::new();
    let mut region_face_shells: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut faces_naming_shell: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (&index, &node) in nodes {
        if node.kind() == kind::FACE {
            if let Some(shell) = ptr(node, "shell") {
                faces_naming_shell.entry(shell).or_default().push(index);
            }
        }
    }
    let mut shell_members = Vec::new();
    for (shell_index, region) in selected_shells {
        let Some(shell) = nodes.get(&shell_index).copied() else {
            continue;
        };
        let (wire_edges, defect) = chain(nodes, ptr(shell, "edge"), "next");
        chain_losses(defect, "a shell's edge chain", losses);
        if defect.is_some() {
            partial_shells.insert(shell_id(stream, shell_index));
        }
        let (mut free_vertices, defect) = chain(nodes, ptr(shell, "vertex"), "next");
        chain_losses(defect, "a shell's vertex chain", losses);
        if defect.is_some() {
            partial_shells.insert(shell_id(stream, shell_index));
        }
        if free_vertices
            .first()
            .and_then(|head| nodes.get(head))
            .is_some_and(|head| ptr(*head, "owner") == Some(shell_index))
        {
            free_vertices.retain(|vertex| {
                nodes
                    .get(vertex)
                    .is_some_and(|node| ptr(*node, "owner") == Some(shell_index))
            });
        }
        shell_members.push((wire_edges, free_vertices));
        ir.geometry.shells.push(Shell::new(
            shell_id(stream, shell_index),
            region_id(stream, region),
        ));
        let (mut shell_faces, defect) = chain(nodes, ptr(shell, "face"), "next");
        if defect.is_some() {
            partial_shells.insert(shell_id(stream, shell_index));
        }
        chain_losses(defect, "a shell's faces", losses);
        if let Some(named) = faces_naming_shell.get(&shell_index) {
            let chained: BTreeSet<u32> = shell_faces.iter().copied().collect();
            for &face in named {
                if !chained.contains(&face) {
                    shell_faces.push(face);
                    partial_shells.insert(shell_id(stream, shell_index));
                }
            }
        }
        if !shell_faces.is_empty() {
            region_face_shells
                .entry(region)
                .or_default()
                .push(shell_index);
        }
        let mut node_ids = Vec::new();
        for face in shell_faces {
            if let Some(node_id) = nodes.get(&face).and_then(|node| node.integer("node_id")) {
                node_ids.push((node_id, face_id(stream, face)));
            }
            if let Some(&existing) = face_shells.get(&face) {
                if existing != shell_index {
                    face_shell_collision = true;
                    partial_shells.insert(shell_id(stream, shell_index));
                    losses.push(SolidEdgeLossCode::RegionFacesUntransferred.note(format!(
                        "partition {stream} FACE {face} is listed by shell {existing} and shell \
                         {shell_index}; shell {shell_index} omits the shared face"
                    )));
                }
            } else {
                face_shells.insert(face, shell_index);
            }
        }
        if !node_ids.is_empty() {
            shell_face_node_ids.insert(shell_index, node_ids);
        }
    }
    let mut face_node_ids = BTreeMap::new();
    for (body_index, shells) in body_shell_order {
        let mut faces = BTreeMap::new();
        for shell_index in shells {
            if let Some(entries) = shell_face_node_ids.get(&shell_index) {
                for (node_id, id) in entries {
                    faces.entry(*node_id).or_insert_with(|| id.clone());
                }
            }
        }
        if !faces.is_empty() {
            face_node_ids.insert(body_id(stream, body_index), faces);
        }
    }
    let mut edges = BTreeSet::new();
    ir.tolerances = precision::part_tolerances(
        stored_resolutions
            .values()
            .filter_map(|res_linear| res_linear.and_then(precision::linear_precision)),
    );
    let document_linear = ir.tolerances.linear.get();
    let mut vertices = BTreeSet::new();
    let mut surfaces = BTreeSet::new();
    let mut surfaceless = Vec::new();
    let mut supports = BTreeSet::new();
    let mut emitted = Emitted::default();
    let mut edge_reads = EdgeReads::new();
    let mut face_reads = Vec::new();
    for (face_index, shell) in &face_shells {
        let (face_index, shell) = (*face_index, *shell);
        let Some(face) = nodes.get(&face_index).copied() else {
            continue;
        };
        let (loop_nodes, defect) = chain(nodes, ptr(face, "loop"), "next");
        let Some(face_sense) = sense(face) else {
            let id = face_id(stream, face_index);
            losses.push(origin.given_up(
                &id,
                Some(face),
                Cause::Unreadable,
                "a face states no orientation; the face and its loops are not transferred",
            ));
            drop_loops(nodes, stream, &id, loop_nodes, losses);
            continue;
        };
        let mut complete = defect.is_none();
        let mut loops = Vec::new();
        let mut unreadable = None;
        for loop_index in loop_nodes {
            match read_loop(nodes, &mut edge_reads, loop_index) {
                Ok((shape, recovered_backward)) => {
                    if recovered_backward {
                        losses.push(SolidEdgeLossCode::TopologyFinLinkUnpairedAssumed.note(
                            format!(
                                "{}: loop forward links are broken; ring recovered from backward links",
                                loop_id(stream, loop_index)
                            ),
                        ));
                    }
                    loops.push((loop_index, shape));
                }
                Err(unread) => {
                    complete = false;
                    losses.push(origin.given_up(
                        loop_id(stream, loop_index),
                        nodes.get(&loop_index).copied(),
                        unread.cause(stopped),
                        format_args!("a loop does not read: {}", unread.reason),
                    ));
                    drop_fins(nodes, stream, loop_index, losses);
                    unreadable.get_or_insert(loop_index);
                }
            }
        }
        if !complete {
            let id = face_id(stream, face_index);
            if let Some(loop_index) = unreadable {
                chain_losses(defect, "a face's loops", losses);
                if loops.is_empty() {
                    losses.push(dropped_with(&id, loop_id(stream, loop_index)));
                    continue;
                }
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
                        "{} of a face's loops{}",
                        defect.text(),
                        if loops.is_empty() {
                            "; the face is not transferred"
                        } else {
                            "; the face is kept partial"
                        }
                    ),
                ));
                if loops.is_empty() {
                    continue;
                }
            }
            partial_shells.insert(shell_id(stream, shell));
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
                            Some(vertex) if vertex_position(nodes, vertex).is_some() => {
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
            partial: !complete,
        });
    }
    for (shell, (wire_edges, free_vertices)) in ir.geometry.shells.iter_mut().zip(shell_members) {
        for edge in wire_edges {
            match edge_reads
                .entry(edge)
                .or_insert_with(|| read_edge(nodes, edge))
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
            if vertex_point(nodes, vertex).is_some() {
                vertices.insert(vertex);
                shell.add_free_vertex(vertex_id(stream, vertex));
            } else {
                partial_shells.insert(shell.id.clone());
                let unread = position_defect(nodes, vertex, "free vertex has no resolved position");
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
        let (Some(node), Some(Ok(read))) = (nodes.get(edge).copied(), edge_reads.get(edge)) else {
            continue;
        };
        let Some((index, curve)) = read
            .curve
            .zip(read.curve.and_then(|curve| nodes.get(&curve)))
        else {
            continue;
        };
        let source = geometry::trim_basis(nodes, *curve);
        if source.kind() != kind::INTERSECTION {
            continue;
        }
        if let Some(pair) = source.pointer_array::<2>("surface") {
            supports.extend(
                pair.into_iter()
                    .filter(|index| *index > 1 && nodes.contains_key(index)),
            );
        }
        let ends = read.endpoints.and_then(|[start, end]| {
            Some([vertex_position(nodes, start)?, vertex_position(nodes, end)?])
        });
        let ends = if geometry::runs_against_carrier(nodes, *curve) {
            ends.map(|[start, end]| [end, start])
        } else {
            ends
        };
        let tolerance = read
            .endpoints
            .into_iter()
            .flatten()
            .filter_map(|id| nodes.get(&id))
            .chain(std::iter::once(&node))
            .filter_map(|node| node.real("tolerance"))
            .filter(|value| value.is_finite() && *value > 0.0)
            .map(|value| value * MM_PER_M)
            .fold(document_linear, f64::max);
        emitted.ends.entry(index).or_insert((ends, tolerance));
    }
    surfaces.extend(&supports);
    let mut stated = 0_usize;
    while let Some(pending) = emitted.constructions.get(stated..) {
        for construction in pending {
            surfaces.extend(construction.supports);
            supports.extend(construction.supports);
        }
        stated = emitted.constructions.len();
        let Some(surface) = surfaces.pop_first() else {
            break;
        };
        if emitted
            .surface(&ir, &resolved_surface(nodes, stream, surface))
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
            ir.geometry.surfaces.push(Surface::new(
                resolved_surface(nodes, stream, surface),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            ));
            continue;
        };
        if matches!(
            node.kind(),
            kind::BLEND_SURF | kind::BLEND_BOUND | kind::OFFSET_SURF
        ) && construction_surface(
            ctx,
            CarrierSource { nodes, stream },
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
                ctx,
                CarrierSource { nodes, stream },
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
                ctx,
                CarrierSource { nodes, stream },
                &mut ir,
                &mut emitted,
                surface,
                node,
                losses,
            )?;
            continue;
        }
        let geometry = carrier::surface(nodes, node).unwrap_or_else(|| {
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
        ir.geometry.surfaces.push(Surface::new(
            resolved_surface(nodes, stream, surface),
            geometry,
        ));
    }
    for face in &surfaceless {
        losses.push(
            SolidEdgeLossCode::SurfaceUnresolved
                .note("a face names no surface; its carrier is unknown"),
        );
        ir.geometry.surfaces.push(Surface::new(
            surface_id(stream, *face),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
    }
    for vertex in vertices {
        let Some(position) = vertex_point(nodes, vertex) else {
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
            tolerance: tolerance(node, losses),
            ..Vertex::new(vertex_id(stream, vertex), point_id(stream, point))
        });
    }
    let mut dropped_edges = BTreeSet::new();
    let mut sampled_edges = sample_edges(
        ctx,
        &ir,
        CarrierSource { nodes, stream },
        &emitted,
        &edges,
        &edge_reads,
    )?;
    emitted.model_charts =
        refine_model_charts(ctx, &ir, CarrierSource { nodes, stream }, &emitted)?;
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
        if read.ring_unverified {
            losses.push(SolidEdgeLossCode::CurveIntersectionTrimAssumed.note(
                "a vertexless edge trims a closed intersection curve whose chart cannot verify a full-turn traversal; the full closed curve is kept",
            ));
        }
        if let Some(curve_index) = read.curve {
            let Some(source) = nodes.get(&curve_index).copied() else {
                continue;
            };
            if geometry::runs_against_carrier(nodes, source) {
                endpoints = endpoints.map(|[start, end]| [end, start]);
            }
            let owner = curve_id(stream, curve_index);
            let basis = geometry::trim_basis(nodes, source);
            if !emitted.curves.contains_key(&owner) {
                let sample = (basis.kind() == kind::SP_CURVE)
                    .then(|| sampled_edges.remove(&edge))
                    .flatten();
                if let Some(sample) = sample {
                    emit_sample(&mut ir, &mut emitted, sample, losses);
                } else if let Err(reason) = emit_curve(
                    ctx,
                    CarrierSource { nodes, stream },
                    &mut ir,
                    &mut emitted,
                    curve_index,
                    losses,
                )? {
                    losses.push(SolidEdgeLossCode::CurveUnsupported.note(format!(
                        "curve node type {} has an unsupported carrier with support types {:?}: {reason}",
                        source.kind(),
                        crate::intersection::support_kinds(nodes, basis),
                    )));
                    emitted.push_curve(
                        &mut ir,
                        owner.clone(),
                        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                    );
                }
            }
            carrier = EdgeCarrier::Curve(owner);
        } else if first.is_some_and(|first| crate::sp_curve::locate(nodes, first).is_some()) {
            if let Some(sample) = sampled_edges.remove(&edge) {
                let owner = sample.owner.clone();
                if sample.blend_parameter_assumed {
                    losses.push(SolidEdgeLossCode::EdgeBlendParameterAssumed.note(
                        "a tolerant edge states its curve on a blend by a spine parameter that departs from the parameter of the spine chart; the departure is assumed to vary linearly between the edge vertices",
                    ));
                }
                if !emitted.curves.contains_key(&owner) {
                    emit_sample(&mut ir, &mut emitted, sample, losses);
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
            None => ring_vertex(
                ctx,
                &mut ir,
                &mut emitted,
                (stream, edge),
                &carrier,
                read.ring,
                document_linear,
            )?,
        };
        if ends.is_none() && carrier.curve().is_none() {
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
            .and_then(|curve| emitted.departures.get(curve).copied());
        ir.geometry.edges.push(Edge {
            ends,
            tolerance: widened(stated, departure, document_linear),
            ..Edge::new(edge_id(stream, edge), carrier)
        });
    }
    let mut admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);
    for stated in std::mem::take(&mut emitted.constructions) {
        if let Err(error) = admission.add(&mut ir.geometry, &stated.curve, stated.construction)? {
            losses.push(SolidEdgeLossCode::CurveConstructionDropped.note(format!(
                "the surface-intersection construction is not admitted: {error}"
            )));
        }
    }
    let mut fins = BTreeMap::new();
    let mut dropped_faces = Vec::new();
    let mut carriers: Option<BTreeMap<_, _>> = None;
    for face in face_reads {
        let mut loop_ids = Vec::new();
        let mut face_loops = Vec::new();
        let mut face_partial = face.partial;
        let mut last_bad_loop = None;
        for (loop_index, shape) in face.loops {
            let boundary = match shape {
                LoopShape::Pole(vertex) => LoopBoundary::Vertex {
                    vertex: vertex_id(stream, vertex),
                    pcurves: Vec::new(),
                },
                LoopShape::Ring(ring) => {
                    if let Some(fin) = ring.iter().find(|fin| dropped_edges.contains(&fin.edge)) {
                        let bad = loop_id(stream, loop_index);
                        losses.push(dropped_with(&bad, edge_id(stream, fin.edge)));
                        drop_fins(nodes, stream, loop_index, losses);
                        last_bad_loop = Some(bad);
                        face_partial = true;
                        continue;
                    }
                    let Ok(ring_boundary) = LoopRing::new(
                        ring.iter().map(|fin| coedge_id(stream, fin.fin)).collect(),
                        Vec::new(),
                    ) else {
                        let bad = loop_id(stream, loop_index);
                        losses.push(origin.given_up(
                            &bad,
                            nodes.get(&loop_index).copied(),
                            Cause::Unreadable,
                            "the fins of a loop do not form a ring",
                        ));
                        drop_fins(nodes, stream, loop_index, losses);
                        last_bad_loop = Some(bad);
                        face_partial = true;
                        continue;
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
        if face_partial && loop_ids.is_empty() {
            let face_id = face_id(stream, face.index);
            if let Some(bad) = last_bad_loop {
                losses.push(dropped_with(&face_id, &bad));
            }
            dropped_faces.push((face_id, face.surface));
            partial_shells.insert(shell_id(stream, face.shell));
            continue;
        }
        if face_partial {
            partial_shells.insert(shell_id(stream, face.shell));
        }
        fins.extend(
            face_loops
                .into_iter()
                .map(|(fin, loop_index, edge)| (fin, (loop_index, edge))),
        );
        let mut face_sense = face.sense;
        let carrier = nodes
            .get(&face.surface)
            .copied()
            .filter(|_| face.surface != face.index);
        if let Some(carrier) = carrier {
            let header_reversed = carrier.char("sense") == Some(b'-');
            if cadmpeg_parasolid::geometry::model_normal_reversed(
                carrier.kind(),
                header_reversed,
                || spun_lineage(nodes, carrier),
            )
            .unwrap_or(header_reversed)
            {
                face_sense = face_sense.reversed();
            }
        }
        let Some(face_node) = nodes.get(&face.index).copied() else {
            continue;
        };
        let surface = resolved_surface(nodes, stream, face.surface);
        let carrier_geometry = if loop_ids.is_empty() {
            carriers
                .get_or_insert_with(|| {
                    ir.geometry
                        .surfaces
                        .iter()
                        .rev()
                        .map(|s| (&s.id, &s.geometry))
                        .collect()
                })
                .get(&surface)
                .copied()
        } else {
            None
        };
        let (loops, unbounded) = if face_partial {
            (FaceLoops::PartialUnspecified { loops: loop_ids }, None)
        } else {
            FaceLoops::unspecified_on(loop_ids, carrier_geometry)
        };
        let id = face_id(stream, face.index);
        if let Some(carrier_kind) = unbounded {
            losses.push(SolidEdgeLossCode::TopologyFaceBoundaryUnstated.note(format!(
                "partition {stream} FACE {} states no loop on a {carrier_kind}, which no face covers whole: face {} is stated partial",
                face.index,
                id.as_str()
            )));
        }
        ir.geometry.faces.push(Face {
            tolerance: tolerance(face_node, losses),
            ..Face::new(id, shell_id(stream, face.shell), surface, face_sense, loops)
        });
    }
    drop_unused_surfaces(
        ctx,
        nodes,
        &mut ir,
        stream,
        &supports,
        dropped_faces,
        losses,
    )?;
    let dropped_any_face = face_shells.len() != ir.geometry.faces.len();
    if dropped_any_face {
        let transferred: BTreeSet<&FaceId> =
            ir.geometry.faces.iter().map(|face| &face.id).collect();
        for (face, shell) in &face_shells {
            if !transferred.contains(&face_id(stream, *face)) {
                partial_shells.insert(shell_id(stream, *shell));
            }
        }
    }
    if ir
        .geometry
        .shells
        .iter()
        .any(|shell| shell.wire_edges().next().is_some())
    {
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
    } else if !partial_shells.is_empty() {
        for shell in &mut ir.geometry.shells {
            if partial_shells.contains(&shell.id) {
                shell.unstated = Some(Unstated::Members);
            }
        }
    }
    if dropped_any_face || face_shell_collision {
        let populated: BTreeSet<&ShellId> =
            ir.geometry.faces.iter().map(|face| &face.shell).collect();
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
        if curve.is_some_and(|curve| geometry::runs_against_carrier(nodes, curve)) {
            use_sense = use_sense.reversed();
        }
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
        ir.geometry.coedges.push(Coedge::new(
            coedge_id(stream, *fin),
            loop_id(stream, *loop_index),
            edge_id(stream, *edge),
            coedge_id(stream, radial),
            use_sense,
        ));
    }
    cadmpeg_ir::topology::shell_components::ShellArenas {
        faces: &mut ir.geometry.faces,
        loops: &ir.geometry.loops,
        coedges: &ir.geometry.coedges,
        edges: &ir.geometry.edges,
        shells: &mut ir.geometry.shells,
        regions: &mut ir.geometry.regions,
    }
    .split_shells(
        cadmpeg_ir::topology::shell_components::Join::Edge,
        |shell| !partial_shells.contains(&shell.id),
        |shell, ordinal, _| {
            let key = shell
                .as_str()
                .rsplit_once('#')
                .and_then(|(_, key)| key.parse::<u64>().ok())
                .unwrap_or(0);
            ShellId::compose(
                &cadmpeg_ir::identity_namespace!("solidedge", "brep", "shell"),
                cadmpeg_ir::ids::IdentityKey::from(key)
                    .dash(cadmpeg_ir::identity_key!("component"))
                    .dash(ordinal),
            )
        },
    );
    if stated_kinds.contains(&None) {
        classify_body_kinds(&mut ir);
        for (body, stated) in ir.geometry.bodies.iter_mut().zip(stated_kinds) {
            body.kind = stated.unwrap_or(body.kind);
        }
    }
    trim_edges(
        ctx,
        &mut ir,
        &emitted.fit_tolerances,
        document_linear,
        losses,
    )?;
    attach_fin_pcurves(ctx, CarrierSource { nodes, stream }, &mut ir, &fins, losses)?;
    losses.extend(finish_stream_carriers(ctx, &mut ir, stream)?);
    Ok(Projected {
        ir,
        resolutions: stored_resolutions,
        keys,
        face_node_ids,
        design_bodies,
        design,
        construction,
    })
}

fn finish_stream_carriers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    stream: u32,
) -> Result<Vec<LossNote>, CodecError> {
    cadmpeg_parasolid::xt::driver::finish_ir_carriers(
        ctx,
        ir,
        None,
        |_, ordinal| {
            ProceduralSurfaceId::compose(
                &cadmpeg_ir::identity_namespace!("solidedge", "brep", "torus-sheet"),
                (u64::from(stream) << 32) | ordinal,
            )
        },
        |loss| match loss {
            cadmpeg_parasolid::xt::driver::CarrierLoss::SupportPcurvesCleared(msg) => {
                SolidEdgeLossCode::EdgePcurveUnattached.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetUnresolved(msg) => {
                SolidEdgeLossCode::SurfaceTorusSheetUnresolved.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetAssumed(msg) => {
                SolidEdgeLossCode::SurfaceTorusSheetAssumed.note(msg)
            }
        },
    )
}

const ISOLINE_ASSUMED: &str = "the unique NURBS isoline contained in the support plane and containing both chart witnesses supplies the intersection branch";

/// States the curve node `curve_index` once, whichever surface or edge names
/// it first. The inner error is the reason why it has no carrier; the model
/// and the losses are then unchanged.
fn emit_curve(
    ctx: &DecodeContext<'_>,
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    curve_index: u32,
    losses: &mut Vec<LossNote>,
) -> Result<Result<(), &'static str>, CodecError> {
    let CarrierSource { nodes, stream } = source;
    let owner = curve_id(stream, curve_index);
    if let Some(stated) = emitted.curve(ir, &owner) {
        return Ok(match stated.geometry.solved() {
            Some(SolvedCurveGeometry::Unknown { .. }) => Err("the stated carrier is unknown"),
            _ => Ok(()),
        });
    }
    let Some(node) = nodes.get(&curve_index).copied() else {
        return Ok(Err("curve node is absent"));
    };
    let construction = geometry::trim_basis(nodes, node);
    let mut projected = geometry::curve(nodes, node);
    if construction.kind() == kind::INTERSECTION {
        let (ends, tolerance) = emitted
            .ends
            .get(&curve_index)
            .copied()
            .unwrap_or((None, ir.tolerances.linear.get()));
        let reaches = |candidate: &CurveGeometry| {
            crate::intersection::reaches_vertices(ctx, candidate, ends, tolerance)
        };
        let mut isoline = false;
        let mut reached = match &projected {
            Some(candidate) => reaches(candidate)?,
            None => false,
        };
        if !reached {
            if let Some(candidate) = crate::intersection::nurbs_isoline(ctx, nodes, construction)? {
                reached = reaches(&candidate)?;
                if reached || projected.is_none() {
                    isoline = true;
                    projected = Some(candidate);
                }
            }
        }
        if !reached {
            match emit_chart(
                ctx,
                source,
                ir,
                emitted,
                (curve_index, construction, ends),
                losses,
            )? {
                Err(reason) if projected.is_none() => return Ok(Err(reason)),
                Err(_) => {}
                stated => return Ok(stated),
            }
        }
        if isoline {
            losses.push(SolidEdgeLossCode::IntersectionNurbsIsolineAssumed.note(ISOLINE_ASSUMED));
        }
        charge_intersection_assumptions(nodes, construction, isoline, losses);
    }
    let Some(geometry) = projected else {
        return Ok(Err("carrier fields are unsupported"));
    };
    emitted.push_curve(ir, owner, geometry);
    Ok(Ok(()))
}

/// States the chart of the intersection `construction` as the carrier of the
/// curve node `curve_index`, moved onto its supports.
fn emit_chart(
    ctx: &DecodeContext<'_>,
    source: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    (curve_index, construction, ends): (u32, Node<'_>, Option<[Point3; 2]>),
    losses: &mut Vec<LossNote>,
) -> Result<Result<(), &'static str>, CodecError> {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    let CarrierSource { nodes, stream } = source;
    let mut chart = match crate::chart::project(ctx, nodes, construction) {
        Ok(chart) if chart.supports.iter().all(|index| nodes.contains_key(index)) => chart,
        Ok(_) => return Ok(Err("intersection support references do not resolve")),
        Err(crate::chart::ChartError::Data(message)) => return Ok(Err(message)),
        Err(crate::chart::ChartError::Refusal(error)) => return Err(error),
    };
    let document_linear = ir.tolerances.linear.get();
    let on_model = emitted.model_charts.remove(&curve_index);
    let departure = crate::trace::conform(ctx, nodes, &mut chart, ends, document_linear, on_model)?;
    let sides = chart.supports.map(|support| IntcurveSupportSide {
        surface: Some(resolved_surface(nodes, stream, support)),
        ..IntcurveSupportSide::new()
    });
    let Ok(context) = IntcurveSupportContext::without_discontinuities(sides, chart.range) else {
        return Ok(Err("intersection support context is invalid"));
    };
    let owner = curve_id(stream, curve_index);
    emitted
        .fit_tolerances
        .insert(owner.clone(), chart.fit.fit_tolerance().get());
    if departure > document_linear {
        emitted.departures.insert(owner.clone(), departure);
        losses.push(SolidEdgeLossCode::EdgeToleranceWidened.note(
            "an intersection carrier departs from its support surfaces by more than the document tolerance; the edge states that departure as its tolerance",
        ));
    }
    if chart.rows_past_count {
        losses.push(SolidEdgeLossCode::IntersectionChartCountAssumed.note(
            "an intersection chart stores more rows than its chart_count; the first chart_count rows are read as the chart",
        ));
    }
    losses.push(SolidEdgeLossCode::IntersectionChartReduced.note(
        "surface-intersection construction and chart cache are retained, the chart cache moved onto its support surfaces; angular and parameter error fields remain unmapped",
    ));
    emitted.constructions.push(ChartConstruction {
        curve: owner.clone(),
        supports: chart.supports,
        construction: cadmpeg_ir::geometry::ProceduralCurve::new(
            construction_id(stream, curve_index),
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: Some(chart.fit),
            },
        ),
    });
    emitted.push_curve(
        ir,
        owner,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart.curve)),
    );
    Ok(Ok(()))
}

/// States the curve that an edge gives in the parameter space of its support
/// surface, sampled through that surface.
fn emit_sample(
    ir: &mut CadIr,
    emitted: &mut Emitted,
    EdgeSample { owner, sampled, .. }: EdgeSample,
    losses: &mut Vec<LossNote>,
) {
    emitted
        .fit_tolerances
        .insert(owner.clone(), sampled.fit_tolerance);
    if sampled.departure > ir.tolerances.linear.get() {
        emitted.departures.insert(owner.clone(), sampled.departure);
        losses.push(SolidEdgeLossCode::EdgeToleranceWidened.note(
            "a sampled edge carrier departs from its curve on the support surface by more than the document tolerance; the edge states that departure as its tolerance",
        ));
    }
    losses.push(SolidEdgeLossCode::EdgeCarrierSampled.note(
        "an edge states its curve in the parameter space of its support surface; the model-space carrier is that curve sampled through the support",
    ));
    emitted.push_curve(
        ir,
        owner,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(sampled.curve)),
    );
}

fn swept_surface(
    ctx: &DecodeContext<'_>,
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
        ir.geometry.surfaces.push(Surface::new(
            owner.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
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
    let Some(unit_sweep) = cadmpeg_ir::scalar::SumSquaresUnitVector3::new(sweep_vec) else {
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

    let Ok(definition) =
        cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
            curve_id(stream, section),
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
    let before = surface_carriers::Checkpoint::of(ir, emitted, losses);
    if emit_curve(ctx, source, ir, emitted, section, losses)?.is_err() {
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
    let (_, admitted) = surface_carriers::admit_procedural_surface(
        ir,
        stream,
        index,
        &owner,
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep(
            definition,
        ),
    )?;
    if let Err(error) = admitted {
        before.restore(ir, emitted, losses);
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
            SolidEdgeLossCode::SurfaceSweptScaleAssumed
                .note("SWEPT_SURF stated scale is assumed not to scale the sweep parameter"),
        );
    }
    Ok(())
}

struct EdgeSample {
    owner: CurveId,
    sampled: crate::sp_curve::Sampled,
    blend_parameter_assumed: bool,
}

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

/// The refined charts of the edge curves that have a support without a solved
/// carrier, keyed by curve node. One model index serves the whole pass.
fn refine_model_charts(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source: CarrierSource<'_, '_>,
    emitted: &Emitted,
) -> Result<BTreeMap<u32, crate::trace::Traced>, CodecError> {
    let CarrierSource { nodes, stream } = source;
    let model = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let work = cadmpeg_core::decode::WorkBudget::new(crate::trace::MAX_MODEL_CHART_WORK);
    let mut charts = BTreeMap::new();
    for (&curve_index, &(ends, _)) in &emitted.ends {
        let Some(curve) = nodes.get(&curve_index).copied() else {
            continue;
        };
        let construction = geometry::trim_basis(nodes, curve);
        if construction.kind() != kind::INTERSECTION
            || emitted.curves.contains_key(&curve_id(stream, curve_index))
            || !construction
                .pointer_array::<2>("surface")
                .is_some_and(|pair| pair.iter().any(|index| lacks_solved_carrier(nodes, *index)))
        {
            continue;
        }
        let chart = match crate::chart::project(ctx, nodes, construction) {
            Ok(chart) => chart,
            Err(crate::chart::ChartError::Data(_)) => continue,
            Err(crate::chart::ChartError::Refusal(error)) => return Err(error),
        };
        let supports = chart
            .supports
            .map(|support| resolved_surface(nodes, stream, support));
        if let Some(traced) = crate::trace::refine_on_model(
            ctx,
            &model,
            &supports,
            &chart,
            ends,
            ir.tolerances.linear.get(),
            &work,
        )? {
            charts.insert(curve_index, traced);
        }
    }
    Ok(charts)
}

/// Whether the surface node is of a kind that the reader states as a
/// construction.
fn lacks_solved_carrier(nodes: &Nodes<'_>, index: u32) -> bool {
    nodes.get(&index).is_some_and(|node| {
        matches!(
            node.kind(),
            kind::BLEND_SURF
                | kind::BLEND_BOUND
                | kind::OFFSET_SURF
                | kind::SWEPT_SURF
                | kind::SPUN_SURF
        )
    })
}

fn ring_vertex(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    emitted: &mut Emitted,
    (stream, edge): (u32, u32),
    carrier: &EdgeCarrier,
    limits: Option<[f64; 2]>,
    document_linear: f64,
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
    let Some(traversal) = geometry.closed_traversal_range() else {
        return Ok(None);
    };
    let traversed = limits.unwrap_or_else(|| traversal.endpoints());
    let Some((position, _)) =
        closure(ctx, geometry, traversed)?.filter(|(_, gap)| *gap <= document_linear)
    else {
        return Ok(None);
    };
    let point = point_id(stream, edge);
    let vertex = vertex_id(stream, edge);
    emitted.points.insert(point.clone());
    ir.geometry
        .points
        .push(Point::new(point.clone(), position, None));
    ir.geometry
        .vertices
        .push(Vertex::new(vertex.clone(), point));
    Ok(Some(EdgeEnds::new(vertex.clone(), vertex)))
}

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
            .map_or(0.0, |value| value * MM_PER_M)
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

fn trim_edges(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    fit_tolerances: &BTreeMap<CurveId, f64>,
    document_linear: f64,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let mut carriers = Vec::new();
    let mut widened_tolerances = Vec::new();
    let mut reversed = BTreeSet::new();
    for edge in &ir.geometry.edges {
        let Some(curve) = edge.carrier.curve() else {
            carriers.push(edge.carrier.clone());
            widened_tolerances.push(None);
            continue;
        };
        let Some(ends) = &edge.ends else {
            carriers.push(edge.carrier.clone());
            widened_tolerances.push(None);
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
        let mut pending_widening = None;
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
            let open_polyline = index
                .curves(curve.as_str(), StandardIndex)
                .and_then(|curve| match curve.geometry.solved()? {
                    SolvedCurveGeometry::Nurbs(nurbs) => DegreeOneSpline::of(nurbs),
                    _ => None,
                })
                .filter(|polyline| !polyline.is_closed());
            if let Some(polyline) = open_polyline {
                let place = |position, admitted| {
                    Some(polyline.only_foot(position, |_| admitted)?.parameter)
                };
                place(positions[0], start_admitted)
                    .and_then(|start| Some([start, place(positions[1], end_admitted)?]))
            } else {
                let primary = vertex_parameters(
                    ctx,
                    &index,
                    curve,
                    [(positions[0], start_admitted), (positions[1], end_admitted)],
                )?;
                if primary.is_some() {
                    primary
                } else {
                    let solved = index
                        .curves(curve.as_str(), StandardIndex)
                        .and_then(|c| c.geometry.solved());
                    let allow = solved.is_some_and(|solved| {
                        !matches!(solved.unplaced(), SolvedCurveGeometry::Line(_))
                            && cadmpeg_ir::eval::edge_range::analytic_fallback_allowed(
                                solved,
                                positions[0],
                                start_admitted,
                            )
                            && cadmpeg_ir::eval::edge_range::analytic_fallback_allowed(
                                solved,
                                positions[1],
                                end_admitted,
                            )
                    });
                    if allow {
                        let found = vertex_parameters(
                            ctx,
                            &index,
                            curve,
                            [(positions[0], f64::MAX), (positions[1], f64::MAX)],
                        )?;
                        if let Some(params) = found {
                            let worst = cadmpeg_ir::eval::edge_range::worst_endpoint_offset(
                                ctx,
                                &index,
                                curve,
                                [positions[0], positions[1]],
                                params,
                            )?;
                            if worst > start_admitted.min(end_admitted) {
                                pending_widening = cadmpeg_ir::scalar::PositiveLength::new(
                                    document_linear + worst,
                                )
                                .map(|bound| (worst, bound));
                            }
                        }
                        found
                    } else {
                        None
                    }
                }
            }
        } else {
            None
        };
        let range = if let Some(parameters) = range {
            let directed = directed_range(parameters, model_curve_period(&index, curve));
            match directed {
                Some((_, Sense::Reversed)) => {
                    reversed.insert(edge.id.clone());
                }
                Some((_, Sense::Forward)) => {}
                None => losses.push(SolidEdgeLossCode::EdgeTrimUnresolved.note(
                    "edge endpoints give an empty parameter range on the carrier; the edge keeps the whole carrier",
                )),
            }
            directed.map(|(range, _)| range)
        } else {
            losses.push(
                SolidEdgeLossCode::EdgeTrimUnresolved
                    .note("edge endpoints could not be inverted on the carrier"),
            );
            None
        };
        let mut widened_tolerance = None;
        let carrier = match EdgeCarrier::new(Some(curve.clone()), range) {
            Err(_) => {
                losses.push(SolidEdgeLossCode::EdgeTrimUnresolved.note(
                    "edge endpoints give no admissible parameter range on the carrier; the edge keeps the whole carrier",
                ));
                EdgeCarrier::Curve(curve.clone())
            }
            Ok(carrier) => {
                if range.is_some() {
                    if let Some((worst, bound)) = pending_widening {
                        widened_tolerance = Some(bound);
                        losses.push(SolidEdgeLossCode::EdgeToleranceWidened.note(format!(
                            "edge {}: a vertex lies {worst:.6e} off its carrier, beyond the stated tolerance; the edge carries {:.6e} as its tolerance and its parameter range was derived from unconstrained endpoint inversion",
                            edge.id,
                            bound.get()
                        )));
                    }
                }
                carrier
            }
        };
        carriers.push(carrier);
        widened_tolerances.push(widened_tolerance);
    }
    for ((edge, carrier), bound) in ir
        .geometry
        .edges
        .iter_mut()
        .zip(carriers)
        .zip(widened_tolerances)
    {
        edge.carrier = carrier;
        if let Some(bound) = bound {
            edge.tolerance = Some(edge.tolerance.map_or(bound, |stated| {
                if stated.get() >= bound.get() {
                    stated
                } else {
                    bound
                }
            }));
        }
        if reversed.contains(&edge.id) {
            if let Some(ends) = &mut edge.ends {
                std::mem::swap(&mut ends.start, &mut ends.end);
            }
        }
    }
    for coedge in &mut ir.geometry.coedges {
        if reversed.contains(&coedge.edge) {
            coedge.sense = coedge.sense.reversed();
        }
    }
    Ok(())
}

/// States the parameter curve of each fin whose curve lies on the surface of
/// its face and reaches the ends of its edge.
fn attach_fin_pcurves(
    ctx: &DecodeContext<'_>,
    CarrierSource { nodes, stream }: CarrierSource<'_, '_>,
    ir: &mut CadIr,
    fins: &BTreeMap<u32, (u32, u32)>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let checks = GeometryWorkBudget::from_context(ctx, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
    let fit = Some(ir.tolerances.linear.get());
    let mut pcurves = BTreeMap::new();
    let mut uses = BTreeMap::new();
    let mut new_curves = Vec::new();
    let mut use_curves: BTreeMap<CoedgeId, cadmpeg_ir::topology::CoedgeUseCurve> = BTreeMap::new();
    let mut existing_curves: BTreeSet<CurveId> = ir
        .geometry
        .curves
        .iter()
        .map(|curve| curve.id.clone())
        .collect();
    let mut unattached = 0_usize;
    let mut unchecked = 0_usize;
    let mut unresolved_use_curves = 0_usize;
    for (fin, (loop_index, edge)) in fins {
        let Some(stated) = nodes
            .get(fin)
            .and_then(|fin| nodes.get(&ptr(*fin, "curve")?).copied())
        else {
            continue;
        };
        let sp = geometry::trim_basis(nodes, stated);
        if sp.kind() != kind::SP_CURVE {
            if stated.kind() == kind::TRIMMED_CURVE {
                let attached = (|| {
                    let limits = geometry::trim_limits(stated)?;
                    let curve_geometry = geometry::curve(nodes, sp)?;
                    let ordered = crate::sp_curve::ascending(limits);
                    let parameter_range =
                        cadmpeg_ir::scalar::ParameterInterval::new(ordered).ok()?;
                    let id = curve_id(stream, sp.index());
                    if existing_curves.insert(id.clone()) {
                        new_curves.push(Curve::new(id.clone(), curve_geometry));
                    }
                    use_curves.insert(
                        coedge_id(stream, *fin),
                        cadmpeg_ir::topology::CoedgeUseCurve {
                            curve: id,
                            parameter_range,
                        },
                    );
                    Some(())
                })();
                if attached.is_none() {
                    unresolved_use_curves = unresolved_use_curves
                        .checked_add(1)
                        .ok_or_else(|| malformed("unresolved use-curve count overflow"))?;
                }
            }
            continue;
        }
        let face_surface = index
            .loops(loop_id(stream, *loop_index).as_str(), StandardIndex)
            .and_then(|owner| index.faces(owner.face.as_str(), StandardIndex))
            .map(|face| &face.surface);
        let pcurve = face_surface
            .filter(|surface| {
                ptr(sp, "surface")
                    .is_some_and(|support| resolved_surface(nodes, stream, support) == **surface)
            })
            .and_then(|surface| {
                let nurbs = crate::sp_curve::model_pcurve(nodes, sp, &index, surface)?;
                let geometry = PcurveGeometry::Nurbs { nurbs };
                let range = if stated.kind() == kind::TRIMMED_CURVE {
                    let limits = geometry::trim_limits(stated)?;
                    Some(snap_pcurve_use_range(&geometry, limits)?)
                } else {
                    None
                };
                let parameter_range = range.map(DirectedParameterRange::new).transpose().ok()?;
                Some((surface, geometry, range, parameter_range))
            });
        let check = checks.phase(MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
        let attached = match &pcurve {
            Some((surface, geometry, range, _)) => pcurve_matches_edge_range_with_index_and_budget(
                &index,
                &edge_id(stream, *edge),
                surface,
                geometry,
                range.map(crate::sp_curve::ascending),
                fit,
                &check,
            )?,
            None => false,
        };
        let Some((_, geometry, _, parameter_range)) = pcurve.filter(|_| attached) else {
            if check.exhausted() {
                unchecked = unchecked
                    .checked_add(1)
                    .ok_or_else(|| malformed("unchecked fin count overflow"))?;
            } else {
                unattached = unattached
                    .checked_add(1)
                    .ok_or_else(|| malformed("unattached fin count overflow"))?;
            }
            continue;
        };
        let id = pcurve_id(stream, stated.index());
        pcurves.entry(id.clone()).or_insert(geometry);
        uses.insert(
            coedge_id(stream, *fin),
            PcurveUse {
                parameter_range,
                ..PcurveUse::new(id)
            },
        );
    }
    ir.geometry.curves.extend(new_curves);
    for (id, geometry) in pcurves {
        ir.geometry.pcurves.push(Pcurve {
            id,
            geometry,
            metadata: PcurveMetadata::default(),
        });
    }
    for coedge in &mut ir.geometry.coedges {
        coedge.pcurves.extend(uses.remove(&coedge.id));
        if coedge.use_curve.is_none() {
            coedge.use_curve = use_curves.remove(&coedge.id);
        }
    }
    if unattached > 0 {
        losses.push(SolidEdgeLossCode::EdgePcurveUnattached.note(format!(
            "partition {stream} has {unattached} fins whose parameter curve is not stated: it lies on another surface than their face, its surface has no parameter map, or its ends miss the edge"
        )));
    }
    if unchecked > 0 {
        losses.push(SolidEdgeLossCode::EdgePcurveUnchecked.note(format!(
            "partition {stream} has {unchecked} fins whose parameter curve is not stated: the surface of their face costs more to evaluate than one check admits"
        )));
    }
    if unresolved_use_curves > 0 {
        losses.push(SolidEdgeLossCode::CurveUnresolved.note(format!(
            "partition {stream} has {unresolved_use_curves} fins whose coedge-local 3D use-curve does not resolve"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        curve_id, edge_id, point_id, swept_surface, trim_edges, vertex_id, CarrierSource, Emitted,
    };
    use crate::carrier::Nodes;
    use crate::loss::SolidEdgeLossCode;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::report::loss::LossNote;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
    use cadmpeg_ir::CadIr;
    use cadmpeg_parasolid::records::{node_type as kind, PrimaryRecords};
    use std::collections::BTreeMap;
    use std::ops::Range;

    #[test]
    fn a_costly_fin_check_takes_no_work_from_the_next_fin() {
        const DEGREE: u16 = 1500;
        let mut poles = Vec::new();
        for column in 0..=DEGREE {
            let x = f64::from(column) / f64::from(DEGREE);
            poles.extend([[x, 0.0, 0.0], [x, 1.0, 0.0]]);
        }
        let ends: [f64; 2] = [0.0, 1.0];
        let mut nodes = cadmpeg_parasolid::test_support::xt_nodes::XtNodes::new();
        nodes
            .nurbs_surface(
                120,
                130,
                ([DEGREE, 1], [u32::from(DEGREE) + 1, 2]),
                &poles,
                [&ends, &ends],
                [&[DEGREE + 1; 2], &[2, 2]],
            )
            .planar_nurbs_curve(101, 110, 1, &[[0.25, 0.0], [0.75, 0.0]], &ends, &[2, 2])
            .sp_curve(100, 120, 101)
            .planar_nurbs_curve(141, 150, 1, &[[0.0, 0.0], [0.002, 0.0]], &ends, &[2, 2])
            .sp_curve(140, 11, 141);
        let (ir, losses) = crate::test_support::project_partition(&crate::test_support::relinked(
            crate::test_support::cube_partition(),
            &[(4, "surface", 120), (62, "curve", 100), (66, "curve", 140)],
            &nodes,
        ));
        let attached: Vec<_> = ir
            .geometry
            .coedges
            .iter()
            .filter(|coedge| !coedge.pcurves.is_empty())
            .map(|coedge| coedge.id.clone())
            .collect();
        assert_eq!(attached, [super::coedge_id(0, 66)]);
        let charged = |code: SolidEdgeLossCode| {
            let code = code.note("").code;
            losses.iter().filter(|loss| loss.code == code).count()
        };
        assert_eq!(charged(SolidEdgeLossCode::EdgePcurveUnchecked), 1);
        assert_eq!(charged(SolidEdgeLossCode::EdgePcurveUnattached), 0);
    }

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

    fn one_edge_document(
        vertices: &[(Point3, Option<f64>)],
        geometry: CurveGeometry,
        tolerance: Option<f64>,
    ) -> CadIr {
        let mut ir = CadIr::empty();
        for (id, &(position, tolerance)) in (1..).zip(vertices) {
            ir.geometry.points.push(Point::new(
                point_id(0, id),
                FinitePoint3::new(position).expect("point"),
                None,
            ));
            ir.geometry.vertices.push(Vertex {
                tolerance: tolerance.and_then(PositiveLength::new),
                ..Vertex::new(vertex_id(0, id), point_id(0, id))
            });
        }
        ir.geometry
            .curves
            .push(Curve::new(curve_id(0, 1), geometry));
        let last = u32::try_from(vertices.len()).expect("few vertices");
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(vertex_id(0, 1), vertex_id(0, last))),
            tolerance: tolerance.and_then(PositiveLength::new),
            ..Edge::new(edge_id(0, 1), EdgeCarrier::Curve(curve_id(0, 1)))
        });
        ir
    }

    #[track_caller]
    fn trimmed(mut ir: CadIr) -> (CadIr, Vec<LossNote>) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let mut losses = Vec::new();
        trim_edges(&ctx, &mut ir, &BTreeMap::new(), 1.0e-6, &mut losses).expect("trim");
        ctx.finish_session().expect("session");
        (ir, losses)
    }

    fn line_along_x() -> CurveGeometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("line"),
        ))
    }

    #[test]
    fn polyline_trim_uses_nearest_points_instead_of_tolerance_witnesses() {
        let (ir, losses) = trimmed(one_edge_document(
            &[
                (Point3::new(0.0, 0.01, 0.0), None),
                (Point3::new(10.0, 2.0, 0.0), None),
            ],
            synthetic_polyline(&[
                [0.0, 0.0, 0.0],
                [0.0, 10.0, 0.0],
                [10.0, 10.0, 0.0],
                [10.0, 0.0, 0.0],
            ]),
            Some(0.02),
        ));
        assert!(losses.is_empty());
        let range = ir.geometry.edges[0].param_range().expect("range").get();
        assert!((range[0] - 0.001).abs() < 1e-12);
        assert!((range[1] - 2.8).abs() < 1e-12);
    }

    #[test]
    fn off_polyline_endpoint_keeps_the_trim_loss() {
        let (ir, losses) = trimmed(one_edge_document(
            &[
                (Point3::new(0.0, 0.0, 0.0), None),
                (Point3::new(0.5, 0.03, 0.0), None),
            ],
            synthetic_polyline(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]),
            Some(0.02),
        ));
        assert_eq!(losses.len(), 1);
        assert!(ir.geometry.edges[0].param_range().is_none());
    }

    #[test]
    fn rejected_short_section_keeps_the_trim_loss() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
        let positions = [Point3::new(-1.0, 2.0, 0.0), Point3::new(2.0, 2.0, 0.0)];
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
        ctx.finish_session().expect("session");
        let (ir, losses) = trimmed(one_edge_document(
            &positions.map(|position| (position, None)),
            geometry,
            None,
        ));
        assert_eq!(losses.len(), 1);
        assert!(ir.geometry.edges[0].param_range().is_none());
    }

    #[test]
    fn closed_edge_on_a_nonperiodic_carrier_trims_without_failing() {
        let (ir, losses) = trimmed(one_edge_document(
            &[(Point3::new(1.0, 0.0, 0.0), None)],
            line_along_x(),
            None,
        ));
        assert_eq!(
            ir.geometry.edges[0].carrier,
            EdgeCarrier::Curve(curve_id(0, 1))
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            SolidEdgeLossCode::EdgeTrimUnresolved.note("").code
        );
    }

    #[test]
    fn an_end_point_off_its_carrier_is_placed_within_the_stated_tolerance() {
        for (edge_tolerance, vertex_tolerance, placed) in [
            (None, None, false),
            (Some(0.02), None, true),
            (None, Some(0.02), true),
            (Some(0.005), Some(0.005), false),
        ] {
            let (ir, losses) = trimmed(one_edge_document(
                &[
                    (Point3::new(0.0, 0.0, 0.0), None),
                    (Point3::new(2.0, 0.01, 0.0), vertex_tolerance),
                ],
                line_along_x(),
                edge_tolerance,
            ));
            assert_eq!(losses.is_empty(), placed);
            let range = ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get);
            assert_eq!(range.is_some(), placed);
            if let Some([start, end]) = range {
                assert!(start.abs() <= 1.0e-6 && (end - 2.0).abs() <= 1.0e-6);
            }
        }
    }

    #[test]
    fn an_off_carrier_circle_recovers_its_range_with_a_loss() {
        let circle = SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("circle"),
        );
        let (ir, losses) = trimmed(one_edge_document(
            &[
                (Point3::new(2.0, 0.0, 0.0), None),
                (Point3::new(0.0, 2.0, 0.01), None),
            ],
            cadmpeg_ir::geometry::CurveGeometry::Solved(circle),
            None,
        ));
        let range = ir.geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::scalar::FiniteVector::get)
            .expect("off-carrier circle recovers range");
        assert!((range[1] - range[0] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-6);
        let tolerance = ir.geometry.edges[0]
            .tolerance
            .expect("fallback widens edge tolerance")
            .get();
        assert!(
            tolerance >= 0.01,
            "widened edge tolerance {tolerance} must cover the 0.01 vertex offset"
        );
        let loss = losses
            .iter()
            .find(|loss| loss.code == SolidEdgeLossCode::EdgeToleranceWidened.note("").code)
            .expect("EdgeToleranceWidened loss");
        assert!(
            loss.message.contains(&format!("{tolerance:.6e}")),
            "loss message {:?} must name the widened tolerance {tolerance:.6e}",
            loss.message
        );
    }

    #[test]
    fn a_closed_edge_runs_over_the_whole_of_a_clamped_curve() {
        let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]];
        let (ir, losses) = trimmed(one_edge_document(
            &[(Point3::new(0.0, 0.0, 0.0), None)],
            synthetic_polyline(&corners),
            None,
        ));
        assert!(losses.is_empty());
        assert_eq!(
            ir.geometry.edges[0]
                .param_range()
                .map(cadmpeg_ir::scalar::FiniteVector::get),
            Some([0.0, 3.0])
        );
    }

    #[test]
    fn a_vertexless_edge_on_a_closed_clamped_curve_takes_the_start_of_the_curve() {
        for (last, bounded) in [([2.0, 3.0, 0.0], true), ([2.0, 3.1, 0.0], false)] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[0; 4], &arena, &policy).expect("context");
            let mut ir = CadIr::empty();
            let mut emitted = Emitted::default();
            emitted.push_curve(
                &mut ir,
                curve_id(0, 1),
                synthetic_polyline(&[[2.0, 3.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], last]),
            );
            let carrier = EdgeCarrier::Curve(curve_id(0, 1));
            let ends =
                super::ring_vertex(&ctx, &mut ir, &mut emitted, (0, 7), &carrier, None, 1.0e-6)
                    .expect("no resource limit");
            ctx.finish_session().expect("session");
            assert_eq!(
                ends,
                bounded.then(|| EdgeEnds::new(vertex_id(0, 7), vertex_id(0, 7)))
            );
            let positions = ir
                .geometry
                .points
                .iter()
                .map(|point| point.position().get())
                .collect::<Vec<_>>();
            let expected = bounded.then_some(Point3::new(2.0, 3.0, 0.0));
            assert_eq!(positions, expected.into_iter().collect::<Vec<_>>());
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
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&partition, &arena, &policy).expect("ctx");
        let mut ir = CadIr::empty();
        let mut emitted = Emitted::default();
        let mut losses = Vec::new();
        swept_surface(
            &ctx,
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

    #[test]
    fn self_crossing_open_degree_one_spline_refuses_ambiguous_vertex_trim() {
        let (ir, losses) = trimmed(one_edge_document(
            &[
                (Point3::new(0.0, 0.0, 0.0), None),
                (Point3::new(10.0, 0.0, 0.0), None),
            ],
            synthetic_polyline(&[
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [10.0, 0.0, 0.0],
                [20.0, 0.0, 0.0],
            ]),
            Some(0.02),
        ));
        assert!(
            ir.geometry.edges[0].param_range().is_none(),
            "ambiguous self-crossing degree-1 spline must not silently pick a crossing"
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code == SolidEdgeLossCode::EdgeTrimUnresolved.note("").code));
    }

    #[test]
    fn shared_face_between_two_shells_marks_second_shell_partial_with_loss() {
        use cadmpeg_ir::topology::Unstated;
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let mut builder = XtNodes::new();
        builder
            .body(2, 1, 1, 3)
            .region(3, 2, 4, (1, 1), b'S')
            .shell(4, 2, 3, 6)
            .shell(5, 2, 3, 6)
            .plane(8, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(9, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .face(6, 4, 1, 8, true, (7, 1), 1)
            .face(7, 5, 1, 9, true, (1, 6), 1);
        // Link shell 4's next_shell to shell 5 so the region lists both shells.
        let mut bytes = crate::test_support::carrier_partition(builder.stream_body());
        let next_shell_range = {
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let range = records
                .nodes()
                .find(|node| node.index() == 4)
                .unwrap()
                .field_range("next")
                .unwrap();
            range
        };
        bytes[next_shell_range].copy_from_slice(&5_u16.to_be_bytes());
        let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
        let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut losses = Vec::new();
        let projected = super::project(
            &ctx,
            super::Partition {
                nodes: &nodes,
                terminated: records.is_terminated(),
            },
            0,
            &super::Origin::new(cadmpeg_ir::stream_name!("solidedge:test"), 0),
            &std::collections::BTreeMap::new(),
            false,
            &mut losses,
        )
        .unwrap();
        let second_shell = projected
            .ir
            .geometry
            .shells
            .iter()
            .find(|shell| shell.id == super::shell_id(0, 5))
            .expect("second shell");
        assert_eq!(second_shell.unstated, Some(Unstated::Members));
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == SolidEdgeLossCode::RegionFacesUntransferred.note("").code),
            "expected a loss note for face-shell collision, got: {losses:?}"
        );
    }

    #[test]
    fn trimmed_intersection_ring_checks_chart_limits_and_fallback() {
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let radius = 1.0_f64;
        let circle_points = |count: u32, gap: f64| -> Vec<[f64; 3]> {
            (0..=count)
                .map(|i| {
                    let angle = if i == count {
                        gap
                    } else {
                        std::f64::consts::TAU * f64::from(i) / f64::from(count)
                    };
                    [radius * angle.cos(), radius * angle.sin(), 0.0]
                })
                .collect()
        };
        let run = |points: Option<Vec<[f64; 3]>>, chordal_error: f64, limits: [f64; 2]| {
            let mut builder = XtNodes::new();
            builder
                .plane(2, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
                .cylinder(3, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], radius, [1.0, 0.0, 0.0]);
            let chart = match points {
                Some(points) => {
                    builder.chart(4, (0.0, 1.0), chordal_error, &points);
                    4
                }
                None => 1,
            };
            builder
                .limit(5, b'L', [radius, 0.0, 0.0])
                .limit(6, b'L', [radius, 0.0, 0.0])
                .intersection(7, [2, 3], chart, (5, 6))
                .trimmed_curve(8, 7, [[radius, 0.0, 0.0], [radius, 0.0, 0.0]], limits);
            let bytes = crate::test_support::carrier_partition(builder.stream_body());
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let nodes: Nodes<'_> = records.nodes().map(|node| (node.index(), node)).collect();
            super::ring_limits(&nodes, nodes[&8])
        };

        // Coarse 23-chord circle with exact arc-length full turn is accepted.
        let (range, unverified) = run(
            Some(circle_points(23, 0.0)),
            0.01,
            [0.0, std::f64::consts::TAU],
        )
        .unwrap_or_else(|_| panic!("full turn on coarse 23-chord circle must be accepted"));
        assert!(!unverified);
        let range = range.expect("mapped angle range");
        assert!(range[0].abs() < 1e-6);
        assert!((range[1] - std::f64::consts::TAU).abs() < 1e-6);

        // Full turn with start/end terminators closing a displaced endpoint is accepted.
        let (range, unverified) = run(
            Some(circle_points(23, 0.005)),
            0.01,
            [0.0, std::f64::consts::TAU],
        )
        .unwrap_or_else(|_| panic!("full turn with terminator closure must be accepted"));
        assert!(!unverified);
        assert!(range.is_some());

        // Half turn on the same coarse chart is refused.
        assert!(
            run(
                Some(circle_points(23, 0.0)),
                0.01,
                [0.0, std::f64::consts::PI]
            )
            .is_err(),
            "partial trim over a closed intersection curve must be refused"
        );

        // Missing chart keeps the full-turn edge as unverified rather than dropping the face.
        let (range, unverified) = run(None, 0.01, [0.0, std::f64::consts::TAU])
            .unwrap_or_else(|_| panic!("missing chart must not drop the edge"));
        assert!(range.is_none());
        assert!(unverified);
    }

    #[test]
    fn finish_stream_carriers_clears_off_contract_support_pcurve_and_reports_loss() {
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::intersection_curves::{
            IntcurveSupportContext, IntcurveSupportSide,
        };
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
        use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
        use cadmpeg_ir::geometry::{
            ProceduralCurve, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
        use cadmpeg_ir::math::{Point2, Vector3};

        let plane = |key: &str, normal: Vector3, u_axis: Vector3| {
            Surface::new(
                SurfaceId::mint(format!("solidedge:s0:surface#{key}")).unwrap(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), normal, u_axis).unwrap(),
                )),
            )
        };
        let floor = plane(
            "floor",
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let wall = plane(
            "wall",
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        );
        let line = |from: Point2, to: Point2| PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![from, to],
                None,
                false,
            )
            .unwrap(),
        };
        let side = |surface: &Surface, pcurve: PcurveGeometry| IntcurveSupportSide {
            surface: Some(surface.id.clone()),
            pcurve: Some(pcurve.into()),
            ..IntcurveSupportSide::new()
        };
        let context = IntcurveSupportContext::try_new(
            [
                side(&floor, line(Point2::new(0.0, 0.0), Point2::new(0.0, 10.0))),
                side(&wall, line(Point2::new(5.0, 5.0), Point2::new(10.0, 5.0))),
            ],
            [0.0, 1.0],
            [Vec::new(), Vec::new(), Vec::new()],
        )
        .unwrap();
        let construction = ProceduralCurveId::mint("solidedge:s0:curve#meet").unwrap();
        let mut ir = CadIr::empty();
        ir.geometry.surfaces = vec![floor, wall];
        ir.geometry.procedural_curves.push(ProceduralCurve::new(
            construction.clone(),
            ProceduralCurveDefinition::Intersection {
                context,
                asm: None,
                cache: None,
            },
        ));
        ir.geometry.curves.push(Curve::new(
            CurveId::mint("solidedge:s0:curve#meet-curve").unwrap(),
            CurveGeometry::Procedural {
                construction,
                cache: Some(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::from_lanes(
                        1,
                        vec![0.0, 0.0, 1.0, 1.0],
                        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                        None,
                        false,
                    )
                    .unwrap(),
                )),
            },
        ));
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let losses = super::finish_stream_carriers(&ctx, &mut ir, 0).unwrap();
        let ProceduralCurveDefinition::Intersection { context, .. } =
            ir.geometry.procedural_curves[0].definition()
        else {
            panic!("intersection construction");
        };
        assert!(context.sides()[0].pcurve.is_some());
        assert!(context.sides()[1].pcurve.is_none());
        assert!(losses
            .iter()
            .any(|loss| loss.code == SolidEdgeLossCode::EdgePcurveUnattached.note("").code));
    }

    #[test]
    fn read_loop_recovers_backward_ring_and_rejects_mismatched_loop() {
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let make = |forward10: u16, bad_loop: bool, other10: u16, vertex10: u16| {
            let mut b = XtNodes::new();
            b.line(20, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
                .line(21, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
                .point(30, [0.0, 0.0, 0.0])
                .point(31, [1.0, 0.0, 0.0])
                .vertex(32, 10, 30)
                .vertex(33, 11, 31)
                .edge(14, 10, 20)
                .edge(15, 11, 21)
                .loop_(5, 10, 4, 1)
                .fin(
                    10,
                    if bad_loop { 99 } else { 5 },
                    forward10,
                    11,
                    vertex10,
                    other10,
                    14,
                    true,
                )
                .fin(11, 5, 10, 10, 32, 1, 15, true);
            let bytes = crate::test_support::carrier_partition(b.stream_body());
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let nodes: Nodes<'_> = records.nodes().map(|n| (n.index(), n)).collect();
            let mut edges = super::EdgeReads::new();
            super::read_loop(&nodes, &mut edges, 5)
        };
        let (recovered, from_backward) = match make(99, false, 1, 33) {
            Ok(recovered) => recovered,
            Err(unread) => panic!("backward ring recovers broken forward: {}", unread.reason),
        };
        assert!(from_backward, "expected backward-ring recovery flag");
        let super::LoopShape::Ring(ring) = recovered else {
            panic!("expected ring");
        };
        assert_eq!(ring.iter().map(|f| f.fin).collect::<Vec<_>>(), vec![10, 11]);
        let Err(err) = make(11, true, 1, 33) else {
            panic!("expected mismatched FIN.loop to be rejected");
        };
        assert!(
            err.reason.contains("loop"),
            "unexpected rejection reason: {}",
            err.reason
        );
        let Err(dangling) = make(11, false, 99, 33) else {
            panic!("expected dangling fin.other to be rejected");
        };
        assert!(
            dangling.reason.contains("radial partner"),
            "unexpected dangling partner reason: {}",
            dangling.reason
        );
        assert!(
            make(99, false, 1, 99).is_err(),
            "expected unresolved vertex in backward_fin_ring to be rejected"
        );
    }

    #[test]
    fn orphan_face_and_multi_loop_recovery_and_shell_splitting() {
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let mut b = XtNodes::new();
        b.body(2, 3, 3, 1)
            .shell(3, 2, 1, 4)
            .plane(20, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(21, [0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .circle(22, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
            .circle(23, [0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
            .edge(14, 10, 22)
            .edge(15, 11, 23)
            .loop_(5, 10, 4, 6)
            .loop_(6, 99, 4, 1)
            .fin(10, 5, 10, 10, 1, 1, 14, true)
            .fin(11, 7, 11, 11, 1, 1, 15, true)
            .loop_(7, 11, 8, 1)
            .face(4, 3, 5, 20, true, (1, 1), 1)
            .face(8, 3, 7, 21, true, (1, 1), 1);
        let bytes = crate::test_support::carrier_partition(b.stream_body());
        let (ir, _) = crate::test_support::project_partition(&bytes);
        assert_eq!(ir.geometry.faces.len(), 2);
        let face4 = ir
            .geometry
            .faces
            .iter()
            .find(|f| f.id == super::face_id(0, 4))
            .expect("face 4");
        assert!(matches!(
            face4.loops,
            cadmpeg_ir::topology::FaceLoops::PartialUnspecified { ref loops } if loops.len() == 1
        ));
        assert!(ir
            .geometry
            .faces
            .iter()
            .any(|f| f.id == super::face_id(0, 8)));

        let mut split = XtNodes::new();
        split
            .body(2, 3, 3, 1)
            .shell(3, 2, 1, 4)
            .plane(20, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .plane(21, [0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .circle(22, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
            .circle(23, [0.0, 0.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
            .edge(14, 10, 22)
            .edge(15, 11, 23)
            .loop_(5, 10, 4, 1)
            .loop_(7, 11, 8, 1)
            .fin(10, 5, 10, 10, 1, 1, 14, true)
            .fin(11, 7, 11, 11, 1, 1, 15, true)
            .face(4, 3, 5, 20, true, (8, 1), 1)
            .face(8, 3, 7, 21, true, (1, 4), 1);
        let bytes = crate::test_support::carrier_partition(split.stream_body());
        let (ir, _) = crate::test_support::project_partition(&bytes);
        assert_eq!(ir.geometry.shells.len(), 2);
    }

    #[test]
    fn attach_fin_pcurves_sets_use_curve_and_reports_unresolved_use_curve() {
        use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;
        let mut b = XtNodes::new();
        b.body(2, 3, 3, 1)
            .shell(3, 2, 1, 4)
            .plane(20, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
            .circle(22, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 1.0)
            .line(23, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
            .trimmed_curve(24, 23, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], [0.0, 1.0])
            .trimmed_curve(25, 99, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], [0.0, 1.0])
            .edge(14, 10, 22)
            .edge(15, 11, 22)
            .loop_(5, 10, 4, 1)
            .fin(10, 5, 11, 11, 1, 1, 14, true)
            .fin(11, 5, 10, 10, 1, 1, 15, true)
            .face(4, 3, 5, 20, true, (1, 1), 1);
        let mut bytes = crate::test_support::carrier_partition(b.stream_body());
        let (f10_curve, f11_curve) = {
            let records = PrimaryRecords::read(&bytes).unwrap().unwrap();
            let f10 = records.nodes().find(|n| n.index() == 10).unwrap();
            let f11 = records.nodes().find(|n| n.index() == 11).unwrap();
            (
                f10.field_range("curve").unwrap(),
                f11.field_range("curve").unwrap(),
            )
        };
        bytes[f10_curve].copy_from_slice(&24_u16.to_be_bytes());
        bytes[f11_curve].copy_from_slice(&25_u16.to_be_bytes());
        let (ir, losses) = crate::test_support::project_partition(&bytes);
        let c10 = ir
            .geometry
            .coedges
            .iter()
            .find(|c| c.id == super::coedge_id(0, 10))
            .expect("coedge 10");
        let use_curve = c10.use_curve.as_ref().expect("use_curve attached");
        assert_eq!(use_curve.curve, super::curve_id(0, 23));
        assert_eq!(use_curve.parameter_range.endpoints(), [0.0, 1.0]);
        let c11 = ir
            .geometry
            .coedges
            .iter()
            .find(|c| c.id == super::coedge_id(0, 11))
            .expect("coedge 11");
        assert!(c11.use_curve.is_none());
        let unresolved = SolidEdgeLossCode::CurveUnresolved.note("").code;
        assert!(
            losses.iter().any(|loss| loss.code == unresolved),
            "expected curve.unresolved loss, got {losses:?}"
        );
    }
}
