// SPDX-License-Identifier: Apache-2.0
//! Deterministic tolerance-based edge splitting, face sewing, and solid shell
//! orientation for decoded IGES trimmed and bounded surfaces.

use super::super::geometry::BoundaryVertexDerivation;
use crate::directory::DirectoryEntry;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::draft::ModelDraft;
use cadmpeg_ir::eval::{finite_or_refusal, ModelSurfaceEvaluator};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, FaceId, LoopId, PcurveId, PointId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{PositiveLength, PositiveReal};
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::shell_volume::{mean_chart_point, ShellVolume};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, Loop, LoopBoundary, LoopRing,
    PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::OnceLock;

mod inside;
mod track;

use inside::RingedFace;
use track::{
    along, count_to_f64, near_chord, nearest_on_segment, point_segment_distance, EdgeTrack,
    FaceCarrier, LiftedPart, Place, Polyline, Search, Step,
};

const MIN_SEW_TOLERANCE_MM: f64 = 1.0e-6;
const EDGE_SNAP_LENGTH_FRACTION: f64 = 0.25;
const EDGE_SAMPLES: usize = 12;
const EDGE_SAMPLES_F64: f64 = 12.0;
const KINK_ANGLE_COS_THRESHOLD: f64 = 0.999_999; // ~0.08 deg turn marks a C0 corner.
const MIN_SOLID_VOLUME_MM3: f64 = 1.0e-12 / 6.0;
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

    /// The surface of a face, to evaluate it. A surface that the face has for
    /// itself bounds a shared one, which has the same points.
    fn face_carrier<'a, 'ir>(
        &'a self,
        carrier_index: &'a ModelIndex<'ir>,
        face_idx: usize,
    ) -> Option<FaceCarrier<'a, 'ir>> {
        let slot = &self.face_slots[face_idx];
        let id = &self.faces[&slot.face_id].surface;
        let own = slot.extra_procedural_surfaces.get(id);
        let shared = match own.map(ProceduralSurface::definition) {
            Some(ProceduralSurfaceDefinition::CurveBounded { support, .. }) => support,
            _ => id,
        };
        ModelSurfaceEvaluator::new(carrier_index, shared).map(FaceCarrier)
    }

    /// The curve of `edge` in its own direction, with the parameter curves of its
    /// use `coedge`. `None` where the edge states neither a curve nor a parameter
    /// curve with a range.
    fn edge_track<'a, 'ir>(
        &'a self,
        carrier_index: &'a ModelIndex<'ir>,
        edge: &'a Edge,
        coedge: &Coedge,
    ) -> Result<Option<EdgeTrack<'a, 'ir>>, CodecError> {
        if let (Some(curve_id), Some(range)) = (edge.curve(), edge.param_range()) {
            let curve = carrier_index.curves(curve_id.as_str(), StandardIndex);
            return Ok(curve.map(|curve| EdgeTrack::Curve {
                geometry: &curve.geometry,
                range: range.get(),
            }));
        }
        let Some(&face_idx) = self.face_by_loop.get(&coedge.owner_loop) else {
            return Ok(None);
        };
        let Some(carrier) = self.face_carrier(carrier_index, face_idx) else {
            return Ok(None);
        };
        let mut parts = Vec::with_capacity(coedge.pcurves.len());
        for (index, pcurve_use) in coedge.pcurves.iter().enumerate() {
            let Some(pcurve) = self.pcurves.get(&pcurve_use.pcurve) else {
                return Ok(None);
            };
            let Some(range) = pcurve_use_range(pcurve_use, pcurve) else {
                return Ok(None);
            };
            parts.push(LiftedPart {
                start: count_to_f64(index)?,
                pcurve: &pcurve.geometry,
                range,
            });
        }
        if parts.is_empty() {
            return Ok(None);
        }
        Ok(Some(EdgeTrack::Lifted {
            carrier,
            count: count_to_f64(parts.len())?,
            parts,
            reversed: coedge.sense == Sense::Reversed,
        }))
    }

    /// [`Self::edge_track`] with the first use of an edge.
    fn first_edge_track<'a, 'ir>(
        &'a self,
        carrier_index: &'a ModelIndex<'ir>,
        edge_id: &EdgeId,
    ) -> Result<Option<EdgeTrack<'a, 'ir>>, CodecError> {
        let coedge = self.coedge_by_edge.get(edge_id);
        let coedge = coedge.and_then(|coedge| self.coedges.get(coedge));
        match (self.edges.get(edge_id), coedge) {
            (Some(edge), Some(coedge)) => self.edge_track(carrier_index, edge, coedge),
            _ => Ok(None),
        }
    }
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
        let Some(curve) = carrier_index.curves(curve_id.as_str(), StandardIndex) else {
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

    let edges: Vec<(usize, &EdgeId)> = ws.edges.keys().enumerate().collect();
    let splits: Vec<EdgeSplit> = ctx
        .try_map_chunks(&edges, EDGE_SAMPLE_CHUNK, |ctx, &(ordinal, edge_id)| {
            split_of_edge(ws, carrier_index, ctx, &dedup_points, ordinal, edge_id)
        })?
        .flatten()
        .collect();
    for split in splits {
        split.apply(ws)?;
    }
    Ok(())
}

