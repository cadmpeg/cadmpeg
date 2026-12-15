// SPDX-License-Identifier: Apache-2.0
//! Deterministic tolerance-based edge splitting, face sewing, and solid shell
//! orientation for decoded IGES trimmed and bounded surfaces.

use super::super::geometry::BoundaryVertexDerivation;
use crate::directory::DirectoryEntry;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::draft::ModelDraft;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedCurveGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, FaceId, LoopId, PcurveId, PointId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, Loop, LoopBoundary, LoopRing,
    PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

const MIN_SEW_TOLERANCE_MM: f64 = 1.0e-6;
const EDGE_SNAP_LENGTH_FRACTION: f64 = 0.25;
const EDGE_SAMPLES: usize = 12;
const EDGE_SAMPLES_F64: f64 = 12.0;
const SPLIT_SCAN_SAMPLES: usize = 32;
const SPLIT_SCAN_SAMPLES_F64: f64 = 32.0;
const PCURVE_SCAN_SAMPLES: usize = 32;
const PCURVE_SCAN_SAMPLES_F64: f64 = 32.0;

fn count_to_f64(count: usize) -> Result<f64, CodecError> {
    u32::try_from(count)
        .map(f64::from)
        .map_err(|_| CodecError::malformed("sample count exceeds u32 precision range"))
}
const GOLDEN_REFINE_ITERS: usize = 24;
const KINK_ANGLE_COS_THRESHOLD: f64 = 0.999_999; // ~0.08 deg turn marks a C0 corner.
const MIN_SOLID_VOLUME6_MM3: f64 = 1.0e-12;
const EPS_POINT_DEDUP_MM: f64 = 1.0e-9;
const EPS_KNOT_COMPARE: f64 = 1.0e-7;
const EPS_MIN_EDGE_LEN_MM: f64 = 1.0e-7;
const EPS_PCURVE_SPAN_COMPARE: f64 = 1.0e-12;
const EPS_ZERO_LENGTH_MM: f64 = 1.0e-9;
const EPS_TOLERANCE_MARGIN_MM: f64 = 1.0e-12;

/// One decoded Type 144 / Type 143 face staged before cross-face sewing.
pub(super) struct StagedTrimmedFace<'entry> {
    pub(super) entry: &'entry DirectoryEntry,
    pub(super) draft: ModelDraft,
    pub(super) derivations: Vec<BoundaryVertexDerivation>,
    pub(super) dependencies: Vec<u32>,
    pub(super) owner_group: Option<u32>,
    pub(super) body_id: BodyId,
    pub(super) face_id: FaceId,
}

/// Final commit unit after trimmed-surface sewing.
pub(super) enum SewnGroup<'entry> {
    Single(StagedTrimmedFace<'entry>),
    Multi {
        anchor_sequence: u32,
        body_id: BodyId,
        faces: Vec<&'entry DirectoryEntry>,
        draft: ModelDraft,
        sheet_fallback: Option<Box<ModelDraft>>,
        derivations: Vec<BoundaryVertexDerivation>,
        dependencies: Vec<u32>,
        fallback_singles: Vec<StagedTrimmedFace<'entry>>,
    },
}

struct FaceSlot<'entry> {
    entry: &'entry DirectoryEntry,
    face_id: FaceId,
    loop_ids: Vec<LoopId>,
    dependencies: Vec<u32>,
    derivations: Vec<BoundaryVertexDerivation>,
    extra_surfaces: BTreeMap<SurfaceId, Surface>,
    extra_procedural_surfaces: BTreeMap<SurfaceId, ProceduralSurface>,
    tolerance: f64,
}

#[derive(Clone)]
struct FallbackSnapshot<'entry> {
    entry: &'entry DirectoryEntry,
    body_id: BodyId,
    face_id: FaceId,
    dependencies: Vec<u32>,
    derivations: Vec<BoundaryVertexDerivation>,
    points: Vec<Point>,
    vertices: Vec<Vertex>,
    edges: Vec<Edge>,
    pcurves: Vec<Pcurve>,
    coedges: Vec<Coedge>,
    loops: Vec<Loop>,
    faces: Vec<Face>,
    shells: Vec<Shell>,
    regions: Vec<Region>,
    bodies: Vec<Body>,
    surfaces: Vec<Surface>,
    procedural_surfaces: Vec<ProceduralSurface>,
}

impl<'entry> FallbackSnapshot<'entry> {
    fn from_staged(staged: &StagedTrimmedFace<'entry>) -> Self {
        let g = staged.draft.geometry();
        Self {
            entry: staged.entry,
            body_id: staged.body_id.clone(),
            face_id: staged.face_id.clone(),
            dependencies: staged.dependencies.clone(),
            derivations: staged.derivations.clone(),
            points: g.points.clone(),
            vertices: g.vertices.clone(),
            edges: g.edges.clone(),
            pcurves: g.pcurves.clone(),
            coedges: g.coedges.clone(),
            loops: g.loops.clone(),
            faces: g.faces.clone(),
            shells: g.shells.clone(),
            regions: g.regions.clone(),
            bodies: g.bodies.clone(),
            surfaces: g.surfaces.clone(),
            procedural_surfaces: g.procedural_surfaces.clone(),
        }
    }

    fn into_staged(self) -> Result<StagedTrimmedFace<'entry>, CodecError> {
        let mut draft = ModelDraft::new();
        let g = draft.geometry_mut();
        g.points = self.points;
        g.vertices = self.vertices;
        g.edges = self.edges;
        g.pcurves = self.pcurves;
        g.coedges = self.coedges;
        g.loops = self.loops;
        g.faces = self.faces;
        g.shells = self.shells;
        g.regions = self.regions;
        g.bodies = self.bodies;
        g.surfaces = self.surfaces;
        for (index, proc_surf) in self.procedural_surfaces.into_iter().enumerate() {
            if let Some(surface) = g.surfaces.get(index).map(|s| s.id.clone()) {
                g.add_procedural_surface(&surface, proc_surf)
                    .map_err(|err| {
                        CodecError::malformed(format!(
                            "failed to restore procedural surface in fallback snapshot: {err}"
                        ))
                    })?;
            }
        }
        draft.model_mut().finalize();
        Ok(StagedTrimmedFace {
            entry: self.entry,
            draft,
            derivations: self.derivations,
            dependencies: self.dependencies,
            owner_group: None,
            body_id: self.body_id,
            face_id: self.face_id,
        })
    }
}

struct SewingWorkspace<'entry> {
    points: BTreeMap<PointId, Point>,
    vertices: BTreeMap<VertexId, Vertex>,
    edges: BTreeMap<EdgeId, Edge>,
    pcurves: BTreeMap<PcurveId, Pcurve>,
    coedges: BTreeMap<CoedgeId, Coedge>,
    loops: BTreeMap<LoopId, Loop>,
    faces: BTreeMap<FaceId, Face>,
    face_slots: Vec<FaceSlot<'entry>>,
    coedge_by_edge: HashMap<EdgeId, CoedgeId>,
    face_by_loop: HashMap<LoopId, usize>,
}

/// Sews staged trimmed and bounded faces into connected shells and promotes
/// closed, consistently orientable manifold shells with positive enclosed volume
/// to [`BodyKind::Solid`].
pub(super) fn build_sewn_groups<'entry>(
    staged: Vec<StagedTrimmedFace<'entry>>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<SewnGroup<'entry>>, CodecError> {
    if staged.len() <= 1 {
        return Ok(staged.into_iter().map(SewnGroup::Single).collect());
    }
    let mut by_owner = BTreeMap::<Option<u32>, Vec<StagedTrimmedFace<'entry>>>::new();
    for face in staged {
        by_owner.entry(face.owner_group).or_default().push(face);
    }
    let mut result = Vec::new();
    for (_, group) in by_owner {
        if group.len() <= 1 {
            result.extend(group.into_iter().map(SewnGroup::Single));
            continue;
        }
        result.extend(sew_owner_group(group, carrier_index, ctx)?);
    }
    Ok(result)
}

fn sew_owner_group<'entry>(
    group: Vec<StagedTrimmedFace<'entry>>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<SewnGroup<'entry>>, CodecError> {
    let snapshots: Vec<FallbackSnapshot<'entry>> =
        group.iter().map(FallbackSnapshot::from_staged).collect();
    let mut ws = SewingWorkspace::from_staged(group);

    split_edges_at_shared_vertices(&mut ws, carrier_index, ctx)?;
    let merges = match_and_merge_edges(&mut ws, carrier_index, ctx)?;
    if merges.is_empty() {
        return snapshots
            .into_iter()
            .map(|snap| Ok(SewnGroup::Single(snap.into_staged()?)))
            .collect();
    }

    let components = connected_face_components(&ws);
    let mut snapshot_slots: Vec<Option<FallbackSnapshot<'entry>>> =
        snapshots.into_iter().map(Some).collect();
    let mut output = Vec::new();

    for component in components {
        if component.len() == 1 {
            let idx = component[0];
            if !face_has_sewn_edge(&ws, idx) {
                if let Some(snap) = snapshot_slots[idx].take() {
                    output.push(SewnGroup::Single(snap.into_staged()?));
                    continue;
                }
            }
        }
        output.push(build_multi_group(
            &mut ws,
            &component,
            &mut snapshot_slots,
            carrier_index,
            ctx,
        )?);
    }

    Ok(output)
}

