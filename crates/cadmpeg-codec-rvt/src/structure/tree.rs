// SPDX-License-Identifier: Apache-2.0
//! Deterministic CADIR document-tree builder for Autodesk Revit placement,
//! levels, categories, families, types, groups, assemblies, links, site
//! coordinates, phases, design options, and worksets.
//!
//! Every placed element appears **exactly once** in the occurrence tree:
//! `Project -> Storey -> Category -> [Group | Assembly | Link | Instance]`.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{LayerId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::dialect::DocumentKind;
use crate::geometry::ElementGeometry;
use crate::ids::{
    self, category_def_id, container_occ_id, storey_def_id, workset_layer_id, wrapper_def_id,
    DocKey,
};
use crate::loss::RvtLossCode;
use crate::metadata::TransmissionMetadata;
use crate::model::{ElementPlacement, RvtModel};
use crate::params::builtins::builtin_category_name;
use crate::space;

use super::visibility::{
    active_group_members, active_site_shared_pose, confirmed_nested_instances,
    element_phase_status, fallback_level_for_elevation, relative_transform, resolve_design_options,
    room_phase_visible, validate_nesting, PhaseStatus, ResolvedDesignOptions,
};
use super::{FamilyInstanceRecord, LinkInstanceRecord, LinkSymbolRecord, PlacementData};

/// Sentinel key used for elements with no resolved level.
const UNASSIGNED_LEVEL_KEY: u64 = 0;

/// Maximum coordinate magnitude for `GeoSite` latitude/longitude checks.
const HALF_PI: f64 = core::f64::consts::FRAC_PI_2;
const PI: f64 = core::f64::consts::PI;

fn doc_attr(ir: &mut CadIr, key: &str, value: AttributeValue) {
    let id = ids::attribute_id(DocKey::Main, 0, &format!("doc-{key}"));
    let mut attr = SourceAttribute::new(id, AttributeTarget::Document.into(), key.to_owned());
    attr.values = vec![Some(value)];
    ir.model.attributes.push(attr);
}

fn doc_int_attr(ir: &mut CadIr, key: &str, value: impl TryInto<i64>) {
    if let Ok(v) = value.try_into() {
        doc_attr(ir, key, AttributeValue::Integer(v));
    }
}

fn occ_attr(
    ir: &mut CadIr,
    elem_id: u64,
    occ_id: &OccurrenceId,
    name: &str,
    value: AttributeValue,
) {
    let id = ids::attribute_id(DocKey::Main, elem_id, name);
    let mut attr = SourceAttribute::new(
        id,
        AttributeTarget::Occurrence(occ_id.clone()).into(),
        name.to_owned(),
    );
    attr.values = vec![Some(value)];
    ir.model.attributes.push(attr);
}

fn occ_int_attr(
    ir: &mut CadIr,
    elem_id: u64,
    occ_id: &OccurrenceId,
    name: &str,
    value: impl TryInto<i64>,
) {
    if let Ok(v) = value.try_into() {
        occ_attr(ir, elem_id, occ_id, name, AttributeValue::Integer(v));
    }
}

fn transmission_unloaded_ids(transmission: Option<&TransmissionMetadata>) -> BTreeSet<u64> {
    let mut unloaded = BTreeSet::new();
    let Some(meta) = transmission else {
        return unloaded;
    };
    let is_transmitted = meta
        .is_transmitted
        .as_deref()
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    for ext in &meta.references {
        let Some(eid) = ext
            .element_id
            .as_deref()
            .and_then(|s| s.trim().parse::<u64>().ok())
        else {
            continue;
        };
        let state = ext.load_state.as_deref().unwrap_or("");
        if state.eq_ignore_ascii_case("Unloaded") || (is_transmitted && state.is_empty()) {
            unloaded.insert(eid);
        }
    }
    unloaded
}

fn resolve_symbol_master_chain(start_sym_id: u64, placement: &PlacementData) -> Vec<u64> {
    let mut chain = Vec::with_capacity(4);
    let mut cur = start_sym_id;
    for _ in 0..4 {
        if chain.contains(&cur) {
            break;
        }
        chain.push(cur);
        match placement.symbols.get(&cur).and_then(|s| s.master_id) {
            Some(next) if next != cur => cur = next,
            _ => break,
        }
    }
    chain
}

fn resolve_instance_category_id(
    rec: &FamilyInstanceRecord,
    placement: &PlacementData,
    model: &RvtModel,
) -> Option<i64> {
    if rec.category_id.is_some() {
        return rec.category_id;
    }
    let sym_id = rec.master_symbol_id.or(rec.drawn_symbol_id)?;
    for cid_sym in resolve_symbol_master_chain(sym_id, placement) {
        if let Some(sym) = placement.symbols.get(&cid_sym) {
            if sym.category_id.is_some() {
                return sym.category_id;
            }
            if let Some(fid) = sym.family_id {
                if let Some(cid) = placement
                    .families
                    .get(&fid)
                    .and_then(|f| f.category_id)
                    .or_else(|| model.families.get(&fid).and_then(|f| f.category_id))
                    .or_else(|| {
                        placement
                            .family_surrogates
                            .values()
                            .find(|s| s.target_elem_id == Some(fid))
                            .and_then(|s| s.category_id)
                    })
                {
                    return Some(cid);
                }
            }
        }
        if let Some(cid) = model.types.get(&cid_sym).and_then(|t| t.category_id) {
            return Some(cid);
        }
    }
    None
}

fn category_label(
    category_id: Option<i64>,
    placement: &PlacementData,
    model: &RvtModel,
) -> (String, String) {
    if let Some(cid) = category_id {
        if let Some(name) = placement.category_names.get(&cid) {
            return (format!("c{cid}"), name.clone());
        }
        if let Ok(uid) = u64::try_from(cid) {
            if let Some(name) = model.categories.get(&uid).and_then(|c| c.name.as_deref()) {
                return (format!("c{cid}"), name.to_owned());
            }
        }
        if let Some(name) = builtin_category_name(cid) {
            return (format!("c{cid}"), name.to_owned());
        }
        return (format!("c{cid}"), format!("Category {cid}"));
    }
    ("uncategorized".to_owned(), "Uncategorized".to_owned())
}

fn resolve_symbol_names(
    master_sym_id: Option<u64>,
    placement: &PlacementData,
    model: &RvtModel,
) -> (Option<String>, Option<String>) {
    let Some(sym_id) = master_sym_id else {
        return (None, None);
    };
    let mut type_name = None;
    let mut family_name = None;
    for chain_id in resolve_symbol_master_chain(sym_id, placement) {
        if let Some(sym) = placement.symbols.get(&chain_id) {
            if type_name.is_none() {
                type_name = sym.name.clone().or_else(|| {
                    placement
                        .famsym_surrogates
                        .values()
                        .find(|s| s.target_elem_id == Some(chain_id))
                        .and_then(|s| s.name.clone())
                });
            }
            if family_name.is_none() {
                family_name = sym.family_id.and_then(|fid| {
                    placement
                        .families
                        .get(&fid)
                        .and_then(|f| f.name.clone())
                        .or_else(|| model.families.get(&fid).and_then(|f| f.name.clone()))
                        .or_else(|| {
                            placement
                                .family_surrogates
                                .values()
                                .find(|s| s.target_elem_id == Some(fid))
                                .and_then(|s| s.name.clone())
                        })
                });
            }
        } else if let Some(ty) = model.types.get(&chain_id) {
            if type_name.is_none() {
                type_name.clone_from(&ty.name);
            }
            if family_name.is_none() {
                family_name = ty
                    .family_id
                    .and_then(|fid| model.families.get(&fid).and_then(|f| f.name.clone()));
            }
        }
        if type_name.is_some() && family_name.is_some() {
            break;
        }
    }
    (family_name, type_name)
}

fn format_family_instance_name(
    rec: &FamilyInstanceRecord,
    placement: &PlacementData,
    model: &RvtModel,
) -> String {
    let (family_name, type_name) = resolve_symbol_names(rec.master_symbol_id, placement, model);
    match (family_name, type_name) {
        (Some(f), Some(t)) => format!("{f}:{t}:{}", rec.id),
        (None, Some(t)) => format!("{t}:{}", rec.id),
        _ => format!("FamilyInstance:{}", rec.id),
    }
}

fn is_family_adaptive(rec: &FamilyInstanceRecord, placement: &PlacementData) -> bool {
    if rec.is_adaptive() {
        return true;
    }
    let Some(sym_id) = rec.master_symbol_id else {
        return false;
    };
    let Some(fam_id) = placement.symbols.get(&sym_id).and_then(|s| s.family_id) else {
        return false;
    };
    placement
        .family_surrogates
        .values()
        .any(|s| s.target_elem_id == Some(fam_id) && s.is_adaptive)
}

fn resolve_visibility_flags(
    phase_order: &[u64],
    design_options: &ResolvedDesignOptions,
    created_phase: Option<u64>,
    demolished_phase: Option<u64>,
    design_option_id: Option<u64>,
    invisible_flag: bool,
) -> (Option<bool>, Option<PhaseStatus>, Option<bool>) {
    let phase_status = element_phase_status(phase_order, created_phase, demolished_phase);
    let phase_visible = phase_status.is_none_or(PhaseStatus::is_visible);
    let option_primary = design_option_id.and_then(|id| {
        if design_options.primary_options.contains(&id) {
            Some(true)
        } else if design_options.non_primary_options.contains(&id) {
            Some(false)
        } else {
            None
        }
    });
    let option_visible = option_primary != Some(false);
    let visible = if invisible_flag || !phase_visible || !option_visible {
        Some(false)
    } else {
        None
    };
    (visible, phase_status, option_primary)
}

