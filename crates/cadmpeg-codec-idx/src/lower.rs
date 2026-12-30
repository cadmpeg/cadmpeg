// SPDX-License-Identifier: Apache-2.0
//! Lowering of parsed `ProSTEP` iViP EDMD / IDX items, placements, and 2D
//! profiles into neutral CADIR v11 geometry, topology, products, and
//! attributes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AttributeId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, OccurrenceId, PointId,
    ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::loss::IdxLossCode;
use crate::xml::{
    CurveRef, CurveSet2d, EdmdCurve, EdmdGeometricModel, EdmdItem, EdmdItemInstance,
    EdmdShapeElement, ItemKind, ParsedIdx, Point2Mm, PointRef,
};

// resource-cap: MAX_CURVE_NESTING = 1
const MAX_CURVE_NESTING: usize = 32;

// resource-cap: MAX_LOWERED_BODIES = 4
const MAX_LOWERED_BODIES: usize = 16_384;

const MIN_CURVE_LENGTH_MM: f64 = 1.0e-7;
const MIN_EXTRUSION_HEIGHT_MM: f64 = 1.0e-6;
const CONTOUR_CLOSE_TOL_MM: f64 = 1.0e-3;
const ARC_RADIUS_FIT_REL_TOL: f64 = 1.0e-4;
const CIRCLE_3PT_MIN_AREA: f64 = 1.0e-10;
const MIN_LOOP_AREA_MM2: f64 = 1.0e-10;

/// Summary counts produced while lowering a parsed IDX document into CADIR.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LowerSummary {
    pub(crate) solid_bodies: u64,
    pub(crate) wire_bodies: u64,
    pub(crate) cutout_shapes: u64,
    pub(crate) keepout_shapes: u64,
    pub(crate) occurrences: u64,
}

#[derive(Debug, Clone, Copy)]
enum Seg2d {
    Line {
        start: Point2Mm,
        end: Point2Mm,
    },
    Arc {
        center: Point2Mm,
        radius: f64,
        start: Point2Mm,
        end: Point2Mm,
        ccw: bool,
        sweep: f64,
    },
}

impl Seg2d {
    fn start(self) -> Point2Mm {
        match self {
            Self::Line { start, .. } | Self::Arc { start, .. } => start,
        }
    }

    fn end(self) -> Point2Mm {
        match self {
            Self::Line { end, .. } | Self::Arc { end, .. } => end,
        }
    }

    fn reversed(self) -> Self {
        match self {
            Self::Line { start, end } => Self::Line {
                start: end,
                end: start,
            },
            Self::Arc {
                center,
                radius,
                start,
                end,
                ccw,
                sweep,
            } => Self::Arc {
                center,
                radius,
                start: end,
                end: start,
                ccw: !ccw,
                sweep,
            },
        }
    }
}

#[derive(Debug, Clone)]
enum Contour2d {
    FullCircle { center: Point2Mm, radius: f64 },
    ClosedChain(Vec<Seg2d>),
    OpenChain(Vec<Seg2d>),
}

/// Lowers parsed IDX items, placements, and 2D profiles into `ir`.
pub(crate) fn lower_into_ir(
    parsed: &ParsedIdx,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> LowerSummary {
    let mut state = LowerState::new(parsed, ir, losses);
    state.lower_all();
    cadmpeg_ir::topology::radial_rings::link(&mut state.ir.geometry.coedges);
    state.summary
}

const FLAG_CUTOUT_LOSS: u8 = 1 << 0;
const FLAG_KEEPOUT_LOSS: u8 = 1 << 1;
const FLAG_ECAD_PROP_LOSS: u8 = 1 << 2;
const FLAG_BODY_CAP_LOSS: u8 = 1 << 3;

struct LowerState<'a> {
    parsed: &'a ParsedIdx,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    summary: LowerSummary,
    point_seq: usize,
    vertex_seq: usize,
    curve_seq: usize,
    edge_seq: usize,
    surface_seq: usize,
    coedge_seq: usize,
    loop_seq: usize,
    face_seq: usize,
    shell_seq: usize,
    region_seq: usize,
    body_seq: usize,
    occ_seq: usize,
    attr_seq: usize,
    emitted_flags: u8,
}

impl<'a> LowerState<'a> {
    fn new(parsed: &'a ParsedIdx, ir: &'a mut CadIr, losses: &'a mut Vec<LossNote>) -> Self {
        Self {
            parsed,
            ir,
            losses,
            summary: LowerSummary::default(),
            point_seq: 0,
            vertex_seq: 0,
            curve_seq: 0,
            edge_seq: 0,
            surface_seq: 0,
            coedge_seq: 0,
            loop_seq: 0,
            face_seq: 0,
            shell_seq: 0,
            region_seq: 0,
            body_seq: 0,
            occ_seq: 0,
            attr_seq: 0,
            emitted_flags: 0,
        }
    }

    fn emit_once(&mut self, flag: u8, note: impl FnOnce() -> LossNote) {
        if self.emitted_flags & flag == 0 {
            self.emitted_flags |= flag;
            self.losses.push(note());
        }
    }

