// SPDX-License-Identifier: Apache-2.0
//! MEP linear elements (pipes, ducts, flex ducts, cable trays, conduits),
//! connector topology/flow calculations, and MEP systems.

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{
    elem_id_u64, field_elem_id, field_finite_f64, field_nonempty_str, field_point3_ft,
    has_saved_geometry, read_gline, BuildingModel, Line3Ft,
};

/// One connector endpoint or tap on an MEP curve element.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MepConnectorData {
    pub(crate) index: i64,
    pub(crate) direction_code: Option<i64>,
    pub(crate) system_type_code: Option<i64>,
    pub(crate) system_id: Option<u64>,
    pub(crate) flow: Option<f64>,
    pub(crate) joined_element_ids: Vec<u64>,
}

/// Pipe, duct, flex duct, cable tray, or conduit segment.
#[derive(Debug, Clone)]
pub(crate) struct MepCurveRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) type_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) system_type_id: Option<u64>,
    pub(crate) overall_size: Option<String>,
    pub(crate) line: Option<Line3Ft>,
    pub(crate) width_or_diameter_ft: Option<f64>,
    pub(crate) height_ft: Option<f64>,
    pub(crate) outer_diameter_ft: Option<f64>,
    pub(crate) inner_diameter_ft: Option<f64>,
    pub(crate) insulation_thickness_ft: Option<f64>,
    pub(crate) normal: Option<[f64; 3]>,
    pub(crate) connectors: Vec<MepConnectorData>,
    pub(crate) has_saved_geom: bool,
}

/// HVAC, piping, or electrical system element.
#[derive(Debug, Clone)]
pub(crate) struct MepSystemRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) circuit_number: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) system_state: Option<i64>,
    pub(crate) connected_element_ids: Vec<u64>,
}

pub(crate) fn flow_direction_name(code: i64) -> &'static str {
    match code {
        0 => "bidirectional",
        1 => "in",
        2 => "out",
        _ => "unknown",
    }
}

fn read_curve_level_id(root: &crate::reader::GraphObject, elem: &ElementSummary) -> Option<u64> {
    field_elem_id(root, "m_assocLevelId")
        .or_else(|| field_elem_id(root, "m_idLevelStart"))
        .or(elem.level_id)
}

fn extract_connectors(self_id: u64, graph: &ObjectGraph) -> Vec<MepConnectorData> {
    let mut outgoing_by_src: std::collections::HashMap<usize, Vec<usize>> =
        std::collections::HashMap::new();
    for edge in &graph.edges {
        outgoing_by_src
            .entry(edge.source)
            .or_default()
            .push(edge.target);
    }
    let mut out = Vec::new();
    for (idx, conn) in graph.objects_of_class("Connector") {
        let conn_index = conn
            .field("m_nIndex")
            .and_then(FieldValue::as_i64)
            .unwrap_or(-1);
        let mut joined_element_ids = Vec::new();
        if let Some(refs) = conn.field("m_arrRefs").and_then(FieldValue::as_array) {
            for r in refs {
                let Some(ro) = r.as_obj() else { continue };
                let conn_type = ro.i64_field("m_connType").unwrap_or(-1);
                if conn_type != 1 {
                    continue;
                }
                if let Some(eid) = ro.get("m_id").and_then(elem_id_u64) {
                    if eid != self_id && !joined_element_ids.contains(&eid) {
                        joined_element_ids.push(eid);
                    }
                }
            }
        }
        let mut direction_code = None;
        let mut system_type_code = None;
        let mut system_id = None;
        let mut flow = None;
        if let Some(targets) = outgoing_by_src.get(&idx) {
            for &target in targets {
                let Some(modifier) = graph.objects.get(target) else {
                    continue;
                };
                if modifier.class_name.as_ref() == "SegmentConnectorCalculation" {
                    direction_code = modifier.field("m_eDirection").and_then(FieldValue::as_i64);
                    system_type_code = modifier.field("m_eSystemType").and_then(FieldValue::as_i64);
                    system_id = field_elem_id(modifier, "m_idSystem");
                    flow = field_finite_f64(modifier, "m_dActualFlow")
                        .or_else(|| field_finite_f64(modifier, "m_dFlow"));
                }
            }
        }
        out.push(MepConnectorData {
            index: conn_index,
            direction_code,
            system_type_code,
            system_id,
            flow,
            joined_element_ids,
        });
    }
    out
}