fn resolve_level_id(raw_id: Option<u64>, placement: &PlacementData) -> Option<u64> {
    let id = raw_id?;
    if placement.levels.contains_key(&id) {
        return Some(id);
    }
    let alias = placement.level_aliases.get(&id)?;
    if let Some(alias_name) = alias.name.as_deref() {
        let exact_match = placement
            .levels
            .values()
            .find(|l| {
                l.name.as_deref() == Some(alias_name)
                    && match (l.elevation_ft, alias.elevation_ft) {
                        (Some(a), Some(b)) => (a - b).abs() <= 0.01,
                        _ => true,
                    }
            })
            .map(|l| l.id);
        if exact_match.is_some() {
            return exact_match;
        }
    }
    let elev_ft = alias.elevation_ft?;
    placement
        .levels
        .values()
        .find(|l| l.elevation_ft.is_some_and(|e| (e - elev_ft).abs() <= 0.01))
        .map(|l| l.id)
}

fn resolve_instance_level(rec: &FamilyInstanceRecord, placement: &PlacementData) -> Option<u64> {
    if let Some(lid) = resolve_level_id(rec.level_id, placement) {
        return Some(lid);
    }
    if rec.work_plane_based() {
        if let Some(slid) = resolve_level_id(rec.schedule_level_id, placement) {
            return Some(slid);
        }
    }
    if let Some(host_id) = rec.host_id {
        if let Some(plane) = placement.sketch_planes.get(&host_id) {
            if let Some(lid) = resolve_level_id(plane.datum_plane_id, placement) {
                return Some(lid);
            }
        }
    }
    if let Some(driver) = &rec.curve_driven {
        if let Some(lid) = resolve_level_id(driver.ref_level_id, placement) {
            return Some(lid);
        }
        if let Some(lid) = driver
            .ref_level_ids
            .iter()
            .copied()
            .find_map(|id| resolve_level_id(Some(id), placement))
        {
            return Some(lid);
        }
    }
    let z_ft = rec
        .transform_mm
        .map(|xf| xf.rows()[2][3] / space::FEET_TO_MM)
        .or(rec.elevation_ft)?;
    fallback_level_for_elevation(&placement.levels, z_ft)
}

fn resolve_host_chain(
    host_id: Option<u64>,
    placement: &PlacementData,
) -> (Option<u64>, Option<u64>, Option<u64>) {
    let Some(hid) = host_id else {
        return (None, None, None);
    };
    if let Some(plane) = placement.sketch_planes.get(&hid) {
        return (Some(hid), plane.face_host_elem_id, plane.datum_plane_id);
    }
    (Some(hid), None, None)
}

fn ensure_def(
    defs: &mut BTreeMap<ProductDefinitionId, ProductDefinition>,
    id: &ProductDefinitionId,
    kind: ProductDefinitionKind,
    name: String,
    _native_id: Option<u64>,
) {
    defs.entry(id.clone()).or_insert_with(|| {
        let mut def = ProductDefinition::new(id.clone(), Storage::Embedded);
        def.kind = Some(kind);
        def.source_name = Some(name);
        def
    });
}

fn ensure_layer(
    layers: &mut BTreeMap<LayerId, PresentationLayer>,
    id: LayerId,
    name: String,
    visible: Option<bool>,
    _native_id: Option<u64>,
) {
    layers.entry(id.clone()).or_insert_with(|| {
        let mut layer = PresentationLayer::new(id, name);
        layer.visible = visible;
        layer
    });
}

fn add_to_layer(
    layers: &mut BTreeMap<LayerId, PresentationLayer>,
    layer_id: &LayerId,
    occ_id: &OccurrenceId,
) {
    if let Some(layer) = layers.get_mut(layer_id) {
        layer.items.insert(
            PresentationItem::Occurrence {
                occurrence: occ_id.clone(),
            }
            .into(),
        );
    }
}

fn attach_geom_to_def(eg: &ElementGeometry, def: &mut ProductDefinition) {
    for bid in &eg.bodies {
        if !def.bodies.contains(bid) {
            def.bodies.push(bid.clone());
        }
    }
}

/// Bundled read-only inputs for [`emit_structure`].
pub(crate) struct StructureInputs<'a> {
    pub(crate) kind: DocumentKind,
    pub(crate) model: &'a RvtModel,
    pub(crate) placement: &'a PlacementData,
    pub(crate) elem_geoms: &'a BTreeMap<u64, ElementGeometry>,
    pub(crate) extra_placements: &'a [ElementPlacement],
    pub(crate) transmission: Option<&'a TransmissionMetadata>,
}