impl<'entry> SewingWorkspace<'entry> {
    fn from_staged(group: Vec<StagedTrimmedFace<'entry>>) -> Self {
        let mut points = BTreeMap::new();
        let mut vertices = BTreeMap::new();
        let mut edges = BTreeMap::new();
        let mut pcurves = BTreeMap::new();
        let mut coedges = BTreeMap::new();
        let mut loops = BTreeMap::new();
        let mut faces = BTreeMap::new();
        let mut face_slots = Vec::with_capacity(group.len());
        let mut coedge_by_edge = HashMap::new();
        let mut face_by_loop = HashMap::new();

        for (face_idx, staged) in group.into_iter().enumerate() {
            let g = staged.draft.geometry();
            for p in &g.points {
                points.insert(p.id.clone(), p.clone());
            }
            for v in &g.vertices {
                vertices.insert(v.id.clone(), v.clone());
            }
            for e in &g.edges {
                edges.insert(e.id.clone(), e.clone());
            }
            for pc in &g.pcurves {
                pcurves.insert(pc.id.clone(), pc.clone());
            }
            for ce in &g.coedges {
                coedge_by_edge.insert(ce.edge.clone(), ce.id.clone());
                coedges.insert(ce.id.clone(), ce.clone());
            }
            let mut loop_ids = Vec::new();
            for lp in &g.loops {
                loop_ids.push(lp.id.clone());
                face_by_loop.insert(lp.id.clone(), face_idx);
                loops.insert(lp.id.clone(), lp.clone());
            }
            let mut face_tol = MIN_SEW_TOLERANCE_MM;
            for f in &g.faces {
                if let Some(tol) = f.tolerance {
                    face_tol = face_tol.max(tol.get());
                }
                faces.insert(f.id.clone(), f.clone());
            }
            let mut extra_surfaces = BTreeMap::new();
            let mut extra_procedural_surfaces = BTreeMap::new();
            for s in &g.surfaces {
                extra_surfaces.insert(s.id.clone(), s.clone());
            }
            for ps in &g.procedural_surfaces {
                // Only `implicit_outer_domain` puts local surfaces into a staged draft, and
                // it always owns a single derived Surface whose `procedural_construction` ID matches.
                for s in &g.surfaces {
                    if s.geometry.procedural_construction() == Some(&ps.id) {
                        extra_procedural_surfaces.insert(s.id.clone(), ps.clone());
                    }
                }
            }
            face_slots.push(FaceSlot {
                entry: staged.entry,
                face_id: staged.face_id,
                loop_ids,
                dependencies: staged.dependencies,
                derivations: staged.derivations,
                extra_surfaces,
                extra_procedural_surfaces,
                tolerance: face_tol,
            });
        }

        Self {
            points,
            vertices,
            edges,
            pcurves,
            coedges,
            loops,
            faces,
            face_slots,
            coedge_by_edge,
            face_by_loop,
        }
    }

    fn vertex_point(&self, vertex_id: &VertexId) -> Option<Point3> {
        let vertex = self.vertices.get(vertex_id)?;
        self.points.get(&vertex.point).map(|p| p.position().get())
    }

    fn face_surface_geometry(
        &self,
        face_idx: usize,
        surface_id: &SurfaceId,
    ) -> Option<SurfaceGeometry> {
        self.face_slots[face_idx]
            .extra_surfaces
            .get(surface_id)
            .map(|s| s.geometry.clone())
    }
}

fn eval_surface_point(
    ws: &SewingWorkspace<'_>,
    face_idx: usize,
    surface_id: &SurfaceId,
    carrier_index: &ModelIndex<'_>,
    u: f64,
    v: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    if let Some(surface_geom) = ws.face_surface_geometry(face_idx, surface_id) {
        return finite_or_refusal(cadmpeg_ir::eval::model_surface_point(
            EvaluationAdmission::Decode(ctx),
            carrier_index,
            &surface_geom,
            u,
            v,
        ))
        .map_err(Into::into);
    }
    finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
        EvaluationAdmission::Decode(ctx),
        carrier_index,
        surface_id,
        u,
        v,
    ))
    .map_err(Into::into)
}

#[derive(Clone, Copy)]
struct EdgeEvalTarget<'a, 'entry, 'idx> {
    ws: &'a SewingWorkspace<'entry>,
    face_idx: usize,
    edge: &'a Edge,
    coedge: &'a Coedge,
    surface_id: &'a SurfaceId,
    carrier_index: &'a ModelIndex<'idx>,
}

fn eval_edge_point(
    target: EdgeEvalTarget<'_, '_, '_>,
    frac: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Point3>, CodecError> {
    if let (Some(curve_id), Some(range)) = (target.edge.curve(), target.edge.param_range()) {
        let [t0, t1] = range.get();
        let t = t0 + (t1 - t0) * frac;
        let Some(curve) = target
            .carrier_index
            .curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        let point = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t),
        )?)?;
        return Ok(point.map(FinitePoint3::get));
    }
    // EdgeCarrier::Free: evaluate on the coedge's pcurves in edge-forward order.
    let edge_frac = if target.coedge.sense == Sense::Reversed {
        1.0 - frac
    } else {
        frac
    };
    let n = target.coedge.pcurves.len();
    if n == 0 {
        return Ok(None);
    }
    let n_f64 = count_to_f64(n)?;
    let scaled = (edge_frac * n_f64).clamp(0.0, n_f64);
    let mut lo = 0usize;
    let mut hi = n - 1;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if scaled >= count_to_f64(mid)? {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let idx = lo;
    let local_frac = (scaled - count_to_f64(idx)?).clamp(0.0, 1.0);
    let pcurve_use = &target.coedge.pcurves[idx];
    let Some(pcurve) = target.ws.pcurves.get(&pcurve_use.pcurve) else {
        return Ok(None);
    };
    let Some([u0, u1]) = pcurve_use_range(pcurve_use, pcurve) else {
        return Ok(None);
    };
    let u = u0 + (u1 - u0) * local_frac;
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve.geometry, u),
    )?)?
    else {
        return Ok(None);
    };
    Ok(eval_surface_point(
        target.ws,
        target.face_idx,
        target.surface_id,
        target.carrier_index,
        uv.u,
        uv.v,
        ctx,
    )?
    .map(FinitePoint3::get))
}

fn pcurve_use_range(pcurve_use: &PcurveUse, pcurve: &Pcurve) -> Option<[f64; 2]> {
    if let Some(range) = pcurve_use.parameter_range {
        return Some(range.endpoints());
    }
    if let Some(range) = pcurve.metadata.parameter_range() {
        return Some(range.get());
    }
    match &pcurve.geometry {
        PcurveGeometry::Nurbs { nurbs } => cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
            nurbs.degree(),
            nurbs.knots(),
            nurbs.pole_rows().count(),
        )
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints),
        _ => None,
    }
}

fn eval_pcurve_use_point(
    ws: &SewingWorkspace<'_>,
    face_idx: usize,
    surface_id: &SurfaceId,
    pcurve_use: &PcurveUse,
    u: f64,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Point3>, CodecError> {
    let Some(pcurve) = ws.pcurves.get(&pcurve_use.pcurve) else {
        return Ok(None);
    };
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pcurve.geometry, u),
    )?)?
    else {
        return Ok(None);
    };
    Ok(
        eval_surface_point(ws, face_idx, surface_id, carrier_index, uv.u, uv.v, ctx)?
            .map(FinitePoint3::get),
    )
}

fn collect_c0_kink_points(
    ws: &SewingWorkspace<'_>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<Point3>, CodecError> {
    let mut candidates = Vec::new();
    let mut visited_curves = BTreeSet::new();
    for edge in ws.edges.values() {
        let (Some(curve_id), Some(range)) = (edge.curve(), edge.param_range()) else {
            continue;
        };
        let [t0, t1] = range.get();
        if !visited_curves.insert((curve_id.clone(), t0.to_bits(), t1.to_bits())) {
            continue;
        }
        let Some(curve) = carrier_index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry.solved() else {
            continue;
        };
        let degree = usize::try_from(nurbs.degree()).unwrap_or(0);
        if degree == 0 {
            continue;
        }
        let knots = nurbs.knots();
        let eps_t = (t1 - t0) * EPS_KNOT_COMPARE;
        let mut idx = 0;
        while idx < knots.len() {
            let knot = knots[idx];
            let mut mult = 1;
            while idx + mult < knots.len() && (knots[idx + mult] - knot).abs() <= eps_t {
                mult += 1;
            }
            if mult >= degree && knot > t0 + eps_t && knot < t1 - eps_t {
                let dt = (t1 - t0).min(knot - t0).min(t1 - knot) * 1.0e-3;
                if dt > 0.0 {
                    let p_left = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, knot - dt),
                    )?)?;
                    let p_mid = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, knot),
                    )?)?;
                    let p_right = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, knot + dt),
                    )?)?;
                    if let (Some(pl), Some(pm), Some(pr)) = (p_left, p_mid, p_right) {
                        let v1 = pm.get().vector_from(pl.get());
                        let v2 = pr.get().vector_from(pm.get());
                        let n1 = v1.norm();
                        let n2 = v2.norm();
                        let is_closed = edge.ends.as_ref().is_some_and(|e| e.start == e.end);
                        if is_closed
                            || (n1 > 0.0
                                && n2 > 0.0
                                && v1.dot(v2) / (n1 * n2) < KINK_ANGLE_COS_THRESHOLD)
                        {
                            candidates.push(pm.get());
                        }
                    }
                }
            }
            idx += mult;
        }
    }
    Ok(candidates)
}

