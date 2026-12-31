// SPDX-License-Identifier: Apache-2.0
//! Maps parsed DWG curve, polyline, helix, multiline, and wipeout entities
//! into neutral CADIR wire/sheet/point bodies with exact analytic and NURBS geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, CylinderSurface, EllipseCurve, LineCurve, PlaneSurface,
};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, EdgeId, IdentityKey, LoopId, PcurveId, ProductDefinitionId, RegionId,
    ShellId, VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::product_corners;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, ParameterInterval};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::{CadIr, SourceGeometryRole, SourceObjectAssociation};

use crate::entities::hatch::map as hatch_map;
use crate::entities::mesh::map as mesh_map;
use crate::ids::{self, ObjectKey};
use crate::loss::DwgLossCode;
use crate::model::{DwgDatabase, ObjIdx, ObjectPayload, ObjectRecord};
use crate::space;

use super::spline::{bulge_arc_to_wcs_mm, interpolate_fit_spline};
use super::{
    ArcEntity, CircleEntity, EllipseEntity, HelixEntity, LineEntity, LwPolylineEntity, MlineEntity,
    OwnedVertices, PointEntity, Polyline2dEntity, Polyline3dEntity, RayEntity, SplineData,
    SplineEntity, Vertex2dEntity, Vertex3dEntity, WipeoutEntity, XlineEntity,
};

/// Maximum vertices followed along an R13–R2000 polyline linked chain.
// resource-cap: MAX_POLYLINE_CHAIN = 2
pub(crate) const MAX_POLYLINE_CHAIN: usize = 1_048_576;

/// Minimum cross-product magnitude for a non-degenerate extruded plane normal.
const EXTRUSION_NORMAL_TOL: f64 = 1.0e-9;

/// Angular tolerance treating a conic span as a full revolution.
const FULL_TURN_TOL_RAD: f64 = 1.0e-9;

/// Fit-tolerance threshold above which exact interpolation notes unapplied smoothing.
const FIT_TOL_DIAGNOSTIC_EPS: f64 = 1.0e-9;

/// Increments a diagnostic counter without wrapping or panicking.
pub(crate) fn bump_count(counter: &mut usize) {
    if let Some(next) = counter.checked_add(1) {
        *counter = next;
    }
}

/// Returns `(idx + 1) % len` without unchecked arithmetic.
pub(crate) fn wrap_next_index(idx: usize, len: usize) -> Option<usize> {
    idx.checked_add(1)?.checked_rem(len)
}

/// Summary counters emitted once per loss category across a drawing.
#[derive(Debug, Default)]
pub(crate) struct CurveLossCounts {
    pub(crate) owner_unmapped: usize,
    pub(crate) invalid_entities: usize,
    pub(crate) ray_unbounded: usize,
    pub(crate) xline_unbounded: usize,
    pub(crate) thickness_not_extruded: usize,
    pub(crate) width_not_transferred: usize,
    pub(crate) fit_tol_not_replicated: usize,
    pub(crate) mline_fill_not_transferred: usize,
    pub(crate) wipeout_mask_not_transferred: usize,
    pub(crate) mesh_subd_fallback: usize,
    pub(crate) mesh_subent_overrides: usize,
    pub(crate) mesh_invalid_indices: usize,
    pub(crate) mesh_off_outline: usize,
    pub(crate) hatch_fill_not_transferred: usize,
}

impl CurveLossCounts {
    pub(crate) fn flush(self, losses: &mut Vec<LossNote>) {
        if self.owner_unmapped > 0 {
            losses.push(DwgLossCode::CurveOwnerUnmapped.note(format!(
                "{} geometric entity record(s) reference an owner definition not present in the model",
                self.owner_unmapped
            )));
        }
        if self.invalid_entities > 0 {
            losses.push(DwgLossCode::CurveEntityInvalid.note(format!(
                "{} geometric entity record(s) were degenerate or invalid and skipped",
                self.invalid_entities
            )));
        }
        if self.ray_unbounded > 0 {
            losses.push(DwgLossCode::CurveRayUnbounded.note(format!(
                "{} RAY entity record(s) mapped as unbounded lines preserving origin and direction",
                self.ray_unbounded
            )));
        }
        if self.xline_unbounded > 0 {
            losses.push(DwgLossCode::CurveXlineUnbounded.note(format!(
                "{} XLINE entity record(s) mapped as unbounded free curves preserving origin and direction",
                self.xline_unbounded
            )));
        }
        if self.thickness_not_extruded > 0 {
            losses.push(DwgLossCode::CurveThicknessNotExtruded.note(format!(
                "{} entity record(s) carried nonzero thickness that could not be extruded to a sheet body",
                self.thickness_not_extruded
            )));
        }
        if self.width_not_transferred > 0 {
            losses.push(DwgLossCode::CurveWidthNotTransferred.note(format!(
                "{} polyline entity record(s) carried nonzero stroke width not represented in wire topology",
                self.width_not_transferred
            )));
        }
        if self.fit_tol_not_replicated > 0 {
            losses.push(DwgLossCode::CurveSplineFitToleranceNotReplicated.note(format!(
                "{} fit-point SPLINE record(s) carried nonzero fit tolerance; interpolated exactly through fit points",
                self.fit_tol_not_replicated
            )));
        }
        if self.mline_fill_not_transferred > 0 {
            losses.push(DwgLossCode::MlineFillNotTransferred.note(format!(
                "{} MLINE entity record(s) transferred as line geometry without miter fill or style definition",
                self.mline_fill_not_transferred
            )));
        }
        if self.wipeout_mask_not_transferred > 0 {
            losses.push(DwgLossCode::WipeoutMaskNotTransferred.note(format!(
                "{} WIPEOUT entity record(s) transferred as closed clip outlines without background masking",
                self.wipeout_mask_not_transferred
            )));
        }
        if self.mesh_subd_fallback > 0 {
            losses.push(DwgLossCode::MeshSubdFallbackToTessellation.note(format!(
                "{} MESH entity record(s) failed subdivision cage invariants and fell back to tessellation",
                self.mesh_subd_fallback
            )));
        }
        if self.mesh_subent_overrides > 0 {
            losses.push(DwgLossCode::MeshSubentOverridesNotTransferred.note(format!(
                "{} MESH entity record(s) carried per-subentity appearance overrides not transferred",
                self.mesh_subent_overrides
            )));
        }
        if self.mesh_invalid_indices > 0 {
            losses.push(DwgLossCode::CurveEntityInvalid.note(format!(
                "{} polyface mesh face index record(s) named no vertex and were skipped",
                self.mesh_invalid_indices
            )));
        }
        if let Some(message) = cadmpeg_tessellate::outside_outline(self.mesh_off_outline) {
            losses.push(DwgLossCode::MeshFaceCutApproximated.note(message));
        }
        if self.hatch_fill_not_transferred > 0 {
            losses.push(DwgLossCode::HatchFillNotTransferred.note(format!(
                "{} HATCH/MPOLYGON entity record(s) transferred as exact boundary curves without interior fill",
                self.hatch_fill_not_transferred
            )));
        }
    }
}

/// Shared mapping context holding owner lookup tables and grouped losses.
pub(crate) struct MapContext<'a> {
    pub(crate) db: &'a DwgDatabase,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) mm_per_unit: f64,
    pub(crate) owner_defs: HashMap<u64, usize>,
    pub(crate) def_bodies: Vec<Vec<BodyId>>,
    pub(crate) root_def_idx: usize,
    pub(crate) counts: CurveLossCounts,
    pub(crate) mapped_entities: usize,
}

impl<'a> MapContext<'a> {
    pub(crate) fn new(db: &'a DwgDatabase, ir: &'a mut CadIr, mm_per_unit: f64) -> Self {
        let root_id = ids::root_definition_id();
        let def_pos: HashMap<ProductDefinitionId, usize> = ir
            .model
            .product_definitions
            .iter()
            .enumerate()
            .map(|(i, d)| (d.id.clone(), i))
            .collect();
        let root_def_idx = def_pos.get(&root_id).copied().unwrap_or(0);

        let mut owner_defs = HashMap::new();
        if let Some(mspace) = db.header.block_record_mspace {
            if let Some(&pos) = def_pos.get(&root_id) {
                owner_defs.insert(mspace, pos);
            }
        }
        for &lay_idx in &db.layouts {
            let rec = &db.objects[lay_idx.index()];
            if let ObjectPayload::Layout(lay) = &rec.payload {
                if !lay.name.eq_ignore_ascii_case("MODEL") {
                    if let Some(bh) = lay.block_header_handle.filter(|&h| h != 0) {
                        if let Some(&pos) = def_pos.get(&ids::layout_definition_id(rec.key)) {
                            owner_defs.insert(bh, pos);
                        }
                    }
                }
            }
        }
        for &blk_idx in &db.blocks {
            let rec = &db.objects[blk_idx.index()];
            let ObjectPayload::BlockHeader(ref entry) = rec.payload else {
                continue;
            };
            let key = entry.key.unwrap_or(rec.key);
            if Some(rec.handle) == db.header.block_record_mspace {
                owner_defs.insert(rec.handle, root_def_idx);
                continue;
            }
            if owner_defs.contains_key(&rec.handle) {
                continue;
            }
            if let Some(&pos) = def_pos.get(&ids::block_definition_id(key)) {
                owner_defs.insert(rec.handle, pos);
                continue;
            }
            if let Some(lay_h) = entry.layout_handle {
                if let Some(&pos) = def_pos.get(&ids::layout_definition_id(db.object_key(lay_h))) {
                    owner_defs.insert(rec.handle, pos);
                    continue;
                }
            }
            if let Some(&pos) = def_pos.get(&ids::layout_definition_id(key)) {
                owner_defs.insert(rec.handle, pos);
            }
        }

        let def_bodies = vec![Vec::new(); ir.model.product_definitions.len()];
        Self {
            db,
            ir,
            mm_per_unit,
            owner_defs,
            def_bodies,
            root_def_idx,
            counts: CurveLossCounts::default(),
            mapped_entities: 0,
        }
    }

    pub(crate) fn def_id(&self, def_idx: usize) -> ProductDefinitionId {
        self.ir.model.product_definitions[def_idx].id.clone()
    }

    pub(crate) fn register_body(&mut self, def_idx: usize, body_id: BodyId) {
        if let Some(slot) = self.def_bodies.get_mut(def_idx) {
            slot.push(body_id);
        }
    }

