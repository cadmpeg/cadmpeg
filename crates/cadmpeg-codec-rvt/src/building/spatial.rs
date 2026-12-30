// SPDX-License-Identifier: Apache-2.0
//! Spatial elements (`RoomElem`: rooms, areas, MEP spaces), plan topologies
//! (`LevelRoomPlan`), and HVAC/generic zones (`ZoneElement`, `GenericZone`).
//!
//! Spatial element shapes remain separate from building solid geometry.

use std::collections::HashMap;

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{
    elem_id_u64, extract_inline_params, field_elem_id, field_finite_f64, field_nonempty_str,
    BuildingModel,
};

const CAT_ROOMS: i64 = -2_000_160;
const CAT_AREAS: i64 = -2_003_200;
const CAT_MEP_SPACES: i64 = -2_003_600;

const PARAM_ROOM_NAME: i64 = -1_006_900;
const PARAM_ROOM_NUMBER: i64 = -1_006_901;
const PARAM_ZONE_NAME: i64 = -1_114_300;

/// Kind of a `RoomElem` spatial object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpatialKind {
    Room,
    Area,
    Space,
}

impl SpatialKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Area => "area",
            Self::Space => "space",
        }
    }
}

/// One room, area, or MEP space (`RoomElem`).
#[derive(Debug, Clone)]
pub(crate) struct RoomRecord {
    pub(crate) id: u64,
    pub(crate) kind: SpatialKind,
    pub(crate) number: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) level_id: Option<u64>,
    pub(crate) upper_level_id: Option<u64>,
    pub(crate) height_ft: Option<f64>,
    pub(crate) zone_id: Option<u64>,
    pub(crate) circuit_id: Option<i64>,
    pub(crate) is_plenum: Option<bool>,
    pub(crate) is_occupiable: Option<bool>,
    pub(crate) bounded_by_link: bool,
    pub(crate) bounding_elem_ids: Vec<u64>,
}

/// One closed circuit stored inside `LevelRoomPlan.m_planTopology`.
#[derive(Debug, Clone)]
pub(crate) struct PlanCircuitData {
    pub(crate) circuit_id: i64,
    pub(crate) area_sqft: f64,
    pub(crate) boundary_loops_ft: Vec<Vec<[f64; 2]>>,
}

/// Plan topology circuits belonging to a level (`LevelRoomPlan`).
#[derive(Debug, Clone)]
pub(crate) struct RoomPlanRecord {
    pub(crate) level_id: Option<u64>,
    pub(crate) circuits: Vec<PlanCircuitData>,
}

/// HVAC or generic zone (`ZoneElement`, `GenericZone`).
#[derive(Debug, Clone)]
pub(crate) struct ZoneRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) is_default: bool,
    pub(crate) space_ids: Vec<u64>,
}

pub(crate) fn handle_room_elem(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let area_scheme_id = field_elem_id(root, "m_areaSchemeId");
    let kind = match elem.category_id {
        Some(CAT_AREAS) => SpatialKind::Area,
        Some(CAT_MEP_SPACES) => SpatialKind::Space,
        Some(CAT_ROOMS) => SpatialKind::Room,
        _ if area_scheme_id.is_some() => SpatialKind::Area,
        _ => SpatialKind::Room,
    };

    let mut bounded_by_link = false;
    let mut bounding_elem_ids = Vec::new();
    if let Some(items) = root
        .field("m_volumeBoundingElems")
        .and_then(FieldValue::as_array)
    {
        for item in items {
            let Some(obj) = item.as_obj() else { continue };
            if let Some(link_ref) = obj.get("m_linkRef").and_then(FieldValue::as_elem_id) {
                if link_ref > 0 {
                    bounded_by_link = true;
                }
            }
            if let Some(bid) = obj.get("m_elemId").and_then(elem_id_u64) {
                if !bounding_elem_ids.contains(&bid) {
                    bounding_elem_ids.push(bid);
                }
            }
        }
    }

    let circuit_id = root
        .field("m_cachedCircuitId")
        .and_then(FieldValue::as_elem_id)
        .filter(|&cid| cid >= 0);

    building.rooms.insert(
        elem.id,
        RoomRecord {
            id: elem.id,
            kind,
            number: params.strings.get(&PARAM_ROOM_NUMBER).cloned(),
            name: params.strings.get(&PARAM_ROOM_NAME).cloned(),
            level_id: field_elem_id(root, "m_levelId").or(elem.level_id),
            upper_level_id: field_elem_id(root, "m_upperLevelId"),
            height_ft: field_finite_f64(root, "m_height"),
            zone_id: field_elem_id(root, "m_zoneElementId"),
            circuit_id,
            is_plenum: root.field("m_bPlenum").and_then(FieldValue::as_bool),
            is_occupiable: root.field("m_bOccupiable").and_then(FieldValue::as_bool),
            bounded_by_link,
            bounding_elem_ids,
        },
    );
}

