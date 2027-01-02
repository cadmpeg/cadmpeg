// SPDX-License-Identifier: Apache-2.0
//! Plasticity `.plasticity` document decode.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, LimitScope, ResourceLimit, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, Identity, LayerId, ProductDefinitionId,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::bodies;
use crate::container::{self, OpenedContainer};
use crate::dialect::{self, PlasticityDialect};
use crate::loss::PlasticityLossCode;
use crate::manifest::{Manifest, ManifestError};

// resource-cap: MAX_GROUP_DEPTH = 1
const MAX_GROUP_DEPTH: usize = 128;

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let opened = container::open(ctx, root)?;
    let mut losses = opened.losses.clone();
    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    let mut declared: Vec<(NonBlankString, String)> = Vec::new();

    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.container_version"),
        opened.header.version.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.declared_size"),
        opened.header.declared_size.to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.chunk_count"),
        opened.chunks.len().to_string(),
    );
    declared.push((
        cadmpeg_core::nonblank_const!("container_version"),
        opened.header.version.to_string(),
    ));

    if let Some(thmb) = opened.thmb {
        if let Some(bytes) = container::chunk_bytes(root, thmb) {
            let info = container::inspect_thumbnail(bytes);
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.thumbnail_bytes"),
                info.byte_len.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.thumbnail_format"),
                if info.is_png { "png" } else { "unknown" }.to_owned(),
            );
            if info.is_png && (info.width.is_none() || info.height.is_none()) {
                losses.push(
                    PlasticityLossCode::PreviewUnreadable
                        .note("the THMB preview header does not read; its size is not stated"),
                );
            }
            if !info.is_png {
                losses.push(
                    PlasticityLossCode::ContainerNoncanonical
                        .note("THMB chunk does not begin with a PNG signature"),
                );
            }
            if let Some(w) = info.width {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("plasticity.thumbnail_width"),
                    w.to_string(),
                );
            }
            if let Some(h) = info.height {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("plasticity.thumbnail_height"),
                    h.to_string(),
                );
            }
        }
    }

    let manifest = parse_manifest(ctx, root, &opened, &mut losses)?;
    let manifest_version = manifest
        .as_ref()
        .and_then(|m| m.asset.as_ref())
        .and_then(crate::manifest::AssetInfo::version_string);
    if let Some(ref version) = manifest_version {
        declared.push((
            cadmpeg_core::nonblank_const!("manifest_version"),
            version.clone(),
        ));
    }
    let dialect = PlasticityDialect::classify(opened.header.version, manifest_version.as_deref());
    if dialect.is_unknown() {
        let declared_manifest = manifest_version.as_deref().unwrap_or("absent");
        losses.push(PlasticityLossCode::SourceDialectUnverified.note(format!(
            "container version {} and manifest version `{declared_manifest}` are not a verified dialect; read with the single manifest reader",
            opened.header.version
        )));
    }

    if let Some(ref manifest) = manifest {
        record_manifest_attributes(manifest, &mut attributes, &mut losses);
    }

    let mut dialect_layers = dialect::layers(dialect, declared);
    let source_meta = SourceMeta::classified(dialect_layers.clone(), attributes.clone());
    let mut ir = CadIr::empty();
    let mut source_fidelity = SourceFidelity::for_root(root);
    let mut transferred = false;

    if !ctx.container_only() {
        if let Some(ref manifest) = manifest {
            let bin = opened
                .bin
                .and_then(|chunk| container::chunk_bytes(root, chunk));
            let body_outcome = bodies::decode_items(
                ctx,
                manifest,
                bin,
                &source_meta,
                &mut ir,
                &mut source_fidelity,
                &mut losses,
            )?;
            transferred = body_outcome.transferred;
            if !body_outcome.schema_streams.is_empty() {
                let layer_report = cadmpeg_parasolid::add_layers(
                    &mut dialect_layers,
                    body_outcome.schema_streams,
                    &[],
                );
                for msg in layer_report.collisions {
                    losses.push(PlasticityLossCode::BodyPartial.note(msg));
                }
            }
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.decoded_items"),
                body_outcome.decoded_items.to_string(),
            );
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.failed_items"),
                body_outcome.failed_items.to_string(),
            );
            apply_manifest_scene(manifest, &body_outcome.bodies_by_item, &mut ir, &mut losses)?;
        }
    }

    ir.source = Some(SourceMeta::classified(dialect_layers, attributes));
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn parse_manifest(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedContainer,
    losses: &mut Vec<LossNote>,
) -> Result<Option<Manifest>, CodecError> {
    let Some(json_chunk) = opened.json else {
        losses.push(
            PlasticityLossCode::ManifestUnreadable
                .note("container is missing the JSON manifest chunk"),
        );
        return Ok(None);
    };
    let Some(json_bytes) = container::chunk_bytes(root, json_chunk) else {
        losses.push(
            PlasticityLossCode::ManifestUnreadable.note("JSON manifest chunk bounds are invalid"),
        );
        return Ok(None);
    };
    match Manifest::parse(ctx, json_bytes) {
        Ok(manifest) => Ok(Some(manifest)),
        Err(ManifestError::TooLarge { len, cap }) => {
            losses.push(PlasticityLossCode::ManifestUnreadable.note(format!(
                "JSON manifest length ({len} bytes) exceeds decode ceiling ({cap} bytes)"
            )));
            Ok(None)
        }
        Err(ManifestError::InvalidJson(err)) => {
            losses.push(
                PlasticityLossCode::ManifestUnreadable
                    .note(format!("JSON manifest failed to parse: {err}")),
            );
            Ok(None)
        }
        Err(ManifestError::Codec(err @ CodecError::Io(_))) => Err(err),
        Err(ManifestError::Codec(
            err @ CodecError::ResourceLimit(ResourceLimit {
                scope: LimitScope::Session,
                ..
            }),
        )) => Err(err),
        Err(ManifestError::Codec(err @ CodecError::ResourceLimit(_))) => {
            losses.push(
                PlasticityLossCode::BodyScanCapped
                    .note(format!("JSON manifest stopped at decode limit: {err}")),
            );
            Ok(None)
        }
        Err(ManifestError::Codec(err)) => Err(err),
    }
}