fn split_edges_at_shared_vertices(
    ws: &mut SewingWorkspace<'_>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let mut split_points: Vec<Point3> = ws.points.values().map(|p| p.position().get()).collect();
    split_points.extend(collect_c0_kink_points(ws, carrier_index, ctx)?);

    // Sort candidate points by X coordinate and deduplicate within epsilon for O(log N) lookup.
    split_points.sort_by(|a, b| {
        a.x.total_cmp(&b.x)
            .then_with(|| a.y.total_cmp(&b.y))
            .then_with(|| a.z.total_cmp(&b.z))
    });
    let mut dedup_points = Vec::<Point3>::with_capacity(split_points.len());
    for pt in split_points {
        let low = dedup_points.partition_point(|e| e.x < pt.x - EPS_POINT_DEDUP_MM);
        if !dedup_points[low..]
            .iter()
            .any(|existing| existing.distance(pt) <= EPS_POINT_DEDUP_MM)
        {
            dedup_points.push(pt);
        }
    }

    let edge_ids: Vec<EdgeId> = ws.edges.keys().cloned().collect();
    for (edge_ordinal, edge_id) in edge_ids.into_iter().enumerate() {
        let Some(edge) = ws.edges.get(&edge_id).cloned() else {
            continue;
        };
        let Some(coedge_id) = ws.coedge_by_edge.get(&edge_id).cloned() else {
            continue;
        };
        let Some(coedge) = ws.coedges.get(&coedge_id).cloned() else {
            continue;
        };
        let Some(&face_idx) = ws.face_by_loop.get(&coedge.owner_loop) else {
            continue;
        };
        let face_seq = ws.face_slots[face_idx].entry.sequence;
        let surface_id = ws.faces[&ws.face_slots[face_idx].face_id].surface.clone();

        let (curve_opt, t0, t1, is_line, samples) =
            if let (Some(curve_id), Some(range)) = (edge.curve().cloned(), edge.param_range()) {
                let Some(curve) =
                    carrier_index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
                else {
                    continue;
                };
                let [t0, t1] = range.get();
                let is_line = matches!(curve.geometry.solved(), Some(SolvedCurveGeometry::Line(_)));
                let scan_count = if is_line { 1 } else { SPLIT_SCAN_SAMPLES };
                let scan_count_f64 = if is_line { 1.0 } else { SPLIT_SCAN_SAMPLES_F64 };
                let mut samples = Vec::with_capacity(scan_count + 1);
                for step in 0..=scan_count {
                    let t = t0 + (t1 - t0) * count_to_f64(step)? / scan_count_f64;
                    let Some(pt) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t),
                    )?)?
                    else {
                        samples.clear();
                        break;
                    };
                    samples.push((t, pt.get()));
                }
                (Some((curve_id, curve)), t0, t1, is_line, samples)
            } else if matches!(edge.carrier, EdgeCarrier::Free) && !coedge.pcurves.is_empty() {
                let mut samples = Vec::with_capacity(SPLIT_SCAN_SAMPLES + 1);
                let eval_target = EdgeEvalTarget {
                    ws,
                    face_idx,
                    edge: &edge,
                    coedge: &coedge,
                    surface_id: &surface_id,
                    carrier_index,
                };
                for step in 0..=SPLIT_SCAN_SAMPLES {
                    let frac = count_to_f64(step)? / SPLIT_SCAN_SAMPLES_F64;
                    let Some(pt) = eval_edge_point(eval_target, frac, ctx)? else {
                        samples.clear();
                        break;
                    };
                    samples.push((frac, pt));
                }
                (None, 0.0, 1.0, false, samples)
            } else {
                continue;
            };
        if samples.len() < 2 {
            continue;
        }
        let edge_len: f64 = samples.windows(2).map(|w| w[0].1.distance(w[1].1)).sum();
        if !edge_len.is_finite() || edge_len <= EPS_MIN_EDGE_LEN_MM {
            continue;
        }
        let sew_tol = edge
            .tolerance
            .map_or(ws.face_slots[face_idx].tolerance, |t| {
                t.get().max(ws.face_slots[face_idx].tolerance)
            })
            .max(MIN_SEW_TOLERANCE_MM)
            .min(edge_len * 0.1);
        let p_start = samples[0].1;
        let p_end = samples[samples.len() - 1].1;

        let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut min_z, mut max_z) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(_, p) in &samples {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
            min_z = min_z.min(p.z);
            max_z = max_z.max(p.z);
        }
        let lo_idx = dedup_points.partition_point(|p| p.x < min_x - sew_tol);
        let hi_idx = dedup_points.partition_point(|p| p.x <= max_x + sew_tol);

        let mut split_params = Vec::<(f64, Point3)>::new();
        for &target in &dedup_points[lo_idx..hi_idx] {
            if target.y < min_y - sew_tol
                || target.y > max_y + sew_tol
                || target.z < min_z - sew_tol
                || target.z > max_z + sew_tol
            {
                continue;
            }
            if target.distance(p_start) <= sew_tol || target.distance(p_end) <= sew_tol {
                continue;
            }
            if is_line {
                let ab = p_end.vector_from(p_start);
                let len2 = ab.dot(ab);
                if len2 <= 0.0 {
                    continue;
                }
                let frac = (target.vector_from(p_start).dot(ab) / len2).clamp(0.0, 1.0);
                let proj = Point3::new(
                    p_start.x + ab.x * frac,
                    p_start.y + ab.y * frac,
                    p_start.z + ab.z * frac,
                );
                if proj.distance(target) <= sew_tol
                    && proj.distance(p_start) > sew_tol
                    && proj.distance(p_end) > sew_tol
                {
                    let t_best = t0 + (t1 - t0) * frac;
                    if !split_params
                        .iter()
                        .any(|(_, existing)| existing.distance(proj) <= sew_tol)
                    {
                        split_params.push((t_best, proj));
                    }
                }
                continue;
            }

            // Pick only the closest coarse segment(s) before running golden-section refinement.
            let mut best_win: Option<(usize, f64)> = None;
            for (w_idx, win) in samples.windows(2).enumerate() {
                let d = point_segment_distance(target, win[0].1, win[1].1);
                if d <= sew_tol * 2.0 + win[0].1.distance(win[1].1) * 0.25
                    && best_win.is_none_or(|(_, bd)| d < bd)
                {
                    best_win = Some((w_idx, d));
                }
            }
            if let Some((w_idx, _)) = best_win {
                let (ta, _) = samples[w_idx];
                let (tb, _) = samples[w_idx + 1];
                let (t_best, p_best_opt) = if let Some((_, curve)) = curve_opt {
                    let t_best = refine_curve_closest_t(ctx, &curve.geometry, ta, tb, target)?;
                    let p = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t_best),
                    )?)?
                    .map(FinitePoint3::get);
                    (t_best, p)
                } else {
                    let eval_target = EdgeEvalTarget {
                        ws,
                        face_idx,
                        edge: &edge,
                        coedge: &coedge,
                        surface_id: &surface_id,
                        carrier_index,
                    };
                    let inv_phi = 0.5 * (5.0_f64.sqrt() - 1.0);
                    let mut left = ta;
                    let mut right = tb;
                    let mut left_mid = right - inv_phi * (right - left);
                    let mut right_mid = left + inv_phi * (right - left);
                    let eval_frac = |frac: f64| -> Result<f64, CodecError> {
                        Ok(eval_edge_point(eval_target, frac, ctx)?
                            .map_or(f64::INFINITY, |pt| pt.distance(target)))
                    };
                    let mut f_left = eval_frac(left_mid)?;
                    let mut f_right = eval_frac(right_mid)?;
                    for _ in 0..GOLDEN_REFINE_ITERS {
                        if f_left < f_right {
                            right = right_mid;
                            right_mid = left_mid;
                            f_right = f_left;
                            left_mid = right - inv_phi * (right - left);
                            f_left = eval_frac(left_mid)?;
                        } else {
                            left = left_mid;
                            left_mid = right_mid;
                            f_left = f_right;
                            right_mid = left + inv_phi * (right - left);
                            f_right = eval_frac(right_mid)?;
                        }
                    }
                    let t_best = 0.5 * (left + right);
                    let pos = eval_edge_point(eval_target, t_best, ctx)?;
                    (t_best, pos)
                };
                if let Some(p_best) = p_best_opt {
                    if p_best.distance(target) <= sew_tol
                        && p_best.distance(p_start) > sew_tol
                        && p_best.distance(p_end) > sew_tol
                        && !split_params
                            .iter()
                            .any(|(_, existing)| existing.distance(p_best) <= sew_tol)
                    {
                        split_params.push((t_best, p_best));
                    }
                }
            }
        }
        if split_params.is_empty() {
            continue;
        }
        split_params.sort_by(|a, b| a.0.total_cmp(&b.0));

        // Verify and compute matching split parameters on coedge.pcurves in traversal order.
        let mut t_breaks = vec![t0];
        t_breaks.extend(split_params.iter().map(|(t, _)| *t));
        t_breaks.push(t1);
        let mut pcurve_slices_by_sub_edge = Vec::new();
        let mut pcurve_split_ok = true;
        if !coedge.pcurves.is_empty() {
            let mut traversal_breaks: Vec<Point3> = Vec::with_capacity(t_breaks.len());
            if let Some((_, curve)) = curve_opt {
                for &t in &t_breaks {
                    let Some(p) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t),
                    )?)?
                    else {
                        pcurve_split_ok = false;
                        break;
                    };
                    traversal_breaks.push(p.get());
                }
            } else {
                traversal_breaks.push(p_start);
                traversal_breaks.extend(split_params.iter().map(|(_, p)| *p));
                traversal_breaks.push(p_end);
            }
            if coedge.sense == Sense::Reversed {
                traversal_breaks.reverse();
            }
            if pcurve_split_ok {
                match partition_pcurves_at_3d_points(
                    PcurveSplitTarget {
                        ws,
                        face_idx,
                        surface_id: &surface_id,
                        carrier_index,
                        ctx,
                    },
                    &coedge.pcurves,
                    &traversal_breaks,
                    sew_tol.max(1.0e-4),
                )? {
                    Some(slices) => pcurve_slices_by_sub_edge = slices,
                    None => pcurve_split_ok = false,
                }
            }
        }
        if !pcurve_split_ok {
            continue;
        }

        let Some(orig_ends) = edge.ends.clone() else {
            continue;
        };
        let sub_count = t_breaks.len() - 1;
        let split_root_stem = crate::ids::Stem::directory(face_seq)
            .part(crate::ids::Word::End)
            .slot(edge_ordinal);
        let mut break_vertices = Vec::with_capacity(t_breaks.len());
        break_vertices.push(orig_ends.start);
        for (k, &(_, pos)) in split_params.iter().enumerate() {
            let Some(finite_pos) = FinitePoint3::new(pos) else {
                break;
            };
            let v_stem = split_root_stem.slot(k);
            let pt_id = crate::ids::point(&v_stem);
            let vx_id = crate::ids::vertex(&v_stem);
            ws.points
                .insert(pt_id.clone(), Point::new(pt_id.clone(), finite_pos, None));
            ws.vertices.insert(
                vx_id.clone(),
                Vertex {
                    id: vx_id.clone(),
                    point: pt_id,
                    tolerance: PositiveReal::new(sew_tol)
                        .map(PositiveLength::from_assigned_positive_real),
                },
            );
            break_vertices.push(vx_id);
        }
        break_vertices.push(orig_ends.end);
        if break_vertices.len() != t_breaks.len() {
            continue;
        }

        let mut new_coedge_ids_in_traversal = Vec::with_capacity(sub_count);
        for i in 0..sub_count {
            let traversal_idx = if coedge.sense == Sense::Reversed {
                sub_count - 1 - i
            } else {
                i
            };
            let sub_stem = split_root_stem.slot(i);
            let sub_edge_id = crate::ids::edge(&sub_stem);
            let sub_coedge_id = crate::ids::coedge(&sub_stem);
            let carrier = if let Some((ref curve_id, _)) = curve_opt {
                EdgeCarrier::new(Some(curve_id.clone()), Some([t_breaks[i], t_breaks[i + 1]]))
                    .map_err(|e| CodecError::malformed(e.to_string()))?
            } else {
                EdgeCarrier::Free
            };
            let sub_edge = Edge {
                id: sub_edge_id.clone(),
                carrier,
                ends: Some(EdgeEnds::new(
                    break_vertices[i].clone(),
                    break_vertices[i + 1].clone(),
                )),
                tolerance: PositiveReal::new(sew_tol)
                    .map(PositiveLength::from_assigned_positive_real),
            };
            let sub_pcurves = if pcurve_slices_by_sub_edge.is_empty() {
                Vec::new()
            } else {
                pcurve_slices_by_sub_edge[traversal_idx].clone()
            };
            let sub_coedge = Coedge {
                id: sub_coedge_id.clone(),
                owner_loop: coedge.owner_loop.clone(),
                edge: sub_edge_id.clone(),
                radial_next: sub_coedge_id.clone(),
                sense: coedge.sense,
                pcurves: sub_pcurves,
                use_curve: None,
            };
            ws.edges.insert(sub_edge_id.clone(), sub_edge);
            ws.coedges.insert(sub_coedge_id.clone(), sub_coedge);
            ws.coedge_by_edge.insert(sub_edge_id, sub_coedge_id.clone());
            new_coedge_ids_in_traversal.push(sub_coedge_id);
        }
        if coedge.sense == Sense::Reversed {
            new_coedge_ids_in_traversal.reverse();
        }

        if let Some(lp) = ws.loops.get_mut(&coedge.owner_loop) {
            if let LoopBoundary::Ring(ring) = &lp.boundary {
                let mut updated = Vec::with_capacity(ring.coedges().len() + sub_count);
                for existing in ring.coedges() {
                    if *existing == coedge_id {
                        updated.extend(new_coedge_ids_in_traversal.iter().cloned());
                    } else {
                        updated.push(existing.clone());
                    }
                }
                if let Ok(new_ring) = LoopRing::new(updated, ring.vertex_uses().to_vec()) {
                    lp.boundary = LoopBoundary::Ring(new_ring);
                }
            }
        }
        ws.edges.remove(&edge_id);
        ws.coedges.remove(&coedge_id);
        ws.coedge_by_edge.remove(&edge_id);
    }

    Ok(())
}

