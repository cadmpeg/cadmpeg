// SPDX-License-Identifier: Apache-2.0
//! Topology assembly from normalized PRC body input into CADIR arenas.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, LoopId, PointId, ShellId, SurfaceId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength};
use cadmpeg_ir::topology::edge_balance::Boundaries;
use cadmpeg_ir::topology::loop_order::loop_order;
use cadmpeg_ir::topology::radial_rings;
use cadmpeg_ir::topology::shell_components::{Join, ShellArenas};
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};

use super::bounds;
use super::curves::{carrier_is_reversed, carrier_range, conic_range, surface_curve, CurveLowerer};
use super::input::{BodyBuildContext, BodyInput, BodyLoss};
use super::lift::{self, pcurve_domain, Lifted, Support};
use super::math::{
    carrier_reverses_normal, carrier_uv_map, curve_copy_is_assumed, index_sum, scale_point3,
    surface_map_is_assumed, surface_side_is_assumed,
};
use super::surfaces::SurfaceLowerer;

/// Gap below which the ends of a wire curve are one point, when the context
/// states no tolerance.
const CLOSED_WIRE_GAP: f64 = 1.0e-6;

/// Lowers one normalized `BodyInput` into `topology`, returning the minted `BodyId` when non-empty.
pub(crate) fn assemble_body(
    ctx: &DecodeContext<'_>,
    build: &BodyBuildContext,
    mut input: BodyInput,
    topology: &mut Topology,
    losses: &mut Vec<BodyLoss>,
) -> Result<Option<BodyId>, CodecError> {
    let prefix = build.id_prefix();
    let s_idx = build.stream_index;
    let fs_idx = build.file_structure_index;
    let c_idx = build.context_index;
    let b_idx = build.body_index;
    let scale = build.coord_scale();
    if build.context_scale.is_finite() && build.context_scale < 0.0 {
        losses.push(BodyLoss::InvalidScale(format!(
            "{prefix}: negative context scale {}; using 1.0",
            build.context_scale
        )));
    } else if !build.context_scale.is_finite() {
        losses.push(BodyLoss::InvalidScale(format!(
            "{prefix}: non-finite context scale; using 1.0"
        )));
    }

    let mut local_surfaces = Vec::new();
    let mut local_proc_surfaces = Vec::new();
    let mut local_curves = Vec::new();
    let mut local_proc_curves = Vec::new();
    let mut local_pcurves = Vec::new();

    let surface_uv_maps: Vec<_> = (0..input.surfaces.len())
        .map(|index| carrier_uv_map(&input.surfaces, &input.curves, index, scale))
        .collect();
    // From here a face states its side against the normal of its carrier.
    for (fi, face) in input.faces.iter_mut().enumerate() {
        let Some(si) = face.surface else {
            continue;
        };
        match carrier_reverses_normal(&input.surfaces, &input.curves, si) {
            Some(reverses) => face.same_sense ^= reverses,
            None => losses.push(BodyLoss::OrientationUnstated(format!(
                "{prefix}: face #{fi} is ruled between curves that run opposite ways; the side of its normal is not known"
            ))),
        }
    }
    let rectangles = bounds::frame(&mut input, &surface_uv_maps);
    let unmapped: BTreeSet<usize> = input
        .faces
        .iter()
        .filter(|face| {
            face.loops
                .iter()
                .flat_map(|boundary| &boundary.coedges)
                .any(|coedge| coedge.pcurve.is_some())
        })
        .filter_map(|face| face.surface)
        .filter(|&si| matches!(surface_uv_maps.get(si), Some(None)))
        .collect();
    for si in unmapped {
        losses.push(BodyLoss::PcurveUnsupported(format!(
            "{prefix}: surface #{si} is ruled between curves of different parameters; its parameter curves are left out"
        )));
    }
    let mut surface_losses = Vec::new();
    let mut curve_losses = Vec::new();
    let mut surf_lowerer = SurfaceLowerer {
        stream_index: s_idx,
        fs_index: fs_idx,
        ctx_index: c_idx,
        body_index: b_idx,
        id_prefix: &prefix,
        scale,
        surfaces_in: &input.surfaces,
        surfaces_out: &mut local_surfaces,
        proc_surfaces_out: &mut local_proc_surfaces,
        surface_ids: input.surfaces.iter().map(|_| None).collect(),
        visiting: HashSet::new(),
        next_proc_idx: 0,
        losses: &mut surface_losses,
    };
    let mut curve_lowerer = CurveLowerer {
        stream_index: s_idx,
        fs_index: fs_idx,
        ctx_index: c_idx,
        body_index: b_idx,
        id_prefix: &prefix,
        scale,
        curves_in: &input.curves,
        pcurves_in: &input.pcurves,
        surfaces_resolved: &[],
        surface_uv_maps: &surface_uv_maps,
        curves_out: &mut local_curves,
        proc_curves_out: &mut local_proc_curves,
        pcurves_out: &mut local_pcurves,
        pcurve_at: HashMap::new(),
        curve_ids: input.curves.iter().map(|_| None).collect(),
        pcurve_ids: input.pcurves.iter().map(|_| None).collect(),
        visiting_curves: HashSet::new(),
        visiting_pcurves: HashSet::new(),
        next_proc_idx: 0,
        losses: &mut curve_losses,
    };

    // First pass: lower every face surface (and any curves its procedural definition needs).
    let mut face_surface_ids: Vec<Option<SurfaceId>> = Vec::with_capacity(input.faces.len());
    for (fi, face) in input.faces.iter().enumerate() {
        let Some(si) = face.surface else {
            losses.push(BodyLoss::FaceIncomplete(format!(
                "{prefix}: face #{fi} has no surface"
            )));
            face_surface_ids.push(None);
            continue;
        };
        let sid = surf_lowerer.lower_surface(ctx, si, &mut curve_lowerer, 0)?;
        face_surface_ids.push(sid);
    }

    // Re-snapshot resolved surface IDs so intersection/on-surface curves can reference them.
    let resolved_surfaces = surf_lowerer.surface_ids;
    curve_lowerer.surfaces_resolved = &resolved_surfaces;
    losses.append(&mut surface_losses);

    let surfaces_by_id: HashMap<&SurfaceId, &Surface> =
        local_surfaces.iter().map(|s| (&s.id, s)).collect();
    let procedural_by_id: HashMap<_, _> = local_proc_surfaces.iter().map(|p| (&p.id, p)).collect();
    // What parameter curves are evaluated on, for the surfaces that allow it.
    let support_of = |id: &SurfaceId| match &surfaces_by_id.get(id)?.geometry {
        SurfaceGeometry::Procedural { construction, .. } => {
            match procedural_by_id.get(construction).map(|p| p.definition()) {
                Some(jet @ ProceduralSurfaceDefinition::RollingBallJet(_)) => {
                    Some(Support::Jet(jet))
                }
                _ => None,
            }
        }
        geometry @ SurfaceGeometry::Solved(_) => Some(Support::Surface(geometry)),
    };

    // The surfaces of those rectangles that only their construction states are
    // evaluated through a model of the body's carriers.
    let constructions = rectangles
        .iter()
        .filter_map(|rectangle| resolved_surfaces.get(rectangle.surface)?.as_ref())
        .any(|id| support_of(id).is_none());
    let carriers = constructions.then(|| {
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.clone_from(&local_surfaces);
        ir.geometry
            .procedural_surfaces
            .clone_from(&local_proc_surfaces);
        ir.geometry.curves.clone_from(curve_lowerer.curves_out);
        ir.geometry
            .procedural_curves
            .clone_from(curve_lowerer.proc_curves_out);
        ir
    });
    let index = carriers.as_ref().map(ModelIndex::new_model_only);
    let boundary_support = |id| {
        support_of(id).or_else(|| {
            index.as_ref().map(|index| Support::Model {
                index,
                surface: SurfaceId::clone(id),
            })
        })
    };

    // Faces without loops take their boundary from their rectangle. The edges
    // from `stated_edges` on are the sides of those rectangles.
    let stated_edges = input.edges.len();
    let tolerance = build.tolerance_mm().unwrap_or(0.0);
    let mut closed_faces = HashSet::new();
    let mut thin_faces = HashSet::new();
    for rectangle in &rectangles {
        let support = resolved_surfaces
            .get(rectangle.surface)
            .and_then(Option::as_ref)
            .and_then(boundary_support);
        let map = surface_uv_maps.get(rectangle.surface).copied().flatten();
        let (Some(support), Some(map)) = (support, map) else {
            continue;
        };
        // A face states its own tolerance where its body is inexact.
        let face_tolerance = input
            .faces
            .get(rectangle.face)
            .and_then(|face| face.tolerance);
        let mut boundary = bounds::Boundary {
            vertices: &mut input.vertices,
            edges: &mut input.edges,
            faces: &mut input.faces,
        };
        let bound = bounds::bound(
            ctx,
            &mut boundary,
            rectangle,
            &support,
            map,
            scale,
            face_tolerance.map_or(tolerance, |stated| tolerance.max(stated * scale)),
        )?;
        match bound {
            bounds::Bound::Closed => {
                closed_faces.insert(rectangle.face);
            }
            bounds::Bound::Thin => {
                thin_faces.insert(rectangle.face);
            }
            bounds::Bound::Sides | bounds::Bound::Unknown => {}
        }
    }

    // Build points and vertices.
    let mut local_points = Vec::with_capacity(input.vertices.len());
    let mut local_vertices = Vec::with_capacity(input.vertices.len());
    let mut vertex_ids: Vec<Option<VertexId>> = Vec::with_capacity(input.vertices.len());
    let mut vertex_positions: Vec<Point3> = Vec::with_capacity(input.vertices.len());
    for (vi, v) in input.vertices.iter().enumerate() {
        let p = scale_point3(v.position, scale);
        if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
            losses.push(BodyLoss::TopologyMalformed(format!(
                "{prefix}: vertex #{vi} has non-finite coordinates"
            )));
            vertex_ids.push(None);
            vertex_positions.push(Point3::new(0.0, 0.0, 0.0));
            continue;
        }
        let pid = PointId::mint(format!("prc:model:point#{prefix}-{vi}"))
            .map_err(|e| CodecError::malformed(format_args!("prc point id: {e}")))?;
        let vid = crate::ids::vertex_id(s_idx, fs_idx, c_idx, b_idx, vi)?;
        let pos = Point3::new(p[0], p[1], p[2]);
        let Some(fpos) = FinitePoint3::new(pos) else {
            losses.push(BodyLoss::TopologyMalformed(format!(
                "{prefix}: vertex #{vi} has non-finite coordinates"
            )));
            vertex_ids.push(None);
            vertex_positions.push(Point3::new(0.0, 0.0, 0.0));
            continue;
        };
        local_points.push(Point::new(pid.clone(), fpos, None));
        let tol = v
            .tolerance
            .or(v.spread_tolerance)
            .map(|t| t * scale)
            .and_then(PositiveLength::new);
        local_vertices.push(Vertex {
            tolerance: tol,
            ..Vertex::new(vid.clone(), pid)
        });
        vertex_ids.push(Some(vid));
        vertex_positions.push(pos);
    }

    // Build shared topological edges.
    let mut local_edges = Vec::new();
    let mut edge_ids: Vec<Option<EdgeId>> = vec![None; input.edges.len()];
    let mut edge_ends_raw: Vec<Option<(usize, usize)>> = vec![None; input.edges.len()];
    let mut edge_vertexless: Vec<bool> = vec![false; input.edges.len()];
    let mut degenerate_edges: HashSet<EdgeId> = HashSet::new();
    let mut edge_reversed = vec![false; input.edges.len()];
    // The largest distance from each vertex to the end of a curve that meets it.
    let mut vertex_gaps = vec![0.0_f64; input.vertices.len()];
    let context_tolerance = build.tolerance_mm().unwrap_or(0.0);
    let gap_limit = (1000.0 * context_tolerance).max(1.0e-2);

    // The first use of each edge that states a parameter curve but no 3D curve.
    let mut lift_uses: Vec<Vec<(usize, &super::input::PcurveUseInput, bool)>> =
        vec![Vec::new(); input.edges.len()];
    for face in &input.faces {
        let Some(surface) = face.surface else {
            continue;
        };
        for coedge in face.loops.iter().flat_map(|lp| &lp.coedges) {
            let (Some(edge), Some(pcurve)) = (input.edges.get(coedge.edge_index), &coedge.pcurve)
            else {
                continue;
            };
            if edge.curve.is_none() {
                if let Some(uses) = lift_uses.get_mut(coedge.edge_index) {
                    // The parameter curve runs along the edge where it and the
                    // coedge agree with the loop, or both do not.
                    uses.push((surface, pcurve, pcurve.same_sense == coedge.same_sense));
                }
            }
        }
    }
    // An edge that no built face uses bounds nothing and is not lowered.
    let bounding: HashSet<usize> = input
        .faces
        .iter()
        .zip(&face_surface_ids)
        .filter(|(_, surface)| surface.is_some())
        .flat_map(|(face, _)| &face.loops)
        .flat_map(|boundary| &boundary.coedges)
        .map(|coedge| coedge.edge_index)
        .collect();
    for (ei, edge) in input.edges.iter().enumerate() {
        ctx.charge_entities(1, "prc brep edge")?;
        if !bounding.contains(&ei) {
            continue;
        }
        let stated = edge.curve.and_then(|ci| input.curves.get(ci));
        let mut curve_id = match edge.curve {
            Some(ci) => curve_lowerer.lower_curve(ctx, ci, 0)?,
            None => None,
        };
        let mut range = edge
            .curve
            .and_then(|ci| carrier_range(&input.curves, ci, edge.trim, scale));
        let mut reversed = edge
            .curve
            .is_some_and(|ci| carrier_is_reversed(&input.curves, ci));
        if edge.curve.is_none() {
            let uses = lift_uses.get(ei).map_or(&[][..], Vec::as_slice);
            let mut best: Option<(u8, Lifted, SurfaceId, PcurveGeometry, bool)> = None;
            for &(si, pc_use, along) in uses {
                let (Some(Some(sid)), Some(Some(map))) =
                    (resolved_surfaces.get(si), surface_uv_maps.get(si))
                else {
                    continue;
                };
                let Some(geometry) = curve_lowerer.pcurve_geometry(ctx, pc_use.pcurve, *map)?
                else {
                    continue;
                };
                let support = if ei < stated_edges {
                    support_of(sid)
                } else {
                    boundary_support(sid)
                };
                let (Some(surface), Some(support)) = (surfaces_by_id.get(sid), support) else {
                    continue;
                };
                let Some(lifted) = lift::lift(ctx, &support, &geometry)? else {
                    continue;
                };
                // A derived curve replaces the parameter curve only where its
                // ends are the vertices of the edge.
                let PcurveGeometry::Nurbs { nurbs } = &geometry else {
                    continue;
                };
                let Some(domain) = pcurve_domain(nurbs) else {
                    continue;
                };
                let Some(ends) = lift::end_points(ctx, &support, &geometry, domain)? else {
                    continue;
                };
                let vertices = [edge.start_vertex, edge.end_vertex]
                    .map(|v| v.and_then(|vi| vertex_positions.get(vi).copied()));
                if let [Some(a), Some(b)] = vertices {
                    let gap = |p: Point3, q: Point3| p.distance(q);
                    let along = gap(ends[0], a).max(gap(ends[1], b));
                    let against = gap(ends[0], b).max(gap(ends[1], a));
                    if along.min(against) > gap_limit {
                        continue;
                    }
                }
                let rank = match (&lifted, &surface.geometry) {
                    (Lifted::Solved { .. }, _) => 0,
                    (Lifted::OnSurface { .. }, SurfaceGeometry::Procedural { .. }) => 2,
                    _ => 1,
                };
                if best.as_ref().is_none_or(|(r, ..)| rank < *r) {
                    best = Some((rank, lifted, sid.clone(), geometry, along));
                }
                if rank == 0 {
                    break;
                }
            }
            match best {
                Some((_, Lifted::Solved { geometry, range: r }, _, _, along)) => {
                    curve_id = Some(curve_lowerer.push_derived(ei, geometry)?);
                    let ascending = r[0] <= r[1];
                    let sorted = if ascending { r } else { [r[1], r[0]] };
                    range = Some(sorted);
                    reversed = along != ascending;
                    if matches!(
                        curve_lowerer.curves_out.last().map(|c| &c.geometry),
                        Some(CurveGeometry::Solved(
                            SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)
                        ))
                    ) {
                        range = conic_range(sorted);
                    }
                }
                Some((_, Lifted::OnSurface { range: r }, sid, pcurve, along)) => {
                    if let Some(def) = surface_curve(sid, pcurve, r, None) {
                        curve_id = Some(curve_lowerer.push_derived_procedural(ei, def)?);
                        range = Some(r);
                        reversed = !along;
                    }
                }
                None if !uses.is_empty() => {
                    losses.push(BodyLoss::CurveUnsupported(format!(
                        "{prefix}: edge #{ei} states only parameter curves, and no face places them on its vertices"
                    )));
                }
                None => {}
            }
        }
        // A polyline through stored points can run against the vertex order
        // the edge states; the positions of the vertices decide.
        if let (Some(cid), Some([low, high]), Some(first), Some(last)) =
            (&curve_id, range, edge.start_vertex, edge.end_vertex)
        {
            let limit = gap_limit.max(edge.tolerance.map_or(0.0, |t| t * scale));
            if let Some(curve) = curve_lowerer.curves_out.iter().rfind(|c| &c.id == cid) {
                if let (Ok(p), Ok(q), Some(a), Some(b)) = (
                    curve_point(ctx, &curve.geometry, low),
                    curve_point(ctx, &curve.geometry, high),
                    vertex_positions.get(first),
                    vertex_positions.get(last),
                ) {
                    let meets = |a: &Point3, b: &Point3| {
                        p.get().distance(*a) <= limit && q.get().distance(*b) <= limit
                    };
                    let (as_read, swapped) = if reversed {
                        (meets(b, a), meets(a, b))
                    } else {
                        (meets(a, b), meets(b, a))
                    };
                    if !as_read && swapped {
                        reversed = !reversed;
                    }
                }
            }
        }
        let (start, end) = if reversed {
            (edge.end_vertex, edge.start_vertex)
        } else {
            (edge.start_vertex, edge.end_vertex)
        };
        edge_reversed[ei] = reversed;
        let sv = start
            .and_then(|vi| vertex_ids.get(vi))
            .and_then(Clone::clone);
        let ev = end.and_then(|vi| vertex_ids.get(vi)).and_then(Clone::clone);

        let eid = crate::ids::edge_id(s_idx, fs_idx, c_idx, b_idx, ei)?;
        let (carrier, ends) = match (sv, ev) {
            (None, None) if curve_id.is_some() => {
                edge_vertexless[ei] = true;
                (EdgeCarrier::unbounded(curve_id.clone()), None)
            }
            (sv, ev) => {
                let bounded = curve_id.as_ref().and(range);
                let carrier = EdgeCarrier::new(curve_id.clone(), bounded)
                    .unwrap_or_else(|_| EdgeCarrier::unbounded(curve_id.clone()));
                if curve_id.is_none() && sv == ev {
                    degenerate_edges.insert(eid.clone());
                }
                let ends = sv.zip(ev).map(|(a, b)| {
                    edge_ends_raw[ei] = start.zip(end);
                    EdgeEnds::new(a, b)
                });
                (carrier, ends)
            }
        };
        if edge.degenerate {
            degenerate_edges.insert(eid.clone());
        }
        if let (Some(cid), Some(r), Some((a, b))) = (&curve_id, range, start.zip(end)) {
            if let Some(curve) = curve_lowerer.curves_out.iter().rfind(|c| &c.id == cid) {
                for (vertex, t) in [(a, r[0]), (b, r[1])] {
                    let (Ok(point), Some(position)) = (
                        curve_point(ctx, &curve.geometry, t),
                        vertex_positions.get(vertex),
                    ) else {
                        continue;
                    };
                    let gap = point.get().distance(*position);
                    // An edge is as exact as the tolerance its body states.
                    let stated_gap = edge.tolerance.map_or(0.0, |t| t * scale);
                    if gap > gap_limit.max(stated_gap) {
                        losses.push(BodyLoss::TopologyMalformed(format!(
                            "{prefix}: edge #{ei} ends {gap} mm from its vertex on a {} curve",
                            stated.map_or("derived", |c| c.kind.name())
                        )));
                    } else if let Some(slot) = vertex_gaps.get_mut(vertex) {
                        *slot = slot.max(gap);
                    }
                }
            }
        }
        let tol = edge
            .tolerance
            .map(|t| t * scale)
            .and_then(PositiveLength::new);
        local_edges.push(Edge {
            ends,
            tolerance: tol,
            ..Edge::new(eid.clone(), carrier)
        });
        edge_ids[ei] = Some(eid);
    }

    // Build wire edges.
    let mut wire_edge_ids = Vec::new();
    for (wi, we) in input.wire_edges.iter().enumerate() {
        let curve_id = match we.curve {
            Some(ci) => curve_lowerer.lower_curve(ctx, ci, 0)?,
            None => None,
        };
        if curve_id.is_none() {
            losses.push(BodyLoss::WireAdjusted(format!(
                "{prefix}: wire edge #{wi} has no carrier curve; omitted"
            )));
            continue;
        }
        let range = we
            .curve
            .and_then(|ci| carrier_range(&input.curves, ci, we.trim, scale));
        let sv = we
            .start_vertex
            .and_then(|vi| vertex_ids.get(vi))
            .and_then(Clone::clone);
        let ev = we
            .end_vertex
            .and_then(|vi| vertex_ids.get(vi))
            .and_then(Clone::clone);
        let (sv, ev) = if we
            .curve
            .is_some_and(|ci| carrier_is_reversed(&input.curves, ci))
        {
            (ev, sv)
        } else {
            (sv, ev)
        };
        // A wire curve states no vertices; its ends become vertices. A closed
        // curve has one vertex for both ends.
        let (mut sv, mut ev) = (sv, ev);
        if sv.is_none() || ev.is_none() {
            let carrier = curve_lowerer
                .curves_out
                .iter()
                .rfind(|c| Some(&c.id) == curve_id.as_ref());
            let points = match (range, carrier.map(|curve| &curve.geometry)) {
                (Some(r), Some(geometry)) => {
                    let start = finite_or_refusal(curve_point(ctx, geometry, r[0]))?;
                    let end = finite_or_refusal(curve_point(ctx, geometry, r[1]))?;
                    start.zip(end)
                }
                // An untrimmed polyline states its ends without a range.
                (None, Some(CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline))))
                    if we.trim.is_none() =>
                {
                    polyline
                        .point_count()
                        .checked_sub(1)
                        .and_then(|last| polyline.point_at(0).zip(polyline.point_at(last)))
                }
                _ => None,
            };
            if let Some((start, end)) = points {
                let mut vertex_at = |end: usize, position| -> Result<VertexId, CodecError> {
                    let ordinal =
                        index_sum(input.vertices.len(), index_sum(index_sum(wi, wi)?, end)?)?;
                    let pid = PointId::mint(format!("prc:model:point#{prefix}-{ordinal}"))
                        .map_err(|e| CodecError::malformed(format_args!("prc point id: {e}")))?;
                    let vid = crate::ids::vertex_id(s_idx, fs_idx, c_idx, b_idx, ordinal)?;
                    local_points.push(Point::new(pid.clone(), position, None));
                    local_vertices.push(Vertex::new(vid.clone(), pid));
                    Ok(vid)
                };
                if start.get().distance(end.get()) > context_tolerance.max(CLOSED_WIRE_GAP) {
                    if sv.is_none() {
                        sv = Some(vertex_at(0, start)?);
                    }
                    if ev.is_none() {
                        ev = Some(vertex_at(1, end)?);
                    }
                } else {
                    let shared = match sv.as_ref().or(ev.as_ref()) {
                        Some(vertex) => vertex.clone(),
                        None => vertex_at(0, start)?,
                    };
                    sv.get_or_insert_with(|| shared.clone());
                    ev.get_or_insert(shared);
                }
            }
        }
        let (carrier, ends) = match (sv, ev) {
            (Some(start), Some(end)) => (
                EdgeCarrier::new(curve_id.clone(), range)
                    .unwrap_or_else(|_| EdgeCarrier::unbounded(curve_id.clone())),
                Some(EdgeEnds::new(start, end)),
            ),
            _ => (EdgeCarrier::unbounded(curve_id.clone()), None),
        };
        let eid = crate::ids::edge_id(
            s_idx,
            fs_idx,
            c_idx,
            b_idx,
            index_sum(input.edges.len(), wi)?,
        )?;
        let tol = we
            .tolerance
            .map(|t| t * scale)
            .and_then(PositiveLength::new);
        local_edges.push(Edge {
            ends,
            tolerance: tol,
            ..Edge::new(eid.clone(), carrier)
        });
        wire_edge_ids.push(eid);
    }

    // The stated vertices stand first in `local_vertices`, in input order.
    let stated_gaps = vertex_gaps
        .iter()
        .zip(&vertex_ids)
        .filter_map(|(gap, id)| id.is_some().then_some(*gap));
    for (vertex, gap) in local_vertices.iter_mut().zip(stated_gaps) {
        if gap > context_tolerance && vertex.tolerance.is_none_or(|t| t.get() < gap) {
            vertex.tolerance = PositiveLength::new(gap);
        }
    }

    // Allocate body and region IDs.
    let body_id = crate::ids::body_id(s_idx, fs_idx, c_idx, b_idx)?;
    let mut shell_indices: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (fi, face) in input.faces.iter().enumerate() {
        if face_surface_ids[fi].is_some() {
            shell_indices.entry(face.shell_index).or_default().push(fi);
        }
    }

    let mut local_regions = Vec::new();
    let mut local_shells = Vec::new();
    let mut local_faces = Vec::new();
    let mut local_loops = Vec::new();
    let mut local_coedges = Vec::new();

    let mut connex_to_shells: BTreeMap<usize, Vec<ShellId>> = BTreeMap::new();
    let mut shell_id_by_idx: BTreeMap<usize, ShellId> = BTreeMap::new();
    let mut next_coedge_idx: usize = 0;

    // Faces whose boundary is not stated in full, and whether a face is left out.
    let mut open_faces = HashSet::new();
    let mut left_out = false;

    // Pre-assign shell IDs grouped by connex (region).
    for &sh_idx in shell_indices.keys() {
        let connex_idx = input.shell_connex.get(sh_idx).copied().unwrap_or(0);
        let sid = crate::ids::shell_id(s_idx, fs_idx, c_idx, b_idx, sh_idx)?;
        shell_id_by_idx.insert(sh_idx, sid.clone());
        connex_to_shells.entry(connex_idx).or_default().push(sid);
    }

    // Wire-only body: attach all wire edges and unreferenced free vertices to one shell.
    let mut used_vertices: HashSet<VertexId> = HashSet::new();
    for edge in &local_edges {
        for v in edge.vertices() {
            used_vertices.insert(v.clone());
        }
    }

    let mut free_verts: Vec<VertexId> = Vec::new();
    for &vi in &input.free_vertices {
        if let Some(Some(vid)) = vertex_ids.get(vi) {
            if used_vertices.insert(vid.clone()) {
                free_verts.push(vid.clone());
            } else {
                losses.push(BodyLoss::WireAdjusted(format!(
                    "{prefix}: free vertex #{vi} already bounds an edge"
                )));
            }
        }
    }

    if shell_indices.is_empty() && wire_edge_ids.is_empty() && free_verts.is_empty() {
        losses.push(BodyLoss::TopologyMalformed(format!(
            "{prefix}: body contains no usable faces, wire edges, or vertices"
        )));
        return Ok(None);
    }

    if !wire_edge_ids.is_empty() || !free_verts.is_empty() {
        let wire_shell_id = if let Some(&first_s) = shell_indices.keys().next() {
            shell_id_by_idx[&first_s].clone()
        } else {
            let sid = crate::ids::shell_id(s_idx, fs_idx, c_idx, b_idx, 0)?;
            connex_to_shells.entry(0).or_default().push(sid.clone());
            sid
        };
        if shell_indices.is_empty() {
            let rid = crate::ids::region_id(s_idx, fs_idx, c_idx, b_idx, 0)?;
            local_shells.push(Shell::with_members(
                wire_shell_id.clone(),
                rid.clone(),
                wire_edge_ids,
                free_verts,
            ));
            local_regions.push(Region::new(rid, body_id.clone(), vec![wire_shell_id]));
        } else {
            // Mixed general body: stash wire members onto the first shell created below.
            let first_rid = crate::ids::region_id(
                s_idx,
                fs_idx,
                c_idx,
                b_idx,
                connex_to_shells.keys().next().copied().unwrap_or(0),
            )?;
            local_shells.push(Shell::with_members(
                wire_shell_id,
                first_rid,
                wire_edge_ids,
                free_verts,
            ));
        }
    }

    let mut pushed_shells: HashSet<ShellId> = local_shells.iter().map(|s| s.id.clone()).collect();
    let mut pushed_regions: HashSet<_> = local_regions
        .iter()
        .map(|region: &Region| region.id.clone())
        .collect();
    for (&connex_idx, shell_ids) in &connex_to_shells {
        let rid = crate::ids::region_id(s_idx, fs_idx, c_idx, b_idx, connex_idx)?;
        let mut reg_shells = Vec::with_capacity(shell_ids.len());
        for sid in shell_ids {
            if pushed_shells.insert(sid.clone()) {
                local_shells.push(Shell::new(sid.clone(), rid.clone()));
            }
            reg_shells.push(sid.clone());
        }
        if pushed_regions.insert(rid.clone()) {
            local_regions.push(Region::new(rid, body_id.clone(), reg_shells));
        }
    }

    // Faces and wire edges that rest on an assumed parameterization.
    let mut assumed_faces = 0_usize;
    let assumed_edge =
        |curve: Option<usize>| curve.is_some_and(|ci| curve_copy_is_assumed(&input.curves, ci));
    let assumed_wires = input
        .wire_edges
        .iter()
        .filter(|edge| assumed_edge(edge.curve))
        .count();

    // Build faces, loops, and coedges.
    let mut shell_face_rings: BTreeMap<ShellId, Vec<Vec<Vec<Point3>>>> = BTreeMap::new();
    for (fi, face) in input.faces.iter().enumerate() {
        let Some(surf_id) = &face_surface_ids[fi] else {
            left_out = true;
            continue;
        };
        let Some(shell_id) = shell_id_by_idx.get(&face.shell_index).cloned() else {
            continue;
        };
        let fid = crate::ids::face_id(s_idx, fs_idx, c_idx, b_idx, fi)?;
        let uv_map = face
            .surface
            .and_then(|si| surface_uv_maps.get(si).copied().flatten());

        let mut loop_ids = Vec::with_capacity(face.loops.len());
        let mut face_rings_pts = Vec::new();
        let mut has_pcurves = false;
        for (li, lp) in face.loops.iter().enumerate() {
            let lid = crate::ids::loop_id(s_idx, fs_idx, c_idx, b_idx, local_loops.len())?;
            if let Some(vi) = lp.vertex_only {
                if let Some(Some(vid)) = vertex_ids.get(vi) {
                    local_loops.push(Loop {
                        id: lid.clone(),
                        face: fid.clone(),
                        boundary: LoopBoundary::Vertex {
                            vertex: vid.clone(),
                            pcurves: Vec::new(),
                        },
                    });
                    loop_ids.push(lid);
                }
                continue;
            }
            if lp.coedges.is_empty() {
                continue;
            }

            // Build coedges for this loop.
            let mut created_ce_ids = Vec::with_capacity(lp.coedges.len());
            let mut directed_ends: Vec<(usize, usize)> = Vec::with_capacity(lp.coedges.len());
            let mut can_order = true;
            let mut loop_has_vertexless = false;
            for co in &lp.coedges {
                let Some(Some(eid)) = edge_ids.get(co.edge_index) else {
                    losses.push(BodyLoss::LoopMalformed(format!(
                        "{prefix}: face #{fi} loop #{li} references missing edge #{}",
                        co.edge_index
                    )));
                    continue;
                };
                if edge_vertexless.get(co.edge_index).copied().unwrap_or(false) {
                    loop_has_vertexless = true;
                }
                let ce_id = crate::ids::coedge_id(s_idx, fs_idx, c_idx, b_idx, next_coedge_idx)?;
                next_coedge_idx = index_sum(next_coedge_idx, 1)?;
                let mut pcurves = Vec::new();
                if let (Some(pc_use), Some(map)) = (&co.pcurve, uv_map) {
                    let tag = format!("ce{next_coedge_idx}");
                    if let Some(pid) =
                        curve_lowerer.lower_pcurve(ctx, pc_use.pcurve, map, &tag, 0)?
                    {
                        let interval =
                            pc_use
                                .interval
                                .or_else(|| match curve_lowerer.lowered_pcurve(&pid) {
                                    Some(Pcurve {
                                        geometry: PcurveGeometry::Nurbs { nurbs },
                                        ..
                                    }) => pcurve_domain(nurbs),
                                    _ => None,
                                });
                        let pu = match interval {
                            Some(iv) => PcurveUse::over(pid.clone(), iv, !pc_use.same_sense)
                                .unwrap_or_else(|_| PcurveUse::new(pid)),
                            None => PcurveUse::new(pid),
                        };
                        pcurves.push(PcurveUse {
                            isoparametric: pc_use.isoparametric,
                            ..pu
                        });
                    }
                }
                // The sense against the carrier, which may run against the edge.
                let same_sense =
                    co.same_sense != edge_reversed.get(co.edge_index).copied().unwrap_or(false);
                let sense = if same_sense {
                    Sense::Forward
                } else {
                    Sense::Reversed
                };
                has_pcurves |= !pcurves.is_empty();
                local_coedges.push(Coedge {
                    pcurves,
                    ..Coedge::new(
                        ce_id.clone(),
                        lid.clone(),
                        eid.clone(),
                        ce_id.clone(),
                        sense,
                    )
                });
                created_ce_ids.push(ce_id);
                if let Some((sv, ev)) = edge_ends_raw.get(co.edge_index).copied().flatten() {
                    directed_ends.push(if same_sense { (sv, ev) } else { (ev, sv) });
                } else {
                    can_order = false;
                }
            }

            if created_ce_ids.is_empty() {
                continue;
            }
            if loop_has_vertexless && created_ce_ids.len() > 1 {
                losses.push(BodyLoss::LoopMalformed(format!(
                    "{prefix}: face #{fi} loop #{li} mixes a vertexless edge with other edges"
                )));
            }
            let ordered_ids = if can_order && directed_ends.len() == created_ce_ids.len() {
                match loop_order(&directed_ends) {
                    Ok(perm) => {
                        let pts: Vec<Point3> = perm
                            .iter()
                            .filter_map(|&k| vertex_positions.get(directed_ends[k].0).copied())
                            .collect();
                        if pts.len() >= 3 {
                            face_rings_pts.push(pts);
                        }
                        perm.into_iter()
                            .map(|k| created_ce_ids[k].clone())
                            .collect()
                    }
                    Err(_) => created_ce_ids,
                }
            } else {
                created_ce_ids
            };
            match LoopRing::new(ordered_ids, Vec::new()) {
                Ok(ring) => {
                    local_loops.push(Loop {
                        id: lid.clone(),
                        face: fid.clone(),
                        boundary: LoopBoundary::Ring(ring),
                    });
                    loop_ids.push(lid);
                }
                Err(err) => {
                    losses.push(BodyLoss::LoopMalformed(format!(
                        "{prefix}: face #{fi} loop #{li}: {err}"
                    )));
                }
            }
        }

        if !face_rings_pts.is_empty() {
            shell_face_rings
                .entry(shell_id.clone())
                .or_default()
                .push(face_rings_pts);
        }

        let on_assumed_surface = face.surface.is_some_and(|si| {
            surface_side_is_assumed(&input.surfaces, &input.curves, si)
                || has_pcurves && surface_map_is_assumed(&input.surfaces, &input.curves, si)
        });
        let on_assumed_edge = face
            .loops
            .iter()
            .flat_map(|boundary| &boundary.coedges)
            .any(|co| assumed_edge(input.edges.get(co.edge_index).and_then(|e| e.curve)));
        if on_assumed_surface || on_assumed_edge {
            assumed_faces = index_sum(assumed_faces, 1)?;
        }

        // A face without a loop covers a surface that closes on itself. One
        // that is not shown to do so has a boundary that is not known.
        let unknown = loop_ids.is_empty() && !closed_faces.contains(&fi);
        if unknown {
            losses.push(BodyLoss::FaceIncomplete(if thin_faces.contains(&fi) {
                format!("{prefix}: face #{fi} is thinner than its tolerance")
            } else if face.lists_loops {
                format!("{prefix}: face #{fi} has no loop that can be read")
            } else {
                format!("{prefix}: face #{fi} states no loop, and no boundary is built for its part of the surface")
            }));
            open_faces.insert(fid.clone());
        }
        let loops = match face
            .outer_loop
            .and_then(|oi| loop_ids.get(oi).cloned().map(|o| (oi, o)))
        {
            Some((oi, outer)) => {
                let inner: Vec<LoopId> = loop_ids
                    .into_iter()
                    .enumerate()
                    .filter_map(|(k, id)| (k != oi).then_some(id))
                    .collect();
                FaceLoops::classified(outer, inner)
            }
            None if unknown => FaceLoops::PartialUnspecified { loops: loop_ids },
            None => FaceLoops::unspecified(loop_ids),
        };

        let ftol = face
            .tolerance
            .map(|t| t * scale)
            .and_then(PositiveLength::new);
        local_faces.push(Face {
            name: face.name.clone(),
            tolerance: ftol,
            ..Face::new(
                fid,
                shell_id,
                surf_id.clone(),
                if face.same_sense {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                loops,
            )
        });
    }

    losses.append(&mut curve_losses);
    if assumed_faces > 0 || assumed_wires > 0 {
        losses.push(BodyLoss::ParameterizationAssumed(format!(
            "{prefix}: {assumed_faces} faces and {assumed_wires} wire edges rest on an assumed parameterization: a surface swept from curves, a copy or an offset runs in the declared parameters of what it is made from, a ruled surface starts at its first curve, a surface from curves runs along its first curve in u, and an offset runs along the normal of the declared parameters of its base"
        )));
    }

    // Link radial rings around every shared edge.
    radial_rings::link(&mut local_coedges);

    // Split disconnected face groups into separate shells.
    ShellArenas {
        faces: &mut local_faces,
        loops: &local_loops,
        coedges: &local_coedges,
        edges: &local_edges,
        shells: &mut local_shells,
        regions: &mut local_regions,
    }
    .split_shells(
        Join::EdgeOrVertex,
        |_| true,
        |orig, ordinal, _first_face| {
            ShellId::mint(format!("{}-split{ordinal}", orig.as_str()))
                .unwrap_or_else(|_| orig.clone())
        },
    );

    // The exterior shell of a region comes first: the one of largest volume.
    for region in &mut local_regions {
        let mut shells: Vec<(f64, ShellId)> = region
            .stated_shells()
            .map(|sid| {
                let mut volume = ShellVolume::default();
                for rings in shell_face_rings.get(sid).into_iter().flatten() {
                    // discarded-value: a ring without area adds nothing to the volume.
                    let _ = volume.add_face(rings, None);
                }
                (volume.signed().map_or(0.0, f64::abs), sid.clone())
            })
            .collect();
        if shells.len() > 1 {
            shells.sort_by(|a, b| b.0.total_cmp(&a.0));
            region.set_shells(shells.into_iter().map(|(_, sid)| sid).collect());
        }
    }

    // Classify body kind via edge balance unless explicitly hinted as Wire.
    let temp_body = Body::new(body_id.clone(), input.kind_hint.unwrap_or(BodyKind::Solid));
    let kind = match input.kind_hint {
        Some(k) => k,
        None => {
            let deg_curve_ids: HashSet<CurveId> = local_curves
                .iter()
                .filter(|c| {
                    matches!(
                        c.geometry,
                        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
                    )
                })
                .map(|c| c.id.clone())
                .collect();
            let collapsed_ids: HashSet<EdgeId> = local_edges
                .iter()
                .filter(|e| {
                    degenerate_edges.contains(&e.id)
                        || e.carrier
                            .curve()
                            .is_some_and(|cid| deg_curve_ids.contains(cid))
                })
                .map(|e| e.id.clone())
                .collect();
            let body_slice = [temp_body.clone()];
            let kinds = Boundaries {
                bodies: &body_slice,
                regions: &local_regions,
                shells: &local_shells,
                faces: &local_faces,
                surfaces: &local_surfaces,
                loops: &local_loops,
                coedges: &local_coedges,
            }
            .kinds(
                |fid| open_faces.contains(fid),
                |eid| collapsed_ids.contains(eid),
            );
            match kinds.first() {
                // A body with a face that is left out, or whose boundary is not
                // known, encloses nothing for certain.
                Some(BodyKind::Solid) if left_out || !open_faces.is_empty() => BodyKind::Sheet,
                kind => kind.copied().unwrap_or(BodyKind::Sheet),
            }
        }
    };

    // A vertex that no edge, loop or shell uses is left out with its point.
    let used: HashSet<&VertexId> = local_edges
        .iter()
        .flat_map(Edge::vertices)
        .chain(local_shells.iter().flat_map(Shell::free_vertices))
        .chain(
            local_loops
                .iter()
                .filter_map(|boundary| match &boundary.boundary {
                    LoopBoundary::Vertex { vertex, .. } => Some(vertex),
                    LoopBoundary::Ring(_) => None,
                }),
        )
        .collect();
    local_vertices.retain(|vertex| used.contains(&vertex.id));
    let points: HashSet<&PointId> = local_vertices.iter().map(|vertex| &vertex.point).collect();
    local_points.retain(|point| points.contains(&point.id));

    topology.bodies.push(Body {
        name: input.name,
        ..Body::new(body_id.clone(), kind)
    });
    topology.regions.extend(local_regions);
    topology.shells.extend(local_shells);
    topology.faces.extend(local_faces);
    topology.loops.extend(local_loops);
    topology.coedges.extend(local_coedges);
    topology.edges.extend(local_edges);
    topology.vertices.extend(local_vertices);
    topology.points.extend(local_points);
    topology.surfaces.extend(local_surfaces);
    topology.procedural_surfaces.extend(local_proc_surfaces);
    topology.curves.extend(local_curves);
    topology.procedural_curves.extend(local_proc_curves);
    topology.pcurves.extend(local_pcurves);

    Ok(Some(body_id))
}