fn record_manifest_attributes(
    manifest: &Manifest,
    attributes: &mut BTreeMap<NonBlankString, String>,
    losses: &mut Vec<LossNote>,
) {
    if let Some(ref asset) = manifest.asset {
        if let Some(version) = asset.version_string() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.manifest_version"),
                version,
            );
        }
        if let Some(ref generator) = asset.generator {
            if !generator.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("plasticity.generator"),
                    generator.clone(),
                );
            }
        }
    }
    if let Some(ref doc_id) = manifest.document {
        if !doc_id.is_empty() {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.document_id"),
                doc_id.clone(),
            );
        }
    }
    if let Some(ref meta) = manifest.meta {
        if let Some(ref rev) = meta.revision {
            if !rev.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("plasticity.revision"),
                    rev.clone(),
                );
            }
        }
        if let Some(ref created) = meta.created_at {
            if !created.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("plasticity.created_at"),
                    created.clone(),
                );
            }
        }
        if let Some(ref updated) = meta.updated_at {
            if !updated.is_empty() {
                attributes.insert(
                    cadmpeg_core::nonblank_const!("plasticity.updated_at"),
                    updated.clone(),
                );
            }
        }
    }
    if let Some(ref units) = manifest.units {
        if let Some(ref len) = units.length {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.unit_length"),
                len.clone(),
            );
        }
        if let Some(ref ang) = units.angle {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.unit_angle"),
                ang.clone(),
            );
        }
        if let Some(ref mass) = units.mass {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.unit_mass"),
                mass.clone(),
            );
        }
    }
    if let Some(ref grid) = manifest.grid {
        if let Some(u) = grid.unit {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.grid_unit"),
                u.to_string(),
            );
        }
        if let Some(every) = grid.every {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.grid_every"),
                every.to_string(),
            );
        }
        if let Some(size) = grid.size {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.grid_size"),
                size.to_string(),
            );
        }
    }
    if let Some(ref snapping) = manifest.snapping {
        if let Some(v) = snapping.snap_to_grid {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.snap_to_grid"),
                v.to_string(),
            );
        }
        if let Some(v) = snapping.snap_to_objects {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.snap_to_objects"),
                v.to_string(),
            );
        }
        if let Some(v) = snapping.snap2d {
            attributes.insert(
                cadmpeg_core::nonblank_const!("plasticity.snap2d"),
                v.to_string(),
            );
        }
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.node_count"),
        manifest.nodes.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.item_count"),
        manifest.items.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.group_count"),
        manifest.groups.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.mesh_count"),
        manifest.meshes.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.material_count"),
        manifest.materials.len().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("plasticity.buffer_view_count"),
        manifest.buffer_views.len().to_string(),
    );

    let mut extras = Vec::new();
    for (name, count) in [
        ("measurements", manifest.measurements.len()),
        ("empties", manifest.empties.len()),
        ("images", manifest.images.len()),
        ("objects", manifest.objects.len()),
        ("constructionPlanes", manifest.construction_planes.len()),
    ] {
        if count > 0 {
            extras.push(format!("{count} {name}"));
        }
    }
    if !extras.is_empty() {
        losses.push(PlasticityLossCode::ExtrasNotTransferred.note(format!(
            "manifest scene entries not transferred: {}",
            extras.join(", ")
        )));
    }
}

