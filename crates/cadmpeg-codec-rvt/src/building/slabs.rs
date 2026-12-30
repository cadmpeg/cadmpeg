// SPDX-License-Identifier: Apache-2.0
//! Floors, ceilings, footprint and extrusion roofs, building pads, toposolids,
//! and pre-2024 topography site surfaces.

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{
    extract_inline_params, field_elem_id, field_finite_f64, has_saved_geometry, BuildingModel,
};

const PARAM_ROOF_RAFTER_CUT: i64 = -1_001_710;
const PARAM_ROOF_FASCIA_DEPTH: i64 = -1_001_711;
const PARAM_ROOF_MAX_RIDGE_HEIGHT: i64 = -1_001_705;
const PARAM_CEILING_HEIGHT_OFFSET: i64 = -1_002_300;
const PARAM_PAD_HEIGHT_OFFSET: i64 = -1_012_502;
const PARAM_SURFACE_MATERIAL: i64 = -1_002_107;

/// Floor, ceiling, footprint roof, extrusion roof, building pad, toposolid, or
/// pre-2024 site surface.
#[derive(Debug, Clone)]
pub(crate) struct SlabRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) type_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) height_offset_ft: Option<f64>,
    pub(crate) sketch_id: Option<u64>,
    pub(crate) slope_arrow_count: usize,
    pub(crate) rafter_cut: Option<i64>,
    pub(crate) fascia_depth_ft: Option<f64>,
    pub(crate) max_ridge_height_ft: Option<f64>,
    pub(crate) extrusion_depth_range_ft: Option<[f64; 2]>,
    pub(crate) cut_surface_id: Option<u64>,
    pub(crate) created_surface_id: Option<u64>,
    pub(crate) host_topo_id: Option<u64>,
    pub(crate) site_kind: Option<&'static str>,
    pub(crate) material_id: Option<u64>,
    pub(crate) has_saved_geom: bool,
}

fn empty_slab(elem: &ElementSummary, graph: &ObjectGraph) -> SlabRecord {
    SlabRecord {
        id: elem.id,
        class_name: elem.class_name.clone(),
        type_id: elem.type_id,
        level_id: elem.level_id,
        height_offset_ft: None,
        sketch_id: None,
        slope_arrow_count: 0,
        rafter_cut: None,
        fascia_depth_ft: None,
        max_ridge_height_ft: None,
        extrusion_depth_range_ft: None,
        cut_surface_id: None,
        created_surface_id: None,
        host_topo_id: None,
        site_kind: None,
        material_id: None,
        has_saved_geom: has_saved_geometry(graph),
    }
}

pub(crate) fn handle_floor(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut rec = empty_slab(elem, graph);
    rec.type_id = field_elem_id(root, "m_floorAttributesId").or(elem.type_id);
    rec.level_id = field_elem_id(root, "m_assocLevelId").or(elem.level_id);
    building.slabs.insert(elem.id, rec);
}

pub(crate) fn handle_ceiling(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let mut rec = empty_slab(elem, graph);
    rec.type_id = field_elem_id(root, "m_ceilingAttributesId").or(elem.type_id);
    rec.level_id = field_elem_id(root, "m_assocLevelId").or(elem.level_id);
    rec.height_offset_ft = params.doubles.get(&PARAM_CEILING_HEIGHT_OFFSET).copied();
    building.slabs.insert(elem.id, rec);
}

pub(crate) fn handle_profile_roof(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let mut rec = empty_slab(elem, graph);
    rec.type_id = field_elem_id(root, "m_roofAttributesId").or(elem.type_id);
    rec.level_id = field_elem_id(root, "m_assocLevelId").or(elem.level_id);
    rec.sketch_id = field_elem_id(root, "m_sketchId");
    rec.rafter_cut = params.ints.get(&PARAM_ROOF_RAFTER_CUT).copied();
    rec.fascia_depth_ft = params.doubles.get(&PARAM_ROOF_FASCIA_DEPTH).copied();
    rec.max_ridge_height_ft = params.doubles.get(&PARAM_ROOF_MAX_RIDGE_HEIGHT).copied();
    rec.slope_arrow_count = graph.objects_of_class("SlopeCurveData").count();
    building.slabs.insert(elem.id, rec);
}

pub(crate) fn handle_extrusion_roof(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let mut rec = empty_slab(elem, graph);
    rec.type_id = field_elem_id(root, "m_roofAttributesId").or(elem.type_id);
    rec.level_id = field_elem_id(root, "m_baseLevelId")
        .or_else(|| field_elem_id(root, "m_assocLevelId"))
        .or(elem.level_id);
    rec.height_offset_ft = field_finite_f64(root, "m_baseOffset");
    rec.sketch_id = field_elem_id(root, "m_cutSketchId");
    rec.rafter_cut = params.ints.get(&PARAM_ROOF_RAFTER_CUT).copied();
    rec.fascia_depth_ft = params.doubles.get(&PARAM_ROOF_FASCIA_DEPTH).copied();
    if let Some(range) = root
        .field("m_extrusionDepth")
        .and_then(FieldValue::as_array)
    {
        if range.len() == 2 {
            if let (Some(a), Some(b)) = (range[0].as_f64(), range[1].as_f64()) {
                if a.is_finite() && b.is_finite() {
                    rec.extrusion_depth_range_ft = Some([a, b]);
                }
            }
        }
    }
    building.slabs.insert(elem.id, rec);
}

pub(crate) fn handle_building_pad(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let mut rec = empty_slab(elem, graph);
    rec.type_id = field_elem_id(root, "m_buildingPadTypeId").or(elem.type_id);
    rec.level_id = field_elem_id(root, "m_assocLevelId").or(elem.level_id);
    rec.height_offset_ft = params.doubles.get(&PARAM_PAD_HEIGHT_OFFSET).copied();
    rec.cut_surface_id = field_elem_id(root, "m_cutSurfaceId");
    rec.created_surface_id = field_elem_id(root, "m_createdSurfaceId");
    building.slabs.insert(elem.id, rec);
}

pub(crate) fn handle_toposolid(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut rec = empty_slab(elem, graph);
    rec.type_id = field_elem_id(root, "m_TypeId").or(elem.type_id);
    rec.level_id = field_elem_id(root, "m_assocLevelId").or(elem.level_id);
    rec.host_topo_id = field_elem_id(root, "m_hostTopoId");
    rec.site_kind = Some(if rec.host_topo_id.is_some() {
        "subdivision"
    } else {
        "toposolid"
    });
    building.slabs.insert(elem.id, rec);
}

pub(crate) fn handle_site_surface(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let mut rec = empty_slab(elem, graph);
    let is_subregion = root
        .field("m_isSiteArea")
        .and_then(FieldValue::as_bool)
        .unwrap_or(false);
    let constraining = field_elem_id(root, "m_constrainingSurfaceId");
    rec.site_kind = Some(if is_subregion {
        "subregion"
    } else if constraining.is_some() {
        "under_pad"
    } else {
        "ground"
    });
    rec.host_topo_id = field_elem_id(root, "m_hostId").or(constraining);
    rec.material_id = params.elem_ids.get(&PARAM_SURFACE_MATERIAL).copied();
    building.slabs.insert(elem.id, rec);
}