fn refine_curve_closest_t(
    ctx: &DecodeContext<'_>,
    geometry: &cadmpeg_ir::geometry::CurveGeometry,
    mut a: f64,
    mut b: f64,
    target: Point3,
) -> Result<f64, CodecError> {
    let inv_phi = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut c = b - inv_phi * (b - a);
    let mut d = a + inv_phi * (b - a);
    let eval_d = |t: f64| -> Result<f64, CodecError> {
        let pt = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, geometry, t),
        )?)?;
        Ok(pt.map_or(f64::INFINITY, |p| p.get().distance(target)))
    };
    let mut fc = eval_d(c)?;
    let mut fd = eval_d(d)?;
    for _ in 0..GOLDEN_REFINE_ITERS {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - inv_phi * (b - a);
            fc = eval_d(c)?;
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + inv_phi * (b - a);
            fd = eval_d(d)?;
        }
    }
    Ok(0.5 * (a + b))
}

#[derive(Clone, Copy)]
struct PcurveSplitTarget<'ws, 'entry, 'idx, 'ir, 'ctx, 'surf> {
    ws: &'ws SewingWorkspace<'entry>,
    face_idx: usize,
    surface_id: &'surf SurfaceId,
    carrier_index: &'idx ModelIndex<'ir>,
    ctx: &'ctx DecodeContext<'ctx>,
}

/// Flattens a sequence of `PcurveUse`s into `(pcurve_id, u_start, u_end)` segments and slices them
/// strictly monotonically at the 3D breakpoints `points[0..=sub_count]`.
fn partition_pcurves_at_3d_points(
    target_ctx: PcurveSplitTarget<'_, '_, '_, '_, '_, '_>,
    uses: &[PcurveUse],
    points: &[Point3],
    tol: f64,
) -> Result<Option<Vec<Vec<PcurveUse>>>, CodecError> {
    if points.len() < 2 {
        return Ok(None);
    }
    let mut segs = Vec::with_capacity(uses.len());
    for u in uses {
        let Some(pcurve) = target_ctx.ws.pcurves.get(&u.pcurve) else {
            return Ok(None);
        };
        let Some([u0, u1]) = pcurve_use_range(u, pcurve) else {
            return Ok(None);
        };
        let mut samples = Vec::with_capacity(PCURVE_SCAN_SAMPLES + 1);
        for step in 0..=PCURVE_SCAN_SAMPLES {
            let uu = u0 + (u1 - u0) * count_to_f64(step)? / PCURVE_SCAN_SAMPLES_F64;
            let Some(pt) = eval_pcurve_pos(target_ctx, pcurve, uu)? else {
                return Ok(None);
            };
            samples.push((uu, pt));
        }
        segs.push((u.pcurve.clone(), u.isoparametric, u0, u1, samples));
    }

    // Track cursor as `(seg_idx, u_param)` strictly monotone along `segs`.
    let mut break_locs = Vec::with_capacity(points.len());
    break_locs.push((0usize, segs[0].2));
    let mut cursor_seg = 0usize;
    let mut cursor_u = segs[0].2;

    for target in &points[1..points.len() - 1] {
        // Coarse-scan precomputed polyline segments once and only refine the winning bracket.
        let mut best_bracket: Option<(usize, f64, f64, f64)> = None;
        for (s_idx, (_, _, u0, u1, samples)) in segs.iter().enumerate().skip(cursor_seg) {
            let forward = u1 >= u0;
            let span = (u1 - u0).abs();
            for win in samples.windows(2) {
                let (ua, pa) = win[0];
                let (ub, pb) = win[1];
                if s_idx == cursor_seg {
                    let max_end_past = if forward {
                        ub > cursor_u + EPS_PCURVE_SPAN_COMPARE * span
                    } else {
                        ub < cursor_u - EPS_PCURVE_SPAN_COMPARE * span
                    };
                    if !max_end_past {
                        continue;
                    }
                }
                let d = point_segment_distance(*target, pa, pb);
                if best_bracket.is_none_or(|(_, _, _, bd)| d < bd) {
                    let ta = if s_idx == cursor_seg {
                        if forward {
                            ua.max(cursor_u)
                        } else {
                            ua.min(cursor_u)
                        }
                    } else {
                        ua
                    };
                    best_bracket = Some((s_idx, ta, ub, d));
                }
            }
        }
        let Some((b_seg, ta, tb, _)) = best_bracket else {
            return Ok(None);
        };
        let pcurve = &target_ctx.ws.pcurves[&segs[b_seg].0];
        let b_u = refine_pcurve_closest_u(target_ctx, pcurve, ta, tb, *target)?;
        let Some(pt) = eval_pcurve_pos(target_ctx, pcurve, b_u)? else {
            return Ok(None);
        };
        if pt.distance(*target) > tol {
            return Ok(None);
        }
        break_locs.push((b_seg, b_u));
        cursor_seg = b_seg;
        cursor_u = b_u;
    }
    break_locs.push((segs.len() - 1, segs[segs.len() - 1].3));

    let mut slices = Vec::with_capacity(points.len() - 1);
    for w in break_locs.windows(2) {
        let (s_a, u_a) = w[0];
        let (s_b, u_b) = w[1];
        let mut sub_uses = Vec::new();
        for (s_idx, (pc_id, iso, full_0, full_1, _)) in
            segs.iter().enumerate().take(s_b + 1).skip(s_a)
        {
            let seg_start = if s_idx == s_a { u_a } else { *full_0 };
            let seg_end = if s_idx == s_b { u_b } else { *full_1 };
            if (seg_end - seg_start).abs() <= 1.0e-13 * (full_1 - full_0).abs().max(1.0) {
                continue;
            }
            let Ok(range) = DirectedParameterRange::new([seg_start, seg_end]) else {
                return Ok(None);
            };
            sub_uses.push(PcurveUse {
                pcurve: pc_id.clone(),
                isoparametric: *iso,
                parameter_range: Some(range),
            });
        }
        if sub_uses.is_empty() {
            return Ok(None);
        }
        slices.push(sub_uses);
    }
    Ok(Some(slices))
}