    fn lower_all(&mut self) {
        if self.parsed.items.is_empty() {
            // Standalone curve sets without an enclosing EDMDItem are still lowered
            // under a synthetic root definition so geometry is not dropped.
            if self.parsed.models.is_empty() && self.parsed.shape_elements.is_empty() {
                return;
            }
            let Ok(root_id) = ProductDefinitionId::mint("idx:model:product-definition#root") else {
                return;
            };
            let mut root_def =
                ProductDefinition::root(root_id.clone(), ExternalDocument::default());
            root_def.kind = Some(ProductDefinitionKind::Part);
            root_def.units = Some(UnitSystem::new(self.parsed.effective_unit().symbol));

            let mut used_models = BTreeSet::new();
            for shape in self.parsed.shape_elements.values() {
                if let Some(ref mid) = shape.defining_shape_id {
                    used_models.insert(mid.clone());
                }
                self.lower_shape_element(shape, None, &mut root_def.bodies);
            }
            for (model_id, model) in &self.parsed.models {
                if !used_models.contains(model_id) {
                    self.lower_geometric_model(model, None, None, &mut root_def.bodies);
                }
            }
            if !root_def.bodies.is_empty() {
                self.ir.model.product_definitions.push(root_def);
            }
            return;
        }

        // Index items by XML id (first definition wins if duplicate IDs appear).
        let mut item_by_id: BTreeMap<&str, usize> = BTreeMap::new();
        for (idx, item) in self.parsed.items.iter().enumerate() {
            item_by_id.entry(item.id.as_str()).or_insert(idx);
        }

        // Determine which items are referenced as children by any ItemInstance.
        let mut referenced_children: BTreeSet<usize> = BTreeSet::new();
        for item in &self.parsed.items {
            for inst in self.resolve_item_instances(item) {
                if let Some(ref target_id) = inst.item_ref {
                    if let Some(&child_idx) = item_by_id.get(target_id.as_str()) {
                        referenced_children.insert(child_idx);
                    }
                }
            }
        }

        let top_level: Vec<usize> = (0..self.parsed.items.len())
            .filter(|idx| !referenced_children.contains(idx))
            .collect();

        // If exactly one unreferenced top-level item exists, promote it directly
        // to the CADIR root definition; otherwise synthesize a root assembly.
        let promoted_root_idx = if top_level.len() == 1 {
            Some(top_level[0])
        } else {
            None
        };

        let unit_system = UnitSystem::new(self.parsed.effective_unit().symbol);
        let mut def_ids: Vec<ProductDefinitionId> = Vec::with_capacity(self.parsed.items.len());
        let mut definitions: Vec<ProductDefinition> = Vec::with_capacity(self.parsed.items.len());

        for (idx, item) in self.parsed.items.iter().enumerate() {
            let Ok(def_id) =
                ProductDefinitionId::mint(format!("idx:model:product-definition#item-{idx}"))
            else {
                continue;
            };
            let storage = if promoted_root_idx == Some(idx) {
                Storage::File {
                    document: ExternalDocument::default(),
                    source: None,
                }
            } else {
                Storage::Embedded
            };
            let mut def = ProductDefinition::new(def_id.clone(), storage);
            def.kind = Some(match item.kind {
                ItemKind::Assembly => ProductDefinitionKind::Assembly,
                ItemKind::Single => ProductDefinitionKind::Part,
            });
            def.source_name = item.name.clone().or_else(|| Some(item.id.clone()));
            def.description.clone_from(&item.description);
            def.part_number = item
                .identifier
                .as_ref()
                .and_then(|ident| ident.number.clone())
                .or_else(|| item.package_name.clone());
            def.units = Some(unit_system.clone());
            def_ids.push(def_id);
            definitions.push(def);
        }

        if def_ids.len() != self.parsed.items.len() {
            return;
        }

        // Attach item metadata attributes and lower each item's shapes.
        for (idx, item) in self.parsed.items.iter().enumerate() {
            let def_id = def_ids[idx].clone();
            self.record_item_attributes(&def_id, item);

            let mut item_bodies = Vec::new();
            for shape_ref in &item.shape_refs {
                if let Some(shape) = self.parsed.shape_elements.get(shape_ref) {
                    self.lower_shape_element(
                        shape,
                        item.geometry_type.as_deref(),
                        &mut item_bodies,
                    );
                } else if let Some(model) = self.parsed.models.get(shape_ref) {
                    self.lower_geometric_model(
                        model,
                        item.name.as_deref().or(Some(item.id.as_str())),
                        item.geometry_type.as_deref(),
                        &mut item_bodies,
                    );
                } else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "item `{}` references unknown shape `{shape_ref}`",
                            item.id
                        )));
                }
            }
            for shape in &item.inline_shapes {
                self.lower_shape_element(shape, item.geometry_type.as_deref(), &mut item_bodies);
            }
            definitions[idx].bodies = item_bodies;
        }

        // Wire ItemInstances as CADIR occurrences, rejecting cycles and root placements.
        let mut adjacency: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (parent_idx, item) in self.parsed.items.iter().enumerate() {
            let instances = self.resolve_item_instances(item);
            for inst in instances {
                if inst.invalid_transform {
                    self.losses.push(IdxLossCode::InvalidTransform.note(format!(
                        "instance `{}` on item `{}` carries a singular or non-finite transformation",
                        inst.instance_name
                            .as_deref()
                            .or(inst.id.as_deref())
                            .unwrap_or("unnamed"),
                        item.id
                    )));
                }
                let Some(ref target_id) = inst.item_ref else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "item instance on `{}` has no `<Item>` reference",
                            item.id
                        )));
                    continue;
                };
                let Some(&child_idx) = item_by_id.get(target_id.as_str()) else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "item instance on `{}` references unknown `<Item>` `{target_id}`",
                            item.id
                        )));
                    continue;
                };
                if promoted_root_idx == Some(child_idx)
                    || parent_idx == child_idx
                    || creates_cycle(&adjacency, parent_idx, child_idx)
                {
                    self.losses.push(IdxLossCode::CyclicHierarchy.note(format!(
                        "skipping cyclic or root-targeting instance from `{}` to `{target_id}`",
                        item.id
                    )));
                    continue;
                }
                let transform = inst
                    .transform
                    .as_ref()
                    .and_then(|tf| Transform::affine(tf.rows))
                    .or_else(|| {
                        inst.z_offset_mm.and_then(|z| {
                            Transform::affine([
                                [1.0, 0.0, 0.0, 0.0],
                                [0.0, 1.0, 0.0, 0.0],
                                [0.0, 0.0, 1.0, z],
                            ])
                        })
                    });
                let Some(occ_id) = self.next_occurrence_id() else {
                    continue;
                };
                let occ = Occurrence {
                    name: inst.instance_name.clone().or_else(|| inst.id.clone()),
                    ..Occurrence::new(occ_id.clone(), def_ids[child_idx].clone(), transform)
                };
                self.record_instance_attributes(&occ_id, &inst);
                self.ir.model.occurrences.push(occ);
                definitions[parent_idx].occurrences.push(occ_id);
                adjacency.entry(parent_idx).or_default().push(child_idx);
                self.summary.occurrences = self
                    .summary
                    .occurrences
                    .checked_add(1)
                    .unwrap_or(self.summary.occurrences);
            }
        }

        // If no single unreferenced item was promoted, create a synthetic root
        // assembly placing every top-level item (or every item if all formed cycles).
        if promoted_root_idx.is_none() {
            if let Ok(root_id) = ProductDefinitionId::mint("idx:model:product-definition#root") {
                let mut root_def = ProductDefinition::root(root_id, ExternalDocument::default());
                root_def.kind = Some(ProductDefinitionKind::Assembly);
                root_def.units = Some(unit_system);

                let roots_to_place: Vec<usize> = if top_level.is_empty() {
                    (0..self.parsed.items.len()).collect()
                } else {
                    top_level
                };
                for child_idx in roots_to_place {
                    if let Some(occ_id) = self.next_occurrence_id() {
                        let occ = Occurrence {
                            name: definitions[child_idx].source_name.clone(),
                            ..Occurrence::new(
                                occ_id.clone(),
                                def_ids[child_idx].clone(),
                                Some(Transform::identity()),
                            )
                        };
                        self.ir.model.occurrences.push(occ);
                        root_def.occurrences.push(occ_id);
                        self.summary.occurrences = self
                            .summary
                            .occurrences
                            .checked_add(1)
                            .unwrap_or(self.summary.occurrences);
                    }
                }
                self.ir.model.product_definitions.push(root_def);
            }
        }

        self.ir.model.product_definitions.extend(definitions);
    }

    fn resolve_item_instances(&mut self, item: &EdmdItem) -> Vec<EdmdItemInstance> {
        let mut out = Vec::new();
        for ref_id in &item.instance_refs {
            if let Some(inst) = self.parsed.instances.get(ref_id) {
                out.push(inst.clone());
            } else {
                self.losses
                    .push(IdxLossCode::UnresolvedReference.note(format!(
                        "item `{}` references unknown `<ItemInstance>` `{ref_id}`",
                        item.id
                    )));
            }
        }
        out.extend(item.inline_instances.iter().cloned());
        out
    }

    fn lower_shape_element(
        &mut self,
        shape: &EdmdShapeElement,
        item_geometry_type: Option<&str>,
        out_bodies: &mut Vec<BodyId>,
    ) {
        let is_keepout =
            is_keepout_classification(item_geometry_type, shape.shape_element_type.as_deref());
        let is_cutout = shape.inverted
            || is_cutout_classification(item_geometry_type, shape.shape_element_type.as_deref());

        if is_cutout {
            self.summary.cutout_shapes = self
                .summary
                .cutout_shapes
                .checked_add(1)
                .unwrap_or(self.summary.cutout_shapes);
            self.emit_once(FLAG_CUTOUT_LOSS, || {
                IdxLossCode::CutoutBooleanPending.note(
                    "subtractive cutout/hole shape elements are lowered as distinct bodies; boolean subtraction against host solids is not evaluated",
                )
            });
        }
        if is_keepout {
            self.summary.keepout_shapes = self
                .summary
                .keepout_shapes
                .checked_add(1)
                .unwrap_or(self.summary.keepout_shapes);
            self.emit_once(FLAG_KEEPOUT_LOSS, || {
                IdxLossCode::KeepoutSemanticsNotModeled.note(
                    "ECAD keepout/keepin regions are lowered as geometry with attributes; DRC rule semantics are not modeled in CADIR",
                )
            });
        }

        let start_len = out_bodies.len();
        if let Some(ref model_id) = shape.defining_shape_id {
            if let Some(model) = self.parsed.models.get(model_id) {
                self.lower_geometric_model(
                    model,
                    shape.name.as_deref().or(shape.id.as_deref()),
                    item_geometry_type,
                    out_bodies,
                );
            } else {
                self.losses
                    .push(IdxLossCode::UnresolvedReference.note(format!(
                        "shape element `{}` references unknown defining shape `{model_id}`",
                        shape.id.as_deref().unwrap_or("unnamed")
                    )));
            }
        } else if let Some(ref inline) = shape.inline_model {
            self.lower_geometric_model(
                inline,
                shape.name.as_deref().or(shape.id.as_deref()),
                item_geometry_type,
                out_bodies,
            );
        }

        let new_bodies: Vec<BodyId> = out_bodies[start_len..].to_vec();
        for body_id in &new_bodies {
            if let Some(ref kind) = shape.shape_element_type {
                self.push_string_attr(
                    AttributeTarget::Body(body_id.clone()),
                    "idx.shape_element_type",
                    kind.clone(),
                );
            }
            if shape.inverted {
                self.push_bool_attr(AttributeTarget::Body(body_id.clone()), "idx.inverted", true);
            }
            for (k, v) in &shape.properties {
                self.push_string_attr(
                    AttributeTarget::Body(body_id.clone()),
                    &format!("idx.property.{k}"),
                    v.clone(),
                );
            }
        }
    }

    fn lower_geometric_model(
        &mut self,
        model: &EdmdGeometricModel,
        label: Option<&str>,
        item_geometry_type: Option<&str>,
        out_bodies: &mut Vec<BodyId>,
    ) {
        match model {
            EdmdGeometricModel::ExternalModel {
                id,
                kind,
                model_ref,
            } => {
                self.losses
                    .push(IdxLossCode::ExternalModelUnresolved.note(format!(
                        "external 3D model `{}` ({kind}, ref `{}`) is not resolved",
                        id.as_deref().unwrap_or("unnamed"),
                        model_ref.as_deref().unwrap_or("unspecified")
                    )));
            }
            EdmdGeometricModel::CurveSet2d(set) => {
                self.lower_curve_set(set, label, item_geometry_type, out_bodies);
            }
        }
    }

    fn lower_curve_set(
        &mut self,
        set: &CurveSet2d,
        label: Option<&str>,
        item_geometry_type: Option<&str>,
        out_bodies: &mut Vec<BodyId>,
    ) {
        let mut contours = Vec::new();
        let mut loose_segments = Vec::new();
        for cref in &set.curves {
            let mut visited = BTreeSet::new();
            self.collect_curve_ref(cref, 0, &mut visited, &mut contours, &mut loose_segments);
        }
        chain_segments_into_contours(loose_segments, &mut contours);

        if contours.is_empty() {
            return;
        }

        let (z_min, z_max, extrude_solid) = match (set.lower_bound_mm, set.upper_bound_mm) {
            (Some(lo), Some(hi)) => {
                let (lo, hi) = if lo > hi {
                    self.losses.push(IdxLossCode::InvertedBounds.note(format!(
                        "CurveSet2d `{}` declares LowerBound ({lo} mm) > UpperBound ({hi} mm); swapped bounds",
                        set.id.as_deref().unwrap_or("unnamed")
                    )));
                    (hi, lo)
                } else {
                    (lo, hi)
                };
                if hi - lo > MIN_EXTRUSION_HEIGHT_MM {
                    (lo, hi, true)
                } else {
                    self.losses
                        .push(IdxLossCode::ZeroThicknessProfile.note(format!(
                        "CurveSet2d `{}` has zero thickness ({lo}..{hi} mm); lowered as wire body",
                        set.id.as_deref().unwrap_or("unnamed")
                    )));
                    (lo, lo, false)
                }
            }
            (Some(z), None) | (None, Some(z)) => {
                self.losses
                    .push(IdxLossCode::ZeroThicknessProfile.note(format!(
                        "CurveSet2d `{}` specifies only one Z bound ({z} mm); lowered as wire body",
                        set.id.as_deref().unwrap_or("unnamed")
                    )));
                (z, z, false)
            }
            (None, None) => {
                self.losses
                    .push(IdxLossCode::ZeroThicknessProfile.note(format!(
                        "CurveSet2d `{}` specifies no Z bounds; lowered as wire body at z = 0 mm",
                        set.id.as_deref().unwrap_or("unnamed")
                    )));
                (0.0, 0.0, false)
            }
        };

        let body_label = label
            .or(set.id.as_deref())
            .or(item_geometry_type)
            .map(str::to_owned);

        for contour in contours {
            if self.body_seq >= MAX_LOWERED_BODIES {
                self.emit_once(FLAG_BODY_CAP_LOSS, || {
                    IdxLossCode::WorkCapped.note(format!(
                        "stopped lowering IDX bodies after {MAX_LOWERED_BODIES} bodies"
                    ))
                });
                break;
            }
            let body_id = match contour {
                Contour2d::FullCircle { center, radius } if extrude_solid => {
                    self.build_cylinder_solid(center, radius, z_min, z_max, body_label.clone())
                }
                Contour2d::FullCircle { center, radius } => {
                    self.build_circle_wire(center, radius, z_min, body_label.clone())
                }
                Contour2d::ClosedChain(segs) if extrude_solid => {
                    self.build_prism_solid(&segs, z_min, z_max, body_label.clone())
                }
                Contour2d::ClosedChain(segs) => {
                    self.build_chain_wire(&segs, z_min, true, body_label.clone())
                }
                Contour2d::OpenChain(segs) => {
                    if extrude_solid {
                        self.losses.push(IdxLossCode::OpenContour.note(format!(
                            "CurveSet2d `{}` contains an open contour despite non-zero Z bounds; lowered as wire body",
                            set.id.as_deref().unwrap_or("unnamed")
                        )));
                    }
                    self.build_chain_wire(&segs, z_min, false, body_label.clone())
                }
            };
            if let Some(id) = body_id {
                if let Some(gt) = item_geometry_type {
                    self.push_string_attr(
                        AttributeTarget::Body(id.clone()),
                        "idx.geometry_type",
                        gt.to_owned(),
                    );
                }
                if let Some(lo) = set.lower_bound_mm {
                    self.push_float_attr(
                        AttributeTarget::Body(id.clone()),
                        "idx.lower_bound_mm",
                        lo,
                    );
                }
                if let Some(hi) = set.upper_bound_mm {
                    self.push_float_attr(
                        AttributeTarget::Body(id.clone()),
                        "idx.upper_bound_mm",
                        hi,
                    );
                }
                out_bodies.push(id);
            }
        }
    }

    fn collect_curve_ref(
        &mut self,
        cref: &CurveRef,
        depth: usize,
        visited: &mut BTreeSet<String>,
        contours: &mut Vec<Contour2d>,
        loose_segments: &mut Vec<Seg2d>,
    ) {
        if depth >= MAX_CURVE_NESTING {
            self.losses.push(IdxLossCode::WorkCapped.note(format!(
                "composite curve nesting exceeded depth limit ({MAX_CURVE_NESTING})"
            )));
            return;
        }
        match cref {
            CurveRef::Id(id) => {
                if !visited.insert(id.clone()) {
                    self.losses.push(
                        IdxLossCode::DegenerateGeometry
                            .note(format!("cyclic curve reference `{id}` skipped")),
                    );
                    return;
                }
                if let Some(curve) = self.parsed.curves.get(id) {
                    self.collect_curve(curve, depth, visited, contours, loose_segments);
                } else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "curve reference `{id}` does not resolve in `<Body>`"
                        )));
                }
                visited.remove(id);
            }
            CurveRef::Inline(curve) => {
                self.collect_curve(curve, depth, visited, contours, loose_segments);
            }
        }
    }

    fn collect_curve(
        &mut self,
        curve: &EdmdCurve,
        depth: usize,
        visited: &mut BTreeSet<String>,
        contours: &mut Vec<Contour2d>,
        loose_segments: &mut Vec<Seg2d>,
    ) {
        match curve {
            EdmdCurve::PolyLine {
                id,
                points,
                closed_attr,
                thickness_mm,
            } => {
                if thickness_mm.is_some() {
                    self.emit_once(FLAG_ECAD_PROP_LOSS, || {
                        IdxLossCode::EcadPropertiesUnmodeled.note(
                            "polyline trace thickness and ECAD routing attributes are not expanded into swept trace solids",
                        )
                    });
                }
                let mut resolved = Vec::with_capacity(points.len());
                for pref in points {
                    match self.resolve_point(pref) {
                        Some(pt) => resolved.push(pt),
                        None => {
                            self.losses
                                .push(IdxLossCode::UnresolvedReference.note(format!(
                                    "polyline `{}` references an unknown point",
                                    id.as_deref().unwrap_or("unnamed")
                                )));
                        }
                    }
                }
                let mut segs = Vec::new();
                for pair in resolved.windows(2) {
                    if dist_2d(pair[0], pair[1]) > MIN_CURVE_LENGTH_MM {
                        segs.push(Seg2d::Line {
                            start: pair[0],
                            end: pair[1],
                        });
                    }
                }
                if *closed_attr == Some(true) {
                    if let (Some(&first), Some(&last)) = (resolved.first(), resolved.last()) {
                        if dist_2d(last, first) > MIN_CURVE_LENGTH_MM {
                            segs.push(Seg2d::Line {
                                start: last,
                                end: first,
                            });
                        }
                    }
                }
                if segs.is_empty() {
                    self.losses
                        .push(IdxLossCode::DegenerateGeometry.note(format!(
                            "polyline `{}` produced no non-degenerate line segments",
                            id.as_deref().unwrap_or("unnamed")
                        )));
                } else {
                    loose_segments.extend(segs);
                }
            }
            EdmdCurve::Line { id, points } => {
                let mut resolved = Vec::new();
                for pref in points.iter().take(2) {
                    if let Some(pt) = self.resolve_point(pref) {
                        resolved.push(pt);
                    }
                }
                if resolved.len() == 2 && dist_2d(resolved[0], resolved[1]) > MIN_CURVE_LENGTH_MM {
                    loose_segments.push(Seg2d::Line {
                        start: resolved[0],
                        end: resolved[1],
                    });
                } else {
                    self.losses
                        .push(IdxLossCode::DegenerateGeometry.note(format!(
                            "line `{}` is missing two distinct endpoints",
                            id.as_deref().unwrap_or("unnamed")
                        )));
                }
            }
            EdmdCurve::CircleCenter {
                id,
                center,
                diameter_mm,
                radius_mm,
            } => {
                let radius = diameter_mm
                    .map(|d| d * 0.5)
                    .or(*radius_mm)
                    .filter(|r| r.is_finite() && *r > MIN_CURVE_LENGTH_MM);
                let center_pt = center.as_ref().and_then(|pref| self.resolve_point(pref));
                match (center_pt, radius) {
                    (Some(c), Some(r)) => {
                        contours.push(Contour2d::FullCircle {
                            center: c,
                            radius: r,
                        });
                    }
                    _ => {
                        self.losses.push(IdxLossCode::DegenerateGeometry.note(format!(
                            "circle `{}` is missing a valid center point or positive diameter/radius",
                            id.as_deref().unwrap_or("unnamed")
                        )));
                    }
                }
            }
            EdmdCurve::Circle3Point { id, points } => {
                if points.len() < 3 {
                    self.losses
                        .push(IdxLossCode::DegenerateGeometry.note(format!(
                            "3-point circle `{}` defines fewer than 3 points",
                            id.as_deref().unwrap_or("unnamed")
                        )));
                    return;
                }
                let p1 = self.resolve_point(&points[0]);
                let p2 = self.resolve_point(&points[1]);
                let p3 = self.resolve_point(&points[2]);
                match (p1, p2, p3).and_then_circle() {
                    Some((center, radius)) => {
                        contours.push(Contour2d::FullCircle { center, radius });
                    }
                    None => {
                        self.losses
                            .push(IdxLossCode::DegenerateGeometry.note(format!(
                                "3-point circle `{}` points are collinear or unresolved",
                                id.as_deref().unwrap_or("unnamed")
                            )));
                    }
                }
            }
            EdmdCurve::Arc {
                id,
                start,
                end,
                center,
                radius_mm,
                is_ccw,
            } => {
                let start_pt = start.as_ref().and_then(|pref| self.resolve_point(pref));
                let end_pt = end.as_ref().and_then(|pref| self.resolve_point(pref));
                let center_pt = center.as_ref().and_then(|pref| self.resolve_point(pref));
                let ccw = is_ccw.unwrap_or(true);
                match resolve_arc(start_pt, end_pt, center_pt, *radius_mm, ccw) {
                    Some(ResolvedArc::Segment(seg)) => loose_segments.push(seg),
                    Some(ResolvedArc::FullCircle { center, radius }) => {
                        contours.push(Contour2d::FullCircle { center, radius });
                    }
                    None => {
                        self.losses
                            .push(IdxLossCode::DegenerateGeometry.note(format!(
                                "arc `{}` has invalid endpoints, radius, or center",
                                id.as_deref().unwrap_or("unnamed")
                            )));
                    }
                }
            }
            EdmdCurve::CompositeCurve { curves, .. } => {
                let Some(next_depth) = depth.checked_add(1) else {
                    self.losses.push(IdxLossCode::WorkCapped.note(format!(
                        "composite curve nesting exceeded depth limit ({MAX_CURVE_NESTING})"
                    )));
                    return;
                };
                for child in curves {
                    self.collect_curve_ref(child, next_depth, visited, contours, loose_segments);
                }
            }
            EdmdCurve::Unsupported { id, kind } => {
                self.losses
                    .push(IdxLossCode::UnsupportedGeometry.note(format!(
                        "curve `{}` of type `{kind}` is not lowered into CADIR geometry",
                        id.as_deref().unwrap_or("unnamed")
                    )));
            }
        }
    }

    fn resolve_point(&self, pref: &PointRef) -> Option<Point2Mm> {
        match pref {
            PointRef::Inline(pt) => Some(*pt),
            PointRef::Id(id) => self.parsed.points.get(id).copied(),
        }
    }

    fn build_cylinder_solid(
        &mut self,
        center: Point2Mm,
        radius: f64,
        z_min: f64,
        z_max: f64,
        name: Option<String>,
    ) -> Option<BodyId> {
        let bot_circle = CircleCurve::try_new(
            Point3::new(center.x, center.y, z_min),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .ok()?;
        let top_circle = CircleCurve::try_new(
            Point3::new(center.x, center.y, z_max),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .ok()?;
        let bot_plane = PlaneSurface::try_new(
            Point3::new(center.x, center.y, z_min),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .ok()?;
        let top_plane = PlaneSurface::try_new(
            Point3::new(center.x, center.y, z_max),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .ok()?;
        let cyl_surface = CylinderSurface::try_new(
            Point3::new(center.x, center.y, z_min),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .ok()?;

        let body_id = self.next_body_id()?;
        let region_id = self.next_region_id()?;
        let shell_id = self.next_shell_id()?;

        let bot_curve_id = self.push_curve(SolvedCurveGeometry::Circle(bot_circle))?;
        let top_curve_id = self.push_curve(SolvedCurveGeometry::Circle(top_circle))?;
        let bot_edge_id = self.push_closed_edge(bot_curve_id)?;
        let top_edge_id = self.push_closed_edge(top_curve_id)?;

        // Bottom cap face
        let bot_surf_id = self.push_surface(SolvedSurfaceGeometry::Plane(bot_plane))?;
        let bot_face_id = self.next_face_id()?;
        let bot_loop_id = self.next_loop_id()?;
        let bot_coedge_id =
            self.push_coedge(bot_loop_id.clone(), bot_edge_id.clone(), Sense::Reversed)?;
        self.push_loop(
            bot_loop_id.clone(),
            bot_face_id.clone(),
            vec![bot_coedge_id],
        )?;
        self.ir.geometry.faces.push(Face::new(
            bot_face_id,
            shell_id.clone(),
            bot_surf_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![bot_loop_id]),
        ));

        // Top cap face
        let top_surf_id = self.push_surface(SolvedSurfaceGeometry::Plane(top_plane))?;
        let top_face_id = self.next_face_id()?;
        let top_loop_id = self.next_loop_id()?;
        let top_coedge_id =
            self.push_coedge(top_loop_id.clone(), top_edge_id.clone(), Sense::Forward)?;
        self.push_loop(
            top_loop_id.clone(),
            top_face_id.clone(),
            vec![top_coedge_id],
        )?;
        self.ir.geometry.faces.push(Face::new(
            top_face_id,
            shell_id.clone(),
            top_surf_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![top_loop_id]),
        ));

        // Cylindrical side face bounded by bottom and top closed circle edges
        let cyl_surf_id = self.push_surface(SolvedSurfaceGeometry::Cylinder(cyl_surface))?;
        let cyl_face_id = self.next_face_id()?;
        let cyl_bot_loop_id = self.next_loop_id()?;
        let cyl_bot_coedge_id =
            self.push_coedge(cyl_bot_loop_id.clone(), bot_edge_id, Sense::Forward)?;
        self.push_loop(
            cyl_bot_loop_id.clone(),
            cyl_face_id.clone(),
            vec![cyl_bot_coedge_id],
        )?;
        let cyl_top_loop_id = self.next_loop_id()?;
        let cyl_top_coedge_id =
            self.push_coedge(cyl_top_loop_id.clone(), top_edge_id, Sense::Reversed)?;
        self.push_loop(
            cyl_top_loop_id.clone(),
            cyl_face_id.clone(),
            vec![cyl_top_coedge_id],
        )?;
        self.ir.geometry.faces.push(Face::new(
            cyl_face_id,
            shell_id.clone(),
            cyl_surf_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![cyl_bot_loop_id, cyl_top_loop_id]),
        ));

        self.ir
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        self.ir.geometry.bodies.push(Body {
            name,
            ..Body::new(body_id.clone(), BodyKind::Solid)
        });
        self.summary.solid_bodies = self
            .summary
            .solid_bodies
            .checked_add(1)
            .unwrap_or(self.summary.solid_bodies);
        Some(body_id)
    }

    fn build_prism_solid(
        &mut self,
        raw_segs: &[Seg2d],
        z_min: f64,
        z_max: f64,
        name: Option<String>,
    ) -> Option<BodyId> {
        if raw_segs.len() < 2 {
            self.losses
                .push(IdxLossCode::DegenerateGeometry.note(
                    "closed contour has fewer than 2 segments and cannot form a solid prism",
                ));
            return None;
        }
        let area = signed_loop_area(raw_segs);
        if !area.is_finite() || area.abs() <= MIN_LOOP_AREA_MM2 {
            self.losses
                .push(IdxLossCode::DegenerateGeometry.note(
                    "closed contour has near-zero signed area and cannot form a solid prism",
                ));
            return None;
        }
        let segs: Vec<Seg2d> = if area < 0.0 {
            raw_segs.iter().rev().map(|s| s.reversed()).collect()
        } else {
            raw_segs.to_vec()
        };

        let n = segs.len();
        let height = z_max - z_min;

        // Pre-validate all curve and surface carriers before mutating IR arenas.
        let mut bot_curves = Vec::with_capacity(n);
        let mut top_curves = Vec::with_capacity(n);
        let mut vert_curves = Vec::with_capacity(n);
        let mut side_surfaces = Vec::with_capacity(n);
        for seg in &segs {
            let p0 = seg.start();
            let v_line =
                LineCurve::try_new(Point3::new(p0.x, p0.y, z_min), Vector3::new(0.0, 0.0, 1.0))
                    .ok()?;
            vert_curves.push((v_line, [0.0, height]));

            let (bot_c, top_c, side_s) = build_segment_carriers(*seg, z_min, z_max)?;
            bot_curves.push(bot_c);
            top_curves.push(top_c);
            side_surfaces.push(side_s);
        }
        let first_pt = segs[0].start();
        let bot_plane = PlaneSurface::try_new(
            Point3::new(first_pt.x, first_pt.y, z_min),
            Vector3::new(0.0, 0.0, -1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .ok()?;
        let top_plane = PlaneSurface::try_new(
            Point3::new(first_pt.x, first_pt.y, z_max),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .ok()?;

        let body_id = self.next_body_id()?;
        let region_id = self.next_region_id()?;
        let shell_id = self.next_shell_id()?;

        let mut bot_verts = Vec::with_capacity(n);
        let mut top_verts = Vec::with_capacity(n);
        for seg in &segs {
            let p = seg.start();
            bot_verts.push(self.push_vertex(Point3::new(p.x, p.y, z_min))?);
            top_verts.push(self.push_vertex(Point3::new(p.x, p.y, z_max))?);
        }

        let mut vert_edges = Vec::with_capacity(n);
        for (i, (line, range)) in vert_curves.into_iter().enumerate() {
            let cid = self.push_curve(SolvedCurveGeometry::Line(line))?;
            let eid =
                self.push_bounded_edge(cid, range, bot_verts[i].clone(), top_verts[i].clone())?;
            vert_edges.push(eid);
        }

        let mut bot_edges = Vec::with_capacity(n);
        let mut top_edges = Vec::with_capacity(n);
        for (i, ((bc, br), (tc, tr))) in bot_curves.into_iter().zip(top_curves).enumerate() {
            let next = i.checked_add(1)?.checked_rem(n)?;
            let bcid = self.push_curve(bc)?;
            let beid =
                self.push_bounded_edge(bcid, br, bot_verts[i].clone(), bot_verts[next].clone())?;
            bot_edges.push(beid);

            let tcid = self.push_curve(tc)?;
            let teid =
                self.push_bounded_edge(tcid, tr, top_verts[i].clone(), top_verts[next].clone())?;
            top_edges.push(teid);
        }

        // Side faces
        for (i, (surf_geom, face_sense)) in side_surfaces.into_iter().enumerate() {
            let next = i.checked_add(1)?.checked_rem(n)?;
            let sid = self.push_surface(surf_geom)?;
            let fid = self.next_face_id()?;
            let lid = self.next_loop_id()?;
            let c0 = self.push_coedge(lid.clone(), bot_edges[i].clone(), Sense::Forward)?;
            let c1 = self.push_coedge(lid.clone(), vert_edges[next].clone(), Sense::Forward)?;
            let c2 = self.push_coedge(lid.clone(), top_edges[i].clone(), Sense::Reversed)?;
            let c3 = self.push_coedge(lid.clone(), vert_edges[i].clone(), Sense::Reversed)?;
            self.push_loop(lid.clone(), fid.clone(), vec![c0, c1, c2, c3])?;
            self.ir.geometry.faces.push(Face::new(
                fid,
                shell_id.clone(),
                sid,
                face_sense,
                FaceLoops::unspecified(vec![lid]),
            ));
        }

        // Bottom cap face (normal -Z; traverses bottom edges in reverse order)
        let bot_sid = self.push_surface(SolvedSurfaceGeometry::Plane(bot_plane))?;
        let bot_fid = self.next_face_id()?;
        let bot_lid = self.next_loop_id()?;
        let mut bot_coedges = Vec::with_capacity(n);
        for edge_id in bot_edges.iter().rev() {
            bot_coedges.push(self.push_coedge(
                bot_lid.clone(),
                edge_id.clone(),
                Sense::Reversed,
            )?);
        }
        self.push_loop(bot_lid.clone(), bot_fid.clone(), bot_coedges)?;
        self.ir.geometry.faces.push(Face::new(
            bot_fid,
            shell_id.clone(),
            bot_sid,
            Sense::Forward,
            FaceLoops::unspecified(vec![bot_lid]),
        ));

        // Top cap face (normal +Z; traverses top edges in forward order)
        let top_sid = self.push_surface(SolvedSurfaceGeometry::Plane(top_plane))?;
        let top_fid = self.next_face_id()?;
        let top_lid = self.next_loop_id()?;
        let mut top_coedges = Vec::with_capacity(n);
        for edge_id in &top_edges {
            top_coedges.push(self.push_coedge(top_lid.clone(), edge_id.clone(), Sense::Forward)?);
        }
        self.push_loop(top_lid.clone(), top_fid.clone(), top_coedges)?;
        self.ir.geometry.faces.push(Face::new(
            top_fid,
            shell_id.clone(),
            top_sid,
            Sense::Forward,
            FaceLoops::unspecified(vec![top_lid]),
        ));

        self.ir
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        self.ir.geometry.bodies.push(Body {
            name,
            ..Body::new(body_id.clone(), BodyKind::Solid)
        });
        self.summary.solid_bodies = self
            .summary
            .solid_bodies
            .checked_add(1)
            .unwrap_or(self.summary.solid_bodies);
        Some(body_id)
    }

    fn build_circle_wire(
        &mut self,
        center: Point2Mm,
        radius: f64,
        z: f64,
        name: Option<String>,
    ) -> Option<BodyId> {
        let circle = CircleCurve::try_new(
            Point3::new(center.x, center.y, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .ok()?;
        let body_id = self.next_body_id()?;
        let region_id = self.next_region_id()?;
        let shell_id = self.next_shell_id()?;
        let cid = self.push_curve(SolvedCurveGeometry::Circle(circle))?;
        let eid = self.push_closed_edge(cid)?;
        self.ir.geometry.shells.push(Shell::with_members(
            shell_id.clone(),
            region_id.clone(),
            vec![eid],
            Vec::new(),
        ));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        self.ir.geometry.bodies.push(Body {
            name,
            ..Body::new(body_id.clone(), BodyKind::Wire)
        });
        self.summary.wire_bodies = self
            .summary
            .wire_bodies
            .checked_add(1)
            .unwrap_or(self.summary.wire_bodies);
        Some(body_id)
    }

    fn build_chain_wire(
        &mut self,
        segs: &[Seg2d],
        z: f64,
        closed: bool,
        name: Option<String>,
    ) -> Option<BodyId> {
        if segs.is_empty() {
            return None;
        }
        let mut carriers = Vec::with_capacity(segs.len());
        for seg in segs {
            carriers.push(build_2d_curve_at_z(*seg, z)?);
        }
        let body_id = self.next_body_id()?;
        let region_id = self.next_region_id()?;
        let shell_id = self.next_shell_id()?;

        let vert_cap = segs.len().checked_add(usize::from(!closed))?;
        let mut verts = Vec::with_capacity(vert_cap);
        for seg in segs {
            let p = seg.start();
            verts.push(self.push_vertex(Point3::new(p.x, p.y, z))?);
        }
        if !closed {
            let last_end = segs.last()?.end();
            verts.push(self.push_vertex(Point3::new(last_end.x, last_end.y, z))?);
        }

        let mut wire_edges = Vec::with_capacity(segs.len());
        let n = segs.len();
        for (i, (curve, range)) in carriers.into_iter().enumerate() {
            let cid = self.push_curve(curve)?;
            let next = i.checked_add(1)?;
            let end_idx = if closed { next.checked_rem(n)? } else { next };
            let eid =
                self.push_bounded_edge(cid, range, verts[i].clone(), verts[end_idx].clone())?;
            wire_edges.push(eid);
        }

        self.ir.geometry.shells.push(Shell::with_members(
            shell_id.clone(),
            region_id.clone(),
            wire_edges,
            Vec::new(),
        ));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        self.ir.geometry.bodies.push(Body {
            name,
            ..Body::new(body_id.clone(), BodyKind::Wire)
        });
        self.summary.wire_bodies = self
            .summary
            .wire_bodies
            .checked_add(1)
            .unwrap_or(self.summary.wire_bodies);
        Some(body_id)
    }

    fn record_item_attributes(&mut self, def_id: &ProductDefinitionId, item: &EdmdItem) {
        if let Some(ref gt) = item.geometry_type {
            self.push_string_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                "idx.geometry_type",
                gt.clone(),
            );
        }
        if let Some(ref rname) = item.reference_name {
            self.push_string_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                "idx.reference_name",
                rname.clone(),
            );
        }
        if let Some(ref pkg) = item.package_name {
            self.push_string_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                "idx.package_name",
                pkg.clone(),
            );
        }
        if let Some(ref assemble_to) = item.assemble_to_name {
            self.push_string_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                "idx.assemble_to_name",
                assemble_to.clone(),
            );
        }
        if let Some(ref ident) = item.identifier {
            if let Some(ref scope) = ident.system_scope {
                self.push_string_attr(
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    "idx.identifier.system_scope",
                    scope.clone(),
                );
            }
            if let Some(ref version) = ident.version {
                self.push_string_attr(
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    "idx.identifier.version",
                    version.clone(),
                );
            }
            if let Some(ref rev) = ident.revision {
                self.push_string_attr(
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    "idx.identifier.revision",
                    rev.clone(),
                );
            }
            if let Some(ref seq) = ident.sequence {
                self.push_string_attr(
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    "idx.identifier.sequence",
                    seq.clone(),
                );
            }
        }
        for (k, v) in &item.properties {
            self.push_string_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                &format!("idx.property.{k}"),
                v.clone(),
            );
        }
    }

    fn record_instance_attributes(&mut self, occ_id: &OccurrenceId, inst: &EdmdItemInstance) {
        for (k, v) in &inst.properties {
            self.push_string_attr(
                AttributeTarget::Occurrence(occ_id.clone()),
                &format!("idx.property.{k}"),
                v.clone(),
            );
        }
    }

    fn push_string_attr(&mut self, target: AttributeTarget, name: &str, value: String) {
        let Some(id) = self.next_attr_id() else {
            return;
        };
        self.ir.model.attributes.push(SourceAttribute {
            values: vec![Some(AttributeValue::String(value))],
            ..SourceAttribute::new(id, InstanceTarget::new(target), name.to_owned())
        });
    }

    fn push_bool_attr(&mut self, target: AttributeTarget, name: &str, value: bool) {
        let Some(id) = self.next_attr_id() else {
            return;
        };
        self.ir.model.attributes.push(SourceAttribute {
            values: vec![Some(AttributeValue::Boolean(value))],
            ..SourceAttribute::new(id, InstanceTarget::new(target), name.to_owned())
        });
    }

    fn push_float_attr(&mut self, target: AttributeTarget, name: &str, value: f64) {
        let Some(attr_val) = AttributeValue::float(value) else {
            return;
        };
        let Some(id) = self.next_attr_id() else {
            return;
        };
        self.ir.model.attributes.push(SourceAttribute {
            values: vec![Some(attr_val)],
            ..SourceAttribute::new(id, InstanceTarget::new(target), name.to_owned())
        });
    }

    fn push_vertex(&mut self, position: Point3) -> Option<VertexId> {
        let fp = FinitePoint3::new(position)?;
        let pid = self.next_point_id()?;
        let vid = self.next_vertex_id()?;
        self.ir
            .geometry
            .points
            .push(Point::new(pid.clone(), fp, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vid.clone(), pid));
        Some(vid)
    }

    fn push_curve(&mut self, geom: SolvedCurveGeometry) -> Option<CurveId> {
        let cid = self.next_curve_id()?;
        self.ir
            .geometry
            .curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom)));
        Some(cid)
    }

    fn push_surface(&mut self, geom: SolvedSurfaceGeometry) -> Option<SurfaceId> {
        let sid = self.next_surface_id()?;
        self.ir
            .geometry
            .surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(geom)));
        Some(sid)
    }

    fn push_bounded_edge(
        &mut self,
        curve: CurveId,
        range: [f64; 2],
        start: VertexId,
        end: VertexId,
    ) -> Option<EdgeId> {
        let eid = self.next_edge_id()?;
        let carrier = EdgeCarrier::new(Some(curve), Some(range)).ok()?;
        self.ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(start, end)),
            ..Edge::new(eid.clone(), carrier)
        });
        Some(eid)
    }

    fn push_closed_edge(&mut self, curve: CurveId) -> Option<EdgeId> {
        let eid = self.next_edge_id()?;
        let carrier = EdgeCarrier::new(Some(curve), None).ok()?;
        self.ir.geometry.edges.push(Edge::new(eid.clone(), carrier));
        Some(eid)
    }

    fn push_coedge(&mut self, loop_id: LoopId, edge_id: EdgeId, sense: Sense) -> Option<CoedgeId> {
        let cid = self.next_coedge_id()?;
        self.ir.geometry.coedges.push(Coedge::new(
            cid.clone(),
            loop_id,
            edge_id,
            cid.clone(),
            sense,
        ));
        Some(cid)
    }

    fn push_loop(
        &mut self,
        loop_id: LoopId,
        face_id: FaceId,
        coedges: Vec<CoedgeId>,
    ) -> Option<()> {
        let ring = LoopRing::new(coedges, Vec::new()).ok()?;
        self.ir.geometry.loops.push(Loop {
            id: loop_id,
            face: face_id,
            boundary: LoopBoundary::Ring(ring),
        });
        Some(())
    }

    fn next_point_id(&mut self) -> Option<PointId> {
        let id = PointId::mint(format!("idx:geometry:point#p{}", self.point_seq)).ok()?;
        self.point_seq = self.point_seq.checked_add(1)?;
        Some(id)
    }

    fn next_vertex_id(&mut self) -> Option<VertexId> {
        let id = VertexId::mint(format!("idx:geometry:vertex#v{}", self.vertex_seq)).ok()?;
        self.vertex_seq = self.vertex_seq.checked_add(1)?;
        Some(id)
    }

    fn next_curve_id(&mut self) -> Option<CurveId> {
        let id = CurveId::mint(format!("idx:geometry:curve#c{}", self.curve_seq)).ok()?;
        self.curve_seq = self.curve_seq.checked_add(1)?;
        Some(id)
    }

    fn next_edge_id(&mut self) -> Option<EdgeId> {
        let id = EdgeId::mint(format!("idx:geometry:edge#e{}", self.edge_seq)).ok()?;
        self.edge_seq = self.edge_seq.checked_add(1)?;
        Some(id)
    }

    fn next_surface_id(&mut self) -> Option<SurfaceId> {
        let id = SurfaceId::mint(format!("idx:geometry:surface#s{}", self.surface_seq)).ok()?;
        self.surface_seq = self.surface_seq.checked_add(1)?;
        Some(id)
    }

    fn next_coedge_id(&mut self) -> Option<CoedgeId> {
        let id = CoedgeId::mint(format!("idx:geometry:coedge#ce{}", self.coedge_seq)).ok()?;
        self.coedge_seq = self.coedge_seq.checked_add(1)?;
        Some(id)
    }

    fn next_loop_id(&mut self) -> Option<LoopId> {
        let id = LoopId::mint(format!("idx:geometry:loop#l{}", self.loop_seq)).ok()?;
        self.loop_seq = self.loop_seq.checked_add(1)?;
        Some(id)
    }

    fn next_face_id(&mut self) -> Option<FaceId> {
        let id = FaceId::mint(format!("idx:geometry:face#f{}", self.face_seq)).ok()?;
        self.face_seq = self.face_seq.checked_add(1)?;
        Some(id)
    }

    fn next_shell_id(&mut self) -> Option<ShellId> {
        let id = ShellId::mint(format!("idx:geometry:shell#sh{}", self.shell_seq)).ok()?;
        self.shell_seq = self.shell_seq.checked_add(1)?;
        Some(id)
    }

    fn next_region_id(&mut self) -> Option<RegionId> {
        let id = RegionId::mint(format!("idx:geometry:region#r{}", self.region_seq)).ok()?;
        self.region_seq = self.region_seq.checked_add(1)?;
        Some(id)
    }

    fn next_body_id(&mut self) -> Option<BodyId> {
        let id = BodyId::mint(format!("idx:geometry:body#b{}", self.body_seq)).ok()?;
        self.body_seq = self.body_seq.checked_add(1)?;
        Some(id)
    }

    fn next_occurrence_id(&mut self) -> Option<OccurrenceId> {
        let id = OccurrenceId::mint(format!("idx:model:occurrence#o{}", self.occ_seq)).ok()?;
        self.occ_seq = self.occ_seq.checked_add(1)?;
        Some(id)
    }

    fn next_attr_id(&mut self) -> Option<AttributeId> {
        let id = AttributeId::mint(format!("idx:model:attribute#a{}", self.attr_seq)).ok()?;
        self.attr_seq = self.attr_seq.checked_add(1)?;
        Some(id)
    }
}

