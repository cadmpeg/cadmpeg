// SPDX-License-Identifier: Apache-2.0
//! Lowering of parsed `ProSTEP` iViP EDMD / IDX items, placements, and 2D
//! profiles into neutral CADIR v11 geometry, topology, products, and
//! attributes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::{nurbs_curve_parameter_domain, NurbsCurve};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AttributeId, BodyId, CurveId, EdgeId, OccurrenceId, PointId, ProductDefinitionId, RegionId,
    ShellId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument};

use crate::cutouts::{
    chain_segments_into_contours, dist_2d, resolve_arc, three_point_circle, ClosedLoop2d,
    Contour2d, ResolvedArc, Seg2d, SolidBuilder, BOUND_DEPTH_TOL_MM, MIN_CURVE_LENGTH_MM,
};
use crate::loss::IdxLossCode;
use crate::stackup;
use crate::xml::{
    CurveRef, CurveSet2d, EdmdCurve, EdmdGeometricModel, EdmdItem, EdmdItemInstance,
    EdmdShapeElement, ItemKind, ParsedIdx, Point2Mm, PointRef,
};

// resource-cap: MAX_CURVE_NESTING = 1
const MAX_CURVE_NESTING: usize = 32;

// resource-cap: MAX_LOWERED_BODIES = 4
const MAX_LOWERED_BODIES: usize = 16_384;

const MIN_EXTRUSION_HEIGHT_MM: f64 = 1.0e-6;

/// Summary counts produced while lowering a parsed IDX document into CADIR.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LowerSummary {
    pub(crate) solid_bodies: u64,
    pub(crate) wire_bodies: u64,
    pub(crate) cutout_shapes: u64,
    pub(crate) subtracted_cutout_shapes: u64,
    pub(crate) keepout_shapes: u64,
    pub(crate) occurrences: u64,
    pub(crate) stackup_items: u64,
    pub(crate) bend_area_items: u64,
}

#[derive(Debug, Clone)]
enum ExtraWireCurve {
    Ellipse {
        center: Point2Mm,
        major_dir: Point2Mm,
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs(NurbsCurve),
}

struct ExtractedCurveSet {
    contours: Vec<Contour2d>,
    extra_wires: Vec<ExtraWireCurve>,
    z_min: f64,
    z_max: f64,
    extrude_solid: bool,
}

struct ResolvedShape {
    shape: EdmdShapeElement,
    model: Option<EdmdGeometricModel>,
    extracted: Option<ExtractedCurveSet>,
    is_keepout: bool,
    is_cutout_classified: bool,
}

struct HostSolid {
    shape_idx: usize,
    contour_idx: usize,
    outer: ClosedLoop2d,
    z_min: f64,
    z_max: f64,
    holes: Vec<ClosedLoop2d>,
}

struct EmitCurveSetCtx<'a> {
    shape_idx: usize,
    host_holes_map: &'a BTreeMap<(usize, usize), Vec<ClosedLoop2d>>,
    label: Option<&'a str>,
    item_geometry_type: Option<&'a str>,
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
    pcurve_seq: usize,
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
            pcurve_seq: 0,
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
            let shapes: Vec<EdmdShapeElement> = self
                .parsed
                .shape_elements
                .values()
                .map(|s| {
                    if let Some(ref mid) = s.defining_shape_id {
                        used_models.insert(mid.clone());
                    }
                    s.clone()
                })
                .collect();
            self.lower_shape_batch(&shapes, None, None, &mut root_def.bodies);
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

        let mut item_by_id: BTreeMap<&str, usize> = BTreeMap::new();
        for (idx, item) in self.parsed.items.iter().enumerate() {
            item_by_id.entry(item.id.as_str()).or_insert(idx);
        }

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

