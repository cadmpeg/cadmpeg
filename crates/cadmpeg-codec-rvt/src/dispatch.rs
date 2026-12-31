// SPDX-License-Identifier: Apache-2.0
//! Single class-name dispatch table mapping every Revit element class to one
//! owning entry across `structure`, `building`, `params`, `looks`, `views`,
//! and `family`.
//!
//! Classes shared across modules (such as `RoomElem`, `SysPanelFamSym`,
//! `Family`, `FamilySymbol`, `MaterialElem`, `CurveElem`, and `Text3dElem`)
//! are registered exactly once here so no record is dispatched twice outside
//! its single table slot.

use std::collections::HashMap;

use crate::building::{self, BuildingModel};
use crate::family::FamilyCollector;
use crate::ids::DocKey;
use crate::looks;
use crate::model::{ElementSummary, RvtModel};
use crate::params;
use crate::reader::ObjectGraph;
use crate::structure::{self, PlacementData};
use crate::views::{self, ViewsData};

/// Mutable per-document domain accumulators fed by [`DispatchTable::dispatch`].
pub(crate) struct ElementSink<'a> {
    pub(crate) doc_key: DocKey,
    pub(crate) model: &'a mut RvtModel,
    pub(crate) placement: &'a mut PlacementData,
    pub(crate) building: &'a mut BuildingModel,
    pub(crate) views: &'a mut ViewsData,
    pub(crate) families: &'a mut FamilyCollector,
}

