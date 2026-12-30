// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` 2D design-layer shapes and modelling step decoder.
//!
//! Standalone 2D shapes on design layers (and inside design-layer groups and
//! symbol definitions) are emitted as exact [`BodyKind::Wire`] bodies in
//! `ir.geometry` using [`crate::curves::read_shape_2d`]. Profile children of
//! extrudes (`24`), sweeps (`34`), and multiple extrudes (`38`) are emitted
//! as planar [`Sketch`] records owned by `FeatureOperation::Sketch` features
//! immediately preceding their modelling step in the scope's ordered timeline
//! container.
//!
//! Result bodies emitted by the solids reader share the primary object
//! identity `vwx:u<uuid_hex>` (falling back to `r<ref_num>`, then `o<index>`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{CodecName, NameEntry, NameTable, NativeName, TopoName};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Fillet, FilletSection, FilletSet, FilletSize, ShellFeature,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, Planar, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::ops::swept::{
    Extrude, ExtrudeDirection, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, Loft,
    LoftShape, Revolve, Section, SectionForm,
};
use cadmpeg_ir::design::options::{
    state_option, BodyForm, Boolean, BooleanOp, Hand, NativeOption, NativeOptions, SolidOutput,
    Thickness,
};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, SetSelection,
};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, InlineCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, IdentityKey, PointId, ProductDefinitionId, RegionId, ShellId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::ParameterInterval;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::{CadIr, SourceObjectAssociation};

use crate::curves::{self, body_offset_rel, Shape2d, ShapeError};
use crate::loss::VwxLossCode;
use crate::records::{kind, Record, RecordTree};
use crate::solids::{self, EmittedGeometry, EmittedSolid, SKIP_GROUP_TAGS};
use crate::structure::{OwnerHintTarget, SolidOwnerHint};
use crate::tables::{DocumentTables, LayerKind};

/// Output returned by [`decode_shapes_and_steps`] for downstream structure binding.
#[derive(Debug, Default)]
pub(crate) struct ShapesOutcome {
    pub(crate) wire_bodies: usize,
    pub(crate) sketches: usize,
    pub(crate) owner_hints: Vec<SolidOwnerHint>,
}

struct StepGroup {
    stem: String,
    members: Vec<Member>,
    result_bodies: Vec<BodyId>,
}

#[derive(Default)]
struct ScopeBucket {
    members: Vec<Member>,
    step_groups: Vec<StepGroup>,
}

impl ScopeBucket {
    fn is_empty(&self) -> bool {
        self.members.is_empty() && self.step_groups.is_empty()
    }
}

/// Record type for `Vectorworks` roof objects (`83`).
const KIND_ROOF: u8 = 83;
/// Record type for `Vectorworks` roof faces (`71`, aliased as `SLAB` in base).
const KIND_ROOF_FACE: u8 = kind::SLAB;
/// Record type for `Vectorworks` associative constraints / wall joins (`110`).
const KIND_CONSTRAINT: u8 = 110;
/// Record type for `Vectorworks` solid cache carrying embedded `Parasolid` streams.
const KIND_BODY: u8 = kind::BODY;
/// Distance tolerance for sharing neighboring wire vertex endpoints.
const WIRE_VERTEX_TOL: f64 = 1.0e-9;
/// Angle threshold (degrees) above which a revolution start angle is treated as nonzero.
const ZERO_START_ANGLE_DEG_TOL: f64 = 1.0e-9;
/// Maximum recursive traversal depth through groups, symbols, and CSG trees.
// resource-cap: MAX_TREE_DEPTH = 1
const MAX_TREE_DEPTH: usize = 64;
/// Pitch threshold below which a sweep is treated as a pure revolution.
const ZERO_PITCH_TOL: f64 = 1e-9;
/// Minimum positive turn count emitted for a helical sweep.
const MIN_HELIX_TURNS: f64 = 1e-9;

/// Summary counters accumulated while decoding shapes and modelling steps.
#[derive(Default)]
struct ShapesStats {
    wire_bodies: usize,
    sketches: usize,
    hidden_sides: usize,
    damaged_shapes: usize,
    unverified_shapes: BTreeMap<&'static str, usize>,
    damaged_steps: usize,
    missing_extrude_bodies: usize,
    missing_sweep_bodies: usize,
    missing_mxtrd_bodies: usize,
    unverified_steps: BTreeMap<&'static str, usize>,
    native_csg_ops: BTreeMap<u8, usize>,
    constraints_dim: usize,
    constraints_join: usize,
    constraints_other: usize,
    partial_csg_operands: usize,
    depth_capped: usize,
    budget_capped: bool,
}

fn inc_usize(counter: &mut usize, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))?;
    Ok(())
}

impl ShapesStats {
    fn into_losses(self, emit_missing_body: bool) -> Vec<LossNote> {
        let mut losses = Vec::new();
        if self.hidden_sides > 0 {
            losses.push(VwxLossCode::ShapeHiddenSides.note(format!(
                "{} hidden polyline side flag(s) preserved as geometry without edge visibility",
                self.hidden_sides
            )));
        }
        if self.damaged_shapes > 0 {
            losses.push(VwxLossCode::ShapeDamaged.note(format!(
                "{} 2D shape record(s) skipped due to malformed or degenerate geometry",
                self.damaged_shapes
            )));
        }
        if !self.unverified_shapes.is_empty() {
            let detail = fmt_counts(&self.unverified_shapes);
            losses.push(VwxLossCode::ShapeUnverified.note(format!(
                "2D shape variant(s) decoded with unverified flags or limited coverage: {detail}"
            )));
        }
        if self.damaged_steps > 0 {
            losses.push(VwxLossCode::StepDamaged.note(format!(
                "{} modelling step record(s) skipped due to malformed or incomplete data",
                self.damaged_steps
            )));
        }
        if !self.unverified_steps.is_empty() {
            let detail = fmt_counts(&self.unverified_steps);
            losses.push(VwxLossCode::StepUnverified.note(format!(
                "modelling step type(s) decoded with limited cross-group verification: {detail}"
            )));
        }
        if emit_missing_body
            && (self.missing_extrude_bodies > 0
                || self.missing_sweep_bodies > 0
                || self.missing_mxtrd_bodies > 0)
        {
            losses.push(VwxLossCode::StepMissingBody.note(format!(
                "missing stored solid body cache on {} extrude(s), {} sweep(s), {} multiple extrude(s)",
                self.missing_extrude_bodies, self.missing_sweep_bodies, self.missing_mxtrd_bodies
            )));
        }
        if self.partial_csg_operands > 0 {
            losses.push(VwxLossCode::StepPartial.note(format!(
                "{} CSG operand reference(s) kept as native picks",
                self.partial_csg_operands
            )));
        }
        if !self.native_csg_ops.is_empty() {
            let detail = self
                .native_csg_ops
                .iter()
                .map(|(op, n)| format!("0x{op:02x}={n}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(
                VwxLossCode::StepNative.note(format!("CSG solid opcode(s) kept native: {detail}")),
            );
        }
        if self.constraints_dim > 0 || self.constraints_join > 0 || self.constraints_other > 0 {
            losses.push(VwxLossCode::ConstraintUnread.note(format!(
                "associative link records not transferred: {} endpoint-dim, {} wall-join, {} other",
                self.constraints_dim, self.constraints_join, self.constraints_other
            )));
        }
        if self.depth_capped > 0 {
            losses.push(VwxLossCode::BodyScanCapped.note(format!(
                "{} subtree(s) exceeded maximum traversal depth ({MAX_TREE_DEPTH}); output may be incomplete",
                self.depth_capped
            )));
        }
        if self.budget_capped {
            losses.push(VwxLossCode::BodyScanCapped.note(
                "2D shape and modelling step decoding reached its work bound; output may be incomplete",
            ));
        }
        losses
    }
}

fn fmt_counts(map: &BTreeMap<&'static str, usize>) -> String {
    map.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Inputs to [`decode_shapes_and_steps`].
pub(crate) struct ShapesInputs<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) tree: &'a RecordTree<'a>,
    pub(crate) tables: &'a DocumentTables,
    pub(crate) solids_emitted: &'a [EmittedSolid],
    pub(crate) format_version: u32,
    pub(crate) work: &'a WorkBudget,
}

