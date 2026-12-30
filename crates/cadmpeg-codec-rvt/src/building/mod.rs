// SPDX-License-Identifier: Apache-2.0
//! Native building system elements, compound structures, hosts, spatial
//! elements, structural framing systems, reinforcement, MEP networks, and
//! terrain decoded from Revit schema object graphs.

mod derived;
mod emit;
mod mep;
mod slabs;
pub(crate) mod spatial;
pub(crate) mod stairs;
pub(crate) mod structure;
#[cfg(test)]
mod tests;
pub(crate) mod types;
mod walls;

use std::collections::BTreeMap;

use crate::model::ElementSummary;
use crate::reader::{GraphObject, ObjectGraph};
use crate::value::FieldValue;

pub(crate) type BuildingHandler =
    fn(elem: &ElementSummary, graph: &ObjectGraph, building: &mut BuildingModel);

pub(crate) use emit::emit_ir;
pub(crate) use mep::{MepCurveRecord, MepSystemRecord};
pub(crate) use slabs::SlabRecord;
pub(crate) use spatial::{RoomPlanRecord, RoomRecord, ZoneRecord};
pub(crate) use stairs::{
    MultistoryStairRecord, RailingRecord, RampRecord, StairLandingRecord, StairRecord,
    StairRunRecord, StairSupportRecord,
};
pub(crate) use structure::{CurtainGridLineRecord, FramingSystemRecord, RebarRecord};
pub(crate) use types::{CurtainSymbolRecord, HostTypeRecord, MepTypeRecord, WallTypeRecord};
pub(crate) use walls::{OpeningRecord, SweepRecord, WallRecord};

/// Parsed building-domain records accumulated across one document pass.
#[derive(Debug, Default)]
pub(crate) struct BuildingModel {
    pub(crate) wall_types: BTreeMap<u64, WallTypeRecord>,
    pub(crate) walls: BTreeMap<u64, WallRecord>,
    pub(crate) host_types: BTreeMap<u64, HostTypeRecord>,
    pub(crate) slabs: BTreeMap<u64, SlabRecord>,
    pub(crate) sweeps: BTreeMap<u64, SweepRecord>,
    pub(crate) openings: BTreeMap<u64, OpeningRecord>,
    pub(crate) framing_systems: BTreeMap<u64, FramingSystemRecord>,
    pub(crate) rebars: BTreeMap<u64, RebarRecord>,
    pub(crate) curtain_grids: BTreeMap<u64, CurtainGridLineRecord>,
    pub(crate) curtain_symbols: BTreeMap<u64, CurtainSymbolRecord>,
    pub(crate) stairs: BTreeMap<u64, StairRecord>,
    pub(crate) multistory_stairs: BTreeMap<u64, MultistoryStairRecord>,
    pub(crate) stair_runs: BTreeMap<u64, StairRunRecord>,
    pub(crate) stair_landings: BTreeMap<u64, StairLandingRecord>,
    pub(crate) stair_supports: BTreeMap<u64, StairSupportRecord>,
    pub(crate) railings: BTreeMap<u64, RailingRecord>,
    pub(crate) ramps: BTreeMap<u64, RampRecord>,
    pub(crate) rooms: BTreeMap<u64, RoomRecord>,
    pub(crate) room_plans: BTreeMap<u64, RoomPlanRecord>,
    pub(crate) zones: BTreeMap<u64, ZoneRecord>,
    pub(crate) mep_types: BTreeMap<u64, MepTypeRecord>,
    pub(crate) mep_curves: BTreeMap<u64, MepCurveRecord>,
    pub(crate) mep_systems: BTreeMap<u64, MepSystemRecord>,
}

impl BuildingModel {
    pub(crate) fn is_empty(&self) -> bool {
        self.wall_types.is_empty()
            && self.walls.is_empty()
            && self.host_types.is_empty()
            && self.slabs.is_empty()
            && self.sweeps.is_empty()
            && self.openings.is_empty()
            && self.framing_systems.is_empty()
            && self.rebars.is_empty()
            && self.curtain_grids.is_empty()
            && self.curtain_symbols.is_empty()
            && self.stairs.is_empty()
            && self.multistory_stairs.is_empty()
            && self.stair_runs.is_empty()
            && self.stair_landings.is_empty()
            && self.stair_supports.is_empty()
            && self.railings.is_empty()
            && self.ramps.is_empty()
            && self.rooms.is_empty()
            && self.room_plans.is_empty()
            && self.zones.is_empty()
            && self.mep_types.is_empty()
            && self.mep_curves.is_empty()
            && self.mep_systems.is_empty()
    }
}

