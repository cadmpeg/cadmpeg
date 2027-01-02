// SPDX-License-Identifier: Apache-2.0
//! Typed intermediate model populated by the shared Revit reader and consumed
//! by every domain module (`building`, `structure`, `family`, `params`,
//! `looks`, `views`).

use std::collections::{BTreeMap, BTreeSet};

use crate::embedded::EmbeddedFamilyInfo;
use crate::ids::DocKey;

/// One placement request handed from a domain emitter (such as `building`) to
/// the single document-tree builder so every element is placed once with its
/// level, category, parent aggregate, phase, design option, and workset.
#[derive(Debug, Clone)]
pub(crate) struct ElementPlacement {
    pub(crate) elem_id: u64,
    pub(crate) def_id: cadmpeg_ir::ids::ProductDefinitionId,
    pub(crate) label: String,
    pub(crate) level_id: Option<u64>,
    pub(crate) category_id: Option<i64>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
    pub(crate) occ_part: u32,
    pub(crate) transform_mm: Option<cadmpeg_ir::transform::Transform>,
}

/// Resolved summary metadata for one element record in the document.
#[derive(Debug, Clone, Default)]
pub(crate) struct ElementSummary {
    pub(crate) id: u64,
    pub(crate) doc: Option<DocKey>,
    pub(crate) class_name: String,
    pub(crate) category_id: Option<i64>,
    pub(crate) type_id: Option<u64>,
    pub(crate) level_id: Option<u64>,
    pub(crate) owner_id: Option<u64>,
    pub(crate) name: Option<String>,
    pub(crate) created_phase_id: Option<u64>,
    pub(crate) demolished_phase_id: Option<u64>,
    pub(crate) design_option_id: Option<u64>,
    pub(crate) group_id: Option<u64>,
    pub(crate) workset_id: Option<i64>,
}

/// One loaded family entry (`Family` element).
#[derive(Debug, Clone, Default)]
pub(crate) struct FamilyEntry {
    pub(crate) name: Option<String>,
    pub(crate) category_id: Option<i64>,
    pub(crate) content_key: Option<[u8; 16]>,
    pub(crate) in_content_documents: bool,
    pub(crate) symbol_ids: Vec<u64>,
}

/// One element or family type entry (`FamilySymbol`, `WallType`, etc.).
#[derive(Debug, Clone, Default)]
pub(crate) struct TypeEntry {
    pub(crate) id: u64,
    pub(crate) family_id: Option<u64>,
    pub(crate) name: Option<String>,
    pub(crate) category_id: Option<i64>,
}

/// One level datum (`Level`).
#[derive(Debug, Clone, Default)]
pub(crate) struct LevelEntry {
    pub(crate) name: Option<String>,
    pub(crate) elevation_ft: Option<f64>,
}

/// One material record (`MaterialElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct MaterialEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) color_rgb: Option<[u8; 3]>,
    pub(crate) transparency: Option<f64>,
    pub(crate) shininess: Option<f64>,
    pub(crate) smoothness: Option<f64>,
    pub(crate) material_class: Option<String>,
    pub(crate) material_category: Option<String>,
    pub(crate) keywords: Option<String>,
    pub(crate) glow: Option<bool>,
    pub(crate) use_render_appearance: Option<bool>,
    pub(crate) appearance_asset_id: Option<u64>,
    pub(crate) structural_pset_id: Option<u64>,
    pub(crate) thermal_pset_id: Option<u64>,
    pub(crate) surface_pattern_id: Option<u64>,
    pub(crate) surface_pattern_color: Option<[u8; 3]>,
    pub(crate) surface_bg_pattern_id: Option<u64>,
    pub(crate) surface_bg_pattern_color: Option<[u8; 3]>,
    pub(crate) cut_pattern_id: Option<u64>,
    pub(crate) cut_pattern_color: Option<[u8; 3]>,
    pub(crate) cut_bg_pattern_id: Option<u64>,
    pub(crate) cut_bg_pattern_color: Option<[u8; 3]>,
}