/// Decodes design-layer 2D shapes and modelling steps into `ir`.
pub(crate) fn decode_shapes_and_steps(
    inputs: &ShapesInputs<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<ShapesOutcome, CodecError> {
    let ctx = inputs.ctx;
    let tree = inputs.tree;
    let tables = inputs.tables;
    let solids_emitted = inputs.solids_emitted;
    let format_version = inputs.format_version;
    let work = inputs.work;
    if format_version < 182 {
        losses.push(VwxLossCode::StepUnverified.note(format!(
            "2D shape and modelling step payload offsets for format version {format_version} are not verified"
        )));
        return Ok(ShapesOutcome::default());
    }
    let mut bodies_by_rec: HashMap<u32, Vec<BodyId>> = HashMap::new();
    for entry in solids_emitted {
        if let EmittedGeometry::Body(id) = &entry.geometry {
            bodies_by_rec
                .entry(entry.record_index)
                .or_default()
                .push(id.clone());
        }
    }
    let mut decoder = ShapesDecoder {
        ctx,
        tree,
        format_version,
        work,
        ab: body_offset_rel(format_version),
        stats: ShapesStats::default(),
        active_members: Vec::new(),
        root_bucket: ScopeBucket::default(),
        symdef_buckets: Vec::new(),
        symdef_bucket_idx: HashMap::new(),
        features: Vec::new(),
        sketches: Vec::new(),
        sketch_entities: Vec::new(),
        bodies_by_rec,
        owner_hints: Vec::new(),
        body_names: BTreeMap::new(),
        pio_formats: collect_pio_formats(tree, tables),
        visited_records: BTreeSet::new(),
    };

    for layer in &tables.layers {
        if layer.kind != LayerKind::Design || layer.is_private {
            continue;
        }
        for child_idx in tree.children(layer.record_index) {
            decoder.visit_design_child(child_idx, layer.elevation_mm, None, 0, ir)?;
        }
    }

    for rec in tree.iter() {
        if rec.rec_type() == kind::SYMBOL_DEFINITION {
            decoder.visit_design_child(rec.index(), 0.0, None, 0, ir)?;
        }
    }

    for rec in tree.iter() {
        if rec.rec_type() == KIND_CONSTRAINT {
            decoder.count_constraint(rec)?;
        }
    }

    let wire_bodies = decoder.stats.wire_bodies;
    let sketches = decoder.stats.sketches;
    if decoder.has_timeline_work() {
        decoder.install_timeline(ir)?;
    }

    let owner_hints = std::mem::take(&mut decoder.owner_hints);
    // For format version 195+, missing section-19 caches are already reported by solids.
    losses.extend(decoder.stats.into_losses(format_version < 195));
    Ok(ShapesOutcome {
        wire_bodies,
        sketches,
        owner_hints,
    })
}

/// Populates every design scope's `unproduced` body set after `structure`
/// has finished assigning every body to its owning product definition.
pub(crate) fn reconcile_scope_bodies(ir: &mut CadIr) {
    if ir.design.scopes.is_empty() {
        return;
    }
    let valid_bodies: BTreeSet<BodyId> = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
    let existing_defs: BTreeSet<String> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.as_str().to_owned())
        .collect();
    let mut seen = BTreeSet::new();
    for scope_idx in 0..ir.design.scopes.len() {
        let scope_def = ir.design.scopes[scope_idx].definition.clone();
        if !existing_defs.contains(scope_def.as_str()) {
            continue;
        }
        let spanned: BTreeSet<String> = ir
            .spanned_definitions(&scope_def)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let owned_in_span: BTreeSet<BodyId> = ir
            .model
            .product_definitions
            .iter()
            .filter(|d| spanned.contains(d.id.as_str()))
            .flat_map(ProductDefinition::listed_bodies)
            .cloned()
            .collect();
        for state in &mut ir.design.scopes[scope_idx].current {
            state.bodies.retain(|b| {
                valid_bodies.contains(b) && owned_in_span.contains(b) && seen.insert(b.clone())
            });
        }
        ir.design.scopes[scope_idx]
            .current
            .retain(|state| !state.bodies.is_empty());
        let unproduced = ir.unproduced_bodies(&ir.design.scopes[scope_idx]);
        ir.design.scopes[scope_idx].unproduced = unproduced;
    }
}

struct ShapesDecoder<'a, 'b, 'c> {
    ctx: &'a DecodeContext<'c>,
    tree: &'a RecordTree<'b>,
    format_version: u32,
    work: &'a WorkBudget,
    ab: usize,
    stats: ShapesStats,
    active_members: Vec<Member>,
    root_bucket: ScopeBucket,
    symdef_buckets: Vec<(String, ProductDefinitionId, ScopeBucket)>,
    symdef_bucket_idx: HashMap<u32, usize>,
    features: Vec<Feature>,
    sketches: Vec<Sketch>,
    sketch_entities: Vec<SketchEntity<Planar>>,
    bodies_by_rec: HashMap<u32, Vec<BodyId>>,
    owner_hints: Vec<SolidOwnerHint>,
    body_names: BTreeMap<EntityRef, NameEntry>,
    pio_formats: HashMap<u32, PioKind>,
    visited_records: BTreeSet<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PioKind {
    TaperedExtrude,
    Slab,
}

