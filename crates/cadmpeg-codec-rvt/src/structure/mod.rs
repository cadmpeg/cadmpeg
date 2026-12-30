// SPDX-License-Identifier: Apache-2.0
//! Placement, hierarchy, grouping, linking, coordinates, levels, phases,
//! design options, and worksets for Autodesk Revit documents.

pub(crate) mod extract;
pub(crate) mod tree;
pub(crate) mod visibility;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::transform::Transform;

pub(crate) use tree::{emit_structure, StructureInputs};

/// Collected placement-domain records extracted in one streaming pass over
/// channel-102 element graphs.
#[derive(Debug, Default)]
pub(crate) struct PlacementData {
    pub(crate) family_instances: BTreeMap<u64, FamilyInstanceRecord>,
    pub(crate) symbols: BTreeMap<u64, SymbolRecord>,
    pub(crate) families: BTreeMap<u64, FamilyMetaRecord>,
    pub(crate) family_surrogates: BTreeMap<u64, FamilySurrogateRecord>,
    pub(crate) famsym_surrogates: BTreeMap<u64, FamSymSurrogateRecord>,
    pub(crate) link_symbols: BTreeMap<u64, LinkSymbolRecord>,
    pub(crate) link_instances: BTreeMap<u64, LinkInstanceRecord>,
    pub(crate) levels: BTreeMap<u64, LevelRecord>,
    /// Group-owned or container-owned `Level` copies (`m_unplacedOwnerId` set)
    /// retained only to alias references back to standalone project levels.
    pub(crate) level_aliases: BTreeMap<u64, LevelAliasRecord>,
    pub(crate) sketch_planes: BTreeMap<u64, SketchPlaneRecord>,
    pub(crate) active_geo: Option<ActiveGeoTracker>,
    pub(crate) active_geo_count: usize,
    pub(crate) geo_locations: BTreeMap<u64, GeoLocationRecord>,
    pub(crate) geo_sites: BTreeMap<u64, GeoSiteRecord>,
    pub(crate) base_points: BTreeMap<u64, BasePointRecord>,
    pub(crate) true_north_angle_rad: Option<f64>,
    pub(crate) project_phase_order: Vec<u64>,
    pub(crate) phases: BTreeMap<u64, PhaseRecord>,
    pub(crate) room_phases: BTreeMap<u64, u64>,
    pub(crate) design_option_sets: BTreeMap<u64, DesignOptionSetRecord>,
    pub(crate) design_options: BTreeSet<u64>,
    pub(crate) groups: BTreeMap<u64, GroupRecord>,
    pub(crate) group_types: BTreeMap<u64, GroupTypeRecord>,
    pub(crate) assemblies: BTreeMap<u64, AssemblyRecord>,
    pub(crate) assembly_types: BTreeMap<u64, AssemblyTypeRecord>,
    pub(crate) assembly_type_of_instance: BTreeMap<u64, u64>,
    pub(crate) joist_systems: BTreeMap<u64, JoistSystemRecord>,
    pub(crate) joist_system_types: BTreeMap<u64, String>,
    pub(crate) trusses: BTreeMap<u64, TrussRecord>,
    pub(crate) arrays: BTreeMap<u64, ArrayRecord>,
    pub(crate) part_makers: BTreeSet<u64>,
    pub(crate) parts: BTreeSet<u64>,
    pub(crate) adaptive_points: BTreeSet<u64>,
    pub(crate) adaptive_instance_ids: BTreeSet<u64>,
    pub(crate) worksets: Vec<WorksetRecord>,
    pub(crate) category_names: BTreeMap<i64, String>,
    pub(crate) transform_errors: Vec<(u64, String)>,
}

/// One placed `FamilyInstance` element record.
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilyInstanceRecord {
    pub(crate) id: u64,
    pub(crate) category_id: Option<i64>,
    pub(crate) master_symbol_id: Option<u64>,
    pub(crate) drawn_symbol_id: Option<u64>,
    /// Row-major `InstanceInfo.m_Trf` converted from feet to millimetres
    /// (preserving mirroring when `det < 0`).
    pub(crate) transform_mm: Option<Transform>,
    pub(crate) transform_invalid: bool,
    pub(crate) transform_from_axes_fallback: bool,
    pub(crate) level_id: Option<u64>,
    pub(crate) schedule_level_id: Option<u64>,
    pub(crate) elevation_ft: Option<f64>,
    pub(crate) host_id: Option<u64>,
    pub(crate) owner_view_id: Option<u64>,
    pub(crate) super_instance_id: Option<u64>,
    pub(crate) sub_instance_ids: Vec<u64>,
    pub(crate) flipped_x: Option<bool>,
    pub(crate) flipped_y: Option<bool>,
    pub(crate) flipped_from_to_room: Option<bool>,
    pub(crate) flags: u8,
    pub(crate) work_plane_flipped: Option<bool>,
    pub(crate) vertical: Option<bool>,
    pub(crate) insert_orientation: Option<i64>,
    /// `CopyGeomToInstGStep` presence (instance-owned cut/copied geometry).
    pub(crate) room_id: Option<u64>,
    pub(crate) space_id: Option<u64>,
    pub(crate) group_membership_id: Option<u64>,
    pub(crate) assembly_membership_id: Option<u64>,
    pub(crate) array_membership_id: Option<u64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
    pub(crate) unplaced_owner_id: Option<u64>,
    pub(crate) curve_driven: Option<CurveDrivenInfo>,
    pub(crate) adaptive_origin_point_id: Option<u64>,
}