/// Emits the complete Revit placement structure into `ir`.
pub(crate) fn emit_structure(
    ctx: &DecodeContext<'_>,
    inputs: &StructureInputs<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let StructureInputs {
        kind,
        model,
        placement,
        elem_geoms,
        extra_placements,
        transmission,
    } = *inputs;
    ir.up_axis = Some(UpAxis::Z);
    let root_id = ids::root_definition_id();
    let root_kind = match kind {
        DocumentKind::Project => ProductDefinitionKind::Assembly,
        DocumentKind::Family => ProductDefinitionKind::Part,
    };
    if let Some(root_def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|d| d.id == root_id)
    {
        root_def.kind = Some(root_kind);
    } else if let Some(root_def) =
        ir.state_root_definition(ctx, root_id, ExternalDocument::default())?
    {
        root_def.kind = Some(root_kind);
    }

    // Report transform errors collected during graph extraction.
    for (eid, msg) in &placement.transform_errors {
        losses.push(RvtLossCode::PlacementTransformInvalid.note(format!("element {eid}: {msg}")));
    }

    // Resolve site, shared coordinates, base points, true north, phases,
    // design options, and worksets into document-level attributes and layers.
    emit_site_and_coordinates(placement, ir, losses);
    let resolved_options = resolve_design_options(&placement.design_option_sets);
    for set_id in &resolved_options.unresolved_sets {
        losses.push(RvtLossCode::DesignOptionUnresolved.note(format!(
            "DesignOptionSet {set_id} has no valid primary option; keeping members visible"
        )));
    }
    emit_phases_and_options(placement, &resolved_options, ir);
    if !placement.room_phases.is_empty() {
        let mut visible_rooms = 0_i64;
        let mut hidden_rooms = 0_i64;
        for &pid in placement.room_phases.values() {
            if room_phase_visible(&placement.project_phase_order, Some(pid)) {
                visible_rooms += 1;
            } else {
                hidden_rooms += 1;
            }
        }
        doc_attr(
            ir,
            "rvt.visible_room_count",
            AttributeValue::Integer(visible_rooms),
        );
        doc_attr(
            ir,
            "rvt.hidden_room_count",
            AttributeValue::Integer(hidden_rooms),
        );
    }

    let mut layers: BTreeMap<LayerId, PresentationLayer> = BTreeMap::new();
    for level in placement.levels.values() {
        let name = level
            .name
            .clone()
            .unwrap_or_else(|| format!("Level {}", level.id));
        let lid = ids::level_layer_id(level.id);
        ensure_layer(&mut layers, lid.clone(), name, None, Some(level.id));
        if let Some(elev_ft) = level.elevation_ft {
            if let Some(finite) = cadmpeg_ir::scalar::FiniteReal::new(space::feet_to_mm(elev_ft)) {
                let target = AttributeTarget::Record {
                    arena: cadmpeg_core::nonblank_const!("presentation_layers"),
                    id: lid.clone().into(),
                };
                let mut attr = SourceAttribute::new(
                    ids::attribute_id(DocKey::Main, level.id, "level-elev"),
                    target.into(),
                    "rvt.elevation_mm".to_owned(),
                );
                attr.values = vec![Some(AttributeValue::Float(finite))];
                ir.model.attributes.push(attr);
            }
        }
        if let Some(story) = level.is_building_story {
            let target = AttributeTarget::Record {
                arena: cadmpeg_core::nonblank_const!("presentation_layers"),
                id: lid.into(),
            };
            let mut attr = SourceAttribute::new(
                ids::attribute_id(DocKey::Main, level.id, "level-story"),
                target.into(),
                "rvt.is_building_story".to_owned(),
            );
            attr.values = vec![Some(AttributeValue::Boolean(story))];
            ir.model.attributes.push(attr);
        }
    }
    for ws in &placement.worksets {
        ensure_layer(
            &mut layers,
            workset_layer_id(ws.id),
            ws.name.clone(),
            ws.visible_default,
            None,
        );
    }
    if !placement.worksets.is_empty() {
        doc_int_attr(ir, "rvt.workset_count", placement.worksets.len());
    }

    // Report partial-support placement families (arrays, parts, adaptive).
    if !placement.arrays.is_empty() {
        doc_int_attr(ir, "rvt.array_count", placement.arrays.len());
        losses.push(RvtLossCode::PlacementClassPartial.note(format!(
            "{} array record(s) (`Pattern`/`RadialArray`) recorded as attributes; parametric array regeneration is not decoded",
            placement.arrays.len()
        )));
    }
    if !placement.part_makers.is_empty() || !placement.parts.is_empty() {
        doc_int_attr(ir, "rvt.part_maker_count", placement.part_makers.len());
        doc_int_attr(ir, "rvt.part_count", placement.parts.len());
        losses.push(RvtLossCode::PlacementClassPartial.note(format!(
            "{} `PartMaker` and {} `DPart` record(s) recorded as structure attributes; divided part geometry cutting is not decoded",
            placement.part_makers.len(),
            placement.parts.len()
        )));
    }
    if !placement.adaptive_instance_ids.is_empty() || !placement.adaptive_points.is_empty() {
        doc_int_attr(
            ir,
            "rvt.adaptive_instance_count",
            placement.adaptive_instance_ids.len(),
        );
        losses.push(RvtLossCode::PlacementClassPartial.note(format!(
            "{} adaptive component instance(s) and {} adaptive point(s) recorded; adaptive constraint solving is not decoded",
            placement.adaptive_instance_ids.len(),
            placement.adaptive_points.len()
        )));
    }

    // Prepare ProductDefinitions, Occurrences, and container buckets.
    let mut defs: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();
    let mut occs: Vec<Occurrence> = Vec::new();
    let mut root_occs: Vec<OccurrenceId> = Vec::new();
    let mut storey_occs: BTreeMap<u64, Vec<OccurrenceId>> = BTreeMap::new();
    let mut cat_occs: BTreeMap<(u64, String), Vec<OccurrenceId>> = BTreeMap::new();
    let mut cat_names: BTreeMap<(u64, String), String> = BTreeMap::new();

    // Index reusable type ProductDefinitions (one per referenced symbol) and
    // attach their saved channel-103 bodies/tessellations once.
    let mut geom_attached_ids: BTreeSet<u64> = BTreeSet::new();
    for (&sym_id, sym) in &placement.symbols {
        let def_id = ids::family_type_definition_id(DocKey::Main, sym_id);
        let name = sym
            .name
            .clone()
            .unwrap_or_else(|| format!("{}:{sym_id}", sym.class_name));
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Part,
            name,
            Some(sym_id),
        );
        if let Some(eg) = elem_geoms.get(&sym_id) {
            if let Some(def) = defs.get_mut(&def_id) {
                attach_geom_to_def(eg, def);
                geom_attached_ids.insert(sym_id);
            }
        }
    }

    // Validate nested shared family instance links.
    let (nested_fi_parent, one_sided_nested, fi_cycles) = confirmed_nested_instances(placement);
    for id in one_sided_nested {
        losses.push(RvtLossCode::PlacementUnresolvedRef.note(format!(
            "FamilyInstance {id} names a super-instance that does not list it back in m_subInstTable"
        )));
    }
    for id in fi_cycles {
        losses.push(RvtLossCode::PlacementCycleDetected.note(format!(
            "FamilyInstance {id} participates in a nesting cycle or exceeds depth limit"
        )));
    }
    let mut fi_children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&child_id, &parent_id) in &nested_fi_parent {
        fi_children.entry(parent_id).or_default().push(child_id);
    }

    // Validate attached linked model parent-child links.
    let link_parent_candidates: BTreeMap<u64, u64> = placement
        .link_instances
        .iter()
        .filter_map(|(&id, rec)| {
            let pid = rec.parent_instance_id?;
            placement
                .link_instances
                .contains_key(&pid)
                .then_some((id, pid))
        })
        .collect();
    let (link_parent, link_cycles) = validate_nesting(&link_parent_candidates);
    for id in link_cycles {
        losses.push(RvtLossCode::PlacementCycleDetected.note(format!(
            "RvtLinkInstance {id} participates in a link nesting cycle or exceeds depth limit"
        )));
    }
    let mut link_children: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&child_id, &parent_id) in &link_parent {
        link_children.entry(parent_id).or_default().push(child_id);
    }

    // Identify active model groups (exclude view-specific detail groups).
    let mut detail_group_ids: BTreeSet<u64> = BTreeSet::new();
    let mut attached_details_by_parent: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut model_group_members: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (&gid, group) in &placement.groups {
        let gtype = group
            .type_id
            .and_then(|tid| placement.group_types.get(&tid));
        let is_detail = group.is_detail_presentation
            || gtype.is_some_and(|t| t.is_detail_group && !t.is_model_group);
        if is_detail {
            detail_group_ids.insert(gid);
            if let Some(parent_id) = group
                .attached_parent_id
                .or_else(|| gtype.and_then(|t| t.attached_parent_id))
            {
                attached_details_by_parent
                    .entry(parent_id)
                    .or_default()
                    .push(gid);
            }
            continue;
        }
        let members = active_group_members(group);
        if !members.is_empty() {
            model_group_members.insert(gid, members);
        }
    }

    // Build member -> single owning container map for groups, assemblies,
    // beam systems, and trusses (each element placed EXACTLY ONCE).
    let extra_ids: BTreeSet<u64> = extra_placements.iter().map(|ep| ep.elem_id).collect();
    let is_placeable =
        |mid: u64| placement.family_instances.contains_key(&mid) || extra_ids.contains(&mid);
    let mut member_owner: BTreeMap<u64, (ContainerKind, u64)> = BTreeMap::new();
    for (&aid, asm) in &placement.assemblies {
        for &mid in &asm.member_ids {
            if is_placeable(mid) {
                member_owner
                    .entry(mid)
                    .or_insert((ContainerKind::Assembly, aid));
            }
        }
    }
    for (&jid, js) in &placement.joist_systems {
        for &mid in &js.member_beam_ids {
            if placement.family_instances.contains_key(&mid) {
                member_owner
                    .entry(mid)
                    .or_insert((ContainerKind::JoistSystem, jid));
            }
        }
    }
    for (&tid, tr) in &placement.trusses {
        for &mid in &tr.member_ids {
            if placement.family_instances.contains_key(&mid) {
                member_owner
                    .entry(mid)
                    .or_insert((ContainerKind::Truss, tid));
            }
        }
    }
    // Nested groups: map child group -> parent model group (cycle-checked).
    let mut group_parent_candidates: BTreeMap<u64, u64> = BTreeMap::new();
    for (&gid, members) in &model_group_members {
        for &mid in members {
            if model_group_members.contains_key(&mid) {
                group_parent_candidates.entry(mid).or_insert(gid);
            } else if is_placeable(mid) {
                member_owner
                    .entry(mid)
                    .or_insert((ContainerKind::Group, gid));
            }
        }
    }
    let (group_parent, group_cycles) = validate_nesting(&group_parent_candidates);
    for gid in group_cycles {
        losses.push(RvtLossCode::PlacementCycleDetected.note(format!(
            "ElementGroup {gid} participates in a group nesting cycle or exceeds depth limit"
        )));
    }

    // Track array membership lookup by element id.
    let mut array_of_elem: BTreeMap<u64, Vec<(u64, bool)>> = BTreeMap::new();
    for (&aid, arr) in &placement.arrays {
        for &mid in &arr.origin_member_ids {
            array_of_elem.entry(mid).or_default().push((aid, true));
        }
        for &mid in &arr.copy_member_ids {
            array_of_elem.entry(mid).or_default().push((aid, false));
        }
    }

    // Emit external ProductDefinitions for linked models (never opened).
    let unloaded_from_tx = transmission_unloaded_ids(transmission);
    for (&sym_id, sym) in &placement.link_symbols {
        let def_id = ids::inplace_definition_id(DocKey::Main, sym_id);
        let mut ext_doc = ExternalDocument::default();
        if let Some(path) = &sym.saved_path {
            if let Some(nb) = NonBlankString::new(path.clone()) {
                ext_doc.path = Some(nb);
            }
        }
        if let Some(guid) = &sym.model_guid {
            if let Some(nb) = NonBlankString::new(guid.clone()) {
                ext_doc.document_id = Some(nb);
            }
        }
        let mut def = ProductDefinition::new(def_id.clone(), Storage::External(ext_doc));
        def.kind = Some(ProductDefinitionKind::Assembly);
        def.source_name = sym
            .name
            .clone()
            .or_else(|| Some(format!("RvtLinkSymbol:{sym_id}")));
        defs.insert(def_id, def);
    }

    // Emit RvtLinkInstance occurrences (attached nested links wrapped cleanly so
    // Storage::External definitions remain empty).
    let mut placed_links: BTreeSet<u64> = BTreeSet::new();
    let link_ids: Vec<u64> = placement.link_instances.keys().copied().collect();
    let mut out = TreeOut {
        defs: &mut defs,
        occs: &mut occs,
        layers: &mut layers,
        ir,
        losses,
    };
    let link_ctx = LinkCtx {
        placement,
        unloaded_from_tx: &unloaded_from_tx,
        link_children: &link_children,
        link_parent: &link_parent,
        resolved_options: &resolved_options,
    };
    for lid in link_ids {
        if link_parent.contains_key(&lid) {
            continue;
        }
        emit_link_subtree(
            &link_ctx,
            &mut out,
            &mut placed_links,
            &mut root_occs,
            lid,
            None,
        );
    }

    // Emit FamilyInstances (and confirmed nested shared subtrees) exactly once.
    let mut container_occs: BTreeMap<(ContainerKind, u64), Vec<OccurrenceId>> = BTreeMap::new();
    let mut placed_fi: BTreeSet<u64> = BTreeSet::new();
    let fi_ids: Vec<u64> = placement.family_instances.keys().copied().collect();
    let fi_ctx = FiCtx {
        placement,
        model,
        elem_geoms,
        fi_children: &fi_children,
        resolved_options: &resolved_options,
        array_of_elem: &array_of_elem,
    };
    for fid in fi_ids {
        if nested_fi_parent.contains_key(&fid) {
            continue;
        }
        let Some(rec) = placement.family_instances.get(&fid) else {
            continue;
        };
        let parent_container = member_owner.get(&fid).copied();
        // Skip unplaced template instances owned by a group/container unless
        // they belong to an active placed model group, assembly, beam system,
        // or truss.
        if rec.unplaced_owner_id.is_some() && parent_container.is_none() {
            continue;
        }
        let occ_id = emit_fi_subtree(&fi_ctx, &mut out, &mut placed_fi, fid, None);
        if let Some(container) = parent_container {
            container_occs.entry(container).or_default().push(occ_id);
        } else {
            let level_id = resolve_instance_level(rec, placement).unwrap_or(UNASSIGNED_LEVEL_KEY);
            let cat_id = resolve_instance_category_id(rec, placement, model);
            let (cat_key, cat_name) = category_label(cat_id, placement, model);
            cat_names
                .entry((level_id, cat_key.clone()))
                .or_insert(cat_name);
            cat_occs
                .entry((level_id, cat_key))
                .or_default()
                .push(occ_id.clone());
            if level_id != UNASSIGNED_LEVEL_KEY {
                add_to_layer(out.layers, &ids::level_layer_id(level_id), &occ_id);
            }
        }
    }

    for &fid in &placed_fi {
        geom_attached_ids.insert(fid);
    }

    // Place building-domain elements once in the same Storey -> Category (or
    // owning Group/Assembly) tree, preserving phase/option/workset state.
    let existing_def_ids: BTreeSet<ProductDefinitionId> = out
        .ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.clone())
        .collect();
    for ep in extra_placements {
        geom_attached_ids.insert(ep.elem_id);
        let occ_id = ids::occurrence_id(DocKey::Main, ep.elem_id, ep.occ_part);
        let (visible, phase_status, option_primary) = resolve_visibility_flags(
            &placement.project_phase_order,
            &resolved_options,
            ep.created_phase_id,
            ep.demolished_phase_id,
            ep.design_option_id,
            false,
        );
        let mut occ = Occurrence::new(occ_id.clone(), ep.def_id.clone(), ep.transform_mm);
        occ.name = Some(ep.label.clone());
        occ.visible = visible;
        out.occs.push(occ);
        if let Some(ps) = phase_status {
            occ_attr(
                out.ir,
                ep.elem_id,
                &occ_id,
                "rvt.phase_status",
                AttributeValue::String(ps.as_str().to_owned()),
            );
        }
        if let Some(primary) = option_primary {
            occ_attr(
                out.ir,
                ep.elem_id,
                &occ_id,
                "rvt.design_option_primary",
                AttributeValue::Boolean(primary),
            );
        }
        if let Some(ws) = ep.workset_id {
            add_to_layer(out.layers, &workset_layer_id(ws), &occ_id);
        }
        if let Some(container) = member_owner.get(&ep.elem_id).copied() {
            container_occs.entry(container).or_default().push(occ_id);
        } else {
            let level_id = resolve_level_id(ep.level_id, placement).unwrap_or(UNASSIGNED_LEVEL_KEY);
            let (cat_key, cat_name) = category_label(ep.category_id, placement, model);
            cat_names
                .entry((level_id, cat_key.clone()))
                .or_insert(cat_name);
            cat_occs
                .entry((level_id, cat_key))
                .or_default()
                .push(occ_id.clone());
            if level_id != UNASSIGNED_LEVEL_KEY {
                add_to_layer(out.layers, &ids::level_layer_id(level_id), &occ_id);
            }
        }
    }

    // Attach remaining saved channel-103 geometry records (for example
    // DirectShape in projects, or form solids directly on root in `.rfa`/`.rft`).
    let mut family_root_bodies = Vec::new();
    for (&eid, eg) in elem_geoms {
        if geom_attached_ids.contains(&eid)
            || (!eg.has_own_model_bodies && eg.bodies.is_empty() && eg.tessellations.is_empty())
        {
            continue;
        }
        let def_id = ids::inplace_definition_id(DocKey::Main, eid);
        if existing_def_ids.contains(&def_id) || out.defs.contains_key(&def_id) {
            continue;
        }
        if kind == DocumentKind::Family {
            family_root_bodies.extend(eg.bodies.iter().cloned());
            continue;
        }
        let summary = model.elements.get(&eid);
        let cname = summary.map_or("Element", |s| s.class_name.as_str());
        if matches!(
            cname,
            "RoomElem"
                | "Space"
                | "Area"
                | "ZoneElement"
                | "GenericZone"
                | "FilledRegion"
                | "RvtLinkSymbol"
                | "RvtLinkInstance"
        ) || placement.groups.contains_key(&eid)
            || placement.assemblies.contains_key(&eid)
            || placement.joist_systems.contains_key(&eid)
            || placement.trusses.contains_key(&eid)
            || placement.link_symbols.contains_key(&eid)
            || placement.link_instances.contains_key(&eid)
            || placement.family_instances.contains_key(&eid)
        {
            continue;
        }
        let label = format!("{cname}:{eid}");
        ensure_def(
            out.defs,
            &def_id,
            ProductDefinitionKind::Object,
            label.clone(),
            Some(eid),
        );
        if let Some(def) = out.defs.get_mut(&def_id) {
            attach_geom_to_def(eg, def);
        }
        let occ_id = ids::occurrence_id(DocKey::Main, eid, 0);
        let (visible, _, _) = resolve_visibility_flags(
            &placement.project_phase_order,
            &resolved_options,
            summary.and_then(|s| s.created_phase_id),
            summary.and_then(|s| s.demolished_phase_id),
            summary.and_then(|s| s.design_option_id),
            false,
        );
        let mut occ = Occurrence::new(occ_id.clone(), def_id, None);
        occ.name = Some(label);
        occ.visible = visible;
        out.occs.push(occ);
        if let Some(ws) = summary.and_then(|s| s.workset_id) {
            add_to_layer(out.layers, &workset_layer_id(ws), &occ_id);
        }
        let level_id = resolve_level_id(summary.and_then(|s| s.level_id), placement)
            .unwrap_or(UNASSIGNED_LEVEL_KEY);
        let (cat_key, cat_name) =
            category_label(summary.and_then(|s| s.category_id), placement, model);
        cat_names
            .entry((level_id, cat_key.clone()))
            .or_insert(cat_name);
        cat_occs
            .entry((level_id, cat_key))
            .or_default()
            .push(occ_id.clone());
        if level_id != UNASSIGNED_LEVEL_KEY {
            add_to_layer(out.layers, &ids::level_layer_id(level_id), &occ_id);
        }
    }

    // Emit container ProductDefinitions/Occurrences (groups, assemblies,
    // beam systems, trusses) with their member occurrences.
    let mut group_occ_by_id: BTreeMap<u64, OccurrenceId> = BTreeMap::new();
    let group_ids: Vec<u64> = model_group_members.keys().copied().collect();
    for gid in group_ids {
        let Some(group) = placement.groups.get(&gid) else {
            continue;
        };
        let gtype_name = group
            .type_id
            .and_then(|tid| placement.group_types.get(&tid))
            .and_then(|t| t.name.clone())
            .unwrap_or_else(|| format!("Group {gid}"));
        let excluded_suffix = if group.excluded_indices.is_empty() {
            ""
        } else {
            " (members excluded)"
        };
        let display_name = format!("Model Group:{gtype_name}:{gid}{excluded_suffix}");
        let def_id = ids::inplace_definition_id(DocKey::Main, gid);
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Group,
            display_name.clone(),
            Some(gid),
        );
        if let Some(members) = container_occs.remove(&(ContainerKind::Group, gid)) {
            if let Some(def) = defs.get_mut(&def_id) {
                def.occurrences.extend(members);
            }
        }
        if let Some(eg) = elem_geoms.get(&gid) {
            if let Some(def) = defs.get_mut(&def_id) {
                attach_geom_to_def(eg, def);
            }
        }
        let occ_id = ids::occurrence_id(DocKey::Main, gid, 0);
        let (visible, phase_status, option_primary) = resolve_visibility_flags(
            &placement.project_phase_order,
            &resolved_options,
            group.created_phase_id,
            group.demolished_phase_id,
            group.design_option_id,
            false,
        );
        let mut occ = Occurrence::new(occ_id.clone(), def_id, None);
        occ.name = Some(display_name);
        occ.visible = visible;
        occs.push(occ);
        if let Some(ps) = phase_status {
            occ_attr(
                ir,
                gid,
                &occ_id,
                "rvt.phase_status",
                AttributeValue::String(ps.as_str().to_owned()),
            );
        }
        if let Some(prim) = option_primary {
            occ_attr(
                ir,
                gid,
                &occ_id,
                "rvt.design_option_primary",
                AttributeValue::Boolean(prim),
            );
        }
        if !group.excluded_indices.is_empty() {
            occ_int_attr(
                ir,
                gid,
                &occ_id,
                "rvt.group_excluded_count",
                group.excluded_indices.len(),
            );
        }
        if let Some(details) = attached_details_by_parent.get(&gid) {
            let joined = details
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            occ_attr(
                ir,
                gid,
                &occ_id,
                "rvt.attached_detail_group_ids",
                AttributeValue::String(joined),
            );
        }
        if let Some(ws) = group.workset_id {
            add_to_layer(&mut layers, &workset_layer_id(ws), &occ_id);
        }
        group_occ_by_id.insert(gid, occ_id);
    }
    for (&gid, occ_id) in &group_occ_by_id {
        if let Some(&parent_gid) = group_parent.get(&gid) {
            let parent_def_id = ids::inplace_definition_id(DocKey::Main, parent_gid);
            if let Some(parent_def) = defs.get_mut(&parent_def_id) {
                parent_def.occurrences.push(occ_id.clone());
                continue;
            }
        }
        let level_id = resolve_level_id(
            placement.groups.get(&gid).and_then(|g| g.level_id),
            placement,
        )
        .unwrap_or(UNASSIGNED_LEVEL_KEY);
        let key = "groups".to_owned();
        cat_names
            .entry((level_id, key.clone()))
            .or_insert_with(|| "Model Groups".to_owned());
        cat_occs
            .entry((level_id, key))
            .or_default()
            .push(occ_id.clone());
    }

    if !detail_group_ids.is_empty() {
        doc_int_attr(ir, "rvt.detail_group_count", detail_group_ids.len());
    }

    for (&aid, asm) in &placement.assemblies {
        let type_name = placement
            .assembly_type_of_instance
            .get(&aid)
            .and_then(|tid| placement.assembly_types.get(tid))
            .and_then(|t| t.name.clone())
            .unwrap_or_else(|| format!("Assembly {aid}"));
        let (_, cat_name) = category_label(asm.naming_category_id, placement, model);
        let display_name = format!("{cat_name} Assembly:{type_name}:{aid}");
        let def_id = ids::inplace_definition_id(DocKey::Main, aid);
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Assembly,
            display_name.clone(),
            Some(aid),
        );
        if let Some(members) = container_occs.remove(&(ContainerKind::Assembly, aid)) {
            if let Some(def) = defs.get_mut(&def_id) {
                def.occurrences.extend(members);
            }
        }
        if let Some(eg) = elem_geoms.get(&aid) {
            if let Some(def) = defs.get_mut(&def_id) {
                attach_geom_to_def(eg, def);
            }
        }
        let occ_id = ids::occurrence_id(DocKey::Main, aid, 0);
        let (visible, phase_status, option_primary) = resolve_visibility_flags(
            &placement.project_phase_order,
            &resolved_options,
            asm.created_phase_id,
            asm.demolished_phase_id,
            asm.design_option_id,
            false,
        );
        let mut occ = Occurrence::new(occ_id.clone(), def_id, asm.transform_mm);
        occ.name = Some(display_name);
        occ.visible = visible;
        occs.push(occ);
        if let Some(ps) = phase_status {
            occ_attr(
                ir,
                aid,
                &occ_id,
                "rvt.phase_status",
                AttributeValue::String(ps.as_str().to_owned()),
            );
        }
        if let Some(prim) = option_primary {
            occ_attr(
                ir,
                aid,
                &occ_id,
                "rvt.design_option_primary",
                AttributeValue::Boolean(prim),
            );
        }
        if let Some(ws) = asm.workset_id {
            add_to_layer(&mut layers, &workset_layer_id(ws), &occ_id);
        }
        let level_id = resolve_level_id(asm.level_id, placement).unwrap_or(UNASSIGNED_LEVEL_KEY);
        let key = "assemblies".to_owned();
        cat_names
            .entry((level_id, key.clone()))
            .or_insert_with(|| "Assemblies".to_owned());
        cat_occs.entry((level_id, key)).or_default().push(occ_id);
    }

    for (&jid, js) in &placement.joist_systems {
        let type_name = js
            .type_id
            .and_then(|tid| placement.joist_system_types.get(&tid))
            .cloned()
            .unwrap_or_else(|| format!("Beam System {jid}"));
        let display_name = format!("Structural Beam System:{type_name}:{jid}");
        let def_id = ids::inplace_definition_id(DocKey::Main, jid);
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Assembly,
            display_name.clone(),
            Some(jid),
        );
        if let Some(members) = container_occs.remove(&(ContainerKind::JoistSystem, jid)) {
            if let Some(def) = defs.get_mut(&def_id) {
                def.occurrences.extend(members);
            }
        }
        if let Some(eg) = elem_geoms.get(&jid) {
            if let Some(def) = defs.get_mut(&def_id) {
                attach_geom_to_def(eg, def);
            }
        }
        let occ_id = ids::occurrence_id(DocKey::Main, jid, 0);
        let (visible, _, _) = resolve_visibility_flags(
            &placement.project_phase_order,
            &resolved_options,
            js.created_phase_id,
            js.demolished_phase_id,
            js.design_option_id,
            false,
        );
        let mut occ = Occurrence::new(occ_id.clone(), def_id, None);
        occ.name = Some(display_name);
        occ.visible = visible;
        occs.push(occ);
        if let Some(ws) = js.workset_id {
            add_to_layer(&mut layers, &workset_layer_id(ws), &occ_id);
        }
        let level_id = resolve_level_id(js.level_id, placement)
            .or_else(|| {
                js.lowest_end_ft
                    .and_then(|z| fallback_level_for_elevation(&placement.levels, z))
            })
            .unwrap_or(UNASSIGNED_LEVEL_KEY);
        let key = "beam-systems".to_owned();
        cat_names
            .entry((level_id, key.clone()))
            .or_insert_with(|| "Structural Beam Systems".to_owned());
        cat_occs.entry((level_id, key)).or_default().push(occ_id);
    }

    for (&tid, tr) in &placement.trusses {
        let display_name = tr
            .keeper_instance_id
            .and_then(|kid| placement.family_instances.get(&kid))
            .map_or_else(
                || format!("Structural Truss:{tid}"),
                |rec| format_family_instance_name(rec, placement, model),
            );
        let def_id = ids::inplace_definition_id(DocKey::Main, tid);
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Assembly,
            display_name.clone(),
            Some(tid),
        );
        if let Some(members) = container_occs.remove(&(ContainerKind::Truss, tid)) {
            if let Some(def) = defs.get_mut(&def_id) {
                def.occurrences.extend(members);
            }
        }
        if let Some(eg) = elem_geoms.get(&tid) {
            if let Some(def) = defs.get_mut(&def_id) {
                attach_geom_to_def(eg, def);
            }
        }
        let occ_id = ids::occurrence_id(DocKey::Main, tid, 0);
        let (visible, _, _) = resolve_visibility_flags(
            &placement.project_phase_order,
            &resolved_options,
            tr.created_phase_id,
            tr.demolished_phase_id,
            tr.design_option_id,
            false,
        );
        let mut occ = Occurrence::new(occ_id.clone(), def_id, None);
        occ.name = Some(display_name);
        occ.visible = visible;
        occs.push(occ);
        if let Some(ws) = tr.workset_id {
            add_to_layer(&mut layers, &workset_layer_id(ws), &occ_id);
        }
        let level_id = resolve_level_id(tr.ref_level_id, placement).unwrap_or(UNASSIGNED_LEVEL_KEY);
        let key = "trusses".to_owned();
        cat_names
            .entry((level_id, key.clone()))
            .or_insert_with(|| "Structural Trusses".to_owned());
        cat_occs.entry((level_id, key)).or_default().push(occ_id);
    }

    // Build Category -> Storey -> Root hierarchy.
    for ((level_id, cat_key), members) in cat_occs {
        let cat_name = cat_names
            .remove(&(level_id, cat_key.clone()))
            .unwrap_or_else(|| cat_key.clone());
        let def_id = category_def_id(level_id, &cat_key);
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Group,
            cat_name.clone(),
            None,
        );
        if let Some(def) = defs.get_mut(&def_id) {
            def.occurrences.extend(members);
        }
        let occ_id = container_occ_id("cat", &format!("l{level_id}-{cat_key}"));
        let mut occ = Occurrence::new(occ_id.clone(), def_id, None);
        occ.name = Some(cat_name);
        occs.push(occ);
        storey_occs.entry(level_id).or_default().push(occ_id);
    }

    for (level_id, members) in storey_occs {
        let level_name = if level_id == UNASSIGNED_LEVEL_KEY {
            "Unassigned".to_owned()
        } else {
            placement
                .levels
                .get(&level_id)
                .and_then(|l| l.name.clone())
                .unwrap_or_else(|| format!("Level {level_id}"))
        };
        let def_id = storey_def_id(level_id);
        ensure_def(
            &mut defs,
            &def_id,
            ProductDefinitionKind::Group,
            level_name.clone(),
            (level_id != UNASSIGNED_LEVEL_KEY).then_some(level_id),
        );
        if let Some(def) = defs.get_mut(&def_id) {
            def.occurrences.extend(members);
        }
        let occ_id = container_occ_id("storey", &level_id.to_string());
        let mut occ = Occurrence::new(occ_id.clone(), def_id, None);
        occ.name = Some(level_name);
        if let Some(lvl) = placement.levels.get(&level_id) {
            if let Some(elev_ft) = lvl.elevation_ft {
                occ_attr(
                    ir,
                    level_id,
                    &occ_id,
                    "rvt.level_elevation_mm",
                    AttributeValue::float(space::feet_to_mm(elev_ft))
                        .unwrap_or(AttributeValue::String(String::new())),
                );
            }
            if let Some(bs) = lvl.is_building_story {
                occ_attr(
                    ir,
                    level_id,
                    &occ_id,
                    "rvt.is_building_story",
                    AttributeValue::Boolean(bs),
                );
            }
            if let Some(rco_ft) = lvl.room_computation_offset_ft {
                if let Some(v) = AttributeValue::float(space::feet_to_mm(rco_ft)) {
                    occ_attr(ir, level_id, &occ_id, "rvt.room_computation_offset_mm", v);
                }
            }
        }
        occs.push(occ);
        root_occs.push(occ_id);
    }

    // Attach definitions, occurrences, and layers onto `ir`.
    if let Some(root_pos) = ir
        .model
        .product_definitions
        .iter()
        .position(ProductDefinition::is_root)
    {
        let root_def = &mut ir.model.product_definitions[root_pos];
        root_def.occurrences.extend(root_occs);
        for bid in family_root_bodies {
            if !root_def.bodies.contains(&bid) {
                root_def.bodies.push(bid);
            }
        }
    }
    let mut pdef_index: BTreeMap<ProductDefinitionId, usize> = ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(i, d)| (d.id.clone(), i))
        .collect();
    for (id, new_def) in defs {
        if let Some(&idx) = pdef_index.get(&id) {
            let existing = &mut ir.model.product_definitions[idx];
            if !new_def.bodies.is_empty() {
                let mut seen: BTreeSet<_> = existing.bodies.iter().cloned().collect();
                for bid in new_def.bodies {
                    if seen.insert(bid.clone()) {
                        existing.bodies.push(bid);
                    }
                }
            }
            if !new_def.occurrences.is_empty() {
                let mut seen: BTreeSet<_> = existing.occurrences.iter().cloned().collect();
                for oid in new_def.occurrences {
                    if seen.insert(oid.clone()) {
                        existing.occurrences.push(oid);
                    }
                }
            }
        } else {
            let idx = ir.model.product_definitions.len();
            pdef_index.insert(id, idx);
            ir.model.product_definitions.push(new_def);
        }
    }
    ir.model.occurrences.extend(occs);
    ir.model.presentation_layers.extend(layers.into_values());

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ContainerKind {
    Group,
    Assembly,
    JoistSystem,
    Truss,
}