impl ShapesDecoder<'_, '_, '_> {
    fn has_timeline_work(&self) -> bool {
        !self.root_bucket.is_empty() || self.symdef_buckets.iter().any(|(_, _, b)| !b.is_empty())
    }

    fn ensure_symdef_bucket(&mut self, rec: Record<'_>) -> usize {
        if let Some(&pos) = self.symdef_bucket_idx.get(&rec.index()) {
            return pos;
        }
        let stem = solids::object_scope(rec);
        let def_id = crate::structure::symdef_product_id(&stem);
        let pos = self.symdef_buckets.len();
        self.symdef_buckets
            .push((stem, def_id, ScopeBucket::default()));
        self.symdef_bucket_idx.insert(rec.index(), pos);
        pos
    }

    fn visit_design_child(
        &mut self,
        idx: u32,
        z_elev: f64,
        owner_symdef: Option<u32>,
        depth: usize,
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        if depth > MAX_TREE_DEPTH {
            inc_usize(&mut self.stats.depth_capped, "depth_capped")?;
            return Ok(());
        }
        if !self.visited_records.insert(idx) {
            return Ok(());
        }
        let Some(rec) = self.tree.get(idx) else {
            return Ok(());
        };
        let rt = rec.rec_type();
        if rt == kind::END || rt == kind::VIEWPORT {
            return Ok(());
        }
        if rt == kind::SYMBOL_DEFINITION {
            let sym_owner = if self.format_version >= 195 {
                self.ensure_symdef_bucket(rec);
                Some(idx)
            } else {
                None
            };
            let next_depth = depth
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("tree depth overflow".into()))?;
            for child_idx in self.tree.children(idx) {
                self.visit_design_child(child_idx, 0.0, sym_owner, next_depth, ir)?;
            }
            return Ok(());
        }
        if rt == kind::GROUP {
            if self.is_skip_group(rec) {
                return Ok(());
            }
            let next_depth = depth
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("tree depth overflow".into()))?;
            for child_idx in self.tree.children(idx) {
                self.visit_design_child(child_idx, z_elev, owner_symdef, next_depth, ir)?;
            }
            return Ok(());
        }
        if rt == kind::DIMENSION {
            // Dimension helper geometry belongs to annotations, not model-space shapes.
            return Ok(());
        }
        if curves::is_shape_2d(rt) {
            self.emit_standalone_shape(rec, z_elev, ir)?;
            return Ok(());
        }
        let start_members = self.active_members.len();
        match rt {
            kind::EXTRUDE => {
                self.emit_extrude(rec, false)?;
            }
            kind::SWEEP => {
                self.emit_sweep(rec, false)?;
            }
            kind::MULTIPLE_EXTRUDE => {
                self.emit_multiple_extrude(rec, false)?;
            }
            kind::CSG_SOLID => {
                self.emit_csg_solid(rec, depth)?;
            }
            KIND_ROOF => {
                self.emit_native_step(rec, "vwx:roof", "roof")?;
            }
            KIND_ROOF_FACE => {
                self.emit_stored_or_native(rec, "vwx:roof_face", "roof_face")?;
            }
            kind::PLUG_IN_OBJECT => {
                if let Some(pio_kind) = self.pio_kind_of(idx) {
                    match pio_kind {
                        PioKind::TaperedExtrude => {
                            self.emit_stored_or_native(
                                rec,
                                "vwx:tapered_extrude",
                                "tapered_extrude",
                            )?;
                        }
                        PioKind::Slab => {
                            self.emit_stored_or_native(rec, "vwx:slab", "slab")?;
                        }
                    }
                }
            }
            _ => {}
        }
        if self.active_members.len() > start_members {
            let members = self.active_members.split_off(start_members);
            let result_bodies = self.bodies_by_rec.get(&idx).cloned().unwrap_or_default();
            let group = StepGroup {
                stem: solids::object_scope(rec),
                members,
                result_bodies,
            };
            if let Some(pos) =
                owner_symdef.and_then(|sym_idx| self.symdef_bucket_idx.get(&sym_idx).copied())
            {
                self.symdef_buckets[pos].2.step_groups.push(group);
            } else {
                self.root_bucket.step_groups.push(group);
            }
        }
        Ok(())
    }

    fn emit_standalone_shape(
        &mut self,
        rec: Record<'_>,
        z_elev: f64,
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        let shape = match curves::read_shape_2d(self.tree, rec, self.format_version, self.work) {
            Ok(Some(shape)) => shape,
            Ok(None) => return Ok(()),
            Err(ShapeError::BudgetExceeded) => {
                self.stats.budget_capped = true;
                return Ok(());
            }
            Err(_) => {
                inc_usize(&mut self.stats.damaged_shapes, "damaged_shapes")?;
                return Ok(());
            }
        };

        // Mark child polyline holes visited so they are not re-emitted separately.
        if rec.rec_type() == kind::POLYLINE {
            self.mark_polyline_holes_visited(rec.index(), 0);
        }

        self.count_shape_diagnostics(&shape)?;

        let key_stem = solids::object_scope(rec);
        let assoc = NonBlankString::new(key_stem.clone())
            .map(|object_id| SourceObjectAssociation::new(cadmpeg_ir::codec_id!("vwx"), object_id));
        let base_key =
            IdentityKey::try_new(&key_stem).unwrap_or_else(|_| cadmpeg_ir::identity_key!("o0"));

        let z = if z_elev.is_finite() { z_elev } else { 0.0 };
        self.ctx.charge_entities(1, "vwx.wire_body")?;

        if let Some(pt) = shape.point {
            let Some(pos) = FinitePoint3::new(Point3::new(pt[0], pt[1], z)) else {
                inc_usize(&mut self.stats.damaged_shapes, "damaged_shapes")?;
                return Ok(());
            };
            let point_id = PointId::compose(
                &cadmpeg_ir::identity_namespace!("vwx", "object", "point"),
                base_key.clone(),
            );
            let vertex_id = VertexId::compose(
                &cadmpeg_ir::identity_namespace!("vwx", "object", "vertex"),
                base_key.clone(),
            );
            ir.geometry
                .points
                .push(Point::new(point_id.clone(), pos, assoc));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex_id.clone(), point_id));
            let ids = wire_ids(&base_key);
            let body_id = ids.body.clone();
            if ir
                .geometry
                .push_wire_body(ids, Vec::new(), vec![vertex_id])
                .is_some()
            {
                self.owner_hints.push(SolidOwnerHint {
                    record_index: rec.index(),
                    target: OwnerHintTarget::Body(body_id),
                });
                inc_usize(&mut self.stats.wire_bodies, "wire_bodies")?;
            }
            return Ok(());
        }

        let mut edges = Vec::new();
        let mut seg_idx = 0_usize;
        let mut v_idx = 0_usize;
        let mut exact_vertices: HashMap<(u64, u64, u64), VertexId> = HashMap::new();
        for loop_shape in std::iter::once(&shape).chain(shape.holes.iter()) {
            let mut loop_first: Option<(FinitePoint3, VertexId)> = None;
            let mut prev_end: Option<(FinitePoint3, VertexId)> = None;
            for seg in &loop_shape.segments {
                let Some((inline, range, ends)) = seg.curve.to_inline_curve_3d(z) else {
                    continue;
                };
                let seg_key_text = format!("{key_stem}.s{seg_idx}");
                inc_usize(&mut seg_idx, "segment_index")?;
                let seg_key =
                    IdentityKey::try_new(&seg_key_text).unwrap_or_else(|_| base_key.clone());
                let curve_id = CurveId::compose(
                    &cadmpeg_ir::identity_namespace!("vwx", "object", "curve"),
                    seg_key.clone(),
                );
                let param_range = range.and_then(|r| ParameterInterval::new(r.endpoints()).ok());
                let Some(solved) = solved_from_inline(inline) else {
                    continue;
                };
                ir.geometry.curves.push(Curve {
                    parameter_range: range,
                    source_object: assoc.clone(),
                    ..Curve::new(curve_id.clone(), CurveGeometry::Solved(solved))
                });
                let (carrier, edge_ends) = if seg.curve.is_closed() {
                    (EdgeCarrier::Curve(curve_id), None)
                } else {
                    let (Some(interval), Some([p0, p1])) = (param_range, ends) else {
                        continue;
                    };
                    let start_v = intern_wire_vertex(
                        ir,
                        &base_key,
                        &mut v_idx,
                        &mut exact_vertices,
                        &[prev_end.as_ref(), loop_first.as_ref()],
                        p0,
                        assoc.as_ref(),
                    )?;
                    if loop_first.is_none() {
                        loop_first = Some((p0, start_v.clone()));
                    }
                    let end_v = intern_wire_vertex(
                        ir,
                        &base_key,
                        &mut v_idx,
                        &mut exact_vertices,
                        &[Some(&(p0, start_v.clone())), loop_first.as_ref()],
                        p1,
                        assoc.as_ref(),
                    )?;
                    prev_end = Some((p1, end_v.clone()));
                    (
                        EdgeCarrier::Bounded(curve_id, interval),
                        Some(EdgeEnds::new(start_v, end_v)),
                    )
                };
                let edge_id = EdgeId::compose(
                    &cadmpeg_ir::identity_namespace!("vwx", "object", "edge"),
                    seg_key,
                );
                ir.geometry.edges.push(Edge {
                    ends: edge_ends,
                    ..Edge::new(edge_id.clone(), carrier)
                });
                edges.push(edge_id);
            }
        }

        if edges.is_empty() {
            inc_usize(&mut self.stats.damaged_shapes, "damaged_shapes")?;
            return Ok(());
        }
        let ids = wire_ids(&base_key);
        let body_id = ids.body.clone();
        if ir.geometry.push_wire_body(ids, edges, Vec::new()).is_some() {
            self.owner_hints.push(SolidOwnerHint {
                record_index: rec.index(),
                target: OwnerHintTarget::Body(body_id),
            });
            inc_usize(&mut self.stats.wire_bodies, "wire_bodies")?;
        }
        Ok(())
    }

    fn emit_extrude(
        &mut self,
        rec: Record<'_>,
        is_hidden_operand: bool,
    ) -> Result<Option<FeatureId>, CodecError> {
        if !self.work.charge() {
            self.stats.budget_capped = true;
            return Ok(None);
        }
        let payload = rec.payload();
        if self.ab.checked_add(0xb8) != Some(payload.len()) {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        let (Some(frame_off), Some(bot_off), Some(top_off)) = (
            self.ab.checked_add(0x40),
            self.ab.checked_add(0xa4),
            self.ab.checked_add(0xac),
        ) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        let (Some((frame, mirrored)), Some([raw_bot]), Some([raw_top])) = (
            read_frame(payload, frame_off),
            View::finite_f64s_le_at::<1>(payload, bot_off),
            View::finite_f64s_le_at::<1>(payload, top_off),
        ) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        let (bot, top) = if mirrored {
            (-raw_bot, -raw_top)
        } else {
            (raw_bot, raw_top)
        };
        let (Some(start_limit), Some(end_limit)) = (limit_length(bot), limit_length(top)) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };

        let profiles = self.collect_child_shapes(rec.index())?;
        if profiles.is_empty() {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        let stem = solids::object_scope(rec);
        let sketch_id = self.push_sketch_feature(&stem, frame, &profiles)?;
        let has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());
        if !has_body && !is_hidden_operand {
            inc_usize(
                &mut self.stats.missing_extrude_bodies,
                "missing_extrude_bodies",
            )?;
        }
        let feat_id = self.push_feature(
            &stem,
            FeatureOperation::Extrude(Box::new(Extrude {
                direction: Some(ExtrudeDirection::ProfileNormal { reversed: None }),
                span: Some(Span::Between {
                    start: Box::new(start_limit),
                    end: Box::new(end_limit),
                }),
                ..Extrude::new(
                    OrderedSelection::one(
                        Anchor::Input,
                        Picked::new(PickTarget::Sketch(sketch_id)),
                    ),
                    new_solid_output(),
                )
            })),
        );
        self.record_body_names(&feat_id, rec.index());
        Ok(Some(feat_id))
    }

    fn emit_multiple_extrude(
        &mut self,
        rec: Record<'_>,
        is_hidden_operand: bool,
    ) -> Result<Option<FeatureId>, CodecError> {
        if !self.work.charge() {
            self.stats.budget_capped = true;
            return Ok(None);
        }
        let payload = rec.payload();
        if self.ab.checked_add(0xb8) != Some(payload.len()) {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        let (Some(frame_off), Some(bot_off), Some(top_off)) = (
            self.ab.checked_add(0x40),
            self.ab.checked_add(0xa4),
            self.ab.checked_add(0xac),
        ) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        let (Some((frame, mirrored)), Some([raw_bot]), Some([raw_top])) = (
            read_frame(payload, frame_off),
            View::finite_f64s_le_at::<1>(payload, bot_off),
            View::finite_f64s_le_at::<1>(payload, top_off),
        ) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        let (bot, top) = if mirrored {
            (-raw_bot, -raw_top)
        } else {
            (raw_bot, raw_top)
        };
        let profiles = self.collect_child_shapes(rec.index())?;
        if profiles.is_empty() {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        inc_usize(
            self.stats
                .unverified_steps
                .entry("multiple_extrude")
                .or_default(),
            "multiple_extrude",
        )?;
        if profiles.len() > 2 {
            inc_usize(
                self.stats
                    .unverified_steps
                    .entry("multiple_extrude_intermediate_spacing")
                    .or_default(),
                "multiple_extrude_intermediate_spacing",
            )?;
        }
        let stem = solids::object_scope(rec);
        let mut sections = Vec::new();
        let last_idx = if profiles.len() > 1 {
            profiles.len().abs_diff(1)
        } else {
            0
        };
        for (i, shape) in profiles.iter().enumerate() {
            let mut section_frame = frame.clone();
            let z_offset = if last_idx == 0 {
                bot
            } else {
                let (Ok(i_u32), Ok(last_u32)) = (u32::try_from(i), u32::try_from(last_idx)) else {
                    inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
                    return Ok(None);
                };
                bot + (top - bot) * f64::from(i_u32) / f64::from(last_u32)
            };
            if z_offset != 0.0 {
                let origin = frame.origin.get();
                let z_axis = frame.z_axis.as_raw();
                let Some(moved) = FinitePoint3::new(Point3::new(
                    origin.x + z_offset * z_axis.x,
                    origin.y + z_offset * z_axis.y,
                    origin.z + z_offset * z_axis.z,
                )) else {
                    inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
                    return Ok(None);
                };
                section_frame.origin = moved;
            }
            let s_id = self.push_sketch_feature(
                &format!("{stem}.p{i}"),
                section_frame,
                std::slice::from_ref(shape),
            )?;
            sections.push(Section::new(SectionForm::Profile(OrderedSelection::one(
                Anchor::Input,
                Picked::new(PickTarget::Sketch(s_id)),
            ))));
        }
        let has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());
        if !has_body && !is_hidden_operand {
            inc_usize(&mut self.stats.missing_mxtrd_bodies, "missing_mxtrd_bodies")?;
        }
        let feat_id = self.push_feature(
            &stem,
            FeatureOperation::Loft(Box::new(Loft {
                sections,
                ..Loft::new(
                    LoftShape {
                        ruled: Some(Dimension::Literal(true)),
                        ..LoftShape::new()
                    },
                    new_solid_output(),
                )
            })),
        );
        self.record_body_names(&feat_id, rec.index());
        Ok(Some(feat_id))
    }

    fn emit_sweep(
        &mut self,
        rec: Record<'_>,
        is_hidden_operand: bool,
    ) -> Result<Option<FeatureId>, CodecError> {
        if !self.work.charge() {
            self.stats.budget_capped = true;
            return Ok(None);
        }
        let payload = rec.payload();
        if self.ab.checked_add(0xd8) != Some(payload.len()) {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        let (Some(frame_off), Some(pitch_off), Some(step_off), Some(start_off), Some(arc_off)) = (
            self.ab.checked_add(0x40),
            self.ab.checked_add(0xb4),
            self.ab.checked_add(0xbc),
            self.ab.checked_add(0xc4),
            self.ab.checked_add(0xcc),
        ) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        let (Some((frame, mirrored)), Some(pitch), Some(step_deg), Some(start_deg), Some(arc_deg)) = (
            read_frame(payload, frame_off),
            View::finite_f64s_le_at::<1>(payload, pitch_off).map(|[v]| v),
            View::finite_f64s_le_at::<1>(payload, step_off).map(|[v]| v),
            View::finite_f64s_le_at::<1>(payload, start_off).map(|[v]| v),
            View::finite_f64s_le_at::<1>(payload, arc_off).map(|[v]| v),
        ) else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        if mirrored {
            inc_usize(
                self.stats
                    .unverified_steps
                    .entry("mirrored_sweep")
                    .or_default(),
                "mirrored_sweep",
            )?;
        }
        let profiles = self.collect_child_shapes(rec.index())?;
        if profiles.is_empty() {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        let axis_x = self
            .find_sweep_axis_x(rec.index(), &profiles)?
            .unwrap_or(0.0);
        let stem = solids::object_scope(rec);
        let has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());
        if !has_body && !is_hidden_operand {
            inc_usize(&mut self.stats.missing_sweep_bodies, "missing_sweep_bodies")?;
        }
        let sketch_id = self.push_sketch_feature(&stem, frame.clone(), &profiles)?;
        let axis_origin = FinitePoint3::new(Point3::new(
            frame.origin.get().x + axis_x * frame.x_axis.as_raw().x,
            frame.origin.get().y + axis_x * frame.x_axis.as_raw().y,
            frame.origin.get().z + axis_x * frame.x_axis.as_raw().z,
        ))
        .unwrap_or(frame.origin);
        let op = if pitch.abs() <= ZERO_PITCH_TOL {
            if start_deg.abs() > ZERO_START_ANGLE_DEG_TOL {
                inc_usize(
                    self.stats
                        .unverified_steps
                        .entry("revolve_nonzero_start")
                        .or_default(),
                    "revolve_nonzero_start",
                )?;
            }
            let raw_start = start_deg.to_radians();
            let raw_end = (start_deg + arc_deg).to_radians();
            let (start_rad, end_rad) = if raw_end < raw_start {
                (raw_end, raw_start)
            } else {
                (raw_start, raw_end)
            };
            FeatureOperation::Revolve(Box::new(Revolve {
                axis: Some(Construction::<kinds::Axis>::new(
                    Vec::new(),
                    Some(AxisValue {
                        origin: axis_origin,
                        direction: frame.y_axis,
                    }),
                )),
                span: Angle::new(start_rad)
                    .zip(Angle::new(end_rad))
                    .map(|(s, e)| Span::Between {
                        start: Box::new(Limit::Amount(Dimension::Literal(s))),
                        end: Box::new(Limit::Amount(Dimension::Literal(e))),
                    }),
                ..Revolve::new(
                    OrderedSelection::one(
                        Anchor::Input,
                        Picked::new(PickTarget::Sketch(sketch_id)),
                    ),
                    new_solid_output(),
                )
            }))
        } else {
            inc_usize(
                self.stats
                    .unverified_steps
                    .entry("helical_sweep")
                    .or_default(),
                "helical_sweep",
            )?;
            let turns = (arc_deg.abs() / 360.0).max(MIN_HELIX_TURNS);
            let law = PositiveLength::new(pitch.abs())
                .zip(PositiveReal::new(turns))
                .map(|(p, t)| HelixLaw::PitchTurns {
                    pitch: Some(Dimension::Literal(p)),
                    turns: Some(Dimension::Literal(t)),
                });
            let hand = if pitch * arc_deg >= 0.0 {
                Hand::Right
            } else {
                Hand::Left
            };
            let mut helix_frame = frame;
            helix_frame.origin = axis_origin;
            let mut native_options = NativeOptions::new();
            state_option(
                &mut native_options,
                cadmpeg_ir::codec_name!("vwx:start_deg"),
                NativeOption::text(start_deg.to_string()),
            );
            state_option(
                &mut native_options,
                cadmpeg_ir::codec_name!("vwx:step_deg"),
                NativeOption::text(step_deg.to_string()),
            );
            state_option(
                &mut native_options,
                cadmpeg_ir::codec_name!("vwx:arc_deg"),
                NativeOption::text(arc_deg.to_string()),
            );
            FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
                native_options,
                ..HelicalSweep::new(
                    HelicalSection::Profile(OrderedSelection::one(
                        Anchor::Input,
                        Picked::new(PickTarget::Sketch(sketch_id)),
                    )),
                    Helix {
                        hand: Some(Dimension::Literal(hand)),
                        ..Helix::new(
                            Construction::<kinds::Frame>::new(Vec::new(), Some(helix_frame)),
                            HelixShape::Helix { law, taper: None },
                        )
                    },
                    new_solid_output(),
                )
            }))
        };
        let feat_id = self.push_feature(&stem, op);
        self.record_body_names(&feat_id, rec.index());
        Ok(Some(feat_id))
    }

    fn emit_csg_solid(
        &mut self,
        rec: Record<'_>,
        depth: usize,
    ) -> Result<Option<FeatureId>, CodecError> {
        if depth > MAX_TREE_DEPTH {
            inc_usize(&mut self.stats.depth_capped, "depth_capped")?;
            return Ok(None);
        }
        if !self.work.charge() {
            self.stats.budget_capped = true;
            return Ok(None);
        }
        let payload = rec.payload();
        let (Some(min_len), Some(opcode_off)) =
            (self.ab.checked_add(0xf6), self.ab.checked_add(0xf1))
        else {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        };
        if payload.len() < min_len {
            inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
            return Ok(None);
        }
        let opcode = payload[opcode_off];
        let stem = solids::object_scope(rec);
        let parent_has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());

        // Emit operand children in record order so position 0 stays the target.
        let mut operand_picks = Vec::new();
        for child_idx in self.tree.children(rec.index()) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            match child.rec_type() {
                kind::EXTRUDE => {
                    if let Some(fid) = self.emit_extrude(child, parent_has_body)? {
                        operand_picks.push(Picked::new(PickTarget::FeatureResult(fid)));
                    } else {
                        inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                        operand_picks.push(picked_native(&format!(
                            "unreadable-extrude:{}",
                            child.index()
                        )));
                    }
                }
                kind::SWEEP => {
                    if let Some(fid) = self.emit_sweep(child, parent_has_body)? {
                        operand_picks.push(Picked::new(PickTarget::FeatureResult(fid)));
                    } else {
                        inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                        operand_picks.push(picked_native(&format!(
                            "unreadable-sweep:{}",
                            child.index()
                        )));
                    }
                }
                kind::MULTIPLE_EXTRUDE => {
                    if let Some(fid) = self.emit_multiple_extrude(child, parent_has_body)? {
                        operand_picks.push(Picked::new(PickTarget::FeatureResult(fid)));
                    } else {
                        inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                        operand_picks.push(picked_native(&format!(
                            "unreadable-multiple-extrude:{}",
                            child.index()
                        )));
                    }
                }
                kind::CSG_SOLID => {
                    let next_depth = depth
                        .checked_add(1)
                        .ok_or_else(|| CodecError::Malformed("CSG tree depth overflow".into()))?;
                    if let Some(fid) = self.emit_csg_solid(child, next_depth)? {
                        operand_picks.push(Picked::new(PickTarget::FeatureResult(fid)));
                    } else {
                        inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                        operand_picks
                            .push(picked_native(&format!("unreadable-csg:{}", child.index())));
                    }
                }
                kind::SOLID => {
                    inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                    operand_picks
                        .push(picked_native(&format!("primitive-solid:{}", child.index())));
                }
                kind::PLUG_IN_OBJECT => {
                    inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                    operand_picks.push(picked_native(&format!("plug-in-object:{}", child.index())));
                }
                kind::GROUP => {
                    inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                    operand_picks.push(picked_native(&format!("group:{}", child.index())));
                }
                kind::NURBS_SURFACE => {
                    inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                    operand_picks.push(picked_native(&format!("nurbs-surface:{}", child.index())));
                }
                _ => {}
            }
        }

        let op = match opcode {
            0x01..=0x03 => {
                let bool_op = match opcode {
                    0x01 => BooleanOp::Join,
                    0x02 => {
                        inc_usize(
                            self.stats
                                .unverified_steps
                                .entry("csg_intersect")
                                .or_default(),
                            "csg_intersect",
                        )?;
                        BooleanOp::Intersect
                    }
                    _ => BooleanOp::Cut,
                };
                if operand_picks.is_empty() {
                    inc_usize(
                        self.stats.native_csg_ops.entry(opcode).or_default(),
                        "native_csg_ops",
                    )?;
                    FeatureOperation::native(
                        CodecName::try_from(format!("vwx:csg_0x{opcode:02x}"))
                            .unwrap_or_else(|_| cadmpeg_ir::codec_name!("vwx:csg")),
                    )
                } else {
                    let target = Some(SetSelection::one(Anchor::Input, operand_picks[0].clone()));
                    let mut tools: Vec<Picked> = operand_picks[1..].to_vec();
                    if tools.is_empty() {
                        tools.push(picked_native(&format!("operand:{}", rec.index())));
                        inc_usize(&mut self.stats.partial_csg_operands, "partial_csg_operands")?;
                    }
                    let tool_sel = OrderedSelection {
                        at: Anchor::Input,
                        picks: Picks::Named(Members::new(tools).unwrap_or_else(|_| {
                            Members::one(picked_native(&format!("operand:{}", rec.index())))
                        })),
                        native: None,
                    };
                    FeatureOperation::Combine(Box::new(Combine {
                        target,
                        op: Some(bool_op),
                        ..Combine::new(tool_sel)
                    }))
                }
            }
            0x11 => {
                if self.ab.checked_add(0x140) == Some(payload.len()) {
                    inc_usize(
                        self.stats.unverified_steps.entry("csg_fillet").or_default(),
                        "csg_fillet",
                    )?;
                    let radius = self
                        .ab
                        .checked_add(0x126)
                        .and_then(|off| View::finite_f64s_le_at::<1>(payload, off))
                        .and_then(|[v]| PositiveLength::new(v));
                    let size = radius.map(|r| FilletSize::Radius(Dimension::Literal(r)));
                    let edges = OrderedSelection::one(
                        Anchor::Input,
                        operand_picks
                            .first()
                            .cloned()
                            .unwrap_or_else(|| picked_native("edges")),
                    );
                    FeatureOperation::Fillet(Box::new(Fillet {
                        sets: vec![FilletSet::Edges {
                            edges,
                            section: FilletSection {
                                size,
                                ..FilletSection::new()
                            },
                            spine: None,
                            hold: [None, None],
                        }],
                        ..Fillet::new(BlendControls::new())
                    }))
                } else {
                    inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
                    inc_usize(
                        self.stats.native_csg_ops.entry(0x11).or_default(),
                        "native_csg_ops",
                    )?;
                    FeatureOperation::native(cadmpeg_ir::codec_name!("vwx:csg_0x11"))
                }
            }
            0x13 => {
                let thick = if self.ab.checked_add(0x144) == Some(payload.len()) {
                    Some(
                        self.ab
                            .checked_add(0x126)
                            .and_then(|off| View::finite_f64s_le_at::<1>(payload, off))
                            .and_then(|[v]| PositiveLength::new(v)),
                    )
                } else if self.ab.checked_add(0x102) == Some(payload.len()) {
                    Some(None)
                } else {
                    None
                };
                if let Some(thick) = thick {
                    inc_usize(
                        self.stats.unverified_steps.entry("csg_shell").or_default(),
                        "csg_shell",
                    )?;
                    let bodies = operand_picks
                        .first()
                        .cloned()
                        .map(|p| SetSelection::one(Anchor::Input, p));
                    FeatureOperation::Shell(Box::new(ShellFeature {
                        bodies,
                        thickness: thick.map(|v| Thickness::OneSide {
                            value: Some(Dimension::Literal(v)),
                            side: None,
                        }),
                        ..ShellFeature::new(SetSelection::one(
                            Anchor::Input,
                            picked_native("removed-faces"),
                        ))
                    }))
                } else {
                    inc_usize(&mut self.stats.damaged_steps, "damaged_steps")?;
                    inc_usize(
                        self.stats.native_csg_ops.entry(0x13).or_default(),
                        "native_csg_ops",
                    )?;
                    FeatureOperation::native(cadmpeg_ir::codec_name!("vwx:csg_0x13"))
                }
            }
            0x1a => {
                let bodies = self.bodies_by_rec.get(&rec.index()).cloned();
                FeatureOperation::Stored {
                    bodies,
                    tessellations: Vec::new(),
                    origin: StoredOrigin::Base {},
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                }
            }
            other => {
                inc_usize(
                    self.stats.native_csg_ops.entry(other).or_default(),
                    "native_csg_ops",
                )?;
                FeatureOperation::native(
                    CodecName::try_from(format!("vwx:csg_0x{other:02x}"))
                        .unwrap_or_else(|_| cadmpeg_ir::codec_name!("vwx:csg")),
                )
            }
        };

        let feat_id = self.push_feature(&stem, op);
        self.record_body_names(&feat_id, rec.index());
        Ok(Some(feat_id))
    }

    fn emit_stored_or_native(
        &mut self,
        rec: Record<'_>,
        kind_tag: &str,
        stat_key: &'static str,
    ) -> Result<(), CodecError> {
        inc_usize(
            self.stats.unverified_steps.entry(stat_key).or_default(),
            "unverified_steps",
        )?;
        let stem = solids::object_scope(rec);
        let op = if let Some(body_ids) = self.bodies_by_rec.get(&rec.index()) {
            FeatureOperation::Stored {
                bodies: Some(body_ids.clone()),
                tessellations: Vec::new(),
                origin: StoredOrigin::Base {},
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }
        } else {
            FeatureOperation::native(
                CodecName::try_from(kind_tag.to_owned())
                    .unwrap_or_else(|_| cadmpeg_ir::codec_name!("vwx:step")),
            )
        };
        let feat_id = self.push_feature(&stem, op);
        self.record_body_names(&feat_id, rec.index());
        Ok(())
    }

    fn emit_native_step(
        &mut self,
        rec: Record<'_>,
        kind_tag: &str,
        stat_key: &'static str,
    ) -> Result<(), CodecError> {
        inc_usize(
            self.stats.unverified_steps.entry(stat_key).or_default(),
            "unverified_steps",
        )?;
        let stem = solids::object_scope(rec);
        let op = FeatureOperation::native(
            CodecName::try_from(kind_tag.to_owned())
                .unwrap_or_else(|_| cadmpeg_ir::codec_name!("vwx:step")),
        );
        self.push_feature(&stem, op);
        Ok(())
    }

    fn push_sketch_feature(
        &mut self,
        stem: &str,
        frame: FrameValue,
        shapes: &[Shape2d],
    ) -> Result<SketchId, CodecError> {
        let sk_key = IdentityKey::try_new(format!("{stem}.sketch"))
            .unwrap_or_else(|_| cadmpeg_ir::identity_key!("sketch"));
        let feat_id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "design", "feature"),
            sk_key.clone(),
        );
        let sketch_id = SketchId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "design", "sketch"),
            sk_key.clone(),
        );
        let mut ent_idx = 0_usize;
        for shape in shapes {
            if let Some(pt) = shape.point {
                if let Some(p) = FinitePoint2::new(Point2::new(pt[0], pt[1])) {
                    self.push_sketch_entity(&sketch_id, stem, &mut ent_idx, PlanarCurve::Point(p))?;
                }
                continue;
            }
            for loop_shape in std::iter::once(shape).chain(shape.holes.iter()) {
                for seg in &loop_shape.segments {
                    if let Some(curve) = seg.curve.to_planar_curve() {
                        self.push_sketch_entity(&sketch_id, stem, &mut ent_idx, curve)?;
                    }
                }
            }
        }
        self.sketches.push(Sketch::new(
            sketch_id.clone(),
            feat_id.clone(),
            SketchPlane::Placed(Box::new(Construction::<kinds::Frame>::new(
                Vec::new(),
                Some(frame),
            ))),
            SketchSolve::new(EvaluationStatus::Current),
        ));
        self.features.push(make_feature(
            feat_id.clone(),
            FeatureOperation::Sketch(sketch_id.clone()),
        ));
        self.active_members.push(Member::Feature(feat_id));
        inc_usize(&mut self.stats.sketches, "sketches")?;
        Ok(sketch_id)
    }

    fn push_sketch_entity(
        &mut self,
        sketch_id: &SketchId,
        stem: &str,
        ent_idx: &mut usize,
        curve: PlanarCurve,
    ) -> Result<(), CodecError> {
        self.ctx.charge_entities(1, "vwx.sketch_entity")?;
        let key = IdentityKey::try_new(format!("{stem}.e{}", *ent_idx))
            .unwrap_or_else(|_| cadmpeg_ir::identity_key!("e"));
        inc_usize(ent_idx, "sketch_entity_index")?;
        let id = SketchEntityId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "design", "sketch_entity"),
            key,
        );
        self.sketch_entities.push(SketchEntity::new(
            id,
            sketch_id.clone(),
            EntityDefinition::<Planar>::Free(curve),
        ));
        Ok(())
    }

    fn push_feature(&mut self, stem: &str, op: FeatureOperation) -> FeatureId {
        let key = IdentityKey::try_new(stem).unwrap_or_else(|_| cadmpeg_ir::identity_key!("f"));
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "design", "feature"),
            key,
        );
        self.features.push(make_feature(id.clone(), op));
        self.active_members.push(Member::Feature(id.clone()));
        id
    }

    fn record_body_names(&mut self, feat_id: &FeatureId, rec_index: u32) {
        let Some(bodies) = self.bodies_by_rec.get(&rec_index) else {
            return;
        };
        let multi = bodies.len() > 1;
        for (idx, id) in bodies.iter().enumerate() {
            let index = if multi { u32::try_from(idx).ok() } else { None };
            self.body_names
                .entry(EntityRef::Body(id.clone()))
                .or_insert_with(|| NameEntry {
                    name: Some(TopoName::made_body(feat_id.clone(), index)),
                    ..NameEntry::new()
                });
        }
    }

    fn install_scope_bucket(
        def_id: ProductDefinitionId,
        timeline_key: &str,
        bucket: ScopeBucket,
        ir: &mut CadIr,
        used_containers: &mut BTreeSet<String>,
        seen_current_bodies: &mut BTreeSet<BodyId>,
        seq: &mut usize,
    ) -> Result<bool, CodecError> {
        let mut roots = Vec::new();
        let mut current = Vec::new();
        let mut loose_members = bucket.members;

        for group in bucket.step_groups {
            let bodies: BTreeSet<BodyId> = group
                .result_bodies
                .into_iter()
                .filter(|id| seen_current_bodies.insert(id.clone()))
                .collect();
            if bodies.is_empty() {
                loose_members.extend(group.members);
                continue;
            }
            let mut key = format!("vwx:design:container#{}", group.stem);
            if !used_containers.insert(key.clone()) {
                inc_usize(seq, "container_seq")?;
                key = format!("vwx:design:container#{}-{seq}", group.stem);
                used_containers.insert(key.clone());
            }
            let container_id = ContainerId::mint(key)
                .map_err(|err| CodecError::malformed(format!("invalid timeline id: {err:?}")))?;
            ir.design.containers.push(Container::Ordered {
                id: container_id.clone(),
                name: None,
                kind: OrderedKind::Timeline,
                members: group.members,
                folders: Vec::new(),
                rollback: None,
                placement: None,
            });
            current.push(CurrentState {
                bodies: bodies.into_iter().collect(),
                ..CurrentState::new(
                    Position::After(Member::Container(container_id.clone())),
                    EvaluationStatus::Current,
                )
            });
            roots.push(container_id);
        }

        if !loose_members.is_empty() {
            let mut key = format!("vwx:design:container#{timeline_key}");
            if !used_containers.insert(key.clone()) {
                inc_usize(seq, "container_seq")?;
                key = format!("vwx:design:container#{timeline_key}-{seq}");
                used_containers.insert(key.clone());
            }
            let container_id = ContainerId::mint(key)
                .map_err(|err| CodecError::malformed(format!("invalid timeline id: {err:?}")))?;
            ir.design.containers.push(Container::Ordered {
                id: container_id.clone(),
                name: None,
                kind: OrderedKind::Timeline,
                members: loose_members,
                folders: Vec::new(),
                rollback: None,
                placement: None,
            });
            roots.push(container_id);
        }
        if roots.is_empty() {
            return Ok(false);
        }
        if let Some(scope) = ir.design.scopes.iter_mut().find(|s| s.definition == def_id) {
            scope.roots.extend(roots);
            scope.current.extend(current);
        } else {
            let mut scope = DesignScope::new(def_id);
            scope.roots.extend(roots);
            scope.current.extend(current);
            ir.design.scopes.push(scope);
        }
        Ok(true)
    }

    fn install_timeline(&mut self, ir: &mut CadIr) -> Result<(), CodecError> {
        let mut root_bucket = std::mem::take(&mut self.root_bucket);
        root_bucket.members.append(&mut self.active_members);
        let symdef_buckets = std::mem::take(&mut self.symdef_buckets);
        self.symdef_bucket_idx.clear();

        let mut used_containers = BTreeSet::new();
        let mut seen_current_bodies = BTreeSet::new();
        let mut seq = 0_usize;
        let mut installed_any = false;

        if !root_bucket.is_empty() {
            let def_id =
                if let Some(root) = ir.model.product_definitions.iter().find(|d| d.is_root()) {
                    root.id.clone()
                } else {
                    let root_id = crate::dialect::root_definition_id();
                    ir.model.product_definitions.push(ProductDefinition::root(
                        root_id.clone(),
                        ExternalDocument::default(),
                    ));
                    root_id
                };
            installed_any |= Self::install_scope_bucket(
                def_id,
                "timeline",
                root_bucket,
                ir,
                &mut used_containers,
                &mut seen_current_bodies,
                &mut seq,
            )?;
        }

        for (stem, def_id, bucket) in symdef_buckets {
            if bucket.is_empty() {
                continue;
            }
            let timeline_key = format!("{stem}.timeline");
            installed_any |= Self::install_scope_bucket(
                def_id,
                &timeline_key,
                bucket,
                ir,
                &mut used_containers,
                &mut seen_current_bodies,
                &mut seq,
            )?;
        }

        if !installed_any {
            return Ok(());
        }
        ir.design.features.append(&mut self.features);
        ir.design.sketches.append(&mut self.sketches);
        ir.design.sketch_entities.append(&mut self.sketch_entities);
        if !self.body_names.is_empty() {
            let mut names = std::mem::take(&mut ir.design.names).into_entries();
            for (entity, entry) in std::mem::take(&mut self.body_names) {
                names.entry(entity).or_insert(entry);
            }
            ir.design.names = NameTable::from(names);
        }
        Ok(())
    }

    fn collect_child_shapes(&mut self, parent_idx: u32) -> Result<Vec<Shape2d>, CodecError> {
        let mut out = Vec::new();
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if !curves::is_shape_2d(child.rec_type()) || child.rec_type() == kind::LOCUS {
                continue;
            }
            match curves::read_shape_2d(self.tree, child, self.format_version, self.work) {
                Ok(Some(shape)) => {
                    self.count_shape_diagnostics(&shape)?;
                    out.push(shape);
                }
                Ok(None) => {}
                Err(ShapeError::BudgetExceeded) => {
                    self.stats.budget_capped = true;
                    break;
                }
                Err(_) => {
                    inc_usize(&mut self.stats.damaged_shapes, "damaged_shapes")?;
                }
            }
        }
        Ok(out)
    }

    fn find_sweep_axis_x(
        &mut self,
        parent_idx: u32,
        profiles: &[Shape2d],
    ) -> Result<Option<f64>, CodecError> {
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::LOCUS {
                match curves::read_shape_2d(self.tree, child, self.format_version, self.work) {
                    Ok(Some(shape)) => {
                        if let Some(pt) = shape.point {
                            return Ok(Some(pt[0]));
                        }
                    }
                    Ok(None) => {}
                    Err(ShapeError::BudgetExceeded) => {
                        self.stats.budget_capped = true;
                        break;
                    }
                    Err(_) => {
                        inc_usize(&mut self.stats.damaged_shapes, "damaged_shapes")?;
                    }
                }
            }
        }
        let mut min_x = f64::INFINITY;
        for shape in profiles {
            for loop_shape in std::iter::once(shape).chain(shape.holes.iter()) {
                for seg in &loop_shape.segments {
                    min_x = min_x.min(solids::profile_brep::segment_x_range(seg.curve).0);
                }
            }
        }
        Ok(min_x.is_finite().then_some(min_x))
    }

    fn has_parasolid_body_child(&self, parent_idx: u32) -> bool {
        let tbl_abs = match self.format_version {
            195 | 199 => 0x4e,
            203 => 0x56,
            210..=232 => 0x60,
            _ => return false,
        };
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == KIND_BODY
                && solids::parasolid::has_section_19(child.raw_bytes(), tbl_abs)
            {
                return true;
            }
        }
        false
    }

    fn is_skip_group(&self, rec: Record<'_>) -> bool {
        let payload = rec.payload();
        if let Some(tag) = self
            .ab
            .checked_add(4)
            .and_then(|end| payload.get(self.ab..end))
        {
            if SKIP_GROUP_TAGS.iter().any(|t| t.as_slice() == tag) {
                return true;
            }
        }
        for child_idx in self.tree.children(rec.index()) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::USER_DATA && child.payload().len() >= 4 {
                let head = &child.payload()[..4];
                if SKIP_GROUP_TAGS.iter().any(|t| t.as_slice() == head) {
                    return true;
                }
            }
        }
        false
    }

    fn pio_kind_of(&self, pio_idx: u32) -> Option<PioKind> {
        for child_idx in self.tree.children(pio_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::RECORD {
                if let Some(fmt_ref) = View::u32_le_at(child.payload(), 0) {
                    if let Some(&k) = self.pio_formats.get(&fmt_ref) {
                        return Some(k);
                    }
                }
            }
        }
        None
    }

    fn mark_polyline_holes_visited(&mut self, idx: u32, depth: usize) {
        if depth > 4 {
            return;
        }
        let holes: Vec<u32> = self
            .tree
            .children(idx)
            .filter(|&c| {
                self.tree
                    .get(c)
                    .is_some_and(|r| r.rec_type() == kind::POLYLINE)
            })
            .collect();
        for h in holes {
            self.visited_records.insert(h);
            if let Some(next_depth) = depth.checked_add(1) {
                self.mark_polyline_holes_visited(h, next_depth);
            }
        }
    }

    fn count_shape_diagnostics(&mut self, shape: &Shape2d) -> Result<(), CodecError> {
        for loop_shape in std::iter::once(shape).chain(shape.holes.iter()) {
            let flags = loop_shape.unverified_flags;
            if (flags & curves::UNVERIFIED_POLY_FLAG_GT1) != 0 {
                inc_usize(
                    self.stats
                        .unverified_shapes
                        .entry("polygon_flag_gt1")
                        .or_default(),
                    "unverified_shapes",
                )?;
            }
            if (flags & curves::UNVERIFIED_PLINE_B1_OPEN) != 0 {
                inc_usize(
                    self.stats
                        .unverified_shapes
                        .entry("polyline_b1_open")
                        .or_default(),
                    "unverified_shapes",
                )?;
            }
            if (flags & curves::UNVERIFIED_PLINE_CNT2_LAST_VIS) != 0 {
                inc_usize(
                    self.stats
                        .unverified_shapes
                        .entry("polyline_two_vertex_vis")
                        .or_default(),
                    "unverified_shapes",
                )?;
            }
            if (flags & curves::UNVERIFIED_PLINE_FLAG_040) != 0 {
                inc_usize(
                    self.stats
                        .unverified_shapes
                        .entry("polyline_flag_0x40")
                        .or_default(),
                    "unverified_shapes",
                )?;
            }
            if (flags & curves::UNVERIFIED_ARC_NEG_SWEEP) != 0 {
                inc_usize(
                    self.stats
                        .unverified_shapes
                        .entry("arc_negative_sweep")
                        .or_default(),
                    "unverified_shapes",
                )?;
            }
            for seg in &loop_shape.segments {
                if !seg.visible {
                    inc_usize(&mut self.stats.hidden_sides, "hidden_sides")?;
                }
            }
        }
        Ok(())
    }

    fn count_constraint(&mut self, rec: Record<'_>) -> Result<(), CodecError> {
        let payload = rec.payload();
        if payload.len() != 0x28 {
            return inc_usize(&mut self.stats.constraints_other, "constraints_other");
        }
        match View::u16_le_at(payload, 2) {
            Some(1) => inc_usize(&mut self.stats.constraints_dim, "constraints_dim"),
            Some(14..=16) => inc_usize(&mut self.stats.constraints_join, "constraints_join"),
            _ => inc_usize(&mut self.stats.constraints_other, "constraints_other"),
        }
    }
}