        for (idx, item) in self.parsed.items.iter().enumerate() {
            let def_id = def_ids[idx].clone();
            self.record_item_attributes(&def_id, item);

            let mut item_bodies = Vec::new();
            let mut item_shapes = Vec::new();
            let mut direct_models = Vec::new();
            for shape_ref in &item.shape_refs {
                if let Some(shape) = self.parsed.shape_elements.get(shape_ref) {
                    item_shapes.push(shape.clone());
                } else if let Some(model) = self.parsed.models.get(shape_ref) {
                    direct_models.push(model.clone());
                } else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "item `{}` references unknown shape `{shape_ref}`",
                            item.id
                        )));
                }
            }
            item_shapes.extend(item.inline_shapes.iter().cloned());

            let item_label = item.name.as_deref().or(Some(item.id.as_str()));
            self.lower_shape_batch(
                &item_shapes,
                item_label,
                item.geometry_type.as_deref(),
                &mut item_bodies,
            );
            for model in &direct_models {
                self.lower_geometric_model(
                    model,
                    item_label,
                    item.geometry_type.as_deref(),
                    &mut item_bodies,
                );
            }

            if stackup::is_bend_area(item.geometry_type.as_deref()) {
                let bend = stackup::extract_bend_meta(&item.properties);
                for bid in &item_bodies {
                    self.record_bend_body_attributes(bid, &bend);
                }
            }
            definitions[idx].bodies = item_bodies;
        }

        let mut adjacency: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (parent_idx, item) in self.parsed.items.iter().enumerate() {
            let instances = self.resolve_item_instances(item);
            for inst in instances {
                if inst.invalid_transform {
                    self.losses.push(IdxLossCode::InvalidTransform.note(format!(
                        "instance `{}` on item `{}` carries an invalid, sheared, scaled, or non-finite transformation",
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

    /// Lowers a batch of shape elements attached to one item (or standalone
    /// document root), subtracting qualifying full-depth strictly-contained
    /// pairwise-disjoint `Inverted="true"` cutouts/holes directly into their
    /// enclosing positive solid B-rep.
    fn lower_shape_batch(
        &mut self,
        shapes: &[EdmdShapeElement],
        _item_label: Option<&str>,
        item_geometry_type: Option<&str>,
        out_bodies: &mut Vec<BodyId>,
    ) {
        let mut resolved = Vec::with_capacity(shapes.len());
        for shape in shapes {
            let model = if let Some(ref model_id) = shape.defining_shape_id {
                if let Some(m) = self.parsed.models.get(model_id) {
                    Some(m.clone())
                } else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "shape element `{}` references unknown defining shape `{model_id}`",
                            shape.id.as_deref().unwrap_or("unnamed")
                        )));
                    None
                }
            } else {
                shape.inline_model.clone()
            };

            let extracted = match &model {
                Some(EdmdGeometricModel::CurveSet2d(set)) => Some(self.extract_curve_set(set)),
                _ => None,
            };
            let is_keepout =
                is_keepout_classification(item_geometry_type, shape.shape_element_type.as_deref());
            let is_cutout_classified = shape.inverted
                || is_cutout_classification(
                    item_geometry_type,
                    shape.shape_element_type.as_deref(),
                );
            resolved.push(ResolvedShape {
                shape: shape.clone(),
                model,
                extracted,
                is_keepout,
                is_cutout_classified,
            });
        }

        // Collect candidate positive host solids (non-inverted, non-keepout, non-cutout).
        let mut hosts: Vec<HostSolid> = Vec::new();
        for (shape_idx, entry) in resolved.iter().enumerate() {
            if entry.shape.inverted || entry.is_keepout || entry.is_cutout_classified {
                continue;
            }
            let Some(ref ext) = entry.extracted else {
                continue;
            };
            if !ext.extrude_solid {
                continue;
            }
            for (contour_idx, contour) in ext.contours.iter().enumerate() {
                if let Some(outer) = ClosedLoop2d::from_contour(contour) {
                    hosts.push(HostSolid {
                        shape_idx,
                        contour_idx,
                        outer,
                        z_min: ext.z_min,
                        z_max: ext.z_max,
                        holes: Vec::new(),
                    });
                }
            }
        }

        // Attempt exact through-cutout / through-hole subtraction for each inverted shape.
        let mut subtracted_shapes = vec![false; resolved.len()];
        for (shape_idx, entry) in resolved.iter().enumerate() {
            if !entry.shape.inverted {
                continue;
            }
            let Some(ref ext) = entry.extracted else {
                continue;
            };
            if !ext.extrude_solid || ext.contours.is_empty() || !ext.extra_wires.is_empty() {
                continue;
            }
            let mut assignments: Vec<(usize, ClosedLoop2d)> =
                Vec::with_capacity(ext.contours.len());
            let mut all_valid = true;
            for contour in &ext.contours {
                let Some(hole) = ClosedLoop2d::from_contour(contour) else {
                    all_valid = false;
                    break;
                };
                // Pick the smallest enclosing full-depth host solid.
                let mut best_host: Option<(usize, f64)> = None;
                for (h_idx, host) in hosts.iter().enumerate() {
                    let full_depth = ext.z_min <= host.z_min + BOUND_DEPTH_TOL_MM
                        && ext.z_max >= host.z_max - BOUND_DEPTH_TOL_MM;
                    if !full_depth {
                        continue;
                    }
                    if !host.outer.strictly_contains_loop(&hole) {
                        continue;
                    }
                    let disjoint_existing = host
                        .holes
                        .iter()
                        .all(|existing| existing.strictly_disjoint_from(&hole));
                    let disjoint_pending = assignments
                        .iter()
                        .filter(|(prev_h, _)| *prev_h == h_idx)
                        .all(|(_, prev_hole)| prev_hole.strictly_disjoint_from(&hole));
                    if !disjoint_existing || !disjoint_pending {
                        continue;
                    }
                    let area = host.outer.abs_area();
                    if best_host.is_none_or(|(_, best_area)| area < best_area) {
                        best_host = Some((h_idx, area));
                    }
                }
                if let Some((h_idx, _)) = best_host {
                    assignments.push((h_idx, hole));
                } else {
                    all_valid = false;
                    break;
                }
            }
            if all_valid && !assignments.is_empty() {
                for (h_idx, hole) in assignments {
                    hosts[h_idx].holes.push(hole);
                }
                subtracted_shapes[shape_idx] = true;
            }
        }

        // Index holes by (shape_idx, contour_idx).
        let mut host_holes_map: BTreeMap<(usize, usize), Vec<ClosedLoop2d>> = BTreeMap::new();
        for host in hosts {
            if !host.holes.is_empty() {
                host_holes_map.insert((host.shape_idx, host.contour_idx), host.holes);
            }
        }

        // Emit bodies for each shape element.
        for (shape_idx, entry) in resolved.into_iter().enumerate() {
            if entry.is_cutout_classified {
                self.summary.cutout_shapes = self
                    .summary
                    .cutout_shapes
                    .checked_add(1)
                    .unwrap_or(self.summary.cutout_shapes);
            }
            if entry.is_keepout {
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

            if subtracted_shapes[shape_idx] {
                self.summary.subtracted_cutout_shapes = self
                    .summary
                    .subtracted_cutout_shapes
                    .checked_add(1)
                    .unwrap_or(self.summary.subtracted_cutout_shapes);
                continue;
            }

            if entry.is_cutout_classified {
                self.emit_once(FLAG_CUTOUT_LOSS, || {
                    IdxLossCode::CutoutBooleanPending.note(
                        "subtractive cutout/hole shape elements that cannot be cleanly subtracted as full-depth disjoint through-holes are lowered as distinct bodies",
                    )
                });
            }

            let start_len = out_bodies.len();
            let label = entry.shape.name.as_deref().or(entry.shape.id.as_deref());
            match entry.model {
                Some(EdmdGeometricModel::ExternalModel {
                    id,
                    kind,
                    model_ref,
                }) => {
                    self.losses
                        .push(IdxLossCode::ExternalModelUnresolved.note(format!(
                            "external 3D model `{}` ({kind}, ref `{}`) is not resolved",
                            id.as_deref().unwrap_or("unnamed"),
                            model_ref.as_deref().unwrap_or("unspecified")
                        )));
                }
                Some(EdmdGeometricModel::CurveSet2d(ref set)) => {
                    if let Some(ext) = entry.extracted {
                        self.emit_extracted_curve_set(
                            set,
                            ext,
                            &EmitCurveSetCtx {
                                shape_idx,
                                host_holes_map: &host_holes_map,
                                label,
                                item_geometry_type,
                            },
                            out_bodies,
                        );
                    }
                }
                None => {}
            }

            let new_bodies: Vec<BodyId> = out_bodies[start_len..].to_vec();
            let is_stackup = stackup::is_layer_stackup(item_geometry_type);
            let stackup_meta = if is_stackup {
                Some(stackup::extract_shape_stackup_meta(&entry.shape))
            } else {
                None
            };
            for body_id in &new_bodies {
                if let Some(ref kind) = entry.shape.shape_element_type {
                    self.push_string_attr(
                        AttributeTarget::Body(body_id.clone()),
                        "idx.shape_element_type",
                        kind.clone(),
                    );
                }
                if entry.shape.inverted {
                    self.push_bool_attr(
                        AttributeTarget::Body(body_id.clone()),
                        "idx.inverted",
                        true,
                    );
                }
                if let Some(ref sm) = stackup_meta {
                    self.record_stackup_attributes(AttributeTarget::Body(body_id.clone()), sm);
                }
                for prop in &entry.shape.properties {
                    self.push_string_attr(
                        AttributeTarget::Body(body_id.clone()),
                        &format!("idx.property.{}", prop.key),
                        prop.value.clone(),
                    );
                }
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
                let ext = self.extract_curve_set(set);
                let empty_holes = BTreeMap::new();
                self.emit_extracted_curve_set(
                    set,
                    ext,
                    &EmitCurveSetCtx {
                        shape_idx: 0,
                        host_holes_map: &empty_holes,
                        label,
                        item_geometry_type,
                    },
                    out_bodies,
                );
            }
        }
    }

    fn extract_curve_set(&mut self, set: &CurveSet2d) -> ExtractedCurveSet {
        let mut contours = Vec::new();
        let mut loose_segments = Vec::new();
        let mut extra_wires = Vec::new();
        for cref in &set.curves {
            let mut visited = BTreeSet::new();
            self.collect_curve_ref(
                cref,
                0,
                &mut visited,
                &mut contours,
                &mut loose_segments,
                &mut extra_wires,
            );
        }
        chain_segments_into_contours(loose_segments, &mut contours);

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

        ExtractedCurveSet {
            contours,
            extra_wires,
            z_min,
            z_max,
            extrude_solid,
        }
    }

    fn emit_extracted_curve_set(
        &mut self,
        set: &CurveSet2d,
        ext: ExtractedCurveSet,
        ctx: &EmitCurveSetCtx<'_>,
        out_bodies: &mut Vec<BodyId>,
    ) {
        let EmitCurveSetCtx {
            shape_idx,
            host_holes_map,
            label,
            item_geometry_type,
        } = *ctx;
        let body_label = label
            .or(set.id.as_deref())
            .or(item_geometry_type)
            .map(str::to_owned);

        for (contour_idx, contour) in ext.contours.into_iter().enumerate() {
            if self.body_seq >= MAX_LOWERED_BODIES {
                self.emit_once(FLAG_BODY_CAP_LOSS, || {
                    IdxLossCode::WorkCapped.note(format!(
                        "stopped lowering IDX bodies after {MAX_LOWERED_BODIES} bodies"
                    ))
                });
                break;
            }
            let holes = host_holes_map
                .get(&(shape_idx, contour_idx))
                .map_or(&[][..], Vec::as_slice);
            let hole_count = holes.len();
            let body_id = match contour {
                Contour2d::FullCircle { center, radius } if ext.extrude_solid => {
                    let outer = ClosedLoop2d::FullCircle { center, radius };
                    self.build_solid_via_builder(
                        &outer,
                        holes,
                        ext.z_min,
                        ext.z_max,
                        body_label.clone(),
                    )
                }
                Contour2d::FullCircle { center, radius } => {
                    self.build_circle_wire(center, radius, ext.z_min, body_label.clone())
                }
                Contour2d::ClosedChain(segs) if ext.extrude_solid => {
                    if let Some(outer) =
                        ClosedLoop2d::from_contour(&Contour2d::ClosedChain(segs.clone()))
                    {
                        self.build_solid_via_builder(
                            &outer,
                            holes,
                            ext.z_min,
                            ext.z_max,
                            body_label.clone(),
                        )
                    } else if segs.len() < 2 {
                        self.losses.push(IdxLossCode::DegenerateGeometry.note(
                            "closed contour has fewer than 2 segments and cannot form a solid prism",
                        ));
                        None
                    } else {
                        self.losses.push(IdxLossCode::DegenerateGeometry.note(
                            "closed contour is degenerate or self-intersecting and cannot form a solid prism",
                        ));
                        None
                    }
                }
                Contour2d::ClosedChain(segs) => {
                    self.build_chain_wire(&segs, ext.z_min, true, body_label.clone())
                }
                Contour2d::OpenChain(segs) => {
                    if ext.extrude_solid {
                        self.losses.push(IdxLossCode::OpenContour.note(format!(
                            "CurveSet2d `{}` contains an open contour despite non-zero Z bounds; lowered as wire body",
                            set.id.as_deref().unwrap_or("unnamed")
                        )));
                    }
                    self.build_chain_wire(&segs, ext.z_min, false, body_label.clone())
                }
            };
            if let Some(id) = body_id {
                self.attach_curve_set_attrs(&id, set, item_geometry_type, hole_count);
                out_bodies.push(id);
            }
        }

        for extra in ext.extra_wires {
            if self.body_seq >= MAX_LOWERED_BODIES {
                self.emit_once(FLAG_BODY_CAP_LOSS, || {
                    IdxLossCode::WorkCapped.note(format!(
                        "stopped lowering IDX bodies after {MAX_LOWERED_BODIES} bodies"
                    ))
                });
                break;
            }
            if ext.extrude_solid {
                self.losses.push(IdxLossCode::UnsupportedGeometry.note(format!(
                    "CurveSet2d `{}` contains an ellipse or B-spline curve with non-zero Z bounds; lowered as a 2D wire body",
                    set.id.as_deref().unwrap_or("unnamed")
                )));
            }
            let body_id = match extra {
                ExtraWireCurve::Ellipse {
                    center,
                    major_dir,
                    major_radius,
                    minor_radius,
                } => self.build_ellipse_wire(
                    center,
                    major_dir,
                    major_radius,
                    minor_radius,
                    ext.z_min,
                    body_label.clone(),
                ),
                ExtraWireCurve::Nurbs(nurbs) => self.build_nurbs_wire(nurbs, body_label.clone()),
            };
            if let Some(id) = body_id {
                self.attach_curve_set_attrs(&id, set, item_geometry_type, 0);
                out_bodies.push(id);
            }
        }
    }

    fn attach_curve_set_attrs(
        &mut self,
        id: &BodyId,
        set: &CurveSet2d,
        item_geometry_type: Option<&str>,
        subtracted_holes: usize,
    ) {
        if let Some(gt) = item_geometry_type {
            self.push_string_attr(
                AttributeTarget::Body(id.clone()),
                "idx.geometry_type",
                gt.to_owned(),
            );
        }
        if let Some(lo) = set.lower_bound_mm {
            self.push_float_attr(AttributeTarget::Body(id.clone()), "idx.lower_bound_mm", lo);
        }
        if let Some(hi) = set.upper_bound_mm {
            self.push_float_attr(AttributeTarget::Body(id.clone()), "idx.upper_bound_mm", hi);
        }
        if subtracted_holes > 0 {
            self.push_string_attr(
                AttributeTarget::Body(id.clone()),
                "idx.subtracted_hole_count",
                subtracted_holes.to_string(),
            );
        }
    }

    fn collect_curve_ref(
        &mut self,
        cref: &CurveRef,
        depth: usize,
        visited: &mut BTreeSet<String>,
        contours: &mut Vec<Contour2d>,
        loose_segments: &mut Vec<Seg2d>,
        extra_wires: &mut Vec<ExtraWireCurve>,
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
                    self.collect_curve(
                        curve,
                        depth,
                        visited,
                        contours,
                        loose_segments,
                        extra_wires,
                    );
                } else {
                    self.losses
                        .push(IdxLossCode::UnresolvedReference.note(format!(
                            "curve reference `{id}` does not resolve in `<Body>`"
                        )));
                }
                visited.remove(id);
            }
            CurveRef::Inline(curve) => {
                self.collect_curve(curve, depth, visited, contours, loose_segments, extra_wires);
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
        extra_wires: &mut Vec<ExtraWireCurve>,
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
                match three_point_circle(p1, p2, p3) {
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
            EdmdCurve::Ellipse {
                id,
                center,
                major_axis,
                major_radius_mm,
                minor_radius_mm,
                rotation_deg,
            } => {
                let center_pt = center.as_ref().and_then(|pref| self.resolve_point(pref));
                let r1 = major_radius_mm.filter(|r| r.is_finite() && *r > MIN_CURVE_LENGTH_MM);
                let r2 = minor_radius_mm.filter(|r| r.is_finite() && *r > MIN_CURVE_LENGTH_MM);
                let (Some(center_pt), Some(r1), Some(r2)) = (center_pt, r1, r2) else {
                    self.losses
                        .push(IdxLossCode::DegenerateGeometry.note(format!(
                            "ellipse `{}` is missing a valid center or positive semi-axes",
                            id.as_deref().unwrap_or("unnamed")
                        )));
                    return;
                };
                let base_dir = if let Some(ax) = major_axis {
                    let len = ax.x.hypot(ax.y);
                    if len.is_finite() && len > MIN_CURVE_LENGTH_MM {
                        Point2Mm {
                            x: ax.x / len,
                            y: ax.y / len,
                        }
                    } else {
                        Point2Mm { x: 1.0, y: 0.0 }
                    }
                } else if let Some(deg) = rotation_deg {
                    let (s, c) = deg.to_radians().sin_cos();
                    Point2Mm { x: c, y: s }
                } else {
                    Point2Mm { x: 1.0, y: 0.0 }
                };
                let (major_radius, minor_radius, major_dir) = if r2 > r1 {
                    (
                        r2,
                        r1,
                        Point2Mm {
                            x: -base_dir.y,
                            y: base_dir.x,
                        },
                    )
                } else {
                    (r1, r2, base_dir)
                };
                extra_wires.push(ExtraWireCurve::Ellipse {
                    center: center_pt,
                    major_dir,
                    major_radius,
                    minor_radius,
                });
            }
            EdmdCurve::BSplineCurve {
                id,
                degree,
                control_points,
                knots,
                weights,
                periodic,
            } => {
                let mut pts = Vec::with_capacity(control_points.len());
                for pref in control_points {
                    if let Some(p) = self.resolve_point(pref) {
                        pts.push(Point3::new(p.x, p.y, 0.0));
                    }
                }
                let Some(deg) = *degree else {
                    self.losses
                        .push(IdxLossCode::DegenerateGeometry.note(format!(
                            "B-spline `{}` is missing a valid degree",
                            id.as_deref().unwrap_or("unnamed")
                        )));
                    return;
                };
                let deg_usize = match usize::try_from(deg) {
                    Ok(d) if pts.len() > d => d,
                    _ => {
                        self.losses
                            .push(IdxLossCode::DegenerateGeometry.note(format!(
                                "B-spline `{}` has too few control points for degree {deg}",
                                id.as_deref().unwrap_or("unnamed")
                            )));
                        return;
                    }
                };
                let needed_knots = pts
                    .len()
                    .checked_add(deg_usize)
                    .and_then(|v| v.checked_add(1));
                let knot_vec = if let Some(expected) = needed_knots {
                    if knots.len() == expected {
                        knots.clone()
                    } else if knots.is_empty() {
                        synthesize_clamped_knots(pts.len(), deg_usize)
                    } else {
                        self.losses
                            .push(IdxLossCode::DegenerateGeometry.note(format!(
                                "B-spline `{}` knot count {} does not match expected {expected}",
                                id.as_deref().unwrap_or("unnamed"),
                                knots.len()
                            )));
                        return;
                    }
                } else {
                    return;
                };
                let opt_weights = if weights.len() == pts.len()
                    && weights.iter().all(|w| w.is_finite() && *w > 0.0)
                {
                    Some(weights.clone())
                } else {
                    None
                };
                match NurbsCurve::from_lanes(deg, knot_vec, pts, opt_weights, *periodic) {
                    Ok(nurbs) => extra_wires.push(ExtraWireCurve::Nurbs(nurbs)),
                    Err(err) => {
                        self.losses
                            .push(IdxLossCode::DegenerateGeometry.note(format!(
                                "B-spline `{}` rejected: {err}",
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
                    self.collect_curve_ref(
                        child,
                        next_depth,
                        visited,
                        contours,
                        loose_segments,
                        extra_wires,
                    );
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

    fn build_solid_via_builder(
        &mut self,
        outer: &ClosedLoop2d,
        holes: &[ClosedLoop2d],
        z_min: f64,
        z_max: f64,
        name: Option<String>,
    ) -> Option<BodyId> {
        let mut builder = SolidBuilder {
            ir: self.ir,
            point_seq: &mut self.point_seq,
            vertex_seq: &mut self.vertex_seq,
            curve_seq: &mut self.curve_seq,
            pcurve_seq: &mut self.pcurve_seq,
            edge_seq: &mut self.edge_seq,
            surface_seq: &mut self.surface_seq,
            coedge_seq: &mut self.coedge_seq,
            loop_seq: &mut self.loop_seq,
            face_seq: &mut self.face_seq,
            shell_seq: &mut self.shell_seq,
            region_seq: &mut self.region_seq,
            body_seq: &mut self.body_seq,
        };
        let body_id = builder.build_extruded_solid(outer, holes, z_min, z_max, name)?;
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
        self.build_closed_curve_wire(SolvedCurveGeometry::Circle(circle), name)
    }

    fn build_ellipse_wire(
        &mut self,
        center: Point2Mm,
        major_dir: Point2Mm,
        major_radius: f64,
        minor_radius: f64,
        z: f64,
        name: Option<String>,
    ) -> Option<BodyId> {
        let ellipse = EllipseCurve::try_new(
            Point3::new(center.x, center.y, z),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(major_dir.x, major_dir.y, 0.0),
            major_radius,
            minor_radius,
        )
        .ok()?;
        self.build_closed_curve_wire(SolvedCurveGeometry::Ellipse(ellipse), name)
    }

    fn eval_nurbs_endpoint(&mut self, nurbs: &NurbsCurve, t: f64) -> Option<Point3> {
        let eval = nurbs_curve_point_at(EvaluationAdmission::Standard, nurbs, t);
        match finite_or_refusal(eval) {
            Ok(Some(pt)) => Some(pt.get()),
            Ok(None) => None,
            Err(limit) => {
                self.losses.push(IdxLossCode::WorkCapped.note(format!(
                    "B-spline evaluation hit resource limit ({})",
                    limit.operation
                )));
                None
            }
        }
    }

    fn build_nurbs_wire(&mut self, nurbs: NurbsCurve, name: Option<String>) -> Option<BodyId> {
        let [t0, t1] = nurbs_curve_parameter_domain(&nurbs)?.endpoints();
        let (p0, p1) = (
            self.eval_nurbs_endpoint(&nurbs, t0)?,
            self.eval_nurbs_endpoint(&nurbs, t1)?,
        );
        let gap = (p0.x - p1.x).hypot(p0.y - p1.y).hypot(p0.z - p1.z);
        let is_closed = nurbs.periodic() || gap <= self.ir.tolerances.linear.get();
        let cid = self.push_curve(SolvedCurveGeometry::Nurbs(nurbs))?;
        let eid = if is_closed {
            self.push_closed_edge(cid)?
        } else {
            let v0 = self.push_vertex(p0)?;
            let v1 = self.push_vertex(p1)?;
            self.push_bounded_edge(cid, [t0, t1], v0, v1)?
        };
        self.finish_wire_edge(eid, name)
    }

    fn build_closed_curve_wire(
        &mut self,
        geom: SolvedCurveGeometry,
        name: Option<String>,
    ) -> Option<BodyId> {
        let cid = self.push_curve(geom)?;
        let eid = self.push_closed_edge(cid)?;
        self.finish_wire_edge(eid, name)
    }

    fn finish_wire_edge(&mut self, eid: EdgeId, name: Option<String>) -> Option<BodyId> {
        let body_id = self.next_body_id()?;
        let region_id = self.next_region_id()?;
        let shell_id = self.next_shell_id()?;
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
        if stackup::is_layer_stackup(item.geometry_type.as_deref()) {
            self.summary.stackup_items = self
                .summary
                .stackup_items
                .checked_add(1)
                .unwrap_or(self.summary.stackup_items);
            let meta = stackup::extract_item_stackup_meta(item);
            self.record_stackup_attributes(
                AttributeTarget::ProductDefinition(def_id.clone()),
                &meta,
            );
        }
        if stackup::is_bend_area(item.geometry_type.as_deref()) {
            self.summary.bend_area_items = self
                .summary
                .bend_area_items
                .checked_add(1)
                .unwrap_or(self.summary.bend_area_items);
            let meta = stackup::extract_bend_meta(&item.properties);
            self.record_bend_attributes(AttributeTarget::ProductDefinition(def_id.clone()), &meta);
        }
        for prop in &item.properties {
            self.push_string_attr(
                AttributeTarget::ProductDefinition(def_id.clone()),
                &format!("idx.property.{}", prop.key),
                prop.value.clone(),
            );
        }
    }

    fn record_stackup_attributes(
        &mut self,
        target: AttributeTarget,
        meta: &stackup::StackupLayerMeta,
    ) {
        if let Some(ref v) = meta.layer_name {
            self.push_string_attr(target.clone(), "idx.stackup.layer_name", v.clone());
        }
        if let Some(ref v) = meta.layer_type {
            self.push_string_attr(target.clone(), "idx.stackup.layer_type", v.clone());
        }
        if let Some(ref v) = meta.layer_order {
            self.push_string_attr(target.clone(), "idx.stackup.layer_order", v.clone());
        }
        if let Some(ref v) = meta.material {
            self.push_string_attr(target.clone(), "idx.stackup.material", v.clone());
        }
        if let Some(v) = meta.dielectric_thickness_mm {
            self.push_float_attr(target.clone(), "idx.stackup.dielectric_thickness_mm", v);
        }
        if let Some(v) = meta.copper_thickness_mm {
            self.push_float_attr(target.clone(), "idx.stackup.copper_thickness_mm", v);
        }
        if let Some(v) = meta.total_thickness_mm {
            self.push_float_attr(target.clone(), "idx.stackup.thickness_mm", v);
        }
        if let Some(ref v) = meta.copper_weight {
            self.push_string_attr(target, "idx.stackup.copper_weight", v.clone());
        }
    }

    fn record_bend_attributes(&mut self, target: AttributeTarget, meta: &stackup::BendAreaMeta) {
        if let Some(v) = meta.bend_radius_mm {
            self.push_float_attr(target.clone(), "idx.bend.radius_mm", v);
        }
        if let Some(v) = meta.bend_angle_deg {
            self.push_float_attr(target.clone(), "idx.bend.angle_deg", v);
        }
        if let Some(ref v) = meta.bend_inner_side {
            self.push_string_attr(target.clone(), "idx.bend.inner_side", v.clone());
        }
        if let Some(ref v) = meta.bend_outer_side {
            self.push_string_attr(target.clone(), "idx.bend.outer_side", v.clone());
        }
        if let Some(ref v) = meta.bend_side {
            self.push_string_attr(target.clone(), "idx.bend.side", v.clone());
        }
        if let Some(v) = meta.neutral_factor {
            self.push_float_attr(target, "idx.bend.neutral_factor", v);
        }
    }

    fn record_bend_body_attributes(&mut self, body_id: &BodyId, meta: &stackup::BendAreaMeta) {
        self.record_bend_attributes(AttributeTarget::Body(body_id.clone()), meta);
    }

    fn record_instance_attributes(&mut self, occ_id: &OccurrenceId, inst: &EdmdItemInstance) {
        for prop in &inst.properties {
            self.push_string_attr(
                AttributeTarget::Occurrence(occ_id.clone()),
                &format!("idx.property.{}", prop.key),
                prop.value.clone(),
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

fn synthesize_clamped_knots(pole_count: usize, degree: usize) -> Vec<f64> {
    let mut knots = Vec::new();
    let Some(end_mult) = degree.checked_add(1) else {
        return knots;
    };
    let interior = pole_count.checked_sub(degree).unwrap_or(1);
    knots.extend(std::iter::repeat_n(0.0, end_mult));
    let interior_f = cadmpeg_core::convert::f64_from_index(interior).unwrap_or(1.0);
    for i in 1..interior {
        let i_f = cadmpeg_core::convert::f64_from_index(i).unwrap_or(0.0);
        knots.push(i_f / interior_f);
    }
    knots.extend(std::iter::repeat_n(1.0, end_mult));
    knots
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
    use crate::cutouts::{resolve_arc, signed_loop_area, three_point_circle, ResolvedArc, Seg2d};
    use crate::xml::Point2Mm;
    use std::f64::consts::FRAC_PI_2;

    #[test]
    fn three_point_circle_recovers_center_and_radius() {
        let p1 = Some(Point2Mm { x: 10.0, y: 0.0 });
        let p2 = Some(Point2Mm { x: 0.0, y: 10.0 });
        let p3 = Some(Point2Mm { x: -10.0, y: 0.0 });
        let (center, radius) = three_point_circle(p1, p2, p3).expect("valid circle");
        assert!((center.x - 0.0).abs() < 1e-9);
        assert!((center.y - 0.0).abs() < 1e-9);
        assert!((radius - 10.0).abs() < 1e-9);

        let col = three_point_circle(
            Some(Point2Mm { x: 0.0, y: 0.0 }),
            Some(Point2Mm { x: 5.0, y: 5.0 }),
            Some(Point2Mm { x: 10.0, y: 10.0 }),
        );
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
