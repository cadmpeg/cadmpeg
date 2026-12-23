// SPDX-License-Identifier: Apache-2.0
//! Wire bodies, wireframe edges, and free vertices of a transmit stream.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, PointId, RegionId, ShellId, VertexId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{Body, BodyKind, Edge, EdgeCarrier, Point, Region, Shell, Vertex};
use cadmpeg_ir::units::FinitePoint3;

use super::extras::{PrimaryExtras, PrimaryWireShell};
use crate::xt::driver::MISSING_TOLERANCE;
use crate::xt::graph::ParsedStreams;
use crate::xt::identity::{XtAnnotationSite, XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use crate::xt::issue::XtLoss;
use crate::xt::node_kind::NodeKind;
use crate::xt::project::{ordered_curve_candidates, ordered_point_candidates};
use crate::xt::record::FixedLayout;
use crate::xt::topology::{Graph, Node};

/// One resolved wire vertex of a transferable wireframe edge.
pub(crate) struct WireVertexFact {
    /// Vertex identity.
    pub(crate) vertex: VertexId,
    /// Position carrier identity.
    pub(crate) point: PointId,
    /// Model-space position in millimetres.
    pub(crate) position: FinitePoint3,
    /// Geometric tolerance in millimetres.
    pub(crate) tolerance: Option<f64>,
    /// Source offset of the VERTEX record.
    pub(crate) offset: usize,
}

/// One resolved wireframe edge.
pub(crate) struct WireEdgeFact {
    /// Edge identity.
    pub(crate) edge: EdgeId,
    /// Resolved curve carrier, when one was emitted for the edge.
    pub(crate) curve: Option<CurveId>,
    /// Start vertex.
    pub(crate) start: WireVertexFact,
    /// End vertex.
    pub(crate) end: WireVertexFact,
    /// Geometric tolerance in millimetres.
    pub(crate) tolerance: Option<f64>,
    /// Source offset of the EDGE record.
    pub(crate) offset: usize,
}

/// One resolved wire shell.
pub(crate) struct WireShellFact {
    /// Shell identity.
    pub(crate) shell: ShellId,
    /// Stream-local shell identity.
    pub(crate) shell_xmt: u32,
    /// Owning region identity.
    pub(crate) region: Option<RegionId>,
    /// Source offset of the SHELL record.
    pub(crate) offset: usize,
    /// Transferable wireframe edges.
    pub(crate) edges: Vec<WireEdgeFact>,
    /// Transferable free vertices.
    pub(crate) vertices: Vec<WireVertexFact>,
}

/// One resolved wire body.
pub(crate) struct WireBodyFact {
    /// Body identity.
    pub(crate) body: BodyId,
    /// Source offset of the BODY record.
    pub(crate) offset: usize,
    /// Transferable wire shells.
    pub(crate) shells: Vec<WireShellFact>,
}

/// The wire topology one transmit stream states.
pub(crate) struct StreamWire {
    /// Global ordinal of the stream.
    pub(crate) ordinal: usize,
    /// Bodies with at least one transferable wire shell.
    pub(crate) bodies: Vec<WireBodyFact>,
    /// Wire bodies with no transferable shell.
    pub(crate) dropped_bodies: usize,
    /// Wireframe edges with no resolvable endpoint or point.
    pub(crate) dropped_edges: usize,
    /// Free vertices with no resolvable point.
    pub(crate) dropped_vertices: usize,
}

/// Resolves the wire topology one transmit stream states.
pub(crate) fn stream_wire(
    parsed: &ParsedStreams<'_>,
    index: usize,
    ordinal: usize,
    extras: &PrimaryExtras,
    profiles: XtProfiles<'_>,
    layout: &dyn FixedLayout,
) -> Result<Option<StreamWire>, CodecError> {
    if extras.wire_shells.is_empty() && extras.wire_bodies.is_empty() {
        return Ok(None);
    }
    let stream = parsed.stream(index);
    let graph = &stream.graph;
    let scope = profiles.identity.scope(XtScopeRole::Stream(ordinal))?;
    let mut points = BTreeMap::new();
    for (pi, (position, node)) in ordered_point_candidates(graph).into_iter().enumerate() {
        let id: PointId = scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::PointCarrier),
            profiles.identity.carrier_key(pi, Some(node.xmt())),
        )?;
        points.insert(node.xmt(), (id, position));
    }
    let mut curves = BTreeMap::new();
    for (ci, (_geometry, node)) in ordered_curve_candidates(graph).into_iter().enumerate() {
        let id: CurveId = scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::Curve),
            profiles.identity.carrier_key(ci, Some(node.xmt())),
        )?;
        curves.insert(node.xmt(), id);
    }
    let needs_nurbs = extras
        .wire_shells
        .iter()
        .flat_map(|shell| shell.edges.iter())
        .any(|(_, edge_xmt)| {
            graph
                .get(NodeKind::Edge, *edge_xmt)
                .and_then(Node::edge_fields)
                .and_then(|fields| fields.curve.map(u32::from))
                .is_some_and(|curve| !curves.contains_key(&curve))
        });
    if needs_nurbs {
        let nurbs = parsed.parse_nurbs(index, layout);
        for (ci, curve) in nurbs.curves.iter().enumerate() {
            let Some(node) = graph.at_pos(curve.pos) else {
                continue;
            };
            let id: CurveId = scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::NurbsCurve),
                profiles.identity.carrier_key(ci, Some(node.xmt())),
            )?;
            curves.insert(node.xmt(), id);
        }
        for polyline in parsed
            .primary(index)
            .into_iter()
            .flat_map(|records| crate::xt::carrier::polyline::parse(records).curves)
        {
            let id: CurveId = scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::PolylineCurve),
                polyline.xmt,
            )?;
            curves.entry(polyline.xmt).or_insert(id);
        }
    }
    let mut shells_by_body: BTreeMap<u32, Vec<&PrimaryWireShell>> = BTreeMap::new();
    for shell in &extras.wire_shells {
        shells_by_body
            .entry(shell.body_xmt)
            .or_default()
            .push(shell);
    }
    let mut bodies = Vec::new();
    let mut dropped_edges = 0_usize;
    let mut dropped_vertices = 0_usize;
    for (body_xmt, shells) in &shells_by_body {
        let body: BodyId =
            scope.id_from_display_kind(profiles.identity.kind(XtIdentityKind::Body), *body_xmt)?;
        let offset = graph.get(NodeKind::Body, *body_xmt).map_or(0, Node::pos);
        let mut shell_facts = Vec::new();
        for shell in shells {
            let shell_id: ShellId = scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::Shell),
                shell.shell_xmt,
            )?;
            let region = shell
                .region_xmt
                .map(|region_xmt| {
                    scope.id_from_display_kind(
                        profiles.identity.kind(XtIdentityKind::Region),
                        region_xmt,
                    )
                })
                .transpose()?;
            let mut edges = Vec::new();
            for (_, edge_xmt) in &shell.edges {
                match resolve_wire_edge(graph, &scope, profiles, &points, &curves, *edge_xmt) {
                    Some(edge) => edges.push(edge),
                    None => dropped_edges += 1,
                }
            }
            let mut vertices = Vec::new();
            for vertex_xmt in &shell.vertices {
                match resolve_wire_vertex(graph, &scope, profiles, &points, *vertex_xmt) {
                    Some(vertex) => vertices.push(vertex),
                    None => dropped_vertices += 1,
                }
            }
            if edges.is_empty() && vertices.is_empty() {
                continue;
            }
            shell_facts.push(WireShellFact {
                shell: shell_id,
                shell_xmt: shell.shell_xmt,
                region,
                offset: shell.pos,
                edges,
                vertices,
            });
        }
        if shell_facts.is_empty() {
            continue;
        }
        bodies.push(WireBodyFact {
            body,
            offset,
            shells: shell_facts,
        });
    }
    let transferred: BTreeSet<u32> = shells_by_body.keys().copied().collect();
    let dropped_bodies = extras
        .wire_bodies
        .iter()
        .filter(|body| !transferred.contains(body))
        .count();
    if bodies.is_empty() && dropped_edges == 0 && dropped_bodies == 0 && dropped_vertices == 0 {
        return Ok(None);
    }
    Ok(Some(StreamWire {
        ordinal,
        bodies,
        dropped_bodies,
        dropped_edges,
        dropped_vertices,
    }))
}

