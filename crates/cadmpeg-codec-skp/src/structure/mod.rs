// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` document structure conversion into neutral [`CadIr`].
//!
//! Maps product definitions (root, components, groups, images), occurrences
//! with exact inch-to-millimetre affine transforms, tags (layers) with folders,
//! visibility, colour and line styles, typed attribute dictionaries (including
//! dynamic component and classification data), and document-level metadata
//! (units, precision, title, description, geographic location, north, shadow
//! settings, and classification schema names).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attrs;
mod layers;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::ids::{AppearanceId, AttributeId, BodyId, LayerId, ProductDefinitionId};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    format_guid_uuid, AttrValue, DefIdx, Definition, DefinitionKind, Instance, InstanceKind,
    LayerIdx, Rgba, SkpModel, SkpTransform, MM_PER_INCH,
};

// resource-cap: MAX_GRAPH_STEPS = 4
const MAX_GRAPH_STEPS: usize = 1_000_000;
/// Estimated bytes charged per indexed entity string in temporary lookup sets.
const BYTES_PER_INDEX_ID: u64 = 64;

/// Ensures the root [`ProductDefinition`] exists in `ir` and returns its index.
/// This is the single place in the crate that constructs the root definition.
pub(crate) fn ensure_root_definition(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<usize, CodecError> {
    if let Some(pos) = ir
        .model
        .product_definitions
        .iter()
        .position(ProductDefinition::is_root)
    {
        return Ok(pos);
    }
    ctx.charge_entities(1, "skp.root-definition")?;
    let pos = ir.model.product_definitions.len();
    ir.model.product_definitions.push(ProductDefinition::root(
        ids::root_definition_id(),
        ExternalDocument::default(),
    ));
    Ok(pos)
}

/// Resolves the canonical length unit label for `source.attributes["skp.units"]`
/// across both `skp:classic` and `skp:vff`.
pub(crate) fn length_unit_name(model: &SkpModel) -> Option<&'static str> {
    let symbol = resolve_length_symbol(model).0?;
    unit_label(symbol)
}

/// Normalises a raw `meta/meta.dat` unit name to the canonical label used for
/// `source.attributes["skp.units"]` across both families.
pub(crate) fn canonical_unit_name(name: &str) -> Option<&'static str> {
    length_symbol_from_name(name).and_then(unit_label)
}

fn unit_label(symbol: UnitSymbol) -> Option<&'static str> {
    match symbol {
        UnitSymbol::In => Some("Inches"),
        UnitSymbol::Ft => Some("Feet"),
        UnitSymbol::Mm => Some("Millimeters"),
        UnitSymbol::Cm => Some("Centimeters"),
        UnitSymbol::M => Some("Meters"),
        UnitSymbol::Yd => Some("Yards"),
        _ => None,
    }
}

pub(super) fn resolve_length_symbol(model: &SkpModel) -> (Option<UnitSymbol>, bool) {
    let units_provider = model.options_provider("UnitsOptions");
    let length_unit_code = units_provider.and_then(|p| match p.entries.get("LengthUnit") {
        Some(AttrValue::Int32(v)) => Some(*v),
        _ => None,
    });
    let symbol = length_unit_code
        .and_then(length_symbol_from_code)
        .or_else(|| {
            model
                .metadata
                .units_name
                .as_deref()
                .and_then(length_symbol_from_name)
        });
    let declared = length_unit_code.is_some() || model.metadata.units_name.is_some();
    (symbol, declared)
}

/// Converts structure data from `model` into `ir`, preserving any preview
/// assets and geometry bodies already populated on `ir`.
pub(crate) fn apply_structure(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    ir.up_axis = Some(UpAxis::Z);

    let mut converter = StructureConverter::for_structure(ctx, model, ir, losses)?;
    converter.build_folders_and_layers()?;
    converter.build_definitions()?;
    converter.assign_bodies();
    converter.build_occurrences()?;
    converter.finalize_definition_kinds();
    converter.emit_document_data()?;
    converter.emit_entity_attributes()?;
    converter.emit_layer_items_and_appearances()?;
    converter.report_summaries();
    Ok(())
}

