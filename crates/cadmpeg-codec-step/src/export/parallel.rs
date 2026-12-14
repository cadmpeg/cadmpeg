// SPDX-License-Identifier: Apache-2.0
//! Two-stage parallel per-region / per-face symbolic emission and deterministic
//! linear stitch.

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeContext, ForkOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::curve_endpoints_coincident;
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixSurfaceConstruction};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::topology::{BodyKind, Edge, Region};

use super::face_emit::{emit_face_with, EmitStore, ModelTables};
use super::{
    single_vertex, will_emit_procedural_curve, will_emit_procedural_surface, Builder, FastMap,
    FastSet, WrittenAnalyticSurface, WrittenSurface,
};
use crate::geometry;
use crate::loss::StepLossCode;
use crate::writer::local::{
    external_ref, LocalEmitter, EXTERNAL_REF_BIT, LOCAL_REF_BIT, PAYLOAD_MASK,
};
use crate::writer::{push_ref, push_refs, string, Ref, StepEmit};

/// Target face count per worker task. Small regions are packed together while
/// large shells are sliced into chunks of this size.
const TARGET_CHUNK_FACES: usize = 48;

/// Minimum total B-rep faces before dispatching worker threads.
const PARALLEL_FACE_THRESHOLD: usize = 64;

#[derive(Clone, Copy)]
enum ExternalKey<'a> {
    Surface(&'a str),
    Curve(&'a str),
    Edge(&'a str),
    EdgeOcc(&'a str, usize),
    EdgeMidpoint(&'a str),
    Vertex(&'a str),
}

enum PreCurve {
    Sampled(SolvedCurveGeometry),
    Chart(SolvedCurveGeometry),
    Solved,
    None,
}

struct PreResolved<'a> {
    surfaces: FastMap<&'a str, Option<SolvedSurfaceGeometry>>,
    curves: FastMap<&'a str, PreCurve>,
    helix_surfaces: FastMap<&'a str, Result<NurbsSurface, &'static str>>,
    helix_curves: FastMap<&'a str, Result<NurbsCurve, &'static str>>,
    fitted_helix_surface_ids: FastSet<&'a str>,
}

impl PreResolved<'_> {
    fn new() -> Self {
        Self {
            surfaces: FastMap::default(),
            curves: FastMap::default(),
            helix_surfaces: FastMap::default(),
            helix_curves: FastMap::default(),
            fitted_helix_surface_ids: FastSet::default(),
        }
    }
}

struct FirstOwnerMap<'a> {
    surfaces: Vec<usize>,
    curves: Vec<usize>,
    edges: Vec<usize>,
    vertices: Vec<usize>,
    edge_occs: FastMap<(&'a str, usize), usize>,
    edge_midpoints: FastMap<&'a str, usize>,
}

impl<'a> FirstOwnerMap<'a> {
    fn new(tables: &ModelTables<'a>) -> Self {
        Self {
            surfaces: vec![usize::MAX; tables.surfaces.len()],
            curves: vec![usize::MAX; tables.curves.len()],
            edges: vec![usize::MAX; tables.edges.len()],
            vertices: vec![usize::MAX; tables.vertices.len()],
            edge_occs: FastMap::default(),
            edge_midpoints: FastMap::default(),
        }
    }
}

enum RegionKind<'a> {
    Omitted,
    Wire {
        region: &'a Region,
        shells: Vec<ShellId>,
    },
    SurfaceSet {
        region: &'a Region,
        shells: Vec<ShellId>,
    },
    Empty {
        region: &'a Region,
    },
    Brep {
        region: &'a Region,
        shells: Vec<ShellId>,
        outer_id: ShellId,
        void_ids: Vec<ShellId>,
        closed: bool,
        partial: bool,
        mixed_wire: bool,
        shell_plans: Vec<BrepShellPlan<'a>>,
    },
}

struct BrepShellPlan<'a> {
    shell_id: ShellId,
    reversed: bool,
    face_ids: Vec<&'a str>,
    is_closed: bool,
    slice_indices: Vec<usize>,
}

struct ShellSlice<'a> {
    slice_id: usize,
    body_id: &'a str,
    face_ids: Vec<&'a str>,
    reversed: bool,
    needs_serial: bool,
}

struct WorkerTask<'a> {
    slices: Vec<ShellSlice<'a>>,
    weight: u64,
}

enum LossEvent {
    Relation {
        identity: String,
        code: StepLossCode,
        message: String,
    },
    Direct {
        code: StepLossCode,
        message: String,
    },
}