/// Returns all `(class_name, handler)` pairs owned by the `building` module.
pub(crate) const fn dispatch_handlers() -> &'static [(&'static str, BuildingHandler)] {
    &[
        // Wall and host types
        ("BasicWallType", types::handle_wall_type),
        ("NewCurtainWallType", types::handle_wall_type),
        ("StackedWallType", types::handle_wall_type),
        ("FloorAttributes", types::handle_host_type),
        ("RoofAttributes", types::handle_host_type),
        ("CompoundCeilingType", types::handle_host_type),
        ("RoofSoffitType", types::handle_host_type),
        ("BuildingPadType", types::handle_host_type),
        ("ContFootingType", types::handle_host_type),
        ("EdgeSlabAttr", types::handle_host_type),
        ("GutterAttr", types::handle_host_type),
        ("FasciaAttr", types::handle_host_type),
        ("CorniceAttr", types::handle_host_type),
        ("RampAttributes", types::handle_host_type),
        ("StairsType", types::handle_host_type),
        ("StairsRunType", types::handle_host_type),
        ("StairsLandingType", types::handle_host_type),
        ("StairsSupportType", types::handle_host_type),
        ("StairsRailingAttr", types::handle_host_type),
        ("BaseRailingSym", types::handle_host_type),
        ("ToposolidType", types::handle_host_type),
        ("JoistSystemAttr", types::handle_host_type),
        ("RebarBarType", types::handle_host_type),
        ("RebarShape", types::handle_host_type),
        ("StairsAttributes", types::handle_host_type),
        ("SysMullionFamSym", types::handle_curtain_symbol),
        ("SysPanelFamSym", types::handle_curtain_symbol),
        // MEP curve types
        ("RbsPipeType", types::handle_mep_type),
        ("AbsDuctType", types::handle_mep_type),
        ("AbsFlexDuctType", types::handle_mep_type),
        ("RbsCableTrayType", types::handle_mep_type),
        ("RbsConduitType", types::handle_mep_type),
        // Walls, sweeps, footings, openings
        ("SWall", walls::handle_wall),
        ("ArcWall", walls::handle_wall),
        ("FaceWall", walls::handle_face_wall),
        ("WallSweep", walls::handle_wall_sweep),
        ("SweepHost", walls::handle_sweep_host),
        ("ContFooting", walls::handle_cont_footing),
        ("SWallRectOpening", walls::handle_rect_opening),
        ("Opening", walls::handle_opening),
        // Floors, roofs, ceilings, building pads, terrain
        ("Floor", slabs::handle_floor),
        ("Ceiling", slabs::handle_ceiling),
        ("Roof", slabs::handle_extrusion_roof),
        ("ProfileRoof", slabs::handle_profile_roof),
        ("BuildingPad", slabs::handle_building_pad),
        ("Toposolid", slabs::handle_toposolid),
        ("SiteSurface", slabs::handle_site_surface),
        // Framing systems, reinforcement, curtain grids
        ("JoistSystem", structure::handle_joist_system),
        ("TrussElement", structure::handle_truss),
        ("Rebar", structure::handle_rebar),
        ("RebarInSystem", structure::handle_rebar_in_system),
        ("RebarSystem", structure::handle_rebar_system),
        ("CurtainGridLine", structure::handle_curtain_grid_line),
        // Stairs, railings, ramps
        ("StairsElement", stairs::handle_stairs_element),
        ("Stairs", stairs::handle_sketched_stairs),
        ("MultistoryStairs", stairs::handle_multistory_stairs),
        ("StairsRun", stairs::handle_stair_run),
        ("StairsLanding", stairs::handle_stair_landing),
        ("StairsSupport", stairs::handle_stair_support),
        ("BaseRailing", stairs::handle_railing),
        ("Ramp", stairs::handle_ramp),
        // Rooms, areas, spaces, zones
        ("RoomElem", spatial::handle_room_elem),
        ("LevelRoomPlan", spatial::handle_level_room_plan),
        ("ZoneElement", spatial::handle_zone_element),
        ("GenericZone", spatial::handle_generic_zone),
        // MEP curves and systems
        ("RbsPipeCurve", mep::handle_pipe_curve),
        ("RbsDuctCurve", mep::handle_duct_curve),
        ("RbsFlexDuctCurve", mep::handle_flex_duct_curve),
        ("CableTray", mep::handle_cable_tray),
        ("RbsConduitCurve", mep::handle_conduit_curve),
        ("RbsHvacSystem", mep::handle_hvac_system),
        ("RbsPipingSystem", mep::handle_piping_system),
        ("RbsElectricalSystem", mep::handle_electrical_system),
    ]
}