/// Emits attribute dictionaries for entities created after `apply_structure`
/// (PMI texts and dimensions from `notes`, material appearances from `looks`,
/// and scene drawings from `notes`). Reports `AttributeTargetAbsent` only for
/// entities that remain absent after those stages run.
pub(crate) fn emit_late_entity_attributes(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if !has_late_attr_dicts(model) {
        return Ok(());
    }
    let mut converter = StructureConverter::for_late_attributes(ctx, model, ir, losses)?;
    for (raw_idx, def) in model.definitions.iter().enumerate() {
        let def_idx = DefIdx::from_usize(raw_idx).unwrap_or(DefIdx::ROOT);
        converter.def_key_by_idx[raw_idx] = Some(ids::definition_key(def_idx, def));
    }
    converter.emit_late_attributes()?;
    converter.report_late_summaries();
    Ok(())
}

fn has_late_attr_dicts(model: &SkpModel) -> bool {
    model.materials.iter().any(|m| !m.attr_dicts.is_empty())
        || model.scenes.iter().any(|s| !s.attr_dicts.is_empty())
        || model.definitions.iter().any(|d| {
            d.texts.iter().any(|t| !t.attr_dicts.is_empty())
                || d.dimensions.iter().any(|dim| !dim.attr_dicts.is_empty())
        })
}

pub(super) struct StructureConverter<'a, 'ctx> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) model: &'a SkpModel,
    pub(super) ir: &'a mut CadIr,
    pub(super) losses: &'a mut Vec<LossNote>,
    pub(super) work: WorkBudget,

    pub(super) root_idx: usize,
    pub(super) def_id_by_idx: Vec<Option<ProductDefinitionId>>,
    pub(super) def_key_by_idx: Vec<Option<u64>>,
    pub(super) def_pos_by_id: HashMap<ProductDefinitionId, usize>,
    pub(super) def_pos_by_key: HashMap<u64, usize>,

    pub(super) folder_layer_ids: Vec<Option<LayerId>>,
    pub(super) folder_effective_visible: Vec<bool>,
    pub(super) tag_layer_ids: Vec<Option<LayerId>>,
    pub(super) tag_effective_visible: Vec<bool>,
    pub(super) untagged_layer: Option<LayerIdx>,
    pub(super) layer_items: BTreeMap<LayerId, Vec<PresentationItem>>,

    pub(super) existing_appearances: HashSet<AppearanceId>,
    pub(super) existing_faces: HashSet<String>,
    pub(super) existing_edges: HashSet<String>,
    pub(super) existing_curves: HashSet<String>,
    pub(super) existing_pmi: HashSet<String>,
    pub(super) existing_drawings: HashSet<String>,
    pub(super) existing_attr_ids: HashSet<AttributeId>,

    pub(super) pending_layer_colors: Vec<(LayerId, Rgba, bool)>,
    pub(super) attr_seq: u64,

    pub(super) nested_array_count: u64,
    pub(super) nested_array_truncated_count: u64,
    pub(super) nonfinite_attr_count: u64,
    pub(super) unmatched_body_count: u64,
    pub(super) unattached_attr_count: u64,
    pub(super) graph_capped: bool,
}