    fn resolve_owner_def(&self, rec: &ObjectRecord) -> Option<usize> {
        if let crate::record::CommonData::Entity(ref ent) = rec.common {
            // Check explicit owner handle first so multi-layout paper spaces stay distinct.
            if let Some(oh) = ent.owner {
                if oh != 0 {
                    if let Some(&idx) = self.owner_defs.get(&oh) {
                        return Some(idx);
                    }
                    // When structure runs after curves to re-home bodies into block/layout
                    // definitions, temporarily collect non-skipped entities on root.
                    return Some(self.root_def_idx);
                }
            }
            match ent.entmode {
                2 => return Some(self.root_def_idx),
                1 => {
                    if let Some(ps) = self.db.header.block_record_pspace {
                        if let Some(&idx) = self.owner_defs.get(&ps) {
                            return Some(idx);
                        }
                    }
                    return Some(self.root_def_idx);
                }
                _ => return Some(self.root_def_idx),
            }
        }
        None
    }

    fn finish(self, losses: &mut Vec<LossNote>) -> usize {
        for (idx, bodies) in self.def_bodies.into_iter().enumerate() {
            if !bodies.is_empty() {
                self.ir.model.product_definitions[idx].bodies.extend(bodies);
            }
        }
        // CADIR requires every arena to be strictly sorted by entity id;
        // drawing order is preserved in ProductDefinition::bodies.
        self.ir
            .geometry
            .bodies
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .regions
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .shells
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .faces
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .loops
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .coedges
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .edges
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .vertices
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .points
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .surfaces
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .curves
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .pcurves
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .geometry
            .subds
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        self.ir
            .model
            .tessellations
            .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        let count = self.mapped_entities;
        self.counts.flush(losses);
        count
    }
}

/// Maps all curve, mesh, and hatch entities in `db` into `ir` in drawing order.
/// Returns the count of mapped geometric entities.
pub(crate) fn map_all(
    db: &DwgDatabase,
    display_only: &std::collections::BTreeSet<u64>,
    ir: &mut CadIr,
    mm_per_unit: f64,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    if ir.model.product_definitions.is_empty() || !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return Ok(0);
    }
    let mut ctx = MapContext::new(db, ir, mm_per_unit);
    let mut visited = vec![false; db.objects.len()];
    let mut seen_handles: HashSet<u64> = HashSet::new();

    // Preserve explicit block-header entity order first, skipping display-only blocks.
    for &blk_idx in &db.blocks {
        let rec = &db.objects[blk_idx.index()];
        if display_only.contains(&rec.handle) {
            continue;
        }
        let ObjectPayload::BlockHeader(ref entry) = rec.payload else {
            continue;
        };
        let Some(&def_idx) = ctx.owner_defs.get(&rec.handle) else {
            continue;
        };
        for &ent_idx in &entry.entities {
            let i = ent_idx.index();
            if i < visited.len() && !visited[i] {
                visited[i] = true;
                let ent_rec = &db.objects[i];
                if ent_rec.handle != 0 && !seen_handles.insert(ent_rec.handle) {
                    continue;
                }
                map_one_record(&mut ctx, def_idx, ent_rec)?;
            }
        }
    }

    // Visit remaining model/owned geometric entities in database order.
    for (i, rec) in db.objects.iter().enumerate() {
        if visited[i] || !rec.is_entity {
            continue;
        }
        if let Some(owner) = rec.common.owner() {
            if display_only.contains(&owner) {
                continue;
            }
        }
        if !is_geometric_slice_entity(rec) {
            continue;
        }
        visited[i] = true;
        if rec.handle != 0 && !seen_handles.insert(rec.handle) {
            continue;
        }
        let Some(def_idx) = ctx.resolve_owner_def(rec) else {
            bump_count(&mut ctx.counts.owner_unmapped);
            continue;
        };
        map_one_record(&mut ctx, def_idx, rec)?;
    }

    Ok(ctx.finish(losses))
}

fn is_geometric_slice_entity(rec: &ObjectRecord) -> bool {
    let ObjectPayload::Slice(ref payload) = rec.payload else {
        return false;
    };
    payload.is::<LineEntity>()
        || payload.is::<PointEntity>()
        || payload.is::<RayEntity>()
        || payload.is::<XlineEntity>()
        || payload.is::<CircleEntity>()
        || payload.is::<ArcEntity>()
        || payload.is::<EllipseEntity>()
        || payload.is::<SplineEntity>()
        || payload.is::<HelixEntity>()
        || payload.is::<LwPolylineEntity>()
        || payload.is::<Polyline2dEntity>()
        || payload.is::<Polyline3dEntity>()
        || payload.is::<MlineEntity>()
        || payload.is::<WipeoutEntity>()
        || payload.is::<crate::entities::mesh::Face3dEntity>()
        || payload.is::<crate::entities::mesh::SolidTraceEntity>()
        || payload.is::<crate::entities::mesh::PolylineMeshEntity>()
        || payload.is::<crate::entities::mesh::PolylinePfaceEntity>()
        || payload.is::<crate::entities::mesh::SubdMeshEntity>()
        || payload.is::<crate::entities::hatch::HatchEntity>()
        || payload.is::<crate::entities::hatch::MPolygonEntity>()
}