struct TreeOut<'a> {
    defs: &'a mut BTreeMap<ProductDefinitionId, ProductDefinition>,
    occs: &'a mut Vec<Occurrence>,
    layers: &'a mut BTreeMap<LayerId, PresentationLayer>,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,
}

struct LinkCtx<'a> {
    placement: &'a PlacementData,
    unloaded_from_tx: &'a BTreeSet<u64>,
    link_children: &'a BTreeMap<u64, Vec<u64>>,
    link_parent: &'a BTreeMap<u64, u64>,
    resolved_options: &'a ResolvedDesignOptions,
}

struct FiCtx<'a> {
    placement: &'a PlacementData,
    model: &'a RvtModel,
    elem_geoms: &'a BTreeMap<u64, ElementGeometry>,
    fi_children: &'a BTreeMap<u64, Vec<u64>>,
    resolved_options: &'a ResolvedDesignOptions,
    array_of_elem: &'a BTreeMap<u64, Vec<(u64, bool)>>,
}

#[derive(Clone, Copy)]
struct OccVis {
    phase_status: Option<PhaseStatus>,
    option_primary: Option<bool>,
}

fn emit_link_subtree(
    ctx: &LinkCtx<'_>,
    out: &mut TreeOut<'_>,
    placed_links: &mut BTreeSet<u64>,
    target_occs: &mut Vec<OccurrenceId>,
    link_id: u64,
    parent_world_mm: Option<Transform>,
) {
    if !placed_links.insert(link_id) {
        return;
    }
    let Some(rec) = ctx.placement.link_instances.get(&link_id) else {
        return;
    };
    let Some(sym_id) = rec
        .symbol_id
        .filter(|id| ctx.placement.link_symbols.contains_key(id))
    else {
        out.losses
            .push(RvtLossCode::PlacementUnresolvedRef.note(format!(
                "RvtLinkInstance {link_id} names missing RvtLinkSymbol {:?}",
                rec.symbol_id
            )));
        return;
    };
    let sym = &ctx.placement.link_symbols[&sym_id];
    let ext_def_id = ids::inplace_definition_id(DocKey::Main, sym_id);
    let children = ctx
        .link_children
        .get(&link_id)
        .map_or(&[][..], Vec::as_slice);

    // Propagate unloaded state from holding parent links.
    let mut unloaded =
        sym.should_load_source == Some(false) || ctx.unloaded_from_tx.contains(&sym_id);
    let mut cursor = ctx.link_parent.get(&link_id).copied();
    let mut guard = 0_usize;
    while let Some(pid) = cursor {
        guard += 1;
        if guard > super::visibility::MAX_NESTING_DEPTH {
            break;
        }
        if let Some(psym_id) = ctx
            .placement
            .link_instances
            .get(&pid)
            .and_then(|p| p.symbol_id)
        {
            if ctx.unloaded_from_tx.contains(&psym_id)
                || ctx
                    .placement
                    .link_symbols
                    .get(&psym_id)
                    .is_some_and(|s| s.should_load_source == Some(false))
            {
                unloaded = true;
                break;
            }
        }
        cursor = ctx.link_parent.get(&pid).copied();
    }

    let local_xf = match (parent_world_mm, rec.transform_mm) {
        (Some(parent_xf), Some(child_xf)) => {
            relative_transform(parent_xf, child_xf).or(Some(child_xf))
        }
        (None, child_xf) => child_xf,
        (_, None) => None,
    };

    let (visible, phase_status, option_primary) = resolve_visibility_flags(
        &ctx.placement.project_phase_order,
        ctx.resolved_options,
        rec.created_phase_id,
        rec.demolished_phase_id,
        rec.design_option_id,
        false,
    );
    let link_name = format_link_name(rec, sym);
    let occ_id = ids::occurrence_id(DocKey::Main, link_id, 0);

    let proto_id = if children.is_empty() {
        ext_def_id
    } else {
        // Wrap external prototype + attached child links inside a local
        // Assembly definition so Storage::External holds zero occurrences.
        let wrap_id = wrapper_def_id("link", link_id);
        ensure_def(
            out.defs,
            &wrap_id,
            ProductDefinitionKind::Assembly,
            link_name.clone(),
            Some(link_id),
        );
        let self_occ_id = ids::occurrence_id(DocKey::Main, link_id, 1);
        let self_occ =
            Occurrence::new(self_occ_id.clone(), ext_def_id, Some(Transform::identity()));
        out.occs.push(self_occ);
        let mut child_target = vec![self_occ_id];
        for &child_id in children {
            emit_link_subtree(
                ctx,
                out,
                placed_links,
                &mut child_target,
                child_id,
                rec.transform_mm,
            );
        }
        if let Some(wrap_def) = out.defs.get_mut(&wrap_id) {
            wrap_def.occurrences.extend(child_target);
        }
        wrap_id
    };

    let mut occ = Occurrence::new(occ_id.clone(), proto_id, local_xf);
    occ.name = Some(link_name);
    occ.visible = visible;
    out.occs.push(occ);
    target_occs.push(occ_id.clone());

    attach_link_attributes(
        out.ir,
        link_id,
        &occ_id,
        rec,
        sym,
        unloaded,
        OccVis {
            phase_status,
            option_primary,
        },
    );
    if let Some(ws) = rec.workset_id {
        add_to_layer(out.layers, &workset_layer_id(ws), &occ_id);
    }
}

