// SPDX-License-Identifier: Apache-2.0
//! Wire bodies, wireframe edges, and free vertices of a transmit stream.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, PointId, RegionId, ShellId, VertexId};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;

use super::extras::{PrimaryExtras, PrimaryWireShell};
use crate::xt::driver::MISSING_TOLERANCE;
use crate::xt::graph::ParsedStreams;
use crate::xt::identity::{XtAnnotationSite, XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use crate::xt::issue::XtLoss;
use crate::xt::node_kind::NodeKind;
use crate::xt::policy::EmittedProjectionHost;
use crate::xt::project::{
    bound_trim_range, closed_edge_curve_point, curve_sense, ends_along_curve,
    ordered_curve_candidates, ordered_point_candidates, ring_bcurve_domain,
    synthesize_closed_edge_vertex, traverses_closed_curve_once, ClosedEdge, CurvePointCache,
};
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

/// The vertices of one wireframe edge.
pub(crate) enum WireEnds {
    /// The stored start and end vertices along the curve.
    Stored([WireVertexFact; 2]),
    /// No stored vertex: the edge is a whole closed curve that starts here.
    Ring(FinitePoint3),
}

/// One resolved wireframe edge.
pub(crate) struct WireEdgeFact {
    /// Edge identity.
    pub(crate) edge: EdgeId,
    /// Stream-local EDGE identity.
    pub(crate) edge_xmt: u32,
    /// Emitted curve carrier of the edge and, on a ring edge, its range.
    pub(crate) carrier: EdgeCarrier,
    /// Vertices of the edge.
    pub(crate) ends: WireEnds,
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

/// The curves a wireframe edge can name.
#[derive(Default)]
struct WireCurves {
    /// The curve carrier of each emitted curve record.
    carriers: BTreeMap<u32, (CurveId, CurveGeometry)>,
    /// Curve records outside the graph whose sense is negative.
    reversed: BTreeSet<u32>,
    /// The basis curve and the limits of each `TRIMMED_CURVE`.
    trims: BTreeMap<u32, (u32, [f64; 2])>,
}

impl WireCurves {
    /// The carrier that curve record `xmt` leads to, and the limits of the
    /// first `TRIMMED_CURVE` on the way.
    fn carrier(&self, mut xmt: u32) -> Option<(&CurveId, &CurveGeometry, Option<[f64; 2]>)> {
        let mut limits = None;
        let mut seen = BTreeSet::new();
        while seen.insert(xmt) {
            if let Some((curve, geometry)) = self.carriers.get(&xmt) {
                return Some((curve, geometry, limits));
            }
            let (basis, trim) = self.trims.get(&xmt)?;
            limits = limits.or(Some(*trim));
            xmt = *basis;
        }
        None
    }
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
    ctx: &DecodeContext<'_>,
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
    let mut curves = WireCurves {
        trims: stream
            .trimmed_curves
            .iter()
            .map(|trim| (trim.xmt, (trim.state.basis(), trim.state.parameters())))
            .collect(),
        ..WireCurves::default()
    };
    for (ci, (geometry, node)) in ordered_curve_candidates(graph).into_iter().enumerate() {
        let id: CurveId = scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::Curve),
            profiles.identity.carrier_key(ci, Some(node.xmt())),
        )?;
        curves.carriers.insert(node.xmt(), (id, geometry));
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
                .is_some_and(|curve| curves.carrier(curve).is_none())
        });
    if needs_nurbs {
        let nurbs = parsed.parse_nurbs(index, layout);
        for (ci, curve) in nurbs.curves.into_iter().enumerate() {
            let Some(node) = graph.at_pos(curve.pos) else {
                continue;
            };
            let id: CurveId = scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::NurbsCurve),
                profiles.identity.carrier_key(ci, Some(node.xmt())),
            )?;
            curves.carriers.insert(node.xmt(), (id, curve.geometry));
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
            if polyline.reversed {
                curves.reversed.insert(polyline.xmt);
            }
            let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline.geometry));
            curves
                .carriers
                .entry(polyline.xmt)
                .or_insert((id, geometry));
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
                match resolve_wire_edge(
                    ctx,
                    graph,
                    &scope,
                    profiles,
                    (&points, &curves),
                    *edge_xmt,
                )? {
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

/// Resolves one wireframe edge, its curve and its vertices.
///
/// # Errors
///
/// Returns [`CodecError`] when a limit stops the evaluation of a ring edge's
/// curve.
fn resolve_wire_edge(
    ctx: &DecodeContext<'_>,
    graph: &Graph,
    scope: &XtIdScope,
    profiles: XtProfiles<'_>,
    (points, curves): (&BTreeMap<u32, (PointId, FinitePoint3)>, &WireCurves),
    edge_xmt: u32,
) -> Result<Option<WireEdgeFact>, CodecError> {
    let Some(node) = graph.get(NodeKind::Edge, edge_xmt) else {
        return Ok(None);
    };
    let Some(fields) = node.edge_fields() else {
        return Ok(None);
    };
    let Some(fin_xmt) = fields.fin.map(u32::from) else {
        return Ok(None);
    };
    let curve_xmt = fields.curve.map(u32::from).filter(|xmt| *xmt > 1);
    let curve = curve_xmt.and_then(|xmt| curves.carrier(xmt));
    let resolved = if graph.closed_null_fin_edge(fin_xmt) {
        match curve {
            Some((curve, geometry, limits)) => whole_curve(ctx, curve, geometry, limits)?
                .map(|(carrier, start)| (carrier, WireEnds::Ring(start))),
            None => None,
        }
    } else {
        let sense = curve_xmt.and_then(|xmt| curve_sense(graph, &curves.reversed, xmt));
        stored_wire_ends(graph, scope, profiles, points, fin_xmt, sense).map(|ends| {
            let curve = curve.map(|(curve, _, _)| curve.clone());
            (EdgeCarrier::unbounded(curve), WireEnds::Stored(ends))
        })
    };
    let Some((carrier, ends)) = resolved else {
        return Ok(None);
    };
    Ok(Some(WireEdgeFact {
        edge: scope.id_from_display_kind(profiles.identity.kind(XtIdentityKind::Edge), edge_xmt)?,
        edge_xmt,
        carrier,
        ends,
        tolerance: tolerance_millimetres(fields.tolerance()),
        offset: node.pos(),
    }))
}

/// The carrier of a ring edge that is the whole of `curve`, and the start of
/// that curve (`parasolid.md` §5.3). `limits` are those of a `TRIMMED_CURVE`
/// on `curve`. `None` for a curve that does not close, or for limits that do
/// not run through it once.
///
/// # Errors
///
/// Returns [`CodecError`] when a limit stops the evaluation of the curve.
fn whole_curve(
    ctx: &DecodeContext<'_>,
    curve: &CurveId,
    geometry: &CurveGeometry,
    limits: Option<[f64; 2]>,
) -> Result<Option<(EdgeCarrier, FinitePoint3)>, CodecError> {
    let range = match (geometry.solved(), limits) {
        (Some(solved), Some(limits)) => {
            let once = bound_trim_range(geometry, limits)
                .filter(|range| traverses_closed_curve_once(solved, *range) == Some(true));
            match once {
                Some([first, last]) => Some([first.min(last), first.max(last)]),
                None => return Ok(None),
            }
        }
        (
            Some(conic @ (SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_))),
            None,
        ) => conic
            .closed_traversal_range()
            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints),
        (Some(SolvedCurveGeometry::Nurbs(_)), None) => ring_bcurve_domain(geometry),
        (Some(SolvedCurveGeometry::Polyline(_)), None) => None,
        _ => return Ok(None),
    };
    let start =
        closed_edge_curve_point(curve, geometry, range, &mut CurvePointCache::default(), ctx)?;
    let carrier = EdgeCarrier::new(Some(curve.clone()), range).map_err(CodecError::malformed)?;
    Ok(start.map(|start| (carrier, start)))
}