enum ResolvedArc {
    Segment(Seg2d),
    FullCircle { center: Point2Mm, radius: f64 },
}

fn resolve_arc(
    start: Option<Point2Mm>,
    end: Option<Point2Mm>,
    explicit_center: Option<Point2Mm>,
    radius_mm: Option<f64>,
    ccw: bool,
) -> Option<ResolvedArc> {
    let start = start?;
    let end = end?;
    if let Some(center) = explicit_center {
        let r1 = dist_2d(start, center);
        let r2 = dist_2d(end, center);
        if !r1.is_finite()
            || !r2.is_finite()
            || r1 <= MIN_CURVE_LENGTH_MM
            || r2 <= MIN_CURVE_LENGTH_MM
        {
            return None;
        }
        if (r1 - r2).abs() > ARC_RADIUS_FIT_REL_TOL * r1.max(1.0) {
            return None;
        }
        let radius = 0.5 * (r1 + r2);
        let a1 = (start.y - center.y).atan2(start.x - center.x);
        let a2 = (end.y - center.y).atan2(end.x - center.x);
        let sweep = if ccw {
            f64::rem_euclid(a2 - a1, TAU)
        } else {
            f64::rem_euclid(a1 - a2, TAU)
        };
        if sweep <= MIN_CURVE_LENGTH_MM || (TAU - sweep).abs() <= MIN_CURVE_LENGTH_MM {
            return Some(ResolvedArc::FullCircle { center, radius });
        }
        return Some(ResolvedArc::Segment(Seg2d::Arc {
            center,
            radius,
            start,
            end,
            ccw,
            sweep,
        }));
    }

    let raw_radius = radius_mm?;
    let r_abs = raw_radius.abs();
    if !r_abs.is_finite() || r_abs <= MIN_CURVE_LENGTH_MM {
        return None;
    }
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let chord = dx.hypot(dy);
    if !chord.is_finite() || chord <= MIN_CURVE_LENGTH_MM {
        return None;
    }
    let half = 0.5 * chord;
    if half > r_abs * (1.0 + ARC_RADIUS_FIT_REL_TOL) {
        return None;
    }
    let h = (r_abs * r_abs - half * half).max(0.0).sqrt();
    let nx = -dy / chord;
    let ny = dx / chord;
    let major = raw_radius < 0.0;
    let side = if ccw ^ major { 1.0 } else { -1.0 };
    let center = Point2Mm {
        x: 0.5 * (start.x + end.x) + side * h * nx,
        y: 0.5 * (start.y + end.y) + side * h * ny,
    };
    let a1 = (start.y - center.y).atan2(start.x - center.x);
    let a2 = (end.y - center.y).atan2(end.x - center.x);
    let sweep = if ccw {
        f64::rem_euclid(a2 - a1, TAU)
    } else {
        f64::rem_euclid(a1 - a2, TAU)
    };
    if !sweep.is_finite() || sweep <= MIN_CURVE_LENGTH_MM {
        return None;
    }
    Some(ResolvedArc::Segment(Seg2d::Arc {
        center,
        radius: r_abs,
        start,
        end,
        ccw,
        sweep,
    }))
}