impl<'a, 'ctx> StructureConverter<'a, 'ctx> {
    fn for_structure(
        ctx: &'a DecodeContext<'ctx>,
        model: &'a SkpModel,
        ir: &'a mut CadIr,
        losses: &'a mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        let index_count = ir
            .model
            .appearances
            .len()
            .checked_add(ir.geometry.faces.len())
            .and_then(|n| n.checked_add(ir.geometry.edges.len()))
            .and_then(|n| n.checked_add(ir.geometry.curves.len()))
            .and_then(|n| n.checked_add(ir.model.attributes.len()))
            .ok_or_else(|| CodecError::Malformed("structure index count overflow".to_owned()))?;
        charge_index_bytes(ctx, index_count, "skp.structure-index")?;

        let existing_appearances = ir
            .model
            .appearances
            .iter()
            .map(|app| app.id.clone())
            .collect();
        let existing_faces = ir
            .geometry
            .faces
            .iter()
            .map(|f| f.id.as_str().to_owned())
            .collect();
        let existing_edges = ir
            .geometry
            .edges
            .iter()
            .map(|e| e.id.as_str().to_owned())
            .collect();
        let existing_curves = ir
            .geometry
            .curves
            .iter()
            .map(|c| c.id.as_str().to_owned())
            .collect();
        let existing_attr_ids = ir.model.attributes.iter().map(|a| a.id.clone()).collect();
        let def_len = model.definitions.len();
        let folder_len = model.layer_folders.len();
        let tag_len = model.layers.len();
        Ok(Self {
            ctx,
            model,
            ir,
            losses,
            work: WorkBudget::new(MAX_GRAPH_STEPS),
            root_idx: 0,
            def_id_by_idx: ctx.alloc_filled(def_len, None, "skp.def-id-map")?,
            def_key_by_idx: ctx.alloc_filled(def_len, None, "skp.def-key-map")?,
            def_pos_by_id: HashMap::new(),
            def_pos_by_key: HashMap::new(),
            folder_layer_ids: ctx.alloc_filled(folder_len, None, "skp.folder-id-map")?,
            folder_effective_visible: ctx.alloc_filled(folder_len, true, "skp.folder-vis-map")?,
            tag_layer_ids: ctx.alloc_filled(tag_len, None, "skp.tag-id-map")?,
            tag_effective_visible: ctx.alloc_filled(tag_len, true, "skp.tag-vis-map")?,
            untagged_layer: None,
            layer_items: BTreeMap::new(),
            existing_appearances,
            existing_faces,
            existing_edges,
            existing_curves,
            existing_pmi: HashSet::new(),
            existing_drawings: HashSet::new(),
            existing_attr_ids,
            pending_layer_colors: Vec::new(),
            attr_seq: 0,
            nested_array_count: 0,
            nested_array_truncated_count: 0,
            nonfinite_attr_count: 0,
            unmatched_body_count: 0,
            unattached_attr_count: 0,
            graph_capped: false,
        })
    }

    fn for_late_attributes(
        ctx: &'a DecodeContext<'ctx>,
        model: &'a SkpModel,
        ir: &'a mut CadIr,
        losses: &'a mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        let index_count = ir
            .model
            .appearances
            .len()
            .checked_add(ir.model.pmi.len())
            .and_then(|n| n.checked_add(ir.model.drawings.len()))
            .and_then(|n| n.checked_add(ir.model.attributes.len()))
            .ok_or_else(|| {
                CodecError::Malformed("late attribute index count overflow".to_owned())
            })?;
        charge_index_bytes(ctx, index_count, "skp.late-attr-index")?;

        let existing_appearances = ir
            .model
            .appearances
            .iter()
            .map(|app| app.id.clone())
            .collect();
        let existing_pmi = ir
            .model
            .pmi
            .iter()
            .map(|p| p.id.as_str().to_owned())
            .collect();
        let existing_drawings = ir
            .model
            .drawings
            .iter()
            .map(|d| d.id.as_str().to_owned())
            .collect();
        let existing_attr_ids = ir.model.attributes.iter().map(|a| a.id.clone()).collect();
        let def_len = model.definitions.len();
        Ok(Self {
            ctx,
            model,
            ir,
            losses,
            work: WorkBudget::new(MAX_GRAPH_STEPS),
            root_idx: 0,
            def_id_by_idx: Vec::new(),
            def_key_by_idx: ctx.alloc_filled(def_len, None, "skp.def-key-map")?,
            def_pos_by_id: HashMap::new(),
            def_pos_by_key: HashMap::new(),
            folder_layer_ids: Vec::new(),
            folder_effective_visible: Vec::new(),
            tag_layer_ids: Vec::new(),
            tag_effective_visible: Vec::new(),
            untagged_layer: None,
            layer_items: BTreeMap::new(),
            existing_appearances,
            existing_faces: HashSet::new(),
            existing_edges: HashSet::new(),
            existing_curves: HashSet::new(),
            existing_pmi,
            existing_drawings,
            existing_attr_ids,
            pending_layer_colors: Vec::new(),
            attr_seq: 0,
            nested_array_count: 0,
            nested_array_truncated_count: 0,
            nonfinite_attr_count: 0,
            unmatched_body_count: 0,
            unattached_attr_count: 0,
            graph_capped: false,
        })
    }