fn eval_pcurve_pos(
    target_ctx: PcurveSplitTarget<'_, '_, '_, '_, '_, '_>,
    pcurve: &Pcurve,
    u: f64,
) -> Result<Option<Point3>, CodecError> {
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(target_ctx.ctx, &pcurve.geometry, u),
    )?)?
    else {
        return Ok(None);
    };
    Ok(eval_surface_point(
        target_ctx.ws,
        target_ctx.face_idx,
        target_ctx.surface_id,
        target_ctx.carrier_index,
        uv.u,
        uv.v,
        target_ctx.ctx,
    )?
    .map(FinitePoint3::get))
}

fn refine_pcurve_closest_u(
    target_ctx: PcurveSplitTarget<'_, '_, '_, '_, '_, '_>,
    pcurve: &Pcurve,
    mut a: f64,
    mut b: f64,
    target: Point3,
) -> Result<f64, CodecError> {
    let inv_phi = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut c = b - inv_phi * (b - a);
    let mut d = a + inv_phi * (b - a);
    let eval_d = |u: f64| -> Result<f64, CodecError> {
        Ok(eval_pcurve_pos(target_ctx, pcurve, u)?.map_or(f64::INFINITY, |p| p.distance(target)))
    };
    let mut fc = eval_d(c)?;
    let mut fd = eval_d(d)?;
    for _ in 0..GOLDEN_REFINE_ITERS {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - inv_phi * (b - a);
            fc = eval_d(c)?;
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + inv_phi * (b - a);
            fd = eval_d(d)?;
        }
    }
    Ok(0.5 * (a + b))
}

struct EdgeDescriptor {
    edge_id: EdgeId,
    face_idx: usize,
    start: Point3,
    end: Point3,
    samples: Vec<Point3>,
    length: f64,
    tol: f64,
    closed: bool,
    aabb_min: [f64; 3],
    aabb_max: [f64; 3],
}

#[derive(Clone)]
struct EdgeMerge {
    keep_edge: EdgeId,
    drop_edge: EdgeId,
    opposite_dir: bool,
}

const EDGE_SAMPLE_PARALLEL_THRESHOLD: usize = 64;
const EDGE_SAMPLE_CHUNK: usize = 32;

fn sample_edge_descriptor(
    ws: &SewingWorkspace<'_>,
    carrier_index: &ModelIndex<'_>,
    edge_id: &EdgeId,
    edge: &Edge,
    ctx: &DecodeContext<'_>,
) -> Result<Option<EdgeDescriptor>, CodecError> {
    let Some(ends) = &edge.ends else {
        return Ok(None);
    };
    let Some(coedge_id) = ws.coedge_by_edge.get(edge_id) else {
        return Ok(None);
    };
    let Some(coedge) = ws.coedges.get(coedge_id) else {
        return Ok(None);
    };
    let Some(&face_idx) = ws.face_by_loop.get(&coedge.owner_loop) else {
        return Ok(None);
    };
    let surface_id = &ws.faces[&ws.face_slots[face_idx].face_id].surface;
    let (Some(p_start), Some(p_end)) = (ws.vertex_point(&ends.start), ws.vertex_point(&ends.end))
    else {
        return Ok(None);
    };
    let mut samples = Vec::with_capacity(EDGE_SAMPLES + 1);
    let eval_target = EdgeEvalTarget {
        ws,
        face_idx,
        edge,
        coedge,
        surface_id,
        carrier_index,
    };
    for step in 0..=EDGE_SAMPLES {
        let frac = count_to_f64(step)? / EDGE_SAMPLES_F64;
        let Some(pt) = eval_edge_point(eval_target, frac, ctx)? else {
            samples.clear();
            break;
        };
        samples.push(pt);
    }
    if samples.len() < 2 {
        return Ok(None);
    }
    let length: f64 = samples.windows(2).map(|w| w[0].distance(w[1])).sum();
    if !length.is_finite() || length <= EPS_ZERO_LENGTH_MM {
        return Ok(None);
    }
    let v_tol = ws.vertices[&ends.start]
        .tolerance
        .map_or(0.0, PositiveLength::get)
        .max(
            ws.vertices[&ends.end]
                .tolerance
                .map_or(0.0, PositiveLength::get),
        );
    let e_tol = edge.tolerance.map_or(0.0, PositiveLength::get);
    let tol = e_tol
        .max(v_tol)
        .max(ws.face_slots[face_idx].tolerance)
        .max(MIN_SEW_TOLERANCE_MM)
        .min(length * EDGE_SNAP_LENGTH_FRACTION);
    let closed = ends.start == ends.end || p_start.distance(p_end) <= tol;
    let (mut min_xyz, mut max_xyz) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for &p in &samples {
        min_xyz[0] = min_xyz[0].min(p.x);
        min_xyz[1] = min_xyz[1].min(p.y);
        min_xyz[2] = min_xyz[2].min(p.z);
        max_xyz[0] = max_xyz[0].max(p.x);
        max_xyz[1] = max_xyz[1].max(p.y);
        max_xyz[2] = max_xyz[2].max(p.z);
    }
    Ok(Some(EdgeDescriptor {
        edge_id: edge_id.clone(),
        face_idx,
        start: p_start,
        end: p_end,
        samples,
        length,
        tol,
        closed,
        aabb_min: min_xyz,
        aabb_max: max_xyz,
    }))
}