/// Origin kind of a parameter definition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ParamKind {
    #[default]
    Other,
    Family,
    Shared,
    Project,
    Global,
}

impl ParamKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Other => "other",
            Self::Family => "family",
            Self::Shared => "shared",
            Self::Project => "project",
            Self::Global => "global",
        }
    }
}

/// One parameter definition (`ParamElemExternal`, `ParamElemFamily`, etc.).
#[derive(Debug, Clone, Default)]
pub(crate) struct ParamDefEntry {
    pub(crate) id: u64,
    pub(crate) owner_class: String,
    pub(crate) kind: ParamKind,
    pub(crate) name: Option<String>,
    pub(crate) storage_kind: Option<String>,
    pub(crate) group_id: Option<String>,
    pub(crate) group_elem_id: Option<i64>,
    pub(crate) spec_type_id: Option<String>,
    pub(crate) unit_type_legacy: Option<i64>,
    pub(crate) shared_guid: Option<String>,
    pub(crate) binding_ids: Vec<u64>,
    pub(crate) description: Option<String>,
    pub(crate) is_instance: Option<bool>,
    pub(crate) is_reporting: Option<bool>,
    pub(crate) expression: Option<String>,
}

/// One category-binding record (`ParamBinding`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ParamBindingEntry {
    pub(crate) binding_id: u64,
    pub(crate) parameter_id: i64,
    pub(crate) category_id: i64,
    pub(crate) elem_or_symbol: i64,
}

/// Raw parameter value extracted from an element's parameter set or family slot.
#[derive(Debug, Clone, Default)]
pub(crate) struct ElementParamRaw {
    pub(crate) parameter_id: i64,
    pub(crate) storage_type: String,
    pub(crate) double_value: Option<f64>,
    pub(crate) int_value: Option<i64>,
    pub(crate) str_value: Option<String>,
    pub(crate) elem_id_value: Option<i64>,
    pub(crate) from_family_slot: bool,
}

/// One category or subcategory (`CategoryElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct CategoryEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) parent_category_id: Option<i64>,
    pub(crate) category_type: Option<i64>,
    pub(crate) flags: Option<i64>,
    pub(crate) gstyle_ids: Vec<u64>,
}

/// One category or subcategory graphic style (`GStyleElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct GStyleEntry {
    pub(crate) id: u64,
    pub(crate) category_id: Option<i64>,
    pub(crate) gstyle_type: Option<i64>,
    pub(crate) pen_number: Option<i64>,
    pub(crate) color_rgb: Option<[u8; 3]>,
    pub(crate) line_pattern_id: Option<u64>,
    pub(crate) material_id: Option<u64>,
}

/// One fill pattern (`FillPatternElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct FillPatternEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) target: Option<i64>,
    pub(crate) orientation: Option<i64>,
    pub(crate) scale: Option<f64>,
    pub(crate) grid_count: usize,
}

/// One line pattern (`LinePatternElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct LinePatternEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) segments: Vec<(i64, f64)>,
}

/// Structural or thermal material property set (`PropertySetElement`).
#[derive(Debug, Clone, Default)]
pub(crate) struct PropertySetEntry {
    pub(crate) id: u64,
    pub(crate) pset_type: Option<i64>,
    pub(crate) name: Option<String>,
    pub(crate) material_class: Option<String>,
    pub(crate) schema_name: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) behavior: Option<i64>,
    pub(crate) density_kg_m3: Option<f64>,
    pub(crate) specific_heat_j_kgk: Option<f64>,
    pub(crate) thermal_conductivity_w_mk: Option<f64>,
    pub(crate) thermal_expansion_per_k: Option<f64>,
    pub(crate) young_modulus_pa: Option<f64>,
    pub(crate) shear_modulus_pa: Option<f64>,
    pub(crate) poisson_ratio: Option<f64>,
    pub(crate) yield_strength_pa: Option<f64>,
    pub(crate) tensile_strength_pa: Option<f64>,
    pub(crate) compressive_strength_pa: Option<f64>,
    pub(crate) emissivity: Option<f64>,
    pub(crate) porosity: Option<f64>,
}