    fn build_definitions(&mut self) -> Result<(), CodecError> {
        self.root_idx = ensure_root_definition(self.ctx, self.ir)?;
        let actual_root_id = self.ir.model.product_definitions[self.root_idx].id.clone();
        self.def_pos_by_id
            .insert(actual_root_id.clone(), self.root_idx);
        self.def_pos_by_key.insert(0, self.root_idx);

        if let Some(root_def) = self.model.definitions.first() {
            self.def_id_by_idx[0] = Some(actual_root_id);
            self.def_key_by_idx[0] = Some(0);
            let title = non_empty(&root_def.name);
            let desc = non_empty(&root_def.description);
            if self.ir.model.product_definitions[self.root_idx]
                .title
                .is_none()
            {
                self.ir.model.product_definitions[self.root_idx].title = title;
            }
            if self.ir.model.product_definitions[self.root_idx]
                .description
                .is_none()
            {
                self.ir.model.product_definitions[self.root_idx].description = desc;
            }
        }

        for (raw_idx, def) in self.model.definitions.iter().enumerate().skip(1) {
            if def.kind == DefinitionKind::Root {
                continue;
            }
            let def_idx = DefIdx::from_usize(raw_idx).unwrap_or(DefIdx::ROOT);
            let def_key = ids::definition_key(def_idx, def);
            let id = ids::definition_id(def_key);
            let kind = match def.kind {
                DefinitionKind::Component => ProductDefinitionKind::Part,
                DefinitionKind::Group => ProductDefinitionKind::Group,
                DefinitionKind::Image => ProductDefinitionKind::Object,
                DefinitionKind::Root => continue,
            };
            let mut pd = ProductDefinition::new(id.clone(), Storage::Embedded);
            pd.kind = Some(kind);
            pd.source_name = non_empty(&def.name);
            pd.description = non_empty(&def.description);

            self.ctx.charge_entities(1, "skp.product-definition")?;
            let pos = self.ir.model.product_definitions.len();
            self.ir.model.product_definitions.push(pd);
            self.def_id_by_idx[raw_idx] = Some(id.clone());
            self.def_key_by_idx[raw_idx] = Some(def_key);
            self.def_pos_by_id.insert(id.clone(), pos);
            self.def_pos_by_key.insert(def_key, pos);

            let target = AttributeTarget::ProductDefinition(id);
            self.emit_definition_metadata(def, def_key, &target)?;
            self.emit_dicts("def", def_key, &target, def.attr_dicts)?;
        }

        Ok(())
    }