fn map_one_record(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    rec: &ObjectRecord,
) -> Result<(), ResourceLimit> {
    let ObjectPayload::Slice(ref payload) = rec.payload else {
        return Ok(());
    };
    let ok = if let Some(e) = payload.downcast_ref::<LineEntity>() {
        map_line(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<PointEntity>() {
        map_point(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<RayEntity>() {
        map_ray(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<XlineEntity>() {
        map_xline(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<CircleEntity>() {
        map_circle(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<ArcEntity>() {
        map_arc(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<EllipseEntity>() {
        map_ellipse(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<SplineEntity>() {
        map_spline(ctx, def_idx, rec.key, &e.data)?
    } else if let Some(e) = payload.downcast_ref::<HelixEntity>() {
        map_helix(ctx, def_idx, rec.key, e)?
    } else if let Some(e) = payload.downcast_ref::<LwPolylineEntity>() {
        map_lwpolyline(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<Polyline2dEntity>() {
        map_polyline_2d(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<Polyline3dEntity>() {
        map_polyline_3d(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<MlineEntity>() {
        map_mline(ctx, def_idx, rec.key, e)
    } else if let Some(e) = payload.downcast_ref::<WipeoutEntity>() {
        map_wipeout(ctx, def_idx, rec.key, e)
    } else if mesh_map::try_map_mesh(ctx, def_idx, rec.key, payload)
        || hatch_map::try_map_hatch(ctx, def_idx, rec.key, payload)?
    {
        true
    } else {
        return Ok(());
    };
    if ok {
        bump_count(&mut ctx.mapped_entities);
    } else {
        bump_count(&mut ctx.counts.invalid_entities);
    }
    Ok(())
}

/// Builds a `SourceObjectAssociation` carrying the native DWG handle or legacy key.
pub(crate) fn source_assoc(key: ObjectKey) -> Option<SourceObjectAssociation> {
    let oid = NonBlankString::new(key.token())?;
    Some(SourceObjectAssociation {
        geometry_role: Some(SourceGeometryRole::Independent),
        ..SourceObjectAssociation::new(cadmpeg_ir::codec_id!("dwg"), oid)
    })
}

pub(crate) fn push_vertex(
    ir: &mut CadIr,
    key: ObjectKey,
    ord: &mut u32,
    pos_mm: [f64; 3],
    assoc: Option<&SourceObjectAssociation>,
) -> Option<VertexId> {
    let finite = FinitePoint3::new(Point3::new(pos_mm[0], pos_mm[1], pos_mm[2]))?;
    let idx = *ord;
    *ord = ord.checked_add(1)?;
    let pid = ids::point_id(key, idx);
    let vid = ids::vertex_id(key, idx);
    ir.geometry
        .points
        .push(Point::new(pid.clone(), finite, assoc.cloned()));
    ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
    Some(vid)
}

pub(crate) fn push_line_edge(
    ir: &mut CadIr,
    key: ObjectKey,
    ord: &mut u32,
    v_ord: &mut u32,
    start_mm: [f64; 3],
    end_mm: [f64; 3],
    assoc: Option<&SourceObjectAssociation>,
) -> Option<EdgeId> {
    let dx = end_mm[0] - start_mm[0];
    let dy = end_mm[1] - start_mm[1];
    let dz = end_mm[2] - start_mm[2];
    let len = libm::sqrt(dx * dx + dy * dy + dz * dz);
    if !len.is_finite() || len <= 0.0 {
        return None;
    }
    let line = LineCurve::try_new(
        Point3::new(start_mm[0], start_mm[1], start_mm[2]),
        Vector3::new(dx / len, dy / len, dz / len),
    )
    .ok()?;
    let interval = ParameterInterval::new([0.0, len]).ok()?;
    let v0 = push_vertex(ir, key, v_ord, start_mm, assoc)?;
    let v1 = push_vertex(ir, key, v_ord, end_mm, assoc)?;
    let e_idx = *ord;
    *ord = ord.checked_add(1)?;
    let cid = ids::curve_id(key, e_idx);
    let eid = ids::edge_id(key, e_idx);
    ir.geometry.curves.push(Curve {
        source_object: assoc.cloned(),
        ..Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        )
    });
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v0, v1)),
        ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
    });
    Some(eid)
}

fn wrap_start_into_tau(t: f64) -> f64 {
    let w = f64::rem_euclid(t, TAU);
    if w >= TAU {
        0.0
    } else {
        w
    }
}

pub(crate) struct ArcEdgeSpec<'a> {
    pub(crate) circle: CircleCurve,
    pub(crate) start_param: f64,
    pub(crate) end_param: f64,
    pub(crate) start_mm: [f64; 3],
    pub(crate) end_mm: [f64; 3],
    pub(crate) assoc: Option<&'a SourceObjectAssociation>,
}

pub(crate) fn push_arc_edge(
    ir: &mut CadIr,
    key: ObjectKey,
    ord: &mut u32,
    v_ord: &mut u32,
    spec: &ArcEdgeSpec<'_>,
) -> Option<EdgeId> {
    let span = spec.end_param - spec.start_param;
    if !span.is_finite() || span <= 0.0 {
        return None;
    }
    let s0 = wrap_start_into_tau(spec.start_param);
    let interval = ParameterInterval::new([s0, s0 + span]).ok()?;
    let v0 = push_vertex(ir, key, v_ord, spec.start_mm, spec.assoc)?;
    let v1 = push_vertex(ir, key, v_ord, spec.end_mm, spec.assoc)?;
    let e_idx = *ord;
    *ord = ord.checked_add(1)?;
    let cid = ids::curve_id(key, e_idx);
    let eid = ids::edge_id(key, e_idx);
    ir.geometry.curves.push(Curve {
        source_object: spec.assoc.cloned(),
        ..Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(spec.circle)),
        )
    });
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds::new(v0, v1)),
        ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
    });
    Some(eid)
}

pub(crate) fn push_closed_circle_edge(
    ir: &mut CadIr,
    key: ObjectKey,
    ord: &mut u32,
    circle: CircleCurve,
    assoc: Option<&SourceObjectAssociation>,
) -> Option<EdgeId> {
    let e_idx = *ord;
    *ord = ord.checked_add(1)?;
    let cid = ids::curve_id(key, e_idx);
    let eid = ids::edge_id(key, e_idx);
    ir.geometry.curves.push(Curve {
        source_object: assoc.cloned(),
        ..Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        )
    });
    ir.geometry
        .edges
        .push(Edge::new(eid.clone(), EdgeCarrier::Curve(cid)));
    Some(eid)
}

pub(crate) fn push_ellipse_edge(
    ir: &mut CadIr,
    key: ObjectKey,
    ord: &mut u32,
    v_ord: &mut u32,
    ellipse: EllipseCurve,
    range: Option<[f64; 2]>,
    assoc: Option<&SourceObjectAssociation>,
) -> Option<EdgeId> {
    let e_idx = *ord;
    *ord = ord.checked_add(1)?;
    let cid = ids::curve_id(key, e_idx);
    let eid = ids::edge_id(key, e_idx);
    let (carrier, ends) = match range {
        None => (EdgeCarrier::Curve(cid.clone()), None),
        Some([t0, t1]) => {
            let span = t1 - t0;
            if !span.is_finite() || span <= 0.0 {
                return None;
            }
            if cadmpeg_ir::eval::edge_range::is_full_turn(span) || span >= TAU - FULL_TURN_TOL_RAD {
                (EdgeCarrier::Curve(cid.clone()), None)
            } else {
                let s0 = wrap_start_into_tau(t0);
                let interval = ParameterInterval::new([s0, s0 + span]).ok()?;
                let center_pt = ellipse.center().get();
                let axis_u = *ellipse.frame().reference().as_raw();
                let axis_v = ellipse.frame().axis().as_raw().cross(axis_u);
                let maj_r = ellipse.major_radius().get();
                let min_r = ellipse.minor_radius().get();
                let eval = |param: f64| -> [f64; 3] {
                    let (sin_p, cos_p) = param.portable_sin_cos();
                    [
                        center_pt.x + maj_r * cos_p * axis_u.x + min_r * sin_p * axis_v.x,
                        center_pt.y + maj_r * cos_p * axis_u.y + min_r * sin_p * axis_v.y,
                        center_pt.z + maj_r * cos_p * axis_u.z + min_r * sin_p * axis_v.z,
                    ]
                };
                let v0 = push_vertex(ir, key, v_ord, eval(s0), assoc)?;
                let v1 = push_vertex(ir, key, v_ord, eval(s0 + span), assoc)?;
                (
                    EdgeCarrier::Bounded(cid.clone(), interval),
                    Some(EdgeEnds::new(v0, v1)),
                )
            }
        }
    };
    ir.geometry.curves.push(Curve {
        source_object: assoc.cloned(),
        ..Curve::new(
            cid,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)),
        )
    });
    ir.geometry.edges.push(Edge {
        ends,
        ..Edge::new(eid.clone(), carrier)
    });
    Some(eid)
}

pub(crate) fn push_nurbs_edge(
    ir: &mut CadIr,
    key: ObjectKey,
    ord: &mut u32,
    v_ord: &mut u32,
    nurbs: NurbsCurve,
    assoc: Option<&SourceObjectAssociation>,
) -> Result<Option<EdgeId>, ResourceLimit> {
    let e_idx = *ord;
    let Some(next_ord) = ord.checked_add(1) else {
        return Ok(None);
    };
    *ord = next_ord;
    let cid = ids::curve_id(key, e_idx);
    let eid = ids::edge_id(key, e_idx);
    let (carrier, ends) = if nurbs.periodic() {
        (EdgeCarrier::Curve(cid.clone()), None)
    } else {
        let Some(dom) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(&nurbs) else {
            return Ok(None);
        };
        let [t0, t1] = dom.endpoints();
        let Ok(interval) = ParameterInterval::new([t0, t1]) else {
            return Ok(None);
        };
        let Some(p0) = finite_or_refusal(nurbs_curve_point_at(
            EvaluationAdmission::Standard,
            &nurbs,
            t0,
        ))?
        .map(cadmpeg_ir::scalar::FinitePoint3::get) else {
            return Ok(None);
        };
        let Some(p1) = finite_or_refusal(nurbs_curve_point_at(
            EvaluationAdmission::Standard,
            &nurbs,
            t1,
        ))?
        .map(cadmpeg_ir::scalar::FinitePoint3::get) else {
            return Ok(None);
        };
        let Some(v0) = push_vertex(ir, key, v_ord, [p0.x, p0.y, p0.z], assoc) else {
            return Ok(None);
        };
        let dx = p1.x - p0.x;
        let dy = p1.y - p0.y;
        let dz = p1.z - p0.z;
        let v1 = if (dx * dx + dy * dy + dz * dz) <= 1.0e-24 {
            v0.clone()
        } else {
            let Some(v) = push_vertex(ir, key, v_ord, [p1.x, p1.y, p1.z], assoc) else {
                return Ok(None);
            };
            v
        };
        (
            EdgeCarrier::Bounded(cid.clone(), interval),
            Some(EdgeEnds::new(v0, v1)),
        )
    };
    ir.geometry.curves.push(Curve {
        source_object: assoc.cloned(),
        ..Curve::new(
            cid,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
        )
    });
    ir.geometry.edges.push(Edge {
        ends,
        ..Edge::new(eid.clone(), carrier)
    });
    Ok(Some(eid))
}

pub(crate) fn wire_ids(key: ObjectKey) -> WireBodyIds {
    WireBodyIds {
        body: ids::body_id(key),
        region: ids::region_id(key, 0),
        shell: ids::shell_id(key, 0),
    }
}

pub(crate) fn named_wire_ids(key: ObjectKey, suffix: &str) -> WireBodyIds {
    let k = IdentityKey::encode_key_text(&format!("{}-{suffix}", key.token()));
    WireBodyIds {
        body: BodyId::compose(
            &cadmpeg_ir::identity_namespace!("dwg", "geom", "body"),
            k.clone(),
        ),
        region: RegionId::compose(
            &cadmpeg_ir::identity_namespace!("dwg", "geom", "region"),
            k.clone(),
        ),
        shell: ShellId::compose(&cadmpeg_ir::identity_namespace!("dwg", "geom", "shell"), k),
    }
}

pub(crate) fn push_wire(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    wids: WireBodyIds,
    edges: Vec<EdgeId>,
    vertices: Vec<VertexId>,
    name: Option<&str>,
) -> bool {
    let bid = wids.body.clone();
    let Some(body) = ctx.ir.geometry.push_wire_body(wids, edges, vertices) else {
        return false;
    };
    if let Some(n) = name {
        body.name = Some(n.to_owned());
    }
    ctx.register_body(def_idx, bid);
    true
}

#[derive(Clone)]
struct SeamEdge {
    bot_pos: [f64; 3],
    top_pos: [f64; 3],
    bot_v: VertexId,
    top_v: VertexId,
    edge: EdgeId,
}

const SEAM_MATCH_TOL_SQ: f64 = 1.0e-12;

fn pos_close(a: [f64; 3], b: [f64; 3]) -> bool {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz) <= SEAM_MATCH_TOL_SQ
}

impl SeamEdge {
    fn match_dir(
        &self,
        bot: [f64; 3],
        top: [f64; 3],
    ) -> Option<(VertexId, VertexId, EdgeId, bool)> {
        if pos_close(self.bot_pos, bot) && pos_close(self.top_pos, top) {
            Some((
                self.bot_v.clone(),
                self.top_v.clone(),
                self.edge.clone(),
                false,
            ))
        } else if pos_close(self.bot_pos, top) && pos_close(self.top_pos, bot) {
            Some((
                self.top_v.clone(),
                self.bot_v.clone(),
                self.edge.clone(),
                true,
            ))
        } else {
            None
        }
    }
}

#[derive(Default)]
struct SheetOrdinals {
    face: u32,
    surf: u32,
    curve: u32,
    vert: u32,
    pcurve: u32,
    shell: u32,
    has_face_in_shell: bool,
    first_left: Option<SeamEdge>,
    prev_right: Option<SeamEdge>,
}

impl SheetOrdinals {
    fn find_seam(
        &self,
        bot: [f64; 3],
        top: [f64; 3],
    ) -> Option<(VertexId, VertexId, EdgeId, bool)> {
        if let Some(ref s) = self.prev_right {
            if let Some(m) = s.match_dir(bot, top) {
                return Some(m);
            }
        }
        if let Some(ref s) = self.first_left {
            if let Some(m) = s.match_dir(bot, top) {
                return Some(m);
            }
        }
        None
    }

    fn record_face_seams(&mut self, left: SeamEdge, right: SeamEdge) {
        if !self.has_face_in_shell {
            self.first_left = Some(left);
        }
        self.prev_right = Some(right);
        self.has_face_in_shell = true;
    }
}

fn push_pcurve_line(
    ir: &mut CadIr,
    key: ObjectKey,
    ords: &mut SheetOrdinals,
    origin: Point2,
    dir: Point2,
    parameter_range: Option<([f64; 2], bool)>,
) -> Option<PcurveUse> {
    let pcurve_line = LinePcurve::try_new(origin, dir).ok()?;
    let pc_ord = ords.pcurve;
    ords.pcurve = ords.pcurve.checked_add(1)?;
    let pc_key = IdentityKey::encode_key_text(&format!("{}-pc{pc_ord}", key.token()));
    let pcid = PcurveId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "geom", "pcurve"),
        pc_key,
    );
    ir.geometry.pcurves.push(Pcurve {
        id: pcid.clone(),
        geometry: PcurveGeometry::Line(pcurve_line),
        metadata: PcurveMetadata::default(),
    });
    match parameter_range {
        Some((interval, against)) => PcurveUse::over(pcid, interval, against).ok(),
        None => Some(PcurveUse::new(pcid)),
    }
}

struct SheetCoedgeSpec<'a> {
    f_ord: u32,
    ce_ord: u32,
    lid: &'a LoopId,
    eid: EdgeId,
    sense: Sense,
    pcurve_use: PcurveUse,
}

fn push_sheet_coedge(ir: &mut CadIr, key: ObjectKey, spec: SheetCoedgeSpec<'_>) -> CoedgeId {
    let ceid = ids::coedge_id(key, spec.f_ord, 0, spec.ce_ord);
    ir.geometry.coedges.push(Coedge {
        pcurves: vec![spec.pcurve_use],
        ..Coedge::new(
            ceid.clone(),
            spec.lid.clone(),
            spec.eid,
            ceid.clone(),
            spec.sense,
        )
    });
    ceid
}

#[derive(Clone, Copy)]
struct PlanarExtrudedFaceSpec<'a> {
    p0: [f64; 3],
    p1: [f64; 3],
    offset: [f64; 3],
    assoc: Option<&'a SourceObjectAssociation>,
}

fn push_planar_extruded_face(
    ir: &mut CadIr,
    key: ObjectKey,
    shid: &ShellId,
    ords: &mut SheetOrdinals,
    spec: PlanarExtrudedFaceSpec<'_>,
) -> bool {
    let PlanarExtrudedFaceSpec {
        p0,
        p1,
        offset,
        assoc,
    } = spec;
    let u = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
    let len = libm::sqrt(u[0] * u[0] + u[1] * u[1] + u[2] * u[2]);
    let h = libm::sqrt(offset[0] * offset[0] + offset[1] * offset[1] + offset[2] * offset[2]);
    if !len.is_finite() || len <= 0.0 || !h.is_finite() || h <= 0.0 {
        return false;
    }
    let ux = Vector3::new(u[0] / len, u[1] / len, u[2] / len);
    let vy = Vector3::new(offset[0] / h, offset[1] / h, offset[2] / h);
    let normal_raw = ux.cross(vy);
    let nlen = normal_raw.norm();
    if !nlen.is_finite() || nlen < EXTRUSION_NORMAL_TOL {
        return false;
    }
    let normal = normal_raw.scale(1.0 / nlen);
    let Ok(plane) = PlaneSurface::try_new(Point3::new(p0[0], p0[1], p0[2]), normal, ux) else {
        return false;
    };
    let q0 = p0;
    let q1 = p1;
    let q2 = [p1[0] + offset[0], p1[1] + offset[1], p1[2] + offset[2]];
    let q3 = [p0[0] + offset[0], p0[1] + offset[1], p0[2] + offset[2]];

    let left_match = ords.find_seam(q0, q3);
    let right_match = ords.find_seam(q1, q2);
    let (v0, v3, existing_left) = match left_match {
        Some((vb, vt, eid, flipped)) => (vb, vt, Some((eid, flipped))),
        None => {
            let (Some(vb), Some(vt)) = (
                push_vertex(ir, key, &mut ords.vert, q0, assoc),
                push_vertex(ir, key, &mut ords.vert, q3, assoc),
            ) else {
                return false;
            };
            (vb, vt, None)
        }
    };
    let (v1, v2, existing_right) = match right_match {
        Some((vb, vt, eid, flipped)) => (vb, vt, Some((eid, flipped))),
        None => {
            let (Some(vb), Some(vt)) = (
                push_vertex(ir, key, &mut ords.vert, q1, assoc),
                push_vertex(ir, key, &mut ords.vert, q2, assoc),
            ) else {
                return false;
            };
            (vb, vt, None)
        }
    };

    let f_ord = ords.face;
    let s_ord = ords.surf;
    let (Some(nf), Some(ns)) = (ords.face.checked_add(1), ords.surf.checked_add(1)) else {
        return false;
    };
    ords.face = nf;
    ords.surf = ns;
    let sid = ids::surface_id(key, s_ord);
    let fid = ids::face_id(key, f_ord);
    let lid = ids::loop_id(key, f_ord, 0);

    let mut next_line_edge =
        |a: [f64; 3], b: [f64; 3], va: VertexId, vb: VertexId| -> Option<EdgeId> {
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let dz = b[2] - a[2];
            let elen = libm::sqrt(dx * dx + dy * dy + dz * dz);
            let line = LineCurve::try_new(
                Point3::new(a[0], a[1], a[2]),
                Vector3::new(dx / elen, dy / elen, dz / elen),
            )
            .ok()?;
            let interval = ParameterInterval::new([0.0, elen]).ok()?;
            let c_ord = ords.curve;
            ords.curve = ords.curve.checked_add(1)?;
            let cid = ids::curve_id(key, c_ord);
            let eid = ids::edge_id(key, c_ord);
            ir.geometry.curves.push(Curve {
                source_object: assoc.cloned(),
                ..Curve::new(
                    cid.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
                )
            });
            ir.geometry.edges.push(Edge {
                ends: Some(EdgeEnds::new(va, vb)),
                ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
            });
            Some(eid)
        };

    let Some(e0) = next_line_edge(q0, q1, v0.clone(), v1.clone()) else {
        return false;
    };
    let (e1, ce1_sense) = match existing_right {
        Some((eid, flipped)) => (
            eid,
            if flipped {
                Sense::Reversed
            } else {
                Sense::Forward
            },
        ),
        None => {
            let Some(eid) = next_line_edge(q1, q2, v1.clone(), v2.clone()) else {
                return false;
            };
            (eid, Sense::Forward)
        }
    };
    let Some(e2) = next_line_edge(q2, q3, v2.clone(), v3.clone()) else {
        return false;
    };
    let (e3, ce3_sense) = match existing_left {
        Some((eid, flipped)) => (
            eid,
            if flipped {
                Sense::Forward
            } else {
                Sense::Reversed
            },
        ),
        None => {
            let Some(eid) = next_line_edge(q0, q3, v0.clone(), v3.clone()) else {
                return false;
            };
            (eid, Sense::Reversed)
        }
    };

    let (Some(p0u), Some(p1u), Some(p2u), Some(p3u)) = (
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Some(([0.0, len], false)),
        ),
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(len, 0.0),
            Point2::new(0.0, 1.0),
            Some(([0.0, h], false)),
        ),
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(0.0, h),
            Point2::new(1.0, 0.0),
            Some(([0.0, len], true)),
        ),
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 1.0),
            Some(([0.0, h], true)),
        ),
    ) else {
        return false;
    };

    let ce0 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 0,
            lid: &lid,
            eid: e0,
            sense: Sense::Forward,
            pcurve_use: p0u,
        },
    );
    let ce1 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 1,
            lid: &lid,
            eid: e1.clone(),
            sense: ce1_sense,
            pcurve_use: p1u,
        },
    );
    let ce2 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 2,
            lid: &lid,
            eid: e2,
            sense: Sense::Forward,
            pcurve_use: p2u,
        },
    );
    let ce3 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 3,
            lid: &lid,
            eid: e3.clone(),
            sense: ce3_sense,
            pcurve_use: p3u,
        },
    );

    let Ok(ring) = LoopRing::new(vec![ce0, ce1, ce2, ce3], Vec::new()) else {
        return false;
    };
    ir.geometry.surfaces.push(Surface {
        source_object: assoc.cloned(),
        ..Surface::new(
            sid.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        )
    });
    ir.geometry.loops.push(Loop {
        id: lid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(ring),
    });
    ir.geometry.faces.push(Face::new(
        fid,
        shid.clone(),
        sid,
        Sense::Forward,
        FaceLoops::Classified {
            outer: lid,
            inner: Vec::new(),
        },
    ));
    ords.record_face_seams(
        SeamEdge {
            bot_pos: q0,
            top_pos: q3,
            bot_v: v0,
            top_v: v3,
            edge: e3,
        },
        SeamEdge {
            bot_pos: q1,
            top_pos: q2,
            bot_v: v1,
            top_v: v2,
            edge: e1,
        },
    );
    true
}

