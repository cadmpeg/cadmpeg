// SPDX-License-Identifier: Apache-2.0
//! Projects an IFC Part 21 entity graph into validated CADIR arenas:
//! spatial hierarchy, product definitions, relative placement occurrences,
//! tessellated/extruded/mapped geometry, properties, quantities, materials,
//! and surface-style appearance bindings.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, BodyId, MassPropertiesId, OccurrenceId,
    PhysicalMaterialId, ProductDefinitionId, TessellationId,
};
use cadmpeg_ir::part21::strings::DirectText;
use cadmpeg_ir::physics::material_data::{
    ElasticModel, MaterialAxes, MaterialConditions, MaterialData, MaterialProperty, MaterialValue,
};
use cadmpeg_ir::physics::{
    MassProperties, PhysicalMaterial, PhysicsTarget, KG_PER_M3_TO_KG_PER_MM3,
};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, FiniteVector3, PositiveReal};
use cadmpeg_ir::tessellation::{Meshed, ShadedVertex, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::ExternalDocument;

use crate::geometry::{
    decode_product_shape, decode_representation_items, relative_transform, DecodedItem,
    PlacementResolver, RawMesh, RepDecodeState,
};
use crate::loss::IfcLossCode;
use crate::parse::{
    decode_non_empty_string, is_product_entity, is_spatial_entity, EntityGraph, EntityRecord,
    IfcValue,
};
use crate::units::{self, UnitFactors};

// resource-cap: MAX_COMPLEX_PROP_DEPTH = 1
const MAX_COMPLEX_PROP_DEPTH: usize = 16;

#[derive(Debug, Clone)]
struct StyleInfo {
    style_id: u64,
    name: Option<String>,
    color: Color,
}

#[derive(Debug, Clone, Default)]
struct MaterialInfo {
    primary_ifc_id: Option<u64>,
    name: Option<String>,
    category: Option<String>,
    layers: Vec<String>,
    constituents: Vec<String>,
    profiles: Vec<String>,
    style: Option<StyleInfo>,
}

#[derive(Debug, Clone, Default)]
struct MaterialPropsInfo {
    density_kg_m3: Option<f64>,
    young_modulus_pa: Option<f64>,
    poisson_ratio: Option<f64>,
    shear_modulus_pa: Option<f64>,
    thermal_conductivity_w_mk: Option<f64>,
    specific_heat_j_kgk: Option<f64>,
}

impl MaterialPropsInfo {
    fn is_empty(&self) -> bool {
        self.density_kg_m3.is_none()
            && self.young_modulus_pa.is_none()
            && self.poisson_ratio.is_none()
            && self.shear_modulus_pa.is_none()
            && self.thermal_conductivity_w_mk.is_none()
            && self.specific_heat_j_kgk.is_none()
    }
}

#[derive(Debug, Default)]
struct VoidFillLinks {
    voided_by: BTreeMap<u64, BTreeSet<u64>>,
    voids_element: BTreeMap<u64, BTreeSet<u64>>,
    filled_by: BTreeMap<u64, BTreeSet<u64>>,
    fills_opening: BTreeMap<u64, BTreeSet<u64>>,
}

/// Projects `graph` into a finalized `CadIr` document.
pub(crate) fn project_to_ir(
    ctx: &DecodeContext<'_>,
    graph: &EntityGraph,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Result<(CadIr, UnitFactors), CodecError> {
    let mut ir = CadIr::empty();
    ir.up_axis = Some(UpAxis::Z);

    let project_id = graph.ids_of_type("IFCPROJECT").first().copied();
    let unit_factors = units::resolve_units(graph, project_id, direct, losses);

    // 1. Collect all spatial and product nodes.
    let mut node_ids: BTreeSet<u64> = BTreeSet::new();
    for (&id, rec) in &graph.entities {
        if is_spatial_entity(&rec.type_name) || is_product_entity(&rec.type_name) {
            node_ids.insert(id);
        }
    }

    // 2. Build spatial/product parent -> children edges from relationships.
    let mut children_by_parent: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut parent_of_child: BTreeMap<u64, u64> = BTreeMap::new();
    collect_hierarchy_edges(
        graph,
        &node_ids,
        &mut children_by_parent,
        &mut parent_of_child,
        losses,
    );

    // 3. Determine root definition (first IFCPROJECT if present, else synthetic root).
    let root_ifc_id = project_id;
    let root_def_id = match root_ifc_id {
        Some(id) => ProductDefinitionId::mint(format!("ifc:model:product_definition#project-{id}"))
            .map_err(|e| CodecError::malformed(format_args!("root definition id: {e}")))?,
        None => ProductDefinitionId::mint("ifc:model:product_definition#root")
            .map_err(|e| CodecError::malformed(format_args!("root definition id: {e}")))?,
    };

    let mut def_id_by_entity: BTreeMap<u64, ProductDefinitionId> = BTreeMap::new();
    let mut def_key_by_entity: BTreeMap<u64, String> = BTreeMap::new();
    for &id in &node_ids {
        if Some(id) == root_ifc_id {
            def_id_by_entity.insert(id, root_def_id.clone());
            def_key_by_entity.insert(id, format!("project-{id}"));
        } else {
            let key = format!("ent-{id}");
            let def_id = ProductDefinitionId::mint(format!("ifc:model:product_definition#{key}"))
                .map_err(|e| CodecError::malformed(format_args!("definition id: {e}")))?;
            def_id_by_entity.insert(id, def_id);
            def_key_by_entity.insert(id, key);
        }
    }

    // 4. Index styles, material styles, material properties, types, property sets, materials, and void/fill links.
    let style_by_geom_item = index_styled_items(graph, direct, losses);
    let material_style_by_mat = index_material_styles(graph, &style_by_geom_item, direct, losses);
    let material_props_by_mat = index_material_properties(graph, project_id, direct, losses);
    let (types_by_obj, psets_by_obj, material_by_obj) = index_semantic_relations(graph, losses);
    let void_fill = index_void_fill_relations(graph);

    // 5. Compute world placement transforms for all nodes.
    let mut placements = PlacementResolver::new(graph, unit_factors.length_to_mm);
    let mut world_tf_by_entity: BTreeMap<u64, Option<Transform>> = BTreeMap::new();
    for &id in &node_ids {
        let tf = graph
            .get(id)
            .and_then(object_placement_ref)
            .and_then(|pid| placements.world_transform(pid, losses));
        world_tf_by_entity.insert(id, tf);
    }

    // 6. Track definitions, occurrences, styles, and unsupported geometry counts.
    let mut defs_by_id: BTreeMap<u64, ProductDefinition> = BTreeMap::new();
    let mut root_def = ProductDefinition::root(root_def_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.units = Some(unit_factors.to_unit_system());
    if let Some(pid) = root_ifc_id {
        if let Some(rec) = graph.get(pid) {
            root_def.source_name = rec.string_arg(2, direct, losses);
            root_def.description = rec.string_arg(3, direct, losses);
        }
        defs_by_id.insert(pid, root_def.clone());
    }

    let mut emitted_appearances: BTreeMap<u64, AppearanceId> = BTreeMap::new();
    let mut emitted_phys_mats: BTreeMap<u64, PhysicalMaterialId> = BTreeMap::new();
    let mut mapped_defs: BTreeMap<u64, ProductDefinition> = BTreeMap::new();
    let mut unsupported_geom: BTreeMap<String, usize> = BTreeMap::new();
    let mut emitted_occ_ids: BTreeSet<OccurrenceId> = BTreeSet::new();
    let mut bound_targets: BTreeSet<String> = BTreeSet::new();
    let mut map_queue: Vec<(u64, usize)> = Vec::new();
    let mut queued_maps: BTreeSet<u64> = BTreeSet::new();

    // 7. Create ProductDefinitions and decode each node's shape & attributes.
    for &id in &node_ids {
        let Some(rec) = graph.get(id) else {
            continue;
        };
        let def_id = def_id_by_entity[&id].clone();
        let def_key = def_key_by_entity[&id].clone();
        let is_root = Some(id) == root_ifc_id;
        let has_children = children_by_parent
            .get(&id)
            .is_some_and(|children| !children.is_empty());

        let mut def = if is_root {
            defs_by_id.remove(&id).unwrap_or_else(|| root_def.clone())
        } else {
            let mut d = ProductDefinition::new(def_id.clone(), Storage::Embedded);
            d.source_name = rec.string_arg(2, direct, losses);
            d.description = rec.string_arg(3, direct, losses);
            d
        };
        def.kind = Some(classify_definition_kind(
            &rec.type_name,
            has_children,
            is_root,
        ));

        // Resolve type-level and instance-level materials and fallback style.
        let type_ids = types_by_obj.get(&id).map_or(&[][..], Vec::as_slice);
        let resolved_material = resolve_effective_material(
            graph,
            id,
            type_ids,
            &material_by_obj,
            &material_style_by_mat,
            direct,
            losses,
        );
        let type_style = resolve_type_style(graph, type_ids, &style_by_geom_item, direct, losses);
        let fallback_style =
            type_style.or_else(|| resolved_material.as_ref().and_then(|m| m.style.clone()));

        // Emit entity attributes, properties, quantities, and material attributes.
        let attr_ctx = AttrContext {
            graph,
            units: &unit_factors,
            psets_by_obj: &psets_by_obj,
            void_fill: &void_fill,
            direct,
            def_id: &def_id,
            def_key: &def_key,
        };
        emit_entity_attributes(
            &mut ir,
            rec,
            type_ids,
            resolved_material.as_ref(),
            &attr_ctx,
            losses,
        )?;

        // Project IFCMATERIALPROPERTIES -> PhysicalMaterial + MassProperties binding.
        if let Some(mat_info) = &resolved_material {
            if let Some(mat_ifc_id) = mat_info.primary_ifc_id {
                if let Some(mprops) = material_props_by_mat.get(&mat_ifc_id) {
                    if !mprops.is_empty() {
                        let phys_id = ensure_physical_material(
                            &mut ir,
                            &mut emitted_phys_mats,
                            mat_ifc_id,
                            mat_info.name.as_deref(),
                            mprops,
                        )?;
                        let mp_id = MassPropertiesId::mint(format!(
                            "ifc:model:mass_properties#mp-{id}-{mat_ifc_id}"
                        ))
                        .map_err(|e| CodecError::malformed(format_args!("mass_props id: {e}")))?;
                        let mut mp = MassProperties::new(
                            mp_id,
                            PhysicsTarget::Definition {
                                definition: def_id.clone(),
                            }
                            .into(),
                        );
                        mp.material = Some(phys_id);
                        ctx.charge_entities(1, "IFC mass properties")?;
                        ir.model.mass_properties.push(mp);
                    }
                }
            }
        }

        // Decode product geometry items.
        if let Some(shape_id) = product_shape_ref(rec) {
            let owner_name = def.source_name.clone();
            let mut rep_state = RepDecodeState {
                ctx,
                ir: &mut ir,
                owner_name: owner_name.as_deref(),
                graph,
                length_to_mm: unit_factors.length_to_mm,
                angle_to_rad: unit_factors.angle_to_rad,
                visiting_maps: BTreeSet::new(),
                losses,
                unsupported_counts: &mut unsupported_geom,
                _marker: std::marker::PhantomData,
            };
            let decoded_items = decode_product_shape(shape_id, &mut rep_state)?;
            for item in decoded_items {
                match item {
                    DecodedItem::Mesh { item_id, mesh } => {
                        let Some(tess_id) = emit_tessellation(
                            ctx,
                            &mut ir,
                            &format!("mesh-{id}-{item_id}"),
                            &def_id,
                            def.source_name.as_deref(),
                            mesh,
                            losses,
                        )?
                        else {
                            continue;
                        };
                        let style = style_by_geom_item
                            .get(&item_id)
                            .cloned()
                            .or_else(|| fallback_style.clone());
                        if let Some(style_info) = style {
                            emit_tess_binding(
                                &mut ir,
                                &mut emitted_appearances,
                                &mut bound_targets,
                                &format!("bind-tess-{id}-{item_id}"),
                                tess_id,
                                &style_info,
                            )?;
                        }
                    }
                    DecodedItem::Brep { item_id, body_id } => {
                        def.bodies.push(body_id.clone());
                        let style = style_by_geom_item
                            .get(&item_id)
                            .cloned()
                            .or_else(|| fallback_style.clone());
                        if let Some(style_info) = style {
                            emit_body_binding(
                                &mut ir,
                                &mut emitted_appearances,
                                &mut bound_targets,
                                &format!("bind-body-{id}-{item_id}"),
                                body_id,
                                &style_info,
                            )?;
                        }
                    }
                    DecodedItem::Mapped {
                        item_id,
                        map_id,
                        transform,
                    } => {
                        if queued_maps.insert(map_id) {
                            map_queue.push((map_id, 1));
                        }
                        let map_def_id = ProductDefinitionId::mint(format!(
                            "ifc:model:product_definition#map-{map_id}"
                        ))
                        .map_err(|e| CodecError::malformed(format_args!("map def id: {e}")))?;
                        let occ_id = OccurrenceId::mint(format!(
                            "ifc:model:occurrence#mapocc-{id}-{item_id}"
                        ))
                        .map_err(|e| CodecError::malformed(format_args!("map occ id: {e}")))?;
                        if emitted_occ_ids.insert(occ_id.clone()) {
                            let mut occ =
                                Occurrence::new(occ_id.clone(), map_def_id, Some(transform));
                            occ.name.clone_from(&def.source_name);
                            ctx.charge_entities(1, "IFC mapped occurrence")?;
                            ir.model.occurrences.push(occ);
                            def.occurrences.push(occ_id.clone());
                            // Instance style on IFCMAPPEDITEM overrides mapped definition style.
                            if let Some(style_info) = style_by_geom_item.get(&item_id) {
                                emit_occ_binding(
                                    &mut ir,
                                    &mut emitted_appearances,
                                    &mut bound_targets,
                                    &format!("bind-occ-{id}-{item_id}"),
                                    occ_id,
                                    style_info,
                                )?;
                            } else if let Some(style_info) = &fallback_style {
                                emit_occ_binding(
                                    &mut ir,
                                    &mut emitted_appearances,
                                    &mut bound_targets,
                                    &format!("bind-occ-{id}-{item_id}"),
                                    occ_id,
                                    style_info,
                                )?;
                            }
                        }
                    }
                }
            }
        }

        defs_by_id.insert(id, def);
    }

    // 8. Decode reusable IFCREPRESENTATIONMAP definitions (supports nested maps).
    let mut map_cursor = 0usize;
    while let Some(&(map_id, depth)) = map_queue.get(map_cursor) {
        let Some(next_cursor) = map_cursor.checked_add(1) else {
            break;
        };
        map_cursor = next_cursor;
        let map_def_id =
            ProductDefinitionId::mint(format!("ifc:model:product_definition#map-{map_id}"))
                .map_err(|e| CodecError::malformed(format_args!("map def id: {e}")))?;
        let mut map_def = ProductDefinition::new(map_def_id.clone(), Storage::Embedded);
        map_def.kind = Some(ProductDefinitionKind::Part);
        map_def.source_name = Some(format!("RepresentationMap #{map_id}"));

        if let Some(map_rec) = graph.get(map_id) {
            if let Some(rep_id) = map_rec.ref_arg(1) {
                let mut visiting_maps = BTreeSet::new();
                visiting_maps.insert(map_id);
                let map_name = map_def.source_name.clone();
                let mut rep_state = RepDecodeState {
                    ctx,
                    ir: &mut ir,
                    owner_name: map_name.as_deref(),
                    graph,
                    length_to_mm: unit_factors.length_to_mm,
                    angle_to_rad: unit_factors.angle_to_rad,
                    visiting_maps,
                    losses,
                    unsupported_counts: &mut unsupported_geom,
                    _marker: std::marker::PhantomData,
                };
                let items = decode_representation_items(rep_id, depth, &mut rep_state)?;
                for item in items {
                    match item {
                        DecodedItem::Mesh { item_id, mesh } => {
                            let Some(tess_id) = emit_tessellation(
                                ctx,
                                &mut ir,
                                &format!("mapmesh-{map_id}-{item_id}"),
                                &map_def_id,
                                map_def.source_name.as_deref(),
                                mesh,
                                losses,
                            )?
                            else {
                                continue;
                            };
                            if let Some(style_info) = style_by_geom_item.get(&item_id) {
                                emit_tess_binding(
                                    &mut ir,
                                    &mut emitted_appearances,
                                    &mut bound_targets,
                                    &format!("bind-maptess-{map_id}-{item_id}"),
                                    tess_id,
                                    style_info,
                                )?;
                            }
                        }
                        DecodedItem::Brep { item_id, body_id } => {
                            map_def.bodies.push(body_id.clone());
                            if let Some(style_info) = style_by_geom_item.get(&item_id) {
                                emit_body_binding(
                                    &mut ir,
                                    &mut emitted_appearances,
                                    &mut bound_targets,
                                    &format!("bind-mapbody-{map_id}-{item_id}"),
                                    body_id,
                                    style_info,
                                )?;
                            }
                        }
                        DecodedItem::Mapped {
                            item_id,
                            map_id: child_map_id,
                            transform,
                        } => {
                            if queued_maps.insert(child_map_id) {
                                if let Some(next_depth) = depth.checked_add(1) {
                                    map_queue.push((child_map_id, next_depth));
                                }
                            }
                            let child_def_id = ProductDefinitionId::mint(format!(
                                "ifc:model:product_definition#map-{child_map_id}"
                            ))
                            .map_err(|e| CodecError::malformed(format_args!("map def id: {e}")))?;
                            let occ_id = OccurrenceId::mint(format!(
                                "ifc:model:occurrence#mapnested-{map_id}-{item_id}"
                            ))
                            .map_err(|e| CodecError::malformed(format_args!("map occ id: {e}")))?;
                            if emitted_occ_ids.insert(occ_id.clone()) {
                                let occ =
                                    Occurrence::new(occ_id.clone(), child_def_id, Some(transform));
                                ctx.charge_entities(1, "IFC nested mapped occurrence")?;
                                ir.model.occurrences.push(occ);
                                map_def.occurrences.push(occ_id.clone());
                                map_def.kind = Some(ProductDefinitionKind::Assembly);
                                if let Some(style_info) = style_by_geom_item.get(&item_id) {
                                    emit_occ_binding(
                                        &mut ir,
                                        &mut emitted_appearances,
                                        &mut bound_targets,
                                        &format!("bind-mapocc-{map_id}-{item_id}"),
                                        occ_id,
                                        style_info,
                                    )?;
                                }
                            }
                        }
                    }
                }
            }
        }
        mapped_defs.insert(map_id, map_def);
    }

    // 9. Attach hierarchy occurrences (IFCRELAGGREGATES / IFCRELCONTAINEDINSPATIALSTRUCTURE).
    let mut synthetic_root = if root_ifc_id.is_none() {
        Some(root_def)
    } else {
        None
    };

    for (&parent_id, children) in &children_by_parent {
        let parent_world = world_tf_by_entity.get(&parent_id).copied().flatten();
        let child_names: Vec<Option<String>> = children
            .iter()
            .map(|cid| defs_by_id.get(cid).and_then(|d| d.source_name.clone()))
            .collect();
        let Some(parent_def) = defs_by_id.get_mut(&parent_id) else {
            continue;
        };
        for (&child_id, child_name) in children.iter().zip(child_names) {
            if Some(child_id) == root_ifc_id {
                continue;
            }
            let Some(child_def_id) = def_id_by_entity.get(&child_id) else {
                continue;
            };
            let child_world = world_tf_by_entity.get(&child_id).copied().flatten();
            let local_tf = relative_transform(parent_world, child_world);
            let occ_id =
                OccurrenceId::mint(format!("ifc:model:occurrence#occ-{parent_id}-{child_id}"))
                    .map_err(|e| CodecError::malformed(format_args!("occurrence id: {e}")))?;
            if emitted_occ_ids.insert(occ_id.clone()) {
                let mut occ = Occurrence::new(occ_id.clone(), child_def_id.clone(), local_tf);
                occ.name = child_name;
                ctx.charge_entities(1, "IFC hierarchy occurrence")?;
                ir.model.occurrences.push(occ);
                parent_def.occurrences.push(occ_id);
                parent_def.kind = Some(ProductDefinitionKind::Assembly);
            }
        }
    }

    // Attach any unparented non-root spatial/product entities to the root definition.
    let orphans: Vec<u64> = node_ids
        .iter()
        .copied()
        .filter(|id| Some(*id) != root_ifc_id && !parent_of_child.contains_key(id))
        .collect();
    if !orphans.is_empty() {
        let root_world = root_ifc_id.and_then(|id| world_tf_by_entity.get(&id).copied().flatten());
        let root_target = if let Some(pid) = root_ifc_id {
            defs_by_id.get_mut(&pid)
        } else {
            synthetic_root.as_mut()
        };
        if let Some(root_target) = root_target {
            for child_id in orphans {
                let Some(child_def_id) = def_id_by_entity.get(&child_id) else {
                    continue;
                };
                let child_world = world_tf_by_entity.get(&child_id).copied().flatten();
                let local_tf = relative_transform(root_world, child_world);
                let occ_id = OccurrenceId::mint(format!("ifc:model:occurrence#root-{child_id}"))
                    .map_err(|e| CodecError::malformed(format_args!("root occ id: {e}")))?;
                if emitted_occ_ids.insert(occ_id.clone()) {
                    let mut occ = Occurrence::new(occ_id.clone(), child_def_id.clone(), local_tf);
                    if let Some(child_rec) = graph.get(child_id) {
                        occ.name = child_rec.string_arg(2, direct, losses);
                    }
                    ctx.charge_entities(1, "IFC root orphan occurrence")?;
                    ir.model.occurrences.push(occ);
                    root_target.occurrences.push(occ_id);
                }
            }
        }
    }

    // 10. Push all product definitions into the IR.
    if let Some(syn_root) = synthetic_root {
        if !defs_by_id.is_empty() || !mapped_defs.is_empty() {
            ctx.charge_entities(1, "IFC synthetic root definition")?;
            ir.model.product_definitions.push(syn_root);
        }
    }
    for (_, def) in defs_by_id {
        ctx.charge_entities(1, "IFC product definition")?;
        ir.model.product_definitions.push(def);
    }
    for (_, map_def) in mapped_defs {
        ctx.charge_entities(1, "IFC representation map definition")?;
        ir.model.product_definitions.push(map_def);
    }

    // 11. Emit summarized losses for unsupported geometry representation items.
    for (type_name, count) in unsupported_geom {
        losses.push(IfcLossCode::GeometryUnsupported.note(format!(
            "{count} unsupported geometry representation item(s) of type {type_name} skipped"
        )));
    }

    ir.finalize();
    Ok((ir, unit_factors))
}

fn collect_hierarchy_edges(
    graph: &EntityGraph,
    node_ids: &BTreeSet<u64>,
    children_by_parent: &mut BTreeMap<u64, Vec<u64>>,
    parent_of_child: &mut BTreeMap<u64, u64>,
    losses: &mut Vec<LossNote>,
) {
    let mut raw_edges: Vec<(u64, u64)> = Vec::new();
    for &rel_id in graph.ids_of_type("IFCRELAGGREGATES") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        let Some(parent_id) = rel.ref_arg(4) else {
            continue;
        };
        let Some(related) = rel.list_arg(5) else {
            continue;
        };
        for item in related {
            if let Some(child_id) = item.as_ref_id() {
                if node_ids.contains(&parent_id) && node_ids.contains(&child_id) {
                    raw_edges.push((parent_id, child_id));
                }
            }
        }
    }
    for &rel_id in graph.ids_of_type("IFCRELCONTAINEDINSPATIALSTRUCTURE") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        let Some(related) = rel.list_arg(4) else {
            continue;
        };
        let Some(parent_id) = rel.ref_arg(5) else {
            continue;
        };
        for item in related {
            if let Some(child_id) = item.as_ref_id() {
                if node_ids.contains(&parent_id) && node_ids.contains(&child_id) {
                    raw_edges.push((parent_id, child_id));
                }
            }
        }
    }
    raw_edges.sort_unstable();
    raw_edges.dedup();

    for (parent_id, child_id) in raw_edges {
        if parent_id == child_id || would_create_cycle(parent_of_child, parent_id, child_id) {
            losses.push(IfcLossCode::HierarchyCycle.note(format!(
                "skipped cyclic hierarchy edge #{parent_id} -> #{child_id}"
            )));
            continue;
        }
        if parent_of_child.contains_key(&child_id) {
            continue;
        }
        parent_of_child.insert(child_id, parent_id);
        children_by_parent
            .entry(parent_id)
            .or_default()
            .push(child_id);
    }
}

fn would_create_cycle(parent_of_child: &BTreeMap<u64, u64>, parent_id: u64, child_id: u64) -> bool {
    let mut current = Some(parent_id);
    let mut visited = BTreeSet::new();
    while let Some(node) = current {
        if node == child_id {
            return true;
        }
        if !visited.insert(node) {
            return true;
        }
        current = parent_of_child.get(&node).copied();
    }
    false
}

fn classify_definition_kind(
    type_name: &str,
    has_children: bool,
    is_root: bool,
) -> ProductDefinitionKind {
    if is_root
        || has_children
        || matches!(
            type_name,
            "IFCPROJECT"
                | "IFCSITE"
                | "IFCBUILDING"
                | "IFCBUILDINGSTOREY"
                | "IFCFACILITY"
                | "IFCFACILITYPART"
                | "IFCBRIDGE"
                | "IFCROAD"
                | "IFCRAILWAY"
                | "IFCMARINEFACILITY"
        )
    {
        ProductDefinitionKind::Assembly
    } else if type_name == "IFCSPACE" {
        ProductDefinitionKind::Group
    } else {
        ProductDefinitionKind::Part
    }
}

fn object_placement_ref(rec: &EntityRecord) -> Option<u64> {
    if rec.type_name == "IFCPROJECT" {
        None
    } else {
        rec.ref_arg(5)
    }
}

fn product_shape_ref(rec: &EntityRecord) -> Option<u64> {
    if rec.type_name == "IFCPROJECT" {
        None
    } else {
        rec.ref_arg(6)
    }
}

fn emit_tessellation(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    key: &str,
    owner_def_id: &ProductDefinitionId,
    name: Option<&str>,
    mesh: RawMesh,
    losses: &mut Vec<LossNote>,
) -> Result<Option<TessellationId>, CodecError> {
    let v_bytes = u64_from_index(mesh.vertices.len())
        .checked_mul(u64_from_index(std::mem::size_of::<FinitePoint3>()));
    let t_bytes = u64_from_index(mesh.triangles.len())
        .checked_mul(u64_from_index(std::mem::size_of::<[u32; 3]>()));
    let n_bytes = mesh.normals.as_ref().map_or(Some(0u64), |n| {
        u64_from_index(n.len()).checked_mul(u64_from_index(std::mem::size_of::<FiniteVector3>()))
    });
    let Some(total_bytes) = v_bytes
        .and_then(|v| t_bytes.and_then(|t| v.checked_add(t)))
        .and_then(|vt| n_bytes.and_then(|n| vt.checked_add(n)))
    else {
        losses.push(IfcLossCode::GeometryInvalid.note(format!("{key}: mesh byte size overflow")));
        return Ok(None);
    };
    ctx.retain_bytes(total_bytes, "retain IFC tessellation")?;

    let tess_id = TessellationId::mint(format!("ifc:model:tessellation#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("tessellation id: {e}")))?;

    let tess_result = match mesh.normals {
        Some(normals) if normals.len() == mesh.vertices.len() => {
            let shaded_verts = mesh
                .vertices
                .into_iter()
                .zip(normals)
                .map(|(position, normal)| ShadedVertex { position, normal })
                .collect();
            Tessellation::from_parts(
                tess_id.clone(),
                TessellationMesh::ShadedList {
                    vertices: shaded_verts,
                    triangles: mesh.triangles,
                },
                Vec::new(),
            )
        }
        _ => Tessellation::from_parts(
            tess_id.clone(),
            TessellationMesh::List {
                vertices: mesh.vertices,
                triangles: mesh.triangles,
            },
            Vec::new(),
        ),
    };

    match tess_result {
        Ok(tess) => {
            let tess = tess.with_of(Meshed::Definition {
                definition: owner_def_id.clone(),
                name: name.and_then(|s| NonBlankString::new(s.to_owned())),
                color: None,
                visible: None,
            });
            ctx.charge_entities(1, "IFC tessellation")?;
            ir.model.tessellations.push(tess);
            Ok(Some(tess_id))
        }
        Err(err) => {
            losses.push(
                IfcLossCode::GeometryInvalid.note(format!("{key}: tessellation rejected: {err}")),
            );
            Ok(None)
        }
    }
}

fn ensure_appearance(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    style: &StyleInfo,
) -> Result<AppearanceId, CodecError> {
    if let Some(existing) = emitted.get(&style.style_id) {
        return Ok(existing.clone());
    }
    let id = AppearanceId::mint(format!("ifc:model:appearance#style-{}", style.style_id))
        .map_err(|e| CodecError::malformed(format_args!("appearance id: {e}")))?;
    let mut app = Appearance::of_color(id.clone(), "IfcSurfaceStyleRendering", style.color);
    app.name.clone_from(&style.name);
    ir.model.appearances.push(app);
    emitted.insert(style.style_id, id.clone());
    Ok(id)
}

fn emit_body_binding(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    bound_targets: &mut BTreeSet<String>,
    key: &str,
    body_id: BodyId,
    style: &StyleInfo,
) -> Result<(), CodecError> {
    if !bound_targets.insert(body_id.as_str().to_owned()) {
        return Ok(());
    }
    let app_id = ensure_appearance(ir, emitted, style)?;
    let bind_id = AppearanceBindingId::mint(format!("ifc:model:appearance_binding#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("binding id: {e}")))?;
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        bind_id,
        AppearanceTarget::Body(body_id),
        app_id,
    ));
    Ok(())
}

fn ensure_physical_material(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, PhysicalMaterialId>,
    mat_ifc_id: u64,
    name: Option<&str>,
    props: &MaterialPropsInfo,
) -> Result<PhysicalMaterialId, CodecError> {
    if let Some(existing) = emitted.get(&mat_ifc_id) {
        return Ok(existing.clone());
    }
    let id = PhysicalMaterialId::mint(format!("ifc:model:physical_material#mat-{mat_ifc_id}"))
        .map_err(|e| CodecError::malformed(format_args!("physical material id: {e}")))?;
    let density = props
        .density_kg_m3
        .and_then(|d| PositiveReal::new(d * KG_PER_M3_TO_KG_PER_MM3));

    let mut data_props = Vec::new();
    if let Some(d) = density {
        data_props.push(MaterialProperty::new(
            MaterialValue::Density { density: d },
            MaterialConditions::default(),
        ));
    }
    if let (Some(e_val), Some(nu_val)) = (props.young_modulus_pa, props.poisson_ratio) {
        if let (Some(young_modulus), Some(poisson_ratio)) =
            (PositiveReal::new(e_val), FiniteReal::new(nu_val))
        {
            data_props.push(MaterialProperty::new(
                MaterialValue::Elasticity {
                    model: ElasticModel::Isotropic {
                        young_modulus,
                        poisson_ratio,
                    },
                },
                MaterialConditions::default(),
            ));
        }
    } else if let Some(e_val) = props.young_modulus_pa {
        if let Some(pressure) = PositiveReal::new(e_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::TensileModulus { pressure },
                MaterialConditions::default(),
            ));
        }
    }
    if let Some(g_val) = props.shear_modulus_pa {
        if let Some(pressure) = PositiveReal::new(g_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::ShearModulus { pressure },
                MaterialConditions::default(),
            ));
        }
    }
    if let Some(k_val) = props.thermal_conductivity_w_mk {
        if let Some(k) = PositiveReal::new(k_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::ThermalConductivity {
                    axes: MaterialAxes::Principal,
                    conductivity: [k, k, k],
                },
                MaterialConditions::default(),
            ));
        }
    }
    if let Some(cp_val) = props.specific_heat_j_kgk {
        if let Some(heat) = PositiveReal::new(cp_val) {
            data_props.push(MaterialProperty::new(
                MaterialValue::SpecificHeat { heat },
                MaterialConditions::default(),
            ));
        }
    }

    let data = (!data_props.is_empty()).then(|| {
        Box::new(MaterialData {
            properties: data_props,
            ..MaterialData::default()
        })
    });

    ir.model.physical_materials.push(PhysicalMaterial {
        name: name.map(str::to_owned),
        density,
        data,
        ..PhysicalMaterial::new(id.clone())
    });
    emitted.insert(mat_ifc_id, id.clone());
    Ok(id)
}

