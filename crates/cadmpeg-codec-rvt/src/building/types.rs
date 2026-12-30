// SPDX-License-Identifier: Apache-2.0
//! Type definitions for Revit system families: wall types, compound structures,
//! slab/roof/ceiling/foundation/stair/railing/ramp/rebar/MEP curve types, and
//! curtain wall symbols.

use crate::model::ElementSummary;
use crate::reader::ObjectGraph;
use crate::value::FieldValue;

use super::{elem_id_u64, field_elem_id, field_finite_f64, find_symbol_name, BuildingModel};

/// One layer in a Revit `CompoundStructure`, ordered exterior/top first.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompoundLayerData {
    pub(crate) width_ft: f64,
    pub(crate) function: i64,
    pub(crate) material_id: Option<u64>,
}

/// Layer stack and wrapping metadata from a `CompoundStructure` object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CompoundStructureData {
    pub(crate) layers: Vec<CompoundLayerData>,
    pub(crate) num_shell_layers_ext: Option<i64>,
    pub(crate) num_shell_layers_int: Option<i64>,
    pub(crate) end_cap: Option<i64>,
    pub(crate) opening_wrapping: Option<i64>,
}

impl CompoundStructureData {
    pub(crate) fn total_thickness_ft(&self) -> f64 {
        self.layers.iter().map(|layer| layer.width_ft).sum()
    }
}

/// `BasicWallType`, `NewCurtainWallType`, or `StackedWallType`.
#[derive(Debug, Clone)]
pub(crate) struct WallTypeRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) function: Option<i64>,
    pub(crate) compound: Option<CompoundStructureData>,
    pub(crate) panel_id: Option<u64>,
    pub(crate) sub_wall_type_ids: Vec<u64>,
}

/// Generic system-family type record (floors, roofs, ceilings, foundations,
/// pads, sweeps, stairs, railings, ramps, toposolids, beam systems, rebar).
#[derive(Debug, Clone)]
pub(crate) struct HostTypeRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) compound: Option<CompoundStructureData>,
    pub(crate) tread_thickness_ft: Option<f64>,
    pub(crate) riser_thickness_ft: Option<f64>,
    pub(crate) bar_model_diameter_ft: Option<f64>,
}

/// Cross-section profile of an MEP duct or flex duct type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DuctSectionShape {
    Rectangular,
    Round,
    Oval,
}

impl DuctSectionShape {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Rectangular => "rectangular",
            Self::Round => "round",
            Self::Oval => "oval",
        }
    }
}

/// `RbsPipeType`, `AbsDuctType`, `AbsFlexDuctType`, `RbsCableTrayType`, or
/// `RbsConduitType`.
#[derive(Debug, Clone)]
pub(crate) struct MepTypeRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) duct_shape: Option<DuctSectionShape>,
    pub(crate) with_fittings: Option<bool>,
}

/// `SysMullionFamSym` or `SysPanelFamSym`.
#[derive(Debug, Clone)]
pub(crate) struct CurtainSymbolRecord {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) thickness_ft: Option<f64>,
    pub(crate) offset_ft: Option<f64>,
    pub(crate) empty: Option<bool>,
}

pub(crate) fn extract_compound_structure(graph: &ObjectGraph) -> Option<CompoundStructureData> {
    let (_, cs) = graph.objects_of_class("CompoundStructure").next()?;
    let raw_layers = cs.field("m_layers").and_then(FieldValue::as_array)?;
    let mut layers = Vec::with_capacity(raw_layers.len());
    for entry in raw_layers {
        let Some(lo) = entry.as_obj() else {
            continue;
        };
        let Some(width_ft) = lo.f64_field("m_layerWidth") else {
            continue;
        };
        if !width_ft.is_finite() || width_ft < 0.0 {
            continue;
        }
        let function = lo.i64_field("m_layerFunction").unwrap_or(0);
        let material_id = lo.get("m_materialId").and_then(elem_id_u64);
        layers.push(CompoundLayerData {
            width_ft,
            function,
            material_id,
        });
    }
    Some(CompoundStructureData {
        layers,
        num_shell_layers_ext: cs.field("m_numShellLayersExt").and_then(FieldValue::as_i64),
        num_shell_layers_int: cs.field("m_numShellLayersInt").and_then(FieldValue::as_i64),
        end_cap: cs.field("m_endCap").and_then(FieldValue::as_i64),
        opening_wrapping: cs.field("m_openingWrapping").and_then(FieldValue::as_i64),
    })
}

