// SPDX-License-Identifier: Apache-2.0
//! `SketchUp` document structure conversion into neutral [`CadIr`].
//!
//! Maps product definitions (root, components, groups, images), occurrences
//! with exact inch-to-millimetre affine transforms, tags (layers) with folders,
//! visibility, colour and line styles, typed attribute dictionaries (including
//! dynamic component and classification data), and document-level metadata
//! (units, precision, title, description, geographic location, north, shadow
//! settings, and classification schema names).

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::PI;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, UnitSystem};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, BodyId, Identity, IdentityKey, LayerId,
    OccurrenceId, ProductDefinitionId,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{
    ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind, Storage,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;

use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{
    AttrDict, AttrValue, DefIdx, Definition, DefinitionKind, Instance, InstanceKind,
    LayerFolderIdx, LayerIdx, Rgba, ShadowInfo, SkpModel, SkpTransform, Span,
};

const INCH_TO_MM: f64 = 25.4;
const BODY_ID_PREFIX: &str = "skp:geom:body#d";
const UNTAGGED_LAYER_NAME: &str = "Layer0";
// resource-cap: MAX_ATTR_ARRAY_DEPTH = 2
const MAX_ATTR_ARRAY_DEPTH: usize = 32;
// resource-cap: MAX_GRAPH_STEPS = 4
const MAX_GRAPH_STEPS: usize = 1_000_000;

/// Converts structure data from `model` into `ir`, preserving any preview
/// assets and geometry bodies already populated on `ir`.
pub(crate) fn apply_structure(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    ir.up_axis = Some(UpAxis::Z);

    let mut converter = StructureConverter::new(ctx, model, ir, losses)?;
    converter.build_folders_and_layers()?;
    converter.build_definitions()?;
    converter.assign_bodies();
    converter.build_occurrences()?;
    converter.finalize_definition_kinds();
    converter.emit_document_data()?;
    converter.emit_entity_attributes()?;
    converter.emit_layer_items_and_appearances()?;
    converter.report_summaries();
    sort_structure_arenas(ir);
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
    let mut converter = StructureConverter::new(ctx, model, ir, losses)?;
    for (raw_idx, def) in model.definitions.iter().enumerate() {
        let def_idx = DefIdx::from_usize(raw_idx).unwrap_or(DefIdx::ROOT);
        converter.def_key_by_idx[raw_idx] = Some(ids::definition_key(def_idx, def));
    }
    converter.emit_late_attributes()?;
    if converter.unattached_attr_count > 0 {
        converter
            .losses
            .push(SkpLossCode::AttributeTargetAbsent.note(format!(
                "{} entity attribute container(s) had no matching neutral target",
                converter.unattached_attr_count
            )));
    }
    if converter.nested_array_count > 0 {
        converter
            .losses
            .push(SkpLossCode::AttributeNestedArray.note(format!(
                "{} nested attribute array value(s) serialized as JSON strings",
                converter.nested_array_count
            )));
    }
    if converter.nonfinite_attr_count > 0 {
        converter
            .losses
            .push(SkpLossCode::StructureRecordDamaged.note(format!(
                "{} non-finite numeric attribute value(s) emitted as nil",
                converter.nonfinite_attr_count
            )));
    }
    ir.model
        .attributes
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    Ok(())
}

fn sort_structure_arenas(ir: &mut CadIr) {
    ir.model
        .product_definitions
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .occurrences
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .presentation_layers
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .appearances
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .appearance_bindings
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model
        .attributes
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
}

struct StructureConverter<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    model: &'a SkpModel,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
    work: WorkBudget,

    root_idx: usize,
    def_id_by_idx: Vec<Option<ProductDefinitionId>>,
    def_key_by_idx: Vec<Option<u64>>,
    def_pos_by_id: HashMap<ProductDefinitionId, usize>,
    def_pos_by_key: HashMap<u64, usize>,

    folder_layer_ids: Vec<Option<LayerId>>,
    folder_effective_visible: Vec<bool>,
    tag_layer_ids: Vec<Option<LayerId>>,
    tag_effective_visible: Vec<bool>,
    untagged_layer: Option<LayerIdx>,
    layer_items: BTreeMap<LayerId, Vec<PresentationItem>>,

    existing_appearances: HashSet<AppearanceId>,
    existing_faces: HashSet<String>,
    existing_edges: HashSet<String>,
    existing_curves: HashSet<String>,
    existing_pmi: HashSet<String>,
    existing_drawings: HashSet<String>,
    existing_attr_ids: HashSet<AttributeId>,

    pending_layer_colors: Vec<(LayerId, Rgba, bool)>,
    attr_seq: u64,

    nested_array_count: u64,
    nonfinite_attr_count: u64,
    unmatched_body_count: u64,
    unattached_attr_count: u64,
    graph_capped: bool,
}

