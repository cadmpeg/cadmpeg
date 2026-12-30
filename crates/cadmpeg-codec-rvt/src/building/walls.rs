// SPDX-License-Identifier: Apache-2.0
//! Walls (`SWall`, `ArcWall`, `FaceWall`), sweeps (`WallSweep`, `SweepHost`),
//! continuous footings (`ContFooting`), and wall/sketch openings
//! (`SWallRectOpening`, `Opening`).

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{
    elem_id_u64, extract_inline_params, field_elem_id, field_finite_f64, field_point3_ft,
    has_saved_geometry, read_garc, read_gline, Arc3Ft, BuildingModel, Line3Ft,
};

// Built-in wall parameter identifiers.
const PARAM_WALL_USER_HEIGHT: i64 = -1_001_105;
const PARAM_WALL_BASE_OFFSET: i64 = -1_001_108;
const PARAM_WALL_TOP_OFFSET: i64 = -1_001_109;
const PARAM_WALL_TOP_EXT: i64 = -1_012_828;
const PARAM_WALL_BASE_EXT: i64 = -1_012_829;
const PARAM_WALL_UNCONNECTED_HEIGHT: i64 = -1_001_101;

/// One wall end join partner from `VWallDriver.m_controlJoinsSet`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WallJoin {
    pub(crate) partner_id: u64,
    /// `0` = start, `1` = end, `2`/`3` = middle (T-join).
    pub(crate) joined_end: i64,
}

/// One cut step recorded on a wall (`WallCutoutGStep`, `WallEmbedWallGStep`,
/// `WallRectOpeningGStep`, `WallShadowCutoutGStep`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WallCutStep {
    pub(crate) kind: String,
    pub(crate) cutter_id: u64,
    pub(crate) cuts_something: Option<bool>,
}

/// `SWall`, `ArcWall`, or `FaceWall`.
#[derive(Debug, Clone)]
pub(crate) struct WallRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) type_id: Option<u64>,
    pub(crate) base_level_id: Option<u64>,
    pub(crate) top_level_id: Option<u64>,
    pub(crate) base_offset_ft: Option<f64>,
    pub(crate) top_offset_ft: Option<f64>,
    pub(crate) base_extension_ft: Option<f64>,
    pub(crate) top_extension_ft: Option<f64>,
    pub(crate) height_ft: Option<f64>,
    pub(crate) location_line: Option<Line3Ft>,
    pub(crate) location_arc: Option<Arc3Ft>,
    pub(crate) location_line_mode: Option<i64>,
    pub(crate) is_flipped: Option<bool>,
    pub(crate) is_structural: Option<bool>,
    pub(crate) structural_usage: Option<i64>,
    pub(crate) cross_section: Option<i64>,
    pub(crate) has_edited_profile: bool,
    pub(crate) joins: Vec<WallJoin>,
    pub(crate) cut_steps: Vec<WallCutStep>,
    pub(crate) has_saved_geom: bool,
    pub(crate) is_curtain_panel_wall: bool,
    pub(crate) footing_id: Option<u64>,
}

/// `WallSweep`, `SweepHost` (slab edge, gutter, fascia), or `ContFooting`.
#[derive(Debug, Clone)]
pub(crate) struct SweepRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) type_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) host_wall_id: Option<u64>,
    pub(crate) wall_width_ft: Option<f64>,
    pub(crate) has_saved_geom: bool,
}

/// `SWallRectOpening` or `Opening`.
#[derive(Debug, Clone)]
pub(crate) struct OpeningRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) host_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) corner_a_ft: Option<[f64; 3]>,
    pub(crate) corner_b_ft: Option<[f64; 3]>,
    pub(crate) lower_left_2d_ft: Option<[f64; 2]>,
    pub(crate) upper_right_2d_ft: Option<[f64; 2]>,
}