fn match_and_merge_edges(
    ws: &mut SewingWorkspace<'_>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<EdgeMerge>, CodecError> {
    let mut descs = Vec::new();
    if ws.edges.len() < EDGE_SAMPLE_PARALLEL_THRESHOLD {
        for (edge_id, edge) in &ws.edges {
            if let Some(desc) = sample_edge_descriptor(ws, carrier_index, edge_id, edge, ctx)? {
                descs.push(desc);
            }
        }
    } else {
        let edge_items: Vec<(&EdgeId, &Edge)> = ws.edges.iter().collect();
        let chunks: Vec<&[(&EdgeId, &Edge)]> = edge_items.chunks(EDGE_SAMPLE_CHUNK).collect();
        let results = ctx.map_ordered(&chunks, |ctx, chunk| {
            chunk
                .iter()
                .map(|&(edge_id, edge)| {
                    sample_edge_descriptor(ws, carrier_index, edge_id, edge, ctx)
                })
                .collect::<Result<Vec<_>, CodecError>>()
        });
        for chunk_result in results {
            for desc in chunk_result?.into_iter().flatten() {
                descs.push(desc);
            }
        }
    }

    // Sort by minimum X coordinate and sweep only overlapping AABBs within max tolerance.
    descs.sort_by(|a, b| a.aabb_min[0].total_cmp(&b.aabb_min[0]));
    let max_tol = descs.iter().map(|d| d.tol).fold(0.0_f64, f64::max);

    // Build all valid candidate edge-pair matches `(i, j, opposite_dir)`.
    let mut adj: Vec<Vec<(usize, bool)>> = vec![Vec::new(); descs.len()];
    for i in 0..descs.len() {
        let reach_x = descs[i].aabb_max[0] + max_tol;
        for j in (i + 1)..descs.len() {
            if descs[j].aabb_min[0] > reach_x {
                break;
            }
            if descs[i].face_idx == descs[j].face_idx {
                continue;
            }
            if descs[i].aabb_max[1] + max_tol < descs[j].aabb_min[1]
                || descs[j].aabb_max[1] + max_tol < descs[i].aabb_min[1]
                || descs[i].aabb_max[2] + max_tol < descs[j].aabb_min[2]
                || descs[j].aabb_max[2] + max_tol < descs[i].aabb_min[2]
            {
                continue;
            }
            if let Some(opp) = edges_match(&descs[i], &descs[j]) {
                adj[i].push((j, opp));
                adj[j].push((i, opp));
            }
        }
    }

    let mut matched = vec![false; descs.len()];
    let mut accepted = Vec::<(usize, usize, bool)>::new();

    // Pass 1: unambiguous degree-2 mutual matches (`adj[i] == [(j, opp)]` and `adj[j] == [(i, opp)]`).
    for i in 0..descs.len() {
        if matched[i] || adj[i].len() != 1 {
            continue;
        }
        let (j, opp) = adj[i][0];
        if !matched[j] && adj[j].len() == 1 && adj[j][0].0 == i {
            matched[i] = true;
            matched[j] = true;
            accepted.push((i, j, opp));
        }
    }

    // Pass 2: if >2 edges meet geometrically (for example, two distinct shells touching along a
    // shared edge), pair remaining edges only within the SAME Pass-1 connected face component.
    if adj
        .iter()
        .enumerate()
        .any(|(i, nbrs)| !matched[i] && !nbrs.is_empty())
    {
        let mut face_parent: Vec<usize> = (0..ws.face_slots.len()).collect();
        for &(i, j, _) in &accepted {
            uf_union(&mut face_parent, descs[i].face_idx, descs[j].face_idx);
        }
        for i in 0..descs.len() {
            if matched[i] {
                continue;
            }
            let comp_i = uf_find(&mut face_parent, descs[i].face_idx);
            let same_comp: Vec<(usize, bool)> = adj[i]
                .iter()
                .copied()
                .filter(|(j, _)| {
                    !matched[*j] && uf_find(&mut face_parent, descs[*j].face_idx) == comp_i
                })
                .collect();
            if same_comp.len() == 1 {
                let (j, opp) = same_comp[0];
                matched[i] = true;
                matched[j] = true;
                accepted.push((i, j, opp));
            }
        }
    }

    if accepted.is_empty() {
        return Ok(Vec::new());
    }

    // Union-find vertices across accepted edge merges, keeping `keep_edge` preferring 3D curves.
    let mut v_idx_map: HashMap<VertexId, usize> = HashMap::new();
    let mut v_ids: Vec<VertexId> = ws.vertices.keys().cloned().collect();
    for (idx, id) in v_ids.iter().enumerate() {
        v_idx_map.insert(id.clone(), idx);
    }
    let mut v_parent: Vec<usize> = (0..v_ids.len()).collect();
    let mut merges = Vec::with_capacity(accepted.len());

    for (i, j, opp) in accepted {
        let e_i = &ws.edges[&descs[i].edge_id];
        let e_j = &ws.edges[&descs[j].edge_id];
        let (keep_idx, drop_idx) = if matches!(e_i.carrier, EdgeCarrier::Free)
            && !matches!(e_j.carrier, EdgeCarrier::Free)
        {
            (j, i)
        } else {
            (i, j)
        };
        let keep_edge = &ws.edges[&descs[keep_idx].edge_id];
        let drop_edge = &ws.edges[&descs[drop_idx].edge_id];
        if let (Some(ka), Some(da)) = (&keep_edge.ends, &drop_edge.ends) {
            if opp {
                uf_union(&mut v_parent, v_idx_map[&ka.start], v_idx_map[&da.end]);
                uf_union(&mut v_parent, v_idx_map[&ka.end], v_idx_map[&da.start]);
            } else {
                uf_union(&mut v_parent, v_idx_map[&ka.start], v_idx_map[&da.start]);
                uf_union(&mut v_parent, v_idx_map[&ka.end], v_idx_map[&da.end]);
            }
        }
        merges.push(EdgeMerge {
            keep_edge: descs[keep_idx].edge_id.clone(),
            drop_edge: descs[drop_idx].edge_id.clone(),
            opposite_dir: opp,
        });
    }

    // Canonicalize each merged vertex cluster to the centroid of its members and update tolerances.
    let mut cluster_members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..v_ids.len() {
        let root = uf_find(&mut v_parent, idx);
        cluster_members.entry(root).or_default().push(idx);
    }
    let mut vertex_remap: HashMap<VertexId, VertexId> = HashMap::new();
    for members in cluster_members.values() {
        if members.len() <= 1 {
            continue;
        }
        let mut positions = Vec::with_capacity(members.len());
        let mut max_tol = 0.0_f64;
        for &m in members {
            let vid = &v_ids[m];
            if let Some(pos) = ws.vertex_point(vid) {
                positions.push(pos);
            }
            if let Some(tol) = ws.vertices[vid].tolerance {
                max_tol = max_tol.max(tol.get());
            }
        }
        let inv = 1.0 / count_to_f64(positions.len())?;
        let centroid = Point3::new(
            positions.iter().map(|p| p.x).sum::<f64>() * inv,
            positions.iter().map(|p| p.y).sum::<f64>() * inv,
            positions.iter().map(|p| p.z).sum::<f64>() * inv,
        );
        let max_dev = positions
            .iter()
            .map(|p| p.distance(centroid))
            .fold(0.0_f64, f64::max);
        let final_tol = max_tol.max(max_dev + EPS_TOLERANCE_MARGIN_MM);

        let canonical_vid = v_ids[members[0]].clone();
        let canonical_pid = ws.vertices[&canonical_vid].point.clone();
        if let Some(finite_centroid) = FinitePoint3::new(centroid) {
            if let Some(pt) = ws.points.get_mut(&canonical_pid) {
                *pt = Point::new(canonical_pid.clone(), finite_centroid, None);
            }
        }
        if let Some(vx) = ws.vertices.get_mut(&canonical_vid) {
            vx.tolerance =
                PositiveReal::new(final_tol).map(PositiveLength::from_assigned_positive_real);
        }
        for &m in members {
            let vid = &v_ids[m];
            vertex_remap.insert(vid.clone(), canonical_vid.clone());
            if *vid != canonical_vid {
                let old_pid = ws.vertices[vid].point.clone();
                ws.vertices.remove(vid);
                ws.points.remove(&old_pid);
            }
        }
    }

    for edge in ws.edges.values_mut() {
        if let Some(ends) = &mut edge.ends {
            if let Some(mapped) = vertex_remap.get(&ends.start) {
                ends.start = mapped.clone();
            }
            if let Some(mapped) = vertex_remap.get(&ends.end) {
                ends.end = mapped.clone();
            }
        }
    }
    for slot in &mut ws.face_slots {
        for deriv in &mut slot.derivations {
            if let Some(mapped) = vertex_remap.get(&deriv.vertex) {
                deriv.vertex = mapped.clone();
            }
        }
    }
    v_ids.clear();

    // Link merged coedge rings and widen canonical edge tolerances to cover curve/pcurve mismatch.
    for merge in &merges {
        let Some(ce_keep_id) = ws.coedge_by_edge.get(&merge.keep_edge).cloned() else {
            continue;
        };
        let Some(ce_drop_id) = ws.coedge_by_edge.get(&merge.drop_edge).cloned() else {
            continue;
        };
        if let Some(ce_keep) = ws.coedges.get_mut(&ce_keep_id) {
            ce_keep.radial_next = ce_drop_id.clone();
        }
        if let Some(ce_drop) = ws.coedges.get_mut(&ce_drop_id) {
            ce_drop.edge = merge.keep_edge.clone();
            ce_drop.radial_next = ce_keep_id.clone();
            if merge.opposite_dir {
                ce_drop.sense = flip_sense(ce_drop.sense);
            }
        }
        let drop_tol = ws
            .edges
            .get(&merge.drop_edge)
            .and_then(|e| e.tolerance)
            .map_or(0.0, PositiveLength::get);
        let deviation = measure_shared_edge_deviation(
            ws,
            &merge.keep_edge,
            &ce_keep_id,
            &ce_drop_id,
            carrier_index,
            ctx,
        )?;
        if let Some(keep_edge) = ws.edges.get_mut(&merge.keep_edge) {
            let cur_tol = keep_edge.tolerance.map_or(0.0, PositiveLength::get);
            let combined = cur_tol
                .max(drop_tol)
                .max(deviation + EPS_TOLERANCE_MARGIN_MM);
            keep_edge.tolerance =
                PositiveReal::new(combined).map(PositiveLength::from_assigned_positive_real);
        }
        ws.edges.remove(&merge.drop_edge);
        ws.coedge_by_edge.remove(&merge.drop_edge);
    }

    Ok(merges)
}

fn measure_shared_edge_deviation(
    ws: &SewingWorkspace<'_>,
    edge_id: &EdgeId,
    ce_a_id: &CoedgeId,
    ce_b_id: &CoedgeId,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<f64, CodecError> {
    let Some(edge) = ws.edges.get(edge_id) else {
        return Ok(0.0);
    };
    let Some(ends) = &edge.ends else {
        return Ok(0.0);
    };
    let (Some(p_start), Some(p_end)) = (ws.vertex_point(&ends.start), ws.vertex_point(&ends.end))
    else {
        return Ok(0.0);
    };
    let mut max_dev = 0.0_f64;
    if let (Some(curve_id), Some(range)) = (edge.curve(), edge.param_range()) {
        if let Some(curve) =
            carrier_index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
        {
            let [t0, t1] = range.get();
            if let Some(c0) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t0),
            )?)? {
                max_dev = max_dev.max(c0.get().distance(p_start));
            }
            if let Some(c1) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t1),
            )?)? {
                max_dev = max_dev.max(c1.get().distance(p_end));
            }
        }
    }
    for ce_id in [ce_a_id, ce_b_id] {
        let Some(ce) = ws.coedges.get(ce_id) else {
            continue;
        };
        if ce.pcurves.is_empty() {
            continue;
        }
        let Some(&face_idx) = ws.face_by_loop.get(&ce.owner_loop) else {
            continue;
        };
        let surface_id = &ws.faces[&ws.face_slots[face_idx].face_id].surface;
        let (expected_first, expected_last) = if ce.sense == Sense::Reversed {
            (p_end, p_start)
        } else {
            (p_start, p_end)
        };
        if let Some(first_use) = ce.pcurves.first() {
            if let Some(pcurve) = ws.pcurves.get(&first_use.pcurve) {
                if let Some([u0, _]) = pcurve_use_range(first_use, pcurve) {
                    if let Some(pt) = eval_pcurve_use_point(
                        ws,
                        face_idx,
                        surface_id,
                        first_use,
                        u0,
                        carrier_index,
                        ctx,
                    )? {
                        max_dev = max_dev.max(pt.distance(expected_first));
                    }
                }
            }
        }
        if let Some(last_use) = ce.pcurves.last() {
            if let Some(pcurve) = ws.pcurves.get(&last_use.pcurve) {
                if let Some([_, u1]) = pcurve_use_range(last_use, pcurve) {
                    if let Some(pt) = eval_pcurve_use_point(
                        ws,
                        face_idx,
                        surface_id,
                        last_use,
                        u1,
                        carrier_index,
                        ctx,
                    )? {
                        max_dev = max_dev.max(pt.distance(expected_last));
                    }
                }
            }
        }
    }
    Ok(max_dev)
}