/// Resolves one wireframe edge and its two endpoint vertices.
fn resolve_wire_edge(
    graph: &Graph,
    scope: &XtIdScope,
    profiles: XtProfiles<'_>,
    points: &BTreeMap<u32, (PointId, FinitePoint3)>,
    curves: &BTreeMap<u32, CurveId>,
    edge_xmt: u32,
) -> Option<WireEdgeFact> {
    let node = graph.get(NodeKind::Edge, edge_xmt)?;
    let fields = node.edge_fields()?;
    let fin_xmt = fields.fin.map(u32::from)?;
    let fin = graph.get(NodeKind::Fin, fin_xmt)?.fin_fields()?;
    let end_xmt = fin.vertex.map(u32::from)?;
    let partner = fin
        .other
        .and_then(|other| graph.get(NodeKind::Fin, u32::from(other)))
        .or_else(|| {
            fin.backward
                .and_then(|back| graph.get(NodeKind::Fin, u32::from(back)))
        })?;
    let start_xmt = partner.fin_fields()?.vertex.map(u32::from)?;
    let start = resolve_wire_vertex(graph, scope, profiles, points, start_xmt)?;
    let end = resolve_wire_vertex(graph, scope, profiles, points, end_xmt)?;
    let curve = fields
        .curve
        .map(u32::from)
        .and_then(|curve_xmt| curves.get(&curve_xmt).cloned());
    let edge: EdgeId = scope
        .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Edge), edge_xmt)
        .ok()?;
    Some(WireEdgeFact {
        edge,
        curve,
        start,
        end,
        tolerance: tolerance_millimetres(fields.tolerance()),
        offset: node.pos(),
    })
}