impl<'a, 'ctx> StructureConverter<'a, 'ctx> {
    fn new(
        ctx: &'a DecodeContext<'ctx>,
        model: &'a SkpModel,
        ir: &'a mut CadIr,
        losses: &'a mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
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
            existing_pmi,
            existing_drawings,
            existing_attr_ids,
            pending_layer_colors: Vec::new(),
            attr_seq: 0,
            nested_array_count: 0,
            nonfinite_attr_count: 0,
            unmatched_body_count: 0,
            unattached_attr_count: 0,
            graph_capped: false,
        })
    }

    fn build_folders_and_layers(&mut self) -> Result<(), CodecError> {
        let folder_count = self.model.layer_folders.len();
        let is_unnamed_root: Vec<bool> = self
            .model
            .layer_folders
            .iter()
            .map(|folder| folder.name.is_empty() && folder.parent.is_none())
            .collect();
        let mut seen_layer_ids = HashSet::new();
        for (idx, folder) in self.model.layer_folders.iter().enumerate() {
            if is_unnamed_root[idx] {
                continue;
            }
            let key = if folder.entity_id != 0 {
                format!("f{}", folder.entity_id)
            } else {
                format!("fi{idx}")
            };
            let id = LayerId::from(Identity::compose(
                &cadmpeg_ir::identity_namespace!("skp", "folder", "layer"),
                IdentityKey::encode_key_text(&key),
            ));
            if !seen_layer_ids.insert(id.clone()) {
                self.losses
                    .push(SkpLossCode::StructureRecordDamaged.note(format!(
                        "duplicate tag folder entity id {} skipped",
                        folder.entity_id
                    )));
                continue;
            }
            self.folder_layer_ids[idx] = Some(id);
        }

        // Iterative 3-color DFS detects and drops cycle-closing folder parent links in O(F).
        let mut parent_ok: Vec<Option<usize>> = self
            .model
            .layer_folders
            .iter()
            .enumerate()
            .map(|(idx, folder)| {
                if is_unnamed_root[idx] {
                    return None;
                }
                let p = folder.parent?.index();
                if p < folder_count && is_unnamed_root[p] {
                    return None;
                }
                if p == idx || p >= folder_count || self.folder_layer_ids[p].is_none() {
                    if folder.parent.is_some() {
                        self.losses.push(SkpLossCode::LayerFolderCycle.note(format!(
                            "tag folder entity id {} has self or invalid parent link",
                            folder.entity_id
                        )));
                    }
                    return None;
                }
                Some(p)
            })
            .collect();
        let mut color = self
            .ctx
            .alloc_filled(folder_count, 0_u8, "skp.folder-cycle-color")?;
        for start in 0..folder_count {
            if color[start] != 0 || self.folder_layer_ids[start].is_none() {
                continue;
            }
            let mut chain = Vec::new();
            let mut cur = Some(start);
            while let Some(node) = cur {
                if !self.work.charge() {
                    self.graph_capped = true;
                    break;
                }
                if color[node] == 2 {
                    break;
                }
                if color[node] == 1 {
                    if let Some(&prev) = chain.last() {
                        let prev_idx: usize = prev;
                        parent_ok[prev_idx] = None;
                        self.losses.push(SkpLossCode::LayerFolderCycle.note(format!(
                            "tag folder parent cycle broken at folder entity id {}",
                            self.model.layer_folders[prev_idx].entity_id
                        )));
                    }
                    break;
                }
                color[node] = 1;
                chain.push(node);
                cur = parent_ok[node];
            }
            for node in chain {
                color[node] = 2;
            }
        }

        // Compute effective folder visibility (product of own visibility and ancestors).
        let mut vis_state = self
            .ctx
            .alloc_filled(folder_count, 0_u8, "skp.folder-vis-state")?; // 0=unknown, 1=visible, 2=hidden
        for start in 0..folder_count {
            if vis_state[start] != 0 {
                continue;
            }
            let mut chain = Vec::new();
            let mut cur = Some(start);
            let mut ancestor_vis = true;
            while let Some(node) = cur {
                if !self.work.charge() {
                    self.graph_capped = true;
                    break;
                }
                match vis_state[node] {
                    1 => {
                        ancestor_vis = true;
                        break;
                    }
                    2 => {
                        ancestor_vis = false;
                        break;
                    }
                    _ => {
                        chain.push(node);
                        cur = parent_ok[node];
                    }
                }
            }
            let mut eff = ancestor_vis;
            for node in chain.into_iter().rev() {
                eff = eff && self.model.layer_folders[node].visible;
                vis_state[node] = if eff { 1 } else { 2 };
                self.folder_effective_visible[node] = eff;
            }
        }

        for (idx, folder) in self.model.layer_folders.iter().enumerate() {
            let Some(id) = self.folder_layer_ids[idx].clone() else {
                continue;
            };
            let parent = parent_ok[idx].and_then(|p| self.folder_layer_ids[p].clone());
            self.ctx.charge_entities(1, "skp.layer-folder")?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                parent,
                visible: Some(folder.visible),
                ..PresentationLayer::new(id.clone(), folder.name.clone())
            });
            let target = layer_record_target(&id);
            self.push_typed_attr(
                "folder",
                folder.entity_id,
                target.clone(),
                "skp.layer.kind",
                vec![Some(AttributeValue::String("folder".to_owned()))],
            )?;
            if folder.entity_id != 0 {
                self.push_i64_attr(
                    "folder",
                    folder.entity_id,
                    target.clone(),
                    "skp.entity_id",
                    folder.entity_id,
                )?;
            }
            if let Some(pid) = folder.persistent_id {
                self.push_i64_attr(
                    "folder",
                    folder.entity_id,
                    target,
                    "skp.persistent_id",
                    pid.get(),
                )?;
            }
        }

        // `Layer0` or `Untagged` represents the default untagged layer.
        self.untagged_layer = self
            .model
            .layers
            .iter()
            .position(|l| l.name.eq_ignore_ascii_case(UNTAGGED_LAYER_NAME))
            .or_else(|| {
                self.model
                    .layers
                    .iter()
                    .position(|l| l.name.eq_ignore_ascii_case("untagged"))
            })
            .and_then(LayerIdx::from_usize);

        let mut seen_tag_ids = HashSet::new();
        for (idx, layer) in self.model.layers.iter().enumerate() {
            let key = if layer.entity_id != 0 {
                format!("t{}", layer.entity_id)
            } else {
                format!("ti{idx}")
            };
            let id = LayerId::from(Identity::compose(
                &cadmpeg_ir::identity_namespace!("skp", "tag", "layer"),
                IdentityKey::encode_key_text(&key),
            ));
            if !seen_tag_ids.insert(id.clone()) {
                self.losses
                    .push(SkpLossCode::StructureRecordDamaged.note(format!(
                        "duplicate tag entity id {} skipped",
                        layer.entity_id
                    )));
                continue;
            }
            let parent_folder = layer
                .folder
                .map(LayerFolderIdx::index)
                .filter(|&fi| fi < folder_count && self.folder_layer_ids[fi].is_some());
            let parent = parent_folder.and_then(|fi| self.folder_layer_ids[fi].clone());
            let eff_vis =
                layer.visible && parent_folder.is_none_or(|fi| self.folder_effective_visible[fi]);
            self.tag_layer_ids[idx] = Some(id.clone());
            self.tag_effective_visible[idx] = eff_vis;

            self.ctx.charge_entities(1, "skp.layer")?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                parent,
                visible: Some(layer.visible),
                ..PresentationLayer::new(id.clone(), layer.name.clone())
            });

            let target = layer_record_target(&id);
            self.push_typed_attr(
                "tag",
                layer.entity_id,
                target.clone(),
                "skp.layer.kind",
                vec![Some(AttributeValue::String("tag".to_owned()))],
            )?;
            if layer.entity_id != 0 {
                self.push_i64_attr(
                    "tag",
                    layer.entity_id,
                    target.clone(),
                    "skp.entity_id",
                    layer.entity_id,
                )?;
            }
            if let Some(pid) = layer.persistent_id {
                self.push_i64_attr(
                    "tag",
                    layer.entity_id,
                    target.clone(),
                    "skp.persistent_id",
                    pid.get(),
                )?;
            }
            if self.untagged_layer.map(LayerIdx::index) == Some(idx) {
                self.push_typed_attr(
                    "tag",
                    layer.entity_id,
                    target.clone(),
                    "skp.layer.is_untagged",
                    vec![Some(AttributeValue::Boolean(true))],
                )?;
            }
            if self.model.active_layer.map(LayerIdx::index) == Some(idx) {
                self.push_typed_attr(
                    "tag",
                    layer.entity_id,
                    target.clone(),
                    "skp.layer.is_active",
                    vec![Some(AttributeValue::Boolean(true))],
                )?;
            }
            let layer_color = layer.color.or_else(|| {
                layer
                    .material
                    .and_then(|m| self.model.materials.get(m.index()))
                    .and_then(|m| m.color)
            });
            if let Some(rgba) = layer_color {
                self.pending_layer_colors.push((id.clone(), rgba, eff_vis));
            }
            if let Some(ls_idx) = layer.line_style {
                if let Some(ls) = self.model.line_styles.get(ls_idx.index()) {
                    self.push_typed_attr(
                        "tag",
                        layer.entity_id,
                        target.clone(),
                        "skp.layer.line_style.name",
                        vec![Some(AttributeValue::String(ls.name.clone()))],
                    )?;
                    if !ls.pattern.is_empty() {
                        self.push_typed_attr(
                            "tag",
                            layer.entity_id,
                            target.clone(),
                            "skp.layer.line_style.pattern",
                            vec![Some(AttributeValue::String(ls.pattern.clone()))],
                        )?;
                    }
                    if let Some(ws) = ls.width_scale.and_then(FiniteReal::new) {
                        self.push_typed_attr(
                            "tag",
                            layer.entity_id,
                            target.clone(),
                            "skp.layer.line_style.width_scale",
                            vec![Some(AttributeValue::Float(ws))],
                        )?;
                    }
                    if let Some(lsc) = ls.length_scale.and_then(FiniteReal::new) {
                        self.push_typed_attr(
                            "tag",
                            layer.entity_id,
                            target.clone(),
                            "skp.layer.line_style.length_scale",
                            vec![Some(AttributeValue::Float(lsc))],
                        )?;
                    }
                    if let Some(ltype) = ls.line_type {
                        self.push_typed_attr(
                            "tag",
                            layer.entity_id,
                            target.clone(),
                            "skp.layer.line_style.type",
                            vec![Some(AttributeValue::Integer(i64::from(ltype)))],
                        )?;
                    }
                    if ls.user_flag {
                        self.push_typed_attr(
                            "tag",
                            layer.entity_id,
                            target.clone(),
                            "skp.layer.line_style.user_defined",
                            vec![Some(AttributeValue::Boolean(true))],
                        )?;
                    }
                } else {
                    self.losses
                        .push(SkpLossCode::StructureRecordDamaged.note(format!(
                            "tag entity id {} references missing line style index {}",
                            layer.entity_id, ls_idx.0
                        )));
                }
            }
            self.emit_dicts("tag", layer.entity_id, &target, layer.attr_dicts)?;
        }

        Ok(())
    }

    fn build_definitions(&mut self) -> Result<(), CodecError> {
        let root_id = ids::root_definition_id();
        self.root_idx = if let Some(pos) = self
            .ir
            .model
            .product_definitions
            .iter()
            .position(ProductDefinition::is_root)
        {
            pos
        } else {
            self.ctx.charge_entities(1, "skp.root-definition")?;
            let pos = self.ir.model.product_definitions.len();
            self.ir
                .model
                .product_definitions
                .push(ProductDefinition::root(
                    root_id.clone(),
                    ExternalDocument::default(),
                ));
            pos
        };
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
            if def_key == 0 || self.def_pos_by_key.contains_key(&def_key) {
                self.losses
                    .push(SkpLossCode::StructureRecordDamaged.note(format!(
                        "non-root definition with zero or duplicate entity id {} skipped",
                        def.entity_id
                    )));
                continue;
            }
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
            let owner_pos = parse_body_def_key(&body_id)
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
        let mut seen_occ_ids: HashSet<OccurrenceId> = HashSet::new();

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
                if inst.entity_id == 0 {
                    self.losses.push(
                        SkpLossCode::StructureRecordDamaged
                            .note("instance with zero entity id skipped"),
                    );
                    continue;
                }
                let occ_id = ids::occurrence_id(owner_key, inst.entity_id);
                if !seen_occ_ids.insert(occ_id.clone()) {
                    self.losses
                        .push(SkpLossCode::StructureRecordDamaged.note(format!(
                            "duplicate instance entity id {} in definition {} skipped",
                            inst.entity_id, owner_key
                        )));
                    continue;
                }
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
            .alloc_filled(def_count, 0_u8, "skp.def-cycle-color")?; // 0=white, 1=gray, 2=black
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
                stack.push((node, next_inst + 1));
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
        let rows = t.to_affine_rows();
        let scaled = [
            [
                rows[0][0] * s,
                rows[0][1] * s,
                rows[0][2] * s,
                rows[0][3] * s * INCH_TO_MM,
            ],
            [
                rows[1][0] * s,
                rows[1][1] * s,
                rows[1][2] * s,
                rows[1][3] * s * INCH_TO_MM,
            ],
            [
                rows[2][0] * s,
                rows[2][1] * s,
                rows[2][2] * s,
                rows[2][3] * s * INCH_TO_MM,
            ],
        ];
        let out = Transform::affine(scaled);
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

    fn emit_document_data(&mut self) -> Result<(), CodecError> {
        let units_provider = self.model.options_provider("UnitsOptions");
        let length_unit_code = units_provider.and_then(|p| match p.entries.get("LengthUnit") {
            Some(AttrValue::Int32(v)) => Some(*v),
            _ => None,
        });
        let length_symbol = length_unit_code
            .and_then(length_symbol_from_code)
            .or_else(|| {
                self.model
                    .metadata
                    .units_name
                    .as_deref()
                    .and_then(length_symbol_from_name)
            });
        if let Some(symbol) = length_symbol {
            let mut system = UnitSystem::new(symbol);
            system.angle = Some(UnitSymbol::Deg);
            self.ir.model.product_definitions[self.root_idx].units = Some(system);
        } else if length_unit_code.is_some() || self.model.metadata.units_name.is_some() {
            self.losses.push(
                SkpLossCode::UnknownLengthUnit.note(
                    "model declares a length unit code or name outside supported unit symbols",
                ),
            );
        }

        if let Some(title) = self.model.metadata.name.as_deref().and_then(non_empty) {
            self.ir.model.product_definitions[self.root_idx].title = Some(title);
        }
        if let Some(desc) = self
            .model
            .metadata
            .description
            .as_deref()
            .and_then(non_empty)
        {
            self.ir.model.product_definitions[self.root_idx].description = Some(desc);
        }

        // Emit ModelProperties fallback title/description and document-level dicts.
        self.apply_model_properties_title_desc(self.model.model_attr_dicts);
        if let Some(root_def) = self.model.definitions.first() {
            self.apply_model_properties_title_desc(root_def.attr_dicts);
        }
        if let Some(guid) = self
            .model
            .metadata
            .guid
            .or_else(|| self.model.definitions.first().and_then(|d| d.guid))
        {
            self.push_typed_attr(
                "doc",
                0,
                AttributeTarget::Document,
                "skp.guid",
                vec![Some(AttributeValue::String(format_guid_uuid(guid)))],
            )?;
        }
        if let Some(active) = self.model.active_layer {
            if let Some(layer) = self.model.layers.get(active.index()) {
                self.push_typed_attr(
                    "doc",
                    0,
                    AttributeTarget::Document,
                    "skp.active_layer",
                    vec![Some(AttributeValue::String(layer.name.clone()))],
                )?;
            }
        }
        if let Some(provider) = units_provider {
            self.emit_units_options(provider)?;
        }
        if let Some(shadows) = &self.model.shadows {
            self.emit_shadow_info(shadows)?;
        }
        if !self.model.classification_schemas.is_empty() {
            let names: Vec<Option<AttributeValue>> = self
                .model
                .classification_schemas
                .iter()
                .filter_map(|schema| non_empty(&schema.name))
                .map(|name| Some(AttributeValue::String(name)))
                .collect();
            if !names.is_empty() {
                self.push_typed_attr(
                    "doc",
                    0,
                    AttributeTarget::Document,
                    "skp.classification_schemas",
                    names,
                )?;
            }
            let dir_paths: Vec<Option<AttributeValue>> = self
                .model
                .classification_schemas
                .iter()
                .map(|schema| {
                    schema
                        .dir_path
                        .as_deref()
                        .and_then(non_empty)
                        .map(AttributeValue::String)
                })
                .collect();
            if dir_paths.iter().any(Option::is_some) {
                self.push_typed_attr(
                    "doc",
                    0,
                    AttributeTarget::Document,
                    "skp.classification_schema_paths",
                    dir_paths,
                )?;
            }
        }
        self.emit_dicts(
            "model",
            0,
            &AttributeTarget::Document,
            self.model.model_attr_dicts,
        )?;
        if let Some(root_def) = self.model.definitions.first() {
            self.emit_dicts("model", 0, &AttributeTarget::Document, root_def.attr_dicts)?;
        }
        Ok(())
    }

    fn apply_model_properties_title_desc(&mut self, span: Span) {
        for dict in self.model.dicts(span) {
            if dict.name != "ModelProperties" {
                continue;
            }
            for entry in self.model.dict_entries(dict) {
                if let AttrValue::String(text) = &entry.value {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let root = &mut self.ir.model.product_definitions[self.root_idx];
                    if entry.key == "Name" && root.title.is_none() {
                        root.title = Some(text.clone());
                    } else if entry.key == "Description" && root.description.is_none() {
                        root.description = Some(text.clone());
                    }
                }
            }
        }
    }

    fn emit_units_options(
        &mut self,
        provider: &crate::model::OptionsProvider,
    ) -> Result<(), CodecError> {
        for (key, value) in &provider.entries {
            let attr_name = format!("skp.units.{}", snake_key(key));
            let values = match (key.as_str(), value) {
                ("LengthSnapLength", AttrValue::Float64(inches) | AttrValue::Length(inches)) => {
                    match AttributeValue::quantity(inches * INCH_TO_MM, Quantity::LENGTH) {
                        Some(v) => vec![Some(v)],
                        None => {
                            bump(&mut self.nonfinite_attr_count);
                            continue;
                        }
                    }
                }
                ("SnapAngle", AttrValue::Float64(deg)) => {
                    match AttributeValue::quantity(deg * (PI / 180.0), Quantity::ANGLE) {
                        Some(v) => vec![Some(v)],
                        None => {
                            bump(&mut self.nonfinite_attr_count);
                            continue;
                        }
                    }
                }
                _ => self.convert_attr_value(value),
            };
            self.push_typed_attr("doc", 0, AttributeTarget::Document, &attr_name, values)?;
        }
        Ok(())
    }

    fn emit_shadow_info(&mut self, shadows: &ShadowInfo) -> Result<(), CodecError> {
        let target = AttributeTarget::Document;
        if let Some(city) = shadows.city.as_deref().and_then(non_empty) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.city",
                vec![Some(AttributeValue::String(city))],
            )?;
        }
        if let Some(country) = shadows.country.as_deref().and_then(non_empty) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.country",
                vec![Some(AttributeValue::String(country))],
            )?;
        }
        if let Some(lat) = shadows.latitude.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.latitude_deg",
                vec![Some(AttributeValue::Float(lat))],
            )?;
        }
        if let Some(lon) = shadows.longitude.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.longitude_deg",
                vec![Some(AttributeValue::Float(lon))],
            )?;
        }
        if let Some(tz) = shadows.tz_offset_hours.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.tz_offset_hours",
                vec![Some(AttributeValue::Float(tz))],
            )?;
        }
        if let Some(nv) = shadows.north_vector {
            if let Some(vec_val) = AttributeValue::vector(nv) {
                self.push_typed_attr(
                    "doc",
                    0,
                    target.clone(),
                    "skp.location.north_vector",
                    vec![Some(vec_val)],
                )?;
            }
        }
        let north_angle = shadows.north_angle_deg.or_else(|| {
            let [vx, vy, _] = shadows.north_vector?;
            (vx.is_finite() && vy.is_finite() && (vx != 0.0 || vy != 0.0)).then(|| {
                let deg = vx.atan2(vy).to_degrees();
                if deg < 0.0 {
                    deg + 360.0
                } else {
                    deg
                }
            })
        });
        if let Some(angle) = north_angle.and_then(FiniteReal::new) {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.location.north_angle_deg",
                vec![Some(AttributeValue::Float(angle))],
            )?;
        }
        if let Some(t) = shadows.shadow_time {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.shadow.time",
                vec![Some(AttributeValue::Integer(i64::from(t)))],
            )?;
        }
        for (name, flag) in [
            ("skp.shadow.daylight_savings", shadows.daylight_savings),
            ("skp.shadow.display_shadows", shadows.display_shadows),
            ("skp.shadow.display_north", shadows.display_north),
            (
                "skp.shadow.display_on_all_faces",
                shadows.display_on_all_faces,
            ),
            (
                "skp.shadow.display_on_ground_plane",
                shadows.display_on_ground_plane,
            ),
            ("skp.shadow.edges_cast_shadows", shadows.edges_cast_shadows),
            (
                "skp.shadow.use_sun_for_all_shading",
                shadows.use_sun_for_all_shading,
            ),
        ] {
            if let Some(value) = flag {
                self.push_typed_attr(
                    "doc",
                    0,
                    target.clone(),
                    name,
                    vec![Some(AttributeValue::Boolean(value))],
                )?;
            }
        }
        if let Some(light) = shadows.light {
            self.push_typed_attr(
                "doc",
                0,
                target.clone(),
                "skp.shadow.light",
                vec![Some(AttributeValue::Integer(i64::from(light)))],
            )?;
        }
        if let Some(dark) = shadows.dark {
            self.push_typed_attr(
                "doc",
                0,
                target,
                "skp.shadow.dark",
                vec![Some(AttributeValue::Integer(i64::from(dark)))],
            )?;
        }
        Ok(())
    }

    fn emit_entity_attributes(&mut self) -> Result<(), CodecError> {
        for (raw_def, def) in self.model.definitions.iter().enumerate() {
            let Some(def_key) = self.def_key_by_idx[raw_def] else {
                continue;
            };
            for face in &def.faces {
                let fid = ids::face_id(def_key, face.entity_id);
                let present = self.existing_faces.contains(fid.as_str());
                if present {
                    if let Some(layer_idx) = face.layer.or(self.untagged_layer) {
                        if let Some(layer_id) = self
                            .tag_layer_ids
                            .get(layer_idx.index())
                            .and_then(Option::as_ref)
                        {
                            self.layer_items
                                .entry(layer_id.clone())
                                .or_default()
                                .push(PresentationItem::Face { face: fid.clone() });
                        }
                    }
                    self.emit_dicts(
                        "face",
                        face.entity_id,
                        &AttributeTarget::Face(fid),
                        face.attr_dicts,
                    )?;
                } else if !face.attr_dicts.is_empty() {
                    bump(&mut self.unattached_attr_count);
                }
            }
            for edge in &def.edges {
                let eid = ids::edge_id(def_key, edge.entity_id);
                let present = self.existing_edges.contains(eid.as_str());
                if present {
                    if let Some(layer_idx) = edge.layer.or(self.untagged_layer) {
                        if let Some(layer_id) = self
                            .tag_layer_ids
                            .get(layer_idx.index())
                            .and_then(Option::as_ref)
                        {
                            self.layer_items
                                .entry(layer_id.clone())
                                .or_default()
                                .push(PresentationItem::Edge { edge: eid.clone() });
                        }
                    }
                    self.emit_dicts(
                        "edge",
                        edge.entity_id,
                        &AttributeTarget::Edge(eid),
                        edge.attr_dicts,
                    )?;
                } else if !edge.attr_dicts.is_empty() {
                    bump(&mut self.unattached_attr_count);
                }
            }
            for curve in &def.curves {
                if curve.attr_dicts.is_empty() {
                    continue;
                }
                let cid = ids::curve_id(def_key, curve.entity_id);
                if self.existing_curves.contains(cid.as_str()) {
                    self.emit_dicts(
                        "curve",
                        curve.entity_id,
                        &AttributeTarget::Curve(cid),
                        curve.attr_dicts,
                    )?;
                } else {
                    bump(&mut self.unattached_attr_count);
                }
            }
        }
        Ok(())
    }

    fn emit_late_attributes(&mut self) -> Result<(), CodecError> {
        for (raw_def, def) in self.model.definitions.iter().enumerate() {
            let Some(def_key) = self.def_key_by_idx[raw_def] else {
                continue;
            };
            for text in &def.texts {
                if text.attr_dicts.is_empty() {
                    continue;
                }
                let pid = ids::pmi_id("text", def_key, text.entity_id);
                if self.existing_pmi.contains(pid.as_str()) {
                    self.emit_dicts(
                        "text",
                        text.entity_id,
                        &AttributeTarget::Pmi(pid),
                        text.attr_dicts,
                    )?;
                } else {
                    bump(&mut self.unattached_attr_count);
                }
            }
            for dim in &def.dimensions {
                if dim.attr_dicts.is_empty() {
                    continue;
                }
                let sem_pid = ids::pmi_id("dim-sem", def_key, dim.entity_id);
                let pres_pid = ids::pmi_id("dim-pres", def_key, dim.entity_id);
                let target_pid = if self.existing_pmi.contains(sem_pid.as_str()) {
                    Some(sem_pid)
                } else if self.existing_pmi.contains(pres_pid.as_str()) {
                    Some(pres_pid)
                } else {
                    None
                };
                if let Some(pid) = target_pid {
                    self.emit_dicts(
                        "dim",
                        dim.entity_id,
                        &AttributeTarget::Pmi(pid),
                        dim.attr_dicts,
                    )?;
                } else {
                    bump(&mut self.unattached_attr_count);
                }
            }
        }
        for mat in &self.model.materials {
            if mat.attr_dicts.is_empty() {
                continue;
            }
            let app_id = ids::appearance_id(mat.entity_id);
            if self.existing_appearances.contains(&app_id) {
                self.emit_dicts(
                    "mat",
                    mat.entity_id,
                    &AttributeTarget::Record {
                        arena: cadmpeg_core::nonblank_const!("appearances"),
                        id: Identity::from(app_id),
                    },
                    mat.attr_dicts,
                )?;
            } else {
                bump(&mut self.unattached_attr_count);
            }
        }
        for scene in &self.model.scenes {
            if scene.attr_dicts.is_empty() {
                continue;
            }
            let did = ids::drawing_id(scene.entity_id);
            if self.existing_drawings.contains(did.as_str()) {
                self.emit_dicts(
                    "scene",
                    scene.entity_id,
                    &AttributeTarget::Drawing(did),
                    scene.attr_dicts,
                )?;
            } else {
                bump(&mut self.unattached_attr_count);
            }
        }
        Ok(())
    }

    fn emit_layer_items_and_appearances(&mut self) -> Result<(), CodecError> {
        for layer in &mut self.ir.model.presentation_layers {
            if let Some(mut items) = self.layer_items.remove(&layer.id) {
                items.sort();
                items.dedup();
                layer.items = items.into_iter().map(Into::into).collect();
            }
        }

        let colors = std::mem::take(&mut self.pending_layer_colors);
        for (layer_id, rgba, eff_vis) in colors {
            let Some(color) = Color::new(
                f64::from(rgba.r) / 255.0,
                f64::from(rgba.g) / 255.0,
                f64::from(rgba.b) / 255.0,
                f64::from(rgba.a) / 255.0,
            ) else {
                continue;
            };
            let app_id = ids::color_appearance_id(rgba.to_array());
            if self.existing_appearances.insert(app_id.clone()) {
                self.ctx.charge_entities(1, "skp.layer-appearance")?;
                self.ir.model.appearances.push(Appearance::of_color(
                    app_id.clone(),
                    "skp_layer_color",
                    color,
                ));
            }
            let layer_key = layer_id
                .as_str()
                .rsplit_once('#')
                .map_or_else(|| layer_id.as_str(), |(_, key)| key);
            let bind_id = layer_appearance_binding_id(layer_key);
            self.ctx
                .charge_entities(1, "skp.layer-appearance-binding")?;
            let mut binding = AppearanceBinding::new(
                bind_id,
                AppearanceTarget::Record {
                    arena: cadmpeg_core::nonblank_const!("presentation_layers"),
                    id: Identity::from(layer_id),
                },
                app_id,
            );
            binding.visible = Some(eff_vis);
            self.ir.model.appearance_bindings.push(binding);
        }
        Ok(())
    }

    fn emit_dicts(
        &mut self,
        scope: &str,
        owner_id: u64,
        target: &AttributeTarget,
        span: Span,
    ) -> Result<(), CodecError> {
        if span.is_empty() {
            return Ok(());
        }
        let dicts: Vec<&AttrDict> = self.model.dicts(span).iter().collect();
        for dict in dicts {
            let entries = self.model.dict_entries(dict);
            let mut classif_schemas = Vec::new();
            let mut classif_types = Vec::new();
            for entry in entries {
                let attr_name = format!("{}.{}", dict.name, entry.key);
                let values = self.convert_attr_value(&entry.value);
                self.push_typed_attr(scope, owner_id, target.clone(), &attr_name, values)?;

                if dict.name == "AppliedSchemaTypes" {
                    if let AttrValue::String(schema_type) = &entry.value {
                        if !schema_type.trim().is_empty() {
                            classif_schemas.push(Some(AttributeValue::String(entry.key.clone())));
                            classif_types.push(Some(AttributeValue::String(schema_type.clone())));
                        }
                    }
                }
            }
            if !classif_schemas.is_empty() {
                self.push_typed_attr(
                    scope,
                    owner_id,
                    target.clone(),
                    "skp.classification.schema",
                    classif_schemas,
                )?;
                self.push_typed_attr(
                    scope,
                    owner_id,
                    target.clone(),
                    "skp.classification.type",
                    classif_types,
                )?;
            }
        }
        Ok(())
    }

    fn convert_attr_value(&mut self, value: &AttrValue) -> Vec<Option<AttributeValue>> {
        match value {
            AttrValue::Array(span) => {
                let items = self.model.attr_array(*span);
                let has_nested = items.iter().any(|item| matches!(item, AttrValue::Array(_)));
                if has_nested {
                    bump(&mut self.nested_array_count);
                    let mut buf = String::new();
                    self.write_attr_json(value, 0, &mut buf);
                    return vec![Some(AttributeValue::String(buf))];
                }
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(self.convert_scalar_attr(item));
                }
                out
            }
            other => vec![self.convert_scalar_attr(other)],
        }
    }

    fn convert_scalar_attr(&mut self, value: &AttrValue) -> Option<AttributeValue> {
        match value {
            AttrValue::Nil => None,
            AttrValue::Bool(b) => Some(AttributeValue::Boolean(*b)),
            AttrValue::Int32(i) => Some(AttributeValue::Integer(i64::from(*i))),
            AttrValue::Float64(f) => {
                let out = AttributeValue::float(*f);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::Length(inches) => {
                let out = AttributeValue::quantity(inches * INCH_TO_MM, Quantity::LENGTH);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::String(s) => Some(AttributeValue::String(s.clone())),
            AttrValue::Time(t) => Some(AttributeValue::Integer(i64::from(*t))),
            AttrValue::Point3d(p) => {
                let out = AttributeValue::vector(*p);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::Vector3d(v) => {
                let out = AttributeValue::vector(*v);
                if out.is_none() {
                    bump(&mut self.nonfinite_attr_count);
                }
                out
            }
            AttrValue::Array(_) => {
                bump(&mut self.nested_array_count);
                let mut buf = String::new();
                self.write_attr_json(value, 0, &mut buf);
                Some(AttributeValue::String(buf))
            }
        }
    }

    fn write_attr_json(&mut self, value: &AttrValue, depth: usize, out: &mut String) {
        if depth >= MAX_ATTR_ARRAY_DEPTH {
            out.push_str("null");
            return;
        }
        match value {
            AttrValue::Nil => out.push_str("null"),
            AttrValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            AttrValue::Int32(i) => {
                out.push_str(&i.to_string());
            }
            AttrValue::Float64(f) => write_json_number(*f, out),
            AttrValue::Length(inches) => write_json_number(inches * INCH_TO_MM, out),
            AttrValue::String(s) => write_json_string(s, out),
            AttrValue::Time(t) => {
                out.push_str(&t.to_string());
            }
            AttrValue::Point3d([x, y, z]) | AttrValue::Vector3d([x, y, z]) => {
                out.push('[');
                write_json_number(*x, out);
                out.push(',');
                write_json_number(*y, out);
                out.push(',');
                write_json_number(*z, out);
                out.push(']');
            }
            AttrValue::Array(span) => {
                out.push('[');
                let items = self.model.attr_array(*span);
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    self.write_attr_json(item, depth + 1, out);
                }
                out.push(']');
            }
        }
    }

    fn push_i64_attr(
        &mut self,
        scope: &str,
        owner_id: u64,
        target: AttributeTarget,
        name: &str,
        value: u64,
    ) -> Result<(), CodecError> {
        let attr_val = match i64::try_from(value) {
            Ok(v) => AttributeValue::Integer(v),
            Err(_) => AttributeValue::String(value.to_string()),
        };
        self.push_typed_attr(scope, owner_id, target, name, vec![Some(attr_val)])
    }

    fn push_typed_attr(
        &mut self,
        scope: &str,
        owner_id: u64,
        target: AttributeTarget,
        name: &str,
        values: Vec<Option<AttributeValue>>,
    ) -> Result<(), CodecError> {
        let mut id = ids::attribute_id(scope, owner_id, name);
        while self.existing_attr_ids.contains(&id) {
            let seq = self.attr_seq;
            self.attr_seq = self
                .attr_seq
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("skp attribute sequence overflow"))?;
            id = ids::attribute_id(scope, owner_id, &format!("{name}#{seq}"));
        }
        self.existing_attr_ids.insert(id.clone());
        self.ctx.charge_entities(1, "skp.attribute")?;
        self.ir.model.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(id, target.into(), name.to_owned())
        });
        Ok(())
    }

    fn report_summaries(&mut self) {
        if self.graph_capped {
            self.losses.push(
                SkpLossCode::ModelScanCapped
                    .note("structure graph traversal reached its local work cap"),
            );
        }
        if self.nested_array_count > 0 {
            self.losses
                .push(SkpLossCode::AttributeNestedArray.note(format!(
                    "{} nested attribute array value(s) serialized as JSON strings",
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
        if self.unmatched_body_count > 0 {
            self.losses.push(SkpLossCode::StructureRecordDamaged.note(format!(
                "{} geometry body record(s) did not match a definition key and were attached to root",
                self.unmatched_body_count
            )));
        }
        if self.unattached_attr_count > 0 {
            self.losses
                .push(SkpLossCode::AttributeTargetAbsent.note(format!(
                "{} face or edge attribute container(s) had no matching neutral topology entity",
                self.unattached_attr_count
            )));
        }
    }
}

fn bump(counter: &mut u64) {
    if let Some(next) = counter.checked_add(1) {
        *counter = next;
    }
}

fn layer_appearance_binding_id(layer_key: &str) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("skp", "tag", "appearance-binding"),
        IdentityKey::encode_key_text(&format!("layer-{layer_key}")),
    )
}

fn layer_record_target(id: &LayerId) -> AttributeTarget {
    AttributeTarget::Record {
        arena: cadmpeg_core::nonblank_const!("presentation_layers"),
        id: Identity::from(id.clone()),
    }
}

fn non_empty(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_owned())
}

fn format_guid_uuid(bytes: [u8; 16]) -> String {
    // endian-exception: reconstructed-scalar
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    // endian-exception: reconstructed-scalar
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    // endian-exception: reconstructed-scalar
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    format!(
        "{d1:08x}-{d2:04x}-{d3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn parse_body_def_key(body_id: &BodyId) -> Option<u64> {
    let rest = body_id.as_str().strip_prefix(BODY_ID_PREFIX)?;
    let (def_part, _) = rest.split_once("-p")?;
    def_part.parse::<u64>().ok()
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

fn snake_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + 4);
    for (idx, ch) in key.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if idx > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn write_json_number(value: f64, out: &mut String) {
    if value.is_finite() {
        let normalized = value + 0.0;
        out.push_str(&normalized.to_string());
    } else {
        out.push_str("null");
    }
}

fn write_json_string(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                use std::fmt::Write;
                if write!(out, "\\u{:04x}", u32::from(c)).is_err() {
                    break;
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