fn inc_ref_count(count: &mut usize) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("Plasticity scene reference count overflow"))?;
    Ok(())
}

fn apply_manifest_scene(
    manifest: &Manifest,
    bodies_by_item: &BTreeMap<usize, Vec<BodyId>>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut parent_by_node: BTreeMap<usize, usize> = BTreeMap::new();
    let mut invalid_refs = 0usize;
    for (group_idx, group) in manifest.groups.iter().enumerate() {
        for &child in &group.children {
            if child >= manifest.nodes.len() {
                inc_ref_count(&mut invalid_refs)?;
                continue;
            }
            if parent_by_node.insert(child, group_idx).is_some() {
                inc_ref_count(&mut invalid_refs)?;
            }
        }
    }

    let mut group_node_by_group: BTreeMap<usize, usize> = BTreeMap::new();
    for (node_idx, node) in manifest.nodes.iter().enumerate() {
        if let Some(group_idx) = node.group {
            if group_idx >= manifest.groups.len() {
                inc_ref_count(&mut invalid_refs)?;
                continue;
            }
            group_node_by_group.entry(group_idx).or_insert(node_idx);
        }
        if let Some(item_idx) = node.item {
            if item_idx >= manifest.items.len() {
                inc_ref_count(&mut invalid_refs)?;
            }
        }
    }

    // Apply node names and visibility onto decoded bodies.
    let body_pos: BTreeMap<String, usize> = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(idx, body)| (body.id.as_str().to_owned(), idx))
        .collect();

    let mut appearance_by_material: BTreeMap<usize, AppearanceId> = BTreeMap::new();
    let mut color_space_used = false;
    let mut refused_colors = BTreeSet::new();
    for (mat_idx, mat) in manifest.materials.iter().enumerate() {
        let app_id = AppearanceId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("plasticity", "manifest", "appearance"),
            mat_idx,
        ));
        let mut appearance = Appearance::new(app_id.clone());
        appearance.name.clone_from(&mat.name);
        if let Some(ref pbr) = mat.pbr_metallic_roughness {
            if let Some(rgba) = pbr.base_color {
                let [r, g, b, a] = rgba;
                let judged = Color::with_alpha_or_opaque(r, g, b, a);
                if judged.is_none_or(|(_, alpha_refused)| alpha_refused) {
                    refused_colors.insert(mat_idx);
                }
                if let Some((color, _)) = judged {
                    appearance.base_color = Some(color);
                    color_space_used = true;
                }
            }
        }
        ir.model.appearances.push(appearance);
        appearance_by_material.insert(mat_idx, app_id);
    }
    if !refused_colors.is_empty() {
        losses.push(PlasticityLossCode::MaterialColorRefused.note(format!(
            "{} material base color(s) state a channel outside 0 to 1; a wrong alpha leaves the color opaque, a wrong red, green or blue leaves no color",
            refused_colors.len()
        )));
    }
    if color_space_used {
        losses.push(PlasticityLossCode::MaterialColorAssumed.note(
            "material pbrMetallicRoughness.baseColorFactor channels were copied into neutral Color without color-space conversion",
        ));
    }

    let mut layer_items: BTreeMap<usize, BTreeSet<InstanceTarget<PresentationItem>>> =
        BTreeMap::new();
    for (node_idx, node) in manifest.nodes.iter().enumerate() {
        let Some(item_idx) = node.item else {
            continue;
        };
        let Some(body_ids) = bodies_by_item.get(&item_idx) else {
            continue;
        };
        let parent_group = parent_by_node.get(&node_idx).copied();
        for body_id in body_ids {
            if let Some(&pos) = body_pos.get(body_id.as_str()) {
                if let Some(body) = ir.geometry.bodies.get_mut(pos) {
                    if let Some(ref name) = node.name {
                        if !name.is_empty() {
                            body.name = Some(name.clone());
                        }
                    }
                    if let Some(hidden) = node.hidden {
                        body.visible = Some(!hidden);
                    }
                }
            }
            if let Some(group_idx) = parent_group {
                layer_items
                    .entry(group_idx)
                    .or_default()
                    .insert(InstanceTarget::from(PresentationItem::Body {
                        body: body_id.clone(),
                    }));
            }
            if let Some(mat_idx) = node.material {
                if let Some(app_id) = appearance_by_material.get(&mat_idx) {
                    let bind_id = AppearanceBindingId::from(Identity::compose(
                        &cadmpeg_ir::identity_namespace!("plasticity", "manifest", "binding"),
                        ir.model.appearance_bindings.len(),
                    ));
                    ir.model.appearance_bindings.push(AppearanceBinding::new(
                        bind_id,
                        AppearanceTarget::Body(body_id.clone()),
                        app_id.clone(),
                    ));
                } else {
                    inc_ref_count(&mut invalid_refs)?;
                }
            }
        }
    }
    // Build presentation layers from groups with cycle detection.
    let mut layer_ids: BTreeMap<usize, LayerId> = BTreeMap::new();
    for group_idx in 0..manifest.groups.len() {
        let id = LayerId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("plasticity", "manifest", "group"),
            group_idx,
        ));
        layer_ids.insert(group_idx, id);
    }

    let mut cycle_detected = false;
    for group_idx in 0..manifest.groups.len() {
        let group_node = group_node_by_group
            .get(&group_idx)
            .and_then(|&idx| manifest.nodes.get(idx));
        let name = group_node
            .and_then(|n| n.name.as_deref())
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("Group {group_idx}"), str::to_owned);
        let visible = group_node.and_then(|n| n.hidden).map(|hidden| !hidden);
        let parent_group = group_node_by_group
            .get(&group_idx)
            .and_then(|node_idx| parent_by_node.get(node_idx).copied());
        let parent = if let Some(pg) = parent_group {
            if has_group_cycle(group_idx, pg, &group_node_by_group, &parent_by_node) {
                cycle_detected = true;
                None
            } else {
                layer_ids.get(&pg).cloned()
            }
        } else {
            None
        };
        let Some(id) = layer_ids.get(&group_idx).cloned() else {
            continue;
        };
        let items = layer_items.remove(&group_idx).unwrap_or_default();
        ir.model.presentation_layers.push(PresentationLayer {
            parent,
            visible,
            items,
            ..PresentationLayer::new(id, name)
        });
    }

    if cycle_detected || invalid_refs > 0 {
        losses.push(PlasticityLossCode::HierarchyInvalid.note(format!(
            "scene hierarchy reported {invalid_refs} invalid reference(s); cycle_detected={cycle_detected}"
        )));
    }

    let units = manifest
        .units
        .as_ref()
        .and_then(crate::manifest::UnitsInfo::to_unit_system);
    if !ir.geometry.bodies.is_empty() || !ir.model.presentation_layers.is_empty() || units.is_some()
    {
        let root_id = ProductDefinitionId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("plasticity", "manifest", "product"),
            0_u64,
        ));
        let mut root_def = ProductDefinition::root(root_id, ExternalDocument::default());
        root_def.bodies = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
        root_def.units = units;
        ir.model.product_definitions.push(root_def);
    }
    Ok(())
}

fn has_group_cycle(
    start: usize,
    first_parent: usize,
    group_node_by_group: &BTreeMap<usize, usize>,
    parent_by_node: &BTreeMap<usize, usize>,
) -> bool {
    let mut visited = BTreeSet::new();
    visited.insert(start);
    let mut cur = Some(first_parent);
    for _ in 0..MAX_GROUP_DEPTH {
        let Some(g) = cur else {
            return false;
        };
        if !visited.insert(g) {
            return true;
        }
        cur = group_node_by_group
            .get(&g)
            .and_then(|node_idx| parent_by_node.get(node_idx).copied());
    }
    cur.is_some()
}