/// Where the points of other faces split an edge.
struct EdgeSplit {
    edge_id: EdgeId,
    /// The place of the edge among those of the group, for the identities of its
    /// parts.
    ordinal: usize,
    /// The parameters of the edge and the points at which it splits.
    stops: Vec<(f64, FinitePoint3)>,
    /// The parameter curves of each part in loop order, none where the use of the
    /// edge has none.
    slices: Vec<Vec<PcurveUse>>,
    tolerance: f64,
}

/// The split of `edge_id` at those of `points` that lie on it. The points are
/// sorted by their first coordinate.
fn split_of_edge(
    ws: &SewingWorkspace<'_>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
    points: &[Point3],
    ordinal: usize,
    edge_id: &EdgeId,
) -> Result<Option<EdgeSplit>, CodecError> {
    let coedge = ws.coedge_by_edge.get(edge_id);
    let (Some(edge), Some(coedge)) = (
        ws.edges.get(edge_id),
        coedge.and_then(|coedge| ws.coedges.get(coedge)),
    ) else {
        return Ok(None);
    };
    let Some(&face_idx) = ws.face_by_loop.get(&coedge.owner_loop) else {
        return Ok(None);
    };
    let Some(track) = ws.edge_track(carrier_index, edge, coedge)? else {
        return Ok(None);
    };
    // The parts of an edge with a curve but no range would lose the curve.
    let loses_curve =
        matches!(track, EdgeTrack::Lifted { .. }) && !matches!(edge.carrier, EdgeCarrier::Free);
    if edge.ends.is_none() || loses_curve {
        return Ok(None);
    }
    let Some(samples) = track.sample(ctx)? else {
        return Ok(None);
    };
    let edge_len = samples.length();
    if !edge_len.is_finite() || edge_len <= EPS_MIN_EDGE_LEN_MM {
        return Ok(None);
    }
    let sew_tol = edge
        .tolerance
        .map_or(0.0, PositiveLength::get)
        .max(ws.face_slots[face_idx].tolerance)
        .max(MIN_SEW_TOLERANCE_MM)
        .min(edge_len * 0.1);
    let [p_start, p_end] = samples.ends();
    let is_line = track.is_line();
    let reach = if is_line {
        sew_tol
    } else {
        near_chord(sew_tol, samples.longest_chord())
    };
    let [min, max] = extent(samples.points());
    let lo_idx = points.partition_point(|p| p.x < min[0] - reach);
    let hi_idx = points.partition_point(|p| p.x <= max[0] + reach);

    let mut stops = Vec::<(f64, FinitePoint3)>::new();
    for &target in &points[lo_idx..hi_idx] {
        if target.y < min[1] - reach
            || target.y > max[1] + reach
            || target.z < min[2] - reach
            || target.z > max[2] + reach
            || target.distance(p_start) <= sew_tol
            || target.distance(p_end) <= sew_tol
        {
            continue;
        }
        let place = if is_line {
            let (fraction, point) = nearest_on_segment(target, p_start, p_end);
            FinitePoint3::new(point)
                .map(|finite| Place {
                    parameter: track.parameter(fraction),
                    point: finite,
                    distance: point.distance(target),
                })
                .filter(|place| place.distance <= sew_tol)
        } else {
            track.nearest(ctx, &samples, target, sew_tol, 0.0)?
        };
        let Some(place) = place else {
            continue;
        };
        let point = place.point.get();
        if point.distance(p_start) > sew_tol
            && point.distance(p_end) > sew_tol
            && !stops
                .iter()
                .any(|(_, existing)| existing.get().distance(point) <= sew_tol)
        {
            stops.push((place.parameter, place.point));
        }
    }
    if stops.is_empty() {
        return Ok(None);
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));

    // The parameter curves run in loop order. A point that has no place on
    // them splits the edge nowhere, and the other points still do.
    let mut slices = Vec::new();
    if !coedge.pcurves.is_empty() {
        let reversed = coedge.sense == Sense::Reversed;
        let mut in_loop: Vec<SplitStop> = stops
            .iter()
            .map(|&(parameter, point)| {
                let point = point.get();
                let progress = samples.length_fraction(edge_len, parameter, point);
                SplitStop {
                    point,
                    progress: along(reversed, progress),
                }
            })
            .collect();
        if reversed {
            in_loop.reverse();
        }
        let Some(carrier) = ws.face_carrier(carrier_index, face_idx) else {
            return Ok(None);
        };
        let tolerance = sew_tol.max(1.0e-4);
        let Some(partition) =
            partition_pcurves(ws, &carrier, ctx, &coedge.pcurves, &in_loop, tolerance)?
        else {
            return Ok(None);
        };
        let mut placed = partition.placed;
        if reversed {
            placed.reverse();
        }
        let mut placed = placed.into_iter();
        stops.retain(|_| placed.next() == Some(true));
        if stops.is_empty() {
            return Ok(None);
        }
        slices = partition.slices;
    }
    Ok(Some(EdgeSplit {
        edge_id: edge_id.clone(),
        ordinal,
        stops,
        slices,
        tolerance: sew_tol,
    }))
}