#[derive(Clone, Copy)]
struct CylinderArcSpec {
    center_mm: [f64; 3],
    axis: [f64; 3],
    ref_dir: [f64; 3],
    radius_mm: f64,
    t0: f64,
    t1: f64,
    thick_mm: f64,
}

fn push_cylindrical_extruded_face(
    ir: &mut CadIr,
    key: ObjectKey,
    shid: &ShellId,
    ords: &mut SheetOrdinals,
    spec: CylinderArcSpec,
    assoc: Option<&SourceObjectAssociation>,
) -> bool {
    let CylinderArcSpec {
        center_mm,
        axis,
        ref_dir,
        radius_mm,
        t0,
        t1,
        thick_mm,
    } = spec;
    if !radius_mm.is_finite()
        || radius_mm <= 0.0
        || !thick_mm.is_finite()
        || thick_mm == 0.0
        || !t0.is_finite()
        || !t1.is_finite()
        || t1 <= t0
    {
        return false;
    }
    let h = thick_mm.abs();
    let shift = if thick_mm >= 0.0 { 0.0 } else { thick_mm };
    let base = [
        center_mm[0] + shift * axis[0],
        center_mm[1] + shift * axis[1],
        center_mm[2] + shift * axis[2],
    ];
    let top = [
        base[0] + h * axis[0],
        base[1] + h * axis[1],
        base[2] + h * axis[2],
    ];
    let ax_v = Vector3::new(axis[0], axis[1], axis[2]);
    let ref_v = Vector3::new(ref_dir[0], ref_dir[1], ref_dir[2]);
    let Ok(cyl) = CylinderSurface::try_new(
        Point3::new(base[0], base[1], base[2]),
        ax_v,
        ref_v,
        radius_mm,
    ) else {
        return false;
    };
    let Ok(bot_circle) = CircleCurve::try_new(
        Point3::new(base[0], base[1], base[2]),
        ax_v,
        ref_v,
        radius_mm,
    ) else {
        return false;
    };
    let Ok(top_circle) =
        CircleCurve::try_new(Point3::new(top[0], top[1], top[2]), ax_v, ref_v, radius_mm)
    else {
        return false;
    };
    let trans_v = ax_v.cross(ref_v);
    let eval_pt = |c: [f64; 3], t: f64| -> [f64; 3] {
        let (s, cs) = t.portable_sin_cos();
        [
            c[0] + radius_mm * (cs * ref_v.x + s * trans_v.x),
            c[1] + radius_mm * (cs * ref_v.y + s * trans_v.y),
            c[2] + radius_mm * (cs * ref_v.z + s * trans_v.z),
        ]
    };
    let p0b = eval_pt(base, t0);
    let p1b = eval_pt(base, t1);
    let p0t = eval_pt(top, t0);
    let p1t = eval_pt(top, t1);
    let Ok(arc_interval) = ParameterInterval::new([t0, t1]) else {
        return false;
    };
    let Ok(h_interval) = ParameterInterval::new([0.0, h]) else {
        return false;
    };
    let Ok(line_r) = LineCurve::try_new(Point3::new(p1b[0], p1b[1], p1b[2]), ax_v) else {
        return false;
    };
    let Ok(line_l) = LineCurve::try_new(Point3::new(p0b[0], p0b[1], p0b[2]), ax_v) else {
        return false;
    };
    let left_match = ords.find_seam(p0b, p0t);
    let right_match = ords.find_seam(p1b, p1t);
    let (v0, v3, existing_left) = match left_match {
        Some((vb, vt, eid, flipped)) => (vb, vt, Some((eid, flipped))),
        None => {
            let (Some(vb), Some(vt)) = (
                push_vertex(ir, key, &mut ords.vert, p0b, assoc),
                push_vertex(ir, key, &mut ords.vert, p0t, assoc),
            ) else {
                return false;
            };
            (vb, vt, None)
        }
    };
    let (v1, v2, existing_right) = match right_match {
        Some((vb, vt, eid, flipped)) => (vb, vt, Some((eid, flipped))),
        None => {
            let (Some(vb), Some(vt)) = (
                push_vertex(ir, key, &mut ords.vert, p1b, assoc),
                push_vertex(ir, key, &mut ords.vert, p1t, assoc),
            ) else {
                return false;
            };
            (vb, vt, None)
        }
    };
    let f_ord = ords.face;
    let s_ord = ords.surf;
    let (Some(nf), Some(ns)) = (ords.face.checked_add(1), ords.surf.checked_add(1)) else {
        return false;
    };
    ords.face = nf;
    ords.surf = ns;
    let sid = ids::surface_id(key, s_ord);
    let fid = ids::face_id(key, f_ord);
    let lid = ids::loop_id(key, f_ord, 0);

    let mut next_edge = |geom: SolvedCurveGeometry,
                         interval: ParameterInterval,
                         va: VertexId,
                         vb: VertexId|
     -> Option<EdgeId> {
        let c_ord = ords.curve;
        ords.curve = ords.curve.checked_add(1)?;
        let cid = ids::curve_id(key, c_ord);
        let eid = ids::edge_id(key, c_ord);
        ir.geometry.curves.push(Curve {
            source_object: assoc.cloned(),
            ..Curve::new(cid.clone(), CurveGeometry::Solved(geom))
        });
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(va, vb)),
            ..Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, interval))
        });
        Some(eid)
    };
    let Some(e0) = next_edge(
        SolvedCurveGeometry::Circle(bot_circle),
        arc_interval,
        v0.clone(),
        v1.clone(),
    ) else {
        return false;
    };
    let (e1, ce1_sense) = match existing_right {
        Some((eid, flipped)) => (
            eid,
            if flipped {
                Sense::Reversed
            } else {
                Sense::Forward
            },
        ),
        None => {
            let Some(eid) = next_edge(
                SolvedCurveGeometry::Line(line_r),
                h_interval,
                v1.clone(),
                v2.clone(),
            ) else {
                return false;
            };
            (eid, Sense::Forward)
        }
    };
    let Some(e2) = next_edge(
        SolvedCurveGeometry::Circle(top_circle),
        arc_interval,
        v3.clone(),
        v2.clone(),
    ) else {
        return false;
    };
    let (e3, ce3_sense) = match existing_left {
        Some((eid, flipped)) => (
            eid,
            if flipped {
                Sense::Forward
            } else {
                Sense::Reversed
            },
        ),
        None => {
            let Some(eid) = next_edge(
                SolvedCurveGeometry::Line(line_l),
                h_interval,
                v0.clone(),
                v3.clone(),
            ) else {
                return false;
            };
            (eid, Sense::Reversed)
        }
    };
    let (Some(p0), Some(p1), Some(p2), Some(p3)) = (
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Some(([t0, t1], false)),
        ),
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(t1, 0.0),
            Point2::new(0.0, 1.0),
            Some(([0.0, h], false)),
        ),
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(0.0, h),
            Point2::new(1.0, 0.0),
            Some(([t0, t1], true)),
        ),
        push_pcurve_line(
            ir,
            key,
            ords,
            Point2::new(t0, 0.0),
            Point2::new(0.0, 1.0),
            Some(([0.0, h], true)),
        ),
    ) else {
        return false;
    };
    let ce0 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 0,
            lid: &lid,
            eid: e0,
            sense: Sense::Forward,
            pcurve_use: p0,
        },
    );
    let ce1 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 1,
            lid: &lid,
            eid: e1.clone(),
            sense: ce1_sense,
            pcurve_use: p1,
        },
    );
    let ce2 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 2,
            lid: &lid,
            eid: e2,
            sense: Sense::Reversed,
            pcurve_use: p2,
        },
    );
    let ce3 = push_sheet_coedge(
        ir,
        key,
        SheetCoedgeSpec {
            f_ord,
            ce_ord: 3,
            lid: &lid,
            eid: e3.clone(),
            sense: ce3_sense,
            pcurve_use: p3,
        },
    );
    let Ok(ring) = LoopRing::new(vec![ce0, ce1, ce2, ce3], Vec::new()) else {
        return false;
    };
    ir.geometry.surfaces.push(Surface {
        source_object: assoc.cloned(),
        ..Surface::new(
            sid.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cyl)),
        )
    });
    ir.geometry.loops.push(Loop {
        id: lid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(ring),
    });
    ir.geometry.faces.push(Face::new(
        fid,
        shid.clone(),
        sid,
        Sense::Forward,
        FaceLoops::Classified {
            outer: lid,
            inner: Vec::new(),
        },
    ));
    ords.record_face_seams(
        SeamEdge {
            bot_pos: p0b,
            top_pos: p0t,
            bot_v: v0,
            top_v: v3,
            edge: e3,
        },
        SeamEdge {
            bot_pos: p1b,
            top_pos: p1t,
            bot_v: v1,
            top_v: v2,
            edge: e1,
        },
    );
    true
}