// ---------------------------------------------------------------------------
// Shared object-graph helpers
// ---------------------------------------------------------------------------

/// A line segment stored as origin, direction, and end parameters in feet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Line3Ft {
    pub(crate) origin: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) start_param: f64,
    pub(crate) end_param: f64,
}

impl Line3Ft {
    pub(crate) fn start_point(&self) -> [f64; 3] {
        [
            self.origin[0] + self.start_param * self.direction[0],
            self.origin[1] + self.start_param * self.direction[1],
            self.origin[2] + self.start_param * self.direction[2],
        ]
    }

    pub(crate) fn end_point(&self) -> [f64; 3] {
        [
            self.origin[0] + self.end_param * self.direction[0],
            self.origin[1] + self.end_param * self.direction[1],
            self.origin[2] + self.end_param * self.direction[2],
        ]
    }

    pub(crate) fn length_ft(&self) -> f64 {
        let dir_len = libm::sqrt(
            self.direction[0] * self.direction[0]
                + self.direction[1] * self.direction[1]
                + self.direction[2] * self.direction[2],
        );
        (self.end_param - self.start_param).abs() * dir_len
    }
}

/// A circular arc stored as center, orthonormal axes, radius, and angle range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Arc3Ft {
    pub(crate) center: [f64; 3],
    pub(crate) x_axis: [f64; 3],
    pub(crate) y_axis: [f64; 3],
    pub(crate) radius: f64,
    pub(crate) start_angle: f64,
    pub(crate) end_angle: f64,
}

impl Arc3Ft {
    pub(crate) fn length_ft(&self) -> f64 {
        (self.end_angle - self.start_angle).abs() * self.radius
    }
}

/// Reads a positive Revit `ElementId` from `value`, returning `None` for unset
/// (`-1`, `0`) or invalid entries.
pub(crate) fn elem_id_u64(value: &FieldValue) -> Option<u64> {
    value.elem_id_pos()
}

/// Reads a positive `ElementId` from a named field on `obj`.
pub(crate) fn field_elem_id(obj: &GraphObject, name: &str) -> Option<u64> {
    elem_id_u64(obj.field(name)?)
}

/// Reads a finite `f64` from a named field on `obj`.
pub(crate) fn field_finite_f64(obj: &GraphObject, name: &str) -> Option<f64> {
    let v = obj.field(name)?.as_f64()?;
    v.is_finite().then_some(v)
}

/// Reads a finite 3D triple in feet from either an `XYZ` object or a 3-array.
pub(crate) fn field_point3_ft(obj: &GraphObject, name: &str) -> Option<[f64; 3]> {
    let pt = obj.field(name)?.as_point3_ft()?;
    pt.iter().all(|c| c.is_finite()).then_some(pt)
}