pub(crate) fn handle_wall(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let height_ft = params
        .doubles
        .get(&PARAM_WALL_USER_HEIGHT)
        .or_else(|| params.doubles.get(&PARAM_WALL_UNCONNECTED_HEIGHT))
        .copied()
        .filter(|&h| h > 0.0);

    let (location_line, location_arc, joins) = extract_wall_driver(elem.id, graph);
    let cut_steps = extract_cut_steps(graph);
    let has_edited_profile = graph
        .objects
        .iter()
        .any(|obj| obj.class_name.as_ref() == "ExtrusionGStep");
    let is_curtain_panel_wall = graph
        .objects
        .iter()
        .any(|obj| obj.class_name.as_ref() == "HostPanelInfo");

    let record = WallRecord {
        id: elem.id,
        class_name: elem.class_name.clone(),
        type_id: field_elem_id(root, "m_WallAttributesId").or(elem.type_id),
        base_level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
        top_level_id: field_elem_id(root, "m_upToLevelId"),
        base_offset_ft: params.doubles.get(&PARAM_WALL_BASE_OFFSET).copied(),
        top_offset_ft: params.doubles.get(&PARAM_WALL_TOP_OFFSET).copied(),
        base_extension_ft: params.doubles.get(&PARAM_WALL_BASE_EXT).copied(),
        top_extension_ft: params.doubles.get(&PARAM_WALL_TOP_EXT).copied(),
        height_ft,
        location_line,
        location_arc,
        location_line_mode: root.field("m_wallKeyRef").and_then(FieldValue::as_i64),
        is_flipped: root.field("m_isFlipped").and_then(FieldValue::as_bool),
        is_structural: root
            .field("m_isStructuralSignificant")
            .and_then(FieldValue::as_bool),
        structural_usage: root
            .field("m_wallStructuralUsage")
            .and_then(FieldValue::as_i64),
        cross_section: root
            .field("m_wallCrossSection")
            .and_then(FieldValue::as_i64),
        has_edited_profile,
        joins,
        cut_steps,
        has_saved_geom: has_saved_geometry(graph),
        is_curtain_panel_wall,
        footing_id: field_elem_id(root, "m_contFootingId"),
    };
    building.walls.insert(elem.id, record);
}

pub(crate) fn handle_face_wall(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let record = WallRecord {
        id: elem.id,
        class_name: elem.class_name.clone(),
        type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
        base_level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
        top_level_id: None,
        base_offset_ft: None,
        top_offset_ft: None,
        base_extension_ft: None,
        top_extension_ft: None,
        height_ft: None,
        location_line: None,
        location_arc: None,
        location_line_mode: root.field("m_wallKeyRef").and_then(FieldValue::as_i64),
        is_flipped: root.field("m_buildOutward").and_then(FieldValue::as_bool),
        is_structural: None,
        structural_usage: None,
        cross_section: None,
        has_edited_profile: false,
        joins: Vec::new(),
        cut_steps: extract_cut_steps(graph),
        has_saved_geom: has_saved_geometry(graph),
        is_curtain_panel_wall: false,
        footing_id: None,
    };
    building.walls.insert(elem.id, record);
}

fn extract_wall_driver(
    self_id: u64,
    graph: &ObjectGraph,
) -> (Option<Line3Ft>, Option<Arc3Ft>, Vec<WallJoin>) {
    let Some((drv_idx, drv)) = graph.objects_of_class("VWallDriver").next() else {
        return (None, None, Vec::new());
    };
    let mut line = None;
    let mut arc = None;
    if let Some((_, crv)) = graph.follow_field(drv_idx, "m_pCrv") {
        line = read_gline(crv);
        if line.is_none() {
            arc = read_garc(crv);
        }
    }
    let mut joins = Vec::new();
    if let Some(entries) = drv
        .field("m_controlJoinsSet")
        .and_then(FieldValue::as_array)
    {
        for entry in entries {
            let Some(join_info) = entry.get("m_JoinInfo").and_then(FieldValue::as_obj) else {
                continue;
            };
            let Some(info_list) = join_info.array_field("m_info") else {
                continue;
            };
            for item in info_list {
                let Some(io) = item.as_obj() else { continue };
                let Some(pid) = io.get("m_elemId").and_then(elem_id_u64) else {
                    continue;
                };
                if pid == self_id {
                    continue;
                }
                let joined_end = io.i64_field("m_joinedEnd").unwrap_or(-1);
                joins.push(WallJoin {
                    partner_id: pid,
                    joined_end,
                });
            }
        }
    }
    (line, arc, joins)
}