fn finish_sheet_body_shells(
    ctx: &mut MapContext<'_>,
    key: ObjectKey,
    def_idx: usize,
    shids: Vec<ShellId>,
) {
    let bid = ids::body_id(key);
    let rid = ids::region_id(key, 0);
    for shid in &shids {
        ctx.ir
            .geometry
            .shells
            .push(Shell::new(shid.clone(), rid.clone()));
    }
    ctx.ir
        .geometry
        .regions
        .push(Region::new(rid, bid.clone(), shids));
    ctx.ir
        .geometry
        .bodies
        .push(Body::new(bid.clone(), BodyKind::Sheet));
    ctx.register_body(def_idx, bid);
}

fn finish_sheet_body(ctx: &mut MapContext<'_>, key: ObjectKey, def_idx: usize, shid: ShellId) {
    finish_sheet_body_shells(ctx, key, def_idx, vec![shid]);
}

fn push_extruded_line_sheet(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    p0: [f64; 3],
    p1: [f64; 3],
    offset: [f64; 3],
    assoc: Option<&SourceObjectAssociation>,
) -> bool {
    let shid = ids::shell_id(key, 0);
    let mut ords = SheetOrdinals::default();
    if !push_planar_extruded_face(
        ctx.ir,
        key,
        &shid,
        &mut ords,
        PlanarExtrudedFaceSpec {
            p0,
            p1,
            offset,
            assoc,
        },
    ) {
        return false;
    }
    finish_sheet_body(ctx, key, def_idx, shid);
    true
}

fn push_extruded_arc_sheet(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    spec: CylinderArcSpec,
    assoc: Option<&SourceObjectAssociation>,
) -> bool {
    let shid = ids::shell_id(key, 0);
    let mut ords = SheetOrdinals::default();
    if !push_cylindrical_extruded_face(ctx.ir, key, &shid, &mut ords, spec, assoc) {
        return false;
    }
    finish_sheet_body(ctx, key, def_idx, shid);
    true
}

#[derive(Clone, Copy)]
struct ExtrudedCircleSheetSpec<'a> {
    center_mm: [f64; 3],
    axis: [f64; 3],
    ref_dir: [f64; 3],
    radius_mm: f64,
    thick_mm: f64,
    assoc: Option<&'a SourceObjectAssociation>,
}

fn push_extruded_circle_sheet(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    spec: ExtrudedCircleSheetSpec<'_>,
) -> bool {
    let ExtrudedCircleSheetSpec {
        center_mm,
        axis,
        ref_dir,
        radius_mm,
        thick_mm,
        assoc,
    } = spec;
    let shid = ids::shell_id(key, 0);
    let mut ords = SheetOrdinals::default();
    let ok0 = push_cylindrical_extruded_face(
        ctx.ir,
        key,
        &shid,
        &mut ords,
        CylinderArcSpec {
            center_mm,
            axis,
            ref_dir,
            radius_mm,
            t0: 0.0,
            t1: PI,
            thick_mm,
        },
        assoc,
    );
    let ok1 = push_cylindrical_extruded_face(
        ctx.ir,
        key,
        &shid,
        &mut ords,
        CylinderArcSpec {
            center_mm,
            axis,
            ref_dir,
            radius_mm,
            t0: PI,
            t1: TAU,
            thick_mm,
        },
        assoc,
    );
    if !ok0 || !ok1 {
        return false;
    }
    finish_sheet_body(ctx, key, def_idx, shid);
    true
}

fn push_extruded_polyline_sheet(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    segments: &[([f64; 2], [f64; 2], f64, f64)],
    extrusion: [f64; 3],
    thick_mm: f64,
    assoc: Option<&SourceObjectAssociation>,
) -> Option<(u32, u32)> {
    let (_, _, az) = space::arbitrary_axis_frame(extrusion);
    let off = [az[0] * thick_mm, az[1] * thick_mm, az[2] * thick_mm];
    let mut shids = vec![ids::shell_id(key, 0)];
    let mut ords = SheetOrdinals::default();
    let mut built = 0_usize;
    for &(p0, p1, elev, bulge) in segments {
        let s = space::ocs_to_wcs_mm([p0[0], p0[1], elev], extrusion, ctx.mm_per_unit);
        let t = space::ocs_to_wcs_mm([p1[0], p1[1], elev], extrusion, ctx.mm_per_unit);
        let s_top = [s[0] + off[0], s[1] + off[1], s[2] + off[2]];
        let t_top = [t[0] + off[0], t[1] + off[1], t[2] + off[2]];
        if ords.has_face_in_shell
            && ords.find_seam(s, s_top).is_none()
            && ords.find_seam(t, t_top).is_none()
        {
            ords.shell = ords.shell.checked_add(1)?;
            ords.has_face_in_shell = false;
            ords.first_left = None;
            ords.prev_right = None;
            shids.push(ids::shell_id(key, ords.shell));
        }
        let shid = shids.last()?.clone();
        if bulge.is_finite() && bulge != 0.0 {
            if let Some(arc) = bulge_arc_to_wcs_mm(p0, p1, elev, extrusion, bulge, ctx.mm_per_unit)
            {
                let c = arc.circle.center().get();
                let ax = *arc.circle.frame().axis().as_raw();
                let rd = *arc.circle.frame().reference().as_raw();
                let arc_thick = if bulge < 0.0 { -thick_mm } else { thick_mm };
                if push_cylindrical_extruded_face(
                    ctx.ir,
                    key,
                    &shid,
                    &mut ords,
                    CylinderArcSpec {
                        center_mm: [c.x, c.y, c.z],
                        axis: [ax.x, ax.y, ax.z],
                        ref_dir: [rd.x, rd.y, rd.z],
                        radius_mm: arc.circle.radius().get(),
                        t0: arc.start_param,
                        t1: arc.end_param,
                        thick_mm: arc_thick,
                    },
                    assoc,
                ) {
                    built = built.checked_add(1)?;
                    continue;
                }
            }
        }
        if push_planar_extruded_face(
            ctx.ir,
            key,
            &shid,
            &mut ords,
            PlanarExtrudedFaceSpec {
                p0: s,
                p1: t,
                offset: off,
                assoc,
            },
        ) {
            built = built.checked_add(1)?;
        }
    }
    if built == 0 {
        return None;
    }
    finish_sheet_body_shells(ctx, key, def_idx, shids);
    Some((ords.curve, ords.vert))
}