fn index_material_properties(
    graph: &EntityGraph,
    project_id: Option<u64>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, MaterialPropsInfo> {
    // Check IFCUNITASSIGNMENT for explicit IFCDERIVEDUNIT scale factors for
    // mass density, modulus of elasticity, thermal conductivity, and specific heat.
    let (default_density_scale, default_pressure_scale) =
        resolve_derived_material_scales(graph, project_id, direct);

    let mut out: BTreeMap<u64, MaterialPropsInfo> = BTreeMap::new();
    for &mp_id in graph.ids_of_type("IFCMATERIALPROPERTIES") {
        let Some(mp) = graph.get(mp_id) else {
            continue;
        };
        // IFC4 IFCMATERIALPROPERTIES(Name, Description, Properties, Material)
        let Some(prop_refs) = mp.list_arg(2) else {
            continue;
        };
        let Some(mat_id) = mp.ref_arg(3) else {
            continue;
        };
        let entry = out.entry(mat_id).or_default();
        for pref in prop_refs {
            let Some(pid) = pref.as_ref_id() else {
                continue;
            };
            let Some(prop) = graph.get(pid) else {
                continue;
            };
            if prop.type_name != "IFCPROPERTYSINGLEVALUE" {
                continue;
            }
            let Some(prop_name) = prop.string_arg(0, direct, losses) else {
                continue;
            };
            let Some(nominal) = prop.arg(2) else {
                continue;
            };
            let Some(raw_num) = nominal.as_number() else {
                continue;
            };
            if !raw_num.is_finite() {
                continue;
            }
            let unit_ref = prop.ref_arg(3);
            let key = prop_name.to_ascii_lowercase().replace(['_', ' '], "");
            match key.as_str() {
                "massdensity" | "density" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(default_density_scale);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.density_kg_m3 = Some(val);
                    }
                }
                "youngmodulus" | "youngsmodulus" | "elasticmodulus" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(default_pressure_scale);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.young_modulus_pa = Some(val);
                    }
                }
                "poissonratio" | "poissonsratio" => {
                    entry.poisson_ratio = Some(raw_num);
                }
                "shearmodulus" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(default_pressure_scale);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.shear_modulus_pa = Some(val);
                    }
                }
                "thermalconductivity" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(1.0);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.thermal_conductivity_w_mk = Some(val);
                    }
                }
                "specificheatcapacity" | "specificheat" => {
                    let scale = unit_ref
                        .and_then(|uid| derived_unit_to_si_scale(graph, uid, direct))
                        .unwrap_or(1.0);
                    let val = raw_num * scale;
                    if val.is_finite() && val > 0.0 {
                        entry.specific_heat_j_kgk = Some(val);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn resolve_derived_material_scales(
    graph: &EntityGraph,
    project_id: Option<u64>,
    direct: DirectText,
) -> (f64, f64) {
    let mut density_scale = 1.0;
    let mut pressure_scale = 1.0;
    let assignment_id = project_id
        .and_then(|id| graph.get(id))
        .and_then(|rec| rec.ref_arg(8))
        .or_else(|| graph.ids_of_type("IFCUNITASSIGNMENT").first().copied());
    let Some(assignment_id) = assignment_id else {
        return (density_scale, pressure_scale);
    };
    let Some(assignment) = graph.get(assignment_id) else {
        return (density_scale, pressure_scale);
    };
    let Some(unit_refs) = assignment.list_arg(0) else {
        return (density_scale, pressure_scale);
    };
    for uval in unit_refs {
        let Some(uid) = uval.as_ref_id() else {
            continue;
        };
        let Some(urec) = graph.get(uid) else {
            continue;
        };
        if urec.type_name == "IFCDERIVEDUNIT" {
            match urec.enum_arg(1) {
                Some("MASSDENSITYUNIT") => {
                    if let Some(s) = derived_unit_to_si_scale(graph, uid, direct) {
                        density_scale = s;
                    }
                }
                Some("MODULUSOFELASTICITYUNIT" | "PRESSUREUNIT") => {
                    if let Some(s) = derived_unit_to_si_scale(graph, uid, direct) {
                        pressure_scale = s;
                    }
                }
                _ => {}
            }
        } else if urec.type_name == "IFCSIUNIT" && urec.enum_arg(1) == Some("PRESSUREUNIT") {
            if let Some(s) = pressure_si_unit_to_pa(urec) {
                pressure_scale = s;
            }
        }
    }
    (density_scale, pressure_scale)
}

const MM_TO_M: f64 = 1e-3;
const MM2_TO_M2: f64 = 1e-6;
const MM3_TO_M3: f64 = 1e-9;

fn derived_unit_to_si_scale(graph: &EntityGraph, unit_id: u64, direct: DirectText) -> Option<f64> {
    let rec = graph.get(unit_id)?;
    if rec.type_name == "IFCSIUNIT" {
        return if rec.enum_arg(1) == Some("PRESSUREUNIT") {
            pressure_si_unit_to_pa(rec)
        } else {
            None
        };
    }
    if rec.type_name != "IFCDERIVEDUNIT" {
        return None;
    }
    let elems = rec.list_arg(0)?;
    let mut factor = 1.0;
    for elem_val in elems {
        let elem_id = elem_val.as_ref_id()?;
        let elem = graph.get(elem_id)?;
        if elem.type_name != "IFCDERIVEDUNITELEMENT" {
            return None;
        }
        let base_id = elem.ref_arg(0)?;
        let exp = elem.arg(1).and_then(IfcValue::as_int)?;
        let base_scale = if let Some((utype, f, _)) =
            units::resolve_single_unit(graph, base_id, direct)
        {
            match utype.as_str() {
                // Convert CADIR mm/kg/s factors to pure SI m/kg/s factors.
                "LENGTHUNIT" => f * MM_TO_M,
                "AREAUNIT" => f * MM2_TO_M2,
                "VOLUMEUNIT" => f * MM3_TO_M3,
                "MASSUNIT" | "TIMEUNIT" => f,
                _ => return None,
            }
        } else {
            let base_rec = graph.get(base_id)?;
            if base_rec.type_name == "IFCSIUNIT" && base_rec.enum_arg(1) == Some("PRESSUREUNIT") {
                pressure_si_unit_to_pa(base_rec)?
            } else {
                return None;
            }
        };
        let exp_i32 = i32::try_from(exp).ok()?;
        let pow = base_scale.powi(exp_i32);
        if !pow.is_finite() || pow <= 0.0 {
            return None;
        }
        factor *= pow;
    }
    (factor.is_finite() && factor > 0.0).then_some(factor)
}

fn pressure_si_unit_to_pa(rec: &EntityRecord) -> Option<f64> {
    if rec.enum_arg(3) != Some("PASCAL") {
        return None;
    }
    let scale = match rec.enum_arg(2) {
        None => 1.0,
        Some("KILO") => 1e3,
        Some("MEGA") => 1e6,
        Some("GIGA") => 1e9,
        Some("MILLI") => 1e-3,
        _ => return None,
    };
    Some(scale)
}

fn emit_tess_binding(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    bound_targets: &mut BTreeSet<String>,
    key: &str,
    tess_id: TessellationId,
    style: &StyleInfo,
) -> Result<(), CodecError> {
    if !bound_targets.insert(tess_id.as_str().to_owned()) {
        return Ok(());
    }
    let app_id = ensure_appearance(ir, emitted, style)?;
    let bind_id = AppearanceBindingId::mint(format!("ifc:model:appearance_binding#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("binding id: {e}")))?;
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        bind_id,
        AppearanceTarget::Tessellation(tess_id),
        app_id,
    ));
    Ok(())
}

fn emit_occ_binding(
    ir: &mut CadIr,
    emitted: &mut BTreeMap<u64, AppearanceId>,
    bound_targets: &mut BTreeSet<String>,
    key: &str,
    occ_id: OccurrenceId,
    style: &StyleInfo,
) -> Result<(), CodecError> {
    if !bound_targets.insert(occ_id.as_str().to_owned()) {
        return Ok(());
    }
    let app_id = ensure_appearance(ir, emitted, style)?;
    let bind_id = AppearanceBindingId::mint(format!("ifc:model:appearance_binding#{key}"))
        .map_err(|e| CodecError::malformed(format_args!("binding id: {e}")))?;
    let mut binding = AppearanceBinding::new(bind_id, AppearanceTarget::Occurrence(occ_id), app_id);
    binding.precedence = Some(AppearancePrecedence::Outer);
    ir.model.appearance_bindings.push(binding);
    Ok(())
}

fn index_styled_items(
    graph: &EntityGraph,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, StyleInfo> {
    let mut map = BTreeMap::new();
    for &styled_id in graph.ids_of_type("IFCSTYLEDITEM") {
        let Some(rec) = graph.get(styled_id) else {
            continue;
        };
        let Some(geom_id) = rec.ref_arg(0) else {
            continue;
        };
        let Some(styles) = rec.list_arg(1) else {
            continue;
        };
        if let Some(info) = extract_surface_style_from_list(graph, styles, direct, losses) {
            map.insert(geom_id, info);
        }
    }
    map
}

fn index_material_styles(
    graph: &EntityGraph,
    style_by_geom_item: &BTreeMap<u64, StyleInfo>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<u64, StyleInfo> {
    let mut map = BTreeMap::new();
    for &mdr_id in graph.ids_of_type("IFCMATERIALDEFINITIONREPRESENTATION") {
        let Some(mdr) = graph.get(mdr_id) else {
            continue;
        };
        let Some(reps) = mdr.list_arg(2) else {
            continue;
        };
        let Some(mat_id) = mdr.ref_arg(3) else {
            continue;
        };
        for rep_val in reps {
            let Some(rep_id) = rep_val.as_ref_id() else {
                continue;
            };
            let Some(rep) = graph.get(rep_id) else {
                continue;
            };
            if rep.type_name != "IFCSTYLEDREPRESENTATION" {
                continue;
            }
            let Some(items) = rep.list_arg(3) else {
                continue;
            };
            for item_val in items {
                let Some(item_id) = item_val.as_ref_id() else {
                    continue;
                };
                if let Some(info) = style_by_geom_item.get(&item_id) {
                    map.insert(mat_id, info.clone());
                    break;
                }
                if let Some(item_rec) = graph.get(item_id) {
                    if item_rec.type_name == "IFCSTYLEDITEM" {
                        if let Some(styles) = item_rec.list_arg(1) {
                            if let Some(info) =
                                extract_surface_style_from_list(graph, styles, direct, losses)
                            {
                                map.insert(mat_id, info);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    map
}

fn extract_surface_style_from_list(
    graph: &EntityGraph,
    styles: &[IfcValue],
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<StyleInfo> {
    for val in styles {
        let Some(id) = val.as_ref_id() else {
            continue;
        };
        let Some(rec) = graph.get(id) else {
            continue;
        };
        match rec.type_name.as_str() {
            "IFCPRESENTATIONSTYLEASSIGNMENT" => {
                if let Some(inner) = rec.list_arg(0) {
                    if let Some(found) =
                        extract_surface_style_from_list(graph, inner, direct, losses)
                    {
                        return Some(found);
                    }
                }
            }
            "IFCSURFACESTYLE" => {
                let style_name = rec.string_arg(0, direct, losses);
                let Some(elem_list) = rec.list_arg(2) else {
                    continue;
                };
                for elem_val in elem_list {
                    let Some(elem_id) = elem_val.as_ref_id() else {
                        continue;
                    };
                    let Some(elem) = graph.get(elem_id) else {
                        continue;
                    };
                    if elem.type_name == "IFCSURFACESTYLERENDERING"
                        || elem.type_name == "IFCSURFACESTYLESHADING"
                    {
                        let Some(col_id) = elem.ref_arg(0) else {
                            continue;
                        };
                        let Some(col_rec) = graph.get(col_id) else {
                            continue;
                        };
                        if col_rec.type_name != "IFCCOLOURRGB" {
                            continue;
                        }
                        let (Some(r), Some(g), Some(b)) = (
                            col_rec.number_arg(1),
                            col_rec.number_arg(2),
                            col_rec.number_arg(3),
                        ) else {
                            continue;
                        };
                        let transparency = elem.number_arg(1).unwrap_or(0.0).clamp(0.0, 1.0);
                        let alpha = 1.0 - transparency;
                        let Some(color) = Color::new(
                            r.clamp(0.0, 1.0),
                            g.clamp(0.0, 1.0),
                            b.clamp(0.0, 1.0),
                            alpha,
                        ) else {
                            continue;
                        };
                        return Some(StyleInfo {
                            style_id: elem_id,
                            name: style_name,
                            color,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    None
}

type SemanticRelations = (
    BTreeMap<u64, Vec<u64>>,
    BTreeMap<u64, Vec<u64>>,
    BTreeMap<u64, u64>,
);

fn index_semantic_relations(graph: &EntityGraph, losses: &mut Vec<LossNote>) -> SemanticRelations {
    let mut types_by_obj: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut psets_by_obj: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut material_by_obj: BTreeMap<u64, u64> = BTreeMap::new();

    for &rel_id in graph.ids_of_type("IFCRELDEFINESBYTYPE") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        let Some(related) = rel.list_arg(4) else {
            continue;
        };
        let Some(type_id) = rel.ref_arg(5) else {
            continue;
        };
        for item in related {
            if let Some(obj_id) = item.as_ref_id() {
                types_by_obj.entry(obj_id).or_default().push(type_id);
            }
        }
    }

    for &rel_id in graph.ids_of_type("IFCRELDEFINESBYPROPERTIES") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        let Some(related) = rel.list_arg(4) else {
            continue;
        };
        let Some(pdef_id) = rel.ref_arg(5) else {
            continue;
        };
        for item in related {
            if let Some(obj_id) = item.as_ref_id() {
                psets_by_obj.entry(obj_id).or_default().push(pdef_id);
            }
        }
    }

    for &rel_id in graph.ids_of_type("IFCRELASSOCIATESMATERIAL") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        let Some(related) = rel.list_arg(4) else {
            continue;
        };
        let Some(mat_id) = rel.ref_arg(5) else {
            continue;
        };
        if graph.get(mat_id).is_none() {
            losses.push(IfcLossCode::MaterialUnsupported.note(format!(
                "IFCRELASSOCIATESMATERIAL #{rel_id} references missing material #{mat_id}"
            )));
            continue;
        }
        for item in related {
            if let Some(obj_id) = item.as_ref_id() {
                material_by_obj.insert(obj_id, mat_id);
            }
        }
    }

    (types_by_obj, psets_by_obj, material_by_obj)
}

fn resolve_type_style(
    graph: &EntityGraph,
    type_ids: &[u64],
    style_by_geom_item: &BTreeMap<u64, StyleInfo>,
    _direct: DirectText,
    _losses: &mut Vec<LossNote>,
) -> Option<StyleInfo> {
    for &type_id in type_ids {
        let Some(type_rec) = graph.get(type_id) else {
            continue;
        };
        // IFCTYPEPRODUCT.RepresentationMaps is arg 6.
        let Some(rep_maps) = type_rec.list_arg(6) else {
            continue;
        };
        for map_val in rep_maps {
            let Some(map_id) = map_val.as_ref_id() else {
                continue;
            };
            let Some(map_rec) = graph.get(map_id) else {
                continue;
            };
            let Some(rep_id) = map_rec.ref_arg(1) else {
                continue;
            };
            let Some(rep) = graph.get(rep_id) else {
                continue;
            };
            if let Some(items) = rep.list_arg(3) {
                for item_val in items {
                    if let Some(item_id) = item_val.as_ref_id() {
                        if let Some(style) = style_by_geom_item.get(&item_id) {
                            return Some(style.clone());
                        }
                    }
                }
            }
        }
    }
    None
}

fn resolve_effective_material(
    graph: &EntityGraph,
    obj_id: u64,
    type_ids: &[u64],
    material_by_obj: &BTreeMap<u64, u64>,
    material_style_by_mat: &BTreeMap<u64, StyleInfo>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<MaterialInfo> {
    let mat_id = material_by_obj.get(&obj_id).copied().or_else(|| {
        type_ids
            .iter()
            .find_map(|tid| material_by_obj.get(tid).copied())
    })?;
    decode_material_info(graph, mat_id, material_style_by_mat, direct, losses)
}

fn decode_material_info(
    graph: &EntityGraph,
    mat_id: u64,
    material_style_by_mat: &BTreeMap<u64, StyleInfo>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<MaterialInfo> {
    let rec = graph.get(mat_id)?;
    let mut info = MaterialInfo {
        style: material_style_by_mat.get(&mat_id).cloned(),
        ..MaterialInfo::default()
    };
    match rec.type_name.as_str() {
        "IFCMATERIAL" => {
            info.primary_ifc_id = Some(mat_id);
            info.name = rec.string_arg(0, direct, losses);
            info.category = rec.string_arg(2, direct, losses);
            Some(info)
        }
        "IFCMATERIALLAYERSETUSAGE" => {
            let set_id = rec.ref_arg(0)?;
            let mut inner =
                decode_material_info(graph, set_id, material_style_by_mat, direct, losses)?;
            if inner.style.is_none() {
                inner.style = info.style;
            }
            Some(inner)
        }
        "IFCMATERIALLAYERSET" => {
            info.name = rec.string_arg(1, direct, losses);
            if let Some(layer_refs) = rec.list_arg(0) {
                for lref in layer_refs {
                    let Some(lid) = lref.as_ref_id() else {
                        continue;
                    };
                    let Some(layer) = graph.get(lid) else {
                        continue;
                    };
                    if layer.type_name != "IFCMATERIALLAYER" {
                        continue;
                    }
                    let mat_ref = layer.ref_arg(0);
                    if info.primary_ifc_id.is_none() {
                        info.primary_ifc_id = mat_ref;
                    }
                    let mat_name = mat_ref
                        .and_then(|mid| graph.get(mid))
                        .and_then(|m| m.string_arg(0, direct, losses));
                    if info.style.is_none() {
                        info.style = layer
                            .ref_arg(0)
                            .and_then(|mid| material_style_by_mat.get(&mid).cloned());
                    }
                    if let Some(name) = mat_name {
                        if let Some(thickness) = layer.number_arg(1) {
                            info.layers.push(format!("{name}:{thickness}"));
                        } else {
                            info.layers.push(name);
                        }
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALCONSTITUENTSET" => {
            info.name = rec.string_arg(0, direct, losses);
            if let Some(const_refs) = rec.list_arg(2) {
                for cref in const_refs {
                    let Some(cid) = cref.as_ref_id() else {
                        continue;
                    };
                    let Some(c) = graph.get(cid) else {
                        continue;
                    };
                    if c.type_name != "IFCMATERIALCONSTITUENT" {
                        continue;
                    }
                    let cname = c.string_arg(0, direct, losses);
                    let mref = c.ref_arg(2);
                    if info.primary_ifc_id.is_none() {
                        info.primary_ifc_id = mref;
                    }
                    let mname = mref
                        .and_then(|mid| graph.get(mid))
                        .and_then(|m| m.string_arg(0, direct, losses));
                    if info.style.is_none() {
                        info.style = c
                            .ref_arg(2)
                            .and_then(|mid| material_style_by_mat.get(&mid).cloned());
                    }
                    match (cname, mname) {
                        (Some(cn), Some(mn)) => info.constituents.push(format!("{cn}={mn}")),
                        (Some(cn), None) => info.constituents.push(cn),
                        (None, Some(mn)) => info.constituents.push(mn),
                        (None, None) => {}
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALLIST" => {
            if let Some(mat_refs) = rec.list_arg(0) {
                for mref in mat_refs {
                    let Some(mid) = mref.as_ref_id() else {
                        continue;
                    };
                    if info.primary_ifc_id.is_none() {
                        info.primary_ifc_id = Some(mid);
                    }
                    if info.style.is_none() {
                        info.style = material_style_by_mat.get(&mid).cloned();
                    }
                    if let Some(m) = graph.get(mid).and_then(|m| m.string_arg(0, direct, losses)) {
                        info.layers.push(m);
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALPROFILESETUSAGE" => {
            let set_id = rec.ref_arg(0)?;
            let mut inner =
                decode_material_info(graph, set_id, material_style_by_mat, direct, losses)?;
            if inner.style.is_none() {
                inner.style = info.style;
            }
            Some(inner)
        }
        "IFCMATERIALPROFILESET" => {
            info.name = rec.string_arg(0, direct, losses);
            if let Some(prof_refs) = rec.list_arg(2) {
                for pref in prof_refs {
                    let Some(pid) = pref.as_ref_id() else {
                        continue;
                    };
                    if let Some(entry) = format_material_profile(
                        graph,
                        pid,
                        material_style_by_mat,
                        &mut info.style,
                        &mut info.primary_ifc_id,
                        direct,
                        losses,
                    ) {
                        info.profiles.push(entry);
                    }
                }
            }
            Some(info)
        }
        "IFCMATERIALPROFILE" => {
            info.name = rec.string_arg(0, direct, losses);
            if let Some(entry) = format_material_profile(
                graph,
                mat_id,
                material_style_by_mat,
                &mut info.style,
                &mut info.primary_ifc_id,
                direct,
                losses,
            ) {
                info.profiles.push(entry);
            }
            Some(info)
        }
        other => {
            losses.push(IfcLossCode::MaterialUnsupported.note(format!(
                "unsupported material association entity {other} #{mat_id}"
            )));
            None
        }
    }
}

fn format_material_profile(
    graph: &EntityGraph,
    prof_id: u64,
    material_style_by_mat: &BTreeMap<u64, StyleInfo>,
    style_slot: &mut Option<StyleInfo>,
    primary_slot: &mut Option<u64>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let mp = graph.get(prof_id)?;
    if mp.type_name != "IFCMATERIALPROFILE" {
        return None;
    }
    let mp_name = mp.string_arg(0, direct, losses);
    let mat_name = mp.ref_arg(2).and_then(|mid| {
        if primary_slot.is_none() {
            *primary_slot = Some(mid);
        }
        if style_slot.is_none() {
            *style_slot = material_style_by_mat.get(&mid).cloned();
        }
        graph.get(mid).and_then(|m| m.string_arg(0, direct, losses))
    });
    let prof_label = mp.ref_arg(3).and_then(|pid| {
        let p = graph.get(pid)?;
        p.string_arg(1, direct, losses)
            .or_else(|| Some(p.type_name.clone()))
    });
    match (mp_name, mat_name, prof_label) {
        (Some(n), Some(m), Some(p)) => Some(format!("{n}={m} ({p})")),
        (Some(n), Some(m), None) => Some(format!("{n}={m}")),
        (None, Some(m), Some(p)) => Some(format!("{m} ({p})")),
        (Some(n), None, Some(p)) => Some(format!("{n} ({p})")),
        (Some(n), None, None) => Some(n),
        (None, Some(m), None) => Some(m),
        (None, None, Some(p)) => Some(p),
        (None, None, None) => None,
    }
}

fn index_void_fill_relations(graph: &EntityGraph) -> VoidFillLinks {
    let mut links = VoidFillLinks::default();
    for &rel_id in graph.ids_of_type("IFCRELVOIDSELEMENT") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        if let (Some(elem_id), Some(opening_id)) = (rel.ref_arg(4), rel.ref_arg(5)) {
            links
                .voided_by
                .entry(elem_id)
                .or_default()
                .insert(opening_id);
            links
                .voids_element
                .entry(opening_id)
                .or_default()
                .insert(elem_id);
        }
    }
    for &rel_id in graph.ids_of_type("IFCRELFILLSELEMENT") {
        let Some(rel) = graph.get(rel_id) else {
            continue;
        };
        if let (Some(opening_id), Some(fill_id)) = (rel.ref_arg(4), rel.ref_arg(5)) {
            links
                .filled_by
                .entry(opening_id)
                .or_default()
                .insert(fill_id);
            links
                .fills_opening
                .entry(fill_id)
                .or_default()
                .insert(opening_id);
        }
    }
    links
}

fn format_ref_set(ids: &BTreeSet<u64>) -> String {
    ids.iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(", ")
}

struct AttrContext<'a> {
    graph: &'a EntityGraph,
    units: &'a UnitFactors,
    psets_by_obj: &'a BTreeMap<u64, Vec<u64>>,
    void_fill: &'a VoidFillLinks,
    direct: DirectText,
    def_id: &'a ProductDefinitionId,
    def_key: &'a str,
}

fn emit_entity_attributes(
    ir: &mut CadIr,
    rec: &EntityRecord,
    type_ids: &[u64],
    material: Option<&MaterialInfo>,
    ctx: &AttrContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let graph = ctx.graph;
    let units = ctx.units;
    let psets_by_obj = ctx.psets_by_obj;
    let direct = ctx.direct;
    let def_id = ctx.def_id;
    let def_key = ctx.def_key;
    let mut attrs: BTreeMap<String, AttributeValue> = BTreeMap::new();
    attrs.insert(
        "ifc.class".to_owned(),
        AttributeValue::String(rec.type_name.clone()),
    );
    if let Some(gid) = rec.string_arg(0, direct, losses) {
        attrs.insert("ifc.global_id".to_owned(), AttributeValue::String(gid));
    }
    if let Some(name) = rec.string_arg(2, direct, losses) {
        attrs.insert("ifc.name".to_owned(), AttributeValue::String(name));
    }
    if let Some(desc) = rec.string_arg(3, direct, losses) {
        attrs.insert("ifc.description".to_owned(), AttributeValue::String(desc));
    }
    if let Some(obj_type) = rec.string_arg(4, direct, losses) {
        attrs.insert(
            "ifc.object_type".to_owned(),
            AttributeValue::String(obj_type),
        );
    }
    if is_product_entity(&rec.type_name) {
        if let Some(tag) = rec.string_arg(7, direct, losses) {
            attrs.insert("ifc.tag".to_owned(), AttributeValue::String(tag));
        }
    }

    // Type-level properties and quantities first (instance values override on key collision).
    for &type_id in type_ids {
        if let Some(type_rec) = graph.get(type_id) {
            if let Some(type_name) = type_rec.string_arg(2, direct, losses) {
                attrs.insert(
                    "ifc.type_name".to_owned(),
                    AttributeValue::String(type_name),
                );
            }
            // IFCTYPEOBJECT.HasPropertySets is arg 5.
            if let Some(has_psets) = type_rec.list_arg(5) {
                for pset_val in has_psets {
                    if let Some(pset_id) = pset_val.as_ref_id() {
                        collect_property_definition(
                            graph, pset_id, units, direct, &mut attrs, losses,
                        );
                    }
                }
            }
        }
        if let Some(type_psets) = psets_by_obj.get(&type_id) {
            for &pset_id in type_psets {
                collect_property_definition(graph, pset_id, units, direct, &mut attrs, losses);
            }
        }
    }

    // Instance-level properties and quantities override type values.
    if let Some(inst_psets) = psets_by_obj.get(&rec.id) {
        for &pset_id in inst_psets {
            collect_property_definition(graph, pset_id, units, direct, &mut attrs, losses);
        }
    }

    // Material attributes.
    if let Some(mat) = material {
        if let Some(name) = &mat.name {
            attrs.insert(
                "ifc.material".to_owned(),
                AttributeValue::String(name.clone()),
            );
        }
        if let Some(cat) = &mat.category {
            attrs.insert(
                "ifc.material.category".to_owned(),
                AttributeValue::String(cat.clone()),
            );
        }
        if !mat.layers.is_empty() {
            attrs.insert(
                "ifc.material.layers".to_owned(),
                AttributeValue::String(mat.layers.join("; ")),
            );
        }
        if !mat.constituents.is_empty() {
            attrs.insert(
                "ifc.material.constituents".to_owned(),
                AttributeValue::String(mat.constituents.join("; ")),
            );
        }
        if !mat.profiles.is_empty() {
            attrs.insert(
                "ifc.material.profiles".to_owned(),
                AttributeValue::String(mat.profiles.join("; ")),
            );
        }
    }

    // Void and fill relationship metadata.
    if let Some(ids) = ctx.void_fill.voided_by.get(&rec.id) {
        attrs.insert(
            "ifc.voided_by".to_owned(),
            AttributeValue::String(format_ref_set(ids)),
        );
    }
    if let Some(ids) = ctx.void_fill.voids_element.get(&rec.id) {
        attrs.insert(
            "ifc.voids_element".to_owned(),
            AttributeValue::String(format_ref_set(ids)),
        );
    }
    if let Some(ids) = ctx.void_fill.filled_by.get(&rec.id) {
        attrs.insert(
            "ifc.filled_by".to_owned(),
            AttributeValue::String(format_ref_set(ids)),
        );
    }
    if let Some(ids) = ctx.void_fill.fills_opening.get(&rec.id) {
        attrs.insert(
            "ifc.fills_opening".to_owned(),
            AttributeValue::String(format_ref_set(ids)),
        );
    }

    for (seq, (name, value)) in attrs.into_iter().enumerate() {
        let attr_id = AttributeId::mint(format!("ifc:model:attribute#attr-{def_key}-{seq:04}"))
            .map_err(|e| CodecError::malformed(format_args!("attribute id: {e}")))?;
        let mut attr = SourceAttribute::new(
            attr_id,
            AttributeTarget::ProductDefinition(def_id.clone()).into(),
            name,
        );
        attr.values.push(Some(value));
        ir.model.attributes.push(attr);
    }
    Ok(())
}

fn collect_property_definition(
    graph: &EntityGraph,
    pdef_id: u64,
    units: &UnitFactors,
    direct: DirectText,
    out: &mut BTreeMap<String, AttributeValue>,
    losses: &mut Vec<LossNote>,
) {
    let Some(pdef) = graph.get(pdef_id) else {
        return;
    };
    let set_name = pdef
        .string_arg(2, direct, losses)
        .unwrap_or_else(|| pdef.type_name.clone());
    match pdef.type_name.as_str() {
        "IFCPROPERTYSET" => {
            let Some(props) = pdef.list_arg(4) else {
                return;
            };
            let mut visiting = BTreeSet::new();
            let mut prop_ctx = PropCtx {
                graph,
                units,
                direct,
                visiting: &mut visiting,
                out,
                losses,
            };
            for prop_val in props {
                let Some(prop_id) = prop_val.as_ref_id() else {
                    continue;
                };
                collect_property_item(&mut prop_ctx, prop_id, &set_name, 0);
            }
        }
        "IFCELEMENTQUANTITY" => {
            let Some(quants) = pdef.list_arg(5) else {
                return;
            };
            for q_val in quants {
                let Some(q_id) = q_val.as_ref_id() else {
                    continue;
                };
                let Some(q) = graph.get(q_id) else {
                    continue;
                };
                let Some(q_name) = q.string_arg(0, direct, losses) else {
                    continue;
                };
                let Some(raw) = q.number_arg(3) else {
                    continue;
                };
                let q_units = units.with_override(graph, q.ref_arg(2), direct);
                let val = match q.type_name.as_str() {
                    "IFCQUANTITYLENGTH" => {
                        AttributeValue::quantity(raw * q_units.length_to_mm, Quantity::LENGTH)
                    }
                    "IFCQUANTITYAREA" => {
                        AttributeValue::quantity(raw * q_units.area_to_mm2, Quantity::AREA)
                    }
                    "IFCQUANTITYVOLUME" => AttributeValue::quantity(
                        raw * q_units.volume_to_mm3,
                        Quantity::of(3, 0, 0, 0),
                    ),
                    "IFCQUANTITYWEIGHT" => {
                        AttributeValue::quantity(raw * q_units.mass_to_kg, Quantity::of(0, 1, 0, 0))
                    }
                    "IFCQUANTITYTIME" => {
                        AttributeValue::quantity(raw * q_units.time_to_s, Quantity::of(0, 0, 0, 1))
                    }
                    "IFCQUANTITYCOUNT" => q
                        .arg(3)
                        .and_then(IfcValue::as_int)
                        .map(AttributeValue::Integer)
                        .or_else(|| AttributeValue::float(raw)),
                    _ => None,
                };
                if let Some(val) = val {
                    out.insert(format!("{set_name}.{q_name}"), val);
                }
            }
        }
        _ => {}
    }
}

struct PropCtx<'a> {
    graph: &'a EntityGraph,
    units: &'a UnitFactors,
    direct: DirectText,
    visiting: &'a mut BTreeSet<u64>,
    out: &'a mut BTreeMap<String, AttributeValue>,
    losses: &'a mut Vec<LossNote>,
}

fn collect_property_item(ctx: &mut PropCtx<'_>, prop_id: u64, prefix: &str, depth: usize) {
    let graph = ctx.graph;
    let units = ctx.units;
    let direct = ctx.direct;
    if depth >= MAX_COMPLEX_PROP_DEPTH || !ctx.visiting.insert(prop_id) {
        return;
    }
    let Some(prop) = graph.get(prop_id) else {
        ctx.visiting.remove(&prop_id);
        return;
    };
    let Some(prop_name) = prop.string_arg(0, direct, ctx.losses) else {
        ctx.visiting.remove(&prop_id);
        return;
    };
    let key = format!("{prefix}.{prop_name}");
    match prop.type_name.as_str() {
        "IFCPROPERTYSINGLEVALUE" => {
            if let Some(nominal) = prop.arg(2) {
                let eff_units = units.with_override(graph, prop.ref_arg(3), direct);
                if let Some(val) = decode_property_value(nominal, &eff_units, direct, ctx.losses) {
                    ctx.out.insert(key, val);
                }
            }
        }
        "IFCPROPERTYENUMERATEDVALUE" => {
            if let Some(items) = prop.list_arg(2) {
                let decoded: Vec<AttributeValue> = items
                    .iter()
                    .filter_map(|v| decode_property_value(v, units, direct, ctx.losses))
                    .collect();
                if decoded.len() == 1 {
                    if let Some(only) = decoded.into_iter().next() {
                        ctx.out.insert(key, only);
                    }
                } else if !decoded.is_empty() {
                    let joined = decoded
                        .iter()
                        .map(format_attr_value)
                        .collect::<Vec<_>>()
                        .join(", ");
                    ctx.out.insert(key, AttributeValue::String(joined));
                }
            }
        }
        "IFCPROPERTYLISTVALUE" => {
            if let Some(items) = prop.list_arg(2) {
                let eff_units = units.with_override(graph, prop.ref_arg(3), direct);
                let decoded: Vec<AttributeValue> = items
                    .iter()
                    .filter_map(|v| decode_property_value(v, &eff_units, direct, ctx.losses))
                    .collect();
                if decoded.len() == 1 {
                    if let Some(only) = decoded.into_iter().next() {
                        ctx.out.insert(key, only);
                    }
                } else if !decoded.is_empty() {
                    let joined = decoded
                        .iter()
                        .map(format_attr_value)
                        .collect::<Vec<_>>()
                        .join(", ");
                    ctx.out.insert(key, AttributeValue::String(joined));
                }
            }
        }
        "IFCPROPERTYBOUNDEDVALUE" => {
            let eff_units = units.with_override(graph, prop.ref_arg(4), direct);
            if let Some(upper) = prop.arg(2) {
                if let Some(val) = decode_property_value(upper, &eff_units, direct, ctx.losses) {
                    ctx.out.insert(format!("{key}.UpperBound"), val);
                }
            }
            if let Some(lower) = prop.arg(3) {
                if let Some(val) = decode_property_value(lower, &eff_units, direct, ctx.losses) {
                    ctx.out.insert(format!("{key}.LowerBound"), val);
                }
            }
            if let Some(setpoint) = prop.arg(5) {
                if let Some(val) = decode_property_value(setpoint, &eff_units, direct, ctx.losses) {
                    ctx.out.insert(format!("{key}.SetPoint"), val);
                }
            }
        }
        "IFCPROPERTYTABLEVALUE" => {
            let def_units = units.with_override(graph, prop.ref_arg(5), direct);
            let val_units = units.with_override(graph, prop.ref_arg(6), direct);
            let defining = prop.list_arg(2).unwrap_or(&[]);
            let defined = prop.list_arg(3).unwrap_or(&[]);
            let count = defining.len().max(defined.len());
            let mut pairs = Vec::new();
            for i in 0..count {
                let k_str = defining
                    .get(i)
                    .and_then(|v| decode_property_value(v, &def_units, direct, ctx.losses))
                    .map(|v| format_attr_value(&v));
                let v_str = defined
                    .get(i)
                    .and_then(|v| decode_property_value(v, &val_units, direct, ctx.losses))
                    .map(|v| format_attr_value(&v));
                match (k_str, v_str) {
                    (Some(k), Some(v)) => pairs.push(format!("{k}={v}")),
                    (Some(k), None) => pairs.push(k),
                    (None, Some(v)) => pairs.push(v),
                    (None, None) => {}
                }
            }
            if !pairs.is_empty() {
                ctx.out
                    .insert(key, AttributeValue::String(pairs.join("; ")));
            }
        }
        "IFCCOMPLEXPROPERTY" => {
            if let Some(children) = prop.list_arg(3) {
                if let Some(next_depth) = depth.checked_add(1) {
                    for child in children {
                        if let Some(child_id) = child.as_ref_id() {
                            collect_property_item(ctx, child_id, &key, next_depth);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    ctx.visiting.remove(&prop_id);
}

fn format_attr_value(val: &AttributeValue) -> String {
    match val {
        AttributeValue::String(s) | AttributeValue::Reference(s) => s.clone(),
        AttributeValue::Boolean(b) => b.to_string(),
        AttributeValue::Integer(i) => i.to_string(),
        AttributeValue::Float(f) => format!("{}", f.get()),
        AttributeValue::Quantity { value, .. } => format!("{}", value.get()),
        _ => format!("{val:?}"),
    }
}

fn decode_property_value(
    val: &IfcValue,
    units: &UnitFactors,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<AttributeValue> {
    let (type_name, inner) = val.unwrap_typed();
    match inner {
        IfcValue::Null | IfcValue::Derived | IfcValue::Other => None,
        IfcValue::String(bytes) => {
            decode_non_empty_string(bytes, direct, losses).map(AttributeValue::String)
        }
        IfcValue::Enum(name) => match type_name {
            "IFCBOOLEAN" | "IFCLOGICAL" => match name.as_str() {
                "T" | "TRUE" => Some(AttributeValue::Boolean(true)),
                "F" | "FALSE" => Some(AttributeValue::Boolean(false)),
                _ => Some(AttributeValue::String(name.clone())),
            },
            _ => Some(AttributeValue::String(name.clone())),
        },
        IfcValue::Int(i) => Some(AttributeValue::Integer(*i)),
        IfcValue::Real(r) => {
            let scaled = match type_name {
                "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" | "IFCNONNEGATIVELENGTHMEASURE" => {
                    return AttributeValue::quantity(r * units.length_to_mm, Quantity::LENGTH);
                }
                "IFCAREAMEASURE" => {
                    return AttributeValue::quantity(r * units.area_to_mm2, Quantity::AREA);
                }
                "IFCVOLUMEMEASURE" => {
                    return AttributeValue::quantity(
                        r * units.volume_to_mm3,
                        Quantity::of(3, 0, 0, 0),
                    );
                }
                "IFCMASSMEASURE" => {
                    return AttributeValue::quantity(
                        r * units.mass_to_kg,
                        Quantity::of(0, 1, 0, 0),
                    );
                }
                "IFCPLANEANGLEMEASURE" | "IFCPOSITIVEPLANEANGLEMEASURE" => {
                    return AttributeValue::quantity(r * units.angle_to_rad, Quantity::ANGLE);
                }
                "IFCTIMEMEASURE" => {
                    return AttributeValue::quantity(r * units.time_to_s, Quantity::of(0, 0, 0, 1));
                }
                _ => *r,
            };
            FiniteReal::new(scaled).map(AttributeValue::Float)
        }
        IfcValue::Ref(id) => Some(AttributeValue::Reference(format!("#{id}"))),
        IfcValue::List(_) | IfcValue::Typed { .. } => None,
    }
}