impl EdgeSplit {
    /// Puts the parts of the edge in its place.
    fn apply(self, ws: &mut SewingWorkspace<'_>) -> Result<(), CodecError> {
        let Some(edge) = ws.edges.remove(&self.edge_id) else {
            return Ok(());
        };
        let coedge = ws.coedge_by_edge.remove(&self.edge_id);
        let (Some(ends), Some(coedge)) = (
            edge.ends,
            coedge.and_then(|coedge| ws.coedges.remove(&coedge)),
        ) else {
            return Ok(());
        };
        let face_seq = ws.face_slots[ws.face_by_loop[&coedge.owner_loop]]
            .entry
            .sequence;
        let stem = crate::ids::Stem::directory(face_seq)
            .part(crate::ids::Word::End)
            .slot(self.ordinal);
        let tolerance =
            PositiveReal::new(self.tolerance).map(PositiveLength::from_assigned_positive_real);

        let mut break_vertices = vec![ends.start];
        for (index, &(_, position)) in self.stops.iter().enumerate() {
            let stem = stem.slot(index);
            let point = crate::ids::point(&stem);
            let vertex = crate::ids::vertex(&stem);
            ws.points
                .insert(point.clone(), Point::new(point.clone(), position, None));
            ws.vertices.insert(
                vertex.clone(),
                Vertex {
                    id: vertex.clone(),
                    point,
                    tolerance,
                },
            );
            break_vertices.push(vertex);
        }
        break_vertices.push(ends.end);

        let curve = edge.carrier.curve().zip(edge.carrier.param_range());
        let curve = curve.map(|(curve, range)| (curve, range.get()));
        let last = self.stops.len();
        let parameter = |index: usize, range: [f64; 2]| match index {
            0 => range[0],
            index if index > last => range[1],
            index => self.stops[index - 1].0,
        };
        let reversed = coedge.sense == Sense::Reversed;
        let mut slices = self.slices;
        if reversed {
            slices.reverse();
        }
        let mut slices = slices.into_iter();
        let mut parts = Vec::with_capacity(last + 1);
        for (index, vertices) in break_vertices.windows(2).enumerate() {
            let stem = stem.slot(index);
            let edge_id = crate::ids::edge(&stem);
            let coedge_id = crate::ids::coedge(&stem);
            let carrier = match curve {
                Some((curve, range)) => {
                    let part = [index, index + 1].map(|index| parameter(index, range));
                    EdgeCarrier::new(Some(curve.clone()), Some(part))
                        .map_err(|e| CodecError::malformed(e.to_string()))?
                }
                None => EdgeCarrier::Free,
            };
            ws.edges.insert(
                edge_id.clone(),
                Edge {
                    id: edge_id.clone(),
                    carrier,
                    ends: Some(EdgeEnds::new(vertices[0].clone(), vertices[1].clone())),
                    tolerance,
                },
            );
            ws.coedges.insert(
                coedge_id.clone(),
                Coedge {
                    id: coedge_id.clone(),
                    owner_loop: coedge.owner_loop.clone(),
                    edge: edge_id.clone(),
                    radial_next: coedge_id.clone(),
                    sense: coedge.sense,
                    pcurves: slices.next().unwrap_or_default(),
                    use_curve: None,
                },
            );
            ws.coedge_by_edge.insert(edge_id, coedge_id.clone());
            parts.push(coedge_id);
        }
        if reversed {
            parts.reverse();
        }

        if let Some(lp) = ws.loops.get_mut(&coedge.owner_loop) {
            if let LoopBoundary::Ring(ring) = &lp.boundary {
                let mut updated = Vec::with_capacity(ring.coedges().len() + last);
                for existing in ring.coedges() {
                    if *existing == coedge.id {
                        updated.extend(parts.iter().cloned());
                    } else {
                        updated.push(existing.clone());
                    }
                }
                if let Ok(new_ring) = LoopRing::new(updated, ring.vertex_uses().to_vec()) {
                    lp.boundary = LoopBoundary::Ring(new_ring);
                }
            }
        }
        Ok(())
    }
}

