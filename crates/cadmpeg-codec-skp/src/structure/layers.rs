// SPDX-License-Identifier: Apache-2.0
//! Tag folders, tags (layers), effective visibility, and layer color bindings.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::ids::{Identity, LayerId};
use cadmpeg_ir::presentation::PresentationLayer;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;

use super::StructureConverter;
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::{LayerFolderIdx, LayerIdx};

const UNTAGGED_LAYER_NAME: &str = "Layer0";

impl StructureConverter<'_, '_> {
    pub(super) fn build_folders_and_layers(&mut self) -> Result<(), CodecError> {
        let folder_count = self.model.layer_folders.len();
        let is_unnamed_root: Vec<bool> = self
            .model
            .layer_folders
            .iter()
            .map(|folder| folder.name.trim().is_empty() && folder.parent.is_none())
            .collect();
        for (idx, folder) in self.model.layer_folders.iter().enumerate() {
            if is_unnamed_root[idx] {
                continue;
            }
            self.folder_layer_ids[idx] = Some(ids::folder_layer_id(folder.entity_id));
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
            let mut chain: Vec<usize> = Vec::new();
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
                        parent_ok[prev] = None;
                        self.losses.push(SkpLossCode::LayerFolderCycle.note(format!(
                            "tag folder parent cycle broken at folder entity id {}",
                            self.model.layer_folders[prev].entity_id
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
            .alloc_filled(folder_count, 0_u8, "skp.folder-vis-state")?;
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
            self.push_i64_attr(
                "folder",
                folder.entity_id,
                target.clone(),
                "skp.entity_id",
                folder.entity_id,
            )?;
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

        for (idx, layer) in self.model.layers.iter().enumerate() {
            let id = ids::tag_layer_id(layer.entity_id);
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
            self.push_i64_attr(
                "tag",
                layer.entity_id,
                target.clone(),
                "skp.entity_id",
                layer.entity_id,
            )?;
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

    pub(super) fn emit_layer_items_and_appearances(&mut self) -> Result<(), CodecError> {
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
            let bind_id = ids::layer_appearance_binding_id(layer_key);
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
}

fn layer_record_target(id: &LayerId) -> AttributeTarget {
    AttributeTarget::Record {
        arena: cadmpeg_core::nonblank_const!("presentation_layers"),
        id: Identity::from(id.clone()),
    }
}
