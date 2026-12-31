// SPDX-License-Identifier: Apache-2.0
//! Stairs (`StairsElement`, sketched `Stairs`), multistory groups
//! (`MultistoryStairs`), stair components (`StairsRun`, `StairsLanding`,
//! `StairsSupport`), railings (`BaseRailing`), and ramps (`Ramp`).

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{elem_id_u64, field_elem_id, field_finite_f64, has_saved_geometry, BuildingModel};

/// Component stair (`StairsElement`) or legacy sketched stair (`Stairs`).
#[derive(Debug, Clone)]
pub(crate) struct StairRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) type_id: Option<u64>,
    pub(crate) base_level_id: Option<u64>,
    pub(crate) top_level_id: Option<u64>,
    pub(crate) riser_height_ft: Option<f64>,
    pub(crate) tread_depth_ft: Option<f64>,
    pub(crate) riser_count: Option<i64>,
    pub(crate) stair_height_ft: Option<f64>,
    pub(crate) repeat_level_ids: Vec<u64>,
}

/// Multistory stair group (`MultistoryStairs`).
#[derive(Debug, Clone)]
pub(crate) struct MultistoryStairRecord {
    pub(crate) id: u64,
    pub(crate) type_id: Option<u64>,
    pub(crate) standard_stair_id: Option<u64>,
    pub(crate) ref_level_id: Option<u64>,
    pub(crate) excluded_base_level_ids: Vec<u64>,
}

/// Individual stair flight/run (`StairsRun`).
#[derive(Debug, Clone)]
pub(crate) struct StairRunRecord {
    pub(crate) id: u64,
    pub(crate) stair_id: Option<u64>,
    pub(crate) type_id: Option<u64>,
    pub(crate) width_ft: Option<f64>,
    pub(crate) bottom_elevation_ft: Option<f64>,
    pub(crate) top_elevation_ft: Option<f64>,
    pub(crate) tread_count: usize,
}

/// Individual stair landing (`StairsLanding`).
#[derive(Debug, Clone)]
pub(crate) struct StairLandingRecord {
    pub(crate) id: u64,
    pub(crate) stair_id: Option<u64>,
    pub(crate) type_id: Option<u64>,
    pub(crate) base_elevation_ft: Option<f64>,
}

/// Individual stair support/stringer (`StairsSupport`).
#[derive(Debug, Clone)]
pub(crate) struct StairSupportRecord {
    pub(crate) id: u64,
    pub(crate) stair_id: Option<u64>,
    pub(crate) type_id: Option<u64>,
}

/// Railing (`BaseRailing`).
#[derive(Debug, Clone)]
pub(crate) struct RailingRecord {
    pub(crate) id: u64,
    pub(crate) type_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) stair_id: Option<u64>,
    pub(crate) stair_component_id: Option<u64>,
}

/// Ramp (`Ramp`).
#[derive(Debug, Clone)]
pub(crate) struct RampRecord {
    pub(crate) id: u64,
    pub(crate) type_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) has_saved_geom: bool,
}

pub(crate) fn handle_stairs_element(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut repeat_level_ids = Vec::new();
    for (_, cell) in graph.objects_of_class("MultistoryStairsDataCell") {
        if let Some(entries) = cell
            .field("m_levelIdIndexPairSet")
            .and_then(|v| v.get("m_data"))
            .and_then(FieldValue::as_array)
        {
            for entry in entries {
                if let Some(lid) = entry
                    .as_obj()
                    .and_then(|o| o.get("m_elementId"))
                    .and_then(elem_id_u64)
                {
                    if !repeat_level_ids.contains(&lid) {
                        repeat_level_ids.push(lid);
                    }
                }
            }
        }
    }
    building.stairs.insert(
        elem.id,
        StairRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            base_level_id: field_elem_id(root, "m_baseLevelId").or(elem.level_id),
            top_level_id: field_elem_id(root, "m_topLevelId"),
            riser_height_ft: field_finite_f64(root, "m_actualRiserHeight"),
            tread_depth_ft: field_finite_f64(root, "m_actualTreadDepth"),
            riser_count: root
                .field("m_actualNumberOfRisers")
                .and_then(FieldValue::as_i64),
            stair_height_ft: field_finite_f64(root, "m_stairsHeight"),
            repeat_level_ids,
        },
    );
}

pub(crate) fn handle_sketched_stairs(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.stairs.insert(
        elem.id,
        StairRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_stairsAttrId").or(elem.type_id),
            base_level_id: field_elem_id(root, "m_bottomId").or(elem.level_id),
            top_level_id: field_elem_id(root, "m_topId"),
            riser_height_ft: field_finite_f64(root, "m_riserHeight"),
            tread_depth_ft: field_finite_f64(root, "m_treadDepth"),
            riser_count: None,
            stair_height_ft: field_finite_f64(root, "m_savedHeight"),
            repeat_level_ids: Vec::new(),
        },
    );
}

pub(crate) fn handle_multistory_stairs(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let excluded_base_level_ids = root
        .field("m_excludedBaseLevelIds")
        .and_then(FieldValue::as_array)
        .map(|arr| arr.iter().filter_map(elem_id_u64).collect())
        .unwrap_or_default();
    building.multistory_stairs.insert(
        elem.id,
        MultistoryStairRecord {
            id: elem.id,
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            standard_stair_id: field_elem_id(root, "m_standardStairsId"),
            ref_level_id: field_elem_id(root, "m_refLevelId").or(elem.level_id),
            excluded_base_level_ids,
        },
    );
}

pub(crate) fn handle_stair_run(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let tread_count = graph.objects_of_class("StairsTreadInfo").count();
    building.stair_runs.insert(
        elem.id,
        StairRunRecord {
            id: elem.id,
            stair_id: field_elem_id(root, "m_stairsId"),
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            width_ft: field_finite_f64(root, "m_actualRunWidth"),
            bottom_elevation_ft: field_finite_f64(root, "m_bottomElevation"),
            top_elevation_ft: field_finite_f64(root, "m_topElevation"),
            tread_count,
        },
    );
}

pub(crate) fn handle_stair_landing(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.stair_landings.insert(
        elem.id,
        StairLandingRecord {
            id: elem.id,
            stair_id: field_elem_id(root, "m_stairsId"),
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            base_elevation_ft: field_finite_f64(root, "m_baseElevation"),
        },
    );
}

pub(crate) fn handle_stair_support(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let stair_id = graph
        .objects_of_class("StairsElementMembership")
        .find_map(|(_, obj)| field_elem_id(obj, "m_groupId"));
    building.stair_supports.insert(
        elem.id,
        StairSupportRecord {
            id: elem.id,
            stair_id,
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
        },
    );
}

pub(crate) fn handle_railing(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.railings.insert(
        elem.id,
        RailingRecord {
            id: elem.id,
            type_id: field_elem_id(root, "m_stairsRailingAttrId").or(elem.type_id),
            level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            stair_id: field_elem_id(root, "m_stairsId"),
            stair_component_id: field_elem_id(root, "m_stairsComponentId"),
        },
    );
}

pub(crate) fn handle_ramp(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    // Ramp inherits Stairs fields (`m_stairsAttrId`, `m_bottomId`).
    building.ramps.insert(
        elem.id,
        RampRecord {
            id: elem.id,
            type_id: field_elem_id(root, "m_stairsAttrId")
                .or_else(|| field_elem_id(root, "m_rampAttrId"))
                .or(elem.type_id),
            level_id: field_elem_id(root, "m_bottomId")
                .or_else(|| field_elem_id(root, "m_assocLevelId"))
                .or(elem.level_id),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}