/// The least and the greatest of each coordinate of `points`.
fn extent(points: impl Iterator<Item = Point3>) -> [[f64; 3]; 2] {
    let start = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    points.fold(start, |[mut min, mut max], point| {
        for (axis, value) in [point.x, point.y, point.z].into_iter().enumerate() {
            min[axis] = min[axis].min(value);
            max[axis] = max[axis].max(value);
        }
        [min, max]
    })
}

/// A point that splits an edge, and how far along the edge it lies: 0 at its
/// start and 1 at its end.
struct SplitStop {
    point: Point3,
    progress: f64,
}

/// One used parameter curve, with points of it in 3D.
struct PcurveSegment<'uses> {
    pcurve_use: &'uses PcurveUse,
    pcurve: &'uses PcurveGeometry,
    range: [f64; 2],
    samples: Polyline,
}

impl PcurveSegment<'_> {
    /// Whether nothing of the segment lies between the parameters `from` and `to`.
    fn is_empty_between(&self, from: f64, to: f64) -> bool {
        let [start, end] = self.range;
        (to - from).abs() <= 1.0e-13 * (end - start).abs().max(1.0)
    }
}

/// The parameter curves of an edge, cut at the points that have a place on them.
struct PcurvePartition {
    /// For each point, whether it has a place.
    placed: Vec<bool>,
    /// The uses between two neighbouring places, in loop order.
    slices: Vec<Vec<PcurveUse>>,
}

/// Cuts the parameter curves `uses` at `stops`, which lie in the order of the
/// loop. A stop has no place where the curves pass it at more than `tol`, or
/// only before the place of the stop before it. `None` when the curves cannot be
/// evaluated.
fn partition_pcurves(
    ws: &SewingWorkspace<'_>,
    carrier: &FaceCarrier<'_, '_>,
    ctx: &DecodeContext<'_>,
    uses: &[PcurveUse],
    stops: &[SplitStop],
    tol: f64,
) -> Result<Option<PcurvePartition>, CodecError> {
    let mut segments = Vec::with_capacity(uses.len());
    for pcurve_use in uses {
        let Some(pcurve) = ws.pcurves.get(&pcurve_use.pcurve) else {
            return Ok(None);
        };
        let Some(range) = pcurve_use_range(pcurve_use, pcurve) else {
            return Ok(None);
        };
        let pcurve = &pcurve.geometry;
        let Some(samples) = carrier.sample(ctx, pcurve, range)? else {
            return Ok(None);
        };
        segments.push(PcurveSegment {
            pcurve_use,
            pcurve,
            range,
            samples,
        });
    }
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return Ok(None);
    };
    let end = (segments.len() - 1, last.range[1]);
    let mut previous = (0, first.range[0]);
    let mut placed = Vec::with_capacity(stops.len());
    let mut slices = Vec::with_capacity(stops.len() + 1);
    for stop in stops {
        // Every piece must keep some part of the curves, the last one too.
        let place =
            place_on_pcurves(carrier, ctx, &segments, previous, stop, tol)?.filter(|&place| {
                !pcurves_between(&segments, previous, place).is_empty()
                    && !pcurves_between(&segments, place, end).is_empty()
            });
        placed.push(place.is_some());
        if let Some(place) = place {
            slices.push(pcurves_between(&segments, previous, place));
            previous = place;
        }
    }
    slices.push(pcurves_between(&segments, previous, end));
    Ok(Some(PcurvePartition { placed, slices }))
}

