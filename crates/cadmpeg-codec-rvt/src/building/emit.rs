// SPDX-License-Identifier: Apache-2.0
//! Maps [`BuildingModel`] records into neutral [`CadIr`] definitions,
//! occurrences, typed attributes, derived B-rep bodies (strictly for certain
//! missing-geometry cases), and explicit transfer losses.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::annotations::{AnnotationBuilder, AnnotationKey};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, Exactness};

use crate::geometry::ElementGeometry;
use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::model::{ElementPlacement, RvtModel};
use crate::space;

use super::derived::{build_cylinder_body, build_prism_body, PrismSpec};
use super::mep::flow_direction_name;
use super::types::{
    layer_function_name, wall_function_name, CompoundStructureData, DuctSectionShape,
};
use super::BuildingModel;

const SQFT_TO_SQMM: f64 = space::FEET_TO_MM * space::FEET_TO_MM;
const ZERO_OFFSET_FT: f64 = 1.0e-9;
const MIN_GEOM_FT: f64 = 1.0e-6;
const MIN_NORMAL_LEN: f64 = 1.0e-9;
const MIN_ORTHO_CROSS: f64 = 0.99;

type PlanLoopSlice<'a> = &'a [Vec<[f64; 2]>];

/// Emits building types, elements, host/aggregate relationships, spatial
/// elements (without building solids), MEP networks, derived certain bodies,
/// and missing-geometry losses into `ir`.
pub(crate) fn emit_ir(
    building: &BuildingModel,
    model: &RvtModel,
    elem_geoms: &BTreeMap<u64, ElementGeometry>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Vec<ElementPlacement> {
    if building.is_empty() {
        return Vec::new();
    }

    let mut placements: Vec<ElementPlacement> = Vec::new();
    let mut existing_defs: BTreeSet<ProductDefinitionId> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.clone())
        .collect();
    let mut missing_geom_by_class: BTreeMap<String, usize> = BTreeMap::new();
    // The bodies that the decoder builds for elements without saved geometry.
    let mut built = Topology::default();

    // 1. Emit type definitions (walls, hosts, MEP curves, curtain symbols).
    emit_type_definitions(building, model, ir, &mut existing_defs);

    // Collect aggregate ownership: stair_id -> child (elem_id, def_id, label).
    let mut stair_children: BTreeMap<u64, Vec<(u64, ProductDefinitionId, String)>> =
        BTreeMap::new();
    let mut excluded_levels_by_stair: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for ms in building.multistory_stairs.values() {
        if let Some(std_id) = ms.standard_stair_id {
            if !ms.excluded_base_level_ids.is_empty() {
                excluded_levels_by_stair
                    .entry(std_id)
                    .or_default()
                    .extend(ms.excluded_base_level_ids.iter().copied());
            }
        }
    }

    // 2. Walls (with optional derived straight unjoined prism body).
    for wall in building.walls.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, wall.id);
        let type_info = wall.type_id.and_then(|tid| building.wall_types.get(&tid));
        let label = format!("{}:{}", wall.class_name, wall.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());

        let ch103_has_geom = attach_elem_geom(elem_geoms, wall.id, &mut def);
        if !wall.has_saved_geom && !ch103_has_geom {
            if let Some(body_id) = try_derive_wall_body(wall, type_info, &mut built) {
                def.bodies.push(body_id);
                push_def_attr(
                    ir,
                    wall.id,
                    "geom-src",
                    "rvt.geometry_source",
                    vec![Some(AttributeValue::String(
                        "derived_straight_wall".to_owned(),
                    ))],
                );
            } else {
                *missing_geom_by_class
                    .entry(wall.class_name.clone())
                    .or_insert(0) += 1;
            }
        }

        push_common_attrs(
            ir,
            wall.id,
            &wall.class_name,
            wall.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            wall.base_level_id,
            model,
        );
        if let Some(top_lid) = wall.top_level_id {
            push_def_attr(
                ir,
                wall.id,
                "top-level",
                "rvt.wall.top_level_id",
                vec![int_id(top_lid)],
            );
        }
        if let Some(v) = wall.height_ft {
            push_len_mm_attr(ir, wall.id, "height", "rvt.wall.height_mm", v);
        }
        if let Some(v) = wall.base_offset_ft {
            push_len_mm_attr(ir, wall.id, "base-off", "rvt.wall.base_offset_mm", v);
        }
        if let Some(v) = wall.top_offset_ft {
            push_len_mm_attr(ir, wall.id, "top-off", "rvt.wall.top_offset_mm", v);
        }
        if let Some(v) = wall.base_extension_ft {
            push_len_mm_attr(ir, wall.id, "base-ext", "rvt.wall.base_extension_mm", v);
        }
        if let Some(v) = wall.top_extension_ft {
            push_len_mm_attr(ir, wall.id, "top-ext", "rvt.wall.top_extension_mm", v);
        }
        if let Some(line) = wall.location_line {
            let s = space::xyz_ft_to_mm(line.start_point());
            let e = space::xyz_ft_to_mm(line.end_point());
            if let Some(vec_s) = AttributeValue::vector(s) {
                push_def_attr(
                    ir,
                    wall.id,
                    "axis-s",
                    "rvt.wall.axis_start_mm",
                    vec![Some(vec_s)],
                );
            }
            if let Some(vec_e) = AttributeValue::vector(e) {
                push_def_attr(
                    ir,
                    wall.id,
                    "axis-e",
                    "rvt.wall.axis_end_mm",
                    vec![Some(vec_e)],
                );
            }
            push_len_mm_attr(
                ir,
                wall.id,
                "axis-len",
                "rvt.wall.axis_length_mm",
                line.length_ft(),
            );
        }
        if let Some(arc) = wall.location_arc {
            let c = space::xyz_ft_to_mm(arc.center);
            if let Some(vec_c) = AttributeValue::vector(c) {
                push_def_attr(
                    ir,
                    wall.id,
                    "arc-c",
                    "rvt.wall.arc_center_mm",
                    vec![Some(vec_c)],
                );
            }
            push_len_mm_attr(ir, wall.id, "arc-r", "rvt.wall.arc_radius_mm", arc.radius);
            push_len_mm_attr(
                ir,
                wall.id,
                "arc-len",
                "rvt.wall.arc_length_mm",
                arc.length_ft(),
            );
            if let Some(a0) = AttributeValue::float(arc.start_angle) {
                if let Some(a1) = AttributeValue::float(arc.end_angle) {
                    push_def_attr(
                        ir,
                        wall.id,
                        "arc-ang",
                        "rvt.wall.arc_angles_rad",
                        vec![Some(a0), Some(a1)],
                    );
                }
            }
        }
        if let Some(thick_ft) = type_info
            .and_then(|t| t.compound.as_ref())
            .map(CompoundStructureData::total_thickness_ft)
        {
            push_len_mm_attr(ir, wall.id, "thick", "rvt.wall.thickness_mm", thick_ft);
        }
        if let Some(mode) = wall.location_line_mode {
            push_def_attr(
                ir,
                wall.id,
                "loc-line",
                "rvt.wall.location_line",
                vec![Some(AttributeValue::Integer(mode))],
            );
        }
        if let Some(flip) = wall.is_flipped {
            push_def_attr(
                ir,
                wall.id,
                "flip",
                "rvt.wall.flipped",
                vec![Some(AttributeValue::Boolean(flip))],
            );
        }
        if let Some(st) = wall.is_structural {
            push_def_attr(
                ir,
                wall.id,
                "struct",
                "rvt.wall.structural",
                vec![Some(AttributeValue::Boolean(st))],
            );
        }
        if let Some(usage) = wall.structural_usage {
            push_def_attr(
                ir,
                wall.id,
                "usage",
                "rvt.wall.structural_usage",
                vec![Some(AttributeValue::Integer(usage))],
            );
        }
        if let Some(xsec) = wall.cross_section {
            push_def_attr(
                ir,
                wall.id,
                "xsec",
                "rvt.wall.cross_section",
                vec![Some(AttributeValue::Integer(xsec))],
            );
        }
        if wall.has_edited_profile {
            push_def_attr(
                ir,
                wall.id,
                "edited",
                "rvt.wall.edited_profile",
                vec![Some(AttributeValue::Boolean(true))],
            );
        }
        if wall.is_curtain_panel_wall {
            push_def_attr(
                ir,
                wall.id,
                "panel-wall",
                "rvt.wall.curtain_panel_wall",
                vec![Some(AttributeValue::Boolean(true))],
            );
        }
        for (ji, join) in wall.joins.iter().enumerate() {
            push_def_attr(
                ir,
                wall.id,
                &format!("join-{ji}"),
                "rvt.wall.join",
                vec![
                    int_id(join.partner_id),
                    Some(AttributeValue::Integer(join.joined_end)),
                ],
            );
        }
        for (ci, cut) in wall.cut_steps.iter().enumerate() {
            push_def_attr(
                ir,
                wall.id,
                &format!("cut-{ci}"),
                "rvt.wall.cut_step",
                vec![
                    Some(AttributeValue::String(cut.kind.clone())),
                    int_id(cut.cutter_id),
                    cut.cuts_something.map(AttributeValue::Boolean),
                ],
            );
        }
        if let Some(fid) = wall.footing_id {
            push_def_attr(
                ir,
                wall.id,
                "footing",
                "rvt.wall.footing_id",
                vec![int_id(fid)],
            );
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            wall.id,
            def_id,
            label,
            wall.base_level_id,
        );
    }

    // 3. Floors, roofs, ceilings, building pads, toposolids, site surfaces.
    for slab in building.slabs.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, slab.id);
        let type_info = slab.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("{}:{}", slab.class_name, slab.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        let ch103_has_geom = attach_elem_geom(elem_geoms, slab.id, &mut def);
        if !slab.has_saved_geom && !ch103_has_geom {
            *missing_geom_by_class
                .entry(slab.class_name.clone())
                .or_insert(0) += 1;
        }
        push_common_attrs(
            ir,
            slab.id,
            &slab.class_name,
            slab.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            slab.level_id,
            model,
        );
        if let Some(thick_ft) = type_info
            .and_then(|t| t.compound.as_ref())
            .map(CompoundStructureData::total_thickness_ft)
        {
            push_len_mm_attr(ir, slab.id, "thick", "rvt.slab.thickness_mm", thick_ft);
        }
        if let Some(v) = slab.height_offset_ft {
            push_len_mm_attr(ir, slab.id, "hoff", "rvt.slab.height_offset_mm", v);
        }
        if let Some(cut) = slab.rafter_cut {
            push_def_attr(
                ir,
                slab.id,
                "rcut",
                "rvt.roof.rafter_cut",
                vec![Some(AttributeValue::Integer(cut))],
            );
        }
        if let Some(fascia) = slab.fascia_depth_ft {
            push_len_mm_attr(ir, slab.id, "fascia", "rvt.roof.fascia_depth_mm", fascia);
        }
        if let Some([a, b]) = slab.extrusion_depth_range_ft {
            push_len_mm_attr(
                ir,
                slab.id,
                "ext-len",
                "rvt.roof.extrusion_length_mm",
                (b - a).abs(),
            );
        }
        if slab.slope_arrow_count > 0 {
            push_def_attr(
                ir,
                slab.id,
                "arrows",
                "rvt.roof.slope_arrow_count",
                vec![int_len(slab.slope_arrow_count)],
            );
        }
        if let Some(sid) = slab.sketch_id {
            push_def_attr(
                ir,
                slab.id,
                "sketch",
                "rvt.slab.sketch_id",
                vec![int_id(sid)],
            );
        }
        if let Some(rh) = slab.max_ridge_height_ft {
            push_len_mm_attr(ir, slab.id, "ridge", "rvt.roof.max_ridge_height_mm", rh);
        }
        if let Some(mid) = slab.material_id {
            push_def_attr(
                ir,
                slab.id,
                "mat",
                "rvt.terrain.material_id",
                vec![int_id(mid)],
            );
        }
        if let Some(kind) = slab.site_kind {
            push_def_attr(
                ir,
                slab.id,
                "site-kind",
                "rvt.terrain.kind",
                vec![Some(AttributeValue::String(kind.to_owned()))],
            );
        }
        if let Some(host_id) = slab.host_topo_id {
            push_def_attr(
                ir,
                slab.id,
                "topo-host",
                "rvt.terrain.host_id",
                vec![int_id(host_id)],
            );
        }
        if let Some(cut_id) = slab.cut_surface_id {
            push_def_attr(
                ir,
                slab.id,
                "cut-surf",
                "rvt.pad.cut_surface_id",
                vec![int_id(cut_id)],
            );
        }
        if let Some(created_id) = slab.created_surface_id {
            push_def_attr(
                ir,
                slab.id,
                "new-surf",
                "rvt.pad.created_surface_id",
                vec![int_id(created_id)],
            );
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            slab.id,
            def_id,
            label,
            slab.level_id,
        );
    }

    // 4. Sweeps, gutters, fascias, slab edges, continuous footings.
    for sweep in building.sweeps.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, sweep.id);
        let type_info = sweep.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("{}:{}", sweep.class_name, sweep.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        let ch103_has_geom = attach_elem_geom(elem_geoms, sweep.id, &mut def);
        if !sweep.has_saved_geom && !ch103_has_geom {
            *missing_geom_by_class
                .entry(sweep.class_name.clone())
                .or_insert(0) += 1;
        }
        push_common_attrs(
            ir,
            sweep.id,
            &sweep.class_name,
            sweep.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            sweep.level_id,
            model,
        );
        if let Some(host_id) = sweep.host_wall_id {
            push_def_attr(ir, sweep.id, "host", "rvt.host_id", vec![int_id(host_id)]);
        }
        if let Some(w) = sweep.wall_width_ft {
            push_len_mm_attr(ir, sweep.id, "ww", "rvt.footing.wall_width_mm", w);
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(&mut placements, model, sweep.id, def_id, label, None);
    }

    // 5. Openings.
    for op in building.openings.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, op.id);
        let label = format!("{}:{}", op.class_name, op.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(ir, op.id, &op.class_name, None, None, op.level_id, model);
        if let Some(host_id) = op.host_id {
            push_def_attr(
                ir,
                op.id,
                "host",
                "rvt.opening.host_id",
                vec![int_id(host_id)],
            );
        }
        if let (Some(a), Some(b)) = (op.corner_a_ft, op.corner_b_ft) {
            if let Some(va) = AttributeValue::vector(space::xyz_ft_to_mm(a)) {
                push_def_attr(ir, op.id, "ca", "rvt.opening.corner_a_mm", vec![Some(va)]);
            }
            if let Some(vb) = AttributeValue::vector(space::xyz_ft_to_mm(b)) {
                push_def_attr(ir, op.id, "cb", "rvt.opening.corner_b_mm", vec![Some(vb)]);
            }
        }
        if let (Some(ll), Some(ur)) = (op.lower_left_2d_ft, op.upper_right_2d_ft) {
            let w_mm = space::feet_to_mm((ur[0] - ll[0]).abs());
            let h_mm = space::feet_to_mm((ur[1] - ll[1]).abs());
            if let (Some(wv), Some(hv)) = (AttributeValue::float(w_mm), AttributeValue::float(h_mm))
            {
                push_def_attr(
                    ir,
                    op.id,
                    "size",
                    "rvt.opening.rect_size_mm",
                    vec![Some(wv), Some(hv)],
                );
            }
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(&mut placements, model, op.id, def_id, label, op.level_id);
    }

    // 6. Stair components (attached to parent stair when present).
    for run in building.stair_runs.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, run.id);
        let type_info = run.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("StairsRun:{}", run.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            run.id,
            "StairsRun",
            run.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            None,
            model,
        );
        if let Some(w) = run.width_ft {
            push_len_mm_attr(ir, run.id, "w", "rvt.stair_run.width_mm", w);
        }
        if let Some(b) = run.bottom_elevation_ft {
            push_len_mm_attr(ir, run.id, "bot", "rvt.stair_run.bottom_mm", b);
        }
        if let Some(t) = run.top_elevation_ft {
            push_len_mm_attr(ir, run.id, "top", "rvt.stair_run.top_mm", t);
        }
        push_def_attr(
            ir,
            run.id,
            "treads",
            "rvt.stair_run.tread_count",
            vec![int_len(run.tread_count)],
        );
        attach_elem_geom(elem_geoms, run.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        if let Some(sid) = run.stair_id.filter(|id| building.stairs.contains_key(id)) {
            stair_children
                .entry(sid)
                .or_default()
                .push((run.id, def_id, label));
        } else {
            record_placement(&mut placements, model, run.id, def_id, label, None);
        }
    }

    for landing in building.stair_landings.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, landing.id);
        let type_info = landing
            .type_id
            .and_then(|tid| building.host_types.get(&tid));
        let label = format!("StairsLanding:{}", landing.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            landing.id,
            "StairsLanding",
            landing.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            None,
            model,
        );
        if let Some(elev) = landing.base_elevation_ft {
            push_len_mm_attr(ir, landing.id, "elev", "rvt.stair_landing.base_mm", elev);
        }
        attach_elem_geom(elem_geoms, landing.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        if let Some(sid) = landing
            .stair_id
            .filter(|id| building.stairs.contains_key(id))
        {
            stair_children
                .entry(sid)
                .or_default()
                .push((landing.id, def_id, label));
        } else {
            record_placement(&mut placements, model, landing.id, def_id, label, None);
        }
    }

    for supp in building.stair_supports.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, supp.id);
        let type_info = supp.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("StairsSupport:{}", supp.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            supp.id,
            "StairsSupport",
            supp.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            None,
            model,
        );
        attach_elem_geom(elem_geoms, supp.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        if let Some(sid) = supp.stair_id.filter(|id| building.stairs.contains_key(id)) {
            stair_children
                .entry(sid)
                .or_default()
                .push((supp.id, def_id, label));
        } else {
            record_placement(&mut placements, model, supp.id, def_id, label, None);
        }
    }

    for rail in building.railings.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, rail.id);
        let type_info = rail.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("BaseRailing:{}", rail.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            rail.id,
            "BaseRailing",
            rail.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            rail.level_id,
            model,
        );
        if let Some(cid) = rail.stair_component_id {
            push_def_attr(
                ir,
                rail.id,
                "scomp",
                "rvt.railing.stair_component_id",
                vec![int_id(cid)],
            );
        }
        attach_elem_geom(elem_geoms, rail.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        if rail.stair_component_id.is_none() {
            if let Some(sid) = rail.stair_id.filter(|id| building.stairs.contains_key(id)) {
                stair_children
                    .entry(sid)
                    .or_default()
                    .push((rail.id, def_id, label));
                continue;
            }
        }
        record_placement(
            &mut placements,
            model,
            rail.id,
            def_id,
            label,
            rail.level_id,
        );
    }

    for stair in building.stairs.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, stair.id);
        let type_info = stair.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("{}:{}", stair.class_name, stair.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Assembly);
        def.label = Some(label.clone());
        if let Some(children) = stair_children.remove(&stair.id) {
            for (child_eid, child_def, child_label) in children {
                let occ_id = ids::occurrence_id(DocKey::Main, child_eid, 0);
                let mut occ = Occurrence::new(occ_id.clone(), child_def, None);
                occ.name = Some(child_label);
                ir.model.occurrences.push(occ);
                def.occurrences.push(occ_id);
            }
        }
        push_common_attrs(
            ir,
            stair.id,
            &stair.class_name,
            stair.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            stair.base_level_id,
            model,
        );
        if let Some(top_lid) = stair.top_level_id {
            push_def_attr(
                ir,
                stair.id,
                "top-lvl",
                "rvt.stair.top_level_id",
                vec![int_id(top_lid)],
            );
        }
        if let Some(rh) = stair.riser_height_ft {
            push_len_mm_attr(ir, stair.id, "rh", "rvt.stair.riser_height_mm", rh);
        }
        if let Some(td) = stair.tread_depth_ft {
            push_len_mm_attr(ir, stair.id, "td", "rvt.stair.tread_depth_mm", td);
        }
        if let Some(sh) = stair.stair_height_ft {
            push_len_mm_attr(ir, stair.id, "sh", "rvt.stair.height_mm", sh);
        }
        if let Some(rc) = stair.riser_count {
            push_def_attr(
                ir,
                stair.id,
                "rc",
                "rvt.stair.riser_count",
                vec![Some(AttributeValue::Integer(rc))],
            );
        }
        if !stair.repeat_level_ids.is_empty() {
            let vals = stair
                .repeat_level_ids
                .iter()
                .map(|&id| int_id(id))
                .collect();
            push_def_attr(ir, stair.id, "ms-lvls", "rvt.stair.repeat_level_ids", vals);
        }
        attach_elem_geom(elem_geoms, stair.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            stair.id,
            def_id.clone(),
            label.clone(),
            stair.base_level_id,
        );
        if !stair.repeat_level_ids.is_empty() {
            let base_elev_ft = stair
                .base_level_id
                .and_then(|lid| model.levels.get(&lid))
                .and_then(|l| l.elevation_ft);
            let excluded = excluded_levels_by_stair.get(&stair.id);
            let mut seen_repeat: BTreeSet<u64> = BTreeSet::new();
            let mut repeat_part = 1_u32;
            for &rep_lid in &stair.repeat_level_ids {
                if Some(rep_lid) == stair.base_level_id
                    || excluded.is_some_and(|ex| ex.contains(&rep_lid))
                    || !seen_repeat.insert(rep_lid)
                {
                    continue;
                }
                let rep_elev_ft = model.levels.get(&rep_lid).and_then(|l| l.elevation_ft);
                let (Some(elev0), Some(elev1)) = (base_elev_ft, rep_elev_ft) else {
                    losses.push(RvtLossCode::PlacementUnresolvedRef.note(format!(
                        "{label}: missing level elevation for multistory repeat level {rep_lid}"
                    )));
                    continue;
                };
                let dz_mm = space::feet_to_mm(elev1 - elev0);
                let Some(xf) = Transform::affine([
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, dz_mm],
                ]) else {
                    losses.push(RvtLossCode::PlacementTransformInvalid.note(format!(
                        "{label}: non-finite elevation shift for repeat level {rep_lid}"
                    )));
                    continue;
                };
                let rep_label = format!("{label}:{}", repeat_part + 1);
                record_placement_at(
                    &mut placements,
                    model,
                    PlacementReq {
                        elem_id: stair.id,
                        def_id: def_id.clone(),
                        label: rep_label,
                        level_id: Some(rep_lid),
                        occ_part: repeat_part,
                        transform_mm: Some(xf),
                    },
                );
                repeat_part += 1;
            }
        }
    }

    for ms in building.multistory_stairs.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, ms.id);
        let label = format!("MultistoryStairs:{}", ms.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Group);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            ms.id,
            "MultistoryStairs",
            ms.type_id,
            None,
            ms.ref_level_id,
            model,
        );
        if let Some(std_id) = ms.standard_stair_id {
            push_def_attr(
                ir,
                ms.id,
                "std",
                "rvt.multistory_stair.standard_id",
                vec![int_id(std_id)],
            );
        }
        attach_elem_geom(elem_geoms, ms.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            ms.id,
            def_id,
            label,
            ms.ref_level_id,
        );
    }

    for ramp in building.ramps.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, ramp.id);
        let type_info = ramp.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("Ramp:{}", ramp.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        let ch103_has_geom = attach_elem_geom(elem_geoms, ramp.id, &mut def);
        if !ramp.has_saved_geom && !ch103_has_geom {
            *missing_geom_by_class.entry("Ramp".to_owned()).or_insert(0) += 1;
        }
        push_common_attrs(
            ir,
            ramp.id,
            "Ramp",
            ramp.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            ramp.level_id,
            model,
        );
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            ramp.id,
            def_id,
            label,
            ramp.level_id,
        );
    }

    // 7. Framing systems, rebar, curtain grid lines.
    for fs in building.framing_systems.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, fs.id);
        let type_info = fs.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("{}:{}", fs.class_name, fs.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Assembly);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            fs.id,
            &fs.class_name,
            fs.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            fs.ref_level_id,
            model,
        );
        if !fs.member_ids.is_empty() {
            let vals = fs.member_ids.iter().map(|&id| int_id(id)).collect();
            push_def_attr(ir, fs.id, "members", "rvt.framing_system.member_ids", vals);
        }
        if let Some(sp) = fs.spacing_ft {
            push_len_mm_attr(ir, fs.id, "spacing", "rvt.framing_system.spacing_mm", sp);
        }
        if let Some(el) = fs.elevation_ft {
            push_len_mm_attr(ir, fs.id, "elev", "rvt.framing_system.elevation_mm", el);
        }
        if !matches!(fs.class_name.as_str(), "JoistSystem" | "TrussElement") {
            attach_elem_geom(elem_geoms, fs.id, &mut def);
            push_def_once(ir, &mut existing_defs, def);
            record_placement(
                &mut placements,
                model,
                fs.id,
                def_id,
                label,
                fs.ref_level_id,
            );
        }
    }

    for rb in building.rebars.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, rb.id);
        let type_info = rb.type_id.and_then(|tid| building.host_types.get(&tid));
        let label = format!("{}:{}", rb.class_name, rb.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(
            ir,
            rb.id,
            &rb.class_name,
            rb.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            None,
            model,
        );
        if let Some(hid) = rb.host_id {
            push_def_attr(ir, rb.id, "host", "rvt.rebar.host_id", vec![int_id(hid)]);
        }
        if let Some(sid) = rb.shape_id {
            push_def_attr(ir, rb.id, "shape", "rvt.rebar.shape_id", vec![int_id(sid)]);
        }
        if let Some(sys_id) = rb.system_id {
            push_def_attr(
                ir,
                rb.id,
                "sys",
                "rvt.rebar.system_id",
                vec![int_id(sys_id)],
            );
        }
        if let Some(bl) = rb.bar_length_ft {
            push_len_mm_attr(ir, rb.id, "len", "rvt.rebar.bar_length_mm", bl);
        }
        if let Some(cnt) = rb.bar_positions {
            push_def_attr(
                ir,
                rb.id,
                "cnt",
                "rvt.rebar.positions",
                vec![Some(AttributeValue::Integer(cnt))],
            );
        }
        attach_elem_geom(elem_geoms, rb.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        record_placement(&mut placements, model, rb.id, def_id, label, None);
    }

    for cgl in building.curtain_grids.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, cgl.id);
        let label = format!("CurtainGridLine:{}", cgl.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());
        push_common_attrs(ir, cgl.id, "CurtainGridLine", None, None, None, model);
        if let Some(wid) = cgl.host_wall_id {
            push_def_attr(
                ir,
                cgl.id,
                "host",
                "rvt.curtain_grid.host_wall_id",
                vec![int_id(wid)],
            );
        }
        if let Some(is_v) = cgl.is_const_v {
            push_def_attr(
                ir,
                cgl.id,
                "const-v",
                "rvt.curtain_grid.is_const_v",
                vec![Some(AttributeValue::Boolean(is_v))],
            );
        }
        attach_elem_geom(elem_geoms, cgl.id, &mut def);
        push_def_once(ir, &mut existing_defs, def);
        record_placement(&mut placements, model, cgl.id, def_id, label, None);
    }

    // 8. Rooms, areas, and MEP spaces — kept strictly apart from building solids.
    let mut circuit_areas: BTreeMap<(Option<u64>, i64), f64> = BTreeMap::new();
    let mut circuit_loops: BTreeMap<(Option<u64>, i64), PlanLoopSlice<'_>> = BTreeMap::new();
    for plan in building.room_plans.values() {
        for c in &plan.circuits {
            if c.area_sqft > 0.0 {
                circuit_areas.insert((plan.level_id, c.circuit_id), c.area_sqft);
            }
            if !c.boundary_loops_ft.is_empty() {
                circuit_loops.insert((plan.level_id, c.circuit_id), &c.boundary_loops_ft);
            }
        }
    }
    for room in building.rooms.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, room.id);
        let label = match (&room.number, &room.name) {
            (Some(num), Some(nm)) => format!("{}:{num} {nm}", room.kind.as_str()),
            (Some(num), None) => format!("{}:{num}", room.kind.as_str()),
            (None, Some(nm)) => format!("{}:{nm}", room.kind.as_str()),
            (None, None) => format!("{}:{}", room.kind.as_str(), room.id),
        };
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = None;
        def.label = Some(label.clone());
        push_common_attrs(ir, room.id, "RoomElem", None, None, room.level_id, model);
        push_def_attr(
            ir,
            room.id,
            "sp-kind",
            "rvt.spatial.kind",
            vec![Some(AttributeValue::String(room.kind.as_str().to_owned()))],
        );
        if let Some(num) = &room.number {
            push_def_attr(
                ir,
                room.id,
                "num",
                "rvt.spatial.number",
                vec![Some(AttributeValue::String(num.clone()))],
            );
        }
        if let Some(nm) = &room.name {
            push_def_attr(
                ir,
                room.id,
                "name",
                "rvt.spatial.name",
                vec![Some(AttributeValue::String(nm.clone()))],
            );
        }
        if let Some(h) = room.height_ft {
            push_len_mm_attr(ir, room.id, "h", "rvt.spatial.height_mm", h);
        }
        if let Some(ul) = room.upper_level_id {
            push_def_attr(
                ir,
                room.id,
                "ulvl",
                "rvt.spatial.upper_level_id",
                vec![int_id(ul)],
            );
        }
        if let Some(zid) = room.zone_id {
            push_def_attr(
                ir,
                room.id,
                "zone",
                "rvt.spatial.zone_id",
                vec![int_id(zid)],
            );
        }
        if let Some(p) = room.is_plenum {
            push_def_attr(
                ir,
                room.id,
                "plenum",
                "rvt.spatial.plenum",
                vec![Some(AttributeValue::Boolean(p))],
            );
        }
        if let Some(occ) = room.is_occupiable {
            push_def_attr(
                ir,
                room.id,
                "occ",
                "rvt.spatial.occupiable",
                vec![Some(AttributeValue::Boolean(occ))],
            );
        }
        if !room.bounding_elem_ids.is_empty() {
            let vals = room
                .bounding_elem_ids
                .iter()
                .map(|&id| int_id(id))
                .collect();
            push_def_attr(
                ir,
                room.id,
                "bounds",
                "rvt.spatial.bounding_element_ids",
                vals,
            );
        }
        if let Some(cid) = room.circuit_id {
            push_def_attr(
                ir,
                room.id,
                "cid",
                "rvt.spatial.circuit_id",
                vec![Some(AttributeValue::Integer(cid))],
            );
            if let Some(&area_sqft) = circuit_areas.get(&(room.level_id, cid)) {
                if let Some(v) = AttributeValue::float(area_sqft * SQFT_TO_SQMM) {
                    push_def_attr(ir, room.id, "area", "rvt.spatial.area_mm2", vec![Some(v)]);
                }
            }
            if let Some(loops) = circuit_loops.get(&(room.level_id, cid)) {
                for (li, pts) in loops.iter().enumerate() {
                    let vals: Vec<Option<AttributeValue>> = pts
                        .iter()
                        .filter_map(|p| {
                            AttributeValue::vector([
                                space::feet_to_mm(p[0]),
                                space::feet_to_mm(p[1]),
                            ])
                            .map(Some)
                        })
                        .collect();
                    if vals.len() >= 3 {
                        push_def_attr(
                            ir,
                            room.id,
                            &format!("bnd-{li}"),
                            "rvt.spatial.boundary_loop_mm",
                            vals,
                        );
                    }
                }
            }
        }
        if room.bounded_by_link {
            push_def_attr(
                ir,
                room.id,
                "link-bnd",
                "rvt.spatial.bounded_by_link",
                vec![Some(AttributeValue::Boolean(true))],
            );
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            room.id,
            def_id,
            label,
            room.level_id,
        );
    }

    for zone in building.zones.values() {
        if zone.is_default && zone.space_ids.is_empty() {
            continue;
        }
        let def_id = ids::inplace_definition_id(DocKey::Main, zone.id);
        let label = zone
            .name
            .clone()
            .unwrap_or_else(|| format!("{}:{}", zone.class_name, zone.id));
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Group);
        def.label = Some(label.clone());
        push_common_attrs(ir, zone.id, &zone.class_name, None, None, None, model);
        if !zone.space_ids.is_empty() {
            let vals = zone.space_ids.iter().map(|&id| int_id(id)).collect();
            push_def_attr(ir, zone.id, "spaces", "rvt.zone.space_ids", vals);
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(&mut placements, model, zone.id, def_id, label, None);
    }

    // 9. MEP curves (with optional derived straight pipe/duct bodies) and systems.
    for curve in building.mep_curves.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, curve.id);
        let type_info = curve.type_id.and_then(|tid| building.mep_types.get(&tid));
        let label = format!("{}:{}", curve.class_name, curve.id);
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.label = Some(label.clone());

        let ch103_has_geom = attach_elem_geom(elem_geoms, curve.id, &mut def);
        if !curve.has_saved_geom && !ch103_has_geom {
            if let Some((body_id, src)) = try_derive_mep_body(curve, type_info, &mut built) {
                def.bodies.push(body_id);
                push_def_attr(
                    ir,
                    curve.id,
                    "geom-src",
                    "rvt.geometry_source",
                    vec![Some(AttributeValue::String(src.to_owned()))],
                );
            } else {
                *missing_geom_by_class
                    .entry(curve.class_name.clone())
                    .or_insert(0) += 1;
            }
        }

        push_common_attrs(
            ir,
            curve.id,
            &curve.class_name,
            curve.type_id,
            type_info.and_then(|t| t.name.as_deref()),
            curve.level_id,
            model,
        );
        if let Some(line) = curve.line {
            if let Some(vs) = AttributeValue::vector(space::xyz_ft_to_mm(line.start_point())) {
                push_def_attr(
                    ir,
                    curve.id,
                    "axis-s",
                    "rvt.mep.axis_start_mm",
                    vec![Some(vs)],
                );
            }
            if let Some(ve) = AttributeValue::vector(space::xyz_ft_to_mm(line.end_point())) {
                push_def_attr(
                    ir,
                    curve.id,
                    "axis-e",
                    "rvt.mep.axis_end_mm",
                    vec![Some(ve)],
                );
            }
            push_len_mm_attr(
                ir,
                curve.id,
                "axis-len",
                "rvt.mep.axis_length_mm",
                line.length_ft(),
            );
        }
        if let Some(od) = curve.outer_diameter_ft {
            push_len_mm_attr(ir, curve.id, "od", "rvt.mep.outer_diameter_mm", od);
        }
        if let Some(id_ft) = curve.inner_diameter_ft {
            push_len_mm_attr(ir, curve.id, "id", "rvt.mep.inner_diameter_mm", id_ft);
        }
        if let Some(w) = curve.width_or_diameter_ft {
            push_len_mm_attr(ir, curve.id, "w", "rvt.mep.width_or_diameter_mm", w);
        }
        if let Some(h) = curve.height_ft {
            push_len_mm_attr(ir, curve.id, "h", "rvt.mep.height_mm", h);
        }
        if let Some(st_id) = curve.system_type_id {
            push_def_attr(
                ir,
                curve.id,
                "syst",
                "rvt.mep.system_type_id",
                vec![int_id(st_id)],
            );
        }
        if let Some(ins) = curve.insulation_thickness_ft {
            push_len_mm_attr(ir, curve.id, "ins", "rvt.mep.insulation_thickness_mm", ins);
        }
        if let Some(sz) = &curve.overall_size {
            push_def_attr(
                ir,
                curve.id,
                "size",
                "rvt.mep.overall_size",
                vec![Some(AttributeValue::String(sz.clone()))],
            );
        }
        for (ci, conn) in curve.connectors.iter().enumerate() {
            let dir_val = conn
                .direction_code
                .map(|c| AttributeValue::String(flow_direction_name(c).to_owned()));
            let mut vals = vec![
                Some(AttributeValue::Integer(conn.index)),
                dir_val,
                conn.system_id.and_then(int_id),
                conn.system_type_code.map(AttributeValue::Integer),
                conn.flow.and_then(AttributeValue::float),
            ];
            for &jid in &conn.joined_element_ids {
                if let Ok(jv) = i64::try_from(jid) {
                    vals.push(Some(AttributeValue::Integer(jv)));
                }
            }
            push_def_attr(
                ir,
                curve.id,
                &format!("conn-{ci}"),
                "rvt.mep.connector",
                vals,
            );
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(
            &mut placements,
            model,
            curve.id,
            def_id,
            label,
            curve.level_id,
        );
    }

    for sys in building.mep_systems.values() {
        let def_id = ids::inplace_definition_id(DocKey::Main, sys.id);
        let label = sys
            .circuit_number
            .as_deref()
            .or(sys.description.as_deref())
            .map_or_else(
                || format!("{}:{}", sys.class_name, sys.id),
                |s| format!("{}:{s}", sys.class_name),
            );
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Group);
        def.label = Some(label.clone());
        push_common_attrs(ir, sys.id, &sys.class_name, None, None, None, model);
        if let Some(st) = sys.system_state {
            push_def_attr(
                ir,
                sys.id,
                "state",
                "rvt.mep_system.state",
                vec![Some(AttributeValue::Integer(st))],
            );
        }
        if !sys.connected_element_ids.is_empty() {
            let vals = sys
                .connected_element_ids
                .iter()
                .map(|&id| int_id(id))
                .collect();
            push_def_attr(ir, sys.id, "members", "rvt.mep_system.connected_ids", vals);
        }
        push_def_once(ir, &mut existing_defs, def);
        record_placement(&mut placements, model, sys.id, def_id, label, None);
    }

    if !built.bodies.is_empty() {
        losses.push(RvtLossCode::BuildingBodyDerived.note(format!(
            "derived {} exact building solid(s) from parametric definitions",
            built.bodies.len()
        )));
    }
    for key in built_keys(&built) {
        annotations.exactness(key, Exactness::Derived);
    }
    ir.geometry.append(built);
    for (class_name, count) in missing_geom_by_class {
        losses.push(RvtLossCode::BuildingGeometryMissing.note(format!(
            "{count} `{class_name}` element(s) carry no saved geometry and cannot be derived deterministically"
        )));
    }

    placements
}