/// Scalar or length value inside an `AppearanceAsset`.
#[derive(Debug, Clone)]
pub(crate) enum AppearancePropValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Numbers(Vec<f64>),
    Length { mm: Option<f64> },
}

/// One external texture referenced by an `AppearanceAsset`.
#[derive(Debug, Clone, Default)]
pub(crate) struct AppearanceTextureEntry {
    pub(crate) slot: String,
    pub(crate) schema: String,
    pub(crate) paths: Vec<String>,
    /// The `(x, y)` real-world scale. Each axis is stated on its own.
    pub(crate) scale_mm: (Option<f64>, Option<f64>),
    /// The `(x, y)` real-world offset. Each axis is stated on its own.
    pub(crate) offset_mm: (Option<f64>, Option<f64>),
    pub(crate) rotation_deg: Option<f64>,
    pub(crate) repeat_uv: Option<(bool, bool)>,
    pub(crate) is_bump: bool,
    pub(crate) bump_depth_mm: Option<f64>,
    pub(crate) bump_amount: Option<f64>,
    /// The distances whose unit is not known.
    pub(crate) unread_distances: usize,
}

/// One decoded appearance asset (`AppearanceAssetElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct AppearanceAssetEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) root_schema: String,
    pub(crate) base_schema: Option<String>,
    pub(crate) properties: BTreeMap<String, AppearancePropValue>,
    pub(crate) textures: Vec<AppearanceTextureEntry>,
    pub(crate) base_color_rgba: Option<[f64; 4]>,
    pub(crate) roughness: Option<f64>,
    pub(crate) metallic: Option<f64>,
    pub(crate) transparency: Option<f64>,
    pub(crate) ior: Option<f64>,
    pub(crate) bump_amount: Option<f64>,
}

/// One compound-structure layer material entry.
#[derive(Debug, Clone, Default)]
pub(crate) struct CompoundLayerEntry {
    pub(crate) width_mm: f64,
    pub(crate) function: Option<i64>,
    pub(crate) material_id: Option<u64>,
}

/// Type-level material assignments used by Revit material resolution.
#[derive(Debug, Clone, Default)]
pub(crate) struct TypeMaterialEntry {
    pub(crate) type_id: u64,
    pub(crate) class_name: String,
    pub(crate) primary_material_id: Option<u64>,
    pub(crate) geom_tag_materials: Vec<(i64, Option<u64>)>,
    pub(crate) layers: Vec<CompoundLayerEntry>,
    pub(crate) part_material_ids: Vec<Option<u64>>,
}

/// Project information text values (`ProjectInfo`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ProjectInfoEntry {
    pub(crate) number: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) building: Option<String>,
    pub(crate) author: Option<String>,
    pub(crate) organization_name: Option<String>,
    pub(crate) organization_description: Option<String>,
    pub(crate) issue_date: Option<String>,
    pub(crate) extra_strings: Vec<(i64, String)>,
}

/// One display format specification from `UnitsElem`.
#[derive(Debug, Clone, Default)]
pub(crate) struct DisplayUnitEntry {
    pub(crate) unit: String,
    pub(crate) symbol: String,
    pub(crate) accuracy: Option<f64>,
    pub(crate) rounding_method: Option<i64>,
}

/// Project display units (`UnitsElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ProjectUnitsEntry {
    pub(crate) element_id: u64,
    pub(crate) is_family_owned: bool,
    pub(crate) specs: BTreeMap<String, DisplayUnitEntry>,
    pub(crate) universal_system: Option<i64>,
    pub(crate) decimal_symbol: Option<i64>,
    pub(crate) digit_grouping_symbol: Option<i64>,
    pub(crate) digit_grouping_amount: Option<i64>,
    pub(crate) legacy_entry_count: Option<usize>,
    pub(crate) legacy_length_display_unit: Option<i64>,
}