fn edges_match(left: &EdgeDescriptor, right: &EdgeDescriptor) -> Option<bool> {
    let tol = left
        .tol
        .max(right.tol)
        .min(left.length.min(right.length) * EDGE_SNAP_LENGTH_FRACTION);
    let same_ends = left.start.distance(right.start) <= tol && left.end.distance(right.end) <= tol;
    let opp_ends = left.start.distance(right.end) <= tol && left.end.distance(right.start) <= tol;
    if !same_ends && !opp_ends {
        return None;
    }

    let curves_agree = |reversed: bool| -> bool {
        let mut right_poly = right.samples.clone();
        if reversed {
            right_poly.reverse();
        }
        // Check directional order on closed edges so midpoint aligns in the same traversal.
        if left.closed || right.closed {
            let mid_l = left.samples[left.samples.len() / 2];
            let mid_r = right_poly[right_poly.len() / 2];
            let q1_l = left.samples[left.samples.len() / 4];
            let q1_r = right_poly[right_poly.len() / 4];
            if mid_l.distance(mid_r) > tol && q1_l.distance(q1_r) > tol {
                // Fall back to dense Hausdorff check; opposite direction on closed edge
                // swaps quarter points `q1` and `q3`.
                let q3_r = right_poly[(right_poly.len() * 3) / 4];
                if q1_l.distance(q1_r) > q1_l.distance(q3_r) {
                    return false;
                }
            }
        }
        samples_within_polyline(&left.samples, &right_poly, tol)
            && samples_within_polyline(&right_poly, &left.samples, tol)
    };

    if same_ends && opp_ends {
        if curves_agree(true) {
            return Some(true);
        }
        if curves_agree(false) {
            return Some(false);
        }
        None
    } else if opp_ends {
        curves_agree(true).then_some(true)
    } else {
        curves_agree(false).then_some(false)
    }
}

fn samples_within_polyline(samples: &[Point3], polyline: &[Point3], tol: f64) -> bool {
    for &p in samples {
        let mut min_dist = f64::INFINITY;
        for w in polyline.windows(2) {
            min_dist = min_dist.min(point_segment_distance(p, w[0], w[1]));
            if min_dist <= tol {
                break;
            }
        }
        if min_dist > tol {
            return false;
        }
    }
    true
}

fn point_segment_distance(p: Point3, a: Point3, b: Point3) -> f64 {
    let ab = b.vector_from(a);
    let ap = p.vector_from(a);
    let denom = ab.dot(ab);
    if denom <= 0.0 {
        return p.distance(a);
    }
    let t = (ap.dot(ab) / denom).clamp(0.0, 1.0);
    let proj = Point3::new(a.x + ab.x * t, a.y + ab.y * t, a.z + ab.z * t);
    p.distance(proj)
}

fn connected_face_components(ws: &SewingWorkspace<'_>) -> Vec<Vec<usize>> {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); ws.face_slots.len()];
    let mut faces_by_edge: HashMap<&EdgeId, Vec<usize>> = HashMap::new();
    for ce in ws.coedges.values() {
        if let Some(&f_idx) = ws.face_by_loop.get(&ce.owner_loop) {
            faces_by_edge.entry(&ce.edge).or_default().push(f_idx);
        }
    }
    for inc in faces_by_edge.values() {
        for w in inc.windows(2) {
            if w[0] != w[1] {
                adj[w[0]].push(w[1]);
                adj[w[1]].push(w[0]);
            }
        }
    }
    let mut visited = vec![false; ws.face_slots.len()];
    let mut comps = Vec::new();
    for start in 0..ws.face_slots.len() {
        if visited[start] {
            continue;
        }
        let mut comp = Vec::new();
        let mut queue = VecDeque::new();
        visited[start] = true;
        queue.push_back(start);
        while let Some(u) = queue.pop_front() {
            comp.push(u);
            for &v in &adj[u] {
                if !visited[v] {
                    visited[v] = true;
                    queue.push_back(v);
                }
            }
        }
        comp.sort_unstable();
        comps.push(comp);
    }
    comps
}