impl FamilyInstanceRecord {
    pub(crate) const FLAG_WORK_PLANE_BASED: u8 = 1 << 0;
    pub(crate) const FLAG_ADAPTIVE: u8 = 1 << 1;
    pub(crate) const FLAG_INVISIBLE: u8 = 1 << 2;
    pub(crate) const FLAG_HAS_OWN_GEOMETRY: u8 = 1 << 3;

    pub(crate) const fn work_plane_based(&self) -> bool {
        self.flags & Self::FLAG_WORK_PLANE_BASED != 0
    }
    pub(crate) const fn is_adaptive(&self) -> bool {
        self.flags & Self::FLAG_ADAPTIVE != 0
    }
    pub(crate) const fn invisible(&self) -> bool {
        self.flags & Self::FLAG_INVISIBLE != 0
    }
    pub(crate) const fn has_own_geometry(&self) -> bool {
        self.flags & Self::FLAG_HAS_OWN_GEOMETRY != 0
    }
}

/// Curve-driven placement metadata for columns, beams, and line-based families.
#[derive(Debug, Clone, Default)]
pub(crate) struct CurveDrivenInfo {
    pub(crate) driver_class: String,
    pub(crate) ref_level_id: Option<u64>,
    pub(crate) ref_level_ids: Vec<u64>,
    pub(crate) ref_level_offsets_ft: Vec<f64>,
    pub(crate) rotation_rad: Option<f64>,
    pub(crate) start_ft: Option<[f64; 3]>,
    pub(crate) end_ft: Option<[f64; 3]>,
}

/// Type symbol record (`FamilySymbol`, `SysPanelFamSym`, `SysMullionFamSym`).
#[derive(Debug, Clone, Default)]
pub(crate) struct SymbolRecord {
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) family_id: Option<u64>,
    pub(crate) master_id: Option<u64>,
    pub(crate) category_id: Option<i64>,
}

/// Extra metadata for `Family` elements beyond `model::FamilyEntry`.
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilyMetaRecord {
    pub(crate) name: Option<String>,
    pub(crate) category_id: Option<i64>,
}

/// `FamilySurrogate` metadata (fallback name + adaptive flag).
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilySurrogateRecord {
    pub(crate) target_elem_id: Option<u64>,
    pub(crate) name: Option<String>,
    pub(crate) category_id: Option<i64>,
    pub(crate) is_adaptive: bool,
}

/// `FamSymSurrogate` metadata (fallback symbol name).
#[derive(Debug, Clone, Default)]
pub(crate) struct FamSymSurrogateRecord {
    pub(crate) target_elem_id: Option<u64>,
    pub(crate) name: Option<String>,
}

/// `RvtLinkSymbol` linked model type record.
#[derive(Debug, Clone, Default)]
pub(crate) struct LinkSymbolRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) saved_path: Option<String>,
    pub(crate) model_guid: Option<String>,
    pub(crate) is_attachment: bool,
    pub(crate) is_relative: bool,
    pub(crate) should_load_source: Option<bool>,
}

/// `RvtLinkInstance` linked model placement record.
#[derive(Debug, Clone, Default)]
pub(crate) struct LinkInstanceRecord {
    pub(crate) id: u64,
    pub(crate) symbol_id: Option<u64>,
    pub(crate) instance_name: Option<String>,
    pub(crate) transform_mm: Option<Transform>,
    pub(crate) transform_invalid: bool,
    pub(crate) parent_instance_id: Option<u64>,
    pub(crate) child_instance_ids: Vec<u64>,
    pub(crate) id_in_other_doc: Option<u64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
}

/// `Level` datum record with room computation offset.
#[derive(Debug, Clone, Default)]
pub(crate) struct LevelRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) elevation_ft: Option<f64>,
    pub(crate) is_building_story: Option<bool>,
    pub(crate) room_computation_offset_ft: Option<f64>,
}

/// Alias metadata for a non-standalone `Level` copy owned by a group or
/// container (`m_unplacedOwnerId` set).
#[derive(Debug, Clone, Default)]
pub(crate) struct LevelAliasRecord {
    pub(crate) name: Option<String>,
    pub(crate) elevation_ft: Option<f64>,
}