fn map_line(ctx: &mut MapContext<'_>, def_idx: usize, key: ObjectKey, e: &LineEntity) -> bool {
    let assoc = source_assoc(key);
    let s = space::wcs_to_mm(e.start, ctx.mm_per_unit);
    let t = space::wcs_to_mm(e.end, ctx.mm_per_unit);
    if e.thickness.is_finite() && e.thickness != 0.0 {
        let (_, _, az) = space::arbitrary_axis_frame(e.extrusion);
        let thick_mm = e.thickness * ctx.mm_per_unit;
        let off = [az[0] * thick_mm, az[1] * thick_mm, az[2] * thick_mm];
        if push_extruded_line_sheet(ctx, def_idx, key, s, t, off, assoc.as_ref()) {
            return true;
        }
        bump_count(&mut ctx.counts.thickness_not_extruded);
    }
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let Some(eid) = push_line_edge(ctx.ir, key, &mut eo, &mut vo, s, t, assoc.as_ref()) else {
        return false;
    };
    push_wire(ctx, def_idx, wire_ids(key), vec![eid], Vec::new(), None)
}

fn map_point(ctx: &mut MapContext<'_>, def_idx: usize, key: ObjectKey, e: &PointEntity) -> bool {
    let assoc = source_assoc(key);
    let p = space::wcs_to_mm(e.position, ctx.mm_per_unit);
    if e.thickness.is_finite() && e.thickness != 0.0 {
        let (_, _, az) = space::arbitrary_axis_frame(e.extrusion);
        let thick_mm = e.thickness * ctx.mm_per_unit;
        let q = [
            p[0] + az[0] * thick_mm,
            p[1] + az[1] * thick_mm,
            p[2] + az[2] * thick_mm,
        ];
        let (mut eo, mut vo) = (0_u32, 0_u32);
        if let Some(eid) = push_line_edge(ctx.ir, key, &mut eo, &mut vo, p, q, assoc.as_ref()) {
            return push_wire(ctx, def_idx, wire_ids(key), vec![eid], Vec::new(), None);
        }
        bump_count(&mut ctx.counts.thickness_not_extruded);
    }
    let mut vo = 0_u32;
    let Some(vid) = push_vertex(ctx.ir, key, &mut vo, p, assoc.as_ref()) else {
        return false;
    };
    push_wire(ctx, def_idx, wire_ids(key), Vec::new(), vec![vid], None)
}

fn map_infinite_line(
    ctx: &mut MapContext<'_>,
    key: ObjectKey,
    origin: [f64; 3],
    direction: [f64; 3],
    is_ray: bool,
) -> bool {
    let o = space::wcs_to_mm(origin, ctx.mm_per_unit);
    let dlen = libm::sqrt(
        direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2],
    );
    if !dlen.is_finite() || dlen <= 0.0 {
        return false;
    }
    let Ok(line) = LineCurve::try_new(
        Point3::new(o[0], o[1], o[2]),
        Vector3::new(
            direction[0] / dlen,
            direction[1] / dlen,
            direction[2] / dlen,
        ),
    ) else {
        return false;
    };
    // Store unbounded lines as free curves (CADIR forbids vertexless edges on open carriers).
    let assoc = source_assoc(key);
    let cid = ids::curve_id(key, 0);
    ctx.ir.geometry.curves.push(Curve {
        source_object: assoc,
        ..Curve::new(cid, CurveGeometry::Solved(SolvedCurveGeometry::Line(line)))
    });
    if is_ray {
        bump_count(&mut ctx.counts.ray_unbounded);
    } else {
        bump_count(&mut ctx.counts.xline_unbounded);
    }
    true
}

fn map_ray(ctx: &mut MapContext<'_>, _def_idx: usize, key: ObjectKey, e: &RayEntity) -> bool {
    map_infinite_line(ctx, key, e.origin, e.direction, true)
}

fn map_xline(ctx: &mut MapContext<'_>, _def_idx: usize, key: ObjectKey, e: &XlineEntity) -> bool {
    map_infinite_line(ctx, key, e.origin, e.direction, false)
}

fn map_circle(ctx: &mut MapContext<'_>, def_idx: usize, key: ObjectKey, e: &CircleEntity) -> bool {
    let radius_mm = e.radius * ctx.mm_per_unit;
    if !radius_mm.is_finite() || radius_mm <= 0.0 {
        return false;
    }
    let center = space::ocs_to_wcs_mm(e.center_ocs, e.extrusion, ctx.mm_per_unit);
    let (ax, _, az) = space::arbitrary_axis_frame(e.extrusion);
    let Ok(circle) = CircleCurve::try_new(
        Point3::new(center[0], center[1], center[2]),
        Vector3::new(az[0], az[1], az[2]),
        Vector3::new(ax[0], ax[1], ax[2]),
        radius_mm,
    ) else {
        return false;
    };
    let assoc = source_assoc(key);
    if e.thickness.is_finite() && e.thickness != 0.0 {
        let thick_mm = e.thickness * ctx.mm_per_unit;
        if push_extruded_circle_sheet(
            ctx,
            def_idx,
            key,
            ExtrudedCircleSheetSpec {
                center_mm: center,
                axis: az,
                ref_dir: ax,
                radius_mm,
                thick_mm,
                assoc: assoc.as_ref(),
            },
        ) {
            return true;
        }
        bump_count(&mut ctx.counts.thickness_not_extruded);
    }
    let mut eo = 0_u32;
    let Some(eid) = push_closed_circle_edge(ctx.ir, key, &mut eo, circle, assoc.as_ref()) else {
        return false;
    };
    push_wire(ctx, def_idx, wire_ids(key), vec![eid], Vec::new(), None)
}

fn map_arc(ctx: &mut MapContext<'_>, def_idx: usize, key: ObjectKey, e: &ArcEntity) -> bool {
    let radius_mm = e.radius * ctx.mm_per_unit;
    if !radius_mm.is_finite()
        || radius_mm <= 0.0
        || !e.start_angle.is_finite()
        || !e.end_angle.is_finite()
    {
        return false;
    }
    let center = space::ocs_to_wcs_mm(e.center_ocs, e.extrusion, ctx.mm_per_unit);
    let (ax, ay, az) = space::arbitrary_axis_frame(e.extrusion);
    let Ok(circle) = CircleCurve::try_new(
        Point3::new(center[0], center[1], center[2]),
        Vector3::new(az[0], az[1], az[2]),
        Vector3::new(ax[0], ax[1], ax[2]),
        radius_mm,
    ) else {
        return false;
    };
    let sweep = f64::rem_euclid(e.end_angle - e.start_angle, TAU);
    let assoc = source_assoc(key);
    if e.thickness.is_finite() && e.thickness != 0.0 {
        let thick_mm = e.thickness * ctx.mm_per_unit;
        let ok = if sweep == 0.0 {
            push_extruded_circle_sheet(
                ctx,
                def_idx,
                key,
                ExtrudedCircleSheetSpec {
                    center_mm: center,
                    axis: az,
                    ref_dir: ax,
                    radius_mm,
                    thick_mm,
                    assoc: assoc.as_ref(),
                },
            )
        } else {
            let t0 = f64::rem_euclid(e.start_angle, TAU);
            push_extruded_arc_sheet(
                ctx,
                def_idx,
                key,
                CylinderArcSpec {
                    center_mm: center,
                    axis: az,
                    ref_dir: ax,
                    radius_mm,
                    t0,
                    t1: t0 + sweep,
                    thick_mm,
                },
                assoc.as_ref(),
            )
        };
        if ok {
            return true;
        }
        bump_count(&mut ctx.counts.thickness_not_extruded);
    }
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let eid = if sweep == 0.0 {
        let Some(id) = push_closed_circle_edge(ctx.ir, key, &mut eo, circle, assoc.as_ref()) else {
            return false;
        };
        id
    } else {
        let t0 = f64::rem_euclid(e.start_angle, TAU);
        let t1 = t0 + sweep;
        let eval = |t: f64| -> [f64; 3] {
            let (s, c) = t.portable_sin_cos();
            [
                center[0] + radius_mm * (c * ax[0] + s * ay[0]),
                center[1] + radius_mm * (c * ax[1] + s * ay[1]),
                center[2] + radius_mm * (c * ax[2] + s * ay[2]),
            ]
        };
        let Some(id) = push_arc_edge(
            ctx.ir,
            key,
            &mut eo,
            &mut vo,
            &ArcEdgeSpec {
                circle,
                start_param: t0,
                end_param: t1,
                start_mm: eval(t0),
                end_mm: eval(t1),
                assoc: assoc.as_ref(),
            },
        ) else {
            return false;
        };
        id
    };
    push_wire(ctx, def_idx, wire_ids(key), vec![eid], Vec::new(), None)
}

fn map_ellipse(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &EllipseEntity,
) -> bool {
    let center = space::wcs_to_mm(e.center, ctx.mm_per_unit);
    let major_vec = space::wcs_to_mm(e.major_axis, ctx.mm_per_unit);
    let r0 = libm::sqrt(
        major_vec[0] * major_vec[0] + major_vec[1] * major_vec[1] + major_vec[2] * major_vec[2],
    );
    let r1 = r0 * e.axis_ratio;
    let nlen = libm::sqrt(
        e.extrusion[0] * e.extrusion[0]
            + e.extrusion[1] * e.extrusion[1]
            + e.extrusion[2] * e.extrusion[2],
    );
    if !r0.is_finite()
        || r0 <= 0.0
        || !r1.is_finite()
        || r1 <= 0.0
        || !nlen.is_finite()
        || nlen <= 0.0
    {
        return false;
    }
    let axis = Vector3::new(
        e.extrusion[0] / nlen,
        e.extrusion[1] / nlen,
        e.extrusion[2] / nlen,
    );
    let first_dir = Vector3::new(major_vec[0] / r0, major_vec[1] / r0, major_vec[2] / r0);
    let Ok((ellipse, shift)) = EllipseCurve::try_from_semiaxes(
        Point3::new(center[0], center[1], center[2]),
        axis,
        first_dir,
        [r0, r1],
    ) else {
        return false;
    };
    let span = e.end_param - e.start_param;
    let range = if !span.is_finite()
        || span.abs() <= 0.0
        || cadmpeg_ir::scalar::is_full_turn(span, FULL_TURN_TOL_RAD)
    {
        None
    } else if span > 0.0 {
        Some([e.start_param + shift, e.end_param + shift])
    } else {
        let s = f64::rem_euclid(span, TAU);
        if s == 0.0 {
            None
        } else {
            let t0 = e.start_param + shift;
            Some([t0, t0 + s])
        }
    };
    let assoc = source_assoc(key);
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let Some(eid) = push_ellipse_edge(
        ctx.ir,
        key,
        &mut eo,
        &mut vo,
        ellipse,
        range,
        assoc.as_ref(),
    ) else {
        return false;
    };
    push_wire(ctx, def_idx, wire_ids(key), vec![eid], Vec::new(), None)
}