/// Resolves one wireframe-edge endpoint vertex and its position point.
fn resolve_wire_vertex(
    graph: &Graph,
    scope: &XtIdScope,
    profiles: XtProfiles<'_>,
    points: &BTreeMap<u32, (PointId, FinitePoint3)>,
    vertex_xmt: u32,
) -> Option<WireVertexFact> {
    let node = graph.get(NodeKind::Vertex, vertex_xmt)?;
    let fields = node.vertex_fields()?;
    let point_xmt = fields.point.map(u32::from)?;
    let (point, position) = points.get(&point_xmt)?.clone();
    let vertex: VertexId = scope
        .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Vertex), vertex_xmt)
        .ok()?;
    Some(WireVertexFact {
        vertex,
        point,
        position,
        tolerance: tolerance_millimetres(fields.tolerance()),
        offset: node.pos(),
    })
}

/// Adds one wire vertex position carrier unless the identity already exists.
fn ensure_wire_point(ir: &mut CadIr, known: &mut HashSet<PointId>, fact: &WireVertexFact) {
    if !known.insert(fact.point.clone()) {
        return;
    }
    ir.geometry
        .points
        .push(Point::new(fact.point.clone(), fact.position, None));
}

/// Adds one wire vertex unless the identity already exists.
fn ensure_wire_vertex(
    ir: &mut CadIr,
    known: &mut HashSet<VertexId>,
    fact: &WireVertexFact,
) -> bool {
    if !known.insert(fact.vertex.clone()) {
        return false;
    }
    ir.geometry.vertices.push(Vertex {
        id: fact.vertex.clone(),
        point: fact.point.clone(),
        tolerance: fact.tolerance.and_then(PositiveLength::new),
    });
    true
}

/// Adds one wireframe edge unless the identity already exists.
fn ensure_wire_edge(
    ir: &mut CadIr,
    known: &mut HashSet<EdgeId>,
    fact: &WireEdgeFact,
) -> Result<bool, CodecError> {
    if !known.insert(fact.edge.clone()) {
        return Ok(false);
    }
    let carrier = EdgeCarrier::new(fact.curve.clone(), None)
        .map_err(|message| CodecError::malformed(format!("XT wire edge carrier: {message}")))?;
    ir.geometry.edges.push(Edge {
        id: fact.edge.clone(),
        carrier,
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            fact.start.vertex.clone(),
            fact.end.vertex.clone(),
        )),
        tolerance: fact.tolerance.and_then(PositiveLength::new),
    });
    Ok(true)
}