fn emit_type_definitions(
    building: &BuildingModel,
    model: &RvtModel,
    ir: &mut CadIr,
    existing_defs: &mut BTreeSet<ProductDefinitionId>,
) {
    for wt in building.wall_types.values() {
        let def_id = ids::family_type_definition_id(DocKey::Main, wt.id);
        if !existing_defs.insert(def_id.clone()) {
            continue;
        }
        let mut def = ProductDefinition::new(def_id, Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.source_name.clone_from(&wt.name);
        push_type_attr(
            ir,
            wt.id,
            "cls",
            "rvt.class",
            vec![Some(AttributeValue::String(wt.class_name.clone()))],
        );
        if let Some(func) = wt.function {
            push_type_attr(
                ir,
                wt.id,
                "func",
                "rvt.wall_type.function",
                vec![Some(AttributeValue::String(
                    wall_function_name(func).to_owned(),
                ))],
            );
        }
        if let Some(pid) = wt.panel_id {
            if let Ok(pv) = i64::try_from(pid) {
                push_type_attr(
                    ir,
                    wt.id,
                    "panel",
                    "rvt.curtain_wall.panel_id",
                    vec![Some(AttributeValue::Integer(pv))],
                );
            }
        }
        if !wt.sub_wall_type_ids.is_empty() {
            let vals = wt
                .sub_wall_type_ids
                .iter()
                .filter_map(|&id| {
                    i64::try_from(id)
                        .ok()
                        .map(|v| Some(AttributeValue::Integer(v)))
                })
                .collect();
            push_type_attr(
                ir,
                wt.id,
                "subwalls",
                "rvt.stacked_wall.sub_wall_type_ids",
                vals,
            );
        }
        if let Some(cs) = &wt.compound {
            push_compound_attrs(ir, wt.id, cs, model);
        }
        ir.model.product_definitions.push(def);
    }

    for ht in building.host_types.values() {
        let def_id = ids::family_type_definition_id(DocKey::Main, ht.id);
        if !existing_defs.insert(def_id.clone()) {
            continue;
        }
        let mut def = ProductDefinition::new(def_id, Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.source_name.clone_from(&ht.name);
        push_type_attr(
            ir,
            ht.id,
            "cls",
            "rvt.class",
            vec![Some(AttributeValue::String(ht.class_name.clone()))],
        );
        if let Some(cs) = &ht.compound {
            push_compound_attrs(ir, ht.id, cs, model);
        }
        if let Some(d) = ht.bar_model_diameter_ft {
            let mm = space::feet_to_mm(d);
            if let Some(v) = AttributeValue::float(mm) {
                push_type_attr(
                    ir,
                    ht.id,
                    "bd",
                    "rvt.rebar_type.model_diameter_mm",
                    vec![Some(v)],
                );
            }
        }
        if let Some(tt) = ht.tread_thickness_ft {
            let mm = space::feet_to_mm(tt);
            if let Some(v) = AttributeValue::float(mm) {
                push_type_attr(
                    ir,
                    ht.id,
                    "tt",
                    "rvt.stair_run_type.tread_thickness_mm",
                    vec![Some(v)],
                );
            }
        }
        if let Some(rt) = ht.riser_thickness_ft {
            let mm = space::feet_to_mm(rt);
            if let Some(v) = AttributeValue::float(mm) {
                push_type_attr(
                    ir,
                    ht.id,
                    "rt",
                    "rvt.stair_run_type.riser_thickness_mm",
                    vec![Some(v)],
                );
            }
        }
        ir.model.product_definitions.push(def);
    }

    for mt in building.mep_types.values() {
        let def_id = ids::family_type_definition_id(DocKey::Main, mt.id);
        if !existing_defs.insert(def_id.clone()) {
            continue;
        }
        let mut def = ProductDefinition::new(def_id, Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.source_name.clone_from(&mt.name);
        push_type_attr(
            ir,
            mt.id,
            "cls",
            "rvt.class",
            vec![Some(AttributeValue::String(mt.class_name.clone()))],
        );
        if let Some(shape) = mt.duct_shape {
            push_type_attr(
                ir,
                mt.id,
                "shape",
                "rvt.duct_type.shape",
                vec![Some(AttributeValue::String(shape.as_str().to_owned()))],
            );
        }
        if let Some(wf) = mt.with_fittings {
            push_type_attr(
                ir,
                mt.id,
                "wf",
                "rvt.mep_type.with_fittings",
                vec![Some(AttributeValue::Boolean(wf))],
            );
        }
        ir.model.product_definitions.push(def);
    }

    for cs in building.curtain_symbols.values() {
        let def_id = ids::family_type_definition_id(DocKey::Main, cs.id);
        if !existing_defs.insert(def_id.clone()) {
            continue;
        }
        let mut def = ProductDefinition::new(def_id, Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Object);
        def.source_name.clone_from(&cs.name);
        push_type_attr(
            ir,
            cs.id,
            "cls",
            "rvt.class",
            vec![Some(AttributeValue::String(cs.class_name.clone()))],
        );
        if let Some(th) = cs.thickness_ft {
            if let Some(v) = AttributeValue::float(space::feet_to_mm(th)) {
                push_type_attr(
                    ir,
                    cs.id,
                    "th",
                    "rvt.curtain_symbol.thickness_mm",
                    vec![Some(v)],
                );
            }
        }
        if let Some(off) = cs.offset_ft {
            if let Some(v) = AttributeValue::float(space::feet_to_mm(off)) {
                push_type_attr(
                    ir,
                    cs.id,
                    "off",
                    "rvt.curtain_symbol.offset_mm",
                    vec![Some(v)],
                );
            }
        }
        if let Some(empty) = cs.empty {
            push_type_attr(
                ir,
                cs.id,
                "empty",
                "rvt.curtain_symbol.empty",
                vec![Some(AttributeValue::Boolean(empty))],
            );
        }
        ir.model.product_definitions.push(def);
    }
}

fn push_compound_attrs(ir: &mut CadIr, type_id: u64, cs: &CompoundStructureData, model: &RvtModel) {
    for (li, layer) in cs.layers.iter().enumerate() {
        let mat_name = layer
            .material_id
            .and_then(|mid| model.materials.get(&mid))
            .and_then(|m| m.name.clone());
        let vals = vec![
            AttributeValue::float(space::feet_to_mm(layer.width_ft)),
            Some(AttributeValue::String(
                layer_function_name(layer.function).to_owned(),
            )),
            layer.material_id.and_then(int_id),
            mat_name.map(AttributeValue::String),
        ];
        push_type_attr(ir, type_id, &format!("ly-{li}"), "rvt.compound.layer", vals);
    }
    if let (Some(ext), Some(int)) = (cs.num_shell_layers_ext, cs.num_shell_layers_int) {
        push_type_attr(
            ir,
            type_id,
            "shells",
            "rvt.compound.shell_counts",
            vec![
                Some(AttributeValue::Integer(ext)),
                Some(AttributeValue::Integer(int)),
            ],
        );
    }
    if let Some(wrap) = cs.opening_wrapping {
        push_type_attr(
            ir,
            type_id,
            "wrap",
            "rvt.compound.opening_wrapping",
            vec![Some(AttributeValue::Integer(wrap))],
        );
    }
    if let Some(cap) = cs.end_cap {
        push_type_attr(
            ir,
            type_id,
            "cap",
            "rvt.compound.end_cap",
            vec![Some(AttributeValue::Integer(cap))],
        );
    }
}

/// The key of each record in the arenas that the body builders fill.
fn built_keys(built: &Topology) -> impl Iterator<Item = AnnotationKey> + '_ {
    let bodies = built.bodies.iter().map(|record| (&record.id).into());
    let regions = built.regions.iter().map(|record| (&record.id).into());
    let shells = built.shells.iter().map(|record| (&record.id).into());
    let faces = built.faces.iter().map(|record| (&record.id).into());
    let loops = built.loops.iter().map(|record| (&record.id).into());
    let coedges = built.coedges.iter().map(|record| (&record.id).into());
    let edges = built.edges.iter().map(|record| (&record.id).into());
    let vertices = built.vertices.iter().map(|record| (&record.id).into());
    let points = built.points.iter().map(|record| (&record.id).into());
    let curves = built.curves.iter().map(|record| (&record.id).into());
    let surfaces = built.surfaces.iter().map(|record| (&record.id).into());
    bodies
        .chain(regions)
        .chain(shells)
        .chain(faces)
        .chain(loops)
        .chain(coedges)
        .chain(edges)
        .chain(vertices)
        .chain(points)
        .chain(curves)
        .chain(surfaces)
}

fn try_derive_wall_body(
    wall: &super::WallRecord,
    type_info: Option<&super::WallTypeRecord>,
    built: &mut Topology,
) -> Option<BodyId> {
    if wall.class_name != "SWall"
        || !wall.joins.is_empty()
        || !wall.cut_steps.is_empty()
        || wall.has_edited_profile
        || wall.cross_section.is_some_and(|x| x != 1)
        || wall.location_line_mode.is_some_and(|m| m != 0)
        || wall
            .base_offset_ft
            .is_some_and(|v| v.abs() > ZERO_OFFSET_FT)
        || wall
            .base_extension_ft
            .is_some_and(|v| v.abs() > ZERO_OFFSET_FT)
        || wall
            .top_extension_ft
            .is_some_and(|v| v.abs() > ZERO_OFFSET_FT)
    {
        return None;
    }
    let line = wall.location_line?;
    let height_ft = wall.height_ft?;
    let thick_ft = type_info?.compound.as_ref()?.total_thickness_ft();
    if height_ft <= MIN_GEOM_FT || thick_ft <= MIN_GEOM_FT {
        return None;
    }
    let p0 = line.start_point();
    let p1 = line.end_point();
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let dz = p1[2] - p0[2];
    if dz.abs() > MIN_GEOM_FT {
        return None;
    }
    let len_ft = libm::sqrt(dx * dx + dy * dy);
    if len_ft <= MIN_GEOM_FT {
        return None;
    }
    let u = [dx / len_ft, dy / len_ft, 0.0];
    let v = [-u[1], u[0], 0.0];
    let origin = [
        p0[0] - 0.5 * thick_ft * v[0],
        p0[1] - 0.5 * thick_ft * v[1],
        p0[2],
    ];
    let name = format!("Wall:{}", wall.id);
    build_prism_body(
        built,
        DocKey::Main,
        wall.id,
        &PrismSpec {
            origin_ft: origin,
            u_dir: u,
            v_dir: v,
            w_dir: [0.0, 0.0, 1.0],
            len_u_ft: len_ft,
            len_v_ft: thick_ft,
            len_w_ft: height_ft,
            name: &name,
        },
    )
}

fn try_derive_mep_body(
    curve: &super::MepCurveRecord,
    type_info: Option<&super::MepTypeRecord>,
    built: &mut Topology,
) -> Option<(BodyId, &'static str)> {
    let line = curve.line?;
    let p0 = line.start_point();
    let p1 = line.end_point();
    match curve.class_name.as_str() {
        "RbsPipeCurve" => {
            let od = curve.outer_diameter_ft?;
            if od <= MIN_GEOM_FT {
                return None;
            }
            let bid = build_cylinder_body(
                built,
                DocKey::Main,
                curve.id,
                p0,
                p1,
                0.5 * od,
                &format!("Pipe:{}", curve.id),
            )?;
            Some((bid, "derived_pipe_cylinder"))
        }
        "RbsDuctCurve" => {
            let shape = type_info?.duct_shape?;
            let w_ft = curve.width_or_diameter_ft?;
            if w_ft <= MIN_GEOM_FT {
                return None;
            }
            match shape {
                DuctSectionShape::Round => {
                    let bid = build_cylinder_body(
                        built,
                        DocKey::Main,
                        curve.id,
                        p0,
                        p1,
                        0.5 * w_ft,
                        &format!("Duct:{}", curve.id),
                    )?;
                    Some((bid, "derived_duct_cylinder"))
                }
                DuctSectionShape::Rectangular => {
                    let h_ft = curve.height_ft?;
                    let normal = curve.normal?;
                    if h_ft <= MIN_GEOM_FT {
                        return None;
                    }
                    let d = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                    let len_ft = libm::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
                    if len_ft <= MIN_GEOM_FT {
                        return None;
                    }
                    let u = [d[0] / len_ft, d[1] / len_ft, d[2] / len_ft];
                    let n_len = libm::sqrt(
                        normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2],
                    );
                    if n_len <= MIN_NORMAL_LEN {
                        return None;
                    }
                    let w_raw = [normal[0] / n_len, normal[1] / n_len, normal[2] / n_len];
                    // Cross product v = w x u gives a right-handed frame.
                    let vx = w_raw[1] * u[2] - w_raw[2] * u[1];
                    let vy = w_raw[2] * u[0] - w_raw[0] * u[2];
                    let vz = w_raw[0] * u[1] - w_raw[1] * u[0];
                    let v_len = libm::sqrt(vx * vx + vy * vy + vz * vz);
                    if v_len <= MIN_ORTHO_CROSS {
                        return None;
                    }
                    let v = [vx / v_len, vy / v_len, vz / v_len];
                    let origin = [
                        p0[0] - 0.5 * w_ft * v[0] - 0.5 * h_ft * w_raw[0],
                        p0[1] - 0.5 * w_ft * v[1] - 0.5 * h_ft * w_raw[1],
                        p0[2] - 0.5 * w_ft * v[2] - 0.5 * h_ft * w_raw[2],
                    ];
                    let name = format!("Duct:{}", curve.id);
                    let bid = build_prism_body(
                        built,
                        DocKey::Main,
                        curve.id,
                        &PrismSpec {
                            origin_ft: origin,
                            u_dir: u,
                            v_dir: v,
                            w_dir: w_raw,
                            len_u_ft: len_ft,
                            len_v_ft: w_ft,
                            len_w_ft: h_ft,
                            name: &name,
                        },
                    )?;
                    Some((bid, "derived_duct_prism"))
                }
                DuctSectionShape::Oval => None,
            }
        }
        _ => None,
    }
}

fn push_def_once(
    ir: &mut CadIr,
    existing: &mut BTreeSet<ProductDefinitionId>,
    def: ProductDefinition,
) {
    if existing.insert(def.id.clone()) {
        ir.model.product_definitions.push(def);
    }
}

fn attach_elem_geom(
    elem_geoms: &BTreeMap<u64, ElementGeometry>,
    elem_id: u64,
    def: &mut ProductDefinition,
) -> bool {
    let Some(eg) = elem_geoms.get(&elem_id) else {
        return false;
    };
    for bid in &eg.bodies {
        if !def.bodies.contains(bid) {
            def.bodies.push(bid.clone());
        }
    }
    eg.has_own_model_bodies
}

struct PlacementReq {
    elem_id: u64,
    def_id: ProductDefinitionId,
    label: String,
    level_id: Option<u64>,
    occ_part: u32,
    transform_mm: Option<Transform>,
}

fn record_placement(
    placements: &mut Vec<ElementPlacement>,
    model: &RvtModel,
    elem_id: u64,
    def_id: ProductDefinitionId,
    label: String,
    level_id: Option<u64>,
) {
    record_placement_at(
        placements,
        model,
        PlacementReq {
            elem_id,
            def_id,
            label,
            level_id,
            occ_part: 0,
            transform_mm: None,
        },
    );
}

fn record_placement_at(
    placements: &mut Vec<ElementPlacement>,
    model: &RvtModel,
    req: PlacementReq,
) {
    let summary = model.elements.get(&req.elem_id);
    placements.push(ElementPlacement {
        elem_id: req.elem_id,
        def_id: req.def_id,
        label: req.label,
        level_id: req.level_id.or_else(|| summary.and_then(|s| s.level_id)),
        category_id: summary.and_then(|s| s.category_id),
        created_phase_id: summary.and_then(|s| s.created_phase_id),
        demolished_phase_id: summary.and_then(|s| s.demolished_phase_id),
        design_option_id: summary.and_then(|s| s.design_option_id),
        workset_id: summary.and_then(|s| s.workset_id),
        occ_part: req.occ_part,
        transform_mm: req.transform_mm,
    });
}

fn int_id(id: u64) -> Option<AttributeValue> {
    i64::try_from(id).ok().map(AttributeValue::Integer)
}

fn int_len(n: usize) -> Option<AttributeValue> {
    i64::try_from(n).ok().map(AttributeValue::Integer)
}

fn push_common_attrs(
    ir: &mut CadIr,
    elem_id: u64,
    class_name: &str,
    type_id: Option<u64>,
    type_name: Option<&str>,
    level_id: Option<u64>,
    model: &RvtModel,
) {
    push_def_attr(ir, elem_id, "eid", "rvt.element_id", vec![int_id(elem_id)]);
    push_def_attr(
        ir,
        elem_id,
        "cls",
        "rvt.class",
        vec![Some(AttributeValue::String(class_name.to_owned()))],
    );
    if let Some(tid) = type_id {
        push_def_attr(ir, elem_id, "tid", "rvt.type_id", vec![int_id(tid)]);
    }
    if let Some(tn) = type_name {
        push_def_attr(
            ir,
            elem_id,
            "tname",
            "rvt.type_name",
            vec![Some(AttributeValue::String(tn.to_owned()))],
        );
    }
    if let Some(lid) = level_id {
        let lname = model.levels.get(&lid).and_then(|l| l.name.clone());
        push_def_attr(
            ir,
            elem_id,
            "lvl",
            "rvt.level_id",
            vec![int_id(lid), lname.map(AttributeValue::String)],
        );
    }
}

fn push_len_mm_attr(ir: &mut CadIr, elem_id: u64, suffix: &str, name: &str, feet: f64) {
    if let Some(v) = AttributeValue::float(space::feet_to_mm(feet)) {
        push_def_attr(ir, elem_id, suffix, name, vec![Some(v)]);
    }
}

fn push_def_attr(
    ir: &mut CadIr,
    elem_id: u64,
    suffix: &str,
    name: &str,
    values: Vec<Option<AttributeValue>>,
) {
    let target =
        AttributeTarget::ProductDefinition(ids::inplace_definition_id(DocKey::Main, elem_id));
    let mut attr = SourceAttribute::new(
        ids::attribute_id(DocKey::Main, elem_id, suffix),
        InstanceTarget::new(target),
        name.to_owned(),
    );
    attr.values = values;
    ir.model.attributes.push(attr);
}

fn push_type_attr(
    ir: &mut CadIr,
    type_id: u64,
    suffix: &str,
    name: &str,
    values: Vec<Option<AttributeValue>>,
) {
    let target =
        AttributeTarget::ProductDefinition(ids::family_type_definition_id(DocKey::Main, type_id));
    let mut attr = SourceAttribute::new(
        ids::attribute_id(DocKey::Main, type_id, suffix),
        InstanceTarget::new(target),
        name.to_owned(),
    );
    attr.values = values;
    ir.model.attributes.push(attr);
}