fn wire_ids(key: &IdentityKey) -> WireBodyIds {
    WireBodyIds {
        body: BodyId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "object", "body"),
            key.clone(),
        ),
        region: RegionId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "object", "region"),
            key.clone(),
        ),
        shell: ShellId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "object", "shell"),
            key.clone(),
        ),
    }
}

fn solved_from_inline(inline: InlineCurve) -> Option<SolvedCurveGeometry> {
    match inline {
        InlineCurve::Line(c) => Some(SolvedCurveGeometry::Line(c)),
        InlineCurve::Circle(c) => Some(SolvedCurveGeometry::Circle(c)),
        InlineCurve::Ellipse(c) => Some(SolvedCurveGeometry::Ellipse(c)),
        InlineCurve::Nurbs(c) => Some(SolvedCurveGeometry::Nurbs(c)),
        _ => None,
    }
}

fn intern_wire_vertex(
    ir: &mut CadIr,
    base_key: &IdentityKey,
    v_idx: &mut usize,
    exact_vertices: &mut HashMap<(u64, u64, u64), VertexId>,
    candidates: &[Option<&(FinitePoint3, VertexId)>],
    pos: FinitePoint3,
    assoc: Option<&SourceObjectAssociation>,
) -> Result<VertexId, CodecError> {
    let p = pos.get();
    let canon = |v: f64| {
        if v == 0.0 {
            0.0_f64.to_bits()
        } else {
            v.to_bits()
        }
    };
    let bit_key = (canon(p.x), canon(p.y), canon(p.z));
    if let Some(existing) = exact_vertices.get(&bit_key) {
        return Ok(existing.clone());
    }
    for cand in candidates.iter().flatten() {
        let q = cand.0.get();
        if p.distance(q) <= WIRE_VERTEX_TOL {
            exact_vertices.insert(bit_key, cand.1.clone());
            return Ok(cand.1.clone());
        }
    }
    let idx = *v_idx;
    inc_usize(v_idx, "wire_vertex_index")?;
    let key = IdentityKey::try_new(format!("{}.v{idx}", base_key.as_str()))
        .unwrap_or_else(|_| base_key.clone());
    let point_id = PointId::compose(
        &cadmpeg_ir::identity_namespace!("vwx", "object", "point"),
        key.clone(),
    );
    let vertex_id = VertexId::compose(
        &cadmpeg_ir::identity_namespace!("vwx", "object", "vertex"),
        key,
    );
    ir.geometry
        .points
        .push(Point::new(point_id.clone(), pos, assoc.cloned()));
    ir.geometry
        .vertices
        .push(Vertex::new(vertex_id.clone(), point_id));
    exact_vertices.insert(bit_key, vertex_id.clone());
    Ok(vertex_id)
}