/// `SketchPlane` host resolution (`GeomOnPlaneRef` face host or
/// `OnDatumPlaneRef` datum host).
#[derive(Debug, Clone, Default)]
pub(crate) struct SketchPlaneRecord {
    pub(crate) face_host_elem_id: Option<u64>,
    pub(crate) datum_plane_id: Option<u64>,
}

/// `ActiveGeoLocationTrackingElement` pointers.
#[derive(Debug, Clone, Default)]
pub(crate) struct ActiveGeoTracker {
    pub(crate) active_location_id: Option<u64>,
}

/// `GeoLocation` record (`m_Trf` maps shared coordinates to internal, feet).
#[derive(Debug, Clone, Default)]
pub(crate) struct GeoLocationRecord {
    pub(crate) name: Option<String>,
    pub(crate) site_id: Option<u64>,
    /// Shared-to-internal rotation matrix (rows).
    pub(crate) shared_to_internal_rows: Option<[[f64; 3]; 3]>,
    /// Shared-to-internal origin in feet.
    pub(crate) shared_to_internal_origin_ft: Option<[f64; 3]>,
}

/// `GeoSite` geographic coordinates and metadata.
#[derive(Debug, Clone, Default)]
pub(crate) struct GeoSiteRecord {
    pub(crate) latitude_rad: Option<f64>,
    pub(crate) longitude_rad: Option<f64>,
    pub(crate) elevation_ft: Option<f64>,
    pub(crate) time_zone: Option<f64>,
    pub(crate) place_name: Option<String>,
    pub(crate) geo_coordinate_system: Option<String>,
}

/// `BasePoint` record (`location_type`: `0` = project base point, `1` = survey point).
#[derive(Debug, Clone, Default)]
pub(crate) struct BasePointRecord {
    pub(crate) location_type: Option<i64>,
    pub(crate) clipped_to_shared: Option<bool>,
    pub(crate) position_ft: Option<[f64; 3]>,
}

/// `ProjectPhase` record.
#[derive(Debug, Clone, Default)]
pub(crate) struct PhaseRecord {
    pub(crate) name: Option<String>,
}

/// `DesignOptionSet` record carrying its options and primary option.
#[derive(Debug, Clone, Default)]
pub(crate) struct DesignOptionSetRecord {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) option_ids: Vec<u64>,
    pub(crate) main_option_id: Option<u64>,
}

/// `ElementGroup` record (model group or detail group).
#[derive(Debug, Clone, Default)]
pub(crate) struct GroupRecord {
    pub(crate) type_id: Option<u64>,
    /// `(element_id, member_index)` pairs from `ElementIdIndexPairSet.m_data`.
    pub(crate) members: Vec<(u64, Option<i64>)>,
    pub(crate) excluded_indices: BTreeSet<i64>,
    pub(crate) deleted_indices: BTreeSet<i64>,
    pub(crate) removed_indices: BTreeSet<i64>,
    pub(crate) attached_parent_id: Option<u64>,
    pub(crate) is_detail_presentation: bool,
    pub(crate) level_id: Option<u64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
}

/// `ElementGroupType` record.
#[derive(Debug, Clone, Default)]
pub(crate) struct GroupTypeRecord {
    pub(crate) name: Option<String>,
    pub(crate) is_model_group: bool,
    pub(crate) is_detail_group: bool,
    pub(crate) attached_parent_id: Option<u64>,
}

/// `AssemblyInstance` record.
#[derive(Debug, Clone, Default)]
pub(crate) struct AssemblyRecord {
    pub(crate) naming_category_id: Option<i64>,
    pub(crate) member_ids: Vec<u64>,
    pub(crate) transform_mm: Option<Transform>,
    pub(crate) level_id: Option<u64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
}

/// `AssemblyType` record.
#[derive(Debug, Clone, Default)]
pub(crate) struct AssemblyTypeRecord {
    pub(crate) name: Option<String>,
}

/// Structural beam system (`JoistSystem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct JoistSystemRecord {
    pub(crate) type_id: Option<u64>,
    pub(crate) member_beam_ids: Vec<u64>,
    pub(crate) lowest_end_ft: Option<f64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
}

/// Structural truss (`TrussElement`).
#[derive(Debug, Clone, Default)]
pub(crate) struct TrussRecord {
    pub(crate) keeper_instance_id: Option<u64>,
    pub(crate) member_ids: Vec<u64>,
    pub(crate) ref_level_id: Option<u64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
}

/// Linear or radial array (`Pattern` / `RadialArray`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ArrayRecord {
    pub(crate) origin_member_ids: Vec<u64>,
    pub(crate) copy_member_ids: Vec<u64>,
}

/// Workset entry parsed from `Global/PartitionTable`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WorksetRecord {
    pub(crate) id: i64,
    pub(crate) name: String,
    pub(crate) kind: Option<u32>,
    pub(crate) visible_default: Option<bool>,
}