/// The place, as a segment and a parameter, where the curves pass `stop` within
/// `tol`, at `from` or later. Of two places it is the one that lies as far along
/// the curves as the stop does along the edge.
fn place_on_pcurves(
    carrier: &FaceCarrier<'_, '_>,
    ctx: &DecodeContext<'_>,
    segments: &[PcurveSegment<'_>],
    from: (usize, f64),
    stop: &SplitStop,
    tol: f64,
) -> Result<Option<(usize, f64)>, CodecError> {
    /// The step of one pass of the curves that lies nearest to the stop.
    struct Pass {
        segment: usize,
        step: Step,
        /// The parameter from which the step is free.
        start: f64,
        gap: f64,
        length_before: f64,
    }

    let mut passes = Vec::<Pass>::new();
    let mut in_pass = false;
    let mut length = 0.0;
    for (index, segment) in segments.iter().enumerate() {
        let [u0, u1] = segment.range;
        let direction = (u1 - u0).signum();
        let margin = EPS_PCURVE_SPAN_COMPARE * (u1 - u0).abs();
        for step in segment.samples.steps() {
            let length_before = length;
            length += step.chord;
            if index < from.0 || (index == from.0 && (step.to.0 - from.1) * direction <= margin) {
                continue;
            }
            let Some(gap) = step.gap(stop.point, tol) else {
                in_pass = false;
                continue;
            };
            let pass = Pass {
                segment: index,
                step,
                start: if index == from.0 && (step.from.0 - from.1) * direction < 0.0 {
                    from.1
                } else {
                    step.from.0
                },
                gap,
                length_before,
            };
            match passes.last_mut().filter(|_| in_pass) {
                Some(nearest) if nearest.gap <= gap => {}
                Some(nearest) => *nearest = pass,
                None => passes.push(pass),
            }
            in_pass = true;
        }
    }

    let mut best: Option<((usize, f64), f64)> = None;
    for pass in passes {
        let search = Search {
            window: [pass.start, pass.step.to.0],
            ..pass.step.search(stop.point, 0.0)
        };
        let foot = carrier.foot(ctx, segments[pass.segment].pcurve, search)?;
        let Some(place) = foot.filter(|place| place.distance <= tol) else {
            continue;
        };
        let after_step = pass.step.from.1.distance(place.point.get());
        let progress = (pass.length_before + after_step) / length;
        let off = (progress - stop.progress).abs();
        if best.is_none_or(|(_, least)| off < least) {
            best = Some(((pass.segment, place.parameter), off));
        }
    }
    Ok(best.map(|(place, _)| place))
}

/// The uses of `segments` from one place to a later one.
fn pcurves_between(
    segments: &[PcurveSegment<'_>],
    from: (usize, f64),
    to: (usize, f64),
) -> Vec<PcurveUse> {
    let mut uses = Vec::new();
    for (index, segment) in segments.iter().enumerate().take(to.0 + 1).skip(from.0) {
        let start = if index == from.0 {
            from.1
        } else {
            segment.range[0]
        };
        let end = if index == to.0 {
            to.1
        } else {
            segment.range[1]
        };
        if segment.is_empty_between(start, end) {
            continue;
        }
        if let Ok(range) = DirectedParameterRange::new([start, end]) {
            uses.push(PcurveUse {
                pcurve: segment.pcurve_use.pcurve.clone(),
                isoparametric: segment.pcurve_use.isoparametric,
                parameter_range: Some(range),
            });
        }
    }
    uses
}

struct EdgeDescriptor {
    edge_id: EdgeId,
    face_idx: usize,
    start: Point3,
    end: Point3,
    samples: Vec<Point3>,
    /// The samples of the track of the edge, from the first search for a place on
    /// it. `None` in the cell where the track has no point.
    scan: OnceLock<Option<Polyline>>,
    length: f64,
    tol: f64,
    aabb_min: [f64; 3],
    aabb_max: [f64; 3],
}

#[derive(Clone)]
struct EdgeMerge {
    keep_edge: EdgeId,
    drop_edge: EdgeId,
    opposite_dir: bool,
}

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
    let coedge = ws.coedge_by_edge.get(edge_id);
    let owner_loop = coedge.and_then(|coedge| Some(&ws.coedges.get(coedge)?.owner_loop));
    let Some(&face_idx) = owner_loop.and_then(|owner| ws.face_by_loop.get(owner)) else {
        return Ok(None);
    };
    let Some(track) = ws.first_edge_track(carrier_index, edge_id)? else {
        return Ok(None);
    };
    let (Some(p_start), Some(p_end)) = (ws.vertex_point(&ends.start), ws.vertex_point(&ends.end))
    else {
        return Ok(None);
    };
    let mut samples = Vec::with_capacity(EDGE_SAMPLES + 1);
    for step in 0..=EDGE_SAMPLES {
        let fraction = count_to_f64(step)? / EDGE_SAMPLES_F64;
        let Some(point) = track.point(ctx, track.parameter(fraction))? else {
            return Ok(None);
        };
        samples.push(point);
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
    let [aabb_min, aabb_max] = extent(samples.iter().copied());
    Ok(Some(EdgeDescriptor {
        edge_id: edge_id.clone(),
        face_idx,
        start: p_start,
        end: p_end,
        samples,
        scan: OnceLock::new(),
        length,
        tol,
        aabb_min,
        aabb_max,
    }))
}

fn match_and_merge_edges(
    ws: &mut SewingWorkspace<'_>,
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<EdgeMerge>, CodecError> {
    let edges: Vec<(&EdgeId, &Edge)> = ws.edges.iter().collect();
    let mut descs: Vec<_> = ctx
        .try_map_chunks(&edges, EDGE_SAMPLE_CHUNK, |ctx, &(edge_id, edge)| {
            sample_edge_descriptor(ws, carrier_index, edge_id, edge, ctx)
        })?
        .flatten()
        .collect();

    // Sort by minimum X coordinate and sweep only overlapping AABBs within max tolerance.
    descs.sort_by(|a, b| a.aabb_min[0].total_cmp(&b.aabb_min[0]));
    let max_tol = descs.iter().map(|d| d.tol).fold(0.0_f64, f64::max);

    let apart = |one: &EdgeDescriptor, other: &EdgeDescriptor, axis: usize| {
        one.aabb_max[axis] + max_tol < other.aabb_min[axis]
    };
    let places: Vec<usize> = (0..descs.len()).collect();
    let matches = ctx.try_map_chunks(&places, EDGE_SAMPLE_CHUNK, |ctx, &i| {
        let edge = &descs[i];
        let mut matches = Vec::new();
        for (j, other) in descs.iter().enumerate().skip(i + 1) {
            if apart(edge, other, 0) {
                break;
            }
            if edge.face_idx == other.face_idx
                || (1..3).any(|axis| apart(edge, other, axis) || apart(other, edge, axis))
            {
                continue;
            }
            let on_edge = |points: &[Point3], edge: &EdgeDescriptor, tol| {
                let track = || ws.first_edge_track(carrier_index, &edge.edge_id);
                points_on_edge(points, edge, track, tol, ctx)
            };
            if let Some(opposite) = edges_match(edge, other, on_edge)? {
                matches.push((j, opposite));
            }
        }
        Ok::<_, CodecError>(matches)
    })?;

    // For each edge, the edges that coincide with it and whether they run against it.
    let mut adj: Vec<Vec<(usize, bool)>> = vec![Vec::new(); descs.len()];
    for (i, matches) in matches.enumerate() {
        for (j, opposite) in matches {
            adj[i].push((j, opposite));
            adj[j].push((i, opposite));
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
            disjoint_set::union(&mut face_parent, descs[i].face_idx, descs[j].face_idx);
        }
        for i in 0..descs.len() {
            if matched[i] {
                continue;
            }
            let comp_i = disjoint_set::root(&mut face_parent, descs[i].face_idx);
            let same_comp: Vec<(usize, bool)> = adj[i]
                .iter()
                .copied()
                .filter(|(j, _)| {
                    !matched[*j]
                        && disjoint_set::root(&mut face_parent, descs[*j].face_idx) == comp_i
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
        // Rounding decides the order of the descriptors, so the identity of the
        // edges decides between two alike.
        let rank = |place: usize| {
            let edge = &ws.edges[&descs[place].edge_id];
            (matches!(edge.carrier, EdgeCarrier::Free), &edge.id)
        };
        let (keep_idx, drop_idx) = if rank(j) < rank(i) { (j, i) } else { (i, j) };
        let keep_edge = &ws.edges[&descs[keep_idx].edge_id];
        let drop_edge = &ws.edges[&descs[drop_idx].edge_id];
        if let (Some(ka), Some(da)) = (&keep_edge.ends, &drop_edge.ends) {
            if opp {
                disjoint_set::union(&mut v_parent, v_idx_map[&ka.start], v_idx_map[&da.end]);
                disjoint_set::union(&mut v_parent, v_idx_map[&ka.end], v_idx_map[&da.start]);
            } else {
                disjoint_set::union(&mut v_parent, v_idx_map[&ka.start], v_idx_map[&da.start]);
                disjoint_set::union(&mut v_parent, v_idx_map[&ka.end], v_idx_map[&da.end]);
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
        let root = disjoint_set::root(&mut v_parent, idx);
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
                ce_drop.sense = ce_drop.sense.reversed();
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
        if let Some(curve) = carrier_index.curves(curve_id.as_str(), StandardIndex) {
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
        let Some(carrier) = ws.face_carrier(carrier_index, face_idx) else {
            continue;
        };
        let reversed = ce.sense == Sense::Reversed;
        let ends = [
            (ce.pcurves.first(), reversed),
            (ce.pcurves.last(), !reversed),
        ];
        for (at, (pcurve_use, at_end)) in ends.into_iter().enumerate() {
            let pcurve = pcurve_use.and_then(|use_| Some((use_, ws.pcurves.get(&use_.pcurve)?)));
            let Some((pcurve_use, pcurve)) = pcurve else {
                continue;
            };
            let Some(range) = pcurve_use_range(pcurve_use, pcurve) else {
                continue;
            };
            if let Some(point) = carrier.lifted(ctx, &pcurve.geometry, range[at])? {
                let expected = if at_end { p_end } else { p_start };
                max_dev = max_dev.max(point.distance(expected));
            }
        }
    }
    Ok(max_dev)
}

/// The points between the ends of `edge` that divide its length into
/// [`EDGE_SAMPLES`] equal parts. The parameters of an edge can run fast over one
/// part of its curve and slowly over another.
fn points_at_equal_lengths(edge: &EdgeDescriptor) -> Vec<Point3> {
    let part = edge.length / EDGE_SAMPLES_F64;
    let mut points = Vec::with_capacity(EDGE_SAMPLES);
    let mut to_next = part;
    for ends in edge.samples.windows(2) {
        let chord = ends[1].vector_from(ends[0]);
        let length = chord.norm();
        while to_next <= length {
            points.push(ends[0].translated(chord, to_next / length));
            to_next += part;
        }
        to_next -= length;
    }
    points.truncate(EDGE_SAMPLES - 1);
    points
}

/// Whether `right` runs along the curve of `left`, and if so whether it runs
/// against it. `on_edge` tells whether points lie on the curve of an edge within
/// a tolerance.
fn edges_match(
    left: &EdgeDescriptor,
    right: &EdgeDescriptor,
    on_edge: impl Fn(&[Point3], &EdgeDescriptor, f64) -> Result<bool, CodecError>,
) -> Result<Option<bool>, CodecError> {
    let tol = left
        .tol
        .max(right.tol)
        .min(left.length.min(right.length) * EDGE_SNAP_LENGTH_FRACTION);
    let same_ends = left.start.distance(right.start) <= tol && left.end.distance(right.end) <= tol;
    let opp_ends = left.start.distance(right.end) <= tol && left.end.distance(right.start) <= tol;
    let against = match (same_ends, opp_ends) {
        (false, false) => return Ok(None),
        // A closed edge has the same ends in both directions.
        (true, true) => {
            let apart = |(left, right): (&Point3, &Point3)| left.distance(*right);
            let [left, right] = [left, right].map(points_at_equal_lengths);
            let along: f64 = left.iter().zip(&right).map(apart).sum();
            let back: f64 = left.iter().zip(right.iter().rev()).map(apart).sum();
            back <= along
        }
        (_, opposite) => opposite,
    };
    let coincide = on_edge(&left.samples, right, tol)? && on_edge(&right.samples, left, tol)?;
    Ok(coincide.then_some(against))
}

/// Whether each of `points` lies within `tol` of the curve of `edge`, which
/// `track_of_edge` finds. A point off the nearest chord can still be on the arc
/// that the chord cuts off. The pieces of a joined curve can run at very
/// different speeds, so the samples at its knots tell which piece is near.
fn points_on_edge<'a, 'ir: 'a>(
    points: &[Point3],
    edge: &EdgeDescriptor,
    track_of_edge: impl Fn() -> Result<Option<EdgeTrack<'a, 'ir>>, CodecError>,
    tol: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut found = None;
    for &point in points {
        let gaps = || {
            let chords = edge.samples.windows(2);
            chords.map(|ends| point_segment_distance(point, ends[0], ends[1]))
        };
        if gaps().any(|gap| gap <= tol) {
            continue;
        }
        let nearest = gaps()
            .zip(edge.samples.windows(2))
            .min_by(|(left, _), (right, _)| left.total_cmp(right));
        let Some((gap, ends)) = nearest else {
            return Ok(false);
        };
        if gap > near_chord(tol, ends[0].distance(ends[1])) {
            return Ok(false);
        }
        if found.is_none() {
            let Some(track) = track_of_edge()? else {
                return Ok(false);
            };
            let scan = match edge.scan.get() {
                Some(scan) => scan,
                None => {
                    let scan = track.sample(ctx)?;
                    edge.scan.get_or_init(|| scan)
                }
            };
            found = scan.as_ref().map(|samples| (track, samples));
        }
        let Some((track, samples)) = &found else {
            return Ok(false);
        };
        if track.nearest(ctx, samples, point, tol, tol)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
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

    let orientable = orient_component(ws, component, &coedges_by_edge);
    let mut is_solid = false;
    if closed_manifold && orientable {
        if let Some(volume) = component_signed_volume(ws, component, carrier_index, ctx)? {
            if volume.abs() > MIN_SOLID_VOLUME_MM3 {
                if volume < 0.0 {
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

/// Turns the faces of `component` so that the two uses of each edge run
/// opposite ways, from the first face on. Whether every edge with two uses
/// then has them so: a face that uses an edge twice in one direction, or a
/// ring of faces that comes back turned over, has one side only.
fn orient_component(
    ws: &mut SewingWorkspace<'_>,
    component: &[usize],
    coedges_by_edge: &BTreeMap<EdgeId, Vec<(usize, CoedgeId)>>,
) -> bool {
    let place: HashMap<usize, usize> = component
        .iter()
        .enumerate()
        .map(|(place, &face)| (face, place))
        .collect();
    let pairs = coedges_by_edge.values().filter_map(|uses| {
        let [(first, first_use), (second, second_use)] = uses.as_slice() else {
            return None;
        };
        let apart = ws.coedges[first_use].sense == ws.coedges[second_use].sense;
        Some((place[first], place[second], apart))
    });
    let flips = disjoint_set::flips(&vec![None; component.len()], pairs);
    for (&face, flipped) in component.iter().zip(flips.flipped) {
        if flipped {
            flip_face_orientation(ws, face);
        }
    }
    flips.conflicts.is_empty()
}

fn flip_face_orientation(ws: &mut SewingWorkspace<'_>, face_idx: usize) {
    let slot = &ws.face_slots[face_idx];
    if let Some(face) = ws.faces.get_mut(&slot.face_id) {
        face.sense = face.sense.reversed();
    }
    let pcurves = &ws.pcurves;
    let unstated = |use_: &PcurveUse| {
        let range = pcurves
            .get(&use_.pcurve)
            .and_then(|pcurve| pcurve_use_range(use_, pcurve));
        Ok::<_, Infallible>(range.and_then(|range| DirectedParameterRange::new(range).ok()))
    };
    for loop_id in &slot.loop_ids {
        let Some(loop_) = ws.loops.get_mut(loop_id) else {
            continue;
        };
        for id in loop_.coedges() {
            let Some(coedge) = ws.coedges.get_mut(id) else {
                continue;
            };
            coedge.sense = coedge.sense.reversed();
            let Ok(()) = reverse_uses(&mut coedge.pcurves, unstated);
        }
        let Ok(()) = loop_.boundary.reverse(unstated);
    }
}

/// The volume that the faces of `component`, a closed shell, enclose: positive
/// where their loops run counterclockwise seen from outside. `None` where the
/// faces state none.
fn component_signed_volume(
    ws: &SewingWorkspace<'_>,
    component: &[usize],
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let mut volume = ShellVolume::default();
    for &f_idx in component {
        let mut loop_polylines = Vec::new();
        let mut middles = Vec::new();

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
                let Some(track) = ws.edge_track(carrier_index, edge, ce)? else {
                    return Ok(None);
                };
                for step in 0..EDGE_SAMPLES {
                    // Both uses of an edge take the same points of it.
                    let step = match ce.sense {
                        Sense::Forward => step,
                        Sense::Reversed => EDGE_SAMPLES - step,
                    };
                    let fraction = count_to_f64(step)? / EDGE_SAMPLES_F64;
                    let Some(pt) = track.point(ctx, track.parameter(fraction))? else {
                        return Ok(None);
                    };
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
                                middles.push(uv.get());
                            }
                        }
                    }
                }
            }
            loop_polylines.push(poly);
        }

        let inside = match mean_chart_point(&middles) {
            Some(uv) => match ws.face_carrier(carrier_index, f_idx) {
                Some(carrier) => carrier.point(ctx, [uv.u, uv.v])?.map(FinitePoint3::get),
                None => None,
            },
            None => inside_curved_face(ws, f_idx, &loop_polylines, carrier_index, ctx)?,
        };
        if volume.add_face(&loop_polylines, inside).is_none() {
            return Ok(None);
        }
    }
    Ok(if volume.is_flat() {
        None
    } else {
        volume.signed()
    })
}

/// A point inside a face whose boundary, the polylines `rings`, has no parameter
/// curves. `None` for a plane, on which the mean of the boundary serves.
fn inside_curved_face(
    ws: &SewingWorkspace<'_>,
    face_idx: usize,
    rings: &[Vec<Point3>],
    carrier_index: &ModelIndex<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Point3>, CodecError> {
    let slot = &ws.face_slots[face_idx];
    let face = &ws.faces[&slot.face_id];
    let shared = || carrier_index.surfaces(face.surface.as_str(), StandardIndex);
    let surface = slot.extra_surfaces.get(&face.surface).or_else(shared);
    let Some(surface) = surface.and_then(|surface| surface.geometry.solved()) else {
        return Ok(None);
    };
    if matches!(surface.unplaced(), SolvedSurfaceGeometry::Plane(_)) {
        return Ok(None);
    }
    let ringed = RingedFace {
        surface,
        sense: face.sense,
        rings,
    };
    ringed.inside_point(ctx)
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

#[cfg(test)]
mod tests;