pub(crate) fn handle_pipe_curve(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let line = graph
        .objects_of_class("GLine")
        .find_map(|(_, o)| read_gline(o));
    let prop = graph
        .objects_of_class("PipeDomainDesignPropertyManager")
        .map(|(_, o)| o)
        .next();
    building.mep_curves.insert(
        elem.id,
        MepCurveRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_idType").or(elem.type_id),
            level_id: read_curve_level_id(root, elem),
            system_type_id: prop.and_then(|o| field_elem_id(o, "m_idSystemType")),
            overall_size: prop.and_then(|o| field_nonempty_str(o, "m_sOverallSize")),
            line,
            width_or_diameter_ft: prop.and_then(|o| field_finite_f64(o, "m_dOuterDiameter")),
            height_ft: None,
            outer_diameter_ft: prop.and_then(|o| field_finite_f64(o, "m_dOuterDiameter")),
            inner_diameter_ft: prop.and_then(|o| field_finite_f64(o, "m_dInnerDiameter")),
            insulation_thickness_ft: prop
                .and_then(|o| field_finite_f64(o, "m_dInsulationThickness")),
            normal: None,
            connectors: extract_connectors(elem.id, graph),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_duct_curve(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let line = graph
        .objects_of_class("GLine")
        .find_map(|(_, o)| read_gline(o));
    let prop = graph
        .objects_of_class("DuctDomainDesignPropertyManager")
        .map(|(_, o)| o)
        .next();
    building.mep_curves.insert(
        elem.id,
        MepCurveRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_idType").or(elem.type_id),
            level_id: read_curve_level_id(root, elem),
            system_type_id: prop.and_then(|o| field_elem_id(o, "m_idSystemType")),
            overall_size: prop.and_then(|o| field_nonempty_str(o, "m_sOverallSize")),
            line,
            width_or_diameter_ft: field_finite_f64(root, "m_dWidthOrDiameter")
                .or_else(|| prop.and_then(|o| field_finite_f64(o, "m_dFreeWidth"))),
            height_ft: field_finite_f64(root, "m_dHeight")
                .or_else(|| prop.and_then(|o| field_finite_f64(o, "m_dFreeHeight"))),
            outer_diameter_ft: None,
            inner_diameter_ft: None,
            insulation_thickness_ft: prop
                .and_then(|o| field_finite_f64(o, "m_dInsulationThickness")),
            normal: field_point3_ft(root, "m_vNormal"),
            connectors: extract_connectors(elem.id, graph),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_flex_duct_curve(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let prop = graph
        .objects_of_class("DuctDomainDesignPropertyManager")
        .map(|(_, o)| o)
        .next();
    building.mep_curves.insert(
        elem.id,
        MepCurveRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_idType").or(elem.type_id),
            level_id: read_curve_level_id(root, elem),
            system_type_id: prop.and_then(|o| field_elem_id(o, "m_idSystemType")),
            overall_size: prop.and_then(|o| field_nonempty_str(o, "m_sOverallSize")),
            line: None,
            width_or_diameter_ft: field_finite_f64(root, "m_dWidthOrDiameter"),
            height_ft: field_finite_f64(root, "m_dHeight"),
            outer_diameter_ft: None,
            inner_diameter_ft: None,
            insulation_thickness_ft: prop
                .and_then(|o| field_finite_f64(o, "m_dInsulationThickness")),
            normal: None,
            connectors: extract_connectors(elem.id, graph),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_cable_tray(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let line = graph
        .objects_of_class("GLine")
        .find_map(|(_, o)| read_gline(o));
    building.mep_curves.insert(
        elem.id,
        MepCurveRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_idType").or(elem.type_id),
            level_id: read_curve_level_id(root, elem),
            system_type_id: None,
            overall_size: field_nonempty_str(root, "m_calculatedSize"),
            line,
            width_or_diameter_ft: field_finite_f64(root, "m_dWidthOrDiameter"),
            height_ft: field_finite_f64(root, "m_dHeight"),
            outer_diameter_ft: None,
            inner_diameter_ft: None,
            insulation_thickness_ft: None,
            normal: field_point3_ft(root, "m_vNormal"),
            connectors: extract_connectors(elem.id, graph),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

pub(crate) fn handle_conduit_curve(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let line = graph
        .objects_of_class("GLine")
        .find_map(|(_, o)| read_gline(o));
    building.mep_curves.insert(
        elem.id,
        MepCurveRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            type_id: field_elem_id(root, "m_idType").or(elem.type_id),
            level_id: read_curve_level_id(root, elem),
            system_type_id: None,
            overall_size: None,
            line,
            width_or_diameter_ft: field_finite_f64(root, "m_dWidthOrDiameter"),
            height_ft: None,
            outer_diameter_ft: field_finite_f64(root, "m_dOuterDiameter"),
            inner_diameter_ft: field_finite_f64(root, "m_dInnerDiameter"),
            insulation_thickness_ft: None,
            normal: None,
            connectors: extract_connectors(elem.id, graph),
            has_saved_geom: has_saved_geometry(graph),
        },
    );
}

fn handle_system_common(elem: &ElementSummary, graph: &ObjectGraph, building: &mut BuildingModel) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut connected_element_ids = Vec::new();
    for (_, conn) in graph.objects_of_class("Connector") {
        if let Some(refs) = conn.field("m_arrRefs").and_then(FieldValue::as_array) {
            for r in refs {
                let Some(ro) = r.as_obj() else { continue };
                if let Some(eid) = ro.get("m_id").and_then(elem_id_u64) {
                    if !connected_element_ids.contains(&eid) {
                        connected_element_ids.push(eid);
                    }
                }
            }
        }
    }
    building.mep_systems.insert(
        elem.id,
        MepSystemRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            circuit_number: field_nonempty_str(root, "m_number"),
            description: field_nonempty_str(root, "m_strDescription"),
            system_state: root.field("m_systemState").and_then(FieldValue::as_i64),
            connected_element_ids,
        },
    );
}

pub(crate) fn handle_hvac_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    handle_system_common(elem, graph, building);
}

pub(crate) fn handle_piping_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    handle_system_common(elem, graph, building);
}

pub(crate) fn handle_electrical_system(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    handle_system_common(elem, graph, building);
}