trait ThreePointCircle {
    fn and_then_circle(self) -> Option<(Point2Mm, f64)>;
}

impl ThreePointCircle for (Option<Point2Mm>, Option<Point2Mm>, Option<Point2Mm>) {
    fn and_then_circle(self) -> Option<(Point2Mm, f64)> {
        let (Some(p1), Some(p2), Some(p3)) = self else {
            return None;
        };
        let ax = p2.x - p1.x;
        let ay = p2.y - p1.y;
        let bx = p3.x - p1.x;
        let by = p3.y - p1.y;
        let denom = 2.0 * (ax * by - ay * bx);
        if !denom.is_finite() || denom.abs() <= CIRCLE_3PT_MIN_AREA {
            return None;
        }
        let a2 = ax * ax + ay * ay;
        let b2 = bx * bx + by * by;
        let ux = (by * a2 - ay * b2) / denom;
        let uy = (ax * b2 - bx * a2) / denom;
        let radius = ux.hypot(uy);
        let cx = p1.x + ux;
        let cy = p1.y + uy;
        if !(cx.is_finite() && cy.is_finite() && radius.is_finite() && radius > MIN_CURVE_LENGTH_MM)
        {
            return None;
        }
        Some((Point2Mm { x: cx, y: cy }, radius))
    }
}