/// Resolves the stored vertices that the EDGE of FIN `fin_xmt` runs between
/// along its curve of sense `sense`.
fn stored_wire_ends(
    graph: &Graph,
    scope: &XtIdScope,
    profiles: XtProfiles<'_>,
    points: &BTreeMap<u32, (PointId, FinitePoint3)>,
    fin_xmt: u32,
    sense: Option<cadmpeg_ir::topology::Sense>,
) -> Option<[WireVertexFact; 2]> {
    let fin = graph.get(NodeKind::Fin, fin_xmt)?.fin_fields()?;
    let partner = graph
        .get_target(NodeKind::Fin, fin.opening_fin())
        .or_else(|| graph.get_target(NodeKind::Fin, fin.backward))?
        .fin_fields()?;
    let [start, end] =
        ends_along_curve(fin.sense, sense, fin.vertex?, partner.vertex?).map(u32::from);
    Some([
        resolve_wire_vertex(graph, scope, profiles, points, start)?,
        resolve_wire_vertex(graph, scope, profiles, points, end)?,
    ])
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

/// Adds one wire vertex and its position carrier, each unless its identity
/// already exists.
fn attach_wire_vertex(
    ir: &mut CadIr,
    annotations: &mut cadmpeg_ir::AnnotationBuilder,
    profiles: XtProfiles<'_>,
    stream: &StreamHandle,
    (points, vertices): (&mut HashSet<PointId>, &mut HashSet<VertexId>),
    fact: &WireVertexFact,
) {
    if points.insert(fact.point.clone()) {
        ir.geometry
            .points
            .push(Point::new(fact.point.clone(), fact.position, None));
    }
    if vertices.insert(fact.vertex.clone()) {
        ir.geometry.vertices.push(Vertex {
            id: fact.vertex.clone(),
            point: fact.point.clone(),
            tolerance: fact.tolerance.and_then(PositiveLength::new),
        });
        annotations.note(
            &fact.vertex,
            stream,
            cadmpeg_core::decode::u64_from_index(fact.offset),
            Some(profiles.annotation.label(XtAnnotationSite::Vertex)),
        );
    }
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
    (profiles, projection): (XtProfiles<'_>, &dyn EmittedProjectionHost),
    wires: &[(StreamHandle, StreamWire)],
) -> Result<Vec<XtLoss>, CodecError> {
    let mut losses = Vec::new();
    if wires.is_empty() {
        return Ok(losses);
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
    let mut edges: HashSet<EdgeId> = ir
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
                    if !edges.insert(edge.edge.clone()) {
                        continue;
                    }
                    let tolerance = edge.tolerance.and_then(PositiveLength::new);
                    let ends = match &edge.ends {
                        WireEnds::Stored(ends) => {
                            for end in ends {
                                attach_wire_vertex(
                                    ir,
                                    annotations,
                                    profiles,
                                    stream,
                                    (&mut points, &mut vertices),
                                    end,
                                );
                            }
                            let [start, end] = ends;
                            EdgeEnds::new(start.vertex.clone(), end.vertex.clone())
                        }
                        WireEnds::Ring(start) => {
                            let vertex = synthesize_closed_edge_vertex(
                                ir,
                                annotations,
                                &ClosedEdge {
                                    scope: &scope,
                                    profiles,
                                    projection,
                                    edge: (edge.edge_xmt, edge.offset),
                                    position: *start,
                                    source_stream: stream,
                                    tolerance,
                                },
                            )?;
                            EdgeEnds::new(vertex.clone(), vertex)
                        }
                    };
                    ir.geometry.edges.push(Edge {
                        id: edge.edge.clone(),
                        carrier: edge.carrier.clone(),
                        ends: Some(ends),
                        tolerance,
                    });
                    annotations.note(
                        &edge.edge,
                        stream,
                        cadmpeg_core::decode::u64_from_index(edge.offset),
                        Some(profiles.annotation.label(XtAnnotationSite::Edge)),
                    );
                    if matches!(edge.carrier, EdgeCarrier::Bounded(..)) {
                        annotations.derived(&edge.edge, "carrier.param_range")?;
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
                    attach_wire_vertex(
                        ir,
                        annotations,
                        profiles,
                        stream,
                        (&mut points, &mut vertices),
                        vertex,
                    );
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

#[cfg(test)]
mod tests;