/// One keynote table element (`KeynoteTable`).
#[derive(Debug, Clone, Default)]
pub(crate) struct KeynoteTableEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) is_built_in: Option<bool>,
    pub(crate) last_read_succeeded: Option<bool>,
    pub(crate) path: Option<String>,
}

/// One phase filter element (`PhaseFilterElem`).
#[derive(Debug, Clone, Default)]
pub(crate) struct PhaseFilterEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) is_default: Option<bool>,
    pub(crate) status_presentations: Vec<i64>,
}

/// One export settings element (`ExportDWGSettings`, `STEPExportSettings`, etc.).
#[derive(Debug, Clone, Default)]
pub(crate) struct ExportSettingEntry {
    pub(crate) id: u64,
    pub(crate) class_name: String,
    pub(crate) name: Option<String>,
    pub(crate) entries: Vec<(String, String)>,
}

/// Typed value inside an Extensible Storage entity field.
#[derive(Debug, Clone)]
pub(crate) enum EsFieldValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    ElementId(i64),
    List(Vec<EsFieldValue>),
    Pair(Box<EsFieldValue>, Box<EsFieldValue>),
    Entity {
        schema_guid: String,
        fields: Vec<EsFieldEntry>,
    },
}

/// One field inside a decoded Extensible Storage entity.
#[derive(Debug, Clone)]
pub(crate) struct EsFieldEntry {
    pub(crate) name: String,
    pub(crate) type_name: String,
    pub(crate) container_type: i32,
    pub(crate) value: EsFieldValue,
}

/// One Extensible Storage entity attached to an element (`ESEntityCell`).
#[derive(Debug, Clone)]
pub(crate) struct EsEntityEntry {
    pub(crate) owner_id: u64,
    pub(crate) owner_class: String,
    pub(crate) schema_guid: String,
    pub(crate) schema_name: String,
    pub(crate) present: bool,
    pub(crate) fields: Vec<EsFieldEntry>,
}

/// One construction phase (`Phase`).
#[derive(Debug, Clone, Default)]
pub(crate) struct PhaseEntry {
    pub(crate) name: Option<String>,
}

/// Resolved vs dangling counts for element cross-references.
#[derive(Debug, Default, Clone)]
pub(crate) struct RefStats {
    pub(crate) resolved_category: usize,
    pub(crate) resolved_type: usize,
    pub(crate) dangling_type: usize,
    pub(crate) resolved_level: usize,
    pub(crate) dangling_level: usize,
    pub(crate) resolved_owner: usize,
    pub(crate) dangling_owner: usize,
    pub(crate) resolved_phase: usize,
    pub(crate) dangling_phase: usize,
    pub(crate) resolved_design_option: usize,
    pub(crate) dangling_design_option: usize,
    pub(crate) resolved_group: usize,
    pub(crate) dangling_group: usize,
}

impl RefStats {
    pub(crate) const fn total_dangling(&self) -> usize {
        self.dangling_type
            + self.dangling_level
            + self.dangling_owner
            + self.dangling_phase
            + self.dangling_design_option
            + self.dangling_group
    }
}

/// Aggregate record-walk diagnostics across the main document.
#[derive(Debug, Default, Clone)]
pub(crate) struct RecordStats {
    pub(crate) total_records: usize,
    pub(crate) complete_records: usize,
    pub(crate) short_records: usize,
    pub(crate) error_records: usize,
    pub(crate) skipped_historical: usize,
    pub(crate) current_outside_route: usize,
    pub(crate) short_by_class: BTreeMap<String, usize>,
    pub(crate) error_by_class: BTreeMap<String, usize>,
    pub(crate) unread_classes: BTreeMap<String, usize>,
}