fn build_spline_nurbs(
    data: &SplineData,
    mm_per_unit: f64,
    fit_tol_not_replicated: &mut usize,
) -> Option<NurbsCurve> {
    match data {
        SplineData::Control {
            degree,
            periodic,
            knots,
            ctrl_pts,
            weights,
            ..
        } => {
            let poles = ctrl_pts
                .iter()
                .map(|&p| {
                    let w = space::wcs_to_mm(p, mm_per_unit);
                    Point3::new(w[0], w[1], w[2])
                })
                .collect();
            NurbsCurve::from_lanes(*degree, knots.clone(), poles, weights.clone(), *periodic).ok()
        }
        SplineData::Fit {
            knot_param,
            fit_tol,
            beg_tangent,
            end_tangent,
            fit_pts,
            ..
        } => {
            if *fit_tol > FIT_TOL_DIAGNOSTIC_EPS {
                bump_count(fit_tol_not_replicated);
            }
            let pts_mm: Vec<[f64; 3]> = fit_pts
                .iter()
                .map(|&p| space::wcs_to_mm(p, mm_per_unit))
                .collect();
            interpolate_fit_spline(&pts_mm, *beg_tangent, *end_tangent, *knot_param)
        }
    }
}

fn map_spline(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    data: &SplineData,
) -> Result<bool, ResourceLimit> {
    let Some(nurbs) = build_spline_nurbs(
        data,
        ctx.mm_per_unit,
        &mut ctx.counts.fit_tol_not_replicated,
    ) else {
        return Ok(false);
    };
    let assoc = source_assoc(key);
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let Some(eid) = push_nurbs_edge(ctx.ir, key, &mut eo, &mut vo, nurbs, assoc.as_ref())? else {
        return Ok(false);
    };
    Ok(push_wire(
        ctx,
        def_idx,
        wire_ids(key),
        vec![eid],
        Vec::new(),
        None,
    ))
}

fn map_helix(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &HelixEntity,
) -> Result<bool, ResourceLimit> {
    let Some(nurbs) = build_spline_nurbs(
        &e.spline,
        ctx.mm_per_unit,
        &mut ctx.counts.fit_tol_not_replicated,
    ) else {
        return Ok(false);
    };
    let assoc = source_assoc(key);
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let Some(eid) = push_nurbs_edge(ctx.ir, key, &mut eo, &mut vo, nurbs, assoc.as_ref())? else {
        return Ok(false);
    };
    Ok(push_wire(
        ctx,
        def_idx,
        wire_ids(key),
        vec![eid],
        Vec::new(),
        Some("helix"),
    ))
}

#[derive(Clone, Copy)]
pub(crate) struct BulgeSegmentSpec<'a> {
    pub(crate) p0_ocs: [f64; 2],
    pub(crate) p1_ocs: [f64; 2],
    pub(crate) elevation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) bulge: f64,
    pub(crate) mm_per_unit: f64,
    pub(crate) assoc: Option<&'a SourceObjectAssociation>,
}

pub(crate) fn append_bulge_segment(
    ir: &mut CadIr,
    key: ObjectKey,
    eo: &mut u32,
    vo: &mut u32,
    spec: BulgeSegmentSpec<'_>,
) -> Option<EdgeId> {
    let BulgeSegmentSpec {
        p0_ocs,
        p1_ocs,
        elevation,
        extrusion,
        bulge,
        mm_per_unit,
        assoc,
    } = spec;
    if bulge.is_finite() && bulge != 0.0 {
        if let Some(arc) =
            bulge_arc_to_wcs_mm(p0_ocs, p1_ocs, elevation, extrusion, bulge, mm_per_unit)
        {
            return push_arc_edge(
                ir,
                key,
                eo,
                vo,
                &ArcEdgeSpec {
                    circle: arc.circle,
                    start_param: arc.start_param,
                    end_param: arc.end_param,
                    start_mm: arc.start_wcs,
                    end_mm: arc.end_wcs,
                    assoc,
                },
            );
        }
    }
    let s = space::ocs_to_wcs_mm([p0_ocs[0], p0_ocs[1], elevation], extrusion, mm_per_unit);
    let t = space::ocs_to_wcs_mm([p1_ocs[0], p1_ocs[1], elevation], extrusion, mm_per_unit);
    push_line_edge(ir, key, eo, vo, s, t, assoc)
}

fn map_lwpolyline(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &LwPolylineEntity,
) -> bool {
    let n = e.points.len();
    if n < 2 {
        return false;
    }
    let has_width = e.const_width != 0.0 || e.widths.iter().any(|w| w[0] != 0.0 || w[1] != 0.0);
    if has_width {
        bump_count(&mut ctx.counts.width_not_transferred);
    }
    let assoc = source_assoc(key);
    let Some(open_segs) = n.checked_sub(1) else {
        return false;
    };
    let seg_count = if e.is_closed() { n } else { open_segs };
    if e.thickness.is_finite() && e.thickness != 0.0 {
        let thick_mm = e.thickness * ctx.mm_per_unit;
        let mut segs = Vec::with_capacity(seg_count);
        for (i, &p0) in e.points.iter().take(seg_count).enumerate() {
            let Some(next) = wrap_next_index(i, n) else {
                return false;
            };
            segs.push((
                p0,
                e.points[next],
                e.elevation,
                e.bulges.get(i).copied().unwrap_or(0.0),
            ));
        }
        if push_extruded_polyline_sheet(
            ctx,
            def_idx,
            key,
            &segs,
            e.extrusion,
            thick_mm,
            assoc.as_ref(),
        )
        .is_some()
        {
            return true;
        }
        bump_count(&mut ctx.counts.thickness_not_extruded);
    }
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut edges = Vec::with_capacity(seg_count);
    for (i, &p0) in e.points.iter().take(seg_count).enumerate() {
        let Some(next) = wrap_next_index(i, n) else {
            return false;
        };
        let p1 = e.points[next];
        let bulge = e.bulges.get(i).copied().unwrap_or(0.0);
        if let Some(eid) = append_bulge_segment(
            ctx.ir,
            key,
            &mut eo,
            &mut vo,
            BulgeSegmentSpec {
                p0_ocs: p0,
                p1_ocs: p1,
                elevation: e.elevation,
                extrusion: e.extrusion,
                bulge,
                mm_per_unit: ctx.mm_per_unit,
                assoc: assoc.as_ref(),
            },
        ) {
            edges.push(eid);
        }
    }
    if edges.is_empty() {
        return false;
    }
    push_wire(ctx, def_idx, wire_ids(key), edges, Vec::new(), None)
}

pub(crate) fn collect_owned_vertex_indices(db: &DwgDatabase, owned: &OwnedVertices) -> Vec<ObjIdx> {
    let mut out = Vec::new();
    match owned {
        OwnedVertices::List { handles, .. } => {
            for &h in handles {
                if let Some(idx) = db.resolve_index(h) {
                    out.push(idx);
                }
            }
        }
        OwnedVertices::Chain { first, last, .. } => {
            if *first == 0 {
                return out;
            }
            let mut visited = HashSet::new();
            let mut cur = *first;
            for _ in 0..MAX_POLYLINE_CHAIN {
                if cur == 0 || !visited.insert(cur) {
                    break;
                }
                let Some(idx) = db.resolve_index(cur) else {
                    break;
                };
                out.push(idx);
                if cur == *last {
                    break;
                }
                let next = match &db.objects[idx.index()].common {
                    crate::record::CommonData::Entity(ent) => ent.next_entity.unwrap_or(0),
                    crate::record::CommonData::Object(_) => 0,
                };
                cur = next;
            }
        }
    }
    out
}