/// Reads a non-empty string field from `obj`.
pub(crate) fn field_nonempty_str(obj: &GraphObject, name: &str) -> Option<String> {
    let s = obj.field(name)?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Extracts the `SymbolInfo.m_name` string from an object graph.
pub(crate) fn find_symbol_name(graph: &ObjectGraph) -> Option<String> {
    graph
        .objects_of_class("SymbolInfo")
        .find_map(|(_, obj)| field_nonempty_str(obj, "m_name"))
}

/// Collects inline built-in parameter values from `ParamValueSet*` nodes.
#[derive(Debug, Default)]
pub(crate) struct InlineParams {
    pub(crate) doubles: BTreeMap<i64, f64>,
    pub(crate) ints: BTreeMap<i64, i64>,
    pub(crate) strings: BTreeMap<i64, String>,
    pub(crate) elem_ids: BTreeMap<i64, u64>,
}

pub(crate) fn extract_inline_params(graph: &ObjectGraph) -> InlineParams {
    let mut out = InlineParams::default();
    for obj in &graph.objects {
        let Some(entries) = obj.field("m_paramSet").and_then(FieldValue::as_array) else {
            continue;
        };
        match obj.class_name.as_ref() {
            "ParamValueSetDouble" => {
                for entry in entries {
                    let Some(eo) = entry.as_obj() else { continue };
                    let Some(pid) = eo.elem_id("m_paramId") else {
                        continue;
                    };
                    let Some(val) = eo.f64_field("m_value") else {
                        continue;
                    };
                    if val.is_finite() {
                        out.doubles.insert(pid, val);
                    }
                }
            }
            "ParamValueSetInt" => {
                for entry in entries {
                    let Some(eo) = entry.as_obj() else { continue };
                    let Some(pid) = eo.elem_id("m_paramId") else {
                        continue;
                    };
                    let Some(val) = eo.i64_field("m_value") else {
                        continue;
                    };
                    out.ints.insert(pid, val);
                }
            }
            "ParamValueSetAString" => {
                for entry in entries {
                    let Some(eo) = entry.as_obj() else { continue };
                    let Some(pid) = eo.elem_id("m_paramId") else {
                        continue;
                    };
                    let Some(val) = eo.str_field("m_value") else {
                        continue;
                    };
                    if !val.is_empty() {
                        out.strings.insert(pid, val.to_owned());
                    }
                }
            }
            "ParamValueSetElementId" => {
                for entry in entries {
                    let Some(eo) = entry.as_obj() else { continue };
                    let Some(pid) = eo.elem_id("m_paramId") else {
                        continue;
                    };
                    if let Some(id) = eo.get("m_value").and_then(elem_id_u64) {
                        out.elem_ids.insert(pid, id);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Reads a `GLine` object into [`Line3Ft`].
pub(crate) fn read_gline(obj: &GraphObject) -> Option<Line3Ft> {
    if obj.class_name.as_ref() != "GLine" {
        return None;
    }
    let origin = field_point3_ft(obj, "m_origin")?;
    let direction = field_point3_ft(obj, "m_dirVec")?;
    let ends = obj.field("m_endParams")?.as_array()?;
    if ends.len() != 2 {
        return None;
    }
    let start_param = ends[0].as_f64()?;
    let end_param = ends[1].as_f64()?;
    if !start_param.is_finite() || !end_param.is_finite() {
        return None;
    }
    Some(Line3Ft {
        origin,
        direction,
        start_param,
        end_param,
    })
}

/// Reads a `GArc` object into [`Arc3Ft`].
pub(crate) fn read_garc(obj: &GraphObject) -> Option<Arc3Ft> {
    if obj.class_name.as_ref() != "GArc" {
        return None;
    }
    let center = field_point3_ft(obj, "m_center")?;
    let x_axis = field_point3_ft(obj, "m_xVec")?;
    let y_axis = field_point3_ft(obj, "m_yVec")?;
    let radius = field_finite_f64(obj, "m_radius")?;
    if radius <= 0.0 {
        return None;
    }
    let ends = obj.field("m_endParams")?.as_array()?;
    if ends.len() != 2 {
        return None;
    }
    let start_angle = ends[0].as_f64()?;
    let end_angle = ends[1].as_f64()?;
    if !start_angle.is_finite() || !end_angle.is_finite() {
        return None;
    }
    Some(Arc3Ft {
        center,
        x_axis,
        y_axis,
        radius,
        start_angle,
        end_angle,
    })
}

/// Returns `true` when the element object graph carries saved B-rep or mesh
/// geometry objects (`Face`, `GFace`, `GSolid`, `Solid`, `GPolyMesh`, `Mesh`,
/// `Polymesh`). `GeomTable` entries alone only record history tags and can be
/// present on elements with no saved solid (for example pipes and ducts).
pub(crate) fn has_saved_geometry(graph: &ObjectGraph) -> bool {
    graph.objects.iter().any(|obj| {
        matches!(
            obj.class_name.as_ref(),
            "Face" | "GFace" | "GSolid" | "Solid" | "GPolyMesh" | "Mesh" | "Polymesh"
        )
    })
}