pub(crate) fn wall_function_name(code: i64) -> &'static str {
    match code {
        0 => "interior",
        1 => "exterior",
        2 => "foundation",
        3 => "retaining",
        4 => "soffit",
        5 => "core_shaft",
        _ => "unknown",
    }
}

pub(crate) fn layer_function_name(code: i64) -> &'static str {
    match code {
        1 => "structure",
        2 => "substrate",
        3 => "thermal_air",
        4 => "finish_1",
        5 => "finish_2",
        100 => "membrane",
        200 => "structural_deck",
        _ => "other",
    }
}

pub(crate) fn handle_wall_type(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = find_symbol_name(graph).or_else(|| elem.name.clone());
    let function = root.field("m_function").and_then(FieldValue::as_i64);
    let compound = extract_compound_structure(graph);
    let panel_id = field_elem_id(root, "m_panel");
    let sub_wall_type_ids = root
        .field("m_subWalls")
        .and_then(FieldValue::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let obj = item.as_obj()?;
                    obj.get("m_wallTypeId").and_then(elem_id_u64)
                })
                .collect()
        })
        .unwrap_or_default();

    building.wall_types.insert(
        elem.id,
        WallTypeRecord {
            id: elem.id,
            class_name: elem.class_name.clone(),
            name,
            function,
            compound,
            panel_id,
            sub_wall_type_ids,
        },
    );
}

pub(crate) fn handle_host_type(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let record = HostTypeRecord {
        id: elem.id,
        class_name: elem.class_name.clone(),
        name: find_symbol_name(graph).or_else(|| elem.name.clone()),
        compound: extract_compound_structure(graph),
        tread_thickness_ft: field_finite_f64(root, "m_treadThickness"),
        riser_thickness_ft: field_finite_f64(root, "m_riserThickness"),
        bar_model_diameter_ft: field_finite_f64(root, "m_barModelDiameter"),
    };
    building.host_types.insert(elem.id, record);
}

pub(crate) fn handle_mep_type(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let mut duct_shape = None;
    for obj in &graph.objects {
        match obj.class_name.as_ref() {
            "AbsSysRectSweepProfile" => duct_shape = Some(DuctSectionShape::Rectangular),
            "AbsSysCircSweepProfile" => duct_shape = Some(DuctSectionShape::Round),
            "AbsSysOvalSweepProfile" => duct_shape = Some(DuctSectionShape::Oval),
            _ => {}
        }
    }
    let record = MepTypeRecord {
        id: elem.id,
        class_name: elem.class_name.clone(),
        name: find_symbol_name(graph).or_else(|| elem.name.clone()),
        duct_shape,
        with_fittings: root.field("m_bWithFitting").and_then(FieldValue::as_bool),
    };
    building.mep_types.insert(elem.id, record);
}

pub(crate) fn handle_curtain_symbol(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    building: &mut BuildingModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let record = CurtainSymbolRecord {
        id: elem.id,
        class_name: elem.class_name.clone(),
        name: find_symbol_name(graph).or_else(|| elem.name.clone()),
        thickness_ft: field_finite_f64(root, "m_thickness"),
        offset_ft: field_finite_f64(root, "m_offset"),
        empty: root.field("m_empty").and_then(FieldValue::as_bool),
    };
    building.curtain_symbols.insert(elem.id, record);
}