/// Handler invoked once for a decoded element record of a registered class.
pub(crate) type ClassHandler =
    fn(elem: &ElementSummary, graph: &ObjectGraph, sink: &mut ElementSink<'_>);

#[derive(Clone, Copy)]
enum DispatchEntry {
    Combined(ClassHandler),
    Building(building::BuildingHandler),
    Views(views::ViewClassHandler),
    FamilyOnly,
}

#[derive(Clone, Copy)]
struct TableSlot {
    entry: DispatchEntry,
    family: bool,
}

const FAMILY_OVERLAP_CLASSES: &[&str] = &[
    "AngularDim",
    "CurveElem",
    "Family",
    "FamilySurrogate",
    "FamilySymbol",
    "LinearDimString",
    "MaterialElem",
    "ParamElemFamily",
    "RadialArray",
    "RadialDim",
    "SharedParameterElement",
    "SketchPlane",
    "Text3dElem",
];

const FAMILY_ONLY_CLASSES: &[&str] = &[
    "VarSketch",
    "ProfileRefPlane",
    "RefPlane",
    "Path3d",
    "Alignment",
    "ExtrusionElem",
    "RevolutionElem",
    "BlendElem",
    "SweepElem",
    "SweptBlendElem",
    "FreeFormElement",
    "FamilyGeomCombination",
    "GeomCombination",
    "ConnectorElem",
    "LinearArray",
];

/// Lookup table from serialized Revit class name to its single slot.
pub(crate) struct DispatchTable {
    handlers: HashMap<&'static str, TableSlot>,
}

impl DispatchTable {
    /// Builds the unified dispatch table with one slot per element class.
    pub(crate) fn default_table() -> Self {
        let mut handlers: HashMap<&'static str, TableSlot> = HashMap::new();
        let mut register = |class_name: &'static str, handler: ClassHandler| {
            let family = FAMILY_OVERLAP_CLASSES.contains(&class_name);
            let prev = handlers.insert(
                class_name,
                TableSlot {
                    entry: DispatchEntry::Combined(handler),
                    family,
                },
            );
            debug_assert!(prev.is_none(), "duplicate dispatch class `{class_name}`");
        };

        // Placement, levels, families, types, links, coordinates, phases,
        // design options, groups, assemblies.
        register("Level", |e, g, s| {
            structure::extract::handle_level(e, g, s.model, s.placement);
        });
        register("Family", |e, g, s| {
            structure::extract::handle_family(e, g, s.model, s.placement);
        });
        register("FamilySymbol", |e, g, s| {
            structure::extract::handle_symbol(e, g, s.model, s.placement);
        });
        register("FamilySurrogate", |e, g, s| {
            structure::extract::handle_family_surrogate(e, g, s.placement);
        });
        register("FamSymSurrogate", |e, g, s| {
            structure::extract::handle_famsym_surrogate(e, g, s.placement);
        });
        register("FamilyInstance", |e, g, s| {
            structure::extract::handle_family_instance(e, g, s.placement);
        });
        register("RvtLinkSymbol", |e, g, s| {
            structure::extract::handle_link_symbol(e, g, s.placement);
        });
        register("RvtLinkInstance", |e, g, s| {
            structure::extract::handle_link_instance(e, g, s.placement);
        });
        register("SketchPlane", |e, g, s| {
            structure::extract::handle_sketch_plane(e, g, s.placement);
        });
        register("ActiveGeoLocationTrackingElement", |e, g, s| {
            structure::extract::handle_active_geo_tracker(e, g, s.placement);
        });
        register("GeoLocation", |e, g, s| {
            structure::extract::handle_geo_location(e, g, s.placement);
        });
        register("GeoSite", |e, g, s| {
            structure::extract::handle_geo_site(e, g, s.placement);
        });
        register("BasePoint", |e, g, s| {
            structure::extract::handle_base_point(e, g, s.placement);
        });
        register("TrueNorth", |e, g, s| {
            structure::extract::handle_true_north(e, g, s.placement);
        });
        register("AllProjectPhases", |e, g, s| {
            structure::extract::handle_all_project_phases(e, g, s.placement);
        });
        register("ProjectPhase", |e, g, s| {
            structure::extract::handle_phase(e, g, s.model, s.placement);
        });
        register("Phase", |e, g, s| {
            structure::extract::handle_phase(e, g, s.model, s.placement);
        });
        register("DesignOptionSet", |e, g, s| {
            structure::extract::handle_design_option_set(e, g, s.placement);
        });
        register("DesignOption", |e, g, s| {
            structure::extract::handle_design_option(e, g, s.model, s.placement);
        });
        register("ElementGroup", |e, g, s| {
            structure::extract::handle_element_group(e, g, s.placement);
        });
        register("ElementGroupType", |e, g, s| {
            structure::extract::handle_element_group_type(e, g, s.placement);
        });
        register("AssemblyInstance", |e, g, s| {
            structure::extract::handle_assembly_instance(e, g, s.placement);
        });
        register("AssemblyType", |e, g, s| {
            structure::extract::handle_assembly_type(e, g, s.placement);
        });
        register("AssemblyTracker", |e, g, s| {
            structure::extract::handle_assembly_tracker(e, g, s.placement);
        });
        register("Pattern", |e, g, s| {
            structure::extract::handle_array(e, g, s.placement);
        });
        register("RadialArray", |e, g, s| {
            structure::extract::handle_array(e, g, s.placement);
        });
        register("PartMaker", |e, g, s| {
            structure::extract::handle_part_maker(e, g, s.placement);
        });
        register("DPart", |e, g, s| {
            structure::extract::handle_part(e, g, s.placement);
        });
        register("PointElement", |e, g, s| {
            structure::extract::handle_point_element(e, g, s.placement);
        });

        // Combined cross-module owners (one dispatch entry, one record read).
        register("SysPanelFamSym", |e, g, s| {
            structure::extract::handle_symbol(e, g, s.model, s.placement);
            building::types::handle_curtain_symbol(e, g, s.building);
        });
        register("SysMullionFamSym", |e, g, s| {
            structure::extract::handle_symbol(e, g, s.model, s.placement);
            building::types::handle_curtain_symbol(e, g, s.building);
        });
        register("JoistSystem", |e, g, s| {
            structure::extract::handle_joist_system(e, g, s.placement);
            building::structure::handle_joist_system(e, g, s.building);
        });
        register("JoistSystemAttr", |e, g, s| {
            structure::extract::handle_joist_system_attr(e, g, s.placement);
            building::types::handle_host_type(e, g, s.building);
        });
        register("TrussElement", |e, g, s| {
            structure::extract::handle_truss(e, g, s.placement);
            building::structure::handle_truss(e, g, s.building);
        });
        register("RoomElem", |e, g, s| {
            structure::extract::handle_room_phase(e, g, s.placement);
            building::spatial::handle_room_elem(e, g, s.building);
        });

        // Looks, materials, appearance assets, property sets, patterns.
        register("MaterialElem", |e, g, s| {
            looks::materials::handle_material_elem(e, g, s.model);
        });
        register("AppearanceAssetElem", |e, g, s| {
            looks::appearance::handle_appearance_asset(e, g, s.model);
        });
        register("PropertySetElement", |e, g, s| {
            looks::materials::handle_property_set(e, g, s.model);
        });
        register("FillPatternElem", |e, g, s| {
            looks::materials::handle_fill_pattern(e, g, s.model);
        });
        register("LinePatternElem", |e, g, s| {
            looks::materials::handle_line_pattern(e, g, s.model);
        });

        // Parameters, categories, graphic styles, units, project info, exports.
        register("PhaseFilterElem", |e, g, s| {
            params::handle_phase_filter(e, g, s.model);
        });
        register("ProjectInfo", |e, g, s| {
            params::handle_project_info(e, g, s.model);
        });
        register("UnitsElem", |e, g, s| {
            params::units::handle_units_elem(e, g, s.model);
        });
        register("CategoryElem", |e, g, s| {
            params::handle_category_elem(e, g, s.model);
        });
        register("GStyleElem", |e, g, s| {
            params::handle_gstyle_elem(e, g, s.model);
        });
        register("KeynoteTable", |e, g, s| {
            params::handle_keynote_table(e, g, s.model);
        });
        register("DataStorage", |e, g, s| {
            params::handle_data_storage(e, g, s.model);
        });
        for pcls in [
            "ParamElem",
            "ParamElemFamily",
            "ParamElemExternal",
            "ParamElemProject",
            "ParamElemGlobal",
            "ParamElemCategory",
            "ParamElemRefTableEntry",
            "ParamElemElectricalLoadClassification",
            "SharedParameterElement",
        ] {
            register(pcls, |e, g, s| {
                params::handle_param_elem(e, g, s.model);
            });
        }
        register("ParamBinding", |e, g, s| {
            params::handle_param_binding(e, g, s.model);
        });
        for ecls in [
            "ExportDWGSettings",
            "ExportDGNSettings",
            "Dwg2dExportUserSettingsData",
            "STEPExportSettings",
            "gbXMLParamElem",
        ] {
            register(ecls, |e, g, s| {
                params::handle_export_settings(e, g, s.model);
            });
        }

        // Building systems (skip classes owned by combined handlers above).
        for &(class_name, handler) in building::dispatch_handlers() {
            if matches!(
                class_name,
                "SysPanelFamSym"
                    | "SysMullionFamSym"
                    | "JoistSystem"
                    | "JoistSystemAttr"
                    | "TrussElement"
                    | "RoomElem"
            ) {
                continue;
            }
            let prev = handlers.insert(
                class_name,
                TableSlot {
                    entry: DispatchEntry::Building(handler),
                    family: false,
                },
            );
            debug_assert!(prev.is_none(), "duplicate dispatch class `{class_name}`");
        }

        // Views, sheets, viewports, schedules, grids, annotations, imports, media.
        for &(class_name, handler) in views::dispatch_entries() {
            let family = FAMILY_OVERLAP_CLASSES.contains(&class_name);
            let prev = handlers.insert(
                class_name,
                TableSlot {
                    entry: DispatchEntry::Views(handler),
                    family,
                },
            );
            debug_assert!(prev.is_none(), "duplicate dispatch class `{class_name}`");
        }

        // Family-only classes.
        for &class_name in FAMILY_ONLY_CLASSES {
            let prev = handlers.insert(
                class_name,
                TableSlot {
                    entry: DispatchEntry::FamilyOnly,
                    family: true,
                },
            );
            debug_assert!(prev.is_none(), "duplicate dispatch class `{class_name}`");
        }

        Self { handlers }
    }

    /// Returns `true` when `class_name` feeds the parametric family collector.
    #[inline]
    pub(crate) fn is_family_class(&self, class_name: &str) -> bool {
        self.handlers
            .get(class_name)
            .is_some_and(|slot| slot.family)
    }

    /// Dispatches one decoded element record, returning `true` when a slot
    /// is registered for `elem.class_name`.
    pub(crate) fn dispatch(
        &self,
        elem: &ElementSummary,
        graph: &ObjectGraph,
        sink: &mut ElementSink<'_>,
    ) -> bool {
        let Some(&slot) = self.handlers.get(elem.class_name.as_str()) else {
            return false;
        };
        match slot.entry {
            DispatchEntry::Combined(handler) => handler(elem, graph, sink),
            DispatchEntry::Building(handler) => handler(elem, graph, sink.building),
            DispatchEntry::Views(handler) => handler(elem, graph, sink.views),
            DispatchEntry::FamilyOnly => {}
        }
        if slot.family {
            sink.families
                .ingest_class(sink.doc_key, elem.id, &elem.class_name, graph);
        }
        true
    }
}