fn face_has_sewn_edge(ws: &SewingWorkspace<'_>, face_idx: usize) -> bool {
    for lp_id in &ws.face_slots[face_idx].loop_ids {
        if let Some(lp) = ws.loops.get(lp_id) {
            if let LoopBoundary::Ring(ring) = &lp.boundary {
                for ce_id in ring.coedges() {
                    if let Some(ce) = ws.coedges.get(ce_id) {
                        if ce.radial_next != *ce_id {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

fn build_multi_group<'entry>(
    ws: &mut SewingWorkspace<'entry>,
    component: &[usize],
    snapshot_slots: &mut [Option<FallbackSnapshot<'entry>>],
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<SewnGroup<'entry>, CodecError> {
    let coedges_by_edge = collect_component_edge_coedges(ws, component);
    let closed_manifold =
        !coedges_by_edge.is_empty() && coedges_by_edge.values().all(|list| list.len() == 2);

    let orientable = propagate_orientation_bfs(ws, component, &coedges_by_edge);
    let mut is_solid = false;
    if closed_manifold && orientable {
        let vol6 = component_signed_volume6(ws, component, carrier_index, ctx)?;
        if let Some(vol6) = vol6 {
            if vol6.abs() > MIN_SOLID_VOLUME6_MM3 {
                if vol6 < 0.0 {
                    for &f_idx in component {
                        flip_face_orientation(ws, f_idx);
                    }
                }
                is_solid = true;
            }
        }
    }

    let anchor_sequence = component
        .iter()
        .map(|&idx| ws.face_slots[idx].entry.sequence)
        .min()
        .unwrap_or(0);
    let anchor_stem = crate::ids::Stem::directory(anchor_sequence);
    let body_id = crate::ids::body(&anchor_stem);

    let draft = assemble_component_draft(
        ws,
        component,
        &anchor_stem,
        if is_solid {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        },
        ctx,
    )?;
    let sheet_fallback = if is_solid {
        Some(Box::new(assemble_component_draft(
            ws,
            component,
            &anchor_stem,
            BodyKind::Sheet,
            ctx,
        )?))
    } else {
        None
    };

    let mut faces = Vec::with_capacity(component.len());
    let mut derivations_by_vertex: BTreeMap<VertexId, BoundaryVertexDerivation> = BTreeMap::new();
    let mut dependencies = Vec::new();
    let mut fallback_singles = Vec::with_capacity(component.len());
    for &idx in component {
        faces.push(ws.face_slots[idx].entry);
        for deriv in &ws.face_slots[idx].derivations {
            match derivations_by_vertex.get_mut(&deriv.vertex) {
                Some(existing) => {
                    existing.tolerance = existing.tolerance.max(deriv.tolerance);
                    existing
                        .source_endpoints
                        .extend(deriv.source_endpoints.iter().cloned());
                }
                None => {
                    let mut entry_deriv = deriv.clone();
                    if let Some(pos) = ws.vertex_point(&entry_deriv.vertex) {
                        if let Some(finite_pos) = FinitePoint3::new(pos) {
                            entry_deriv.representative = finite_pos;
                        }
                    }
                    if let Some(tol) = ws
                        .vertices
                        .get(&entry_deriv.vertex)
                        .and_then(|v| v.tolerance)
                    {
                        entry_deriv.tolerance = entry_deriv.tolerance.max(tol.get());
                    }
                    derivations_by_vertex.insert(entry_deriv.vertex.clone(), entry_deriv);
                }
            }
        }
        dependencies.extend(ws.face_slots[idx].dependencies.iter().copied());
        if let Some(snap) = snapshot_slots[idx].take() {
            fallback_singles.push(snap.into_staged()?);
        }
    }
    let derivations: Vec<BoundaryVertexDerivation> = derivations_by_vertex.into_values().collect();

    Ok(SewnGroup::Multi {
        anchor_sequence,
        body_id,
        faces,
        draft,
        sheet_fallback,
        derivations,
        dependencies,
        fallback_singles,
    })
}

fn collect_component_edge_coedges(
    ws: &SewingWorkspace<'_>,
    component: &[usize],
) -> BTreeMap<EdgeId, Vec<(usize, CoedgeId)>> {
    let mut by_edge: BTreeMap<EdgeId, Vec<(usize, CoedgeId)>> = BTreeMap::new();
    for &f_idx in component {
        for lp_id in &ws.face_slots[f_idx].loop_ids {
            if let Some(lp) = ws.loops.get(lp_id) {
                if let LoopBoundary::Ring(ring) = &lp.boundary {
                    for ce_id in ring.coedges() {
                        if let Some(ce) = ws.coedges.get(ce_id) {
                            by_edge
                                .entry(ce.edge.clone())
                                .or_default()
                                .push((f_idx, ce_id.clone()));
                        }
                    }
                }
            }
        }
    }
    by_edge
}

fn propagate_orientation_bfs(
    ws: &mut SewingWorkspace<'_>,
    component: &[usize],
    coedges_by_edge: &BTreeMap<EdgeId, Vec<(usize, CoedgeId)>>,
) -> bool {
    let mut adj: HashMap<usize, Vec<(usize, CoedgeId, CoedgeId)>> = HashMap::new();
    for list in coedges_by_edge.values() {
        if list.len() != 2 {
            continue;
        }
        let (f0, ref c0) = list[0];
        let (f1, ref c1) = list[1];
        if f0 != f1 {
            adj.entry(f0)
                .or_default()
                .push((f1, c0.clone(), c1.clone()));
            adj.entry(f1)
                .or_default()
                .push((f0, c1.clone(), c0.clone()));
        }
    }

    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(component[0]);
    queue.push_back(component[0]);

    while let Some(u) = queue.pop_front() {
        let Some(neighbors) = adj.get(&u) else {
            continue;
        };
        for (v, cu_id, cv_id) in neighbors {
            if visited.contains(v) {
                continue;
            }
            if ws.coedges[cu_id].sense == ws.coedges[cv_id].sense {
                flip_face_orientation(ws, *v);
            }
            visited.insert(*v);
            queue.push_back(*v);
        }
    }

    // Verify all manifold edges have opposite coedge senses after BFS.
    for list in coedges_by_edge.values() {
        if list.len() == 2 && list[0].0 != list[1].0 {
            let s0 = ws.coedges[&list[0].1].sense;
            let s1 = ws.coedges[&list[1].1].sense;
            if s0 == s1 {
                return false;
            }
        }
    }
    true
}

fn flip_face_orientation(ws: &mut SewingWorkspace<'_>, face_idx: usize) {
    let face_id = ws.face_slots[face_idx].face_id.clone();
    if let Some(face) = ws.faces.get_mut(&face_id) {
        face.sense = flip_sense(face.sense);
    }
    let loop_ids = ws.face_slots[face_idx].loop_ids.clone();
    for lp_id in loop_ids {
        let Some(lp) = ws.loops.get_mut(&lp_id) else {
            continue;
        };
        if let LoopBoundary::Ring(ring) = &lp.boundary {
            let mut reversed_coedges = ring.coedges().to_vec();
            reversed_coedges.reverse();
            for ce_id in &reversed_coedges {
                let Some(ce) = ws.coedges.get_mut(ce_id) else {
                    continue;
                };
                ce.sense = flip_sense(ce.sense);
                ce.pcurves.reverse();
                for pu in &mut ce.pcurves {
                    if let Some(pc) = ws.pcurves.get(&pu.pcurve) {
                        if let Some([a, b]) = pcurve_use_range(pu, pc) {
                            pu.parameter_range = DirectedParameterRange::new([b, a]).ok();
                        }
                    }
                }
            }
            if let Ok(new_ring) = LoopRing::new(reversed_coedges, ring.vertex_uses().to_vec()) {
                lp.boundary = LoopBoundary::Ring(new_ring);
            }
        }
    }
}

fn component_signed_volume6(
    ws: &SewingWorkspace<'_>,
    component: &[usize],
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    // Anchor origin near first vertex to preserve floating-point precision far from (0,0,0).
    let mut origin: Option<Point3> = None;
    let mut total_vol6 = 0.0_f64;

    for &f_idx in component {
        let face = &ws.faces[&ws.face_slots[f_idx].face_id];
        let mut loop_polylines = Vec::new();
        let mut uv_sum = [0.0_f64; 2];
        let mut uv_count = 0usize;

        for lp_id in &ws.face_slots[f_idx].loop_ids {
            let Some(lp) = ws.loops.get(lp_id) else {
                return Ok(None);
            };
            let LoopBoundary::Ring(ring) = &lp.boundary else {
                return Ok(None);
            };
            let mut poly = Vec::new();
            for ce_id in ring.coedges() {
                let ce = &ws.coedges[ce_id];
                let edge = &ws.edges[&ce.edge];
                let eval_target = EdgeEvalTarget {
                    ws,
                    face_idx: f_idx,
                    edge,
                    coedge: ce,
                    surface_id: &face.surface,
                    carrier_index,
                };
                for step in 0..EDGE_SAMPLES {
                    let frac_raw = count_to_f64(step)? / EDGE_SAMPLES_F64;
                    let frac = if ce.sense == Sense::Reversed {
                        1.0 - frac_raw
                    } else {
                        frac_raw
                    };
                    let Some(pt) = eval_edge_point(eval_target, frac, ctx)? else {
                        return Ok(None);
                    };
                    if origin.is_none() {
                        origin = Some(pt);
                    }
                    poly.push(pt);
                }
                for pu in &ce.pcurves {
                    if let Some(pc) = ws.pcurves.get(&pu.pcurve) {
                        if let Some([u0, u1]) = pcurve_use_range(pu, pc) {
                            let um = 0.5 * (u0 + u1);
                            if let Some(uv) =
                                finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, &pc.geometry, um),
                                )?)?
                            {
                                uv_sum[0] += uv.u;
                                uv_sum[1] += uv.v;
                                uv_count += 1;
                            }
                        }
                    }
                }
            }
            if poly.len() < 3 {
                return Ok(None);
            }
            loop_polylines.push(poly);
        }

        let Some(ref_origin) = origin else {
            return Ok(None);
        };
        let mut apex: Option<Point3> = None;
        if uv_count > 0 {
            let uv_count_f64 = count_to_f64(uv_count)?;
            let u_avg = uv_sum[0] / uv_count_f64;
            let v_avg = uv_sum[1] / uv_count_f64;
            apex = eval_surface_point(ws, f_idx, &face.surface, carrier_index, u_avg, v_avg, ctx)?
                .map(FinitePoint3::get);
        }
        let apex = match apex {
            Some(pt) => pt,
            None => {
                let first = &loop_polylines[0];
                let inv = 1.0 / count_to_f64(first.len())?;
                Point3::new(
                    first.iter().map(|p| p.x).sum::<f64>() * inv,
                    first.iter().map(|p| p.y).sum::<f64>() * inv,
                    first.iter().map(|p| p.z).sum::<f64>() * inv,
                )
            }
        };
        let pa = apex.vector_from(ref_origin);
        for poly in loop_polylines {
            for k in 0..poly.len() {
                let q0 = poly[k].vector_from(ref_origin);
                let q1 = poly[(k + 1) % poly.len()].vector_from(ref_origin);
                total_vol6 += pa.dot(q0.cross(q1));
            }
        }
    }

    Ok(total_vol6.is_finite().then_some(total_vol6))
}

fn assemble_component_draft(
    ws: &SewingWorkspace<'_>,
    component: &[usize],
    anchor_stem: &crate::ids::Stem,
    kind: BodyKind,
    ctx: &DecodeContext<'_>,
) -> Result<ModelDraft, CodecError> {
    let mut draft = ModelDraft::new();
    let body_id = crate::ids::body(anchor_stem);
    let region_id = crate::ids::region(anchor_stem);
    let shell_id = crate::ids::shell(anchor_stem);

    let mut used_loops = BTreeSet::new();
    let mut used_coedges = BTreeSet::new();
    let mut used_edges = BTreeSet::new();
    let mut used_vertices = BTreeSet::new();
    let mut used_points = BTreeSet::new();
    let mut used_pcurves = BTreeSet::new();

    for &f_idx in component {
        for (sid, surf) in &ws.face_slots[f_idx].extra_surfaces {
            draft.geometry_mut().surfaces.push(surf.clone());
            if let Some(ps) = ws.face_slots[f_idx].extra_procedural_surfaces.get(sid) {
                ctx.charge_entities(1, "iges_geometry_trimming")?;
                draft
                    .geometry_mut()
                    .add_procedural_surface(sid, ps.clone())
                    .map_err(|err| {
                        CodecError::malformed(format!(
                            "failed to attach derived procedural surface: {err}"
                        ))
                    })?;
            }
        }
        let mut face = ws.faces[&ws.face_slots[f_idx].face_id].clone();
        face.shell = shell_id.clone();
        ctx.charge_entities(1, "iges_geometry_trimming")?;
        draft.geometry_mut().faces.push(face);

        for lp_id in &ws.face_slots[f_idx].loop_ids {
            if !used_loops.insert(lp_id.clone()) {
                continue;
            }
            let lp = ws.loops[lp_id].clone();
            if let LoopBoundary::Ring(ref ring) = lp.boundary {
                for ce_id in ring.coedges() {
                    if used_coedges.insert(ce_id.clone()) {
                        let ce = &ws.coedges[ce_id];
                        if used_edges.insert(ce.edge.clone()) {
                            let edge = &ws.edges[&ce.edge];
                            if let Some(ref ends) = edge.ends {
                                for vid in [&ends.start, &ends.end] {
                                    if used_vertices.insert(vid.clone()) {
                                        let vx = &ws.vertices[vid];
                                        if used_points.insert(vx.point.clone()) {
                                            ctx.charge_entities(1, "iges_geometry_trimming")?;
                                            draft
                                                .geometry_mut()
                                                .points
                                                .push(ws.points[&vx.point].clone());
                                        }
                                        ctx.charge_entities(1, "iges_geometry_trimming")?;
                                        draft.geometry_mut().vertices.push(vx.clone());
                                    }
                                }
                            }
                            ctx.charge_entities(1, "iges_geometry_trimming")?;
                            draft.geometry_mut().edges.push(edge.clone());
                        }
                        for pu in &ce.pcurves {
                            if used_pcurves.insert(pu.pcurve.clone()) {
                                ctx.charge_entities(1, "iges_geometry_trimming")?;
                                draft
                                    .geometry_mut()
                                    .pcurves
                                    .push(ws.pcurves[&pu.pcurve].clone());
                            }
                        }
                        ctx.charge_entities(1, "iges_geometry_trimming")?;
                        draft.geometry_mut().coedges.push(ce.clone());
                    }
                }
            }
            ctx.charge_entities(1, "iges_geometry_trimming")?;
            draft.geometry_mut().loops.push(lp);
        }
    }

    ctx.charge_entities(1, "iges_geometry_trimming")?;
    draft
        .geometry_mut()
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ctx.charge_entities(1, "iges_geometry_trimming")?;
    draft
        .geometry_mut()
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ctx.charge_entities(1, "iges_geometry_trimming")?;
    draft.geometry_mut().bodies.push(Body {
        id: body_id,
        kind,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    draft.model_mut().finalize();
    Ok(draft)
}

const fn flip_sense(sense: Sense) -> Sense {
    match sense {
        Sense::Forward => Sense::Reversed,
        Sense::Reversed => Sense::Forward,
    }
}

fn uf_find(parent: &mut [usize], mut idx: usize) -> usize {
    while parent[idx] != idx {
        parent[idx] = parent[parent[idx]];
        idx = parent[idx];
    }
    idx
}

fn uf_union(parent: &mut [usize], a: usize, b: usize) {
    let ra = uf_find(parent, a);
    let rb = uf_find(parent, b);
    if ra != rb {
        parent[rb] = ra;
    }
}