pub(crate) fn handle_level_room_plan(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some((_, topo)) = graph.objects_of_class("PlanTopology").next() else {
        return;
    };
    let level_id = field_elem_id(topo, "m_levelId").or(elem.level_id);
    let mut segments: HashMap<(i64, i64, i64, i64), Vec<[f64; 2]>> = HashMap::new();
    if let Some(raw_segs) = topo.field("m_segments").and_then(FieldValue::as_array) {
        for item in raw_segs {
            let Some(so) = item.as_obj() else { continue };
            let Some(key) = so.get("m_key").and_then(parse_plan_segment_key) else {
                continue;
            };
            let Some(pts) = so
                .get("m_info")
                .and_then(FieldValue::as_obj)
                .and_then(|info| info.array_field("m_points"))
            else {
                continue;
            };
            let coords: Vec<[f64; 2]> = pts.iter().filter_map(read_plan_point2).collect();
            if coords.len() >= 2 {
                segments.insert(key, coords);
            }
        }
    }

    let mut circuits = Vec::new();
    if let Some(raw_circuits) = topo.field("m_circuits").and_then(FieldValue::as_array) {
        for item in raw_circuits {
            let Some(co) = item.as_obj() else { continue };
            let Some(circuit_id) = co.elem_id("m_id") else {
                continue;
            };
            let Some(area_sqft) = co.f64_field("m_area") else {
                continue;
            };
            if !area_sqft.is_finite() {
                continue;
            }
            let boundary_loops_ft = if area_sqft > 0.0 {
                extract_circuit_loops(co, &segments)
            } else {
                Vec::new()
            };
            circuits.push(PlanCircuitData {
                circuit_id,
                area_sqft,
                boundary_loops_ft,
            });
        }
    }
    building
        .room_plans
        .insert(elem.id, RoomPlanRecord { level_id, circuits });
}

const SAME_PLAN_POINT_FT: f64 = 1.0e-7;

fn parse_plan_segment_key(val: &FieldValue) -> Option<(i64, i64, i64, i64)> {
    let key = val.as_obj()?;
    let item = key.get("m_item")?.as_obj()?;
    let host_id = item.elem_id("m_linkInstOrHostId")?;
    let link_ref = item.elem_id("m_linkRef").unwrap_or(-1);
    let major = key.i64_field("m_majorIndex").unwrap_or(0);
    let sub = key.i64_field("m_subIndex")?;
    Some((host_id, link_ref, major, sub))
}

fn read_plan_point2(val: &FieldValue) -> Option<[f64; 2]> {
    let arr = val.as_array()?;
    if arr.len() != 2 {
        return None;
    }
    let x = arr[0].as_f64()?;
    let y = arr[1].as_f64()?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn same_plan_point(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= SAME_PLAN_POINT_FT && (a[1] - b[1]).abs() <= SAME_PLAN_POINT_FT
}

fn extract_circuit_loops(
    circuit: &crate::value::ObjData,
    segments: &HashMap<(i64, i64, i64, i64), Vec<[f64; 2]>>,
) -> Vec<Vec<[f64; 2]>> {
    let Some(sides) = circuit.array_field("m_sides") else {
        return Vec::new();
    };
    let mut loops = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    for side in sides {
        let Some((host, link, major, sub)) = parse_plan_segment_key(side) else {
            return Vec::new();
        };
        let (pts, reversed) = if let Some(p) = segments.get(&(host, link, major, sub)) {
            (p, false)
        } else if sub < 0 {
            let Some(flipped) = sub.checked_add(1).and_then(i64::checked_neg) else {
                return Vec::new();
            };
            let Some(p) = segments.get(&(host, link, major, flipped)) else {
                return Vec::new();
            };
            (p, true)
        } else {
            return Vec::new();
        };
        let iter_fwd = pts.iter().copied();
        let iter_rev = pts.iter().rev().copied();
        let append = |cur: &mut Vec<[f64; 2]>, pt: [f64; 2]| {
            if !cur.last().is_some_and(|&prev| same_plan_point(prev, pt)) {
                cur.push(pt);
            }
        };
        if reversed {
            for pt in iter_rev {
                append(&mut current, pt);
            }
        } else {
            for pt in iter_fwd {
                append(&mut current, pt);
            }
        }
        if current.len() >= 3 && same_plan_point(current[0], current[current.len() - 1]) {
            current.pop();
            if current.len() >= 3 {
                loops.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }
    if current.len() >= 3 {
        loops.push(current);
    }
    loops
}

pub(crate) fn handle_zone_element(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let params = extract_inline_params(graph);
    let space_ids = root
        .field("m_spaceIds")
        .and_then(FieldValue::as_array)
        .map(|items| items.iter().filter_map(elem_id_u64).collect())
        .unwrap_or_default();
    building.zones.insert(
        elem.id,
        ZoneRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            name: params.strings.get(&PARAM_ZONE_NAME).cloned(),
            is_default: root
                .field("m_bDefault")
                .and_then(FieldValue::as_bool)
                .unwrap_or(false),
            space_ids,
        },
    );
}

pub(crate) fn handle_generic_zone(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.zones.insert(
        elem.id,
        ZoneRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            name: field_nonempty_str(root, "m_strName"),
            is_default: false,
            space_ids: Vec::new(),
        },
    );
}
