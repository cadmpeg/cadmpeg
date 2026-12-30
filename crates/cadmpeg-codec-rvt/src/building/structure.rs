// SPDX-License-Identifier: Apache-2.0
//! Structural beam systems (`JoistSystem`), trusses (`TrussElement`),
//! reinforcing bars (`Rebar`, `RebarInSystem`, `RebarSystem`), and curtain wall
//! grid lines (`CurtainGridLine`).

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{elem_id_u64, field_elem_id, field_finite_f64, BuildingModel};

/// Structural beam system (`JoistSystem`) or truss (`TrussElement`).
#[derive(Debug, Clone)]
pub(crate) struct FramingSystemRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) type_id: Option<u64>,
    pub(crate) ref_level_id: Option<u64>,
    pub(crate) member_ids: Vec<u64>,
    pub(crate) spacing_ft: Option<f64>,
    pub(crate) elevation_ft: Option<f64>,
}

/// Reinforcing bar set (`Rebar`, `RebarInSystem`) or area system
/// (`RebarSystem`).
#[derive(Debug, Clone)]
pub(crate) struct RebarRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) host_id: Option<u64>,
    pub(crate) type_id: Option<u64>,
    pub(crate) shape_id: Option<u64>,
    pub(crate) system_id: Option<u64>,
    pub(crate) bar_length_ft: Option<f64>,
    pub(crate) bar_positions: Option<i64>,
}

/// Curtain grid line (`CurtainGridLine`).
#[derive(Debug, Clone)]
pub(crate) struct CurtainGridLineRecord {
    pub(crate) id: u64,
    pub(crate) host_wall_id: Option<u64>,
    pub(crate) is_const_v: Option<bool>,
}

pub(crate) fn handle_joist_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut member_ids = Vec::new();
    if let Some(held) = root.field("m_heldBeams").and_then(FieldValue::as_array) {
        for entry in held {
            if let Some(bid) = entry
                .as_obj()
                .and_then(|o| o.get("m_existingBeamId"))
                .and_then(elem_id_u64)
            {
                member_ids.push(bid);
            }
        }
    }
    building.framing_systems.insert(
        elem.id,
        FramingSystemRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_symbolId").or(elem.type_id),
            ref_level_id: field_elem_id(root, "m_assocLevelId").or(elem.level_id),
            member_ids,
            spacing_ft: field_finite_f64(root, "m_spacing"),
            elevation_ft: field_finite_f64(root, "m_elevation"),
        },
    );
}

pub(crate) fn handle_truss(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut member_ids = Vec::new();
    if let Some(held) = root.field("m_heldElems").and_then(FieldValue::as_array) {
        for entry in held {
            if let Some(mid) = entry
                .as_obj()
                .and_then(|o| o.get("m_elemId"))
                .and_then(elem_id_u64)
            {
                member_ids.push(mid);
            }
        }
    }
    let ref_level_id = graph
        .objects_of_class("TrussCurveDriver")
        .find_map(|(_, obj)| field_elem_id(obj, "m_refLevelId"))
        .or_else(|| field_elem_id(root, "m_assocLevelId"))
        .or(elem.level_id);
    building.framing_systems.insert(
        elem.id,
        FramingSystemRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: elem.type_id,
            ref_level_id,
            member_ids,
            spacing_ft: None,
            elevation_ft: field_finite_f64(root, "m_bearingOffset"),
        },
    );
}

pub(crate) fn handle_rebar(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let inst_obj = graph
        .objects_of_class("RebarInstance")
        .chain(graph.objects_of_class("RebarInstFreeForm"))
        .map(|(_, obj)| obj)
        .next();
    let inline_inst = root.field("m_instance").and_then(FieldValue::as_obj);
    let type_id = inst_obj
        .and_then(|o| field_elem_id(o, "m_barTypeId"))
        .or_else(|| inline_inst.and_then(|o| o.get("m_barTypeId").and_then(elem_id_u64)));
    let shape_id = inst_obj
        .and_then(|o| field_elem_id(o, "m_shapeId"))
        .or_else(|| inline_inst.and_then(|o| o.get("m_shapeId").and_then(elem_id_u64)));
    let bar_length_ft = inst_obj
        .and_then(|o| field_finite_f64(o, "m_barLength"))
        .or_else(|| inline_inst.and_then(|o| o.f64_field("m_barLength").filter(|v| v.is_finite())));
    let bar_positions = inst_obj
        .and_then(|o| {
            o.field("m_numberOfBarPositions")
                .and_then(FieldValue::as_i64)
        })
        .or_else(|| inline_inst.and_then(|o| o.i64_field("m_numberOfBarPositions")));

    building.rebars.insert(
        elem.id,
        RebarRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            host_id: field_elem_id(root, "m_hostId"),
            type_id,
            shape_id,
            system_id: None,
            bar_length_ft,
            bar_positions,
        },
    );
}

pub(crate) fn handle_rebar_in_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.rebars.insert(
        elem.id,
        RebarRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            host_id: None,
            type_id: None,
            shape_id: None,
            system_id: field_elem_id(root, "m_systemId"),
            bar_length_ft: None,
            bar_positions: None,
        },
    );
}

pub(crate) fn handle_rebar_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.rebars.insert(
        elem.id,
        RebarRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            host_id: field_elem_id(root, "m_hostId"),
            type_id: field_elem_id(root, "m_symbolId").or(elem.type_id),
            shape_id: None,
            system_id: None,
            bar_length_ft: None,
            bar_positions: None,
        },
    );
}

pub(crate) fn handle_curtain_grid_line(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    building.curtain_grids.insert(
        elem.id,
        CurtainGridLineRecord {
            id: elem.id,
            host_wall_id: field_elem_id(root, "m_hostId"),
            is_const_v: root.field("m_isConstV").and_then(FieldValue::as_bool),
        },
    );
}