fn format_link_name(rec: &LinkInstanceRecord, sym: &LinkSymbolRecord) -> String {
    let base = sym
        .name
        .clone()
        .unwrap_or_else(|| format!("Link {}", sym.id));
    match &rec.instance_name {
        Some(n) if !n.is_empty() => format!("{base}:{n}"),
        _ => format!("{base}:{}", rec.id),
    }
}

fn attach_link_attributes(
    ir: &mut CadIr,
    link_id: u64,
    occ_id: &OccurrenceId,
    rec: &LinkInstanceRecord,
    sym: &LinkSymbolRecord,
    unloaded: bool,
    vis: OccVis,
) {
    if let Some(path) = &sym.saved_path {
        occ_attr(
            ir,
            link_id,
            occ_id,
            "rvt.link_path",
            AttributeValue::String(path.clone()),
        );
    }
    occ_attr(
        ir,
        link_id,
        occ_id,
        "rvt.link_load_state",
        AttributeValue::String(if unloaded { "unloaded" } else { "loaded" }.to_owned()),
    );
    occ_attr(
        ir,
        link_id,
        occ_id,
        "rvt.link_attachment",
        AttributeValue::Boolean(sym.is_attachment),
    );
    occ_attr(
        ir,
        link_id,
        occ_id,
        "rvt.link_relative",
        AttributeValue::Boolean(sym.is_relative),
    );
    if let Some(xf) = rec.transform_mm {
        occ_attr(
            ir,
            link_id,
            occ_id,
            "rvt.mirrored",
            AttributeValue::Boolean(space::is_mirrored(xf)),
        );
    }
    if let Some(id_other) = rec.id_in_other_doc {
        occ_int_attr(ir, link_id, occ_id, "rvt.link_id_in_other_doc", id_other);
    }
    if let Some(ps) = vis.phase_status {
        occ_attr(
            ir,
            link_id,
            occ_id,
            "rvt.phase_status",
            AttributeValue::String(ps.as_str().to_owned()),
        );
    }
    if let Some(prim) = vis.option_primary {
        occ_attr(
            ir,
            link_id,
            occ_id,
            "rvt.design_option_primary",
            AttributeValue::Boolean(prim),
        );
    }
}