fn collect_pio_formats(tree: &RecordTree<'_>, tables: &DocumentTables) -> HashMap<u32, PioKind> {
    let mut out = HashMap::new();
    for rec in tree.iter() {
        if rec.rec_type() != kind::RECORD_FORMAT || rec.ref_num() == 0 {
            continue;
        }
        match tables.names.get(rec.ref_num()) {
            Some("Tapered Extrude") => {
                out.insert(rec.ref_num(), PioKind::TaperedExtrude);
            }
            Some("Slab") => {
                out.insert(rec.ref_num(), PioKind::Slab);
            }
            _ => {}
        }
    }
    out
}

fn read_frame(payload: &[u8], off: usize) -> Option<(FrameValue, bool)> {
    const ORTHO_MAX_DRIFT: f64 = 1e-2;
    let vals = View::finite_f64s_le_at::<12>(payload, off)?;
    let x_raw = Vector3::new(vals[0], vals[1], vals[2]);
    let y_raw = Vector3::new(vals[3], vals[4], vals[5]);
    let z_raw = Vector3::new(vals[6], vals[7], vals[8]);
    let origin = FinitePoint3::new(Point3::new(vals[9], vals[10], vals[11]))?;
    let x_unit = UnitVector3::normalized(x_raw)?;
    let z_unit = UnitVector3::normalized(z_raw)?;
    let y_unit = UnitVector3::normalized(y_raw)?;
    let xv = *x_unit.as_raw();
    let yv = *y_unit.as_raw();
    let zv = *z_unit.as_raw();
    if xv.dot(yv).abs() > ORTHO_MAX_DRIFT
        || yv.dot(zv).abs() > ORTHO_MAX_DRIFT
        || zv.dot(xv).abs() > ORTHO_MAX_DRIFT
    {
        return None;
    }
    let det = xv.cross(yv).dot(zv);
    let mirrored = det < 0.0;
    let z_rh = if mirrored { z_unit.negated() } else { z_unit };
    // Re-orthogonalize cleanly to meet strict IR frame orthogonality tolerances.
    let x_ortho = z_rh.perpendicular_direction(*x_unit.as_raw())?;
    let y_ortho = UnitVector3::normalized(z_rh.as_raw().cross(*x_ortho.as_raw()))?;
    Some((
        FrameValue {
            origin,
            x_axis: x_ortho,
            y_axis: y_ortho,
            z_axis: z_rh,
        },
        mirrored,
    ))
}