    fn emit_definition_metadata(
        &mut self,
        def: &Definition,
        def_key: u64,
        target: &AttributeTarget,
    ) -> Result<(), CodecError> {
        let kind_str = match def.kind {
            DefinitionKind::Root => "root",
            DefinitionKind::Component => "component",
            DefinitionKind::Group => "group",
            DefinitionKind::Image => "image",
        };
        self.push_typed_attr(
            "def",
            def_key,
            target.clone(),
            "skp.definition.kind",
            vec![Some(AttributeValue::String(kind_str.to_owned()))],
        )?;
        self.push_i64_attr(
            "def",
            def_key,
            target.clone(),
            "skp.entity_id",
            def.entity_id,
        )?;
        if let Some(pid) = def.persistent_id {
            self.push_i64_attr(
                "def",
                def_key,
                target.clone(),
                "skp.persistent_id",
                pid.get(),
            )?;
        }
        if let Some(guid) = def.guid {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.guid",
                vec![Some(AttributeValue::String(format_guid_uuid(guid)))],
            )?;
        }
        if def.internal {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.definition.internal",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        if let Some(ts) = def.load_time {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.definition.load_time",
                vec![Some(AttributeValue::Integer(i64::from(ts)))],
            )?;
        }
        if let Some(path) = def.path.as_deref().and_then(non_empty) {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.definition.source_path",
                vec![Some(AttributeValue::String(path))],
            )?;
        }
        let b = def.behaviour;
        if b.snap_to != 0 {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.behaviour.snap_to",
                vec![Some(AttributeValue::Integer(i64::from(b.snap_to)))],
            )?;
        }
        if b.no_scale_mask != 0 {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.behaviour.no_scale_mask",
                vec![Some(AttributeValue::Integer(i64::from(b.no_scale_mask)))],
            )?;
        }
        if b.cuts_opening() {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.behaviour.cuts_opening",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        if b.is_2d() {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.behaviour.is_2d",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        if b.always_face_camera() {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.behaviour.always_face_camera",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        if b.shadows_face_sun() {
            self.push_typed_attr(
                "def",
                def_key,
                target.clone(),
                "skp.behaviour.shadows_face_sun",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        Ok(())
    }

    fn assign_bodies(&mut self) {
        let mut already_owned: HashSet<BodyId> = HashSet::new();
        for pd in &self.ir.model.product_definitions {
            for body_id in pd.listed_bodies() {
                already_owned.insert(body_id.clone());
            }
        }
        let body_ids: Vec<BodyId> = self
            .ir
            .geometry
            .bodies
            .iter()
            .map(|b| b.id.clone())
            .filter(|id| !already_owned.contains(id))
            .collect();
        for body_id in body_ids {
            let owner_pos = ids::parse_body_def_key(&body_id)
                .and_then(|key| self.def_pos_by_key.get(&key).copied())
                .unwrap_or_else(|| {
                    bump(&mut self.unmatched_body_count);
                    self.root_idx
                });
            self.ir.model.product_definitions[owner_pos]
                .bodies
                .push(body_id);
        }
    }

    fn build_occurrences(&mut self) -> Result<(), CodecError> {
        let def_count = self.model.definitions.len();
        let cycle_edges = self.find_cycle_edges(def_count)?;

        for (owner_raw, def) in self.model.definitions.iter().enumerate() {
            let (Some(owner_id), Some(owner_key)) = (
                self.def_id_by_idx[owner_raw].clone(),
                self.def_key_by_idx[owner_raw],
            ) else {
                continue;
            };
            let Some(&owner_pos) = self.def_pos_by_id.get(&owner_id) else {
                continue;
            };

            for (inst_raw, inst) in def.instances.iter().enumerate() {
                let target_raw = inst.definition.index();
                if target_raw == 0
                    || target_raw >= def_count
                    || self.def_id_by_idx[target_raw].is_none()
                {
                    self.losses
                        .push(SkpLossCode::InstanceDefinitionMissing.note(format!(
                            "instance entity id {} references missing or root definition",
                            inst.entity_id
                        )));
                    continue;
                }
                if cycle_edges.contains(&(owner_raw, inst_raw)) {
                    self.losses
                        .push(SkpLossCode::InstanceCycleSkipped.note(format!(
                            "instance entity id {} skipped to break definition placement cycle",
                            inst.entity_id
                        )));
                    continue;
                }
                let occ_id = ids::occurrence_id(owner_key, inst.entity_id);
                let Some(proto_id) = self.def_id_by_idx[target_raw].clone() else {
                    continue;
                };
                let transform = self.convert_transform(inst.entity_id, inst.transform);
                let visible = Some(self.instance_visible(inst));

                let mut occ = Occurrence::new(occ_id.clone(), proto_id, transform);
                occ.visible = visible;
                occ.name = inst.name.as_deref().and_then(non_empty);

                self.ctx.charge_entities(1, "skp.occurrence")?;
                self.ir.model.occurrences.push(occ);
                self.ir.model.product_definitions[owner_pos]
                    .occurrences
                    .push(occ_id.clone());

                let assigned_layer = inst.layer.or(self.untagged_layer);
                if let Some(layer_idx) = assigned_layer {
                    if let Some(layer_id) = self
                        .tag_layer_ids
                        .get(layer_idx.index())
                        .and_then(Option::as_ref)
                    {
                        self.layer_items.entry(layer_id.clone()).or_default().push(
                            PresentationItem::Occurrence {
                                occurrence: occ_id.clone(),
                            },
                        );
                    }
                }

                let target = AttributeTarget::Occurrence(occ_id);
                self.emit_instance_metadata(inst, owner_key, &target)?;
                self.emit_dicts("inst", inst.entity_id, &target, inst.attr_dicts)?;
            }
        }
        Ok(())
    }

    /// Single-pass O(V + E) iterative 3-color DFS returning all back-edges
    /// `(owner_def_idx, inst_idx)` whose omission makes the definition graph acyclic.
    fn find_cycle_edges(
        &mut self,
        def_count: usize,
    ) -> Result<HashSet<(usize, usize)>, CodecError> {
        let mut back_edges = HashSet::new();
        let mut color = self
            .ctx
            .alloc_filled(def_count, 0_u8, "skp.def-cycle-color")?;
        let mut stack: Vec<(usize, usize)> = Vec::new();

        for start in 0..def_count {
            if color[start] != 0 || self.def_id_by_idx[start].is_none() {
                continue;
            }
            color[start] = 1;
            stack.push((start, 0));
            while let Some((node, next_inst)) = stack.pop() {
                if !self.work.charge() {
                    self.graph_capped = true;
                    color[node] = 2;
                    continue;
                }
                let insts = &self.model.definitions[node].instances;
                if next_inst >= insts.len() {
                    color[node] = 2;
                    continue;
                }
                let next = next_inst
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("skp cycle dfs index overflow".into()))?;
                stack.push((node, next));
                let target = insts[next_inst].definition.index();
                if target == 0 || target >= def_count || self.def_id_by_idx[target].is_none() {
                    continue;
                }
                match color[target] {
                    1 => {
                        back_edges.insert((node, next_inst));
                    }
                    0 => {
                        color[target] = 1;
                        stack.push((target, 0));
                    }
                    _ => {}
                }
            }
        }
        Ok(back_edges)
    }

    fn convert_transform(&mut self, entity_id: u64, t: SkpTransform) -> Option<Transform> {
        let s = t.w_scale;
        if !s.is_finite() || s == 0.0 {
            self.losses
                .push(SkpLossCode::InstanceTransformInvalid.note(format!(
                    "instance entity id {entity_id} has zero or non-finite scale term"
                )));
            return None;
        }
        let mut rows = t.to_affine_rows_normalized();
        for row in &mut rows {
            row[3] *= MM_PER_INCH;
        }
        let out = Transform::affine(rows);
        if out.is_none() {
            self.losses
                .push(SkpLossCode::InstanceTransformInvalid.note(format!(
                    "instance entity id {entity_id} transform produced non-finite coefficients"
                )));
        }
        out
    }

    fn instance_visible(&self, inst: &Instance) -> bool {
        if inst.flags.is_hidden() {
            return false;
        }
        let Some(layer_idx) = inst.layer.or(self.untagged_layer) else {
            return true;
        };
        self.tag_effective_visible
            .get(layer_idx.index())
            .copied()
            .unwrap_or(true)
    }

    fn emit_instance_metadata(
        &mut self,
        inst: &Instance,
        _owner_key: u64,
        target: &AttributeTarget,
    ) -> Result<(), CodecError> {
        let kind_str = match inst.kind {
            InstanceKind::Component => "component",
            InstanceKind::Group => "group",
            InstanceKind::Image => "image",
        };
        self.push_typed_attr(
            "inst",
            inst.entity_id,
            target.clone(),
            "skp.instance.kind",
            vec![Some(AttributeValue::String(kind_str.to_owned()))],
        )?;
        self.push_i64_attr(
            "inst",
            inst.entity_id,
            target.clone(),
            "skp.entity_id",
            inst.entity_id,
        )?;
        if let Some(pid) = inst.persistent_id {
            self.push_i64_attr(
                "inst",
                inst.entity_id,
                target.clone(),
                "skp.persistent_id",
                pid.get(),
            )?;
        }
        if let Some(guid) = inst.guid {
            self.push_typed_attr(
                "inst",
                inst.entity_id,
                target.clone(),
                "skp.guid",
                vec![Some(AttributeValue::String(format_guid_uuid(guid)))],
            )?;
        }
        if inst.flags.is_hidden() {
            self.push_typed_attr(
                "inst",
                inst.entity_id,
                target.clone(),
                "skp.instance.hidden",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        if inst.flags.is_locked() {
            self.push_typed_attr(
                "inst",
                inst.entity_id,
                target.clone(),
                "skp.instance.locked",
                vec![Some(AttributeValue::Boolean(true))],
            )?;
        }
        Ok(())
    }

    fn finalize_definition_kinds(&mut self) {
        for pd in &mut self.ir.model.product_definitions {
            if !pd.occurrences.is_empty()
                && (pd.is_root() || pd.kind == Some(ProductDefinitionKind::Part))
            {
                pd.kind = Some(ProductDefinitionKind::Assembly);
            } else if pd.is_root() && pd.kind.is_none() {
                pd.kind = Some(ProductDefinitionKind::Part);
            }
        }
    }

    fn report_summaries(&mut self) {
        if self.graph_capped {
            self.losses.push(
                SkpLossCode::ModelScanCapped
                    .note("structure graph traversal reached its local work cap"),
            );
        }
        self.report_attr_summaries(
            "face or edge attribute container(s) had no matching neutral topology entity",
        );
        if self.unmatched_body_count > 0 {
            self.losses.push(SkpLossCode::StructureRecordDamaged.note(format!(
                "{} geometry body record(s) did not match a definition key and were attached to root",
                self.unmatched_body_count
            )));
        }
    }

    fn report_late_summaries(&mut self) {
        self.report_attr_summaries("entity attribute container(s) had no matching neutral target");
    }

    fn report_attr_summaries(&mut self, unattached_label: &str) {
        if self.unattached_attr_count > 0 {
            self.losses.push(
                SkpLossCode::AttributeTargetAbsent
                    .note(format!("{} {unattached_label}", self.unattached_attr_count)),
            );
        }
        if self.nested_array_count > 0 {
            let suffix = if self.nested_array_truncated_count > 0 {
                format!(
                    " ({} truncated at JSON byte or node cap)",
                    self.nested_array_truncated_count
                )
            } else {
                String::new()
            };
            self.losses
                .push(SkpLossCode::AttributeNestedArray.note(format!(
                    "{} nested attribute array value(s) serialized as JSON strings{suffix}",
                    self.nested_array_count
                )));
        }
        if self.nonfinite_attr_count > 0 {
            self.losses
                .push(SkpLossCode::StructureRecordDamaged.note(format!(
                    "{} non-finite numeric attribute value(s) emitted as nil",
                    self.nonfinite_attr_count
                )));
        }
    }
}

fn charge_index_bytes(
    ctx: &DecodeContext<'_>,
    count: usize,
    op: &'static str,
) -> Result<(), CodecError> {
    if count == 0 {
        return Ok(());
    }
    let bytes = u64_from_index(count)
        .checked_mul(BYTES_PER_INDEX_ID)
        .ok_or_else(|| {
            CodecError::Malformed("structure index byte estimate overflow".to_owned())
        })?;
    ctx.retain_bytes(bytes, op)
}

pub(super) fn bump(counter: &mut u64) {
    if let Some(next) = counter.checked_add(1) {
        *counter = next;
    }
}

pub(super) fn non_empty(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_owned())
}

fn length_symbol_from_code(code: i32) -> Option<UnitSymbol> {
    match code {
        0 => Some(UnitSymbol::In),
        1 => Some(UnitSymbol::Ft),
        2 => Some(UnitSymbol::Mm),
        3 => Some(UnitSymbol::Cm),
        4 => Some(UnitSymbol::M),
        5 => Some(UnitSymbol::Yd),
        _ => None,
    }
}

fn length_symbol_from_name(name: &str) -> Option<UnitSymbol> {
    match name {
        "Inches" | "Inch" => Some(UnitSymbol::In),
        "Feet" | "Foot" => Some(UnitSymbol::Ft),
        "Millimeter" | "Millimeters" => Some(UnitSymbol::Mm),
        "Centimeter" | "Centimeters" => Some(UnitSymbol::Cm),
        "Meter" | "Meters" => Some(UnitSymbol::M),
        "Yard" | "Yards" => Some(UnitSymbol::Yd),
        _ => None,
    }
}