fn chain_segments_into_contours(mut remaining: Vec<Seg2d>, contours: &mut Vec<Contour2d>) {
    while !remaining.is_empty() {
        let mut chain = vec![remaining.remove(0)];
        while let (Some(tail), Some(head)) = (
            chain.last().map(|seg| seg.end()),
            chain.first().map(|seg| seg.start()),
        ) {
            if dist_2d(head, tail) <= CONTOUR_CLOSE_TOL_MM {
                break;
            }
            if let Some((idx, flip)) = find_connecting_segment(&remaining, tail) {
                let seg = remaining.remove(idx);
                chain.push(if flip { seg.reversed() } else { seg });
                continue;
            }
            if let Some((idx, flip)) = find_connecting_segment_to_head(&remaining, head) {
                let seg = remaining.remove(idx);
                chain.insert(0, if flip { seg.reversed() } else { seg });
                continue;
            }
            break;
        }
        if let (Some(head), Some(tail)) = (
            chain.first().map(|seg| seg.start()),
            chain.last().map(|seg| seg.end()),
        ) {
            if dist_2d(head, tail) <= CONTOUR_CLOSE_TOL_MM {
                contours.push(Contour2d::ClosedChain(chain));
            } else {
                contours.push(Contour2d::OpenChain(chain));
            }
        }
    }
}