fn limit_length(val: f64) -> Option<Limit<Length>> {
    Length::new(val).map(|l| Limit::Amount(Dimension::Literal(l)))
}

fn new_solid_output() -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::NewBody),
        ..SolidOutput::new()
    }
}

fn picked_native(label: &str) -> Picked {
    let native =
        NonBlankString::new(label).map(|name| NativeName::text(cadmpeg_ir::codec_id!("vwx"), name));
    Picked {
        native,
        ..Picked::new(PickTarget::Native { within: None })
    }
}

fn make_feature(id: FeatureId, operation: FeatureOperation) -> Feature {
    Feature::new(id, FeatureDefinition::new(operation))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curves::Curve2d;
    use crate::records::RecordHeaderLayout;
    use crate::test_support::build_record;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn segment_x_range_computes_exact_extrema() {
        let min_x = |c: Curve2d| solids::profile_brep::segment_x_range(c).0;
        let rot = std::f64::consts::FRAC_PI_4;
        let e = Curve2d::Ellipse {
            center: [10.0, 0.0],
            major: [rot.cos(), rot.sin()],
            radii: [20.0, 4.0],
            range: None,
        };
        let expected_e = 10.0 - (20.0 * rot.cos()).hypot(4.0 * rot.sin());
        assert!((min_x(e) - expected_e).abs() < 1e-9);

        let e_part = Curve2d::Ellipse {
            center: [10.0, 0.0],
            major: [rot.cos(), rot.sin()],
            radii: [20.0, 4.0],
            range: Some([2.5, 3.6]),
        };
        let (ep_min, ep_max) = solids::profile_brep::segment_x_range(e_part);
        assert!((ep_min - expected_e).abs() < 1e-9);
        assert!(ep_max > ep_min);

        let arc = Curve2d::Arc {
            center: [10.0, 0.0],
            radius: 5.0,
            start_rad: 0.0,
            end_rad: std::f64::consts::FRAC_PI_2,
        };
        assert!((min_x(arc) - 10.0).abs() < 1e-9);

        let arc_cross_pi = Curve2d::Arc {
            center: [10.0, 0.0],
            radius: 5.0,
            start_rad: 2.0,
            end_rad: 4.0,
        };
        assert!((min_x(arc_cross_pi) - 5.0).abs() < 1e-9);

        let bez = Curve2d::QuadBezier {
            p0: [10.0, 0.0],
            p1: [-2.0, 5.0],
            p2: [10.0, 10.0],
        };
        assert!((min_x(bez) - 4.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_v186_and_truncated_type_114_in_has_parasolid_body_child() {
        let layout_v186 = RecordHeaderLayout::V182;
        let mut pay_v186 = vec![0_u8; 0x60];
        pay_v186[0x06..0x08].copy_from_slice(&19_u16.to_le_bytes());
        let mut bytes_186 = build_record(
            layout_v186,
            kind::EXTRUDE,
            1,
            0,
            0x1000,
            [1; 16],
            &[0; 0xf0],
        );
        bytes_186.extend_from_slice(&build_record(
            layout_v186,
            kind::BODY,
            0,
            0,
            0x2000,
            [0; 16],
            &pay_v186,
        ));
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes_186, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(1024);
        let tree = RecordTree::parse(&ctx, view, layout_v186, &work).unwrap();
        let dummy = ShapesDecoder {
            ctx: &ctx,
            tree: &tree,
            format_version: 186,
            work: &work,
            ab: 0x38,
            stats: ShapesStats::default(),
            active_members: Vec::new(),
            root_bucket: ScopeBucket::default(),
            symdef_buckets: Vec::new(),
            symdef_bucket_idx: HashMap::new(),
            features: Vec::new(),
            sketches: Vec::new(),
            sketch_entities: Vec::new(),
            bodies_by_rec: HashMap::new(),
            owner_hints: Vec::new(),
            body_names: BTreeMap::new(),
            pio_formats: HashMap::new(),
            visited_records: BTreeSet::new(),
        };
        assert!(!dummy.has_parasolid_body_child(0));
        ctx.finish_session().unwrap();

        // v210 record with total_size extending past EOF and stray 0x0013 must return false.
        let layout_v210 = RecordHeaderLayout::V200;
        let mut pay_trunc = vec![0_u8; 0x10 + 14 * 6];
        pay_trunc[0x0c..0x10].copy_from_slice(&9999_u32.to_le_bytes());
        pay_trunc[0x10..0x12].copy_from_slice(&19_u16.to_le_bytes());
        pay_trunc[0x12..0x16].copy_from_slice(&84_u32.to_le_bytes());
        let mut bytes_210 = build_record(
            layout_v210,
            kind::EXTRUDE,
            1,
            0,
            0x1000,
            [1; 16],
            &[0; 0xf4],
        );
        bytes_210.extend_from_slice(&build_record(
            layout_v210,
            kind::BODY,
            0,
            0,
            0x2000,
            [0; 16],
            &pay_trunc,
        ));
        let arena2 = DecodeArena::new();
        let (ctx2, view2) =
            DecodeContext::from_root_bytes(&bytes_210, &arena2, &DecodePolicy::default()).unwrap();
        let work2 = WorkBudget::new(1024);
        let tree2 = RecordTree::parse(&ctx2, view2, layout_v210, &work2).unwrap();
        let dummy2 = ShapesDecoder {
            ctx: &ctx2,
            tree: &tree2,
            format_version: 210,
            work: &work2,
            ab: 0x3c,
            stats: ShapesStats::default(),
            active_members: Vec::new(),
            root_bucket: ScopeBucket::default(),
            symdef_buckets: Vec::new(),
            symdef_bucket_idx: HashMap::new(),
            features: Vec::new(),
            sketches: Vec::new(),
            sketch_entities: Vec::new(),
            bodies_by_rec: HashMap::new(),
            owner_hints: Vec::new(),
            body_names: BTreeMap::new(),
            pio_formats: HashMap::new(),
            visited_records: BTreeSet::new(),
        };
        assert!(!dummy2.has_parasolid_body_child(0));
        ctx2.finish_session().unwrap();
    }

    #[test]
    fn csg_fillet_and_shell_bad_lengths_emit_native_and_step_damaged() {
        let layout = RecordHeaderLayout::V200;
        let ab_rel = 0x3c_usize;
        let make_csg = |opcode: u8, extra_len: usize| {
            let mut pay = vec![0_u8; ab_rel + extra_len];
            pay[ab_rel + 0xf1] = opcode;
            build_record(layout, kind::CSG_SOLID, 1, 0, 0x1000, [3; 16], &pay)
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&make_csg(0x11, 0x100));
        bytes.extend_from_slice(&make_csg(0x13, 0x104));
        bytes.extend_from_slice(&make_csg(0x13, 0x102));

        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(4096);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let mut decoder = ShapesDecoder {
            ctx: &ctx,
            tree: &tree,
            format_version: 210,
            work: &work,
            ab: ab_rel,
            stats: ShapesStats::default(),
            active_members: Vec::new(),
            root_bucket: ScopeBucket::default(),
            symdef_buckets: Vec::new(),
            symdef_bucket_idx: HashMap::new(),
            features: Vec::new(),
            sketches: Vec::new(),
            sketch_entities: Vec::new(),
            bodies_by_rec: HashMap::new(),
            owner_hints: Vec::new(),
            body_names: BTreeMap::new(),
            pio_formats: HashMap::new(),
            visited_records: BTreeSet::new(),
        };
        for i in 0..3 {
            let rec = tree.get(i).unwrap();
            let _ = decoder.emit_csg_solid(rec, 0).unwrap();
        }
        assert_eq!(decoder.features.len(), 3);
        assert!(matches!(
            decoder.features[0].definition.operation,
            FeatureOperation::Native { .. }
        ));
        assert!(matches!(
            decoder.features[1].definition.operation,
            FeatureOperation::Native { .. }
        ));
        assert!(matches!(
            decoder.features[2].definition.operation,
            FeatureOperation::Shell(_)
        ));
        assert_eq!(decoder.stats.damaged_steps, 2);
        let losses = decoder.stats.into_losses(false);
        assert!(losses.iter().any(|l| VwxLossCode::StepDamaged.matches(l)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn deep_group_tree_emits_body_scan_capped_loss() {
        let layout = RecordHeaderLayout::V200;
        let depth_count = MAX_TREE_DEPTH + 4;
        let mut bytes = Vec::new();
        for i in 0..depth_count {
            let parent = 0x1000_u64 + u64::try_from(i).unwrap();
            bytes.extend_from_slice(&build_record(
                layout,
                kind::GROUP,
                u32::try_from(i + 1).unwrap(),
                0,
                parent,
                [u8::try_from(i + 1).unwrap(); 16],
                &[0; 0x58],
            ));
        }
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(4096);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let mut decoder = ShapesDecoder {
            ctx: &ctx,
            tree: &tree,
            format_version: 210,
            work: &work,
            ab: 0x3c,
            stats: ShapesStats::default(),
            active_members: Vec::new(),
            root_bucket: ScopeBucket::default(),
            symdef_buckets: Vec::new(),
            symdef_bucket_idx: HashMap::new(),
            features: Vec::new(),
            sketches: Vec::new(),
            sketch_entities: Vec::new(),
            bodies_by_rec: HashMap::new(),
            owner_hints: Vec::new(),
            body_names: BTreeMap::new(),
            pio_formats: HashMap::new(),
            visited_records: BTreeSet::new(),
        };
        let mut ir = CadIr::empty();
        decoder
            .visit_design_child(0, 0.0, None, 0, &mut ir)
            .unwrap();
        assert!(decoder.stats.depth_capped > 0);
        let losses = decoder.stats.into_losses(false);
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::BodyScanCapped.matches(l)));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn legacy_v186_symbol_definition_preserves_wire_shapes_and_steps_on_root() {
        let layout = RecordHeaderLayout::V182;
        let ab_rel = 0x38_usize;
        let mut bytes = Vec::new();
        // Symbol definition at 0x2000 containing a standalone line and an extrude with rectangle.
        bytes.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL_DEFINITION,
            1,
            0,
            0x1000,
            [0; 16],
            &[],
        ));
        let mut line_pay = vec![0_u8; 0x3c];
        line_pay[0x18..0x20].copy_from_slice(&1.0_f64.to_le_bytes());
        line_pay[0x20..0x28].copy_from_slice(&2.0_f64.to_le_bytes());
        line_pay[0x28..0x30].copy_from_slice(&5.0_f64.to_le_bytes());
        line_pay[0x30..0x38].copy_from_slice(&6.0_f64.to_le_bytes());
        bytes.extend_from_slice(&build_record(
            layout,
            kind::LINE,
            2,
            0,
            0x2000,
            [0; 16],
            &line_pay,
        ));

        let mut ext_pay = vec![0_u8; ab_rel + 0xb8];
        let frame: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        for (i, v) in frame.iter().enumerate() {
            let off = ab_rel + 0x40 + i * 8;
            ext_pay[off..off + 8].copy_from_slice(&v.to_le_bytes());
        }
        ext_pay[ab_rel + 0xa4..ab_rel + 0xac].copy_from_slice(&0.0_f64.to_le_bytes());
        ext_pay[ab_rel + 0xac..ab_rel + 0xb4].copy_from_slice(&4.0_f64.to_le_bytes());
        bytes.extend_from_slice(&build_record(
            layout,
            kind::EXTRUDE,
            3,
            0,
            0x2000,
            [0; 16],
            &ext_pay,
        ));
        let mut rect_pay = vec![0_u8; ab_rel + 0x30];
        rect_pay[ab_rel..ab_rel + 8].copy_from_slice(&0.0_f64.to_le_bytes());
        rect_pay[ab_rel + 8..ab_rel + 16].copy_from_slice(&0.0_f64.to_le_bytes());
        rect_pay[ab_rel + 0x10..ab_rel + 0x18].copy_from_slice(&0.0_f64.to_le_bytes());
        rect_pay[ab_rel + 0x18..ab_rel + 0x20].copy_from_slice(&1.0_f64.to_le_bytes());
        rect_pay[ab_rel + 0x20..ab_rel + 0x28].copy_from_slice(&3.0_f64.to_le_bytes());
        rect_pay[ab_rel + 0x28..ab_rel + 0x30].copy_from_slice(&2.0_f64.to_le_bytes());
        bytes.extend_from_slice(&build_record(
            layout,
            kind::RECTANGLE,
            4,
            0,
            0x2100,
            [0; 16],
            &rect_pay,
        ));
        bytes.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            0x2100,
            [0; 16],
            &[0; 8],
        ));
        bytes.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            0x2000,
            [0; 16],
            &[0; 8],
        ));

        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(4096);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let tables = DocumentTables::default();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let outcome = decode_shapes_and_steps(
            &ShapesInputs {
                ctx: &ctx,
                tree: &tree,
                tables: &tables,
                solids_emitted: &[],
                format_version: 186,
                work: &work,
            },
            &mut ir,
            &mut losses,
        )
        .unwrap();
        assert_eq!(outcome.wire_bodies, 1);
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.design.features.len(), 2);
        assert_eq!(ir.design.sketches.len(), 1);
        assert_eq!(ir.design.scopes.len(), 1);
        assert_eq!(
            ir.design.scopes[0].definition,
            crate::dialect::root_definition_id()
        );
        crate::structure::ensure_root_body_ownership(&mut ir);
        let root_def = ir
            .model
            .product_definitions
            .iter()
            .find(|d| d.is_root())
            .unwrap();
        assert_eq!(root_def.bodies.len(), 1);
        ctx.finish_session().unwrap();
    }
}
