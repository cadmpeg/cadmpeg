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

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{kinds, AxisValue, Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::{CurrentState, EvaluationStatus};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, NameEntry, NameKind, NameTable, NativeName, TopoName,
};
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
    BodyForm, Boolean, BooleanOp, Hand, NativeOptions, SolidOutput, Thickness,
};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, SetSelection,
};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, InlineCurve, SolvedCurveGeometry};
use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, IdentityKey, PointId, RegionId, ShellId, VertexId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::products::{ExternalDocument, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::wire_body::WireBodyIds;
use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, ParameterInterval, Point, Vertex};
use cadmpeg_ir::units::{FinitePoint2, FinitePoint3, UnitVector3};
use cadmpeg_ir::{CadIr, SourceObjectAssociation};

use crate::curves::{self, body_offset_rel, Curve2d, Shape2d, ShapeError};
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

/// Record type for `Vectorworks` roof objects (`83`).
const KIND_ROOF: u8 = 83;
/// Record type for `Vectorworks` roof faces (`71`, aliased as `SLAB` in base).
const KIND_ROOF_FACE: u8 = kind::SLAB;
/// Record type for `Vectorworks` associative constraints / wall joins (`110`).
const KIND_CONSTRAINT: u8 = 110;
/// Record type for `Vectorworks` solid cache carrying embedded `Parasolid` streams.
const KIND_BODY: u8 = kind::BODY;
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
    damaged_steps: usize,
    symdef_steps_skipped: usize,
    missing_extrude_bodies: usize,
    missing_sweep_bodies: usize,
    missing_mxtrd_bodies: usize,
    unverified_steps: BTreeMap<&'static str, usize>,
    native_csg_ops: BTreeMap<u8, usize>,
    constraints_dim: usize,
    constraints_join: usize,
    constraints_other: usize,
    partial_csg_operands: usize,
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
        if self.symdef_steps_skipped > 0 {
            losses.push(VwxLossCode::StepUnverified.note(format!(
                "{} modelling step(s) inside symbol definitions skipped rather than placed on the document timeline",
                self.symdef_steps_skipped
            )));
        }
        if emit_missing_body
            && self.missing_extrude_bodies + self.missing_sweep_bodies + self.missing_mxtrd_bodies
                > 0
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
        if self.constraints_dim + self.constraints_join + self.constraints_other > 0 {
            losses.push(VwxLossCode::ConstraintUnread.note(format!(
                "associative link records not transferred: {} endpoint-dim, {} wall-join, {} other",
                self.constraints_dim, self.constraints_join, self.constraints_other
            )));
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
        members: Vec::new(),
        step_groups: Vec::new(),
        features: Vec::new(),
        sketches: Vec::new(),
        sketch_entities: Vec::new(),
        bodies_by_rec,
        owner_hints: Vec::new(),
        body_names: BTreeMap::new(),
        pio_formats: collect_pio_formats(tree, format_version),
        visited_records: BTreeSet::new(),
    };

    // Walk design layers in layer order.
    for layer in &tables.layers {
        if layer.kind != LayerKind::Design || layer.is_private {
            continue;
        }
        for child_idx in tree.children(layer.record_index) {
            decoder.visit_design_child(child_idx, layer.elevation_mm, false, 0, ir)?;
        }
    }

    // Walk symbol definitions once in definition-local space (Z = 0.0).
    for rec in tree.iter() {
        if rec.rec_type() == kind::SYMBOL_DEFINITION {
            for child_idx in tree.children(rec.index()) {
                decoder.visit_design_child(child_idx, 0.0, true, 0, ir)?;
            }
        }
    }

    // Inventory associative constraint / wall-join records (type 110).
    for rec in tree.iter() {
        if rec.rec_type() == KIND_CONSTRAINT {
            decoder.count_constraint(rec);
        }
    }

    let wire_bodies = decoder.stats.wire_bodies;
    let sketches = decoder.stats.sketches;
    if !decoder.features.is_empty() {
        decoder.install_timeline(ir);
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

/// Populates the root design scope's `unproduced` body set after `structure`
/// has finished assigning every body to its owning product definition.
pub(crate) fn reconcile_scope_bodies(ir: &mut CadIr) {
    if ir.design.scopes.is_empty() {
        return;
    }
    let valid_bodies: BTreeSet<BodyId> = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
    let scope_def = ir.design.scopes[0].definition.clone();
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
    let mut seen = BTreeSet::new();
    for state in &mut ir.design.scopes[0].current {
        state.bodies.retain(|b| {
            valid_bodies.contains(b) && owned_in_span.contains(b) && seen.insert(b.clone())
        });
    }
    ir.design.scopes[0]
        .current
        .retain(|state| !state.bodies.is_empty());
    let unproduced = ir.unproduced_bodies(&ir.design.scopes[0]);
    ir.design.scopes[0].unproduced = unproduced;
}

struct ShapesDecoder<'a, 'b, 'c> {
    ctx: &'a DecodeContext<'c>,
    tree: &'a RecordTree<'b>,
    format_version: u32,
    work: &'a WorkBudget,
    ab: usize,
    stats: ShapesStats,
    members: Vec<Member>,
    step_groups: Vec<StepGroup>,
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
    fn visit_design_child(
        &mut self,
        idx: u32,
        z_elev: f64,
        in_symdef: bool,
        depth: usize,
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        if depth > MAX_TREE_DEPTH || !self.visited_records.insert(idx) {
            return Ok(());
        }
        let Some(rec) = self.tree.get(idx) else {
            return Ok(());
        };
        let rt = rec.rec_type();
        if rt == kind::END || rt == kind::VIEWPORT {
            return Ok(());
        }
        if rt == kind::GROUP {
            if self.is_skip_group(rec) {
                return Ok(());
            }
            for child_idx in self.tree.children(idx) {
                self.visit_design_child(child_idx, z_elev, in_symdef, depth + 1, ir)?;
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
        if in_symdef
            && matches!(
                rt,
                kind::EXTRUDE
                    | kind::SWEEP
                    | kind::MULTIPLE_EXTRUDE
                    | kind::CSG_SOLID
                    | KIND_ROOF
                    | KIND_ROOF_FACE
            )
        {
            // Keep symbol-definition modelling steps off the root document timeline.
            self.stats.symdef_steps_skipped += 1;
            return Ok(());
        }
        if in_symdef && rt == kind::PLUG_IN_OBJECT && self.pio_kind_of(idx).is_some() {
            self.stats.symdef_steps_skipped += 1;
            return Ok(());
        }
        let start_members = self.members.len();
        match rt {
            kind::EXTRUDE => {
                self.emit_extrude(rec, depth, false)?;
            }
            kind::SWEEP => {
                self.emit_sweep(rec, depth, false)?;
            }
            kind::MULTIPLE_EXTRUDE => {
                self.emit_multiple_extrude(rec, depth, false)?;
            }
            kind::CSG_SOLID => {
                self.emit_csg_solid(rec, depth)?;
            }
            KIND_ROOF => {
                self.emit_native_step(rec, "vwx:roof", "roof");
            }
            KIND_ROOF_FACE => {
                self.emit_stored_or_native(rec, "vwx:roof_face", "roof_face");
            }
            kind::PLUG_IN_OBJECT => {
                if let Some(pio_kind) = self.pio_kind_of(idx) {
                    match pio_kind {
                        PioKind::TaperedExtrude => {
                            self.emit_stored_or_native(
                                rec,
                                "vwx:tapered_extrude",
                                "tapered_extrude",
                            );
                        }
                        PioKind::Slab => {
                            self.emit_stored_or_native(rec, "vwx:slab", "slab");
                        }
                    }
                }
            }
            _ => {}
        }
        if self.members.len() > start_members {
            let members = self.members.split_off(start_members);
            let result_bodies = self.bodies_by_rec.get(&idx).cloned().unwrap_or_default();
            self.step_groups.push(StepGroup {
                stem: solids::object_scope(rec),
                members,
                result_bodies,
            });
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
            Err(ShapeError::BudgetExceeded) => return Ok(()),
            Err(_) => {
                self.stats.damaged_shapes += 1;
                return Ok(());
            }
        };

        // Mark child polyline holes visited so they are not re-emitted separately.
        if rec.rec_type() == kind::POLYLINE {
            self.mark_polyline_holes_visited(rec.index(), 0);
        }

        // Track hidden polyline sides and <3-group shape categories.
        self.count_shape_diagnostics(rec.rec_type(), &shape);

        let key_stem = solids::object_scope(rec);
        let assoc =
            NonBlankString::new(key_stem.clone()).map(|object_id| SourceObjectAssociation {
                format: cadmpeg_ir::codec_id!("vwx"),
                geometry_role: None,
                object_id,
                instance_path: Vec::new(),
            });
        let base_key =
            IdentityKey::try_new(&key_stem).unwrap_or_else(|_| cadmpeg_ir::identity_key!("o0"));

        let z = if z_elev.is_finite() { z_elev } else { 0.0 };
        self.ctx.charge_entities(1, "vwx.wire_body")?;

        if let Some(pt) = shape.point {
            let Some(pos) = FinitePoint3::new(Point3::new(pt[0], pt[1], z)) else {
                self.stats.damaged_shapes += 1;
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
            ir.geometry.vertices.push(Vertex {
                id: vertex_id.clone(),
                point: point_id,
                tolerance: None,
            });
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
                self.stats.wire_bodies += 1;
            }
            return Ok(());
        }

        let mut edges = Vec::new();
        let mut seg_idx = 0_usize;
        for loop_shape in std::iter::once(&shape).chain(shape.holes.iter()) {
            for seg in &loop_shape.segments {
                let Some((inline, range, ends)) = seg.curve.to_inline_curve_3d(z) else {
                    continue;
                };
                let seg_key_text = format!("{key_stem}.s{seg_idx}");
                seg_idx += 1;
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
                    id: curve_id.clone(),
                    geometry: CurveGeometry::Solved(solved),
                    parameter_range: range,
                    source_object: assoc.clone(),
                });
                let (carrier, edge_ends) = if seg.curve.is_closed() {
                    (EdgeCarrier::Curve(curve_id), None)
                } else {
                    let (Some(interval), Some([p0, p1])) = (param_range, ends) else {
                        continue;
                    };
                    let start_v = push_vertex(ir, &seg_key, ".start", p0, assoc.as_ref());
                    let end_v = push_vertex(ir, &seg_key, ".end", p1, assoc.as_ref());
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
                    id: edge_id.clone(),
                    carrier,
                    ends: edge_ends,
                    tolerance: None,
                });
                edges.push(edge_id);
            }
        }

        if edges.is_empty() {
            self.stats.damaged_shapes += 1;
            return Ok(());
        }
        let ids = wire_ids(&base_key);
        let body_id = ids.body.clone();
        if ir.geometry.push_wire_body(ids, edges, Vec::new()).is_some() {
            self.owner_hints.push(SolidOwnerHint {
                record_index: rec.index(),
                target: OwnerHintTarget::Body(body_id),
            });
            self.stats.wire_bodies += 1;
        }
        Ok(())
    }

    fn emit_extrude(
        &mut self,
        rec: Record<'_>,
        _depth: usize,
        is_hidden_operand: bool,
    ) -> Result<Option<FeatureId>, CodecError> {
        let payload = rec.payload();
        if payload.len() != self.ab + 0xb8 || !self.work.charge() {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        let (Some((frame, mirrored)), Some([raw_bot]), Some([raw_top])) = (
            read_frame(payload, self.ab + 0x40),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xa4),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xac),
        ) else {
            self.stats.damaged_steps += 1;
            return Ok(None);
        };
        let (bot, top) = if mirrored {
            (-raw_bot, -raw_top)
        } else {
            (raw_bot, raw_top)
        };

        let profiles = self.collect_child_shapes(rec.index());
        if profiles.is_empty() {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        let stem = solids::object_scope(rec);
        let sketch_id = self.push_sketch_feature(&stem, frame, &profiles)?;
        let has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());
        if !has_body && !is_hidden_operand {
            self.stats.missing_extrude_bodies += 1;
        }
        let feat_id = self.push_feature(
            &stem,
            FeatureOperation::Extrude(Box::new(Extrude {
                profile: OrderedSelection::one(
                    Anchor::Input,
                    picked(PickTarget::Sketch(sketch_id)),
                ),
                loops: None,
                direction: Some(ExtrudeDirection::ProfileNormal { reversed: None }),
                origin: None,
                span: Some(Span::Between {
                    start: Box::new(limit_length(bot)),
                    end: Box::new(limit_length(top)),
                }),
                draft: None,
                fit: None,
                outside: None,
                sheet_cut: None,
                output: new_solid_output(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
        );
        self.record_body_names(&feat_id, rec.index());
        Ok(Some(feat_id))
    }

    fn emit_multiple_extrude(
        &mut self,
        rec: Record<'_>,
        _depth: usize,
        is_hidden_operand: bool,
    ) -> Result<Option<FeatureId>, CodecError> {
        let payload = rec.payload();
        if payload.len() != self.ab + 0xb8 || !self.work.charge() {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        let (Some((frame, mirrored)), Some([raw_bot]), Some([raw_top])) = (
            read_frame(payload, self.ab + 0x40),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xa4),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xac),
        ) else {
            self.stats.damaged_steps += 1;
            return Ok(None);
        };
        let (bot, top) = if mirrored {
            (-raw_bot, -raw_top)
        } else {
            (raw_bot, raw_top)
        };
        let profiles = self.collect_child_shapes(rec.index());
        if profiles.is_empty() {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        *self
            .stats
            .unverified_steps
            .entry("multiple_extrude")
            .or_default() += 1;
        let stem = solids::object_scope(rec);
        let mut sections = Vec::new();
        for (i, shape) in profiles.iter().enumerate() {
            let mut section_frame = frame.clone();
            if i + 1 == profiles.len() && profiles.len() > 1 {
                let origin = frame.origin.get();
                let z_axis = frame.z_axis.as_raw();
                let dz = top - bot;
                if let Some(moved) = FinitePoint3::new(Point3::new(
                    origin.x + dz * z_axis.x,
                    origin.y + dz * z_axis.y,
                    origin.z + dz * z_axis.z,
                )) {
                    section_frame.origin = moved;
                }
            }
            let s_id = self.push_sketch_feature(
                &format!("{stem}.p{i}"),
                section_frame,
                std::slice::from_ref(shape),
            )?;
            sections.push(Section {
                form: SectionForm::Profile(OrderedSelection::one(
                    Anchor::Input,
                    picked(PickTarget::Sketch(s_id)),
                )),
                flip: None,
                seam: None,
                condition: None,
                trim_support: None,
                spine_point: None,
            });
        }
        let has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());
        if !has_body && !is_hidden_operand {
            self.stats.missing_mxtrd_bodies += 1;
        }
        let feat_id = self.push_feature(
            &stem,
            FeatureOperation::Loft(Box::new(Loft {
                start: None,
                sections,
                end: None,
                cross: Vec::new(),
                spine: None,
                guides: Vec::new(),
                correspondence: None,
                shape: LoftShape {
                    style: None,
                    max_degree: None,
                    rebuild: None,
                    ruled: Some(Dimension::Literal(true)),
                    closed: None,
                    relimit: None,
                    merge_tangent_faces: None,
                    smoothing: None,
                    section_law: None,
                },
                output: new_solid_output(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
        );
        self.record_body_names(&feat_id, rec.index());
        Ok(Some(feat_id))
    }

    fn emit_sweep(
        &mut self,
        rec: Record<'_>,
        _depth: usize,
        is_hidden_operand: bool,
    ) -> Result<Option<FeatureId>, CodecError> {
        let payload = rec.payload();
        if payload.len() != self.ab + 0xd8 || !self.work.charge() {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        let (Some((frame, mirrored)), Some([pitch]), Some([start_deg]), Some([arc_deg])) = (
            read_frame(payload, self.ab + 0x40),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xb4),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xc4),
            View::finite_f64s_le_at::<1>(payload, self.ab + 0xcc),
        ) else {
            self.stats.damaged_steps += 1;
            return Ok(None);
        };
        if mirrored {
            self.stats.partial_csg_operands += 1;
        }
        let profiles = self.collect_child_shapes(rec.index());
        if profiles.is_empty() {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        let axis_x = self
            .find_sweep_axis_x(rec.index(), &profiles)
            .unwrap_or(0.0);
        let stem = solids::object_scope(rec);
        let has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());
        if !has_body && !is_hidden_operand {
            self.stats.missing_sweep_bodies += 1;
        }
        let sketch_id = self.push_sketch_feature(&stem, frame.clone(), &profiles)?;
        let axis_origin = FinitePoint3::new(Point3::new(
            frame.origin.get().x + axis_x * frame.x_axis.as_raw().x,
            frame.origin.get().y + axis_x * frame.x_axis.as_raw().y,
            frame.origin.get().z + axis_x * frame.x_axis.as_raw().z,
        ))
        .unwrap_or(frame.origin);
        let op = if pitch.abs() <= ZERO_PITCH_TOL {
            let start_rad = start_deg.to_radians();
            let end_rad = (start_deg + arc_deg).to_radians();
            FeatureOperation::Revolve(Box::new(Revolve {
                profile: OrderedSelection::one(
                    Anchor::Input,
                    picked(PickTarget::Sketch(sketch_id)),
                ),
                loops: None,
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
                fit: None,
                output: new_solid_output(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        } else {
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
            FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
                section: HelicalSection::Profile(OrderedSelection::one(
                    Anchor::Input,
                    picked(PickTarget::Sketch(sketch_id)),
                )),
                helix: Helix {
                    placement: Construction::<kinds::Frame>::new(Vec::new(), Some(frame)),
                    start: None,
                    shape: HelixShape::Helix { law, taper: None },
                    hand: Some(Dimension::Literal(hand)),
                },
                output: new_solid_output(),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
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
        if depth > MAX_TREE_DEPTH || !self.work.charge() {
            return Ok(None);
        }
        let payload = rec.payload();
        if payload.len() < self.ab + 0xf6 {
            self.stats.damaged_steps += 1;
            return Ok(None);
        }
        let opcode = payload[self.ab + 0xf1];
        let stem = solids::object_scope(rec);
        let parent_has_body = self.bodies_by_rec.contains_key(&rec.index())
            || self.has_parasolid_body_child(rec.index());

        // Emit operand children first so they precede this CSG feature in tree order.
        let mut operand_features = Vec::new();
        for child_idx in self.tree.children(rec.index()) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            match child.rec_type() {
                kind::EXTRUDE => {
                    if let Some(fid) = self.emit_extrude(child, depth + 1, parent_has_body)? {
                        operand_features.push(fid);
                    }
                }
                kind::SWEEP => {
                    if let Some(fid) = self.emit_sweep(child, depth + 1, parent_has_body)? {
                        operand_features.push(fid);
                    }
                }
                kind::MULTIPLE_EXTRUDE => {
                    if let Some(fid) =
                        self.emit_multiple_extrude(child, depth + 1, parent_has_body)?
                    {
                        operand_features.push(fid);
                    }
                }
                kind::CSG_SOLID => {
                    if let Some(fid) = self.emit_csg_solid(child, depth + 1)? {
                        operand_features.push(fid);
                    }
                }
                kind::SOLID => {
                    self.stats.partial_csg_operands += 1;
                }
                _ => {}
            }
        }

        let op = match opcode {
            0x01..=0x03 => {
                let bool_op = match opcode {
                    0x01 => BooleanOp::Join,
                    0x02 => {
                        *self
                            .stats
                            .unverified_steps
                            .entry("csg_intersect")
                            .or_default() += 1;
                        BooleanOp::Intersect
                    }
                    _ => BooleanOp::Cut,
                };
                if operand_features.is_empty() {
                    *self.stats.native_csg_ops.entry(opcode).or_default() += 1;
                    FeatureOperation::native(
                        CodecName::try_from(format!("vwx:csg_0x{opcode:02x}"))
                            .unwrap_or_else(|_| cadmpeg_ir::codec_name!("vwx:csg")),
                    )
                } else {
                    let target = Some(SetSelection::one(
                        Anchor::Input,
                        picked(PickTarget::FeatureResult(operand_features[0].clone())),
                    ));
                    let mut tools: Vec<Picked> = operand_features[1..]
                        .iter()
                        .map(|fid| picked(PickTarget::FeatureResult(fid.clone())))
                        .collect();
                    if tools.is_empty() {
                        tools.push(picked_native("operand"));
                        self.stats.partial_csg_operands += 1;
                    }
                    let tool_sel = OrderedSelection {
                        at: Anchor::Input,
                        picks: Picks::Named(
                            Members::new(tools)
                                .unwrap_or_else(|_| Members::one(picked_native("operand"))),
                        ),
                        native: None,
                    };
                    FeatureOperation::Combine(Box::new(Combine {
                        target,
                        tools: tool_sel,
                        op: Some(bool_op),
                        tools_after: None,
                        new_component: None,
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                    }))
                }
            }
            0x11 => {
                *self.stats.unverified_steps.entry("csg_fillet").or_default() += 1;
                let radius = (payload.len() >= self.ab + 0x12e)
                    .then(|| View::finite_f64s_le_at::<1>(payload, self.ab + 0x126).map(|[v]| v))
                    .flatten()
                    .and_then(PositiveLength::new);
                let size = radius.map(|r| FilletSize::Radius(Dimension::Literal(r)));
                let edges = if let Some(fid) = operand_features.first() {
                    OrderedSelection::one(
                        Anchor::Input,
                        picked(PickTarget::FeatureResult(fid.clone())),
                    )
                } else {
                    OrderedSelection::one(Anchor::Input, picked_native("edges"))
                };
                FeatureOperation::Fillet(Box::new(Fillet {
                    sets: vec![FilletSet::Edges {
                        edges,
                        section: FilletSection {
                            size,
                            profile: None,
                            weight: None,
                        },
                        spine: None,
                        hold: [None, None],
                    }],
                    controls: BlendControls {
                        corner_style: None,
                        corners: Vec::new(),
                        limits: Vec::new(),
                        keep: None,
                        transitions: Vec::new(),
                        overflow: None,
                        keep_features: None,
                        round_corners: None,
                    },
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                }))
            }
            0x13 => {
                *self.stats.unverified_steps.entry("csg_shell").or_default() += 1;
                let thick = (payload.len() >= self.ab + 0x12e)
                    .then(|| View::finite_f64s_le_at::<1>(payload, self.ab + 0x126).map(|[v]| v))
                    .flatten()
                    .and_then(PositiveLength::new);
                let bodies = operand_features.first().map(|fid| {
                    SetSelection::one(
                        Anchor::Input,
                        picked(PickTarget::FeatureResult(fid.clone())),
                    )
                });
                FeatureOperation::Shell(Box::new(ShellFeature {
                    bodies,
                    removed: SetSelection::one(Anchor::Input, picked_native("removed-faces")),
                    thickness: thick.map(|v| Thickness::OneSide {
                        value: Some(Dimension::Literal(v)),
                        side: None,
                    }),
                    faces: Vec::new(),
                    join: None,
                    face_meeting: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                }))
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
                *self.stats.native_csg_ops.entry(other).or_default() += 1;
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

    fn emit_stored_or_native(&mut self, rec: Record<'_>, kind_tag: &str, stat_key: &'static str) {
        *self.stats.unverified_steps.entry(stat_key).or_default() += 1;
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
    }

    fn emit_native_step(&mut self, rec: Record<'_>, kind_tag: &str, stat_key: &'static str) {
        *self.stats.unverified_steps.entry(stat_key).or_default() += 1;
        let stem = solids::object_scope(rec);
        let op = FeatureOperation::native(
            CodecName::try_from(kind_tag.to_owned())
                .unwrap_or_else(|_| cadmpeg_ir::codec_name!("vwx:step")),
        );
        self.push_feature(&stem, op);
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
        self.sketches.push(Sketch {
            id: sketch_id.clone(),
            owner: feat_id.clone(),
            name: None,
            plane: SketchPlane::Placed(Box::new(Construction::<kinds::Frame>::new(
                Vec::new(),
                Some(frame),
            ))),
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            loops: Vec::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
        self.features.push(make_feature(
            feat_id.clone(),
            FeatureOperation::Sketch(sketch_id.clone()),
        ));
        self.members.push(Member::Feature(feat_id));
        self.stats.sketches += 1;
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
        *ent_idx += 1;
        let id = SketchEntityId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "design", "sketch_entity"),
            key,
        );
        self.sketch_entities.push(SketchEntity {
            id,
            sketch: sketch_id.clone(),
            definition: EntityDefinition::<Planar>::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        });
        Ok(())
    }

    fn push_feature(&mut self, stem: &str, op: FeatureOperation) -> FeatureId {
        let key = IdentityKey::try_new(stem).unwrap_or_else(|_| cadmpeg_ir::identity_key!("f"));
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "design", "feature"),
            key,
        );
        self.features.push(make_feature(id.clone(), op));
        self.members.push(Member::Feature(id.clone()));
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
                    name: Some(TopoName::Generated {
                        kind: NameKind::Body,
                        feature: feat_id.clone(),
                        role: Some(GenerationRole::Body),
                        generator: None,
                        index,
                    }),
                    native: None,
                });
        }
    }

    fn install_timeline(&mut self, ir: &mut CadIr) {
        let def_id = if let Some(root) = ir.model.product_definitions.iter().find(|d| d.is_root()) {
            root.id.clone()
        } else {
            let root_id = crate::decode::root_definition_id();
            ir.model.product_definitions.push(ProductDefinition::root(
                root_id.clone(),
                ExternalDocument::default(),
            ));
            root_id
        };
        let mut roots = Vec::new();
        let mut current = Vec::new();
        let mut loose_members = std::mem::take(&mut self.members);
        let mut used_containers = BTreeSet::new();
        let mut seen_current_bodies = BTreeSet::new();
        let mut seq = 0_usize;

        for group in std::mem::take(&mut self.step_groups) {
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
                seq += 1;
                key = format!("vwx:design:container#{}-{seq}", group.stem);
                used_containers.insert(key.clone());
            }
            let Ok(container_id) = ContainerId::mint(key) else {
                loose_members.extend(group.members);
                continue;
            };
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
                at: Position::After(Member::Container(container_id.clone())),
                bodies: bodies.into_iter().collect(),
                poses: BTreeMap::new(),
                status: EvaluationStatus::Current,
                native_ref: None,
            });
            roots.push(container_id);
        }

        if !loose_members.is_empty() {
            if let Ok(container_id) = ContainerId::mint("vwx:design:container#timeline") {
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
        }
        if roots.is_empty() {
            return;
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
        if let Some(scope) = ir.design.scopes.iter_mut().find(|s| s.definition == def_id) {
            scope.roots.extend(roots);
            scope.current.extend(current);
        } else {
            let mut scope = DesignScope::new(def_id);
            scope.roots.extend(roots);
            scope.current.extend(current);
            ir.design.scopes.push(scope);
        }
    }

    fn collect_child_shapes(&mut self, parent_idx: u32) -> Vec<Shape2d> {
        let mut out = Vec::new();
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if !curves::is_shape_2d(child.rec_type()) || child.rec_type() == kind::LOCUS {
                continue;
            }
            if let Ok(Some(shape)) =
                curves::read_shape_2d(self.tree, child, self.format_version, self.work)
            {
                self.count_shape_diagnostics(child.rec_type(), &shape);
                out.push(shape);
            }
        }
        out
    }

    fn find_sweep_axis_x(&self, parent_idx: u32, profiles: &[Shape2d]) -> Option<f64> {
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::LOCUS {
                if let Ok(Some(shape)) =
                    curves::read_shape_2d(self.tree, child, self.format_version, self.work)
                {
                    if let Some(pt) = shape.point {
                        return Some(pt[0]);
                    }
                }
            }
        }
        let mut min_x = f64::INFINITY;
        for shape in profiles {
            for seg in &shape.segments {
                match seg.curve {
                    Curve2d::Line { start, end } => {
                        min_x = min_x.min(start[0]).min(end[0]);
                    }
                    Curve2d::Circle { center, radius } | Curve2d::Arc { center, radius, .. } => {
                        min_x = min_x.min(center[0] - radius);
                    }
                    Curve2d::Ellipse { center, radii, .. } => {
                        min_x = min_x.min(center[0] - radii[0]);
                    }
                    Curve2d::QuadBezier { p0, p1, p2 } => {
                        min_x = min_x.min(p0[0]).min(p1[0]).min(p2[0]);
                    }
                }
            }
        }
        min_x.is_finite().then_some(min_x)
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
        if payload.len() >= self.ab + 4 {
            let tag = &payload[self.ab..self.ab + 4];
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
            self.mark_polyline_holes_visited(h, depth + 1);
        }
    }

    fn count_shape_diagnostics(&mut self, _rt: u8, shape: &Shape2d) {
        for loop_shape in std::iter::once(shape).chain(shape.holes.iter()) {
            for seg in &loop_shape.segments {
                if !seg.visible {
                    self.stats.hidden_sides += 1;
                }
            }
        }
    }

    fn count_constraint(&mut self, rec: Record<'_>) {
        let payload = rec.payload();
        if payload.len() != 0x28 {
            self.stats.constraints_other += 1;
            return;
        }
        match View::u16_le_at(payload, 2) {
            Some(1) => self.stats.constraints_dim += 1,
            Some(14..=16) => self.stats.constraints_join += 1,
            _ => self.stats.constraints_other += 1,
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

fn push_vertex(
    ir: &mut CadIr,
    seg_key: &IdentityKey,
    suffix: &str,
    pos: FinitePoint3,
    assoc: Option<&SourceObjectAssociation>,
) -> VertexId {
    let key = IdentityKey::try_new(format!("{}{}", seg_key.as_str(), suffix))
        .unwrap_or_else(|_| seg_key.clone());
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
    ir.geometry.vertices.push(Vertex {
        id: vertex_id.clone(),
        point: point_id,
        tolerance: None,
    });
    vertex_id
}

fn collect_pio_formats(tree: &RecordTree<'_>, _format_version: u32) -> HashMap<u32, PioKind> {
    const TAPERED_UTF16: &[u8] = b"T\x00a\x00p\x00e\x00r\x00e\x00d\x00";
    const SLAB_UTF16: &[u8] = b"S\x00l\x00a\x00b\x00";
    let mut out = HashMap::new();
    for rec in tree.iter() {
        if rec.rec_type() != kind::RECORD_FORMAT || rec.ref_num() == 0 {
            continue;
        }
        let payload = rec.payload();
        if memchr::memmem::find(payload, TAPERED_UTF16).is_some() {
            out.insert(rec.ref_num(), PioKind::TaperedExtrude);
        } else if memchr::memmem::find(payload, SLAB_UTF16).is_some() {
            out.insert(rec.ref_num(), PioKind::Slab);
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

fn limit_length(val: f64) -> Limit<Length> {
    Length::new(val).map_or(Limit::AtOrigin, |l| Limit::Amount(Dimension::Literal(l)))
}

fn new_solid_output() -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::NewBody),
    }
}

fn picked_native(label: &str) -> Picked {
    let native =
        NonBlankString::new(label).map(|name| NativeName::text(cadmpeg_ir::codec_id!("vwx"), name));
    Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

fn make_feature(id: FeatureId, operation: FeatureOperation) -> Feature {
    Feature {
        id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}