/// Typed intermediate representation of one decoded Revit document.
#[derive(Debug, Default)]
pub(crate) struct RvtModel {
    pub(crate) schema_class_count: usize,
    pub(crate) elem_table_count: usize,
    pub(crate) elements: BTreeMap<u64, ElementSummary>,
    pub(crate) families: BTreeMap<u64, FamilyEntry>,
    pub(crate) types: BTreeMap<u64, TypeEntry>,
    pub(crate) levels: BTreeMap<u64, LevelEntry>,
    pub(crate) materials: BTreeMap<u64, MaterialEntry>,
    pub(crate) param_defs: BTreeMap<u64, ParamDefEntry>,
    pub(crate) param_bindings: BTreeMap<u64, ParamBindingEntry>,
    pub(crate) element_params: BTreeMap<u64, Vec<ElementParamRaw>>,
    pub(crate) categories: BTreeMap<u64, CategoryEntry>,
    pub(crate) gstyles: BTreeMap<u64, GStyleEntry>,
    pub(crate) fill_patterns: BTreeMap<u64, FillPatternEntry>,
    pub(crate) line_patterns: BTreeMap<u64, LinePatternEntry>,
    pub(crate) property_sets: BTreeMap<u64, PropertySetEntry>,
    pub(crate) appearance_assets: BTreeMap<u64, AppearanceAssetEntry>,
    pub(crate) type_materials: BTreeMap<u64, TypeMaterialEntry>,
    pub(crate) project_info: Option<ProjectInfoEntry>,
    pub(crate) project_units: Option<ProjectUnitsEntry>,
    pub(crate) keynotes: Vec<KeynoteTableEntry>,
    pub(crate) phase_filters: Vec<PhaseFilterEntry>,
    pub(crate) export_settings: Vec<ExportSettingEntry>,
    pub(crate) es_entities: Vec<EsEntityEntry>,
    pub(crate) phases: BTreeMap<u64, PhaseEntry>,
    pub(crate) design_options: BTreeSet<u64>,
    pub(crate) embedded_families: BTreeMap<[u8; 16], EmbeddedFamilyInfo>,
    pub(crate) refs: RefStats,
    pub(crate) stats: RecordStats,
}

impl RvtModel {
    /// Checks every element reference against the element table and updates
    /// [`Self::refs`].
    pub(crate) fn resolve_references(&mut self) {
        let mut stats = RefStats::default();
        for elem in self.elements.values() {
            if elem.category_id.is_some() {
                stats.resolved_category += 1;
            }
            if let Some(tid) = elem.type_id {
                if self.elements.contains_key(&tid) || self.types.contains_key(&tid) {
                    stats.resolved_type += 1;
                } else {
                    stats.dangling_type += 1;
                }
            }
            if let Some(lid) = elem.level_id {
                if self.elements.contains_key(&lid) || self.levels.contains_key(&lid) {
                    stats.resolved_level += 1;
                } else {
                    stats.dangling_level += 1;
                }
            }
            if let Some(oid) = elem.owner_id {
                if self.elements.contains_key(&oid) {
                    stats.resolved_owner += 1;
                } else {
                    stats.dangling_owner += 1;
                }
            }
            for phase in [elem.created_phase_id, elem.demolished_phase_id]
                .into_iter()
                .flatten()
            {
                if self.elements.contains_key(&phase) || self.phases.contains_key(&phase) {
                    stats.resolved_phase += 1;
                } else {
                    stats.dangling_phase += 1;
                }
            }
            if let Some(doid) = elem.design_option_id {
                if self.elements.contains_key(&doid) || self.design_options.contains(&doid) {
                    stats.resolved_design_option += 1;
                } else {
                    stats.dangling_design_option += 1;
                }
            }
            if let Some(gid) = elem.group_id {
                if self.elements.contains_key(&gid) {
                    stats.resolved_group += 1;
                } else {
                    stats.dangling_group += 1;
                }
            }
        }
        self.refs = stats;
    }

    /// Links `FamilySymbol` entries to their owning `FamilyEntry`.
    pub(crate) fn link_family_symbols(&mut self) {
        for ty in self.types.values() {
            if let Some(fid) = ty.family_id {
                if let Some(fam) = self.families.get_mut(&fid) {
                    fam.symbol_ids.push(ty.id);
                }
            }
        }
        for fam in self.families.values_mut() {
            fam.symbol_ids.sort_unstable();
            fam.symbol_ids.dedup();
        }
    }
}