fn map_polyline_2d(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &Polyline2dEntity,
) -> bool {
    let indices = collect_owned_vertex_indices(ctx.db, &e.vertices);
    let mut curve_verts: Vec<&Vertex2dEntity> = Vec::new();
    let mut frame_verts: Vec<&Vertex2dEntity> = Vec::new();
    let mut fitted_verts: Vec<&Vertex2dEntity> = Vec::new();

    for idx in indices {
        let ObjectPayload::Slice(ref payload) = ctx.db.objects[idx.index()].payload else {
            continue;
        };
        let Some(v) = payload.downcast_ref::<Vertex2dEntity>() else {
            continue;
        };
        if (v.flags & 0x10) != 0 {
            frame_verts.push(v);
        } else if (v.flags & 0x08) != 0 {
            fitted_verts.push(v);
        } else {
            curve_verts.push(v);
        }
    }

    let primary = if (e.flags & 0x04) != 0 && !fitted_verts.is_empty() {
        &fitted_verts
    } else if !curve_verts.is_empty() {
        &curve_verts
    } else {
        &fitted_verts
    };

    let has_width = e.start_width != 0.0
        || e.end_width != 0.0
        || primary
            .iter()
            .any(|v| v.start_width != 0.0 || v.end_width != 0.0);
    if has_width {
        bump_count(&mut ctx.counts.width_not_transferred);
    }
    let closed = (e.flags & 1) != 0;
    let assoc = source_assoc(key);
    let has_thick = e.thickness.is_finite() && e.thickness != 0.0;
    if has_thick && primary.len() >= 2 {
        let thick_mm = e.thickness * ctx.mm_per_unit;
        let Some(open_segs) = primary.len().checked_sub(1) else {
            return false;
        };
        let seg_count = if closed { primary.len() } else { open_segs };
        let mut segs = Vec::with_capacity(seg_count);
        for (i, &a) in primary.iter().take(seg_count).enumerate() {
            let Some(next) = wrap_next_index(i, primary.len()) else {
                return false;
            };
            let b = primary[next];
            let elev = if a.point_ocs[2] == 0.0 {
                e.elevation
            } else {
                a.point_ocs[2]
            };
            segs.push((
                [a.point_ocs[0], a.point_ocs[1]],
                [b.point_ocs[0], b.point_ocs[1]],
                elev,
                a.bulge,
            ));
        }
        if let Some((mut eo, mut vo)) = push_extruded_polyline_sheet(
            ctx,
            def_idx,
            key,
            &segs,
            e.extrusion,
            thick_mm,
            assoc.as_ref(),
        ) {
            if frame_verts.len() >= 2 {
                let Some(frame_open) = frame_verts.len().checked_sub(1) else {
                    return true;
                };
                let frame_segs = if closed {
                    frame_verts.len()
                } else {
                    frame_open
                };
                let mut edges = Vec::with_capacity(frame_segs);
                for (i, &a) in frame_verts.iter().take(frame_segs).enumerate() {
                    let Some(next) = wrap_next_index(i, frame_verts.len()) else {
                        break;
                    };
                    let b = frame_verts[next];
                    let elev = if a.point_ocs[2] == 0.0 {
                        e.elevation
                    } else {
                        a.point_ocs[2]
                    };
                    if let Some(eid) = append_bulge_segment(
                        ctx.ir,
                        key,
                        &mut eo,
                        &mut vo,
                        BulgeSegmentSpec {
                            p0_ocs: [a.point_ocs[0], a.point_ocs[1]],
                            p1_ocs: [b.point_ocs[0], b.point_ocs[1]],
                            elevation: elev,
                            extrusion: e.extrusion,
                            bulge: a.bulge,
                            mm_per_unit: ctx.mm_per_unit,
                            assoc: assoc.as_ref(),
                        },
                    ) {
                        edges.push(eid);
                    }
                }
                // discarded-value: primary extruded sheet already succeeded
                let _ = push_wire(
                    ctx,
                    def_idx,
                    named_wire_ids(key, "frame"),
                    edges,
                    Vec::new(),
                    Some("control-frame"),
                );
            }
            return true;
        }
        bump_count(&mut ctx.counts.thickness_not_extruded);
    } else if has_thick {
        bump_count(&mut ctx.counts.thickness_not_extruded);
    }
    let emit_2d_chain = |ctx: &mut MapContext<'_>,
                         verts: &[&Vertex2dEntity],
                         wids: WireBodyIds,
                         name: Option<&str>,
                         eo: &mut u32,
                         vo: &mut u32|
     -> bool {
        if verts.len() < 2 {
            return false;
        }
        let Some(open_segs) = verts.len().checked_sub(1) else {
            return false;
        };
        let segs = if closed { verts.len() } else { open_segs };
        let mut edges = Vec::with_capacity(segs);
        for (i, &a) in verts.iter().take(segs).enumerate() {
            let Some(next) = wrap_next_index(i, verts.len()) else {
                return false;
            };
            let b = verts[next];
            let elev = if a.point_ocs[2] == 0.0 {
                e.elevation
            } else {
                a.point_ocs[2]
            };
            if let Some(eid) = append_bulge_segment(
                ctx.ir,
                key,
                eo,
                vo,
                BulgeSegmentSpec {
                    p0_ocs: [a.point_ocs[0], a.point_ocs[1]],
                    p1_ocs: [b.point_ocs[0], b.point_ocs[1]],
                    elevation: elev,
                    extrusion: e.extrusion,
                    bulge: a.bulge,
                    mm_per_unit: ctx.mm_per_unit,
                    assoc: assoc.as_ref(),
                },
            ) {
                edges.push(eid);
            }
        }
        push_wire(ctx, def_idx, wids, edges, Vec::new(), name)
    };

    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut emitted = emit_2d_chain(ctx, primary, wire_ids(key), None, &mut eo, &mut vo);
    if !frame_verts.is_empty() {
        let frame_ok = emit_2d_chain(
            ctx,
            &frame_verts,
            named_wire_ids(key, "frame"),
            Some("control-frame"),
            &mut eo,
            &mut vo,
        );
        emitted |= frame_ok;
    }
    emitted
}

fn map_polyline_3d(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &Polyline3dEntity,
) -> bool {
    let indices = collect_owned_vertex_indices(ctx.db, &e.vertices);
    let mut curve_pts: Vec<[f64; 3]> = Vec::new();
    let mut frame_pts: Vec<[f64; 3]> = Vec::new();
    let mut fitted_pts: Vec<[f64; 3]> = Vec::new();
    for idx in indices {
        let ObjectPayload::Slice(ref payload) = ctx.db.objects[idx.index()].payload else {
            continue;
        };
        let Some(v) = payload.downcast_ref::<Vertex3dEntity>() else {
            continue;
        };
        let p = space::wcs_to_mm(v.point, ctx.mm_per_unit);
        if (v.flags & 0x10) != 0 {
            frame_pts.push(p);
        } else if (v.flags & 0x08) != 0 {
            fitted_pts.push(p);
        } else {
            curve_pts.push(p);
        }
    }
    let primary = if (e.flags & 0x04) != 0 && !fitted_pts.is_empty() {
        &fitted_pts
    } else if !curve_pts.is_empty() {
        &curve_pts
    } else {
        &fitted_pts
    };
    let closed = (e.flags & 1) != 0;
    let assoc = source_assoc(key);
    let emit_3d = |ctx: &mut MapContext<'_>,
                   pts: &[[f64; 3]],
                   wids: WireBodyIds,
                   name: Option<&str>,
                   eo: &mut u32,
                   vo: &mut u32|
     -> bool {
        if pts.len() < 2 {
            return false;
        }
        let Some(open_segs) = pts.len().checked_sub(1) else {
            return false;
        };
        let segs = if closed { pts.len() } else { open_segs };
        let mut edges = Vec::with_capacity(segs);
        for (i, &p0) in pts.iter().take(segs).enumerate() {
            let Some(next) = wrap_next_index(i, pts.len()) else {
                return false;
            };
            if let Some(eid) = push_line_edge(ctx.ir, key, eo, vo, p0, pts[next], assoc.as_ref()) {
                edges.push(eid);
            }
        }
        push_wire(ctx, def_idx, wids, edges, Vec::new(), name)
    };
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut emitted = emit_3d(ctx, primary, wire_ids(key), None, &mut eo, &mut vo);
    if !frame_pts.is_empty() {
        emitted |= emit_3d(
            ctx,
            &frame_pts,
            named_wire_ids(key, "frame"),
            Some("control-frame"),
            &mut eo,
            &mut vo,
        );
    }
    emitted
}

fn map_mline(ctx: &mut MapContext<'_>, def_idx: usize, key: ObjectKey, e: &MlineEntity) -> bool {
    let n = e.vertices.len();
    if n < 2 || e.num_lines == 0 {
        return false;
    }
    let closed = (e.flags & 2) != 0;
    let Some(open_segs) = n.checked_sub(1) else {
        return false;
    };
    let segs = if closed { n } else { open_segs };
    let assoc = source_assoc(key);
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut edges = Vec::new();
    let s = ctx.mm_per_unit;
    for line_idx in 0..usize::from(e.num_lines) {
        for (i, v0) in e.vertices.iter().take(segs).enumerate() {
            let Some(next) = wrap_next_index(i, n) else {
                return false;
            };
            let v1 = &e.vertices[next];
            let (Some(lp0), Some(lp1)) = (v0.lines.get(line_idx), v1.lines.get(line_idx)) else {
                continue;
            };
            let off0 = lp0.seg_params.first().copied().unwrap_or(0.0);
            let off1 = lp1.seg_params.first().copied().unwrap_or(0.0);
            let anchor = [
                v0.point[0] + v0.miter[0] * off0,
                v0.point[1] + v0.miter[1] * off0,
                v0.point[2] + v0.miter[2] * off0,
            ];
            let end_pt = [
                (v1.point[0] + v1.miter[0] * off1) * s,
                (v1.point[1] + v1.miter[1] * off1) * s,
                (v1.point[2] + v1.miter[2] * off1) * s,
            ];
            let at_dist = |d: f64| -> [f64; 3] {
                [
                    (anchor[0] + v0.direction[0] * d) * s,
                    (anchor[1] + v0.direction[1] * d) * s,
                    (anchor[2] + v0.direction[2] * d) * s,
                ]
            };
            let rest = lp0.seg_params.get(1..).unwrap_or(&[]);
            if rest.is_empty() {
                if let Some(eid) = push_line_edge(
                    ctx.ir,
                    key,
                    &mut eo,
                    &mut vo,
                    at_dist(0.0),
                    end_pt,
                    assoc.as_ref(),
                ) {
                    edges.push(eid);
                }
            } else {
                let mut pairs = rest.chunks_exact(2);
                for pair in &mut pairs {
                    let (p0, p1) = (at_dist(pair[0]), at_dist(pair[1]));
                    if let Some(eid) =
                        push_line_edge(ctx.ir, key, &mut eo, &mut vo, p0, p1, assoc.as_ref())
                    {
                        edges.push(eid);
                    }
                }
                if let Some(&tail_start) = pairs.remainder().first() {
                    if let Some(eid) = push_line_edge(
                        ctx.ir,
                        key,
                        &mut eo,
                        &mut vo,
                        at_dist(tail_start),
                        end_pt,
                        assoc.as_ref(),
                    ) {
                        edges.push(eid);
                    }
                }
            }
        }
    }
    if edges.is_empty() {
        return false;
    }
    bump_count(&mut ctx.counts.mline_fill_not_transferred);
    push_wire(
        ctx,
        def_idx,
        wire_ids(key),
        edges,
        Vec::new(),
        Some("mline"),
    )
}

fn map_wipeout(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &WipeoutEntity,
) -> bool {
    let mut ring: Vec<[f64; 2]> = if e.clip_boundary_type == 1 && e.clip_verts.len() == 2 {
        let a = e.clip_verts[0];
        let b = e.clip_verts[1];
        product_corners([a[0], b[0]], [a[1], b[1]])
            .map(<[f64; 2]>::from)
            .to_vec()
    } else if e.clip_verts.len() >= 2 {
        e.clip_verts.clone()
    } else {
        vec![[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]]
    };
    if ring.len() >= 2 && ring.first() == ring.last() {
        ring.pop();
    }
    if ring.len() < 2 {
        return false;
    }
    let img_h = if e.image_size[1].is_finite() {
        e.image_size[1]
    } else {
        1.0
    };
    let s = ctx.mm_per_unit;
    let pts: Vec<[f64; 3]> = ring
        .iter()
        .map(|&[u, v]| {
            let su = u + 0.5;
            let sv = img_h - 0.5 - v;
            [
                (e.origin[0] + su * e.uvec[0] + sv * e.vvec[0]) * s,
                (e.origin[1] + su * e.uvec[1] + sv * e.vvec[1]) * s,
                (e.origin[2] + su * e.uvec[2] + sv * e.vvec[2]) * s,
            ]
        })
        .collect();
    let assoc = source_assoc(key);
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut edges = Vec::with_capacity(pts.len());
    for (i, &p0) in pts.iter().enumerate() {
        let Some(next) = wrap_next_index(i, pts.len()) else {
            return false;
        };
        if let Some(eid) =
            push_line_edge(ctx.ir, key, &mut eo, &mut vo, p0, pts[next], assoc.as_ref())
        {
            edges.push(eid);
        }
    }
    if edges.is_empty() {
        return false;
    }
    bump_count(&mut ctx.counts.wipeout_mask_not_transferred);
    push_wire(
        ctx,
        def_idx,
        wire_ids(key),
        edges,
        Vec::new(),
        Some("wipeout"),
    )
}