fn find_connecting_segment(segs: &[Seg2d], target: Point2Mm) -> Option<(usize, bool)> {
    for (idx, seg) in segs.iter().enumerate() {
        if dist_2d(seg.start(), target) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, false));
        }
        if dist_2d(seg.end(), target) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, true));
        }
    }
    None
}

fn find_connecting_segment_to_head(segs: &[Seg2d], head: Point2Mm) -> Option<(usize, bool)> {
    for (idx, seg) in segs.iter().enumerate() {
        if dist_2d(seg.end(), head) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, false));
        }
        if dist_2d(seg.start(), head) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, true));
        }
    }
    None
}

fn signed_loop_area(segs: &[Seg2d]) -> f64 {
    let mut sum = 0.0;
    for seg in segs {
        let p0 = seg.start();
        let p1 = seg.end();
        sum += 0.5 * (p0.x * p1.y - p1.x * p0.y);
        if let Seg2d::Arc {
            radius, ccw, sweep, ..
        } = *seg
        {
            // Signed circular segment area between chord and arc.
            let seg_area = 0.5 * radius * radius * (sweep - sweep.sin());
            if ccw {
                sum += seg_area;
            } else {
                sum -= seg_area;
            }
        }
    }
    sum
}

type SegmentCarriers = (
    (SolvedCurveGeometry, [f64; 2]),
    (SolvedCurveGeometry, [f64; 2]),
    (SolvedSurfaceGeometry, Sense),
);