struct SliceOutput<'a> {
    emitter: LocalEmitter<'a>,
    externals: Vec<ExternalKey<'a>>,
    face_refs: Vec<Option<Ref>>,
    owned_surfaces: Vec<(&'a str, WrittenSurface)>,
    owned_curves: Vec<(&'a str, Ref)>,
    owned_edges: Vec<(&'a str, Vec<Ref>)>,
    owned_edge_occs: Vec<((&'a str, usize), Vec<Ref>)>,
    owned_edge_midpoints: Vec<(&'a str, Ref)>,
    owned_vertices: Vec<(&'a str, Ref)>,
    owned_points: Vec<(&'a str, Ref)>,
    owned_faces: Vec<(&'a str, Ref)>,
    written_analytic_surfaces: Vec<WrittenAnalyticSurface<'a>>,
    written_procedural_surfaces: Vec<&'a str>,
    written_procedural_curves: Vec<&'a str>,
    fitted_helix_surfaces: Vec<&'a str>,
    fitted_helix_curves: Vec<&'a str>,
    failed_helix_fits: Vec<(&'a str, &'static str)>,
    sampled_surfaces: Vec<&'a str>,
    sampled_curves: Vec<&'a str>,
    curveless_edges: Vec<&'a str>,
    point_loop_curves: Vec<&'a str>,
    point_loop_points: Vec<&'a str>,
    unknown_surface_faces: Vec<&'a str>,
    non_finite_carriers: Vec<&'a str>,
    non_finite_constructions: Vec<&'a str>,
    unsplit_open_edges: Vec<&'a str>,
    fitted_surface_pcurves: Vec<&'a str>,
    unwritten_pcurve_carriers: Vec<&'a str>,
    loss_events: Vec<(usize, LossEvent)>,
    edge_split_error: Option<CodecError>,
}

type StitchedSlice = (Vec<Option<Ref>>, Vec<(usize, LossEvent)>);

impl SliceOutput<'_> {
    fn new(schema: crate::options::StepSchema, face_count: usize) -> Self {
        Self {
            emitter: LocalEmitter::for_schema(schema),
            externals: Vec::new(),
            face_refs: Vec::with_capacity(face_count),
            owned_surfaces: Vec::new(),
            owned_curves: Vec::new(),
            owned_edges: Vec::new(),
            owned_edge_occs: Vec::new(),
            owned_edge_midpoints: Vec::new(),
            owned_vertices: Vec::new(),
            owned_points: Vec::new(),
            owned_faces: Vec::new(),
            written_analytic_surfaces: Vec::new(),
            written_procedural_surfaces: Vec::new(),
            written_procedural_curves: Vec::new(),
            fitted_helix_surfaces: Vec::new(),
            fitted_helix_curves: Vec::new(),
            failed_helix_fits: Vec::new(),
            sampled_surfaces: Vec::new(),
            sampled_curves: Vec::new(),
            curveless_edges: Vec::new(),
            point_loop_curves: Vec::new(),
            point_loop_points: Vec::new(),
            unknown_surface_faces: Vec::new(),
            non_finite_carriers: Vec::new(),
            non_finite_constructions: Vec::new(),
            unsplit_open_edges: Vec::new(),
            fitted_surface_pcurves: Vec::new(),
            unwritten_pcurve_carriers: Vec::new(),
            loss_events: Vec::new(),
            edge_split_error: None,
        }
    }
}

struct TaskOutput<'a> {
    slices: Vec<SliceOutput<'a>>,
}

struct LocalStore<'a, 't> {
    tables: &'t ModelTables<'a>,
    owners: &'t FirstOwnerMap<'a>,
    pre_resolved: &'t PreResolved<'a>,
    context: &'t DecodeContext<'t>,
    slice_id: usize,
    current_face_idx: usize,
    out: SliceOutput<'a>,
    surfaces: FastMap<&'a str, WrittenSurface>,
    curves: FastMap<&'a str, Ref>,
    edges: FastMap<&'a str, Vec<Ref>>,
    edge_occs: FastMap<(&'a str, usize), Vec<Ref>>,
    edge_midpoints: FastMap<&'a str, Ref>,
    vertices: FastMap<&'a str, Ref>,
    active_surfaces: BTreeSet<&'a str>,
    active_curves: BTreeSet<&'a str>,
    depth: usize,
    failed_helix_fits: BTreeSet<&'a str>,
    needs_serial: bool,
}

impl<'a, 't> LocalStore<'a, 't> {
    fn new(
        tables: &'t ModelTables<'a>,
        owners: &'t FirstOwnerMap<'a>,
        pre_resolved: &'t PreResolved<'a>,
        context: &'t DecodeContext<'t>,
        slice_id: usize,
        face_count: usize,
    ) -> Self {
        Self {
            tables,
            owners,
            pre_resolved,
            context,
            slice_id,
            current_face_idx: 0,
            out: SliceOutput::new(tables.schema, face_count),
            surfaces: FastMap::default(),
            curves: FastMap::default(),
            edges: FastMap::default(),
            edge_occs: FastMap::default(),
            edge_midpoints: FastMap::default(),
            vertices: FastMap::default(),
            active_surfaces: BTreeSet::new(),
            active_curves: BTreeSet::new(),
            depth: 0,
            failed_helix_fits: BTreeSet::new(),
            needs_serial: false,
        }
    }

    fn alloc_external(&mut self, key: ExternalKey<'a>) -> Ref {
        let idx = self.out.externals.len();
        self.out.externals.push(key);
        external_ref(idx)
    }

    fn reset_for_slice(&mut self, next_slice_id: usize, face_count: usize) {
        self.out = SliceOutput::new(self.tables.schema, face_count);
        self.slice_id = next_slice_id;
        self.current_face_idx = 0;
        self.surfaces.clear();
        self.curves.clear();
        self.edges.clear();
        self.edge_occs.clear();
        self.edge_midpoints.clear();
        self.vertices.clear();
        self.active_surfaces.clear();
        self.active_curves.clear();
        self.depth = 0;
        self.failed_helix_fits.clear();
        self.needs_serial = false;
    }

    fn take_out(&mut self) -> SliceOutput<'a> {
        let needs_serial = self.needs_serial;
        let mut out = std::mem::replace(&mut self.out, SliceOutput::new(self.tables.schema, 0));
        if needs_serial {
            out.face_refs.clear();
        }
        out
    }
}

impl<'a> EmitStore<'a> for LocalStore<'a, '_> {
    type Emitter = LocalEmitter<'a>;

    fn emitter(&mut self) -> &mut Self::Emitter {
        &mut self.out.emitter
    }

    fn tables(&self) -> &ModelTables<'a> {
        self.tables
    }

    fn context(&self) -> &DecodeContext<'_> {
        self.context
    }

    fn get_surface(&mut self, id: &'a str) -> Option<WrittenSurface> {
        if let Some(ws) = self.surfaces.get(id).copied() {
            return Some(ws);
        }
        let _owner = self
            .tables
            .surfaces
            .index_of(id)
            .and_then(|idx| self.owners.surfaces.get(idx).copied())
            .filter(|&owner| owner < self.slice_id)?;
        let mut active = Vec::new();
        let (chart, reversed_normal) = self.tables.surface_written_meta(id, 0, &mut active)?;
        let reference = self.alloc_external(ExternalKey::Surface(id));
        let ws = WrittenSurface {
            reference,
            chart,
            reversed_normal,
        };
        self.surfaces.insert(id, ws);
        Some(ws)
    }

    fn insert_surface(&mut self, id: &'a str, written: WrittenSurface) {
        self.surfaces.insert(id, written);
        self.out.owned_surfaces.push((id, written));
    }

    fn surface_chart(&self, surface_id: &str) -> Option<geometry::WrittenChart> {
        if let Some(ws) = self.surfaces.get(surface_id) {
            return ws.chart;
        }
        let mut active = Vec::new();
        self.tables
            .surface_written_meta(surface_id, 0, &mut active)
            .and_then(|(chart, _)| chart)
    }

    fn surface_normal_reversed(&self, surface_id: &str) -> bool {
        if let Some(ws) = self.surfaces.get(surface_id) {
            return ws.reversed_normal;
        }
        let mut active = Vec::new();
        self.tables
            .surface_written_meta(surface_id, 0, &mut active)
            .is_some_and(|(_, rev)| rev)
    }

    fn surface_is_fitted_helix(&self, surface_id: &str) -> bool {
        self.tables
            .procedural_surfaces
            .get(surface_id)
            .is_some_and(|procedural| {
                self.pre_resolved
                    .fitted_helix_surface_ids
                    .contains(procedural.id.as_str())
            })
    }

    fn get_curve(&mut self, id: &'a str) -> Option<Ref> {
        if let Some(&r) = self.curves.get(id) {
            return Some(r);
        }
        self.tables
            .curves
            .index_of(id)
            .and_then(|idx| self.owners.curves.get(idx).copied())
            .filter(|&owner| owner < self.slice_id)?;
        let r = self.alloc_external(ExternalKey::Curve(id));
        self.curves.insert(id, r);
        Some(r)
    }

    fn insert_curve(&mut self, id: &'a str, r: Ref) {
        self.curves.insert(id, r);
        self.out.owned_curves.push((id, r));
    }

    fn get_edge(&mut self, id: &'a str) -> Option<Vec<Ref>> {
        if let Some(r) = self.edges.get(id) {
            return Some(r.clone());
        }
        self.tables
            .edges
            .index_of(id)
            .and_then(|idx| self.owners.edges.get(idx).copied())
            .filter(|&owner| owner < self.slice_id)?;
        let r = self.alloc_external(ExternalKey::Edge(id));
        let refs = vec![r];
        self.edges.insert(id, refs.clone());
        Some(refs)
    }

    fn insert_edge(&mut self, id: &'a str, refs: Vec<Ref>) {
        self.edges.insert(id, refs.clone());
        self.out.owned_edges.push((id, refs));
    }

    fn get_edge_occ(&mut self, id: &'a str, occ: usize) -> Option<Vec<Ref>> {
        if let Some(r) = self.edge_occs.get(&(id, occ)) {
            return Some(r.clone());
        }
        self.owners
            .edge_occs
            .get(&(id, occ))
            .copied()
            .filter(|&owner| owner < self.slice_id)?;
        let r = self.alloc_external(ExternalKey::EdgeOcc(id, occ));
        let refs = vec![r];
        self.edge_occs.insert((id, occ), refs.clone());
        Some(refs)
    }

    fn insert_edge_occ(&mut self, id: &'a str, occ: usize, refs: Vec<Ref>) {
        self.edge_occs.insert((id, occ), refs.clone());
        self.out.owned_edge_occs.push(((id, occ), refs));
    }

    fn get_edge_midpoint(&mut self, id: &'a str) -> Option<Ref> {
        if let Some(&r) = self.edge_midpoints.get(id) {
            return Some(r);
        }
        self.owners
            .edge_midpoints
            .get(id)
            .copied()
            .filter(|&owner| owner < self.slice_id)?;
        let r = self.alloc_external(ExternalKey::EdgeMidpoint(id));
        self.edge_midpoints.insert(id, r);
        Some(r)
    }

    fn insert_edge_midpoint(&mut self, id: &'a str, r: Ref) {
        self.edge_midpoints.insert(id, r);
        self.out.owned_edge_midpoints.push((id, r));
    }

    fn get_vertex(&mut self, id: &'a str) -> Option<Ref> {
        if let Some(&r) = self.vertices.get(id) {
            return Some(r);
        }
        self.tables
            .vertices
            .index_of(id)
            .and_then(|idx| self.owners.vertices.get(idx).copied())
            .filter(|&owner| owner < self.slice_id)?;
        let r = self.alloc_external(ExternalKey::Vertex(id));
        self.vertices.insert(id, r);
        Some(r)
    }

    fn insert_vertex(&mut self, id: &'a str, r: Ref) {
        self.vertices.insert(id, r);
        self.out.owned_vertices.push((id, r));
    }

    fn insert_point(&mut self, id: &'a str, r: Ref) {
        self.out.owned_points.push((id, r));
    }

    fn insert_face(&mut self, id: &'a str, r: Ref) {
        self.out.owned_faces.push((id, r));
    }

    fn depth(&self) -> usize {
        self.depth
    }

    fn set_depth(&mut self, depth: usize) {
        self.depth = depth;
    }

    fn insert_active_surface(&mut self, id: &'a str) -> bool {
        self.active_surfaces.insert(id)
    }

    fn remove_active_surface(&mut self, id: &str) {
        self.active_surfaces.remove(id);
    }

    fn insert_active_curve(&mut self, id: &'a str) -> bool {
        self.active_curves.insert(id)
    }

    fn remove_active_curve(&mut self, id: &str) {
        self.active_curves.remove(id);
    }

    fn resolve_unsolved_helix_surface(
        &mut self,
        id: &'a str,
        _helix: &'a HelixSurfaceConstruction,
    ) -> Option<NurbsSurface> {
        if self.failed_helix_fits.contains(id) {
            return None;
        }
        match self.pre_resolved.helix_surfaces.get(id) {
            Some(Ok(nurbs)) => Some(nurbs.clone()),
            Some(Err(reason)) => {
                self.failed_helix_fits.insert(id);
                self.out.failed_helix_fits.push((id, *reason));
                None
            }
            None => {
                self.needs_serial = true;
                None
            }
        }
    }

    fn resolve_approx_surface(
        &mut self,
        surface_id: &'a str,
    ) -> Option<(&'a str, SolvedSurfaceGeometry)> {
        let procedural = self.tables.procedural_surfaces.get(surface_id)?.id.as_str();
        match self.pre_resolved.surfaces.get(surface_id) {
            Some(surface) => surface.clone().map(|s| (procedural, s)),
            None => {
                self.needs_serial = true;
                None
            }
        }
    }

    fn resolve_unsolved_helix_curve(
        &mut self,
        id: &'a str,
        _helix: &'a HelixCurveConstruction,
    ) -> Option<NurbsCurve> {
        if self.failed_helix_fits.contains(id) {
            return None;
        }
        match self.pre_resolved.helix_curves.get(id) {
            Some(Ok(nurbs)) => Some(nurbs.clone()),
            Some(Err(reason)) => {
                self.failed_helix_fits.insert(id);
                self.out.failed_helix_fits.push((id, *reason));
                None
            }
            None => {
                self.needs_serial = true;
                None
            }
        }
    }

    fn resolve_curve_fallback(
        &mut self,
        curve_id: &'a str,
        geometry: &'a CurveGeometry,
    ) -> Option<(SolvedCurveGeometry, Option<&'a str>)> {
        if let Some(entry) = self.pre_resolved.curves.get(curve_id) {
            return match entry {
                PreCurve::Sampled(g) => {
                    let proc_id = self.tables.procedural_curves.get(curve_id)?.id.as_str();
                    Some((g.clone(), Some(proc_id)))
                }
                PreCurve::Chart(g) => Some((g.clone(), None)),
                PreCurve::Solved => geometry.solved().cloned().map(|g| (g, None)),
                PreCurve::None => None,
            };
        }
        if matches!(
            self.tables
                .procedural_curves
                .get(curve_id)
                .map(|p| p.definition()),
            Some(ProceduralCurveDefinition::Intersection { .. })
        ) || !geometry::curve_is_supported(geometry)
        {
            self.needs_serial = true;
            return None;
        }
        geometry.solved().cloned().map(|g| (g, None))
    }

    fn push_analytic_surface(&mut self, surface: WrittenAnalyticSurface<'a>) {
        self.out.written_analytic_surfaces.push(surface);
    }

    fn record_written_procedural_surface(&mut self, id: &'a str) {
        self.out.written_procedural_surfaces.push(id);
    }

    fn record_written_procedural_curve(&mut self, id: &'a str) {
        self.out.written_procedural_curves.push(id);
    }

    fn record_fitted_helix_surface(&mut self, id: &'a str) {
        self.out.fitted_helix_surfaces.push(id);
    }

    fn record_fitted_helix_curve(&mut self, id: &'a str) {
        self.out.fitted_helix_curves.push(id);
    }

    fn record_sampled_surface(&mut self, id: &'a str) {
        self.out.sampled_surfaces.push(id);
    }

    fn record_sampled_curve(&mut self, id: &'a str) {
        self.out.sampled_curves.push(id);
    }

    fn record_non_finite_carrier(&mut self, id: &'a str) {
        self.out.non_finite_carriers.push(id);
    }

    fn record_non_finite_construction(&mut self, id: &'a str) {
        self.out.non_finite_constructions.push(id);
    }

    fn record_curveless_edge(&mut self, id: &'a str) {
        self.out.curveless_edges.push(id);
    }

    fn record_point_loop_curve(&mut self, id: &'a str) {
        self.out.point_loop_curves.push(id);
    }

    fn record_point_loop_point(&mut self, id: &'a str) {
        self.out.point_loop_points.push(id);
    }

    fn record_unknown_surface_face(&mut self, id: &'a str) {
        self.out.unknown_surface_faces.push(id);
    }

    fn record_unsplit_open_edge(&mut self, id: &'a str) {
        self.out.unsplit_open_edges.push(id);
    }

    fn record_fitted_surface_pcurve(&mut self, id: &'a str) {
        self.out.fitted_surface_pcurves.push(id);
    }

    fn record_unwritten_pcurve_carrier(&mut self, id: &'a str) {
        self.out.unwritten_pcurve_carriers.push(id);
    }

    fn record_edge_split_error(&mut self, error: CodecError) {
        self.out.edge_split_error.get_or_insert(error);
    }

    fn topology_relation_loss(&mut self, identity: String, code: StepLossCode, message: String) {
        self.out.loss_events.push((
            self.current_face_idx,
            LossEvent::Relation {
                identity,
                code,
                message,
            },
        ));
    }

    fn loss(&mut self, code: StepLossCode, message: String) {
        self.out
            .loss_events
            .push((self.current_face_idx, LossEvent::Direct { code, message }));
    }
}

struct PrePassCollector<'a, 't> {
    tables: &'t ModelTables<'a>,
    owners: FirstOwnerMap<'a>,
    active_surfaces: Vec<&'a str>,
    active_curves: Vec<&'a str>,
    needed_approx_surfaces: Vec<&'a str>,
    seen_approx_surfaces: FastSet<&'a str>,
    needed_helix_surfaces: Vec<(&'a str, &'a HelixSurfaceConstruction)>,
    seen_helix_surfaces: FastSet<&'a str>,
    needed_exact_curves: Vec<&'a str>,
    seen_exact_curves: FastSet<&'a str>,
    needed_helix_curves: Vec<(&'a str, &'a HelixCurveConstruction)>,
    seen_helix_curves: FastSet<&'a str>,
    coincident_open_cache: FastMap<usize, bool>,
}

impl<'a, 't> PrePassCollector<'a, 't> {
    fn new(tables: &'t ModelTables<'a>) -> Self {
        Self {
            tables,
            owners: FirstOwnerMap::new(tables),
            active_surfaces: Vec::new(),
            active_curves: Vec::new(),
            needed_approx_surfaces: Vec::new(),
            seen_approx_surfaces: FastSet::default(),
            needed_helix_surfaces: Vec::new(),
            seen_helix_surfaces: FastSet::default(),
            needed_exact_curves: Vec::new(),
            seen_exact_curves: FastSet::default(),
            needed_helix_curves: Vec::new(),
            seen_helix_curves: FastSet::default(),
            coincident_open_cache: FastMap::default(),
        }
    }

    fn is_coincident_open_edge(&mut self, edge_idx: usize, edge: &Edge) -> bool {
        if let Some(&cached) = self.coincident_open_cache.get(&edge_idx) {
            return cached;
        }
        let coincident = (|| {
            let ends = edge.ends.as_ref().filter(|ends| ends.start != ends.end)?;
            let pos = |id: &cadmpeg_ir::ids::VertexId| {
                let v = self.tables.vertices.get(id.as_str()).copied()?;
                Some(
                    self.tables
                        .points
                        .get(v.point.as_str())
                        .copied()?
                        .position()
                        .get(),
                )
            };
            let (Some(start), Some(end)) = (pos(&ends.start), pos(&ends.end)) else {
                return None;
            };
            Some(curve_endpoints_coincident(
                [start, end],
                self.tables.ir.tolerances.linear.get(),
            ))
        })()
        .unwrap_or(false);
        self.coincident_open_cache.insert(edge_idx, coincident);
        coincident
    }

    fn visit_vertex(&mut self, vertex_id: &'a str, slice_id: usize) {
        let Some(idx) = self.tables.vertices.index_of(vertex_id) else {
            return;
        };
        if self.owners.vertices[idx] == usize::MAX {
            self.owners.vertices[idx] = slice_id;
        }
    }

    fn visit_surface(&mut self, surface_id: &'a str, slice_id: usize) -> bool {
        let Some((idx, surf)) = self.tables.surfaces.get_indexed(surface_id) else {
            return false;
        };
        if self.owners.surfaces[idx] != usize::MAX {
            return true;
        }
        if self.active_surfaces.len() >= 256 || self.active_surfaces.contains(&surf.id.as_str()) {
            return false;
        }
        self.active_surfaces.push(surf.id.as_str());
        let solved = surf.geometry.solved();
        let mut ok = true;
        if let Some(procedural) = self.tables.procedural_surfaces.get(surface_id).copied() {
            let def = procedural.definition();
            if will_emit_procedural_surface(solved, def) {
                ok = match def {
                    ProceduralSurfaceDefinition::LinearSweep(p) => {
                        self.visit_curve(p.directrix().as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::Extrusion(p) => {
                        self.visit_curve(p.directrix().as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::AxisRevolution(p) => {
                        self.visit_curve(p.directrix().as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::ParallelOffset(p) => {
                        self.visit_surface(p.support().as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::Offset(p) => {
                        self.visit_surface(p.support().as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::Subset(p) => {
                        self.visit_surface(p.support().as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::Replica { source, .. } => {
                        self.visit_surface(source.as_str(), slice_id)
                    }
                    ProceduralSurfaceDefinition::DegenerateTorus { .. } => true,
                    _ => false,
                };
            } else if let Some((id, helix)) = self.tables.unsolved_helix_surface(surface_id) {
                if self.seen_helix_surfaces.insert(id) {
                    self.needed_helix_surfaces.push((id, helix));
                }
            } else if solved.is_some_and(geometry::surface_is_supported) {
                ok = true;
            } else if self.seen_approx_surfaces.insert(surf.id.as_str()) {
                self.needed_approx_surfaces.push(surf.id.as_str());
            }
        } else if let Some((id, helix)) = self.tables.unsolved_helix_surface(surface_id) {
            if self.seen_helix_surfaces.insert(id) {
                self.needed_helix_surfaces.push((id, helix));
            }
        } else {
            ok = solved.is_some_and(geometry::surface_is_supported);
        }
        self.active_surfaces.pop();
        if ok {
            self.owners.surfaces[idx] = slice_id;
        }
        ok
    }

    fn visit_curve(&mut self, curve_id: &'a str, slice_id: usize) -> bool {
        let Some((idx, curve)) = self.tables.curves.get_indexed(curve_id) else {
            return false;
        };
        if self.owners.curves[idx] != usize::MAX {
            return true;
        }
        if self.active_curves.len() >= 256 || self.active_curves.contains(&curve.id.as_str()) {
            return false;
        }
        self.active_curves.push(curve.id.as_str());
        let proc_def = self
            .tables
            .procedural_curves
            .get(curve_id)
            .copied()
            .map(|p| (p.id.as_str(), p.definition()));
        let mut ok = true;
        if let Some((_, def)) = proc_def.filter(|(_, d)| will_emit_procedural_curve(d)) {
            ok = match def {
                ProceduralCurveDefinition::Subset(p) => {
                    self.visit_curve(p.source().as_str(), slice_id)
                }
                ProceduralCurveDefinition::Replica { source, .. } => {
                    self.visit_curve(source.as_str(), slice_id)
                }
                ProceduralCurveDefinition::SpatialOffset(p) => {
                    self.visit_curve(p.source().as_str(), slice_id)
                }
                _ => false,
            };
        } else if let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
            &curve.geometry
        {
            for seg in segments {
                if !self.visit_curve(seg.curve.as_str(), slice_id) {
                    ok = false;
                    break;
                }
            }
        } else if let Some((id, helix)) = self.tables.unsolved_helix(curve_id) {
            if self.seen_helix_curves.insert(id) {
                self.needed_helix_curves.push((id, helix));
            }
        } else if (matches!(
            proc_def.map(|(_, d)| d),
            Some(ProceduralCurveDefinition::Intersection { .. })
        ) || !geometry::curve_is_supported(&curve.geometry))
            && self.seen_exact_curves.insert(curve.id.as_str())
        {
            self.needed_exact_curves.push(curve.id.as_str());
        }
        self.active_curves.pop();
        if ok {
            self.owners.curves[idx] = slice_id;
        }
        ok
    }

    /// Visit `face_id` in exact emission order, marking first-owners and
    /// returning `true` if `slice_id` must fall back to serial (e.g., an
    /// external edge is a coincident open edge whose midpoint split count is
    /// unknown ahead of time).
    fn visit_face(&mut self, face_id: &'a str, slice_id: usize) -> bool {
        let Some(face) = self.tables.faces.get(face_id).copied() else {
            return false;
        };
        if face.loops.is_partial() {
            return false;
        }
        let outer = self.tables.implicit_outer_bounds.get(face_id);
        if matches!(
            outer,
            Some(super::implicit_outer::OuterBound::Unwritable(_))
        ) {
            return false;
        }
        if !self.visit_surface(face.surface.as_str(), slice_id) {
            return false;
        }
        if let Some(super::implicit_outer::OuterBound::Closed(bound)) = outer {
            if let super::closed_surfaces::ClosedBound::Spindle(spindle) = bound.as_ref() {
                for v in spindle.vertices() {
                    if let Some(vertex) = self.tables.vertices.get(v.as_str()).copied() {
                        self.visit_vertex(vertex.id.as_str(), slice_id);
                    }
                }
            }
        }
        let Some(face_loops) = face.loops.boundary() else {
            return false;
        };
        let mut needs_serial = false;
        let seam_ring: Vec<bool> = face_loops
            .iter()
            .map(|lid| self.tables.seam_rings.contains_key(lid.as_str()))
            .collect();
        let loop_ids: Vec<&'a str> = face_loops
            .iter()
            .map(cadmpeg_ir::ids::LoopId::as_str)
            .collect();
        for index in (0..loop_ids.len())
            .filter(|i| !seam_ring[*i])
            .chain((0..loop_ids.len()).filter(|i| seam_ring[*i]))
        {
            let lid = loop_ids[index];
            let Some(lp) = self.tables.loops.get(lid).copied() else {
                continue;
            };
            match &lp.boundary {
                cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, .. } => {
                    self.visit_vertex(vertex.as_str(), slice_id);
                    continue;
                }
                cadmpeg_ir::topology::LoopBoundary::Ring(_) => {
                    if let Some((vertex, _)) = self.tables.point_loop(lp) {
                        self.visit_vertex(vertex.as_str(), slice_id);
                        continue;
                    }
                    if seam_ring[index] {
                        if let Some(ring) = self.tables.seam_rings.get(lid) {
                            self.visit_vertex(ring.pole.as_str(), slice_id);
                            continue;
                        }
                    }
                }
            }
            let has_extent = lp.coedges().iter().any(|cid| {
                self.tables
                    .coedges
                    .get(cid.as_str())
                    .copied()
                    .and_then(|c| self.tables.edges.get(c.edge.as_str()).copied())
                    .is_some_and(|e| {
                        single_vertex(e).is_none()
                            || e.curve()
                                .and_then(|cur| self.tables.curves.get(cur.as_str()).copied())
                                .is_some_and(|c| {
                                    !matches!(
                                        c.geometry.solved(),
                                        Some(SolvedCurveGeometry::Degenerate(_))
                                    )
                                })
                    })
            });
            for cid in lp.coedges() {
                let Some(coedge) = self.tables.coedges.get(cid.as_str()).copied() else {
                    continue;
                };
                let Some((edge_idx, edge)) = self.tables.edges.get_indexed(coedge.edge.as_str())
                else {
                    continue;
                };
                let Some(curve_id) = edge.curve() else {
                    continue;
                };
                if let Some(curve) = self.tables.curves.get(curve_id.as_str()).copied() {
                    if !geometry::curve_is_supported(&curve.geometry) {
                        self.visit_curve(curve.id.as_str(), slice_id);
                    }
                    if matches!(
                        curve.geometry.solved(),
                        Some(SolvedCurveGeometry::Degenerate(_))
                    ) && single_vertex(edge).is_some()
                        && has_extent
                    {
                        continue;
                    }
                }
                if let Some(&occ) = self.tables.coedge_edge_occurrences.get(coedge.id.as_str()) {
                    let key = (edge.id.as_str(), occ);
                    let prev_occ = self.owners.edge_occs.get(&key).copied();
                    if let Some(owner) = prev_occ {
                        if owner < slice_id && self.is_coincident_open_edge(edge_idx, edge) {
                            needs_serial = true;
                        }
                    } else {
                        self.owners.edge_occs.insert(key, slice_id);
                        if self.owners.edges[edge_idx] == usize::MAX {
                            self.owners.edges[edge_idx] = slice_id;
                        }
                        if let Some(ends) = &edge.ends {
                            self.visit_vertex(ends.start.as_str(), slice_id);
                            self.visit_vertex(ends.end.as_str(), slice_id);
                        }
                        self.visit_curve(curve_id.as_str(), slice_id);
                        if let Some(uses) = self.tables.edge_occurrence_pcurves.get(&key) {
                            for use_ in uses {
                                self.visit_surface(use_.surface, slice_id);
                            }
                        }
                        self.owners
                            .edge_midpoints
                            .entry(edge.id.as_str())
                            .or_insert(slice_id);
                    }
                    if let Some(&mid_owner) = self.owners.edge_midpoints.get(edge.id.as_str()) {
                        if mid_owner < slice_id && self.is_coincident_open_edge(edge_idx, edge) {
                            needs_serial = true;
                        }
                    }
                } else {
                    let prev = self.owners.edges[edge_idx];
                    if prev == usize::MAX {
                        self.owners.edges[edge_idx] = slice_id;
                        if let Some(ends) = &edge.ends {
                            self.visit_vertex(ends.start.as_str(), slice_id);
                            self.visit_vertex(ends.end.as_str(), slice_id);
                        }
                        self.visit_curve(curve_id.as_str(), slice_id);
                        if let Some(uses) = self.tables.edge_coedges.get(edge.id.as_str()) {
                            for use_ in uses {
                                self.visit_surface(use_.surface, slice_id);
                            }
                        }
                    } else if prev < slice_id && self.is_coincident_open_edge(edge_idx, edge) {
                        needs_serial = true;
                    }
                }
            }
        }
        needs_serial
    }

    fn mark_wire_edges_owned(&mut self, shells: &[ShellId], slice_id: usize) {
        for shell_id in shells {
            let Some(shell) = self.tables.shells.get(shell_id.as_str()).copied() else {
                continue;
            };
            for edge_id in shell.wire_edges() {
                let Some((edge_idx, edge)) = self.tables.edges.get_indexed(edge_id.as_str()) else {
                    continue;
                };
                if self.owners.edges[edge_idx] == usize::MAX {
                    self.owners.edges[edge_idx] = slice_id;
                    if let Some(ends) = &edge.ends {
                        self.visit_vertex(ends.start.as_str(), slice_id);
                        self.visit_vertex(ends.end.as_str(), slice_id);
                    }
                    if let Some(curve_id) = edge.curve() {
                        self.visit_curve(curve_id.as_str(), slice_id);
                    }
                    if let Some(uses) = self.tables.edge_coedges.get(edge.id.as_str()) {
                        for use_ in uses {
                            self.visit_surface(use_.surface, slice_id);
                        }
                    }
                }
            }
        }
    }
}

impl<'a> Builder<'a> {
    /// Emit all shape items using the 2-stage parallel region/face symbolic
    /// emitter when profitable, falling back cleanly to serial execution for
    /// tiny models or on any resource refusal / unexpected cross-chunk mismatch.
    pub(super) fn emit_shape_items_parallel(&mut self, context: Ref, workers: usize) -> Vec<Ref> {
        if workers < 2 {
            return self.emit_shape_items_serial(context);
        }

        let mut region_kinds = Vec::with_capacity(self.tables.ir.geometry.regions.len());
        let mut total_faces = 0_usize;
        let mut closed_shells_to_check: Vec<&'a cadmpeg_ir::topology::Shell> = Vec::new();
        let mut non_manifold_regions: Vec<Vec<ShellId>> = Vec::new();

        for region in &self.tables.ir.geometry.regions {
            if self.tables.omitted_prototype_bodies.contains(&region.body) {
                region_kinds.push(RegionKind::Omitted);
                continue;
            }
            let complete = self.tables.children.complete_shells(region);
            let partial = complete.is_none();
            let region_shells: Vec<ShellId> = match complete {
                Some(shells) => shells.to_vec(),
                None => region.stated_shells().cloned().collect(),
            };
            let body_kind = self
                .tables
                .bodies
                .get(region.body.as_str())
                .copied()
                .map_or(BodyKind::General, |body| body.kind);
            let has_surface_topology = region_shells.iter().any(|shell_id| {
                self.tables
                    .shells
                    .get(shell_id.as_str())
                    .copied()
                    .is_some_and(|shell| {
                        !self
                            .tables
                            .children
                            .stated_shell_faces(&shell.id)
                            .is_empty()
                    })
            });
            let has_wire_topology = region_shells.iter().any(|shell_id| {
                self.tables
                    .shells
                    .get(shell_id.as_str())
                    .copied()
                    .is_some_and(|shell| !shell.members.is_empty())
            });
            let mixed_wire = body_kind == BodyKind::General && has_wire_topology;
            if body_kind == BodyKind::Wire
                || (body_kind == BodyKind::General && !has_surface_topology)
            {
                region_kinds.push(RegionKind::Wire {
                    region,
                    shells: region_shells,
                });
                continue;
            }
            let closed = body_kind == BodyKind::Solid;
            if !closed && !mixed_wire && self.surface_set_qualifies(&region_shells) {
                region_kinds.push(RegionKind::SurfaceSet {
                    region,
                    shells: region_shells,
                });
                continue;
            }
            let Some((outer_id, void_ids)) = region_shells.split_first() else {
                region_kinds.push(RegionKind::Empty { region });
                continue;
            };
            if closed && !partial {
                non_manifold_regions.push(region_shells.clone());
            }
            let outer_id = outer_id.clone();
            let void_ids = void_ids.to_vec();
            let mut shell_plans = Vec::with_capacity(1 + void_ids.len());
            for (ord, sid) in region_shells.iter().enumerate() {
                let reversed = if ord == 0 { false } else { closed };
                if let Some(shell) = self.tables.shells.get(sid.as_str()).copied() {
                    let faces = self.tables.children.stated_shell_faces(&shell.id);
                    let face_ids: Vec<&'a str> = faces.iter().map(|f| f.id.as_str()).collect();
                    total_faces += face_ids.len();
                    if closed && !face_ids.is_empty() {
                        closed_shells_to_check.push(shell);
                    }
                    shell_plans.push(BrepShellPlan {
                        shell_id: sid.clone(),
                        reversed,
                        face_ids,
                        is_closed: false,
                        slice_indices: Vec::new(),
                    });
                } else {
                    shell_plans.push(BrepShellPlan {
                        shell_id: sid.clone(),
                        reversed,
                        face_ids: Vec::new(),
                        is_closed: false,
                        slice_indices: Vec::new(),
                    });
                }
            }
            region_kinds.push(RegionKind::Brep {
                region,
                shells: region_shells,
                outer_id,
                void_ids,
                closed,
                partial,
                mixed_wire,
                shell_plans,
            });
        }

        if total_faces < PARALLEL_FACE_THRESHOLD {
            return self.emit_shape_items_serial(context);
        }

        // Run split_non_manifold_edges before Stage 1 (populates immutable
        // tables in ModelTables).
        if !non_manifold_regions.is_empty() {
            let ir = self.tables.ir;
            let schema = self.tables.schema;
            let mut tables =
                std::mem::replace(&mut self.tables, empty_tables_placeholder(ir, schema));
            for shells in &non_manifold_regions {
                split_non_manifold_edges_into(&mut tables, shells);
            }
            self.tables = tables;
        }

        // Precompute `shell_is_closed` in parallel across shells.
        let shell_closed_flags = if closed_shells_to_check.len() >= 2 {
            let tables = &self.tables;
            let schedule = cadmpeg_core::parallelism::Schedule {
                serial_span: std::time::Duration::ZERO,
                workers,
            };
            let ordered = schedule.ordered(
                closed_shells_to_check.len(),
                |i| tables.shell_is_closed(closed_shells_to_check[i]),
                || Some(tables),
                |tables, i| tables.shell_is_closed(closed_shells_to_check[i]),
            );
            let mut flags = ordered.serial;
            flags.extend(ordered.parallel);
            flags
        } else {
            closed_shells_to_check
                .iter()
                .map(|shell| self.tables.shell_is_closed(shell))
                .collect()
        };
        let mut closed_cursor = 0_usize;
        for kind in &mut region_kinds {
            if let RegionKind::Brep {
                closed,
                shell_plans,
                ..
            } = kind
            {
                if *closed {
                    for sp in shell_plans {
                        if !sp.face_ids.is_empty() {
                            sp.is_closed = shell_closed_flags[closed_cursor];
                            closed_cursor += 1;
                        }
                    }
                }
            }
        }

        // Build ShellSlices & WorkerTasks while running FirstOwnerMap pre-pass.
        let mut pre = PrePassCollector::new(&self.tables);
        let mut tasks: Vec<WorkerTask<'a>> = Vec::new();
        let mut current_slices: Vec<ShellSlice<'a>> = Vec::new();
        let mut current_faces = 0_usize;
        let mut next_slice_id = 0_usize;
        let mut all_slice_meta: Vec<(&'a str, Vec<&'a str>, bool)> = Vec::new();

        let flush_task = |tasks: &mut Vec<WorkerTask<'a>>,
                          current_slices: &mut Vec<ShellSlice<'a>>,
                          current_faces: &mut usize| {
            if !current_slices.is_empty() {
                let slices = std::mem::take(current_slices);
                let weight = cadmpeg_core::decode::u64_from_index(*current_faces);
                tasks.push(WorkerTask { slices, weight });
                *current_faces = 0;
            }
        };

        for kind in &mut region_kinds {
            match kind {
                RegionKind::Omitted | RegionKind::Empty { .. } => {}
                RegionKind::Wire { shells, .. } => {
                    flush_task(&mut tasks, &mut current_slices, &mut current_faces);
                    let marker_id = next_slice_id;
                    next_slice_id += 1;
                    all_slice_meta.push(("", Vec::new(), true));
                    pre.mark_wire_edges_owned(shells, marker_id);
                }
                RegionKind::SurfaceSet { shells, .. } => {
                    flush_task(&mut tasks, &mut current_slices, &mut current_faces);
                    let marker_id = next_slice_id;
                    next_slice_id += 1;
                    all_slice_meta.push(("", Vec::new(), true));
                    for sid in shells {
                        if let Some(shell) = self.tables.shells.get(sid.as_str()).copied() {
                            for face in self.tables.children.stated_shell_faces(&shell.id) {
                                pre.visit_surface(face.surface.as_str(), marker_id);
                            }
                        }
                    }
                }
                RegionKind::Brep {
                    region,
                    shells,
                    mixed_wire,
                    shell_plans,
                    ..
                } => {
                    let body_id = region.body.as_str();
                    for sp in shell_plans.iter_mut() {
                        let mut start = 0_usize;
                        while start < sp.face_ids.len() {
                            let avail = TARGET_CHUNK_FACES
                                .checked_sub(current_faces)
                                .filter(|&n| n > 0)
                                .unwrap_or(1);
                            let take = avail.min(sp.face_ids.len() - start);
                            let slice_faces = sp.face_ids[start..start + take].to_vec();
                            let slice_id = next_slice_id;
                            next_slice_id += 1;
                            let mut needs_serial = false;
                            for &fid in &slice_faces {
                                if pre.visit_face(fid, slice_id) {
                                    needs_serial = true;
                                }
                            }
                            all_slice_meta.push((body_id, slice_faces.clone(), needs_serial));
                            sp.slice_indices.push(slice_id);
                            current_slices.push(ShellSlice {
                                slice_id,
                                body_id,
                                face_ids: slice_faces,
                                reversed: sp.reversed,
                                needs_serial,
                            });
                            current_faces += take;
                            start += take;
                            if current_faces >= TARGET_CHUNK_FACES {
                                flush_task(&mut tasks, &mut current_slices, &mut current_faces);
                            }
                        }
                    }
                    if *mixed_wire || has_any_wire_or_free(&self.tables, shells) {
                        let marker_id = next_slice_id;
                        next_slice_id += 1;
                        all_slice_meta.push(("", Vec::new(), true));
                        pre.mark_wire_edges_owned(shells, marker_id);
                    }
                }
            }
        }
        flush_task(&mut tasks, &mut current_slices, &mut current_faces);

        // Pre-resolve Approximator & Helices fits in exact first-owner order.
        let mut pre_resolved = PreResolved::new();
        for surface_id in pre.needed_approx_surfaces {
            if self.approximations.resource_limit().is_some() {
                break;
            }
            let solved = self.approximations.surface(surface_id);
            pre_resolved.surfaces.insert(surface_id, solved);
        }
        for (id, helix) in pre.needed_helix_surfaces {
            if self.failed_helix_fits.contains_key(id) {
                pre_resolved
                    .helix_surfaces
                    .insert(id, Err(self.failed_helix_fits[id]));
                continue;
            }
            let tolerance = self.tables.ir.tolerances.linear;
            match self.helix_surfaces.fit(
                self.context,
                id,
                helix,
                cadmpeg_core::parallelism(),
                |h| cadmpeg_ir::eval::helix_nurbs::helix_surface_nurbs(h, tolerance),
            ) {
                Ok(fitted) => {
                    pre_resolved.fitted_helix_surface_ids.insert(id);
                    pre_resolved.helix_surfaces.insert(id, Ok(fitted));
                }
                Err(err) => {
                    let reason = super::helix_fit_failure(&err);
                    self.failed_helix_fits.insert(id.to_owned(), reason);
                    pre_resolved.helix_surfaces.insert(id, Err(reason));
                }
            }
        }
        for curve_id in pre.needed_exact_curves {
            if self.approximations.resource_limit().is_some() {
                break;
            }
            let entry = if let Some(exact) = self.approximations.exact_intersection(curve_id) {
                PreCurve::Sampled(exact)
            } else if let Some(chart) = self.approximations.chart_on_edge_vertices(curve_id) {
                PreCurve::Chart(chart)
            } else if self
                .tables
                .curves
                .get(curve_id)
                .copied()
                .is_some_and(|c| geometry::curve_is_supported(&c.geometry))
            {
                PreCurve::Solved
            } else if let Some(sampled) = self.approximations.curve(curve_id) {
                PreCurve::Sampled(sampled)
            } else {
                PreCurve::None
            };
            pre_resolved.curves.insert(curve_id, entry);
        }
        for (id, helix) in pre.needed_helix_curves {
            if self.failed_helix_fits.contains_key(id) {
                pre_resolved
                    .helix_curves
                    .insert(id, Err(self.failed_helix_fits[id]));
                continue;
            }
            let tolerance = self.tables.ir.tolerances.linear;
            match self
                .helix_curves
                .fit(self.context, id, helix, cadmpeg_core::parallelism(), |h| {
                    cadmpeg_ir::eval::helix_nurbs::helix_nurbs(h, tolerance)
                }) {
                Ok(fitted) => {
                    pre_resolved.helix_curves.insert(id, Ok(fitted));
                }
                Err(err) => {
                    let reason = super::helix_fit_failure(&err);
                    self.failed_helix_fits.insert(id.to_owned(), reason);
                    pre_resolved.helix_curves.insert(id, Err(reason));
                }
            }
        }

        let owners = pre.owners;

        // Stage 1 + Stage 2 in bounded waves so peak live SliceOutput memory
        // stays small (~2 * workers tasks) instead of buffering an entire
        // multi-thousand-face model before stitching.
        let mut slice_slots: Vec<Option<SliceOutput<'a>>> =
            (0..next_slice_id).map(|_| None).collect();
        let wave_size = workers.checked_mul(2).unwrap_or(workers).max(16);
        let mut next_task = 0_usize;
        let mut parallel_active = true;
        let mut wave_end_slice = 0_usize;

        let dispatch_wave = |context: &DecodeContext<'_>,
                             tables_ref: &ModelTables<'a>,
                             owners_ref: &FirstOwnerMap<'a>,
                             pre_resolved_ref: &PreResolved<'a>,
                             tasks: &[WorkerTask<'a>],
                             next_task: &mut usize,
                             wave_end_slice: &mut usize,
                             slice_slots: &mut [Option<SliceOutput<'a>>],
                             parallel_active: &mut bool| {
            let start = *next_task;
            let end = start
                .checked_add(wave_size)
                .unwrap_or(tasks.len())
                .min(tasks.len());
            if start >= end {
                *parallel_active = false;
                return;
            }
            let wave = &tasks[start..end];
            *next_task = end;
            if let Some(last_slice) = wave.last().and_then(|t| t.slices.last()) {
                *wave_end_slice = last_slice.slice_id + 1;
            }
            let forks = context.fork_each_with(
                ForkOptions {
                    workers,
                    max_inflight_weight: None,
                },
                wave,
                |task| task.weight,
                |fork_ctx, task| {
                    let mut slice_outputs = Vec::with_capacity(task.slices.len());
                    let mut store =
                        LocalStore::new(tables_ref, owners_ref, pre_resolved_ref, fork_ctx, 0, 0);
                    for slice in &task.slices {
                        if slice.needs_serial {
                            slice_outputs.push(SliceOutput::new(tables_ref.schema, 0));
                            continue;
                        }
                        store.reset_for_slice(slice.slice_id, slice.face_ids.len());
                        store.out.emitter.write_for(Some(slice.body_id));
                        for (face_idx, &fid) in slice.face_ids.iter().enumerate() {
                            store.current_face_idx = face_idx;
                            let r = emit_face_with(&mut store, fid, slice.reversed);
                            store.out.face_refs.push(r);
                        }
                        let mut out = store.take_out();
                        if out.face_refs.len() != slice.face_ids.len() {
                            out.face_refs.clear();
                        }
                        slice_outputs.push(out);
                    }
                    Some(TaskOutput {
                        slices: slice_outputs,
                    })
                },
            );
            for (task, forked) in wave.iter().zip(forks) {
                if !context.commit_fork(&forked) {
                    *parallel_active = false;
                    return;
                }
                let any_needs_serial = forked
                    .value
                    .slices
                    .iter()
                    .zip(&task.slices)
                    .any(|(out, s)| s.needs_serial || out.face_refs.len() != s.face_ids.len());
                if any_needs_serial {
                    for (slice_out, s) in forked.value.slices.into_iter().zip(&task.slices) {
                        if !s.needs_serial && slice_out.face_refs.len() == s.face_ids.len() {
                            slice_slots[s.slice_id] = Some(slice_out);
                        }
                    }
                    *parallel_active = false;
                    return;
                }
                for (slice_out, s) in forked.value.slices.into_iter().zip(&task.slices) {
                    slice_slots[s.slice_id] = Some(slice_out);
                }
            }
        };

        dispatch_wave(
            self.context,
            &self.tables,
            &owners,
            &pre_resolved,
            &tasks,
            &mut next_task,
            &mut wave_end_slice,
            &mut slice_slots,
            &mut parallel_active,
        );

        // Stage 2: deterministic linear stitch and region/shell completion.
        let mut items = Vec::new();
        for kind in region_kinds {
            match kind {
                RegionKind::Omitted => {}
                RegionKind::Empty { region } => {
                    self.emitter.write_for(Some(region.body.as_str()));
                    self.empty_regions.insert(region.id.as_str().to_owned());
                }
                RegionKind::Wire { region, shells } => {
                    self.emitter.write_for(Some(region.body.as_str()));
                    let wire_written = if let Some(item) = self.emit_wire_region(region, &shells) {
                        self.record_body_item(&region.body, item, context, &mut items);
                        true
                    } else {
                        self.empty_wire_regions
                            .insert(region.id.as_str().to_owned());
                        false
                    };
                    self.emit_region_fallback_geometry(
                        region,
                        &shells,
                        context,
                        wire_written,
                        &mut items,
                    );
                }
                RegionKind::SurfaceSet { region, shells } => {
                    self.emitter.write_for(Some(region.body.as_str()));
                    if let Some(item) = self.emit_surface_set_region(&shells) {
                        self.surface_set_items.insert(item);
                        self.record_body_item(&region.body, item, context, &mut items);
                    } else {
                        // Fallback if surface set failed unexpectedly.
                        self.emit_brep_region_serial(region, &shells, context, &mut items);
                    }
                }
                RegionKind::Brep {
                    region,
                    shells,
                    outer_id,
                    void_ids,
                    closed,
                    partial,
                    mixed_wire,
                    shell_plans,
                } => {
                    self.emitter.write_for(Some(region.body.as_str()));
                    let mut outer: Option<(Ref, bool)> = None;
                    let mut voids: Vec<(Ref, bool)> = Vec::new();
                    for (ord, sp) in shell_plans.into_iter().enumerate() {
                        let shell_id = sp.shell_id;
                        let reversed = sp.reversed;
                        let prior_losses = self.topology_relation_losses.len();
                        let mut face_refs = Vec::with_capacity(sp.face_ids.len());
                        let mut face_cursor = 0_usize;

                        for slice_idx in sp.slice_indices {
                            let slice_face_count = all_slice_meta[slice_idx].1.len();
                            if parallel_active && slice_idx >= wave_end_slice {
                                dispatch_wave(
                                    self.context,
                                    &self.tables,
                                    &owners,
                                    &pre_resolved,
                                    &tasks,
                                    &mut next_task,
                                    &mut wave_end_slice,
                                    &mut slice_slots,
                                    &mut parallel_active,
                                );
                            }
                            let stitched = if parallel_active {
                                slice_slots[slice_idx]
                                    .take()
                                    .and_then(|slice_out| self.try_stitch_slice(slice_out))
                            } else {
                                None
                            };
                            if let Some((resolved_faces, loss_events)) = stitched {
                                let mut pending_losses = loss_events.into_iter().peekable();
                                for (k, maybe_ref) in resolved_faces.into_iter().enumerate() {
                                    while let Some((_, event)) =
                                        pending_losses.next_if(|(idx, _)| *idx == k)
                                    {
                                        match event {
                                            LossEvent::Relation {
                                                identity,
                                                code,
                                                message,
                                            } => {
                                                self.topology_relation_loss(
                                                    identity, code, message,
                                                );
                                            }
                                            LossEvent::Direct { code, message } => {
                                                self.loss(code, message);
                                            }
                                        }
                                    }
                                    let fid = sp.face_ids[face_cursor + k];
                                    if let Some(r) = maybe_ref {
                                        face_refs.push(r);
                                    } else {
                                        self.record_omitted_shell_face(shell_id.as_str(), fid);
                                    }
                                }
                            } else {
                                parallel_active = false;
                                for k in 0..slice_face_count {
                                    let fid = sp.face_ids[face_cursor + k];
                                    if let Some(r) = emit_face_with(self, fid, reversed) {
                                        face_refs.push(r);
                                    } else {
                                        self.record_omitted_shell_face(shell_id.as_str(), fid);
                                    }
                                }
                            }
                            face_cursor += slice_face_count;
                        }

                        let emitted_shell = if face_refs.is_empty() {
                            None
                        } else {
                            let shell_closed = closed
                                && face_refs.len() == sp.face_ids.len()
                                && self.topology_relation_losses.len() == prior_losses
                                && sp.is_closed;
                            let kind_str = if shell_closed {
                                "CLOSED_SHELL"
                            } else {
                                "OPEN_SHELL"
                            };
                            let shell_ref = self.emitter.emit_entity(kind_str, |out| {
                                out.push_str("'',");
                                push_refs(out, &face_refs);
                            });
                            Some((shell_ref, shell_closed))
                        };

                        if ord == 0 {
                            if emitted_shell.is_none() {
                                self.topology_relation_loss(
                                    format!("region:{}:outer-shell:{}", region.id, outer_id),
                                    StepLossCode::RegionNoWritableOuterShell,
                                    format!("region {} has no writable outer shell", region.id),
                                );
                            }
                            outer = emitted_shell;
                        } else {
                            let sid = &void_ids[ord - 1];
                            if let Some(v) = emitted_shell {
                                voids.push(v);
                            } else {
                                self.topology_relation_loss(
                                    format!("region:{}:void-shell:{}", region.id, sid),
                                    StepLossCode::RegionOmittedVoidShell,
                                    format!(
                                        "region {} omitted void shell {} because it has no writable faces",
                                        region.id, sid
                                    ),
                                );
                            }
                        }
                    }

                    let solid = closed
                        && !partial
                        && outer.is_some_and(|(_, shell_closed)| shell_closed)
                        && voids.len() == void_ids.len()
                        && voids.iter().all(|(_, shell_closed)| *shell_closed);
                    let mut shell_refs: Vec<Ref> = outer.iter().map(|(shell, _)| *shell).collect();
                    shell_refs.extend(voids.iter().map(|(shell, _)| *shell));
                    let Some(first_shell) = shell_refs.first().copied() else {
                        self.emit_region_fallback_geometry(
                            region, &shells, context, false, &mut items,
                        );
                        continue;
                    };
                    if closed && !solid && !partial {
                        self.loss(
                            StepLossCode::RegionSolidReducedToSheet,
                            format!(
                                "region {} was written as a surface model because its solid shells are incomplete or open",
                                region.id
                            ),
                        );
                    }
                    let name = string(
                        self.tables
                            .bodies
                            .get(region.body.as_str())
                            .copied()
                            .and_then(|body| body.name.as_deref())
                            .unwrap_or(""),
                    );
                    let item = if !solid {
                        self.emitter
                            .emit_entity("SHELL_BASED_SURFACE_MODEL", |out| {
                                out.push_str(&name);
                                out.push(',');
                                push_refs(out, &shell_refs);
                            })
                    } else if voids.is_empty() {
                        self.emitter.emit_entity("MANIFOLD_SOLID_BREP", |out| {
                            out.push_str(&name);
                            out.push(',');
                            push_ref(out, first_shell);
                        })
                    } else {
                        let void_refs: Vec<Ref> = voids
                            .iter()
                            .map(|&(s, _)| {
                                self.emitter.emit_entity("ORIENTED_CLOSED_SHELL", |out| {
                                    out.push_str("'',*,");
                                    push_ref(out, s);
                                    out.push_str(",.F.");
                                })
                            })
                            .collect();
                        self.emitter.emit_entity("BREP_WITH_VOIDS", |out| {
                            out.push_str(&name);
                            out.push(',');
                            push_ref(out, first_shell);
                            out.push(',');
                            push_refs(out, &void_refs);
                        })
                    };
                    if solid {
                        self.advanced_brep_items.insert(item);
                    }
                    let shape_item = self.place_body_item(&region.body, item, context);
                    items.push(shape_item);
                    self.body_shape_refs
                        .entry(region.body.as_str().to_owned())
                        .or_insert(shape_item);
                    self.body_item_refs
                        .entry(region.body.as_str().to_owned())
                        .or_default()
                        .push(shape_item);
                    self.body_step_item_refs
                        .entry(region.body.as_str().to_owned())
                        .or_default()
                        .push(item);
                    self.body_step_refs
                        .entry(region.body.as_str().to_owned())
                        .or_insert(if solid { item } else { first_shell });
                    let mut wire_written = false;
                    if mixed_wire {
                        if let Some(item) = self.emit_wire_region(region, &shells) {
                            self.record_body_item(&region.body, item, context, &mut items);
                            wire_written = true;
                        } else {
                            self.empty_wire_regions
                                .insert(region.id.as_str().to_owned());
                        }
                    }
                    self.emit_region_fallback_geometry(
                        region,
                        &shells,
                        context,
                        wire_written,
                        &mut items,
                    );
                }
            }
        }
        self.emitter.write_for(None);
        items
    }

    fn record_omitted_shell_face(&mut self, shell_id: &str, fid: &str) {
        if !self
            .tables
            .faces
            .get(fid)
            .copied()
            .is_some_and(|face| face.loops.is_partial())
        {
            let code = match self.tables.faces.get(fid).copied().map(|face| &face.loops) {
                Some(cadmpeg_ir::topology::FaceLoops::Classified { .. }) => {
                    StepLossCode::ShellOmittedOuterFace
                }
                _ => StepLossCode::ShellOmittedUnclassifiedFace,
            };
            self.topology_relation_loss(
                format!("shell:{shell_id}:face:{fid}"),
                code,
                format!(
                    "shell {shell_id} omitted face {fid} because the face has no writable topology"
                ),
            );
        }
    }

    fn try_stitch_slice(&mut self, slice: SliceOutput<'a>) -> Option<StitchedSlice> {
        let mut resolved_externals = Vec::with_capacity(slice.externals.len());
        for &key in &slice.externals {
            let r = match key {
                ExternalKey::Surface(id) => self.surface_refs.get(id)?.reference,
                ExternalKey::Curve(id) => *self.curve_refs.get(id)?,
                ExternalKey::Edge(id) => {
                    let refs = self.edge_refs.get(id)?;
                    if refs.len() != 1 {
                        return None;
                    }
                    refs[0]
                }
                ExternalKey::EdgeOcc(id, occ) => {
                    let refs = self.edge_occurrence_refs.get(&(id, occ))?;
                    if refs.len() != 1 {
                        return None;
                    }
                    refs[0]
                }
                ExternalKey::EdgeMidpoint(id) => *self.edge_midpoints.get(id)?,
                ExternalKey::Vertex(id) => *self.vertex_refs.get(id)?,
            };
            resolved_externals.push(r);
        }

        // Verify none of the chunk's newly owned topology keys were already
        // populated by an earlier region's fallback or wire emission.
        if slice
            .owned_surfaces
            .iter()
            .any(|(id, _)| self.surface_refs.contains_key(*id))
            || slice
                .owned_curves
                .iter()
                .any(|(id, _)| self.curve_refs.contains_key(*id))
            || slice
                .owned_edges
                .iter()
                .any(|(id, _)| self.edge_refs.contains_key(*id))
            || slice
                .owned_edge_occs
                .iter()
                .any(|(key, _)| self.edge_occurrence_refs.contains_key(key))
            || slice
                .owned_vertices
                .iter()
                .any(|(id, _)| self.vertex_refs.contains_key(*id))
        {
            return None;
        }

        let local_to_global = self
            .emitter
            .stitch_local(slice.emitter, &resolved_externals);

        let resolve_ref = |r: Ref| -> Ref {
            if (r.0 & (LOCAL_REF_BIT | EXTERNAL_REF_BIT)) == 0 {
                return r;
            }
            let slot = usize::try_from(r.0 & PAYLOAD_MASK).unwrap_or(0);
            if (r.0 & LOCAL_REF_BIT) != 0 {
                local_to_global[slot]
            } else {
                resolved_externals[slot]
            }
        };

        for (id, mut ws) in slice.owned_surfaces {
            ws.reference = resolve_ref(ws.reference);
            self.surface_refs.insert(id.to_owned(), ws);
        }
        for (id, r) in slice.owned_curves {
            self.curve_refs.insert(id.to_owned(), resolve_ref(r));
        }
        for (id, refs) in slice.owned_edges {
            let resolved: Vec<Ref> = refs.into_iter().map(resolve_ref).collect();
            self.edge_refs.entry(id.to_owned()).or_insert(resolved);
        }
        for (key, refs) in slice.owned_edge_occs {
            let resolved: Vec<Ref> = refs.into_iter().map(resolve_ref).collect();
            self.edge_occurrence_refs.insert(key, resolved);
        }
        for (id, r) in slice.owned_edge_midpoints {
            self.edge_midpoints.insert(id.to_owned(), resolve_ref(r));
        }
        for (id, r) in slice.owned_vertices {
            self.vertex_refs.insert(id.to_owned(), resolve_ref(r));
        }
        for (id, r) in slice.owned_points {
            self.point_refs.insert(id.to_owned(), resolve_ref(r));
        }
        for (id, r) in slice.owned_faces {
            self.face_step_refs.insert(id.to_owned(), resolve_ref(r));
        }

        self.written_analytic_surfaces
            .extend(slice.written_analytic_surfaces);
        for id in slice.written_procedural_surfaces {
            self.written_procedural_surfaces.insert(id.to_owned());
        }
        for id in slice.written_procedural_curves {
            self.written_procedural_curves.insert(id.to_owned());
        }
        for id in slice.fitted_helix_surfaces {
            self.fitted_helix_surfaces.insert(id.to_owned());
        }
        for id in slice.fitted_helix_curves {
            self.fitted_helix_curves.insert(id.to_owned());
        }
        for (id, reason) in slice.failed_helix_fits {
            self.failed_helix_fits.insert(id.to_owned(), reason);
        }
        for id in slice.sampled_surfaces {
            self.sampled_surfaces.insert(id.to_owned());
        }
        for id in slice.sampled_curves {
            self.sampled_curves.insert(id.to_owned());
        }
        for id in slice.curveless_edges {
            self.curveless_edges.insert(id.to_owned());
        }
        for id in slice.point_loop_curves {
            self.point_loop_curves.insert(id.to_owned());
        }
        for id in slice.point_loop_points {
            self.point_loop_points.insert(id.to_owned());
        }
        for id in slice.unknown_surface_faces {
            self.unknown_surface_faces.insert(id.to_owned());
        }
        for id in slice.non_finite_carriers {
            self.non_finite_carriers.insert(id.to_owned());
        }
        for id in slice.non_finite_constructions {
            self.non_finite_constructions.insert(id.to_owned());
        }
        for id in slice.unsplit_open_edges {
            self.unsplit_open_edges.insert(id.to_owned());
        }
        for id in slice.fitted_surface_pcurves {
            self.fitted_surface_pcurves.insert(id.to_owned());
        }
        for id in slice.unwritten_pcurve_carriers {
            self.unwritten_pcurve_carriers.insert(id.to_owned());
        }
        if let Some(err) = slice.edge_split_error {
            self.edge_split_error.get_or_insert(err);
        }

        Some((
            slice
                .face_refs
                .into_iter()
                .map(|r| r.map(resolve_ref))
                .collect(),
            slice.loss_events,
        ))
    }

    fn record_body_item(
        &mut self,
        body_id: &cadmpeg_ir::ids::BodyId,
        item: Ref,
        context: Ref,
        items: &mut Vec<Ref>,
    ) {
        let shape_item = self.place_body_item(body_id, item, context);
        items.push(shape_item);
        self.body_shape_refs
            .entry(body_id.as_str().to_owned())
            .or_insert(shape_item);
        self.body_item_refs
            .entry(body_id.as_str().to_owned())
            .or_default()
            .push(shape_item);
        self.body_step_item_refs
            .entry(body_id.as_str().to_owned())
            .or_default()
            .push(item);
        self.body_step_refs
            .entry(body_id.as_str().to_owned())
            .or_insert(item);
    }
}

fn has_any_wire_or_free(tables: &ModelTables<'_>, shells: &[ShellId]) -> bool {
    shells.iter().any(|sid| {
        tables
            .shells
            .get(sid.as_str())
            .copied()
            .is_some_and(|shell| !shell.members.is_empty())
    })
}

fn empty_tables_placeholder(
    ir: &cadmpeg_ir::CadIr,
    schema: crate::options::StepSchema,
) -> ModelTables<'_> {
    ModelTables {
        ir,
        schema,
        recovered_edges: std::collections::HashSet::new(),
        points: super::face_emit::ArenaMap::from_slice(&[], |p| p.id.as_str()),
        bodies: super::face_emit::ArenaMap::from_slice(&[], |b| b.id.as_str()),
        shells: super::face_emit::ArenaMap::from_slice(&[], |s| s.id.as_str()),
        children: cadmpeg_ir::topology::ChildLists::default(),
        faces: super::face_emit::ArenaMap::from_slice(&[], |f| f.id.as_str()),
        loops: super::face_emit::ArenaMap::from_slice(&[], |l| l.id.as_str()),
        vertices: super::face_emit::ArenaMap::from_slice(&[], |v| v.id.as_str()),
        edges: super::face_emit::ArenaMap::from_slice(&[], |e| e.id.as_str()),
        coedges: super::face_emit::ArenaMap::from_slice(&[], |c| c.id.as_str()),
        surfaces: super::face_emit::ArenaMap::from_slice(&[], |s| s.id.as_str()),
        curves: super::face_emit::ArenaMap::from_slice(&[], |c| c.id.as_str()),
        pcurves: super::face_emit::ArenaMap::from_slice(&[], |p| p.id.as_str()),
        procedural_surfaces: FastMap::default(),
        procedural_curves: FastMap::default(),
        edge_coedges: FastMap::default(),
        coedge_faces: FastMap::default(),
        model_index: cadmpeg_ir::index::ModelIndex::new_model_only(ir),
        coedge_edge_occurrences: FastMap::default(),
        edge_occurrence_pcurves: FastMap::default(),
        split_edges: BTreeSet::new(),
        pcurve_period_shifts: FastMap::default(),
        implicit_outer_bounds: FastMap::default(),
        seam_rings: FastMap::default(),
        collapsed_curveless_coedges: BTreeSet::new(),
        omitted_prototype_bodies: FastSet::default(),
    }
}

pub(super) fn split_non_manifold_edges_into<'a>(tables: &mut ModelTables<'a>, shells: &[ShellId]) {
    let mut uses = FastMap::<&'a str, Vec<&'a cadmpeg_ir::topology::Coedge>>::default();
    for shell in shells {
        let Some(shell) = tables.shells.get(shell.as_str()).copied() else {
            continue;
        };
        for face in tables.children.stated_shell_faces(&shell.id) {
            for loop_id in face.loops.stated() {
                let Some(lp) = tables.loops.get(loop_id.as_str()).copied() else {
                    continue;
                };
                for coedge in lp.coedges() {
                    if let Some(coedge) = tables.coedges.get(coedge.as_str()).copied() {
                        uses.entry(coedge.edge.as_str()).or_default().push(coedge);
                    }
                }
            }
        }
    }
    for (edge, coedges) in uses {
        if coedges.len() <= 2 {
            continue;
        }
        let Some(pairs) = super::non_manifold::use_pairs(&coedges) else {
            continue;
        };
        for (occurrence, pair) in pairs.into_iter().enumerate() {
            let mut pcurves = Vec::new();
            for coedge in pair {
                tables
                    .coedge_edge_occurrences
                    .insert(coedge.id.as_str(), occurrence);
                if let Some((surface, face)) = tables.coedge_faces.get(coedge.id.as_str()) {
                    pcurves.extend(coedge.pcurves.iter().map(|pcurve| super::PcurveUse {
                        use_: pcurve,
                        coedge: coedge.id.as_str(),
                        surface,
                        face,
                    }));
                }
            }
            tables
                .edge_occurrence_pcurves
                .insert((edge, occurrence), pcurves);
        }
        tables.split_edges.insert(edge);
    }
}