fn extract_cut_steps(graph: &ObjectGraph) -> Vec<WallCutStep> {
    let mut steps = Vec::new();
    for obj in &graph.objects {
        let kind = match obj.class_name.as_ref() {
            "WallCutoutGStep" => "cutout",
            "WallEmbedWallGStep" => "embed",
            "WallRectOpeningGStep" => "rect_opening",
            "WallShadowCutoutGStep" => "shadow_cutout",
            _ => continue,
        };
        let Some(cutter_id) = field_elem_id(obj, "m_instId") else {
            continue;
        };
        let cuts_something = obj
            .field("m_bCutSomething")
            .and_then(|v| v.as_bool().or_else(|| v.as_i64().map(|n| n != 0)));
        steps.push(WallCutStep {
            kind: kind.to_owned(),
            cutter_id,
            cuts_something,
        });
    }
    steps
}

pub(crate) fn handle_wall_sweep(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.sweeps.insert(
        elem.id,
        SweepRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            host_wall_id: None,
            wall_width_ft: None,
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_sweep_host(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.sweeps.insert(
        elem.id,
        SweepRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            host_wall_id: None,
            wall_width_ft: None,
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_cont_footing(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.sweeps.insert(
        elem.id,
        SweepRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_typeId").or(elem.type_id),
            level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            host_wall_id: field_elem_id(root, "m_wallId")
                .or_else(|| field_elem_id(root, "m_mainWallId")),
            wall_width_ft: field_finite_f64(root, "m_wallWidth"),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_rect_opening(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut corner_a_ft = None;
    let mut corner_b_ft = None;
    let mut lower_left_2d_ft = None;
    let mut upper_right_2d_ft = None;
    if let Some((_, rod)) = graph.objects_of_class("RectOpeningData").next() {
        if let Some(pts) = rod.field("m_aPoint").and_then(FieldValue::as_array) {
            if pts.len() >= 2 {
                corner_a_ft = pts[0].as_point3_ft();
                corner_b_ft = pts[1].as_point3_ft();
            }
        }
        lower_left_2d_ft = read_point2(rod.field("m_lowerLeftCorner"));
        upper_right_2d_ft = read_point2(rod.field("m_upperRightCorner"));
    }
    building.openings.insert(
        elem.id,
        OpeningRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            host_id: field_elem_id(root, "m_hostId"),
            level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            corner_a_ft,
            corner_b_ft,
            lower_left_2d_ft,
            upper_right_2d_ft,
        },
    );
}

pub(crate) fn handle_opening(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let corner_a_ft = field_point3_ft(root, "m_origin");
    building.openings.insert(
        elem.id,
        OpeningRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            host_id: field_elem_id(root, "m_hostId"),
            level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            corner_a_ft,
            corner_b_ft: None,
            lower_left_2d_ft: None,
            upper_right_2d_ft: None,
        },
    );
}

fn read_point2(value: Option<&FieldValue>) -> Option<[f64; 2]> {
    let val = value?;
    if let Some(arr) = val.as_array() {
        if arr.len() == 2 {
            let x = arr[0].as_f64()?;
            let y = arr[1].as_f64()?;
            return (x.is_finite() && y.is_finite()).then_some([x, y]);
        }
    }
    if let Some(obj) = val.as_obj() {
        let x = obj.f64_field("m_u").or_else(|| obj.f64_field("m_x"))?;
        let y = obj.f64_field("m_v").or_else(|| obj.f64_field("m_y"))?;
        return (x.is_finite() && y.is_finite()).then_some([x, y]);
    }
    None
}