fn build_segment_carriers(seg: Seg2d, z_min: f64, z_max: f64) -> Option<SegmentCarriers> {
    let bot_c = build_2d_curve_at_z(seg, z_min)?;
    let top_c = build_2d_curve_at_z(seg, z_max)?;
    let side_s = match seg {
        Seg2d::Line { start, end } => {
            let dx = end.x - start.x;
            let dy = end.y - start.y;
            let len = dx.hypot(dy);
            if !len.is_finite() || len <= MIN_CURVE_LENGTH_MM {
                return None;
            }
            let u_axis = Vector3::new(dx / len, dy / len, 0.0);
            let normal = Vector3::new(dy / len, -dx / len, 0.0);
            let plane =
                PlaneSurface::try_new(Point3::new(start.x, start.y, z_min), normal, u_axis).ok()?;
            (SolvedSurfaceGeometry::Plane(plane), Sense::Forward)
        }
        Seg2d::Arc {
            center,
            radius,
            start,
            ccw,
            ..
        } => {
            let rx = start.x - center.x;
            let ry = start.y - center.y;
            let rlen = rx.hypot(ry);
            if !rlen.is_finite() || rlen <= MIN_CURVE_LENGTH_MM {
                return None;
            }
            let cyl = CylinderSurface::try_new(
                Point3::new(center.x, center.y, z_min),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(rx / rlen, ry / rlen, 0.0),
                radius,
            )
            .ok()?;
            let sense = if ccw { Sense::Forward } else { Sense::Reversed };
            (SolvedSurfaceGeometry::Cylinder(cyl), sense)
        }
    };
    Some((bot_c, top_c, side_s))
}