fn emit_fi_subtree(
    ctx: &FiCtx<'_>,
    out: &mut TreeOut<'_>,
    placed_fi: &mut BTreeSet<u64>,
    fi_id: u64,
    parent_world_mm: Option<Transform>,
) -> OccurrenceId {
    placed_fi.insert(fi_id);
    let rec = &ctx.placement.family_instances[&fi_id];
    let display_name = format_family_instance_name(rec, ctx.placement, ctx.model);
    let occ_id = ids::occurrence_id(DocKey::Main, fi_id, 0);

    // Choose prototype: own definition when CopyGeomToInstGStep is set or
    // symbol is absent; otherwise prefer the drawn symbol (InstanceInfo.m_symbolId)
    // and fall back to the master symbol definition.
    let own_geom = ctx.elem_geoms.get(&fi_id);
    let has_own_geom = rec.has_own_geometry() || own_geom.is_some_and(|g| g.has_own_model_bodies);
    let base_proto_id = if has_own_geom {
        let own_id = ids::inplace_definition_id(DocKey::Main, fi_id);
        ensure_def(
            out.defs,
            &own_id,
            ProductDefinitionKind::Part,
            display_name.clone(),
            Some(fi_id),
        );
        if let Some(eg) = own_geom {
            if let Some(def) = out.defs.get_mut(&own_id) {
                attach_geom_to_def(eg, def);
            }
        }
        own_id
    } else if let Some(sym_id) = rec
        .drawn_symbol_id
        .filter(|id| ctx.placement.symbols.contains_key(id))
    {
        ids::family_type_definition_id(DocKey::Main, sym_id)
    } else if let Some(sym_id) = rec
        .master_symbol_id
        .filter(|id| ctx.placement.symbols.contains_key(id))
    {
        ids::family_type_definition_id(DocKey::Main, sym_id)
    } else {
        out.losses
            .push(RvtLossCode::PlacementUnresolvedRef.note(format!(
            "FamilyInstance {fi_id} has no resolved symbol definition (master={:?}, drawn={:?})",
            rec.master_symbol_id, rec.drawn_symbol_id
        )));
        let fallback_id = ids::inplace_definition_id(DocKey::Main, fi_id);
        ensure_def(
            out.defs,
            &fallback_id,
            ProductDefinitionKind::Part,
            display_name.clone(),
            Some(fi_id),
        );
        fallback_id
    };

    let effective_world_mm = if has_own_geom {
        // Instances carrying their own saved solids store them directly in
        // world coordinates; keep identity placement so geometry is never
        // transformed twice or duplicated beside the family symbol shape.
        Some(Transform::identity())
    } else {
        rec.transform_mm
    };

    let extra_world_bodies = !has_own_geom && own_geom.is_some_and(|eg| !eg.bodies.is_empty());
    let children = ctx.fi_children.get(&fi_id).map_or(&[][..], Vec::as_slice);
    let (proto_id, occ_world_mm) = if children.is_empty() && !extra_world_bodies {
        (base_proto_id, effective_world_mm)
    } else if extra_world_bodies {
        // An uncut FamilyInstance may carry world-space wire/reference bodies
        // beside its shared symbol definition. Host those wire bodies on the
        // wrapper at identity and place the symbol (and any nested children)
        // at their own transforms inside it.
        let wrap_id = wrapper_def_id("fi", fi_id);
        ensure_def(
            out.defs,
            &wrap_id,
            ProductDefinitionKind::Assembly,
            display_name.clone(),
            Some(fi_id),
        );
        if let Some(eg) = own_geom {
            if let Some(wrap_def) = out.defs.get_mut(&wrap_id) {
                attach_geom_to_def(eg, wrap_def);
            }
        }
        let self_occ_id = ids::occurrence_id(DocKey::Main, fi_id, 1);
        let self_occ = Occurrence::new(self_occ_id.clone(), base_proto_id, effective_world_mm);
        out.occs.push(self_occ);
        let mut child_occs = vec![self_occ_id];
        for &child_id in children {
            let child_occ =
                emit_fi_subtree(ctx, out, placed_fi, child_id, Some(Transform::identity()));
            child_occs.push(child_occ);
        }
        if let Some(wrap_def) = out.defs.get_mut(&wrap_id) {
            wrap_def.occurrences.extend(child_occs);
        }
        (wrap_id, Some(Transform::identity()))
    } else {
        let wrap_id = wrapper_def_id("fi", fi_id);
        ensure_def(
            out.defs,
            &wrap_id,
            ProductDefinitionKind::Assembly,
            display_name.clone(),
            Some(fi_id),
        );
        let self_occ_id = ids::occurrence_id(DocKey::Main, fi_id, 1);
        let self_occ = Occurrence::new(
            self_occ_id.clone(),
            base_proto_id,
            Some(Transform::identity()),
        );
        out.occs.push(self_occ);
        let mut child_occs = vec![self_occ_id];
        for &child_id in children {
            let child_occ = emit_fi_subtree(ctx, out, placed_fi, child_id, effective_world_mm);
            child_occs.push(child_occ);
        }
        if let Some(wrap_def) = out.defs.get_mut(&wrap_id) {
            wrap_def.occurrences.extend(child_occs);
        }
        (wrap_id, effective_world_mm)
    };

    let local_xf = match (parent_world_mm, occ_world_mm) {
        (Some(parent_xf), Some(child_xf)) => {
            relative_transform(parent_xf, child_xf).or_else(|| {
                out.losses
                    .push(RvtLossCode::PlacementTransformInvalid.note(format!(
                "FamilyInstance {fi_id} parent transform is singular; keeping world transform"
            )));
                Some(child_xf)
            })
        }
        (None, child_xf) => child_xf,
        (_, None) => None,
    };

    let (visible, phase_status, option_primary) = resolve_visibility_flags(
        &ctx.placement.project_phase_order,
        ctx.resolved_options,
        rec.created_phase_id,
        rec.demolished_phase_id,
        rec.design_option_id,
        rec.invisible(),
    );

    let mut occ = Occurrence::new(occ_id.clone(), proto_id, local_xf);
    occ.name = Some(display_name);
    occ.visible = visible;
    out.occs.push(occ);

    attach_fi_attributes(
        ctx,
        out.ir,
        fi_id,
        &occ_id,
        rec,
        OccVis {
            phase_status,
            option_primary,
        },
    );
    if let Some(ws) = rec.workset_id {
        add_to_layer(out.layers, &workset_layer_id(ws), &occ_id);
    }
    occ_id
}