/// One Parasolid tolerance in model millimetres, or none when it is absent.
fn tolerance_millimetres(tolerance: f64) -> Option<f64> {
    (tolerance.is_finite() && tolerance > 0.0 && tolerance != MISSING_TOLERANCE)
        .then_some(tolerance * 1000.0)
}

/// Emits the wire topology of every decoded stream.
///
/// Each wire carries the stream handle its annotations name. A stream that
/// drops wire material yields one [`XtLoss::WireTopologyNotTransferred`].
pub(crate) fn attach_wire_topology(
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::AnnotationBuilder,
    profiles: XtProfiles<'_>,
    wires: &[(StreamHandle, StreamWire)],
) -> Result<Vec<XtLoss>, CodecError> {
    let mut losses = Vec::new();
    if wires.iter().all(|(_, wire)| wire.bodies.is_empty()) {
        return Ok(Vec::new());
    }
    let mut points = ir
        .geometry
        .points
        .iter()
        .map(|item| item.id.clone())
        .collect();
    let mut vertices = ir
        .geometry
        .vertices
        .iter()
        .map(|item| item.id.clone())
        .collect();
    let mut edges = ir
        .geometry
        .edges
        .iter()
        .map(|item| item.id.clone())
        .collect();
    let mut body_slots: std::collections::HashMap<_, _> = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .rev()
        .map(|(i, r)| (r.id.clone(), i))
        .collect();
    let mut region_slots: std::collections::HashMap<_, _> = ir
        .geometry
        .regions
        .iter()
        .enumerate()
        .rev()
        .map(|(i, r)| (r.id.clone(), i))
        .collect();
    let mut shell_slots: std::collections::HashMap<_, _> = ir
        .geometry
        .shells
        .iter()
        .enumerate()
        .rev()
        .map(|(i, r)| (r.id.clone(), i))
        .collect();
    for (stream, wire) in wires {
        let scope = profiles.identity.scope(XtScopeRole::Stream(wire.ordinal))?;
        for body_fact in &wire.bodies {
            let existing = body_slots.get(&body_fact.body).copied();
            let mut regions = BTreeMap::<RegionId, Vec<ShellId>>::new();
            for shell_fact in &body_fact.shells {
                for edge in &shell_fact.edges {
                    ensure_wire_point(ir, &mut points, &edge.start);
                    ensure_wire_point(ir, &mut points, &edge.end);
                    if ensure_wire_vertex(ir, &mut vertices, &edge.start) {
                        annotations.note(
                            &edge.start.vertex,
                            stream,
                            cadmpeg_core::decode::u64_from_index(edge.start.offset),
                            Some(profiles.annotation.label(XtAnnotationSite::Vertex)),
                        );
                    }
                    if ensure_wire_vertex(ir, &mut vertices, &edge.end) {
                        annotations.note(
                            &edge.end.vertex,
                            stream,
                            cadmpeg_core::decode::u64_from_index(edge.end.offset),
                            Some(profiles.annotation.label(XtAnnotationSite::Vertex)),
                        );
                    }
                    if ensure_wire_edge(ir, &mut edges, edge)? {
                        annotations.note(
                            &edge.edge,
                            stream,
                            cadmpeg_core::decode::u64_from_index(edge.offset),
                            Some(profiles.annotation.label(XtAnnotationSite::Edge)),
                        );
                    }
                }
                let region = match shell_fact.region.clone() {
                    Some(region)
                        if region_slots
                            .get(&region)
                            .is_some_and(|&i| ir.geometry.regions[i].body == body_fact.body) =>
                    {
                        region
                    }
                    Some(region) if !region_slots.contains_key(&region) => {
                        region_slots.insert(region.clone(), ir.geometry.regions.len());
                        ir.geometry.regions.push(Region::new(
                            region.clone(),
                            body_fact.body.clone(),
                            Vec::new(),
                        ));
                        region
                    }
                    _ => {
                        let region: RegionId = scope.id_from_display_kind(
                            profiles.identity.kind(XtIdentityKind::Region),
                            format_args!("wire-shell-{}", shell_fact.shell_xmt),
                        )?;
                        if !region_slots.contains_key(&region) {
                            region_slots.insert(region.clone(), ir.geometry.regions.len());
                            ir.geometry.regions.push(Region::new(
                                region.clone(),
                                body_fact.body.clone(),
                                Vec::new(),
                            ));
                        }
                        region
                    }
                };
                let wire_edges: Vec<EdgeId> = shell_fact
                    .edges
                    .iter()
                    .map(|edge| edge.edge.clone())
                    .collect();
                let mut wire_vertices = Vec::new();
                for vertex in &shell_fact.vertices {
                    ensure_wire_point(ir, &mut points, vertex);
                    if ensure_wire_vertex(ir, &mut vertices, vertex) {
                        annotations.note(
                            &vertex.vertex,
                            stream,
                            cadmpeg_core::decode::u64_from_index(vertex.offset),
                            Some(profiles.annotation.label(XtAnnotationSite::Vertex)),
                        );
                    }
                    wire_vertices.push(vertex.vertex.clone());
                }
                if let Some(index) = shell_slots.get(&shell_fact.shell).copied() {
                    let shell = &mut ir.geometry.shells[index];
                    shell.region = region.clone();
                    let mut known: std::collections::HashSet<_> =
                        shell.wire_edges().cloned().collect();
                    for edge in wire_edges {
                        if known.insert(edge.clone()) {
                            shell.add_wire_edge(edge);
                        }
                    }
                    let mut known: std::collections::HashSet<_> =
                        shell.free_vertices().cloned().collect();
                    for vertex in wire_vertices {
                        if known.insert(vertex.clone()) {
                            shell.add_free_vertex(vertex);
                        }
                    }
                } else {
                    if wire_edges.is_empty() && wire_vertices.is_empty() {
                        return Err(CodecError::malformed(
                            "XT wire shell: body selection set must not be empty",
                        ));
                    }
                    shell_slots.insert(shell_fact.shell.clone(), ir.geometry.shells.len());
                    ir.geometry.shells.push(Shell::with_members(
                        shell_fact.shell.clone(),
                        region.clone(),
                        wire_edges,
                        wire_vertices,
                    ));
                    annotations.note(
                        &shell_fact.shell,
                        stream,
                        cadmpeg_core::decode::u64_from_index(shell_fact.offset),
                        Some(profiles.annotation.label(XtAnnotationSite::Shell)),
                    );
                }
                regions
                    .entry(region)
                    .or_default()
                    .push(shell_fact.shell.clone());
            }
            if let Some(index) = existing {
                let body = &mut ir.geometry.bodies[index];
                if body.kind != BodyKind::Wire {
                    body.kind = BodyKind::General;
                }
            } else {
                body_slots.insert(body_fact.body.clone(), ir.geometry.bodies.len());
                ir.geometry.bodies.push(Body {
                    id: body_fact.body.clone(),
                    kind: BodyKind::Wire,
                    transform: None,
                    name: None,
                    color: None,
                    visible: None,
                    unstated: None,
                });
                annotations.note(
                    &body_fact.body,
                    stream,
                    cadmpeg_core::decode::u64_from_index(body_fact.offset),
                    Some(profiles.annotation.label(XtAnnotationSite::Body)),
                );
            }
            for (region, shells) in regions {
                if let Some(region) = region_slots
                    .get(&region)
                    .map(|&i| &mut ir.geometry.regions[i])
                {
                    let mut known: std::collections::HashSet<_> =
                        region.stated_shells().cloned().collect();
                    for shell in shells {
                        if known.insert(shell.clone()) {
                            region.push_shell(shell);
                        }
                    }
                }
            }
        }
        if wire.dropped_bodies != 0 || wire.dropped_edges != 0 || wire.dropped_vertices != 0 {
            losses.push(XtLoss::WireTopologyNotTransferred {
                stream: wire.ordinal,
                bodies: wire.dropped_bodies,
                edges: wire.dropped_edges,
                vertices: wire.dropped_vertices,
            });
        }
    }
    Ok(losses)
}