fn build_2d_curve_at_z(seg: Seg2d, z: f64) -> Option<(SolvedCurveGeometry, [f64; 2])> {
    match seg {
        Seg2d::Line { start, end } => {
            let dx = end.x - start.x;
            let dy = end.y - start.y;
            let len = dx.hypot(dy);
            if !len.is_finite() || len <= MIN_CURVE_LENGTH_MM {
                return None;
            }
            let line = LineCurve::try_new(
                Point3::new(start.x, start.y, z),
                Vector3::new(dx / len, dy / len, 0.0),
            )
            .ok()?;
            Some((SolvedCurveGeometry::Line(line), [0.0, len]))
        }
        Seg2d::Arc {
            center,
            radius,
            start,
            ccw,
            sweep,
            ..
        } => {
            let rx = start.x - center.x;
            let ry = start.y - center.y;
            let rlen = rx.hypot(ry);
            if !rlen.is_finite() || rlen <= MIN_CURVE_LENGTH_MM {
                return None;
            }
            let axis = if ccw {
                Vector3::new(0.0, 0.0, 1.0)
            } else {
                Vector3::new(0.0, 0.0, -1.0)
            };
            let circle = CircleCurve::try_new(
                Point3::new(center.x, center.y, z),
                axis,
                Vector3::new(rx / rlen, ry / rlen, 0.0),
                radius,
            )
            .ok()?;
            Some((SolvedCurveGeometry::Circle(circle), [0.0, sweep]))
        }
    }
}

fn dist_2d(a: Point2Mm, b: Point2Mm) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

fn creates_cycle(adjacency: &BTreeMap<usize, Vec<usize>>, parent: usize, child: usize) -> bool {
    let mut stack = vec![child];
    let mut seen = BTreeSet::new();
    while let Some(node) = stack.pop() {
        if node == parent {
            return true;
        }
        if !seen.insert(node) {
            continue;
        }
        if let Some(children) = adjacency.get(&node) {
            stack.extend(children.iter().copied());
        }
    }
    false
}

fn is_cutout_classification(item_geom: Option<&str>, shape_elem: Option<&str>) -> bool {
    let check = |s: &str| {
        let up = s.to_ascii_uppercase();
        up.contains("CUTOUT") || up.contains("HOLE") || up.contains("CAVITY") || up.contains("SLOT")
    };
    item_geom.is_some_and(check) || shape_elem.is_some_and(check)
}

fn is_keepout_classification(item_geom: Option<&str>, shape_elem: Option<&str>) -> bool {
    let check = |s: &str| {
        let up = s.to_ascii_uppercase();
        up.contains("KEEPOUT")
            || up.contains("KEEP_OUT")
            || up.contains("KEEPIN")
            || up.contains("KEEP_IN")
    };
    item_geom.is_some_and(check) || shape_elem.is_some_and(check)
}

#[cfg(test)]
mod tests {
    use super::{resolve_arc, signed_loop_area, ResolvedArc, Seg2d, ThreePointCircle};
    use crate::xml::Point2Mm;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn three_point_circle_recovers_center_and_radius() {
        let p1 = Some(Point2Mm { x: 10.0, y: 0.0 });
        let p2 = Some(Point2Mm { x: 0.0, y: 10.0 });
        let p3 = Some(Point2Mm { x: -10.0, y: 0.0 });
        let (center, radius) = (p1, p2, p3).and_then_circle().expect("valid circle");
        assert!((center.x - 0.0).abs() < 1e-9);
        assert!((center.y - 0.0).abs() < 1e-9);
        assert!((radius - 10.0).abs() < 1e-9);

        let col = (
            Some(Point2Mm { x: 0.0, y: 0.0 }),
            Some(Point2Mm { x: 5.0, y: 5.0 }),
            Some(Point2Mm { x: 10.0, y: 10.0 }),
        )
            .and_then_circle();
        assert!(col.is_none());
    }

    #[test]
    fn arc_solver_computes_quarter_circle_ccw_and_cw() {
        let start = Some(Point2Mm { x: 5.0, y: 0.0 });
        let end = Some(Point2Mm { x: 0.0, y: 5.0 });
        let Some(ResolvedArc::Segment(Seg2d::Arc {
            center,
            radius,
            ccw,
            sweep,
            ..
        })) = resolve_arc(start, end, None, Some(5.0), true)
        else {
            panic!("expected CCW arc segment");
        };
        assert!(ccw);
        assert!((center.x - 0.0).abs() < 1e-9);
        assert!((center.y - 0.0).abs() < 1e-9);
        assert!((radius - 5.0).abs() < 1e-9);
        assert!((sweep - FRAC_PI_2).abs() < 1e-9);

        let rect = [
            Seg2d::Line {
                start: Point2Mm { x: 0.0, y: 0.0 },
                end: Point2Mm { x: 10.0, y: 0.0 },
            },
            Seg2d::Line {
                start: Point2Mm { x: 10.0, y: 0.0 },
                end: Point2Mm { x: 10.0, y: 4.0 },
            },
            Seg2d::Line {
                start: Point2Mm { x: 10.0, y: 4.0 },
                end: Point2Mm { x: 0.0, y: 4.0 },
            },
            Seg2d::Line {
                start: Point2Mm { x: 0.0, y: 4.0 },
                end: Point2Mm { x: 0.0, y: 0.0 },
            },
        ];
        assert!((signed_loop_area(&rect) - 40.0).abs() < 1e-9);
    }
}