fn attach_fi_attributes(
    ctx: &FiCtx<'_>,
    ir: &mut CadIr,
    fi_id: u64,
    occ_id: &OccurrenceId,
    rec: &FamilyInstanceRecord,
    vis: OccVis,
) {
    let placement = ctx.placement;
    let phase_status = vis.phase_status;
    let option_primary = vis.option_primary;
    let array_of_elem = ctx.array_of_elem;
    if let Some(xf) = rec.transform_mm {
        if rec.has_own_geometry()
            || ctx
                .elem_geoms
                .get(&fi_id)
                .is_some_and(|g| g.has_own_model_bodies || !g.bodies.is_empty())
        {
            let r = xf.rows();
            if let Some(v) = AttributeValue::vector([r[0][3], r[1][3], r[2][3]]) {
                occ_attr(ir, fi_id, occ_id, "rvt.instance_origin_mm", v);
            }
        }
    }
    if let Some(master) = rec.master_symbol_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.master_symbol_id", master);
    }
    if let Some(drawn) = rec.drawn_symbol_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.drawn_symbol_id", drawn);
    }
    occ_attr(
        ir,
        fi_id,
        occ_id,
        "rvt.own_geometry",
        AttributeValue::Boolean(rec.has_own_geometry()),
    );
    if let Some(xf) = rec.transform_mm {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.mirrored",
            AttributeValue::Boolean(space::is_mirrored(xf)),
        );
    }
    if let Some(fx) = rec.flipped_x {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.hand_flipped",
            AttributeValue::Boolean(fx),
        );
    }
    if let Some(fy) = rec.flipped_y {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.facing_flipped",
            AttributeValue::Boolean(fy),
        );
    }
    if let Some(ftr) = rec.flipped_from_to_room {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.from_to_room_flipped",
            AttributeValue::Boolean(ftr),
        );
    }
    if let Some(v) = rec.vertical {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.vertical",
            AttributeValue::Boolean(v),
        );
    }
    if let Some(io) = rec.insert_orientation {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.insert_orientation",
            AttributeValue::Integer(io),
        );
    }
    if let Some(fp) = rec.work_plane_flipped {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.work_plane_flipped",
            AttributeValue::Boolean(fp),
        );
    }
    if rec.work_plane_based() {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.work_plane_based",
            AttributeValue::Boolean(true),
        );
    }
    if let Some(elev_ft) = rec.elevation_ft {
        if let Some(v) = AttributeValue::float(space::feet_to_mm(elev_ft)) {
            occ_attr(ir, fi_id, occ_id, "rvt.level_offset_mm", v);
        }
    }
    let (host, face_host, datum_host) = resolve_host_chain(rec.host_id, placement);
    if let Some(h) = host {
        occ_int_attr(ir, fi_id, occ_id, "rvt.host_id", h);
    }
    if let Some(fh) = face_host {
        occ_int_attr(ir, fi_id, occ_id, "rvt.host_face_element_id", fh);
    }
    if let Some(dh) = datum_host {
        occ_int_attr(ir, fi_id, occ_id, "rvt.host_datum_level_id", dh);
    }
    if let Some(rid) = rec.room_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.room_id", rid);
    }
    if let Some(sid) = rec.space_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.space_id", sid);
    }
    if let Some(sup) = rec.super_instance_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.super_instance_id", sup);
    }
    if is_family_adaptive(rec, placement) {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.adaptive",
            AttributeValue::Boolean(true),
        );
    }
    if let Some(driver) = &rec.curve_driven {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.curve_driver_class",
            AttributeValue::String(driver.driver_class.clone()),
        );
        if let Some(rot) = driver.rotation_rad {
            if let Some(v) = AttributeValue::float(rot) {
                occ_attr(ir, fi_id, occ_id, "rvt.curve_rotation_rad", v);
            }
        }
        if let (Some(p0), Some(p1)) = (driver.start_ft, driver.end_ft) {
            if let Some(v) = AttributeValue::vector([
                space::feet_to_mm(p0[0]),
                space::feet_to_mm(p0[1]),
                space::feet_to_mm(p0[2]),
                space::feet_to_mm(p1[0]),
                space::feet_to_mm(p1[1]),
                space::feet_to_mm(p1[2]),
            ]) {
                occ_attr(ir, fi_id, occ_id, "rvt.curve_endpoints_mm", v);
            }
        }
    }
    if let Some(ps) = phase_status {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.phase_status",
            AttributeValue::String(ps.as_str().to_owned()),
        );
    }
    if let Some(cp) = rec.created_phase_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.created_phase_id", cp);
    }
    if let Some(dp) = rec.demolished_phase_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.demolished_phase_id", dp);
    }
    if let Some(doid) = rec.design_option_id {
        occ_int_attr(ir, fi_id, occ_id, "rvt.design_option_id", doid);
    }
    if let Some(prim) = option_primary {
        occ_attr(
            ir,
            fi_id,
            occ_id,
            "rvt.design_option_primary",
            AttributeValue::Boolean(prim),
        );
    }
    if let Some(arrs) = array_of_elem.get(&fi_id) {
        if let Some(&(aid, is_origin)) = arrs.first() {
            occ_int_attr(ir, fi_id, occ_id, "rvt.array_id", aid);
            occ_attr(
                ir,
                fi_id,
                occ_id,
                "rvt.array_origin_member",
                AttributeValue::Boolean(is_origin),
            );
        }
    }
}

