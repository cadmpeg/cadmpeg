// SPDX-License-Identifier: Apache-2.0
//! The CAD design schemas (spec §19): the forms that the writer and the
//! reader share.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod record;
pub(crate) mod sketch;
pub(crate) mod table;
pub(crate) mod view;

use serde_json::Value;

/// The prefix of the properties that hold a record (spec §19.2).
pub(crate) const OPERANDS: &str = "cadmpeg:op";
/// The relationship that holds the prims a record names.
pub(crate) const REFERENCES: &str = "cadmpeg:op:_references";

/// The schema of the engineering data of a physical material.
pub(crate) const MATERIAL_DATA_API: &str = "CadmpegMaterialDataAPI";
/// The typed properties of [`MATERIAL_DATA_API`]: the field, the type, and the
/// property.
pub(crate) const MATERIAL_DATA: [(&str, &str, &str); 3] = [
    ("designation", "string", "cadmpeg:material:designation"),
    ("family", "token", "cadmpeg:material:family"),
    ("description", "string", "cadmpeg:material:description"),
];

pub(crate) const DESIGN: &str = "CadmpegDesign";
pub(crate) const HISTORY: &str = "CadmpegHistory";
pub(crate) const FEATURE: &str = "CadmpegFeature";
pub(crate) const PARAMETER: &str = "CadmpegParameter";
pub(crate) const SKETCH: &str = "CadmpegSketch";
pub(crate) const TOPOLOGY_NAMES: &str = "CadmpegTopologyNames";
pub(crate) const RECORD: &str = "CadmpegRecord";

/// The prim types of the design schemas.
pub(crate) const PRIM_TYPES: [&str; 7] = [
    DESIGN,
    HISTORY,
    FEATURE,
    PARAMETER,
    SKETCH,
    TOPOLOGY_NAMES,
    RECORD,
];

/// The parts of a prim that a reference names.
pub(crate) const DEFINITION: &str = "definition";
pub(crate) const OCCURRENCE: &str = "occurrence";
pub(crate) const BODY: &str = "body";
pub(crate) const FACE: &str = "face";
pub(crate) const EDGE: &str = "edge";
pub(crate) const VERTEX: &str = "vertex";
pub(crate) const MESH: &str = "mesh";
pub(crate) const MATERIAL: &str = "material";
pub(crate) const APPEARANCE: &str = "appearance";
pub(crate) const ENTITY: &str = "entity";
pub(crate) const CONSTRAINT: &str = "constraint";

/// An arena whose records are `CadmpegRecord` prims.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Arena {
    pub(crate) home: &'static str,
    pub(crate) field: &'static str,
    pub(crate) domain: &'static str,
    pub(crate) record_type: &'static str,
    pub(crate) prim_name: &'static str,
    /// Whether the records have a `name` and a `scope`.
    pub(crate) named: bool,
    pub(crate) scoped: bool,
}

const fn arena(
    home: &'static str,
    field: &'static str,
    domain: &'static str,
    record_type: &'static str,
    prim_name: &'static str,
) -> Arena {
    Arena {
        home,
        field,
        domain,
        record_type,
        prim_name,
        named: true,
        scoped: false,
    }
}

const fn scoped(arena: Arena) -> Arena {
    Arena {
        scoped: true,
        ..arena
    }
}

const fn unnamed(arena: Arena) -> Arena {
    Arena {
        named: false,
        ..arena
    }
}

pub(crate) const ARENAS: &[Arena] = &[
    unnamed(arena(
        "design",
        "spreadsheets",
        "design",
        "spreadsheet",
        "Spreadsheet",
    )),
    scoped(arena(
        "design",
        "sheet_metal_rules",
        "design",
        "sheetMetalRule",
        "SheetMetalRule",
    )),
    scoped(arena(
        "design",
        "programs",
        "design",
        "parameterProgram",
        "Program",
    )),
    scoped(arena(
        "design",
        "configurations",
        "design",
        "configuration",
        "Configuration",
    )),
    scoped(arena(
        "design",
        "arrangements",
        "design",
        "arrangement",
        "Arrangement",
    )),
    scoped(arena(
        "design",
        "publications",
        "design",
        "publication",
        "Publication",
    )),
    unnamed(scoped(arena(
        "design",
        "configuration_rules",
        "design",
        "configurationRules",
        "ConfigurationRules",
    ))),
    scoped(arena("design", "welds", "design", "weld", "Weld")),
    scoped(arena(
        "design",
        "cable_routes",
        "design",
        "cableRoute",
        "CableRoute",
    )),
    scoped(arena(
        "design",
        "motion_studies",
        "design",
        "motionStudy",
        "MotionStudy",
    )),
    unnamed(scoped(arena(
        "design",
        "motion_traces",
        "design",
        "motionTrace",
        "MotionTrace",
    ))),
    scoped(arena(
        "design",
        "contact_sets",
        "design",
        "contactSet",
        "ContactSet",
    )),
    arena("model", "saved_views", "presentation", "savedView", "View"),
    arena("model", "pmi", "presentation", "annotation", "Annotation"),
    arena("model", "attributes", "design", "attribute", "Attribute"),
    arena(
        "model",
        "presentation_layers",
        "presentation",
        "layer",
        "Layer",
    ),
    arena("model", "drawings", "drawing", "drawing", "Drawing"),
    unnamed(arena(
        "model",
        "declared_measures",
        "design",
        "declaredMeasure",
        "Measure",
    )),
    scoped(arena("process", "setups", "process", "setup", "Setup")),
    arena("process", "operations", "process", "operation", "Operation"),
    arena(
        "process",
        "features",
        "process",
        "machiningFeature",
        "MachiningFeature",
    ),
    arena("process", "groups", "process", "group", "Group"),
    arena("process", "tools", "process", "tool", "Tool"),
    arena("process", "presets", "process", "preset", "Preset"),
    arena("process", "machines", "process", "machine", "Machine"),
    arena("process", "programs", "process", "program", "Program"),
    arena("process", "parameters", "process", "parameter", "Parameter"),
    unnamed(arena(
        "process",
        "toolpaths",
        "process",
        "toolpath",
        "Toolpath",
    )),
    unnamed(arena("process", "states", "process", "state", "State")),
];

/// The exponents of length, mass, angle, and time of a parameter record of
/// kind `quantity`.
pub(crate) fn exponents(record: &Value) -> Option<[i32; 4]> {
    let quantity = table::at(record, "kind/value")?.as_object()?;
    let exponent = |name: &str| i32::try_from(quantity.get(name)?.as_i64()?).ok();
    if quantity.len() != 4 {
        return None;
    }
    Some([
        exponent("length")?,
        exponent("mass")?,
        exponent("angle")?,
        exponent("time")?,
    ])
}

/// The number of the record for 1 in the value property of a parameter of
/// `exponents`, where a layer unit is `length` millimetres.
pub(crate) fn factor(exponents: Option<[i32; 4]>, length: f64) -> f64 {
    exponents.map_or(1.0, |[lengths, _, angles, _]| {
        length.powi(lengths)
            * cadmpeg_ir::design::units::UnitSymbol::Deg
                .canonical()
                .0
                .powi(angles)
    })
}