fn emit_site_and_coordinates(
    placement: &PlacementData,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if let Some(angle) = placement.true_north_angle_rad {
        if let Some(v) = AttributeValue::float(angle) {
            doc_attr(ir, "rvt.true_north_angle_rad", v);
        }
    }
    for bp in placement.base_points.values() {
        let Some(pos_ft) = bp.position_ft else {
            continue;
        };
        let key = match bp.location_type {
            Some(0) => "rvt.project_base_point_mm",
            Some(1) => "rvt.survey_point_mm",
            _ => continue,
        };
        if let Some(v) = AttributeValue::vector(space::xyz_ft_to_mm(pos_ft)) {
            doc_attr(ir, key, v);
        }
        if let Some(clipped) = bp.clipped_to_shared {
            let clip_key = match bp.location_type {
                Some(0) => "rvt.project_base_point_clipped",
                Some(1) => "rvt.survey_point_clipped",
                _ => continue,
            };
            doc_attr(ir, clip_key, AttributeValue::Boolean(clipped));
        }
    }
    if placement.active_geo_count == 0 {
        return;
    }
    if placement.active_geo_count > 1 {
        losses.push(RvtLossCode::SiteLocationInvalid.note(format!(
            "found {} ActiveGeoLocationTrackingElement records; expected 1",
            placement.active_geo_count
        )));
        return;
    }
    let Some(tracker) = &placement.active_geo else {
        return;
    };
    let Some(active_id) = tracker.active_location_id else {
        return;
    };
    let Some(loc) = placement.geo_locations.get(&active_id) else {
        losses.push(
            RvtLossCode::SiteLocationInvalid
                .note(format!("active GeoLocation {active_id} is missing")),
        );
        return;
    };
    if let Some(name) = &loc.name {
        doc_attr(
            ir,
            "rvt.active_site_name",
            AttributeValue::String(name.clone()),
        );
    }
    if let (Some(rows), Some(origin_ft)) = (
        loc.shared_to_internal_rows,
        loc.shared_to_internal_origin_ft,
    ) {
        if let Some((pos_ft, turn_rad)) = active_site_shared_pose(rows, origin_ft) {
            if let Some(v) = AttributeValue::vector(space::xyz_ft_to_mm(pos_ft)) {
                doc_attr(ir, "rvt.internal_origin_in_shared_mm", v);
            }
            if let Some(v) = AttributeValue::float(turn_rad) {
                doc_attr(ir, "rvt.internal_x_axis_turn_rad", v);
            }
        } else {
            losses.push(RvtLossCode::SiteLocationInvalid.note(format!(
                "active GeoLocation {active_id} transform is not a valid rotation"
            )));
        }
    }
    let Some(site_id) = loc.site_id else {
        return;
    };
    let Some(site) = placement.geo_sites.get(&site_id) else {
        losses.push(RvtLossCode::SiteLocationInvalid.note(format!(
            "GeoSite {site_id} referenced by GeoLocation {active_id} is missing"
        )));
        return;
    };
    if let (Some(lat), Some(lon)) = (site.latitude_rad, site.longitude_rad) {
        if lat.abs() <= HALF_PI && lon.abs() <= PI {
            if let Some(v) = AttributeValue::float(lat) {
                doc_attr(ir, "rvt.site_latitude_rad", v);
            }
            if let Some(v) = AttributeValue::float(lon) {
                doc_attr(ir, "rvt.site_longitude_rad", v);
            }
        } else {
            losses.push(
                RvtLossCode::SiteLocationInvalid
                    .note(format!("GeoSite {site_id} latitude/longitude out of range")),
            );
        }
    }
    if let Some(elev_ft) = site.elevation_ft {
        if let Some(v) = AttributeValue::float(space::feet_to_mm(elev_ft)) {
            doc_attr(ir, "rvt.site_elevation_mm", v);
        }
    }
    if let Some(tz) = site.time_zone {
        if let Some(v) = AttributeValue::float(tz) {
            doc_attr(ir, "rvt.site_time_zone", v);
        }
    }
    if let Some(place) = &site.place_name {
        doc_attr(
            ir,
            "rvt.site_place_name",
            AttributeValue::String(place.clone()),
        );
    }
    if let Some(crs) = &site.geo_coordinate_system {
        doc_attr(
            ir,
            "rvt.site_geo_coordinate_system",
            AttributeValue::String(crs.clone()),
        );
    }
}

fn emit_phases_and_options(
    placement: &PlacementData,
    resolved_options: &ResolvedDesignOptions,
    ir: &mut CadIr,
) {
    if !placement.project_phase_order.is_empty() {
        let names: Vec<String> = placement
            .project_phase_order
            .iter()
            .map(|id| {
                placement
                    .phases
                    .get(id)
                    .and_then(|p| p.name.clone())
                    .unwrap_or_else(|| format!("Phase {id}"))
            })
            .collect();
        doc_attr(
            ir,
            "rvt.phase_order",
            AttributeValue::String(names.join("|")),
        );
        if let Some(&active_id) = placement.project_phase_order.last() {
            doc_int_attr(ir, "rvt.active_phase_id", active_id);
        }
    }
    if !placement.design_option_sets.is_empty() {
        let summary: Vec<String> = placement
            .design_option_sets
            .values()
            .map(|set| {
                let name = set.name.as_deref().unwrap_or("unnamed");
                let main = set
                    .main_option_id
                    .map_or_else(|| "unresolved".to_owned(), |id| id.to_string());
                format!("{}:{name}:{main}", set.id)
            })
            .collect();
        doc_attr(
            ir,
            "rvt.design_option_sets",
            AttributeValue::String(summary.join("|")),
        );
        doc_int_attr(
            ir,
            "rvt.design_option_unresolved_count",
            resolved_options.unresolved_sets.len(),
        );
    }
}
